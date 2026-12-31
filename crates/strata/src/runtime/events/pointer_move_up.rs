//! Pointer cancel, move, and up event dispatch with capture and drag tracking.

use super::super::*;
use super::BubblingOutcome;

impl AppRuntime {
    /// Explicitly dispatches a `PointerCancel` event at `(px, py)`, releasing any active
    /// pointer capture, drag state, and invoking element + window/global `on_pointer_cancel` hooks.
    pub fn dispatch_pointer_cancel(&mut self, px: f32, py: f32) -> bool {
        self.dispatch_pointer_cancel_with_meta(px, py, 1, "mouse", 0, "explicit_cancel")
    }

    /// Cancels any active pointer gesture (capture, press, DOM drag, scrollbar drag, or
    /// text selection drag) on window focus loss or system interruption.
    ///
    /// Returns `false` immediately without firing listeners when no pointer gesture is active.
    pub fn cancel_active_pointer_gesture(&mut self, reason: &str) -> bool {
        let had_active = self.is_mouse_down
            || self.has_active_pointer_capture_or_drag()
            || self.capture_lost_while_mouse_down
            || self.pending_click.is_some();
        if !had_active {
            return false;
        }
        let (px, py) = self.last_mouse_pos;
        let (pointer_id, button) = self
            .pointer_capture_target
            .as_ref()
            .map(|c| (c.pointer_id, c.button))
            .unwrap_or((1, 0));
        self.dispatch_pointer_cancel_with_meta(px, py, pointer_id, "mouse", button, reason)
    }

    /// Internal shared implementation for `PointerCancel` dispatch and capture/drag cleanup.
    pub(crate) fn dispatch_pointer_cancel_with_meta(
        &mut self,
        px: f32,
        py: f32,
        pointer_id: i32,
        pointer_type: &'static str,
        button: i16,
        reason: &str,
    ) -> bool {
        self.last_mouse_pos = (px, py);
        let was_mouse_down = self.is_mouse_down;
        let had_active_state = was_mouse_down
            || self.has_active_pointer_capture_or_drag()
            || self.capture_lost_while_mouse_down
            || self.pending_click.is_some();

        self.is_mouse_down = false;
        self.capture_lost_while_mouse_down = false;
        self.drag_selection_active = false;
        self.scrollbar_drag = None;
        self.pending_window_drag = None;
        self.cancel_pending_click();
        let capture = self.pointer_capture_target.take();
        let active_drag = self.active_dom_drag.take();

        let mut handled = false;
        if let Some(ref cap) = capture {
            if let CaptureResolution::Resolved(resolved_path) = self.resolve_pointer_capture(cap) {
                let outcome = self.dispatch_bubbling_event_from_path(
                    strata_dom::EventType::PointerCancel,
                    &resolved_path,
                    px,
                    py,
                    cap.button,
                    0,
                    |ev| {
                        ev.pointer_id = cap.pointer_id;
                        ev.pointer_type = pointer_type;
                        ev.data = Some(reason.to_string());
                    },
                );
                if outcome.handled {
                    handled = true;
                }
                if cap.explicit
                    && self.dispatch_lost_pointer_capture_at_path(
                        &resolved_path,
                        px,
                        py,
                        cap.button,
                        cap.pointer_id,
                    )
                {
                    handled = true;
                }
            }
        } else {
            let outcome = self.dispatch_bubbling_event_detailed_at(
                strata_dom::EventType::PointerCancel,
                px,
                py,
                button,
                0,
                |ev| {
                    ev.pointer_id = pointer_id;
                    ev.pointer_type = pointer_type;
                    ev.data = Some(reason.to_string());
                },
            );
            if outcome.handled {
                handled = true;
            }
        }

        if let Some(drag) = active_drag {
            if drag.started {
                let (invoked, _) = self.dispatch_drag_event_at_path(
                    &drag.source_path,
                    strata_dom::EventType::DragEnd,
                    px,
                    py,
                    &drag.data_transfer,
                );
                if invoked {
                    handled = true;
                }
            }
        }

        let mut cancel_ev = self.create_mouse_event(
            strata_dom::EventType::PointerCancel,
            px,
            py,
            button,
            0,
            None,
        );
        cancel_ev.pointer_id = pointer_id;
        cancel_ev.pointer_type = pointer_type;
        cancel_ev.data = Some(reason.to_string());
        if self.dispatch_window_and_global_pointer_cancel(&cancel_ev) {
            handled = true;
        }

        if was_mouse_down && self.restyle_for_active_change() {
            handled = true;
        }

        handled || had_active_state
    }

