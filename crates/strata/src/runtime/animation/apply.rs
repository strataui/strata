use super::super::*;

impl AppRuntime {
    /// Restores the true post-cascade base styles from `self.base_node_styles` back onto
    /// `self.layout_root` and clears in-flight collapse-lock overrides so incremental
    /// reconciliation and subsequent animation syncs diff and reuse real target styles rather
    /// than in-flight interpolated values.
    pub(crate) fn restore_base_styles_to_layout_tree(&mut self) {
        if self.base_node_styles.is_empty() && self.inherited_color_bases.is_empty() {
            return;
        }
        let mut path = Vec::new();
        Self::restore_base_styles_rec(
            &mut self.layout_root,
            &mut path,
            &self.path_node_ids,
            &self.base_node_styles,
            &self.inherited_color_bases,
        );
        self.inherited_color_bases.clear();
    }

    fn restore_base_styles_rec(
        node: &mut LayoutNode,
        path: &mut Vec<usize>,
        path_node_ids: &std::collections::HashMap<Vec<usize>, u64>,
        base_styles: &std::collections::HashMap<u64, ComputedStyle>,
        inherited_color_bases: &std::collections::HashMap<u64, strata_style::types::Color>,
    ) {
        let node_id = path_node_ids
            .get(path)
            .copied()
            .unwrap_or_else(|| path_to_node_id(path));
        if let Some(base) = base_styles.get(&node_id) {
            node.style = base.clone();
        } else if let Some(&orig_color) = inherited_color_bases.get(&node_id) {
            node.style.color = orig_color;
        }
        node.transition_layout_width_px = None;
        node.transition_layout_height_px = None;
        for (idx, child) in node.children.iter_mut().enumerate() {
            path.push(idx);
            Self::restore_base_styles_rec(
                child,
                path,
                path_node_ids,
                base_styles,
                inherited_color_bases,
            );
            path.pop();
        }
    }

    /// Updates `base_node_styles` and `previous_node_styles` for a restyled non-transitioning
    /// subtree so subsequent `apply_animations_to_layout_tree` / `restore_base_styles_to_layout_tree`
    /// passes preserve the newly cascaded hover/interaction styles while unrelated animations run.
    pub(crate) fn sync_subtree_base_styles(&mut self, subtree_path: &[usize]) {
        let mut node_opt: Option<&LayoutNode> = Some(&self.layout_root);
        for &idx in subtree_path {
            node_opt = node_opt.and_then(|n| n.children.get(idx));
        }
        let Some(subtree_root) = node_opt else {
            return;
        };
        let mut path = subtree_path.to_vec();
        Self::sync_subtree_base_styles_rec(
            subtree_root,
            &mut path,
            &self.path_node_ids,
            &mut self.base_node_styles,
            &mut self.inherited_color_bases,
            &mut self.previous_node_styles,
        );
    }

    fn sync_subtree_base_styles_rec(
        node: &LayoutNode,
        path: &mut Vec<usize>,
        path_node_ids: &std::collections::HashMap<Vec<usize>, u64>,
        base_node_styles: &mut std::collections::HashMap<u64, ComputedStyle>,
        inherited_color_bases: &mut std::collections::HashMap<u64, strata_style::types::Color>,
        previous_node_styles: &mut std::collections::HashMap<u64, ComputedStyle>,
    ) {
        let node_id = path_node_ids
            .get(path)
            .copied()
            .unwrap_or_else(|| path_to_node_id(path));
        if base_node_styles.contains_key(&node_id) {
            let s = node.style.clone();
            previous_node_styles.insert(node_id, s.clone());
            base_node_styles.insert(node_id, s);
        } else if let Some(c) = inherited_color_bases.get_mut(&node_id) {
            *c = node.style.color;
        }
        for (idx, child) in node.children.iter().enumerate() {
            path.push(idx);
            Self::sync_subtree_base_styles_rec(
                child,
                path,
                path_node_ids,
                base_node_styles,
                inherited_color_bases,
                previous_node_styles,
            );
            path.pop();
        }
    }

