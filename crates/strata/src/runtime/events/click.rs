//! Pending click tracking, click/auxclick/dblclick synthesis, and context menu dispatch.

use super::super::*;
use super::{blueprint_explicit_key, blueprint_nonempty_attr};

impl AppRuntime {
    /// Records the press target and coordinates on `MouseDown` so `onclick` / `onauxclick`
    /// fires on `MouseUp` when the pointer releases on the same target (or shared clickable
    /// ancestor) within drag tolerance.
    pub(crate) fn record_pending_click(&mut self, button: i16, px: f32, py: f32) {
        let down_path = Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py);
        let (clickable_entity, clickable_id, clickable_key) = down_path
            .as_ref()
            .and_then(|path| {
                let chain =
                    Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, path);
                chain.iter().rev().find_map(|(bp, layout)| {
                    let has_click = matches!(
                        bp,
                        NodeBlueprint::Element { attributes, .. }
                            if attributes.iter().any(|a| matches!(
                                a,
                                strata_dom::Attribute::EventListener {
                                    event: strata_dom::EventType::Click
                                        | strata_dom::EventType::AuxClick,
                                    ..
                                }
                            ))
                    );
                    if has_click {
                        Some((
                            layout.entity_id.is_valid().then_some(layout.entity_id),
                            blueprint_nonempty_attr(bp, "id").map(str::to_string),
                            blueprint_explicit_key(bp),
                        ))
                    } else {
                        None
                    }
                })
            })
            .unwrap_or((None, None, None));
        let (down_target_id, down_target_key) = down_path
            .as_ref()
            .and_then(|path| {
                let chain =
                    Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, path);
                chain
                    .iter()
                    .rev()
                    .find(|(bp, _)| matches!(bp, NodeBlueprint::Element { .. }))
                    .map(|(bp, _)| {
                        (
                            blueprint_nonempty_attr(bp, "id").map(str::to_string),
                            blueprint_explicit_key(bp),
                        )
                    })
            })
            .unwrap_or((None, None));
        self.pending_click = Some(PendingMouseClick {
            button,
            down_x: px,
            down_y: py,
            down_path,
            clickable_entity,
            clickable_id,
            clickable_key,
            down_target_id,
            down_target_key,
            dragged: false,
        });
    }

    /// Marks the active click candidate as dragged if pointer travel exceeds click drag tolerance.
    pub(crate) fn mark_pending_click_dragged_if_moved(&mut self, px: f32, py: f32) {
        let drag_threshold = if self.click_slop_px > 0.0 {
            self.click_slop_px
        } else {
            CLICK_DRAG_TOLERANCE_PX
        };
        if let Some(ref mut pending) = self.pending_click {
            if !pending.dragged
                && (px - pending.down_x).hypot(py - pending.down_y) > drag_threshold
            {
                pending.dragged = true;
            }
        }
    }

    /// Cancels any pending click candidate (e.g. when a drag starts or the cursor leaves the window).
    pub(crate) fn cancel_pending_click(&mut self) {
        self.pending_click = None;
    }

    /// Returns `true` when an active drag gesture (scrollbar drag, DOM drag-and-drop, or
    /// non-empty text selection drag) should suppress `onclick` on `MouseUp`.
    pub(crate) fn is_pointer_drag_suppressing_click(&self) -> bool {
        if self.scrollbar_drag.is_some() {
            return true;
        }
        if self.active_dom_drag.as_ref().is_some_and(|d| d.started) {
            return true;
        }
        if self.drag_selection_active
            && self.active_focus.as_ref().is_some_and(|a| {
                a.state
                    .selection_anchor
                    .get()
                    .is_some_and(|anc| anc != a.state.cursor_index.get())
            })
        {
            return true;
        }
        false
    }

    /// Completes a click on `MouseUp` if the matching `MouseDown` started and ended within
    /// drag tolerance on the same target or a shared clickable ancestor.
    pub(crate) fn dispatch_click_on_mouse_up(
        &mut self,
        button: i16,
        px: f32,
        py: f32,
        suppressed_by_drag: bool,
    ) -> bool {
        let Some(pending) = self.pending_click.take() else {
            return false;
        };
        let drag_threshold = if self.click_slop_px > 0.0 {
            self.click_slop_px
        } else {
            CLICK_DRAG_TOLERANCE_PX
        };
        let travel = (px - pending.down_x).hypot(py - pending.down_y);
        if suppressed_by_drag
            || pending.button != button
            || pending.dragged
            || travel > drag_threshold
        {
            return false;
        }
        let Some(ref down_path) = pending.down_path else {
            return false;
        };
        let up_path = Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py);

        // If an `onmousedown` rebuild shifted a sibling index before `MouseUp`, recover the
        // clickable ancestor via its surviving `EntityId`, explicit `id`, or `key`.
        let recovered_path = self.recover_pending_click_path(&pending, up_path.as_deref());

        // If the clickable ancestor that received `MouseDown` had an explicit identity and is
        // no longer present in the tree, do not fire `onclick` on a replacement element.
        if (pending.clickable_id.is_some() || pending.clickable_key.is_some())
            && recovered_path.is_none()
        {
            return false;
        }

        let Some(dispatch_path) = self.resolve_pending_click_dispatch_path(
            &pending,
            down_path,
            up_path.as_deref(),
            recovered_path.as_deref(),
        ) else {
            return false;
        };

        if recovered_path.is_none()
            && (pending.down_target_id.is_some() || pending.down_target_key.is_some())
            && dispatch_path == *down_path
        {
            let chain = Self::resolve_chain_for_path(
                &self.root_blueprint,
                &self.layout_root,
                &dispatch_path,
            );
            let Some((cur_el, _)) = chain
                .iter()
                .rev()
                .find(|(bp, _)| matches!(bp, NodeBlueprint::Element { .. }))
            else {
                return false;
            };
            if pending.down_target_id.is_some()
                && blueprint_nonempty_attr(cur_el, "id") != pending.down_target_id.as_deref()
            {
                return false;
            }
            if pending.down_target_key.is_some()
                && blueprint_explicit_key(cur_el) != pending.down_target_key
            {
                return false;
            }
        }

        if button == 0 {
            self.dispatch_bubbling_event_from_path(
                strata_dom::EventType::Click,
                &dispatch_path,
                px,
                py,
                button,
                1,
                |_| {},
            )
            .handled
        } else {
            let aux_handled = self
                .dispatch_bubbling_event_from_path(
                    strata_dom::EventType::AuxClick,
                    &dispatch_path,
                    px,
                    py,
                    button,
                    1,
                    |_| {},
                )
                .handled;
            if aux_handled {
                return true;
            }
            self.dispatch_bubbling_event_from_path(
                strata_dom::EventType::Click,
                &dispatch_path,
                px,
                py,
                button,
                1,
                |_| {},
            )
            .handled
        }
    }

    fn recover_pending_click_path(
        &self,
        pending: &PendingMouseClick,
        up_path: Option<&[usize]>,
    ) -> Option<Vec<usize>> {
        pending
            .clickable_entity
            .and_then(|eid| self.layout_root.find_path_by_entity_id(eid))
            .or_else(|| {
                pending.clickable_id.as_deref().and_then(|id| {
                    let matches = self.collect_matching_layout_paths(|bp, _| {
                        blueprint_nonempty_attr(bp, "id") == Some(id)
                    });
                    if let Some(up) = up_path {
                        if let Some(p) = matches.iter().find(|p| up.starts_with(p)) {
                            return Some(p.clone());
                        }
                    }
                    if matches.len() == 1 {
                        matches.into_iter().next()
                    } else {
                        None
                    }
                })
            })
            .or_else(|| {
                pending
                    .clickable_key
                    .as_ref()
                    .and_then(|(key_attr, key_val)| {
                        let matches = self.collect_matching_layout_paths(|bp, _| {
                            blueprint_nonempty_attr(bp, key_attr) == Some(key_val.as_str())
                        });
                        if let Some(up) = up_path {
                            if let Some(p) = matches.iter().find(|p| up.starts_with(p)) {
                                return Some(p.clone());
                            }
                        }
                        if matches.len() == 1 {
                            matches.into_iter().next()
                        } else {
                            None
                        }
                    })
            })
    }

    fn resolve_pending_click_dispatch_path(
        &self,
        pending: &PendingMouseClick,
        down_path: &[usize],
        up_path: Option<&[usize]>,
        recovered_path: Option<&[usize]>,
    ) -> Option<Vec<usize>> {
        if self.click_slop_px > 0.0 {
            // Within `click_slop_px`, preserve the original `MouseDown` target even if
            // micro-jitter moved the cursor slightly past the element's edge.
            if let Some(up) = up_path {
                let common_len = down_path
                    .iter()
                    .zip(up.iter())
                    .take_while(|(a, b)| a == b)
                    .count();
                let mut path = down_path[..common_len].to_vec();
                if let Some(ent_path) = recovered_path {
                    if ent_path.len() > path.len() {
                        path = ent_path.to_vec();
                    }
                } else if pending.clickable_entity.is_none()
                    && down_path.len() > path.len()
                    && !Self::resolve_chain_for_path(
                        &self.root_blueprint,
                        &self.layout_root,
                        down_path,
                    )
                    .is_empty()
                {
                    path = down_path.to_vec();
                }
                Some(path)
            } else if let Some(ent_path) = recovered_path {
                Some(ent_path.to_vec())
            } else if pending.clickable_entity.is_none()
                && !Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, down_path)
                    .is_empty()
            {
                Some(down_path.to_vec())
            } else {
                None
            }
        } else {
            // Strict W3C UI Events LCA mode (`click_slop_px == 0.0`): click dispatches on
            // the lowest common inclusive ancestor of the MouseDown and MouseUp targets.
            let up = up_path?;
            let common_len = down_path
                .iter()
                .zip(up.iter())
                .take_while(|(a, b)| a == b)
                .count();
            let mut path = down_path[..common_len].to_vec();
            if let Some(ent_path) = recovered_path {
                if up.starts_with(ent_path) && ent_path.len() > path.len() {
                    path = ent_path.to_vec();
                }
            }
            Some(path)
        }
    }

    /// Dispatches a pointer click event at (x, y) coordinates into the application blueprint tree.
    /// Returns true if an event listener was invoked.
    pub fn dispatch_click(&self, px: f32, py: f32) -> bool {
        self.dispatch_mouse_click(px, py, 0, 1)
    }

    /// Dispatches a mouse click event with specific button (0 = Left, 1 = Middle, 2 = Right) and detail,
    /// bubbling from the hit target up its ancestor chain and honoring `stop_propagation()`.
    pub fn dispatch_mouse_click(&self, px: f32, py: f32, button: i16, detail: i32) -> bool {
        if button == 0 {
            self.dispatch_bubbling_event_at(
                strata_dom::EventType::Click,
                px,
                py,
                button,
                detail,
                |_| {},
            )
            .0
        } else {
            let (aux_handled, _) = self.dispatch_bubbling_event_at(
                strata_dom::EventType::AuxClick,
                px,
                py,
                button,
                detail,
                |_| {},
            );
            if aux_handled {
                return true;
            }
            // Fallback to Click listener if AuxClick had no explicit listener on the ancestor chain
            self.dispatch_bubbling_event_at(
                strata_dom::EventType::Click,
                px,
                py,
                button,
                detail,
                |_| {},
            )
            .0
        }
    }

    /// Dispatches a standard W3C `dblclick` event at (x, y) coordinates, bubbling from the
    /// hit target up its ancestor chain and honoring `stop_propagation()`.
    pub fn dispatch_dblclick(&self, px: f32, py: f32) -> bool {
        self.dispatch_bubbling_event_at(strata_dom::EventType::DblClick, px, py, 0, 2, |_| {})
            .0
    }

    /// Dispatches a W3C `contextmenu` event at (x, y), bubbling from the hit target up its
    /// ancestor chain and honoring `stop_propagation()`. Returns false when nothing listens,
    /// leaving platform default behavior untouched.
    pub fn dispatch_context_menu(&self, px: f32, py: f32) -> bool {
        if self
            .last_pointer_down_dismissed_transient_backdrop
            .replace(false)
        {
            if let Some(target_path) = Self::hit_test_node_path_skipping_backdrops(
                &self.root_blueprint,
                &self.layout_root,
                px,
                py,
            ) {
                return self
                    .dispatch_bubbling_event_from_path(
                        strata_dom::EventType::ContextMenu,
                        &target_path,
                        px,
                        py,
                        2,
                        1,
                        |_| {},
                    )
                    .handled;
            }
            return false;
        }
        self.dispatch_bubbling_event_at(strata_dom::EventType::ContextMenu, px, py, 2, 1, |_| {})
            .0
    }
}
