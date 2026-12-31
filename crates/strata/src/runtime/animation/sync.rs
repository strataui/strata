use super::super::*;
use super::identity::{
    blueprint_has_explicit_identity, blueprint_node_identity_hash, flattened_blueprint_children,
};

impl AppRuntime {
    /// Synchronizes running animations and transitions with the current layout tree.
    pub fn sync_tree_animations(&mut self, now_ms: f64) {
        // Fast path: with no running animations/transitions and no style in the tree declaring
        // any, a full walk (cloning every node style and path) cannot change anything.
        if !self.transition_manager.has_active_transitions()
            && !self.animation_manager.has_active_animations()
            && !Self::tree_has_any_animation_or_transition(&self.layout_root)
        {
            self.base_node_styles.clear();
            self.inherited_color_bases.clear();
            self.previous_node_styles.clear();
            self.previous_child_counts.clear();
            self.node_paths.clear();
            self.path_node_ids.clear();
            // Keep stable identities for explicit `id`/`key` nodes (resize observers, reparenting).
            let mut out = std::collections::HashMap::new();
            Self::collect_explicit_id_paths_rec(
                &self.layout_root,
                Some(&self.root_blueprint),
                0xcbf29ce484222325u64,
                0,
                &mut Vec::new(),
                &mut out,
            );
            self.path_node_ids = out;
            return;
        }
        let mut new_base_styles = std::collections::HashMap::new();
        let mut new_node_paths = std::collections::HashMap::new();
        let mut new_path_node_ids = std::collections::HashMap::new();
        let mut new_child_counts = std::collections::HashMap::new();
        let mut path_buf = Vec::new();

        let measured_auto_sizes = if Self::has_transition_to_auto_dim(
            &self.layout_root,
            Some(&self.root_blueprint),
            0xcbf29ce484222325u64,
            0,
            &self.previous_node_styles,
        ) {
            let mut probe = self.layout_root.clone();
            probe.compute_layout(self.viewport_width, self.viewport_height);
            let mut sizes = std::collections::HashMap::new();
            Self::collect_measured_auto_sizes(
                &probe,
                Some(&self.root_blueprint),
                0xcbf29ce484222325u64,
                0,
                &mut sizes,
            );
            Some(sizes)
        } else {
            None
        };

        let mut trans_events = Vec::new();
        let mut anim_events = Vec::new();

        Self::sync_tree_animations_rec(
            &self.layout_root,
            Some(&self.root_blueprint),
            0xcbf29ce484222325u64,
            0,
            false,
            &mut path_buf,
            now_ms,
            &self.previous_node_styles,
            &self.previous_node_sizes,
            &self.previous_child_counts,
            measured_auto_sizes.as_ref(),
            &mut new_base_styles,
            &mut new_node_paths,
            &mut new_path_node_ids,
            &mut new_child_counts,
            &mut self.transition_manager,
            &mut self.animation_manager,
            &mut trans_events,
            &mut anim_events,
        );

        self.base_node_styles = new_base_styles;
        self.inherited_color_bases.clear();
        self.previous_node_styles = self.base_node_styles.clone();
        self.previous_child_counts = new_child_counts;
        self.node_paths = new_node_paths;
        self.path_node_ids = new_path_node_ids;

        // Prune any transitions/animations belonging to unmounted or replaced elements
        // so dead nodes never leak state or keep frame ticks alive.
        self.transition_manager
            .retain_nodes(|id| self.base_node_styles.contains_key(id));
        self.animation_manager
            .retain_nodes(|id| self.base_node_styles.contains_key(id));

        // Evaluate scroll-driven animations progress
        self.evaluate_scroll_animations(&mut anim_events);

        for ev in trans_events {
            self.dispatch_transition_event(ev);
        }
        for ev in anim_events {
            self.dispatch_animation_event(ev);
        }

        self.apply_animations_to_layout_tree();
    }

