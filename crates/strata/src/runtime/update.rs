use super::*;

impl AppRuntime {
    /// Re-evaluates layout and compiles display commands for the current frame.
    pub fn tick_frame(&mut self) -> &DisplayList {
        self.pending_scroll_blit = None;
        self.frame_count += 1;
        self.unapply_scroll_offsets();
        let compute_start = std::time::Instant::now();
        self.layout_root
            .compute_layout(self.viewport_width, self.viewport_height);
        Self::sync_layout_to_ir(&self.layout_root, &mut self.ir_graph);
        self.layout_computations += 1;
        self.frame_profile.layout += compute_start.elapsed();
        if perf_logging_enabled() {
            perf_log_ms(
                "compute_layout_tick",
                compute_start,
                format!(
                    "{} layout nodes",
                    perf_count_layout_nodes(&self.layout_root)
                ),
            );
        }
        self.apply_viewport_clamps();
        self.apply_scroll_offsets();
        self.sync_active_input_layout();
        self.dispatch_resize_observers();
        self.spatial_index
            .rebuild(&self.root_blueprint, &self.layout_root);
        self.update_accessibility_tree();
        self.compile_display_list();
        self.flush_pending_focus_commands();
        &self.display_list
    }

    /// Recomputes layout strictly for the specified isolated / size-invariant boundaries (e.g.
    /// `position: fixed` HUD overlays, `contain: strict` panels, or clipped/scrollable
    /// size-invariant panes) without invalidating or running full root layout across clean siblings.
    ///
    /// Returns `true` when all boundaries were relaid out cleanly in isolation, or `false`
    /// when a fallback to full [`Self::tick_frame`] is required.
    pub(crate) fn tick_isolated_boundaries(&mut self, boundaries: &[Vec<usize>]) -> bool {
        if boundaries.is_empty() {
            return false;
        }

        // Deduplicate and collapse nested boundaries to their outermost isolated root.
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

        // Pre-validate every boundary so we never partially mutate before falling back.
        let mut any_scrollable = false;
        for &bp_path in &roots {
            if self
                .applied_portal_offsets
                .keys()
                .any(|p| p.starts_with(bp_path))
            {
                return false;
            }
            let Some(node) = Self::get_layout_node(&self.layout_root, bp_path) else {
                return false;
            };
            if Self::subtree_has_top_layer_portal(node) {
                return false;
            }
            if !node.is_isolated_relayout_root()
                && !self.layout_root.is_size_invariant_boundary_at_path(bp_path)
            {
                return false;
            }
            if Self::subtree_has_scrollable(node)
                || self
                    .applied_scroll_offsets
                    .keys()
                    .any(|p| p.starts_with(bp_path))
            {
                any_scrollable = true;
            }
        }

        let compute_start = std::time::Instant::now();
        for &bp_path in &roots {
            if any_scrollable {
                self.unapply_scroll_offsets_for_prefix(bp_path);
            }
            if !self.layout_root.recompute_isolated_boundary_at_path(
                bp_path,
                self.viewport_width,
                self.viewport_height,
            ) {
                if any_scrollable {
                    self.apply_scroll_offsets_for_prefix(bp_path);
                    self.rebuild_active_scrollbars();
                }
                return false;
            }
            if let (Some(bp), Some(layout_node)) = (
                Self::find_blueprint_at_path(&self.root_blueprint, bp_path),
                Self::get_layout_node_mut(&mut self.layout_root, bp_path),
            ) {
                Self::clamp_walk(bp, layout_node, self.viewport_width, self.viewport_height);
            }
            if any_scrollable {
                self.apply_scroll_offsets_for_prefix(bp_path);
            }
        }
        if any_scrollable {
            self.rebuild_active_scrollbars();
        }
        if self.has_anchored_portals {
            self.resolve_top_layer_portals();
        }

        self.frame_count += 1;
        self.layout_computations += 1;
        self.isolated_boundary_layouts += 1;

        // Scoped IR geometry sync strictly inside dirty boundaries (falls back if topology changed).
        let mut ir_synced_in_place = true;
        for &bp_path in &roots {
            if !Self::sync_layout_to_ir_for_path(&self.layout_root, &mut self.ir_graph, bp_path) {
                ir_synced_in_place = false;
                break;
            }
        }
        if !ir_synced_in_place {
            self.ir_graph = Self::build_ir_graph(&self.root_blueprint);
            Self::sync_layout_to_ir(&self.layout_root, &mut self.ir_graph);
        }

        self.frame_profile.layout += compute_start.elapsed();
        if perf_logging_enabled() {
            perf_log_ms(
                "compute_layout_isolated_boundary",
                compute_start,
                format!("{} boundary subtree(s)", roots.len()),
            );
        }
        if self.active_focus.is_some() {
            self.sync_active_input_layout();
        }
        if self.has_resize_listeners {
            self.dispatch_resize_observers();
        }
        if !self.spatial_index.update_isolated_boundaries(
            &self.root_blueprint,
            &self.layout_root,
            &roots,
        ) {
            self.spatial_index
                .rebuild(&self.root_blueprint, &self.layout_root);
        }
        self.update_accessibility_tree_for_isolated_boundaries();
        if !self.patch_display_list_for_isolated_boundaries(&roots)
            && (roots.len() != 1 || !self.patch_display_list_for_scroll(roots[0], None))
        {
            self.compile_display_list();
        }
        true
    }

