//! Primary and auxiliary pointer-down event dispatch and input activation.

use super::super::*;
use super::BubblingOutcome;

impl AppRuntime {
    /// Dispatches pointer down at (px, py) coordinates with default modifiers.
    /// Returns the detailed action result (CaretMoved, FocusChanged, DomListenerInvoked, or Ignored).
    pub fn dispatch_pointer_down_action(&mut self, px: f32, py: f32) -> PointerDownAction {
        self.dispatch_pointer_down_action_with_modifiers(
            px,
            py,
            strata_platform::Modifiers::default(),
        )
    }

    /// Dispatches pointer down at (px, py) coordinates with no active modifier keys.
    /// Returns true if focus or selection state changed.
    pub fn dispatch_pointer_down(&mut self, px: f32, py: f32) -> bool {
        self.dispatch_pointer_down_action(px, py).is_handled()
    }

    /// Dispatches pointer down at (px, py) coordinates to manage native input element focus, multi-click,
    /// Shift+click range extension, and text selection.
    /// Returns true if focus or selection state changed.
    pub fn dispatch_pointer_down_with_modifiers(
        &mut self,
        px: f32,
        py: f32,
        modifiers: strata_platform::Modifiers,
    ) -> bool {
        self.dispatch_pointer_down_action_with_modifiers(px, py, modifiers)
            .is_handled()
    }

    /// Dispatches pointer down with modifier keys, returning whether the interaction only moved the caret
    /// in the already-active input, changed focus, or invoked a DOM listener.
    pub fn dispatch_pointer_down_action_with_modifiers(
        &mut self,
        px: f32,
        py: f32,
        modifiers: strata_platform::Modifiers,
    ) -> PointerDownAction {
        self.dispatch_pointer_down_action_with_button_and_modifiers(px, py, 0, modifiers)
    }

    /// Dispatches pointer down with explicit mouse button (`0` = Left, `1` = Middle, `2` = Right)
    /// and modifier keys, managing text input focus/caret on primary clicks and invoking DOM
    /// `PointerDown` / `MouseDown` listeners with accurate `button` / `buttons` metadata.
    pub fn dispatch_pointer_down_action_with_button_and_modifiers(
        &mut self,
        px: f32,
        py: f32,
        button: i16,
        modifiers: strata_platform::Modifiers,
    ) -> PointerDownAction {
        // Surfaces marked `data-keep-focus` (context menus, toolbars) never steal focus from the
        // active text input, so commands such as Cut/Paste act on the field the user was editing.
        if Self::hit_test_property(
            &self.root_blueprint,
            &self.layout_root,
            px,
            py,
            "data-keep-focus",
        )
        .is_some()
        {
            self.drag_selection_active = false;
            return PointerDownAction::Ignored;
        }

        let mut input_handled = false;
        if button == 0 {
            match self.handle_primary_input_pointer_down(px, py, modifiers) {
                Ok(handled) => input_handled = handled,
                Err(action) => return action,
            }
        }

        // Also dispatch PointerDown and MouseDown to DOM listeners
        self.last_pointer_down_dismissed_transient_backdrop
            .set(false);
        let (is_backdrop_hit, is_modal_backdrop, passthrough_transient_backdrop) =
            self.resolve_pointer_down_backdrop_state(px, py);

        let pre_open_outside_ids = strata_dom::hooks::snapshot_open_click_outside_ids();
        let mut inside_click_stopped = self.point_hits_non_backdrop_top_layer_portal(px, py);
        self.pointer_capture_target = None;
        self.capture_lost_while_mouse_down = false;
        let dom_click_detail = self.next_dom_click_detail(px, py, button);
        let mut dom_handled = false;
        let mut captured_target: Option<PointerCaptureTarget> = None;

        if let Some(ref transient_bp_path) = passthrough_transient_backdrop {
            let pass_outcome = self.dispatch_bubbling_event_from_path(
                strata_dom::EventType::MouseDown,
                transient_bp_path,
                px,
                py,
                button,
                dom_click_detail,
                |_| {},
            );
            if pass_outcome.handled {
                dom_handled = true;
            }
        }

        let pd_outcome = self.dispatch_bubbling_event_detailed_at(
            strata_dom::EventType::PointerDown,
            px,
            py,
            button,
            dom_click_detail,
            |_| {},
        );
        if pd_outcome.handled {
            dom_handled = true;
            if pd_outcome.propagation_stopped || pd_outcome.default_prevented {
                inside_click_stopped = true;
            }
            self.apply_pointer_down_capture_outcome(
                &pd_outcome,
                button,
                &mut captured_target,
                false,
                true,
            );
        }
        let md_outcome = self.dispatch_bubbling_event_detailed_at(
            strata_dom::EventType::MouseDown,
            px,
            py,
            button,
            dom_click_detail,
            |_| {},
        );
        if md_outcome.handled {
            dom_handled = true;
            if md_outcome.propagation_stopped || md_outcome.default_prevented {
                inside_click_stopped = true;
            }
            self.apply_pointer_down_capture_outcome(
                &md_outcome,
                button,
                &mut captured_target,
                true,
                false,
            );
        }
        self.pointer_capture_target = captured_target;

        if is_backdrop_hit && (pd_outcome.handled || md_outcome.handled) {
            // The backdrop already handled dismissal on MouseDown; cancel the pending Click so
            // MouseUp cannot fire the backdrop's fallback Click listener a second time (or leak
            // onto a shared ancestor after the portal closes).
            self.cancel_pending_click();
            if button == 2 && !is_modal_backdrop {
                // Allow the paired `ContextMenu` event from this same outside right-click to
                // pierce the just-dismissed transient backdrop and open a new context menu on
                // the first click.
                self.last_pointer_down_dismissed_transient_backdrop
                    .set(true);
            }
        }

        if button == 0 {
            self.active_dom_drag =
                self.find_draggable_path_at(px, py)
                    .map(|source_path| ActiveDomDrag {
                        source_path,
                        start_pos: (px, py),
                        started: false,
                        last_over_path: None,
                        data_transfer: Default::default(),
                    });
        }

        if !pre_open_outside_ids.is_empty()
            && !inside_click_stopped
            && strata_dom::hooks::dispatch_click_outside_for_ids(&pre_open_outside_ids)
        {
            dom_handled = true;
        }

        let focus_changed = if button == 0 {
            let focus_path = self.find_focus_path_at(px, py);
            self.set_focus_path(focus_path)
        } else {
            false
        };

        if dom_handled {
            PointerDownAction::DomListenerInvoked
        } else if input_handled || focus_changed {
            PointerDownAction::FocusChanged
        } else {
            PointerDownAction::Ignored
        }
    }