    /// Dispatches pointer move at (px, py), returning detailed action result.
    pub fn dispatch_pointer_move_action(&mut self, px: f32, py: f32) -> PointerMoveAction {
        let shared_hit = if self
            .pointer_capture_target
            .as_ref()
            .is_some_and(|c| c.explicit)
        {
            None
        } else {
            Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py)
        };
        self.dispatch_pointer_move_action_with_hit(px, py, shared_hit.as_deref())
    }

    /// O(depth) precomputed-bitflag check indicating whether any node along `path` may carry an
    /// `onpointermove` / `onmousemove` listener.
    #[inline]
    fn layout_path_may_have_pointer_move_listener(&self, path: &[usize]) -> bool {
        let mut cur = &self.layout_root;
        if (cur.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) == 0
            || (cur.interaction_flags & strata_layout::NODE_HAS_POINTER_MOVE_LISTENER) != 0
        {
            return true;
        }
        for &idx in path {
            let Some(child) = cur.children.get(idx) else {
                break;
            };
            cur = child;
            if (cur.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) == 0
                || (cur.interaction_flags & strata_layout::NODE_HAS_POINTER_MOVE_LISTENER) != 0
            {
                return true;
            }
        }
        false
    }

    /// Shared-hit variant of [`Self::dispatch_pointer_move_action`] reusing a single visual
    /// hit-test path across both `PointerMove` and `MouseMove` waves (R2).
    pub fn dispatch_pointer_move_action_with_hit(
        &mut self,
        px: f32,
        py: f32,
        shared_hit: Option<&[usize]>,
    ) -> PointerMoveAction {
        let selection_dragged = self.update_selection_drag_on_pointer_move(px, py);
        let (movement_x, movement_y) = self.consume_pointer_movement_delta(px, py);
        let (mut resolved_capture, mut dom_handled) =
            self.resolve_live_pointer_capture_for_move(px, py);
        let mut requested_warp: Option<(f64, f64)> = None;
        let move_button: i16 = if self.is_mouse_down { 0 } else { -1 };
        let mut released_capture_meta: Option<(Vec<usize>, i16, i32)> = None;
        let path_may_listen = shared_hit
            .is_some_and(|p| self.layout_path_may_have_pointer_move_listener(p));
        for ev_type in [
            strata_dom::EventType::PointerMove,
            strata_dom::EventType::MouseMove,
        ] {
            match resolved_capture {
                Some((ref cap_path, true, cap_btn, cap_pid)) => {
                    if let Some((handler, target_box, _)) = Self::find_event_at_or_above_path(
                        &self.root_blueprint,
                        &self.layout_root,
                        cap_path,
                        ev_type,
                    ) {
                        let target_box_copy = *target_box;
                        let mut ev = self.create_mouse_event(
                            ev_type,
                            px,
                            py,
                            move_button,
                            0,
                            Some(&target_box_copy),
                        );
                        ev.movement_x = movement_x;
                        ev.movement_y = movement_y;
                        ev.pointer_id = cap_pid;
                        let capture_req = ev.pointer_capture_requested.clone();
                        let warp_req = ev.cursor_warp_requested.clone();
                        handler(ev);
                        dom_handled = true;
                        if capture_req.get() == Some(false) {
                            self.pointer_capture_target = None;
                            released_capture_meta = Some((cap_path.clone(), cap_btn, cap_pid));
                            resolved_capture = None;
                        }
                        if let Some(pos) = warp_req.get() {
                            requested_warp = Some(pos);
                        }
                    }
                }
                Some((ref cap_path, false, _, cap_pid)) => {
                    let outcome = if let Some(hit_path) = shared_hit.filter(|_| path_may_listen) {
                        self.dispatch_bubbling_event_from_path(
                            ev_type,
                            hit_path,
                            px,
                            py,
                            move_button,
                            0,
                            |ev| {
                                ev.movement_x = movement_x;
                                ev.movement_y = movement_y;
                            },
                        )
                    } else {
                        BubblingOutcome::default()
                    };
                    if outcome.handled {
                        dom_handled = true;
                        if let Some(pos) = outcome.cursor_warp_requested {
                            requested_warp = Some(pos);
                        }
                    }
                    if let Some((handler, target_box, cap_eid)) = Self::find_event_at_or_above_path(
                        &self.root_blueprint,
                        &self.layout_root,
                        cap_path,
                        ev_type,
                    ) {
                        let suppressed_by_bubble_stop = outcome.propagation_stopped
                            && outcome.chain_entities.contains(&cap_eid);
                        if !outcome.invoked_entities.contains(&cap_eid)
                            && !suppressed_by_bubble_stop
                        {
                            let target_box_copy = *target_box;
                            let mut ev = self.create_mouse_event(
                                ev_type,
                                px,
                                py,
                                move_button,
                                0,
                                Some(&target_box_copy),
                            );
                            ev.movement_x = movement_x;
                            ev.movement_y = movement_y;
                            ev.pointer_id = cap_pid;
                            let capture_req = ev.pointer_capture_requested.clone();
                            let warp_req = ev.cursor_warp_requested.clone();
                            handler(ev);
                            dom_handled = true;
                            if capture_req.get() == Some(false) {
                                self.pointer_capture_target = None;
                                resolved_capture = None;
                            }
                            if let Some(pos) = warp_req.get() {
                                requested_warp = Some(pos);
                            }
                        }
                    }
                }
                None => {
                    if let Some(hit_path) = shared_hit.filter(|_| path_may_listen) {
                        let outcome = self.dispatch_bubbling_event_from_path(
                            ev_type,
                            hit_path,
                            px,
                            py,
                            move_button,
                            0,
                            |ev| {
                                ev.movement_x = movement_x;
                                ev.movement_y = movement_y;
                            },
                        );
                        if outcome.handled {
                            dom_handled = true;
                            if let Some(pos) = outcome.cursor_warp_requested {
                                requested_warp = Some(pos);
                            }
                        }
                    }
                }
            }
        }
        if let Some((ref cap_path, cap_btn, cap_pid)) = released_capture_meta {
            let _ = self.dispatch_lost_pointer_capture_at_path(cap_path, px, py, cap_btn, cap_pid);
        }
        if let Some((wx, wy)) = requested_warp {
            self.warp_cursor(wx as f32, wy as f32);
        }

        if self.advance_dom_drag_on_pointer_move(px, py) {
            dom_handled = true;
        }

        if dom_handled {
            PointerMoveAction::DomListenerInvoked
        } else if selection_dragged {
            PointerMoveAction::SelectionDragged
        } else {
            PointerMoveAction::Ignored
        }
    }

    fn update_selection_drag_on_pointer_move(&mut self, px: f32, py: f32) -> bool {
        if !self.drag_selection_active {
            return false;
        }
        let is_password = self
            .active_focus
            .as_ref()
            .is_some_and(|a| !a.is_multiline && self.active_input_is_password(a));
        if let Some(ref mut active) = self.active_focus {
            let layout_opt = Self::find_layout_for_focus(
                &self.root_blueprint,
                &self.layout_root,
                active.input_index,
                active.input_id.as_deref(),
                active.entity_id,
            );

            if let Some(layout) = layout_opt {
                let is_mono = strata_layout::is_monospace_family(layout.style.font_family);
                let raw_text = active.state.text.get();
                let measure_text = if is_password {
                    Self::mask_password_text(&raw_text)
                } else {
                    raw_text
                };
                let char_idx = Self::cursor_index_at_input_point(
                    &measure_text,
                    active.is_multiline,
                    px,
                    py,
                    layout.geometry.content_box.x,
                    layout.geometry.content_box.y,
                    layout.geometry.content_box.width,
                    active.state.scroll_x.get(),
                    active.state.scroll_y.get(),
                    layout.style.font_size,
                    layout.style.line_height,
                    is_mono,
                    layout.style.font_family,
                );
                active.state.cursor_index.set(char_idx);
                self.reset_caret_blink();
                self.sync_active_input_layout_and_scroll_caret();
                self.mark_paint_dirty();
                return true;
            }
        }
        false
    }

    fn consume_pointer_movement_delta(&mut self, px: f32, py: f32) -> (f64, f64) {
        if let Some((wx, wy)) = self.pending_cursor_warp {
            if (px - wx).abs() <= 2.5 && (py - wy).abs() <= 2.5 {
                self.pending_cursor_warp = None;
                self.last_pointer_pos = Some((px, py));
                return (0.0, 0.0);
            }
            self.pending_cursor_warp = None;
        }
        let delta = self
            .last_pointer_pos
            .map(|(lx, ly)| ((px - lx) as f64, (py - ly) as f64))
            .unwrap_or((0.0, 0.0));
        self.last_pointer_pos = Some((px, py));
        delta
    }

    fn resolve_live_pointer_capture_for_move(
        &mut self,
        px: f32,
        py: f32,
    ) -> (Option<(Vec<usize>, bool, i16, i32)>, bool) {
        let Some(ref cap) = self.pointer_capture_target.clone() else {
            return (None, false);
        };
        match self.resolve_pointer_capture(cap) {
            CaptureResolution::Resolved(resolved_path) => {
                if let Some(ref mut live_cap) = self.pointer_capture_target {
                    if live_cap.path != resolved_path {
                        live_cap.path = resolved_path.clone();
                    }
                    if let Some((_, l)) = Self::resolve_chain_for_path(
                        &self.root_blueprint,
                        &self.layout_root,
                        &resolved_path,
                    )
                    .last()
                    {
                        if l.entity_id.is_valid() {
                            live_cap.entity_id = Some(l.entity_id);
                        }
                    }
                }
                (
                    Some((resolved_path, cap.explicit, cap.button, cap.pointer_id)),
                    false,
                )
            }
            CaptureResolution::Unmounted => {
                let mut lost_handled = false;
                let lost = self.pointer_capture_target.take();
                if let Some(lost_cap) = lost {
                    if self.is_mouse_down || lost_cap.explicit {
                        self.capture_lost_while_mouse_down = true;
                    }
                    if lost_cap.explicit {
                        if let Some(handler) = lost_cap.lost_capture_handler {
                            let mut ev = self.create_mouse_event(
                                strata_dom::EventType::LostPointerCapture,
                                px,
                                py,
                                lost_cap.button,
                                0,
                                None,
                            );
                            ev.pointer_id = lost_cap.pointer_id;
                            ev.data = Some("target_unmounted".to_string());
                            handler(ev);
                            lost_handled = true;
                        }
                    }
                }
                (None, lost_handled)
            }
        }
    }

    fn advance_dom_drag_on_pointer_move(&mut self, px: f32, py: f32) -> bool {
        let Some(mut drag) = self.active_dom_drag.take() else {
            return false;
        };
        let mut dom_handled = false;
        let mut cancel_drag = false;
        if !drag.started {
            let (sx, sy) = drag.start_pos;
            if (px - sx).abs() > 3.0 || (py - sy).abs() > 3.0 {
                drag.started = true;
                self.cancel_pending_click();
                let (invoked, prevented) = self.dispatch_drag_event_at_path(
                    &drag.source_path,
                    strata_dom::EventType::DragStart,
                    sx,
                    sy,
                    &drag.data_transfer,
                );
                if invoked {
                    dom_handled = true;
                }
                if prevented {
                    cancel_drag = true;
                }
            }
        }

        if drag.started && !cancel_drag {
            let (drag_invoked, _) = self.dispatch_drag_event_at_path(
                &drag.source_path,
                strata_dom::EventType::Drag,
                px,
                py,
                &drag.data_transfer,
            );
            if drag_invoked {
                dom_handled = true;
            }

            let over_path = self.find_drop_target_path_at(px, py);
            if over_path != drag.last_over_path {
                if let Some(ref old_path) = drag.last_over_path {
                    let (leave_invoked, _) = self.dispatch_drag_event_at_path(
                        old_path,
                        strata_dom::EventType::DragLeave,
                        px,
                        py,
                        &drag.data_transfer,
                    );
                    if leave_invoked {
                        dom_handled = true;
                    }
                }
                if let Some(ref new_path) = over_path {
                    let (enter_invoked, _) = self.dispatch_drag_event_at_path(
                        new_path,
                        strata_dom::EventType::DragEnter,
                        px,
                        py,
                        &drag.data_transfer,
                    );
                    if enter_invoked {
                        dom_handled = true;
                    }
                }
                drag.last_over_path = over_path.clone();
            }

            if let Some(ref cur_over) = over_path {
                let (over_invoked, _) = self.dispatch_drag_event_at_path(
                    cur_over,
                    strata_dom::EventType::DragOver,
                    px,
                    py,
                    &drag.data_transfer,
                );
                if over_invoked {
                    dom_handled = true;
                }
            }
        }

        if !cancel_drag {
            self.active_dom_drag = Some(drag);
        }
        dom_handled
    }

    /// Dispatches pointer move at (px, py) to update mouse drag text selection and DOM move listeners.
    pub fn dispatch_pointer_move(&mut self, px: f32, py: f32) -> bool {
        self.dispatch_pointer_move_action(px, py).is_handled()
    }

    /// Dispatches pointer up with primary button (`0`), returning detailed action result.
    pub fn dispatch_pointer_up_action(&mut self, px: f32, py: f32) -> PointerUpAction {
        self.dispatch_pointer_up_action_with_button(px, py, 0)
    }

    /// Dispatches pointer up with explicit mouse button (`0` = Left, `1` = Middle, `2` = Right).
    pub fn dispatch_pointer_up_action_with_button(
        &mut self,
        px: f32,
        py: f32,
        button: i16,
    ) -> PointerUpAction {
        let mut selection_ended = false;
        if button == 0 && self.drag_selection_active {
            self.drag_selection_active = false;
            if let Some(ref mut active) = self.active_focus {
                if let Some(anchor) = active.state.selection_anchor.get() {
                    if anchor == active.state.cursor_index.get() {
                        active.state.selection_anchor.set(None);
                    }
                }
            }
            selection_ended = true;
        }

        let lost_capture_during_press = std::mem::take(&mut self.capture_lost_while_mouse_down);
        let capture = self.pointer_capture_target.take();
        let resolved_capture: Option<(Vec<usize>, bool, i32)> =
            capture
                .as_ref()
                .and_then(|cap| match self.resolve_pointer_capture(cap) {
                    CaptureResolution::Resolved(path) => Some((path, cap.explicit, cap.pointer_id)),
                    CaptureResolution::Unmounted => None,
                });
        let mut dom_handled = false;
        for ev_type in [
            strata_dom::EventType::PointerUp,
            strata_dom::EventType::MouseUp,
        ] {
            match resolved_capture {
                Some((ref cap_path, true, cap_pid)) => {
                    if let Some((handler, target_box, _)) = Self::find_event_at_or_above_path(
                        &self.root_blueprint,
                        &self.layout_root,
                        cap_path,
                        ev_type,
                    ) {
                        let mut ev =
                            self.create_mouse_event(ev_type, px, py, button, 1, Some(target_box));
                        ev.pointer_id = cap_pid;
                        handler(ev);
                        dom_handled = true;
                    }
                }
                Some((ref cap_path, false, cap_pid)) => {
                    let outcome = self.dispatch_bubbling_event_detailed_at(
                        ev_type,
                        px,
                        py,
                        button,
                        1,
                        |_| {},
                    );
                    if outcome.handled {
                        dom_handled = true;
                    }
                    if let Some((handler, target_box, cap_eid)) = Self::find_event_at_or_above_path(
                        &self.root_blueprint,
                        &self.layout_root,
                        cap_path,
                        ev_type,
                    ) {
                        let suppressed_by_bubble_stop = outcome.propagation_stopped
                            && outcome.chain_entities.contains(&cap_eid);
                        if !outcome.invoked_entities.contains(&cap_eid)
                            && !suppressed_by_bubble_stop
                        {
                            let mut ev = self.create_mouse_event(
                                ev_type,
                                px,
                                py,
                                button,
                                1,
                                Some(target_box),
                            );
                            ev.pointer_id = cap_pid;
                            handler(ev);
                            dom_handled = true;
                        }
                    }
                }
                None => {
                    let outcome = self.dispatch_bubbling_event_detailed_at(
                        ev_type,
                        px,
                        py,
                        button,
                        1,
                        |_| {},
                    );
                    if outcome.handled {
                        dom_handled = true;
                    }
                }
            }
        }

        if let Some((ref cap_path, true, cap_pid)) = resolved_capture {
            if self.dispatch_lost_pointer_capture_at_path(cap_path, px, py, button, cap_pid) {
                dom_handled = true;
            }
        } else if let Some(ref cap) = capture {
            if cap.explicit {
                if let Some(ref handler) = cap.lost_capture_handler {
                    let mut ev = self.create_mouse_event(
                        strata_dom::EventType::LostPointerCapture,
                        px,
                        py,
                        button,
                        0,
                        None,
                    );
                    ev.pointer_id = cap.pointer_id;
                    ev.data = Some("target_unmounted".to_string());
                    handler(ev);
                    dom_handled = true;
                }
            }
        }

        if button == 0 && self.finish_dom_drag_on_pointer_up(px, py) {
            dom_handled = true;
        }

        // Document/window-level pointer-up hooks fire unconditionally even if the capturing
        // element unmounted or moved across portals mid-gesture.
        if !self.window_pointer_up_listeners.is_empty()
            || strata_dom::hooks::has_global_pointer_up_listeners()
        {
            let mut up_ev =
                self.create_mouse_event(strata_dom::EventType::PointerUp, px, py, button, 1, None);
            if let Some(ref cap) = capture {
                up_ev.pointer_id = cap.pointer_id;
            }
            let global_invoked = self.dispatch_window_and_global_pointer_up(&up_ev);
            if global_invoked
                && (capture.is_some()
                    || lost_capture_during_press
                    || strata_dom::reactive::has_dirty_signals())
            {
                dom_handled = true;
            }
        }

        if dom_handled {
            PointerUpAction::DomListenerInvoked
        } else if selection_ended {
            PointerUpAction::SelectionEnded
        } else {
            PointerUpAction::Ignored
        }
    }

    fn finish_dom_drag_on_pointer_up(&mut self, px: f32, py: f32) -> bool {
        let Some(drag) = self.active_dom_drag.take() else {
            return false;
        };
        if !drag.started {
            return false;
        }
        let mut dom_handled = false;
        let drop_path = self
            .find_drop_target_path_at(px, py)
            .or(drag.last_over_path);
        let mut drop_dispatched = false;
        if let Some(ref target_path) = drop_path {
            let (invoked, _) = self.dispatch_drag_event_at_path(
                target_path,
                strata_dom::EventType::Drop,
                px,
                py,
                &drag.data_transfer,
            );
            if invoked {
                drop_dispatched = true;
                dom_handled = true;
            }
        }
        if !drop_dispatched {
            if let Some((handler, target_box)) = Self::hit_test_event_with_box(
                &self.root_blueprint,
                &self.layout_root,
                px,
                py,
                strata_dom::EventType::Drop,
            ) {
                let target_box_copy = *target_box;
                let mut ev = self.create_mouse_event(
                    strata_dom::EventType::Drop,
                    px,
                    py,
                    0,
                    1,
                    Some(&target_box_copy),
                );
                ev.data_transfer = std::rc::Rc::clone(&drag.data_transfer);
                ev.data = drag
                    .data_transfer
                    .borrow()
                    .get("text/plain")
                    .cloned()
                    .or_else(|| drag.data_transfer.borrow().values().next().cloned());
                handler(ev);
                dom_handled = true;
            }
        }

        let (end_invoked, _) = self.dispatch_drag_event_at_path(
            &drag.source_path,
            strata_dom::EventType::DragEnd,
            px,
            py,
            &drag.data_transfer,
        );
        if end_invoked {
            dom_handled = true;
        }
        dom_handled
    }

    /// Dispatches pointer up to finalize mouse drag text selection and notify DOM up listeners.
    pub fn dispatch_pointer_up(&mut self, px: f32, py: f32) -> bool {
        self.dispatch_pointer_up_action(px, py).is_handled()
    }
}