    /// Re-evaluates a root [`View`] closure inside an implicit root component scope (when no outer
    /// `#[component]` scope is active) and updates the runtime tree cleanly, preserving top-level
    /// unkeyed sibling isolation and triggering unmount cleanups.
    pub fn update_root<F: FnOnce() -> View>(&mut self, root: F) {
        let view_start = std::time::Instant::now();
        let new_view = strata_dom::with_root_component_scope(root);
        self.frame_profile.view_render += view_start.elapsed();
        self.update_view(new_view);
    }

    /// Verifies cached `<style>` sheets in O(k) and re-collects if paths or contents changed.
    /// Returns `true` when stylesheets are unchanged.
    fn refresh_cached_stylesheets_for_update(&mut self) -> bool {
        let fast_sheets_ok = Self::cached_stylesheets_match_at_paths(
            &self.root_blueprint,
            &self.cached_style_entries,
        );
        if fast_sheets_ok {
            return true;
        }
        let (sheets, style_entries) = Self::collect_stylesheets_with_paths(&self.root_blueprint);
        let sheets_unchanged = Self::stylesheets_arc_eq(&self.cached_stylesheets, &sheets);
        self.cached_style_entries = style_entries;
        if !sheets_unchanged {
            for sheet in &sheets {
                self.register_keyframes_stylesheet(sheet);
            }
            self.stylesheet_index = StylesheetSelectorIndex::from_stylesheets(&sheets);
            self.cached_stylesheets = sheets;
        }
        sheets_unchanged
    }

    /// Promotes in-flow mutations strictly contained inside size-invariant layout boundaries
    /// into `isolated_boundaries`, upgrading `reconcile_outcome` to `MutatedIsolatedBoundary`.
    fn promote_in_flow_mutations_to_isolated(
        &self,
        mutated_in_flow_paths: &[(Vec<usize>, bool)],
        isolated_boundaries: &mut Vec<Vec<usize>>,
        reconcile_outcome: &mut Option<ReconcileOutcome>,
    ) {
        let mut promoted: Vec<Vec<usize>> = Vec::with_capacity(mutated_in_flow_paths.len());
        let mut all_contained = true;
        for (p, inclusive) in mutated_in_flow_paths {
            let search_path: &[usize] = if *inclusive {
                p.as_slice()
            } else if p.is_empty() {
                &[]
            } else {
                &p[..p.len() - 1]
            };
            if let Some(boundary) = self
                .layout_root
                .find_size_invariant_layout_boundary_path(search_path)
            {
                let owned = boundary.to_vec();
                if !promoted.contains(&owned) {
                    promoted.push(owned);
                }
            } else {
                all_contained = false;
                break;
            }
        }
        if all_contained && !promoted.is_empty() {
            for bp in promoted {
                if !isolated_boundaries.contains(&bp) {
                    isolated_boundaries.push(bp);
                }
            }
            *reconcile_outcome = Some(ReconcileOutcome::MutatedIsolatedBoundary);
        }
    }

