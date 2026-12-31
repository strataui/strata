use super::super::*;

impl AppRuntime {
    /// Scrolls the innermost scroll container under (px, py) to the very top.
    pub fn scroll_to_top(&mut self, px: f32, py: f32) -> bool {
        self.cancel_active_scroll_motion();
        let matching_bars = self.matching_scrollbars_at(px, py);

        if let Some(bar) = matching_bars.into_iter().next_back() {
            let cur_y = bar.scroll_y;
            let dy = 0.0 - cur_y;
            if dy.abs() > 0.01 {
                self.last_scroll_interaction = Some(self.now());
                self.apply_scroll_delta_to_container(
                    &bar.path,
                    bar.is_id,
                    &bar.id,
                    0.0,
                    dy,
                    bar.max_scroll_y,
                    bar.available_travel,
                    bar.bounds.y,
                );
                return true;
            }
        }
        false
    }

    /// Scrolls the innermost scroll container under (px, py) to the very bottom.
    pub fn scroll_to_bottom(&mut self, px: f32, py: f32) -> bool {
        self.cancel_active_scroll_motion();
        let matching_bars = self.matching_scrollbars_at(px, py);

        if let Some(bar) = matching_bars.into_iter().next_back() {
            if bar.max_scroll_y > 0.0 {
                let cur_y = bar.scroll_y;
                let dy = bar.max_scroll_y - cur_y;
                if dy.abs() > 0.01 {
                    self.last_scroll_interaction = Some(self.now());
                    self.apply_scroll_delta_to_container(
                        &bar.path,
                        bar.is_id,
                        &bar.id,
                        bar.max_scroll_y,
                        dy,
                        bar.max_scroll_y,
                        bar.available_travel,
                        bar.bounds.y,
                    );
                    return true;
                }
            }
        }
        false
    }

    /// Returns the live `(scroll_left, scroll_top)` offset for a scrollable element `id`.
    pub fn scroll_offset_by_id(&self, id: &str) -> (f32, f32) {
        if let Some(off) = self.scroll_offsets_by_id.get(id) {
            return *off;
        }
        if let Some(bar) = self
            .active_scrollbars
            .iter()
            .find(|b| b.is_id && b.id == id)
        {
            return (0.0, bar.scroll_y);
        }
        strata_dom::get_scroll_offset(id)
    }