    fn handle_primary_input_pointer_down(
        &mut self,
        px: f32,
        py: f32,
        modifiers: strata_platform::Modifiers,
    ) -> Result<bool, PointerDownAction> {
        if let Some(target) = Self::hit_test_input(&self.root_blueprint, &self.layout_root, px, py)
        {
            let target_key = target
                .input_id
                .clone()
                .unwrap_or_else(|| format!("input:{}", target.input_index));
            let text_val = if let Some(ref active) = self.active_focus {
                let current_key = active
                    .input_id
                    .clone()
                    .unwrap_or_else(|| format!("input:{}", active.input_index));
                if current_key == target_key {
                    active.state.text.get()
                } else {
                    target.current_value.clone()
                }
            } else {
                target.current_value.clone()
            };
            let is_password = !target.is_multiline
                && self.input_is_password(
                    target.input_index,
                    target.input_id.as_deref(),
                    target.entity_id,
                );
            let measure_val = if is_password {
                Self::mask_password_text(&text_val)
            } else {
                text_val
            };
            let (active_scroll_x, active_scroll_y) = self
                .active_focus
                .as_ref()
                .and_then(|active| {
                    let current_key = active
                        .input_id
                        .clone()
                        .unwrap_or_else(|| format!("input:{}", active.input_index));
                    if current_key == target_key {
                        Some((active.state.scroll_x.get(), active.state.scroll_y.get()))
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    if target.is_multiline {
                        target
                            .input_id
                            .as_deref()
                            .filter(|id| !id.is_empty())
                            .and_then(|id| self.scroll_offsets_by_id.get(id).copied())
                            .or_else(|| {
                                Self::find_layout_for_focus(
                                    &self.root_blueprint,
                                    &self.layout_root,
                                    target.input_index,
                                    target.input_id.as_deref(),
                                    target.entity_id,
                                )
                                .map(|n| (n.geometry.scroll_offset.x, n.geometry.scroll_offset.y))
                            })
                            .filter(|(_, y)| *y > 0.0)
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    self.input_states
                        .get(&target_key)
                        .map(|s| (s.scroll_x.get(), s.scroll_y.get()))
                })
                .unwrap_or((0.0, 0.0));
            let char_idx = Self::cursor_index_at_input_point(
                &measure_val,
                target.is_multiline,
                px,
                py,
                target.content_box_x,
                target.content_box_y,
                target.content_box_width,
                active_scroll_x,
                active_scroll_y,
                target.font_size,
                target.line_height,
                target.is_mono,
                target.font_family,
            );

            let now = self.now();
            let click_count = if let Some((last_time, last_x, last_y, count)) = self.last_click_info
            {
                if now.duration_since(last_time).as_millis() < 400
                    && (px - last_x).abs() < 5.0
                    && (py - last_y).abs() < 5.0
                {
                    count + 1
                } else {
                    1
                }
            } else {
                1
            };
            self.last_click_info = Some((now, px, py, click_count));
            self.reset_caret_blink();

            let target_key = target
                .input_id
                .clone()
                .unwrap_or_else(|| format!("input:{}", target.input_index));

            // If the same input is already active, handle multi-click or reposition caret
            if let Some(ref mut active) = self.active_focus {
                let current_key = active
                    .input_id
                    .clone()
                    .unwrap_or_else(|| format!("input:{}", active.input_index));
                if current_key == target_key {
                    if modifiers.shift {
                        // Shift+click extends the existing selection from its anchor to the clicked index.
                        active.state.update_selection_drag(char_idx);
                        self.drag_selection_active = true;
                    } else if click_count == 2 {
                        if is_password {
                            active.state.select_all();
                        } else {
                            active.state.select_word_at_index(char_idx);
                        }
                        self.drag_selection_active = false;
                    } else if click_count == 3 {
                        active.state.select_line_at_index(char_idx);
                        self.drag_selection_active = false;
                    } else if click_count >= 4 {
                        active.state.select_all();
                        self.drag_selection_active = false;
                    } else {
                        active.state.cursor_index.set(char_idx);
                        active.state.selection_anchor.set(Some(char_idx));
                        self.drag_selection_active = true;
                    }
                    self.sync_active_input_layout_and_scroll_caret();
                    return Err(PointerDownAction::CaretMoved);
                }

                // Switching away from previous input: persist its undo/redo history in input_states
                self.input_states
                    .insert(current_key.clone(), active.state.clone());
                if let Some(prev_prop) = self.active_input_last_prop_value.take() {
                    self.input_last_prop_values.insert(current_key, prev_prop);
                }
                if let Some(ref blur_cb) = active.on_blur {
                    blur_cb(strata_dom::Event::new(strata_dom::EventType::Blur));
                }
            }

            // Restore existing input state (with its private undo/redo history) or initialize new one
            let state = self.input_states.remove(&target_key).unwrap_or_else(|| {
                strata_dom::text_input::TextInputState::with_text(&target.current_value)
            });
            let prev_saved_prop = self.input_last_prop_values.remove(&target_key);

            // Reconcile external controlled `value` prop changes that occurred while blurred
            // (including programmatic `value=""` clears), or initialize an empty state.
            let prop_changed_while_blurred = target.has_value_prop
                && prev_saved_prop
                    .as_ref()
                    .is_some_and(|prev| prev != &target.current_value);
            if prop_changed_while_blurred
                || (state.text.get().is_empty() && !target.current_value.is_empty())
            {
                let new_char_len = target.current_value.chars().count();
                state.text.set(target.current_value.clone());
                state
                    .cursor_index
                    .set(state.cursor_index.get().min(new_char_len));
                if new_char_len == 0 {
                    state.selection_anchor.set(None);
                    state.scroll_x.set(0.0);
                    state.scroll_y.set(0.0);
                }
            }
            if target.is_multiline {
                state.scroll_y.set(active_scroll_y);
            }

            let clamped_char_idx = char_idx.min(state.text.get().chars().count());
            if click_count == 2 {
                if is_password {
                    state.select_all();
                } else {
                    state.select_word_at_index(clamped_char_idx);
                }
                self.drag_selection_active = false;
            } else if click_count == 3 {
                state.select_line_at_index(clamped_char_idx);
                self.drag_selection_active = false;
            } else if click_count >= 4 {
                state.select_all();
                self.drag_selection_active = false;
            } else {
                state.cursor_index.set(clamped_char_idx);
                state.selection_anchor.set(Some(clamped_char_idx));
                self.drag_selection_active = true;
            }
            state.is_focused.set(true);

            if let Some(ref focus_cb) = target.on_focus {
                focus_cb(strata_dom::Event::new(strata_dom::EventType::Focus));
            }

            self.active_input_last_prop_value = if target.has_value_prop {
                Some(target.current_value)
            } else {
                None
            };
            self.active_focus = Some(ActiveInput {
                input_index: target.input_index,
                input_id: target.input_id,
                entity_id: target.entity_id,
                is_multiline: target.is_multiline,
                state,
                on_input: target.on_input,
                on_change: target.on_change,
                on_submit: target.on_submit,
                on_blur: target.on_blur,
            });
            self.sync_active_input_layout_and_scroll_caret();
            Ok(true)
        } else if let Some(active) = self.active_focus.take() {
            if !active.is_multiline {
                active.state.scroll_x.set(0.0);
                if let Some(layout) = Self::find_layout_for_focus_mut(
                    &self.root_blueprint,
                    &mut self.layout_root,
                    active.input_index,
                    active.input_id.as_deref(),
                    active.entity_id,
                ) {
                    layout.geometry.scroll_offset.x = 0.0;
                }
            }
            let key = active
                .input_id
                .clone()
                .unwrap_or_else(|| format!("input:{}", active.input_index));
            self.input_states.insert(key.clone(), active.state.clone());
            if let Some(prev_prop) = self.active_input_last_prop_value.take() {
                self.input_last_prop_values.insert(key, prev_prop);
            }
            self.drag_selection_active = false;
            self.last_click_info = None;
            if let Some(ref blur_cb) = active.on_blur {
                blur_cb(strata_dom::Event::new(strata_dom::EventType::Blur));
            }
            self.sync_active_input_layout();
            Ok(true)
        } else {
            self.drag_selection_active = false;
            Ok(false)
        }
    }

    fn resolve_pointer_down_backdrop_state(
        &self,
        px: f32,
        py: f32,
    ) -> (bool, bool, Option<Vec<usize>>) {
        let pre_hit_path =
            Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py);
        let (is_backdrop_hit, is_modal_backdrop) = pre_hit_path
            .as_deref()
            .map(|path| {
                let chain =
                    Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, path);
                let mut backdrop = false;
                let mut modal = false;
                for (bp, _) in chain.into_iter().rev() {
                    if Self::is_portal_backdrop_bp(bp) {
                        backdrop = true;
                        if Self::bp_attr_is_true(bp, "data-portal-modal") {
                            modal = true;
                        }
                        break;
                    }
                }
                (backdrop, modal)
            })
            .unwrap_or((false, false));

        let passthrough_transient_backdrop = if !is_backdrop_hit {
            Self::find_passthrough_transient_backdrop_at(
                &self.root_blueprint,
                &self.layout_root,
                px,
                py,
            )
        } else {
            None
        };
        (
            is_backdrop_hit,
            is_modal_backdrop,
            passthrough_transient_backdrop,
        )
    }