    /// Attempts to satisfy an update strictly through isolated boundary relayout and patching.
    /// Returns `(completed_early, isolated_anim_synced, post_reconcile_updated)`.
    fn try_commit_isolated_view_update(
        &mut self,
        isolated_boundaries: &[Vec<usize>],
        now_ms: f64,
    ) -> (bool, bool, bool) {
        if !self.has_resize_listeners {
            for bp_path in isolated_boundaries {
                if let Some(bp) = Self::find_blueprint_at_path(&self.root_blueprint, bp_path) {
                    if Self::blueprint_has_resize_listeners(bp) {
                        self.has_resize_listeners = true;
                        break;
                    }
                }
            }
        }
        self.dynamic_text_bindings
            .retain(|b| !isolated_boundaries.iter().any(|bp| b.path.starts_with(bp)));
        for bp_path in isolated_boundaries {
            if let Some(bp) = Self::find_blueprint_at_path(&self.root_blueprint, bp_path) {
                let mut path_buf = bp_path.clone();
                Self::collect_dynamic_text_bindings(
                    bp,
                    &mut path_buf,
                    &mut self.dynamic_text_bindings,
                );
            }
        }
        let sync_start = std::time::Instant::now();
        let isolated_anim_synced =
            self.sync_tree_animations_for_boundaries(isolated_boundaries, now_ms);
        if perf_logging_enabled() {
            perf_log_ms(
                "sync_tree_animations_isolated",
                sync_start,
                format!(
                    "{} boundary(s), synced={}",
                    isolated_boundaries.len(),
                    isolated_anim_synced
                ),
            );
        }
        let layout_animations_active = self.transition_manager.has_layout_affecting_transitions()
            || self.animation_manager.has_layout_affecting_animations();
        if isolated_anim_synced && !layout_animations_active {
            if self.had_active_animations || self.has_active_animations() {
                self.apply_animations_to_layout_tree();
            }
            self.reconcile_pointer_capture_after_view_update();
            self.refresh_hover_tooltip_after_view_update();
            if self.tick_isolated_boundaries(isolated_boundaries) {
                self.apply_initial_mount_autofocus();
                self.flush_pending_focus_commands();
                return (true, isolated_anim_synced, true);
            }
            return (false, isolated_anim_synced, true);
        }
        (false, isolated_anim_synced, false)
    }

