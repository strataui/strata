use super::super::*;

impl AppRuntime {
    /// Resets the caret blink cycle so the insertion caret is immediately solid and visible.
    #[inline]
    pub fn reset_caret_blink(&mut self) {
        self.caret_blink_epoch = self.now();
        self.last_caret_blink_state = true;
    }

    /// Polls caret blink cycle at the current runtime clock and returns true if blink state toggled.
    #[inline]
    pub fn poll_caret_blink(&mut self) -> bool {
        let now = self.now();
        self.poll_caret_blink_at(now)
    }

    /// Polls caret blink cycle at an explicit monotonic `Instant` and returns true if blink state toggled.
    pub fn poll_caret_blink_at(&mut self, now: std::time::Instant) -> bool {
        if self.active_focus.is_none() {
            return false;
        }
        let elapsed_ms = now
            .saturating_duration_since(self.caret_blink_epoch)
            .as_millis();
        let is_blink_on = (elapsed_ms / 530).is_multiple_of(2);
        if is_blink_on != self.last_caret_blink_state {
            self.last_caret_blink_state = is_blink_on;
            true
        } else {
            false
        }
    }

    /// Returns `true` when the `<input>` identified by `(input_index, input_id, entity_id)`
    /// currently carries `type="password"` in `self.root_blueprint`.
    pub(crate) fn input_is_password(
        &self,
        input_index: usize,
        input_id: Option<&str>,
        entity_id: Option<strata_primitives::EntityId>,
    ) -> bool {
        let mut bp_counter = 0;
        let bp = entity_id
            .and_then(|eid| self.root_blueprint.find_by_entity_id(eid))
            .or_else(|| {
                Self::find_input_blueprint(
                    &self.root_blueprint,
                    input_index,
                    input_id,
                    &mut bp_counter,
                )
            });
        matches!(
            bp,
            Some(NodeBlueprint::Element { tag: Tag::Input, attributes, .. })
                if Self::is_password_input_attrs(attributes)
        )
    }

    /// Returns `true` when `active` currently points to an `<input type="password">`.
    pub(crate) fn active_input_is_password(&self, active: &ActiveInput) -> bool {
        self.input_is_password(
            active.input_index,
            active.input_id.as_deref(),
            active.entity_id,
        )
    }