    /// Incrementally synchronizes animations and transitions strictly within the given isolated
    /// boundary paths (`boundaries`) without cloning or traversing clean sibling subtrees.
    ///
    /// Returns `true` when all boundaries synced cleanly in place, or `false` if a full-tree
    /// [`Self::sync_tree_animations`] pass is needed (e.g., an auto-dimension transition probe or
    /// missing path).
    pub(crate) fn sync_tree_animations_for_boundaries(
        &mut self,
        boundaries: &[Vec<usize>],
        now_ms: f64,
    ) -> bool {
        if !boundaries.is_empty()
            && !self.transition_manager.has_active_transitions()
            && !self.animation_manager.has_active_animations()
            && !Self::tree_has_any_animation_or_transition(&self.layout_root)
        {
            return true;
        }
        if boundaries.is_empty() {
            return false;
        }

        let mut sorted: Vec<&[usize]> = boundaries.iter().map(|p| p.as_slice()).collect();
        sorted.sort_unstable();
        let mut roots: Vec<&[usize]> = Vec::with_capacity(sorted.len());
        for path in sorted {
            if path.is_empty() {
                return false;
            }
            if roots.last().is_some_and(|prev| path.starts_with(prev)) {
                continue;
            }
            roots.push(path);
        }

        let mut trans_events = Vec::new();
        let mut anim_events = Vec::new();

        for &bp_path in &roots {
            // Walk O(depth) from root to compute exact parent_hash for the boundary's parent.
            let mut cur_layout = &self.layout_root;
            let mut cur_bp: Option<&NodeBlueprint> = Some(&self.root_blueprint);
            let mut parent_hash = blueprint_node_identity_hash(0xcbf29ce484222325u64, 0, cur_bp);
            for (step_idx, &child_idx) in bp_path.iter().enumerate() {
                let flat = flattened_blueprint_children(cur_bp);
                let next_bp = flat.get(child_idx).copied();
                let Some(next_layout) = cur_layout.children.get(child_idx) else {
                    return false;
                };
                if step_idx + 1 < bp_path.len() {
                    parent_hash = blueprint_node_identity_hash(parent_hash, child_idx, next_bp);
                }
                cur_layout = next_layout;
                cur_bp = next_bp;
            }
            let last_child_idx = bp_path[bp_path.len() - 1];

            // If any node inside the boundary is transitioning to Dimension::Auto, fall back
            // cleanly to the full sync_tree_animations probe.
            if Self::has_transition_to_auto_dim(
                cur_layout,
                cur_bp,
                parent_hash,
                last_child_idx,
                &self.previous_node_styles,
            ) {
                return false;
            }

            // Sync ONLY the boundary subtree into small local maps (previous_node_sizes was
            // already captured pre-reconcile).
            let mut path_buf = bp_path.to_vec();
            let mut sub_base_styles = std::collections::HashMap::new();
            let mut sub_node_paths = std::collections::HashMap::new();
            let mut sub_path_node_ids = std::collections::HashMap::new();
            let mut sub_child_counts = std::collections::HashMap::new();
            Self::sync_tree_animations_rec(
                cur_layout,
                cur_bp,
                parent_hash,
                last_child_idx,
                false,
                &mut path_buf,
                now_ms,
                &self.previous_node_styles,
                &self.previous_node_sizes,
                &self.previous_child_counts,
                None,
                &mut sub_base_styles,
                &mut sub_node_paths,
                &mut sub_path_node_ids,
                &mut sub_child_counts,
                &mut self.transition_manager,
                &mut self.animation_manager,
                &mut trans_events,
                &mut anim_events,
            );

            // Prune stale nodes that used to live under `bp_path` but were removed/replaced.
            let mut removed_ids = Vec::new();
            self.path_node_ids.retain(|p, &mut id| {
                if p.starts_with(bp_path) && !sub_path_node_ids.contains_key(p) {
                    removed_ids.push(id);
                    false
                } else {
                    true
                }
            });
            for id in removed_ids {
                if !sub_base_styles.contains_key(&id) {
                    self.base_node_styles.remove(&id);
                    self.inherited_color_bases.remove(&id);
                    self.previous_node_styles.remove(&id);
                    self.node_paths.remove(&id);
                    self.previous_child_counts.remove(&id);
                    self.previous_node_sizes.remove(&id);
                    trans_events.extend(self.transition_manager.cancel_node(id, now_ms));
                }
            }

            // Merge the tiny boundary updates directly into the live maps without cloning clean nodes.
            for (id, style) in sub_base_styles {
                self.previous_node_styles.insert(id, style.clone());
                self.base_node_styles.insert(id, style);
            }
            for (id, p) in sub_node_paths {
                self.node_paths.insert(id, p);
            }
            for (p, id) in sub_path_node_ids {
                self.path_node_ids.insert(p, id);
            }
            for (id, count) in sub_child_counts {
                self.previous_child_counts.insert(id, count);
            }
        }

        for ev in trans_events {
            self.dispatch_transition_event(ev);
        }
        for ev in anim_events {
            self.dispatch_animation_event(ev);
        }

        if self.has_active_animations() {
            self.apply_animations_to_layout_tree();
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sync_tree_animations_rec(
        node: &LayoutNode,
        blueprint: Option<&NodeBlueprint>,
        parent_hash: u64,
        child_index: usize,
        parent_child_count_changed: bool,
        path: &mut Vec<usize>,
        now_ms: f64,
        previous_styles: &std::collections::HashMap<u64, ComputedStyle>,
        previous_sizes: &std::collections::HashMap<u64, (f32, f32)>,
        previous_child_counts: &std::collections::HashMap<u64, usize>,
        measured_auto_sizes: Option<&std::collections::HashMap<u64, (f32, f32)>>,
        new_base_styles: &mut std::collections::HashMap<u64, ComputedStyle>,
        new_node_paths: &mut std::collections::HashMap<u64, Vec<usize>>,
        new_path_node_ids: &mut std::collections::HashMap<Vec<usize>, u64>,
        new_child_counts: &mut std::collections::HashMap<u64, usize>,
        transition_manager: &mut strata_style::transition::TransitionManager,
        animation_manager: &mut strata_style::animation::AnimationManager,
        trans_events: &mut Vec<strata_style::transition::TransitionLifecycleEvent>,
        anim_events: &mut Vec<strata_style::animation::AnimationLifecycleEvent>,
    ) {
        let has_explicit_id = blueprint_has_explicit_identity(blueprint);
        let node_id = blueprint_node_identity_hash(parent_hash, child_index, blueprint);
        let track_style = !node.style.transitions.is_empty()
            || !node.style.animations.is_empty()
            || node.style.starting_style.is_some()
            || transition_manager.has_node_transitions(node_id)
            || animation_manager.has_node_animations(node_id);
        if track_style {
            new_base_styles.insert(node_id, node.style.clone());
            new_node_paths.insert(node_id, path.clone());
        }
        let has_transitioning_child = node
            .children
            .iter()
            .any(|c| !c.style.transitions.is_empty() || !c.style.animations.is_empty());
        if track_style || has_transitioning_child {
            new_child_counts.insert(node_id, node.children.len());
        }
        if track_style || has_explicit_id {
            new_path_node_ids.insert(path.clone(), node_id);
        }

        let unkeyed_list_shifted = parent_child_count_changed && !has_explicit_id;
        if unkeyed_list_shifted && transition_manager.has_node_transitions(node_id) {
            trans_events.extend(transition_manager.cancel_node(node_id, now_ms));
        }

        // Check for transitions if we have a previous style or @starting-style.
        // Suppress positional diffing for unkeyed siblings when the parent's child count
        // changed (e.g. prepend/insert/remove in an unkeyed list) so neighboring elements
        // do not cross-animate each other's styles.
        let effective_old_style = if unkeyed_list_shifted {
            node.style.starting_style.as_deref()
        } else {
            match previous_styles.get(&node_id) {
                Some(old) if old.display != strata_style::Display::None => {
                    if old.transitions.is_empty()
                        && !node.style.transitions.is_empty()
                        && !has_explicit_id
                    {
                        node.style.starting_style.as_deref()
                    } else {
                        Some(old)
                    }
                }
                _ => node.style.starting_style.as_deref(),
            }
        };

        if let Some(old_style) = effective_old_style {
            if !node.style.transitions.is_empty()
                || transition_manager.has_node_transitions(node_id)
            {
                let mut resolved_old_buf: Option<ComputedStyle> = None;
                let mut resolved_new_buf: Option<ComputedStyle> = None;

                if let Some(&(prev_w, prev_h)) = previous_sizes.get(&node_id) {
                    if old_style.width == strata_style::types::Dimension::Auto
                        && old_style.width != node.style.width
                    {
                        resolved_old_buf
                            .get_or_insert_with(|| old_style.clone())
                            .width = strata_style::types::Dimension::Px(prev_w);
                    }
                    if old_style.height == strata_style::types::Dimension::Auto
                        && old_style.height != node.style.height
                    {
                        resolved_old_buf
                            .get_or_insert_with(|| old_style.clone())
                            .height = strata_style::types::Dimension::Px(prev_h);
                    }
                }
                if let Some(&(target_w, target_h)) =
                    measured_auto_sizes.and_then(|m| m.get(&node_id))
                {
                    if node.style.width == strata_style::types::Dimension::Auto
                        && old_style.width != node.style.width
                    {
                        resolved_new_buf
                            .get_or_insert_with(|| node.style.clone())
                            .width = strata_style::types::Dimension::Px(target_w);
                    }
                    if node.style.height == strata_style::types::Dimension::Auto
                        && old_style.height != node.style.height
                    {
                        resolved_new_buf
                            .get_or_insert_with(|| node.style.clone())
                            .height = strata_style::types::Dimension::Px(target_h);
                    }
                }

                let old_ref = resolved_old_buf.as_ref().unwrap_or(old_style);
                let new_ref = resolved_new_buf.as_ref().unwrap_or(&node.style);
                trans_events
                    .extend(transition_manager.update_styles(node_id, old_ref, new_ref, now_ms));
            }
        }

        // Check for keyframe animations
        if !node.style.animations.is_empty() || animation_manager.has_active_animations() {
            anim_events.extend(animation_manager.update_styles(node_id, &node.style, now_ms));
        }

        let own_child_count_changed = previous_child_counts
            .get(&node_id)
            .is_some_and(|&prev| prev != node.children.len());
        let flat_children = flattened_blueprint_children(blueprint);

        for (idx, child) in node.children.iter().enumerate() {
            path.push(idx);
            let child_bp = flat_children.get(idx).copied();
            Self::sync_tree_animations_rec(
                child,
                child_bp,
                node_id,
                idx,
                own_child_count_changed,
                path,
                now_ms,
                previous_styles,
                previous_sizes,
                previous_child_counts,
                measured_auto_sizes,
                new_base_styles,
                new_node_paths,
                new_path_node_ids,
                new_child_counts,
                transition_manager,
                animation_manager,
                trans_events,
                anim_events,
            );
            path.pop();
        }
    }

    /// Synchronizes paint-only CSS transitions strictly within the restyled subtree at
    /// `subtree_path` without scanning the full document or disturbing active transitions
    /// on unrelated subtrees.
    pub(crate) fn sync_subtree_paint_transitions(&mut self, subtree_path: &[usize], now_ms: f64) {
        let mut node_opt: Option<&mut LayoutNode> = Some(&mut self.layout_root);
        for &idx in subtree_path {
            node_opt = node_opt.and_then(|n| n.children.get_mut(idx));
        }
        let Some(subtree_root) = node_opt else {
            return;
        };

        let mut path = subtree_path.to_vec();
        let mut trans_events = Vec::new();
        Self::sync_subtree_paint_transitions_rec(
            subtree_root,
            &mut path,
            now_ms,
            None,
            &self.path_node_ids,
            &mut self.base_node_styles,
            &mut self.inherited_color_bases,
            &mut self.previous_node_styles,
            &mut self.transition_manager,
            &self.animation_manager,
            &mut trans_events,
        );
        for ev in trans_events {
            self.dispatch_transition_event(ev);
        }
        if self.transition_manager.has_active_transitions()
            || self.animation_manager.has_active_animations()
        {
            self.had_active_animations = true;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_subtree_paint_transitions_rec(
        node: &mut LayoutNode,
        path: &mut Vec<usize>,
        now_ms: f64,
        inherited_color_override: Option<(strata_style::types::Color, strata_style::types::Color)>,
        path_node_ids: &std::collections::HashMap<Vec<usize>, u64>,
        base_node_styles: &mut std::collections::HashMap<u64, ComputedStyle>,
        inherited_color_bases: &mut std::collections::HashMap<u64, strata_style::types::Color>,
        previous_node_styles: &mut std::collections::HashMap<u64, ComputedStyle>,
        transition_manager: &mut strata_style::transition::TransitionManager,
        animation_manager: &strata_style::animation::AnimationManager,
        trans_events: &mut Vec<strata_style::transition::TransitionLifecycleEvent>,
    ) {
        let own_base_color = node.style.color;
        let node_id = path_node_ids
            .get(path)
            .copied()
            .unwrap_or_else(|| path_to_node_id(path));
        let tracked_in_base = base_node_styles.contains_key(&node_id)
            || !node.style.transitions.is_empty()
            || transition_manager.has_node_transitions(node_id);
        if tracked_in_base {
            let old_style = base_node_styles
                .get(&node_id)
                .or_else(|| previous_node_styles.get(&node_id))
                .cloned();
            let new_base = node.style.clone();
            if let Some(old) = old_style {
                if !new_base.transitions.is_empty()
                    || transition_manager.has_node_transitions(node_id)
                {
                    trans_events
                        .extend(transition_manager.update_styles(node_id, &old, &new_base, now_ms));
                }
            }
            // Keep `previous_node_styles` in lockstep with `base_node_styles` so a
            // subsequent full `sync_tree_animations` (e.g. button click updating classes)
            // diffs against the post-hover base style rather than the stale pre-hover style.
            previous_node_styles.insert(node_id, new_base.clone());
            base_node_styles.insert(node_id, new_base);
            inherited_color_bases.remove(&node_id);
            if let Some((anc_base_color, anc_anim_color)) = inherited_color_override {
                if own_base_color == anc_base_color {
                    node.style.color = anc_anim_color;
                }
            }
            transition_manager.apply_to_style(node_id, &mut node.style);
            animation_manager.apply_to_style(node_id, &mut node.style);
            node.active_transitions = transition_manager.has_node_transitions(node_id);
        } else if let Some((anc_base_color, anc_anim_color)) = inherited_color_override {
            if own_base_color == anc_base_color {
                inherited_color_bases.insert(node_id, own_base_color);
                node.style.color = anc_anim_color;
            } else {
                inherited_color_bases.remove(&node_id);
            }
        } else {
            inherited_color_bases.remove(&node_id);
        }
        let next_color_override = if node.style.color != own_base_color {
            Some((own_base_color, node.style.color))
        } else {
            None
        };
        for (idx, child) in node.children.iter_mut().enumerate() {
            path.push(idx);
            Self::sync_subtree_paint_transitions_rec(
                child,
                path,
                now_ms,
                next_color_override,
                path_node_ids,
                base_node_styles,
                inherited_color_bases,
                previous_node_styles,
                transition_manager,
                animation_manager,
                trans_events,
            );
            path.pop();
        }
    }
}