    /// Updates the application root view, incrementally reconciling unchanged subtrees
    /// and compiling a new display list.
    pub fn update_view(&mut self, new_view: View) {
        let animations_were_active = self.had_active_animations || self.has_active_animations();
        let layout_animations_were_active = self
            .transition_manager
            .has_layout_affecting_transitions()
            || self.animation_manager.has_layout_affecting_animations();
        if animations_were_active {
            if layout_animations_were_active {
                self.unapply_scroll_offsets();
                self.applied_scroll_offsets.clear();
                self.applied_portal_offsets.clear();
            }
            self.restore_base_styles_to_layout_tree();
        }
        let mut next_blueprint = new_view.root.flatten_fragments();
        next_blueprint.ensure_entity_ids();
        let old_blueprint = std::mem::replace(&mut self.root_blueprint, next_blueprint);

        // If the focused or hovered element carried a stable explicit `id` (or `key` on a
        // `<Canvas3D>`), remap its positional tree path across ancestor wrapping/unwrapping so
        // focus/hover state survives layout topology changes without losing the target.
        if let Some(ref old_focus) = self.current_focus_path {
            if let Some(remapped) =
                Self::remap_path_by_stable_identity(&old_blueprint, &self.root_blueprint, old_focus)
            {
                self.current_focus_path = Some(remapped);
            }
        }
        if let Some(ref old_hover) = self.current_hover_path {
            if let Some(remapped) =
                Self::remap_path_by_stable_identity(&old_blueprint, &self.root_blueprint, old_hover)
            {
                self.current_hover_path = Some(remapped);
            }
        }

        // R5: O(k) stylesheet invariance verification at cached `<style>` paths (zero full-tree
        // DOM walk or deep `StyleSheet::eq` AST comparison on steady-state frames).
        let sheets_unchanged = self.refresh_cached_stylesheets_for_update();

        self.capture_previous_node_sizes();
        let build_start = std::time::Instant::now();
        let mut stats = ReconcileStats::default();
        let mut bailout_reason: Option<String> = None;
        let mut isolated_boundaries: Vec<Vec<usize>> = Vec::new();
        let mut mutated_in_flow_paths: Vec<(Vec<usize>, bool)> = Vec::new();
        let mut style_tag_mutated = false;

        let hovered_owned = self.current_hover_path.clone();
        let focused_owned = self.current_focus_path.clone();
        let active_state_changed = self.is_mouse_down != self.last_built_is_mouse_down;
        let ctx = crate::runtime::InteractionContext {
            hovered_path: hovered_owned.as_deref(),
            focused_path: focused_owned.as_deref(),
            is_mouse_down: self.is_mouse_down,
            is_dark_mode: self.is_dark_mode,
        };
        let root_style_sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            if let NodeBlueprint::Element {
                classes,
                attributes,
                ..
            } = &self.root_blueprint
            {
                for c in classes.iter() {
                    c.hash(&mut h);
                }
                for a in attributes {
                    if let strata_dom::Attribute::Property { key, value } = a {
                        key.hash(&mut h);
                        value.hash(&mut h);
                    }
                }
            }
            (self.is_dark_mode, h.finish())
        };
        let next_root_inherited = if !self.cached_stylesheets.is_empty() {
            if sheets_unchanged
                && self.cached_root_style_sig == Some(root_style_sig)
                && self.cached_root_inherited_style.is_some()
            {
                self.cached_root_inherited_style.clone()
            } else {
                Some(Self::resolve_document_root_inherited_style(
                    &self.root_blueprint,
                    &self.cached_stylesheets,
                    &ctx,
                ))
            }
        } else {
            None
        };
        self.cached_root_style_sig = Some(root_style_sig);
        let root_inherited_changed = match (&self.cached_root_inherited_style, &next_root_inherited)
        {
            (Some(a), Some(b)) => !Self::inherited_style_equal(a, b),
            (None, None) => false,
            _ => true,
        };

        let mut reconcile_outcome = if sheets_unchanged {
            let mut path_buf = Vec::new();
            let mut ancestor_stack = Vec::new();
            let old_hover = self.last_built_hover_path.clone();
            let old_focus = self.last_built_focus_path.clone();
            let outcome = Self::reconcile_layout_subtree(
                &old_blueprint,
                &self.root_blueprint,
                &mut self.layout_root,
                next_root_inherited.as_ref(),
                root_inherited_changed,
                false,
                false,
                active_state_changed,
                old_hover.as_deref(),
                old_focus.as_deref(),
                &mut path_buf,
                &mut ancestor_stack,
                &[],
                0,
                true,
                (false, false, false),
                &self.cached_stylesheets,
                &self.stylesheet_index,
                &ctx,
                &mut stats,
                &mut isolated_boundaries,
                &mut mutated_in_flow_paths,
                &mut style_tag_mutated,
            );
            if outcome.is_none() {
                bailout_reason = Some("RootStructuralMismatch".to_string());
            }
            outcome
        } else {
            bailout_reason = Some("StylesheetsChanged".to_string());
            None
        };