    /// Applies active transition and animation values directly onto the layout tree.
    pub fn apply_animations_to_layout_tree(&mut self) {
        let has_anims = self.transition_manager.has_active_transitions()
            || self.animation_manager.has_active_animations();
        if !has_anims && !self.had_active_animations {
            return;
        }
        self.had_active_animations = has_anims;

        let mut path = Vec::new();
        Self::apply_animations_rec(
            &mut self.layout_root,
            &mut path,
            &self.path_node_ids,
            &self.base_node_styles,
            &mut self.inherited_color_bases,
            &self.transition_manager,
            &self.animation_manager,
            None,
            (self.viewport_width, self.viewport_height),
            (self.viewport_width, self.viewport_height),
        );
        if !has_anims {
            self.inherited_color_bases.clear();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_animations_rec(
        node: &mut LayoutNode,
        path: &mut Vec<usize>,
        path_node_ids: &std::collections::HashMap<Vec<usize>, u64>,
        base_styles: &std::collections::HashMap<u64, ComputedStyle>,
        inherited_color_bases: &mut std::collections::HashMap<u64, strata_style::types::Color>,
        transition_manager: &strata_style::transition::TransitionManager,
        animation_manager: &strata_style::animation::AnimationManager,
        inherited_color_override: Option<(strata_style::types::Color, strata_style::types::Color)>,
        parent_size: (f32, f32),
        viewport_size: (f32, f32),
    ) {
        let node_id = path_node_ids
            .get(path)
            .copied()
            .unwrap_or_else(|| path_to_node_id(path));
        let in_base_styles = if let Some(base) = base_styles.get(&node_id) {
            node.style = base.clone();
            true
        } else {
            if let Some(&orig_color) = inherited_color_bases.get(&node_id) {
                node.style.color = orig_color;
            }
            false
        };
        let own_base_color = node.style.color;
        if let Some((anc_base_color, anc_anim_color)) = inherited_color_override {
            if own_base_color == anc_base_color {
                if !in_base_styles {
                    inherited_color_bases.insert(node_id, own_base_color);
                }
                node.style.color = anc_anim_color;
            }
        }
        transition_manager.apply_to_style(node_id, &mut node.style);
        animation_manager.apply_to_style(node_id, &mut node.style);
        node.active_transitions = transition_manager.has_node_transitions(node_id);

        let (lock_w, lock_h) = transition_manager.active_collapse_lock_dimensions(
            node_id,
            parent_size.0,
            parent_size.1,
            viewport_size.0,
            viewport_size.1,
            node.style.font_size,
        );
        node.transition_layout_width_px = lock_w;
        node.transition_layout_height_px = lock_h;

        let next_color_override = if node.style.color != own_base_color {
            Some((own_base_color, node.style.color))
        } else {
            None
        };

        let child_parent_w = lock_w.unwrap_or(node.geometry.content_box.width).max(0.0);
        let child_parent_h = lock_h.unwrap_or(node.geometry.content_box.height).max(0.0);
        let child_parent = if child_parent_w > 0.0 || child_parent_h > 0.0 {
            (child_parent_w, child_parent_h)
        } else {
            parent_size
        };

        for (idx, child) in node.children.iter_mut().enumerate() {
            path.push(idx);
            Self::apply_animations_rec(
                child,
                path,
                path_node_ids,
                base_styles,
                inherited_color_bases,
                transition_manager,
                animation_manager,
                next_color_override,
                child_parent,
                viewport_size,
            );
            path.pop();
        }
    }

    /// Evaluates all active scroll-driven animations based on current container scroll positions.
    pub fn evaluate_scroll_animations(
        &mut self,
        anim_events: &mut Vec<strata_style::animation::AnimationLifecycleEvent>,
    ) {
        for (node_id, path) in &self.node_paths {
            if let Some(style) = self.base_node_styles.get(node_id) {
                for anim in &style.animations {
                    match &anim.timeline {
                        strata_style::AnimationTimeline::Scroll(src, _axis) => {
                            let scroll_progress = match src {
                                strata_style::ScrollTimelineSource::Root => self
                                    .active_scrollbars
                                    .iter()
                                    .max_by(|a, b| {
                                        (a.bounds.width * a.bounds.height)
                                            .partial_cmp(&(b.bounds.width * b.bounds.height))
                                            .unwrap_or(std::cmp::Ordering::Equal)
                                    })
                                    .map(|b| {
                                        if b.max_scroll_y > 0.0 {
                                            (b.scroll_y / b.max_scroll_y).clamp(0.0, 1.0)
                                        } else {
                                            0.0
                                        }
                                    })
                                    .unwrap_or(0.0),
                                strata_style::ScrollTimelineSource::Nearest
                                | strata_style::ScrollTimelineSource::SelfNode => {
                                    let mut p = 0.0;
                                    let mut check_path = path.clone();
                                    while !check_path.is_empty() {
                                        if let Some((_, sy)) = self.scroll_offsets.get(&check_path)
                                        {
                                            if let Some(bar) = self
                                                .active_scrollbars
                                                .iter()
                                                .find(|b| b.path == check_path)
                                            {
                                                if bar.max_scroll_y > 0.0 {
                                                    p = (*sy / bar.max_scroll_y).clamp(0.0, 1.0);
                                                    break;
                                                }
                                            }
                                        }
                                        check_path.pop();
                                    }
                                    p
                                }
                            };
                            anim_events.extend(self.animation_manager.step_node_scroll_progress(
                                *node_id,
                                scroll_progress,
                                style,
                            ));
                        }
                        strata_style::AnimationTimeline::View(_axis, _start, _end) => {
                            let p = 0.5;
                            anim_events.extend(
                                self.animation_manager
                                    .step_node_scroll_progress(*node_id, p, style),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// Evaluates scroll-driven animations synchronously during container scroll, consuming 0% CPU when stationary.
    pub fn sync_scroll_animations(&mut self) {
        let mut anim_events = Vec::new();
        self.evaluate_scroll_animations(&mut anim_events);
        for ev in anim_events {
            self.dispatch_animation_event(ev);
        }
        self.apply_animations_to_layout_tree();
    }

    /// Captures element layout bounding boxes for elements with `view-transition-name` before DOM mutation.
    pub fn capture_view_transitions(&mut self) {
        let mut named = Vec::new();
        Self::collect_view_transition_elements(&self.layout_root, &mut named);
        self.view_transition_manager.capture_old_state(&named);
    }

    /// Triggers a view transition after DOM mutation, pairing old bounds with new layout bounds.
    pub fn start_view_transition(&mut self, duration_ms: f32) {
        let mut named = Vec::new();
        Self::collect_view_transition_elements(&self.layout_root, &mut named);
        let now_ms = self.now_ms();
        self.view_transition_manager
            .start_transition(&named, now_ms, duration_ms);
    }

    pub(crate) fn collect_view_transition_elements(
        node: &LayoutNode,
        out: &mut Vec<(String, strata_primitives::geom::Rect)>,
    ) {
        if let Some(name) = &node.style.view_transition_name {
            if name != "none" {
                out.push((name.clone(), node.geometry.border_box.into()));
            }
        }
        for child in &node.children {
            Self::collect_view_transition_elements(child, out);
        }
    }
}