    fn next_dom_click_detail(&mut self, px: f32, py: f32, button: i16) -> i32 {
        let now_click = self.now();
        let dom_click_detail =
            if let Some((last_t, lx, ly, last_btn, last_cnt)) = self.last_dom_click {
                if last_btn == button
                    && now_click.duration_since(last_t).as_millis() <= 450
                    && (px - lx).abs() <= 6.0
                    && (py - ly).abs() <= 6.0
                {
                    if last_cnt >= 3 {
                        1
                    } else {
                        last_cnt + 1
                    }
                } else {
                    1
                }
            } else {
                1
            };
        self.last_dom_click = Some((now_click, px, py, button, dom_click_detail));
        dom_click_detail
    }

    fn apply_pointer_down_capture_outcome(
        &self,
        outcome: &BubblingOutcome,
        button: i16,
        captured_target: &mut Option<PointerCaptureTarget>,
        release_existing: bool,
        override_none: bool,
    ) {
        if let Some(cap_eid) = outcome.capture_entity.or(outcome.target_entity) {
            if let Some(target_path) = self.layout_root.find_path_by_entity_id(cap_eid) {
                match outcome.capture_requested {
                    Some(true) => {
                        *captured_target = Some(self.build_pointer_capture_target(
                            target_path,
                            true,
                            cap_eid,
                            button,
                        ));
                    }
                    Some(false) => {
                        if release_existing {
                            *captured_target = None;
                        }
                    }
                    None if override_none || captured_target.is_none() => {
                        *captured_target = Some(self.build_pointer_capture_target(
                            target_path,
                            false,
                            cap_eid,
                            button,
                        ));
                    }
                    None => {}
                }
            }
        }
    }
}