        // If a newly inserted, removed, or modified `<style>` element was discovered during
        // reconciliation, re-collect stylesheets and force a full rebuild when sheets actually differ.
        if style_tag_mutated {
            let (sheets, style_entries) = Self::collect_stylesheets_with_paths(&self.root_blueprint);
            let same = Self::stylesheets_arc_eq(&self.cached_stylesheets, &sheets);
            self.cached_style_entries = style_entries;
            if !same {
                for sheet in &sheets {
                    self.register_keyframes_stylesheet(sheet);
                }
                self.stylesheet_index = StylesheetSelectorIndex::from_stylesheets(&sheets);
                self.cached_stylesheets = sheets;
                reconcile_outcome = None;
                bailout_reason = Some("StylesheetsChanged".to_string());
            }
        }

        // R5: Promote in-flow mutations strictly contained inside size-invariant layout boundaries
        // (e.g. clipped/scrollable `flex-1 min-h-0 overflow-y-auto` panes and fixed sidebars)
        // into isolated boundary relayouts so clean sibling panes skip full root layout.
        let layout_animations_active = self.transition_manager.has_layout_affecting_transitions()
            || self.animation_manager.has_layout_affecting_animations();
        if matches!(reconcile_outcome, Some(ReconcileOutcome::MutatedInFlow))
            && !mutated_in_flow_paths.is_empty()
            && !root_inherited_changed
            && !active_state_changed
            && !layout_animations_were_active
            && !layout_animations_active
        {
            self.promote_in_flow_mutations_to_isolated(
                &mutated_in_flow_paths,
                &mut isolated_boundaries,
                &mut reconcile_outcome,
            );
        }
        let reconciled = reconcile_outcome.is_some();
        self.cached_root_inherited_style = next_root_inherited;

        if !reconciled {
            self.applied_scroll_offsets.clear();
            self.applied_portal_offsets.clear();
            let ctx = self.interaction_context();
            self.layout_root = Self::build_layout_tree_with_interaction(&self.root_blueprint, &ctx);
            self.full_rebuilds_count += 1;
            if let Some(ref reason) = bailout_reason {
                self.last_rebuild_reason = RebuildReason::LayoutReconcileBailout(reason.clone());
            }
        } else {
            self.reconciled_updates_count += 1;
        }
        self.last_built_is_mouse_down = self.is_mouse_down;
        self.last_built_hover_path = self.current_hover_path.clone();
        self.last_built_focus_path = self.current_focus_path.clone();
        self.last_update_reconciled = reconciled;
        self.last_reconcile_stats = stats;
        self.last_reconcile_bailout = bailout_reason;
        self.frame_profile.reconcile += build_start.elapsed();
        if perf_logging_enabled() {
            perf_log_ms(
                "build_layout_tree_update",
                build_start,
                format!(
                    "{} blueprint nodes -> {} layout nodes (reconciled={}, reused={}, rebuilt={}, isolated={})",
                    perf_count_blueprint_nodes(&self.root_blueprint),
                    perf_count_layout_nodes(&self.layout_root),
                    reconciled,
                    stats.reused_subtrees,
                    stats.rebuilt_nodes,
                    isolated_boundaries.len()
                ),
            );
        }
        let active_input_reconciled = self.reconcile_active_input_from_blueprint();
        self.sync_active_input_layout();

        if matches!(reconcile_outcome, Some(ReconcileOutcome::Unchanged))
            && !root_inherited_changed
            && !active_state_changed
            && !animations_were_active
            && !self.had_active_animations
            && !self.has_active_animations()
            && !active_input_reconciled
        {
            self.reconcile_pointer_capture_after_view_update();
            self.refresh_hover_tooltip_after_view_update();
            self.apply_initial_mount_autofocus();
            self.flush_pending_focus_commands();
            return;
        }