    pub(crate) fn find_layout_for_focus<'a>(
        root_blueprint: &NodeBlueprint,
        layout_root: &'a LayoutNode,
        target_idx: usize,
        target_id: Option<&str>,
        entity_id: Option<strata_primitives::EntityId>,
    ) -> Option<&'a LayoutNode> {
        if let Some(eid) = entity_id {
            if let Some(found) = layout_root.find_by_entity_id(eid) {
                return Some(found);
            }
        }
        let mut current_idx = 0;
        Self::find_input_layout(
            root_blueprint,
            layout_root,
            target_idx,
            target_id,
            &mut current_idx,
        )
    }

    pub(crate) fn find_layout_for_focus_mut<'a>(
        root_blueprint: &NodeBlueprint,
        layout_root: &'a mut LayoutNode,
        target_idx: usize,
        target_id: Option<&str>,
        entity_id: Option<strata_primitives::EntityId>,
    ) -> Option<&'a mut LayoutNode> {
        if let Some(eid) = entity_id {
            if layout_root.find_by_entity_id(eid).is_some() {
                return layout_root.find_by_entity_id_mut(eid);
            }
        }
        let mut current_idx = 0;
        Self::find_input_layout_mut(
            root_blueprint,
            layout_root,
            target_idx,
            target_id,
            &mut current_idx,
        )
    }

    pub(crate) fn find_layout_path_for_focus(
        root_blueprint: &NodeBlueprint,
        layout_root: &LayoutNode,
        target_idx: usize,
        target_id: Option<&str>,
        entity_id: Option<strata_primitives::EntityId>,
    ) -> Option<Vec<usize>> {
        fn find_by_entity_path(
            node: &LayoutNode,
            eid: strata_primitives::EntityId,
            path: &mut Vec<usize>,
            depth: usize,
        ) -> bool {
            if depth >= 256 {
                return false;
            }
            if node.entity_id == eid {
                return true;
            }
            for (i, child) in node.children.iter().enumerate() {
                path.push(i);
                if find_by_entity_path(child, eid, path, depth + 1) {
                    return true;
                }
                path.pop();
            }
            false
        }

        if let Some(eid) = entity_id {
            let mut path = Vec::new();
            if find_by_entity_path(layout_root, eid, &mut path, 0) {
                return Some(path);
            }
        }

        fn find_by_bp_path(
            blueprint: &NodeBlueprint,
            layout: &LayoutNode,
            target_idx: usize,
            target_id: Option<&str>,
            counter: &mut usize,
            path: &mut Vec<usize>,
            depth: usize,
        ) -> bool {
            if depth >= 256 {
                return false;
            }
            match blueprint {
                NodeBlueprint::Element {
                    tag,
                    attributes,
                    children,
                    ..
                } => {
                    if matches!(tag, Tag::Input | Tag::Textarea) {
                        let this_idx = *counter;
                        *counter += 1;
                        if AppRuntime::input_blueprint_matches_target(
                            attributes, this_idx, target_idx, target_id,
                        ) {
                            return true;
                        }
                    }
                    let mut flat = Vec::new();
                    for c in children {
                        AppRuntime::flatten_blueprints(c, &mut flat);
                    }
                    for (i, (&child_bp, child_layout)) in
                        flat.iter().zip(layout.children.iter()).enumerate()
                    {
                        path.push(i);
                        if find_by_bp_path(
                            child_bp,
                            child_layout,
                            target_idx,
                            target_id,
                            counter,
                            path,
                            depth + 1,
                        ) {
                            return true;
                        }
                        path.pop();
                    }
                    false
                }
                NodeBlueprint::Fragment(children) => {
                    let mut flat = Vec::new();
                    for c in children {
                        AppRuntime::flatten_blueprints(c, &mut flat);
                    }
                    for (i, (&child_bp, child_layout)) in
                        flat.iter().zip(layout.children.iter()).enumerate()
                    {
                        path.push(i);
                        if find_by_bp_path(
                            child_bp,
                            child_layout,
                            target_idx,
                            target_id,
                            counter,
                            path,
                            depth + 1,
                        ) {
                            return true;
                        }
                        path.pop();
                    }
                    false
                }
                _ => false,
            }
        }

        let mut counter = 0;
        let mut path = Vec::new();
        if find_by_bp_path(
            root_blueprint,
            layout_root,
            target_idx,
            target_id,
            &mut counter,
            &mut path,
            0,
        ) {
            Some(path)
        } else {
            None
        }
    }

    /// Reconciles controlled `value` prop updates from the latest blueprint into the currently
    /// focused input's live `TextInputState`, clamping cursor/selection/scroll offsets whenever
    /// the host updates the `value` prop (including programmatic `value=""` clears after submit)
    /// while leaving uncontrolled static `value` props untouched.
    ///
    /// Returns `true` if the focused input's text buffer changed as a result of prop sync.
    pub(crate) fn reconcile_active_input_from_blueprint(&mut self) -> bool {
        let Some(ref active) = self.active_focus else {
            self.active_input_last_prop_value = None;
            return false;
        };
        let target_idx = active.input_index;
        let target_id = active.input_id.clone();
        let target_entity_id = active.entity_id;

        let Some(target) = Self::find_input_target_for_focus(
            &self.root_blueprint,
            &self.layout_root,
            target_idx,
            target_id.as_deref(),
            target_entity_id,
        ) else {
            if let Some(active) = self.active_focus.take() {
                let key = active
                    .input_id
                    .clone()
                    .unwrap_or_else(|| format!("input:{}", active.input_index));
                self.input_states.insert(key.clone(), active.state.clone());
                if let Some(prev_prop) = self.active_input_last_prop_value.take() {
                    self.input_last_prop_values.insert(key, prev_prop);
                }
                self.drag_selection_active = false;
                if let Some(ref blur_cb) = active.on_blur {
                    blur_cb(strata_dom::Event::new(strata_dom::EventType::Blur));
                }
            }
            self.current_focus_path = None;
            return false;
        };

        let mut text_reconciled = false;
        if let Some(ref mut active) = self.active_focus {
            active.input_index = target.input_index;
            if target.entity_id.is_some() {
                active.entity_id = target.entity_id;
            }
            active.on_input = target.on_input;
            active.on_change = target.on_change;
            active.on_submit = target.on_submit;
            active.on_blur = target.on_blur;

            if target.has_value_prop {
                match self.active_input_last_prop_value.as_ref() {
                    Some(last_prop) if last_prop != &target.current_value => {
                        let new_val = target.current_value;
                        self.active_input_last_prop_value = Some(new_val.clone());
                        if active.state.text.get() != new_val {
                            let new_char_len = new_val.chars().count();
                            active.state.text.set(new_val);
                            let clamped_cursor = active.state.cursor_index.get().min(new_char_len);
                            active.state.cursor_index.set(clamped_cursor);
                            if let Some(anchor) = active.state.selection_anchor.get() {
                                let clamped_anchor = anchor.min(new_char_len);
                                if new_char_len == 0 || clamped_anchor == clamped_cursor {
                                    active.state.selection_anchor.set(None);
                                } else {
                                    active.state.selection_anchor.set(Some(clamped_anchor));
                                }
                            }
                            if new_char_len == 0 {
                                active.state.scroll_x.set(0.0);
                                active.state.scroll_y.set(0.0);
                            }
                            text_reconciled = true;
                        }
                    }
                    Some(_) => {}
                    None => {
                        self.active_input_last_prop_value = Some(target.current_value);
                    }
                }
            }
        }

        text_reconciled
    }

    /// Synchronizes the active focused text input's live buffer, clamped scroll offset,
    /// and styling into the layout tree without snapping a multiline `<textarea>` back to
    /// the caret (preserving manual wheel/scrollbar scrolling across paints and view updates).
    pub fn sync_active_input_layout(&mut self) {
        self.sync_active_input_layout_inner(false);
    }

    /// Synchronizes the active focused text input's live buffer and styling into the layout
    /// tree and scrolls the caret into view (used on typing, edits, and caret navigation).
    pub(crate) fn sync_active_input_layout_and_scroll_caret(&mut self) {
        self.sync_active_input_layout_inner(true);
    }

    fn sync_active_input_layout_inner(&mut self, scroll_caret_into_view: bool) {
        let Some(ref active) = self.active_focus else {
            return;
        };
        let target_idx = active.input_index;
        let target_id = active.input_id.clone();
        let target_entity_id = active.entity_id;
        let is_multiline = active.is_multiline;
        let is_password = !is_multiline
            && self.input_is_password(target_idx, target_id.as_deref(), target_entity_id);
        let text_val = active.state.text.get();
        let cursor_idx = active.state.cursor_index.get();
        let prev_scroll_x = active.state.scroll_x.get();
        let prev_scroll_y = active.state.scroll_y.get();
        let focus_path = if is_multiline {
            Self::find_layout_path_for_focus(
                &self.root_blueprint,
                &self.layout_root,
                target_idx,
                target_id.as_deref(),
                target_entity_id,
            )
        } else {
            None
        };

        let layout_match = Self::find_layout_for_focus_mut(
            &self.root_blueprint,
            &mut self.layout_root,
            target_idx,
            target_id.as_deref(),
            target_entity_id,
        );

        let mut next_scroll_x = 0.0f32;
        let mut next_scroll_y = prev_scroll_y.max(0.0);
        let mut multiline_max_scroll: Option<f32> = None;
        if let Some(layout) = layout_match {
            let is_mono = strata_layout::is_monospace_family(layout.style.font_family);
            if !text_val.is_empty() {
                let display_val = if is_password {
                    Self::mask_password_text(&text_val)
                } else {
                    text_val
                };
                layout.text = Some(display_val.clone());
                if let Some(c) = layout.style.caret_color {
                    layout.style.color = c;
                }
                if is_multiline {
                    let viewport_h = layout.geometry.content_box.height;
                    if viewport_h > 0.0 {
                        let (lines, line_step) = Self::layout_visual_lines(
                            &display_val,
                            layout.geometry.content_box.width,
                            layout.style.font_size,
                            layout.style.line_height,
                            is_mono,
                            layout.style.font_family,
                        );
                        let total_h = lines.len().max(1) as f32 * line_step;
                        let max_scroll = (total_h - viewport_h).max(0.0);
                        multiline_max_scroll = Some(max_scroll);
                        next_scroll_y = if scroll_caret_into_view {
                            let line_idx = Self::visual_line_index_for_cursor(&lines, cursor_idx);
                            let cursor_y = lines.get(line_idx).map(|l| l.y).unwrap_or(0.0);
                            Self::compute_multiline_scroll_y(
                                cursor_y,
                                line_step,
                                total_h,
                                viewport_h,
                                prev_scroll_y,
                            )
                        } else {
                            prev_scroll_y.clamp(0.0, max_scroll)
                        };
                    } else {
                        next_scroll_y = prev_scroll_y.max(0.0);
                    }
                    layout.geometry.scroll_offset.x = 0.0;
                    layout.geometry.scroll_offset.y = next_scroll_y;
                } else {
                    let (tw, th) = strata_layout::text::measure_text_bounds_with_family(
                        &display_val,
                        layout.style.font_size,
                        layout.style.line_height,
                        None,
                        is_mono,
                        layout.style.font_family,
                    );
                    if layout.geometry.content_box.width <= 0.0 {
                        layout.geometry.content_box.width = tw;
                    }
                    layout.geometry.content_box.height = th.max(layout.geometry.content_box.height);
                    let (_, computed_scroll_x, _) = Self::compute_input_text_metrics(
                        &display_val,
                        cursor_idx,
                        prev_scroll_x,
                        layout.geometry.content_box.width,
                        layout.style.text_align,
                        layout.style.font_size,
                        layout.style.line_height,
                        is_mono,
                        layout.style.font_family,
                    );
                    next_scroll_x = computed_scroll_x;
                    next_scroll_y = 0.0;
                    layout.geometry.scroll_offset.x = next_scroll_x;
                    layout.geometry.scroll_offset.y = 0.0;
                }
            } else {
                next_scroll_y = 0.0;
                if is_multiline && layout.geometry.content_box.height > 0.0 {
                    multiline_max_scroll = Some(0.0);
                }
                layout.geometry.scroll_offset.x = 0.0;
                layout.geometry.scroll_offset.y = 0.0;
                let mut ph = None;
                let mut bp_counter = 0;
                let bp_match = if let Some(eid) = target_entity_id {
                    self.root_blueprint.find_by_entity_id(eid)
                } else {
                    None
                };
                let bp_match = bp_match.or_else(|| {
                    Self::find_input_blueprint(
                        &self.root_blueprint,
                        target_idx,
                        target_id.as_deref(),
                        &mut bp_counter,
                    )
                });
                if let Some(bp) = bp_match {
                    if let NodeBlueprint::Element { attributes, .. } = bp {
                        for attr in attributes {
                            if let strata_dom::Attribute::Property { key, value } = attr {
                                if key == "placeholder" && !value.is_empty() {
                                    ph = Some(value.clone());
                                }
                            }
                        }
                    }
                }
                if let Some(ph_str) = ph {
                    layout.text = Some(ph_str);
                    layout.style.color = strata_style::types::Color::new(140, 145, 155, 255);
                } else {
                    layout.text = Some(String::new());
                }
            }
        } else if !is_multiline {
            next_scroll_y = 0.0;
        }

        if let Some(ref active) = self.active_focus {
            active.state.scroll_x.set(next_scroll_x);
            active.state.scroll_y.set(next_scroll_y);
        }

        if is_multiline {
            if let (Some(path), Some(max_scroll)) = (focus_path, multiline_max_scroll) {
                if scroll_caret_into_view
                    && (next_scroll_y - prev_scroll_y).abs() > 0.01
                    && self.active_smooth_scroll.as_ref().is_some_and(|t| {
                        if t.is_id {
                            target_id
                                .as_deref()
                                .is_some_and(|id| !id.is_empty() && id == t.container_id)
                                || t.container_path == path
                        } else {
                            t.container_path == path
                        }
                    })
                {
                    self.active_smooth_scroll = None;
                }
                if let Some(ref id) = target_id {
                    if !id.is_empty() {
                        self.scroll_offsets_by_id
                            .insert(id.clone(), (0.0, next_scroll_y));
                        strata_dom::hooks::set_live_scroll_offset(id, 0.0, next_scroll_y);
                    }
                }
                self.scroll_offsets
                    .insert(path.clone(), (0.0, next_scroll_y));
                if next_scroll_y > 0.0 {
                    self.applied_scroll_offsets
                        .insert(path.clone(), (0.0, next_scroll_y));
                } else {
                    self.applied_scroll_offsets.remove(&path);
                }

                // Keep the `<textarea>`'s interactive scrollbar synchronized when edits change
                // content height or caret navigation scrolls the textarea.
                let bar_idx = self.active_scrollbars.iter().position(|b| {
                    b.path == path
                        || target_id
                            .as_deref()
                            .is_some_and(|id| !id.is_empty() && b.is_id && b.id == id)
                });
                let needs_rebuild = match bar_idx {
                    Some(idx) => {
                        let bar = &mut self.active_scrollbars[idx];
                        if (bar.max_scroll_y - max_scroll).abs() > 0.5 {
                            true
                        } else {
                            let clamped = next_scroll_y.clamp(0.0, bar.max_scroll_y);
                            bar.scroll_y = clamped;
                            bar.thumb_bounds.y =
                                if bar.max_scroll_y > 0.0 && bar.available_travel > 0.0 {
                                    bar.track_bounds.y
                                        + (clamped / bar.max_scroll_y) * bar.available_travel
                                } else {
                                    bar.track_bounds.y
                                };
                            false
                        }
                    }
                    None => max_scroll > 0.0,
                };
                if needs_rebuild {
                    self.rebuild_active_scrollbars();
                }
            }
        }
        self.update_gtk_ime_location();
    }
}