    /// Scrolls the scroll container with element `id` (or the primary scroll container if `id` is empty)
    /// to `(scroll_x, scroll_y)`, clamping to the container's maximum scroll bounds and firing `EventType::Scroll`.
    pub fn scroll_to_by_id(&mut self, id: &str, scroll_x: f32, scroll_y: f32) -> bool {
        self.cancel_active_scroll_motion();
        let target_path = if id.is_empty() {
            self.active_scrollbars
                .iter()
                .max_by(|a, b| {
                    (a.bounds.width * a.bounds.height)
                        .partial_cmp(&(b.bounds.width * b.bounds.height))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|b| b.path.clone())
        } else {
            self.active_scrollbars
                .iter()
                .find(|b| b.is_id && b.id == id)
                .map(|b| b.path.clone())
                .or_else(|| {
                    let mut buf = Vec::new();
                    Self::find_element_path_by_id(
                        &self.root_blueprint,
                        &self.layout_root,
                        id,
                        &mut buf,
                    )
                })
        };

        if let Some(path) = target_path {
            let (applied_x, applied_y) = self
                .applied_scroll_offsets
                .get(&path)
                .copied()
                .unwrap_or((0.0, 0.0));
            if let Some(node) = Self::get_layout_node(&self.layout_root, &path) {
                let is_scroll_x = matches!(
                    node.style.overflow_x,
                    strata_style::types::Overflow::Auto | strata_style::types::Overflow::Scroll
                );
                let is_scroll_y = matches!(
                    node.style.overflow_y,
                    strata_style::types::Overflow::Auto | strata_style::types::Overflow::Scroll
                );
                if is_scroll_x || is_scroll_y {
                    let (_, _, max_scroll_x, max_scroll_y) =
                        Self::compute_container_scroll_extents(node, applied_x, applied_y);
                    let clamped_x = if is_scroll_x {
                        scroll_x.clamp(0.0, max_scroll_x)
                    } else {
                        0.0
                    };
                    let clamped_y = if is_scroll_y {
                        scroll_y.clamp(0.0, max_scroll_y)
                    } else {
                        0.0
                    };
                    let dx = clamped_x - applied_x;
                    let dy = clamped_y - applied_y;
                    let is_id = !id.is_empty();
                    if is_id {
                        self.scroll_offsets_by_id
                            .insert(id.to_string(), (clamped_x, clamped_y));
                        strata_dom::hooks::set_live_scroll_offset(id, clamped_x, clamped_y);
                    }
                    if dx.abs() > 0.01 || dy.abs() > 0.01 {
                        self.last_scroll_interaction = Some(self.now());
                        self.apply_scroll_xy_delta_to_container(
                            &path, is_id, id, clamped_x, clamped_y, dx, dy,
                        );
                        return true;
                    }
                    return false;
                }
            }
        }

        if !id.is_empty() {
            let clamped_x = scroll_x.max(0.0);
            let clamped_y = scroll_y.max(0.0);
            self.scroll_offsets_by_id
                .insert(id.to_string(), (clamped_x, clamped_y));
            strata_dom::hooks::set_live_scroll_offset(id, clamped_x, clamped_y);
        }
        false
    }

    /// Scrolls the scroll container with element `id` (or the primary scroll container if `id` is empty) to the top.
    pub fn scroll_to_top_by_id(&mut self, id: &str) -> bool {
        if id.is_empty() {
            let (px, py) = self.last_mouse_pos;
            return self.scroll_to_top(px, py);
        }
        self.scroll_to_by_id(id, 0.0, 0.0)
    }

    /// Scrolls the scroll container with element `id` (or the primary scroll container if `id` is empty) to the bottom.
    pub fn scroll_to_bottom_by_id(&mut self, id: &str) -> bool {
        if id.is_empty() {
            let (px, py) = self.last_mouse_pos;
            return self.scroll_to_bottom(px, py);
        }
        if let Some(bar) = self
            .active_scrollbars
            .iter()
            .find(|b| b.is_id && b.id == id)
            .cloned()
        {
            return self.scroll_to_by_id(id, 0.0, bar.max_scroll_y);
        }
        false
    }

    pub(crate) fn find_element_path_by_id(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        target_id: &str,
        current_path: &mut Vec<usize>,
    ) -> Option<Vec<usize>> {
        if layout.element_id.as_deref() == Some(target_id) {
            return Some(current_path.clone());
        }
        if let NodeBlueprint::Element { attributes, .. } = blueprint {
            for attr in attributes {
                if let strata_dom::Attribute::Property { key, value } = attr {
                    if key == "id" && value == target_id {
                        return Some(current_path.clone());
                    }
                }
            }
        }
        for (idx, child_bp, child_layout) in Self::paired_blueprint_children(blueprint, layout) {
            current_path.push(idx);
            if let Some(found) =
                Self::find_element_path_by_id(child_bp, child_layout, target_id, current_path)
            {
                return Some(found);
            }
            current_path.pop();
        }
        None
    }

    /// Scrolls the nearest enclosing scroll container so that the descendant element with `target_id` is visible.
    pub fn scroll_into_view(&mut self, target_id: &str) -> bool {
        if target_id.is_empty() {
            return false;
        }
        let mut path_buf = Vec::new();
        let Some(target_path) = Self::find_element_path_by_id(
            &self.root_blueprint,
            &self.layout_root,
            target_id,
            &mut path_buf,
        ) else {
            return false;
        };

        let Some(target_box) =
            Self::get_layout_node(&self.layout_root, &target_path).map(|n| n.geometry.border_box)
        else {
            return false;
        };

        // Find the deepest active scrollbar that is a strict ancestor of `target_path`
        let ancestor_bar = self
            .active_scrollbars
            .iter()
            .filter(|b| target_path.len() > b.path.len() && target_path.starts_with(&b.path))
            .max_by_key(|b| b.path.len())
            .cloned();

        let Some(bar) = ancestor_bar else {
            return false;
        };

        let container_box = Self::get_layout_node(&self.layout_root, &bar.path)
            .map(|n| n.geometry.content_box)
            .unwrap_or(bar.bounds);

        let cur_y = bar.scroll_y;
        let new_y = if target_box.y < container_box.y {
            let dy = target_box.y - container_box.y;
            (cur_y + dy).clamp(0.0, bar.max_scroll_y)
        } else if target_box.y + target_box.height > container_box.y + container_box.height {
            let dy = (target_box.y + target_box.height) - (container_box.y + container_box.height);
            (cur_y + dy).clamp(0.0, bar.max_scroll_y)
        } else {
            cur_y
        };

        let dy = new_y - cur_y;
        if dy.abs() > 0.01 {
            self.cancel_active_scroll_motion();
            self.last_scroll_interaction = Some(self.now());
            self.apply_scroll_delta_to_container(
                &bar.path,
                bar.is_id,
                &bar.id,
                new_y,
                dy,
                bar.max_scroll_y,
                bar.available_travel,
                bar.bounds.y,
            );
            return true;
        }
        false
    }

    /// Drains and executes any programmatic scroll commands queued via `strata_dom::scroll_to`,
    /// `scroll_to_top`, `scroll_to_bottom`, or `scroll_into_view`.
    pub fn flush_pending_scroll_commands(&mut self) -> bool {
        if !strata_dom::hooks::has_pending_scroll_commands() {
            return false;
        }
        let cmds = strata_dom::hooks::take_pending_scroll_commands();
        let mut any_changed = false;
        for cmd in cmds {
            match cmd {
                strata_dom::ProgrammaticScrollCommand::ScrollTo { id, x, y } => {
                    if self.scroll_to_by_id(&id, x, y) {
                        any_changed = true;
                    }
                }
                strata_dom::ProgrammaticScrollCommand::ScrollToTop { id } => {
                    if self.scroll_to_top_by_id(&id) {
                        any_changed = true;
                    }
                }
                strata_dom::ProgrammaticScrollCommand::ScrollToBottom { id } => {
                    if self.scroll_to_bottom_by_id(&id) {
                        any_changed = true;
                    }
                }
                strata_dom::ProgrammaticScrollCommand::ScrollIntoView { target_id } => {
                    if self.scroll_into_view(&target_id) {
                        any_changed = true;
                    }
                }
            }
        }
        any_changed
    }
}