        let can_try_isolated = matches!(
            reconcile_outcome,
            Some(ReconcileOutcome::MutatedIsolatedBoundary)
        ) && !isolated_boundaries.is_empty()
            && !root_inherited_changed
            && !active_state_changed
            && !layout_animations_were_active
            && !layout_animations_active
            && !active_input_reconciled;

        let now_ms = self.now_ms();
        let mut isolated_anim_synced = false;
        let mut post_reconcile_updated = false;
        if can_try_isolated {
            let (done, anim_synced, post_updated) =
                self.try_commit_isolated_view_update(&isolated_boundaries, now_ms);
            isolated_anim_synced = anim_synced;
            post_reconcile_updated = post_updated;
            if done {
                return;
            }
        }

        // Full fallback path (non-isolated mutation, new animations, or isolated tick bailout).
        self.has_resize_listeners = Self::blueprint_has_resize_listeners(&self.root_blueprint);
        self.ir_graph = Self::build_ir_graph(&self.root_blueprint);
        self.dynamic_text_bindings.clear();
        let mut path_buf = Vec::new();
        Self::collect_dynamic_text_bindings(
            &self.root_blueprint,
            &mut path_buf,
            &mut self.dynamic_text_bindings,
        );
        if !isolated_anim_synced {
            let sync_start = std::time::Instant::now();
            self.sync_tree_animations(now_ms);
            if perf_logging_enabled() {
                perf_log_ms("sync_tree_animations", sync_start, "update_view");
            }
        }
        if self.had_active_animations || self.has_active_animations() {
            strata_layout::box_model::refresh_inline_fragment_styles(&mut self.layout_root);
        }
        if !post_reconcile_updated {
            self.reconcile_pointer_capture_after_view_update();
            self.refresh_hover_tooltip_after_view_update();
        }

        if matches!(
            reconcile_outcome,
            Some(ReconcileOutcome::MutatedIsolatedBoundary)
        ) {
            for bp_path in &isolated_boundaries {
                self.layout_root.invalidate_ancestors(bp_path);
            }
        }
        // Defer pending focus command flushing until after `apply_initial_mount_autofocus`
        // so explicit `request_focus_by_id(...)` always wins over `autofocus`.
        let prev_flushing = self.flushing_focus_commands;
        self.flushing_focus_commands = true;
        self.tick_frame();
        self.flushing_focus_commands = prev_flushing;
        self.apply_initial_mount_autofocus();
        self.flush_pending_focus_commands();
    }

    fn remap_path_by_stable_identity(
        old_root: &NodeBlueprint,
        new_root: &NodeBlueprint,
        old_path: &[usize],
    ) -> Option<Vec<usize>> {
        let old_node = Self::find_blueprint_at_path(old_root, old_path)?;
        let NodeBlueprint::Element { attributes, .. } = old_node else {
            return None;
        };
        let mut id_val: Option<&str> = None;
        let mut key_val: Option<&str> = None;
        let mut is_canvas3d = false;
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key == "id" && !value.is_empty() {
                    id_val = Some(value.as_str());
                } else if (key == "key" || key == "data-key") && !value.is_empty() {
                    key_val = Some(value.as_str());
                } else if key == "data-strata-canvas3d" && value == "true" {
                    is_canvas3d = true;
                }
            }
        }
        fn find_by_attr(
            bp: &NodeBlueprint,
            attr_keys: &[&str],
            target: &str,
            require_canvas3d: bool,
            cur: &mut Vec<usize>,
            depth: usize,
        ) -> Option<Vec<usize>> {
            if depth >= 256 {
                return None;
            }
            if let NodeBlueprint::Element {
                attributes,
                children,
                ..
            } = bp
            {
                let mut matched = false;
                let mut has_c3d = !require_canvas3d;
                for attr in attributes {
                    if let strata_dom::Attribute::Property { key, value } = attr {
                        if attr_keys.contains(&key.as_str()) && value == target {
                            matched = true;
                        } else if key == "data-strata-canvas3d" && value == "true" {
                            has_c3d = true;
                        }
                    }
                }
                if matched && has_c3d {
                    return Some(cur.clone());
                }
                for (i, child) in children.iter().enumerate() {
                    cur.push(i);
                    if let Some(found) =
                        find_by_attr(child, attr_keys, target, require_canvas3d, cur, depth + 1)
                    {
                        return Some(found);
                    }
                    cur.pop();
                }
            }
            None
        }
        let mut buf = Vec::new();
        if let Some(id) = id_val {
            if let Some(NodeBlueprint::Element { attributes: na, .. }) =
                Self::find_blueprint_at_path(new_root, old_path)
            {
                if na.iter().any(|a| matches!(a, strata_dom::Attribute::Property { key, value } if key == "id" && value == id)) {
                    return None;
                }
            }
            return find_by_attr(new_root, &["id"], id, false, &mut buf, 0);
        }
        if is_canvas3d {
            if let Some(k) = key_val {
                if let Some(NodeBlueprint::Element { attributes: na, .. }) =
                    Self::find_blueprint_at_path(new_root, old_path)
                {
                    let same_c3d = na.iter().any(|a| matches!(a, strata_dom::Attribute::Property { key, value } if key == "data-strata-canvas3d" && value == "true"));
                    let same_k = na.iter().any(|a| matches!(a, strata_dom::Attribute::Property { key, value } if (key == "key" || key == "data-key") && value == k));
                    if same_c3d && same_k {
                        return None;
                    }
                }
                return find_by_attr(new_root, &["key", "data-key"], k, true, &mut buf, 0);
            }
        }
        None
    }

    /// Evaluates registered fine-grained dynamic text closures and updates target layout nodes
    /// directly in-place without rebuilding the blueprint tree or calling root view functions.
    /// Returns true if any text value changed and triggered a frame update.
    pub fn sync_dynamic_text(&mut self) -> bool {
        if self.dynamic_text_bindings.is_empty() {
            return false;
        }

        let mut mutated_paths: Vec<Vec<usize>> = Vec::new();
        for binding in &mut self.dynamic_text_bindings {
            let new_text = (binding.closure)();
            if new_text != binding.last_value {
                binding.last_value = new_text.clone();
                if let Some(node) = Self::find_layout_node_mut(&mut self.layout_root, &binding.path)
                {
                    let is_mono = strata_layout::is_monospace_family(node.style.font_family);
                    let (w, h) = strata_layout::measure_text_bounds_styled_with_family(
                        &new_text,
                        node.style.font_size,
                        node.style.line_height,
                        None,
                        is_mono,
                        node.style.font_family,
                        node.style.font_weight,
                        node.style.font_style,
                    );
                    node.style.width = strata_style::types::Dimension::Px(w);
                    node.style.height = strata_style::types::Dimension::Px(h);
                    node.geometry.content_box.width = w;
                    node.geometry.content_box.height = h;
                    node.text = Some(new_text);
                    mutated_paths.push(binding.path.clone());
                }
            }
        }

        if mutated_paths.is_empty() {
            return false;
        }

        let mut isolated_boundaries: Vec<Vec<usize>> = Vec::new();
        let mut all_isolated = true;
        for path in &mutated_paths {
            if let Some(boundary) = self.layout_root.find_isolated_relayout_boundary_path(path) {
                isolated_boundaries.push(boundary.to_vec());
            } else {
                all_isolated = false;
                break;
            }
        }

        if all_isolated && !isolated_boundaries.is_empty() {
            for (path, boundary) in mutated_paths.iter().zip(isolated_boundaries.iter()) {
                self.layout_root.invalidate_ancestors_within(boundary, path);
            }
            if self.tick_isolated_boundaries(&isolated_boundaries) {
                return true;
            }
        }

        for path in &mutated_paths {
            self.layout_root.invalidate_ancestors(path);
        }
        self.tick_frame();
        true
    }
}
