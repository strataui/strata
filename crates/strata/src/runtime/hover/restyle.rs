//! Hover boundary event dispatch, hover/active updates, fast subtree restyle, and layout transplant.

use super::super::*;

fn subtree_has_animations(node: &LayoutNode) -> bool {
    if !node.style.animations.is_empty() {
        return true;
    }
    node.children.iter().any(subtree_has_animations)
}

fn subtree_has_transitions(node: &LayoutNode) -> bool {
    if !node.style.transitions.is_empty() || node.active_transitions {
        return true;
    }
    node.children.iter().any(subtree_has_transitions)
}

#[allow(clippy::too_many_arguments)]
fn restyle_one_interaction_path(
    bp_root: &NodeBlueprint,
    layout_root: &mut LayoutNode,
    target_path: &[usize],
    include_active: bool,
    skip_shared_depth: usize,
    ctx: &InteractionContext,
    stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
    sheet_index: &StylesheetSelectorIndex,
    path_node_ids: &std::collections::HashMap<Vec<usize>, u64>,
    base_node_styles: &std::collections::HashMap<u64, ComputedStyle>,
    restyled_paths: &mut Vec<(Vec<usize>, bool, Option<strata_layout::Rect>)>,
    bailout: &mut Option<String>,
) -> bool {
    let mut cur_bp = bp_root;
    let mut cur_layout = layout_root;
    let mut prefix = Vec::with_capacity(target_path.len());
    let mut ancestor_stack: Vec<(&NodeBlueprint, (bool, bool, bool))> =
        Vec::with_capacity(target_path.len() + 1);
    let mut group_state = (false, false, false);

    for &idx in target_path {
        // Push current node onto ancestor stack before descending to its child.
        let next_group_state = if let NodeBlueprint::Element { classes, .. } = cur_bp {
            if AppRuntime::classes_have_group_marker(classes) {
                let self_hovered = ctx.hovered_path.is_some_and(|h| h.starts_with(&prefix));
                let self_focused = ctx.focused_path.is_some_and(|f| f.starts_with(&prefix));
                let self_active = self_hovered && ctx.is_mouse_down;
                (
                    group_state.0 || self_hovered,
                    group_state.1 || self_focused,
                    group_state.2 || self_active,
                )
            } else {
                group_state
            }
        } else {
            group_state
        };
        ancestor_stack.push((cur_bp, group_state));

        let mut flat = Vec::new();
        match cur_bp {
            NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                for c in children {
                    AppRuntime::flatten_blueprints(c, &mut flat);
                }
            }
            _ => {
                *bailout = Some("PathNotElement".to_string());
                return false;
            }
        }
        if idx >= flat.len() || idx >= cur_layout.children.len() {
            *bailout = Some("PathIndexOutOfBounds".to_string());
            return false;
        }
        let child_bp = flat[idx];
        let parent_base_style = path_node_ids
            .get(&prefix)
            .and_then(|id| base_node_styles.get(id))
            .cloned();
        prefix.push(idx);

        // If an ancestor of this path was already restyled in this pass (e.g. shared
        // hover ancestor between old_path and new_path), we are already up to date.
        if restyled_paths
            .iter()
            .any(|(rp, _, _)| prefix.starts_with(rp.as_slice()))
        {
            return true;
        }

        // Skip shared unchanged hover ancestors (prefix.len() <= skip_shared_depth) so
        // hovering between buttons inside a hoverable panel or portal only restyles the
        // diverging buttons themselves. Use O(1) precomputed `interaction_flags` when valid.
        let child_flags = cur_layout.children[idx].interaction_flags;
        let node_has_effect = prefix.len() > skip_shared_depth
            && if (child_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0 {
                (child_flags & strata_layout::NODE_HAS_HOVER_EFFECT) != 0
                    || (include_active
                        && (child_flags & strata_layout::NODE_HAS_ACTIVE_EFFECT) != 0)
            } else {
                AppRuntime::node_has_visual_hover_effects(child_bp)
                    || AppRuntime::single_node_matches_stylesheet_hover(
                        child_bp,
                        stylesheets,
                        sheet_index,
                    )
                    || (include_active
                        && (AppRuntime::node_has_active_classes(child_bp)
                            || AppRuntime::path_nodes_match_stylesheet_active(
                                &[child_bp],
                                stylesheets,
                            )))
            };
        if node_has_effect {
            let parent_style = parent_base_style.unwrap_or_else(|| cur_layout.style.clone());
            let child_layout = &mut cur_layout.children[idx];
            if subtree_has_animations(child_layout) {
                *bailout = Some("SubtreeHasKeyframeAnimation".to_string());
                return false;
            }
            let pre_damage = AppRuntime::compute_node_paint_damage_rect(child_layout);
            let has_trans = subtree_has_transitions(child_layout);
            let mut ancestors_meta = AppRuntime::materialize_ancestor_metas(
                &ancestor_stack,
                &prefix,
                ctx,
                stylesheets,
                sheet_index,
            );
            let preceding_sibs = if !stylesheets.is_empty()
                && sheet_index.has_sibling_combinator_or_positional_rules
                && idx > 0
            {
                let parent_path = &prefix[..prefix.len() - 1];
                let mut sib_path = Vec::with_capacity(prefix.len());
                sib_path.extend_from_slice(parent_path);
                sib_path.push(0);
                let mut sibs = Vec::with_capacity(idx);
                for (j, sib_bp) in flat[..idx].iter().enumerate() {
                    if let Some(last) = sib_path.last_mut() {
                        *last = j;
                    }
                    if let Some(meta) = AppRuntime::materialize_cascade_meta(
                        sib_bp,
                        &sib_path,
                        ctx,
                        next_group_state,
                    ) {
                        sibs.push(meta);
                    }
                }
                sibs
            } else {
                Vec::new()
            };
            let is_last_elem = flat.iter().rposition(|bp| {
                matches!(bp, NodeBlueprint::Element { tag, .. } if !AppRuntime::is_style_tag(tag))
            }) == Some(idx);

            let mut rebuilt = AppRuntime::build_layout_tree_full(
                child_bp,
                Some(&parent_style),
                &mut prefix,
                ctx,
                stylesheets,
                None,
                &mut ancestors_meta,
                &preceding_sibs,
                is_last_elem,
                next_group_state,
            );
            if !AppRuntime::transplant_layout_state(child_layout, &mut rebuilt) {
                *bailout = Some("TransplantMismatch".to_string());
                return false;
            }
            *child_layout = rebuilt;
            restyled_paths.push((prefix.clone(), has_trans, pre_damage));
            return true;
        }
        cur_bp = child_bp;
        cur_layout = &mut cur_layout.children[idx];
        group_state = next_group_state;
    }
    true
}

impl AppRuntime {
    /// Shared R1/R2/R7 single-hit-test pointer-move pipeline used by both live platform input
    /// (`gtk_input.rs`) and emulated MCP pointer movement (`mcp.rs`).
    ///
    /// Performs exactly one visual hit-test, times `hit_test` and `dom_listener`, gates rebuilds
    /// strictly on actual signal/focus/dynamic-text mutations (never no-op listener presence),
    /// runs paint-only hover updates, and resolves the post-hover cursor icon.
    pub(crate) fn process_pointer_move_shared(
        &mut self,
        x: f32,
        y: f32,
    ) -> (bool, bool, strata_platform::window::CursorIcon) {
        let mut needs_rebuild = false;
        let mut needs_redraw = false;

        let hit_start = std::time::Instant::now();
        let shared_hit = self.hit_test_visual_path(x, y);
        self.record_hit_test_time(hit_start.elapsed());

        let signals_before = strata_dom::reactive::has_dirty_signals();
        let focus_before = strata_dom::has_pending_focus_commands();
        let is_retained_canvas = self.target_is_retained_canvas3d_with_hit(shared_hit.as_deref());
        let dom_start = std::time::Instant::now();
        let action = self.dispatch_pointer_move_action_with_hit(x, y, shared_hit.as_deref());
        self.record_dom_listener_time(dom_start.elapsed());
        let signals_changed = !signals_before && strata_dom::reactive::has_dirty_signals();
        let focus_changed = !focus_before && strata_dom::has_pending_focus_commands();
        let dynamic_changed = self.sync_dynamic_text();
        let no_signals = !signals_before && !strata_dom::reactive::has_dirty_signals();
        let is_dom_invoked = action == PointerMoveAction::DomListenerInvoked;
        let retained_3d = is_dom_invoked && no_signals && is_retained_canvas;
        let retained_2d = is_dom_invoked && no_signals && strata_dom::has_canvas2d_dirty();
        if retained_3d || retained_2d {
            if retained_3d {
                self.mark_viewport_3d_dirty();
            }
            if retained_2d {
                self.mark_canvas2d_dirty();
            }
        } else if is_dom_invoked {
            // R1: Only rebuild when reactive signals, focus/caret, or dynamic text
            // actually mutated inside the listener — never merely because a no-op
            // onmousemove/onpointermove handler existed and returned.
            if signals_changed || focus_changed || dynamic_changed {
                needs_rebuild = true;
            } else if self.poll_retained_3d_dirty() {
                self.mark_viewport_3d_dirty();
            }
        } else if action.needs_rebuild() {
            needs_rebuild = true;
        } else if action.needs_redraw() {
            needs_redraw = true;
        }

        let hover_changed = self.update_hover_with_hit(x, y, shared_hit.clone());
        if strata_dom::reactive::has_dirty_signals() {
            needs_rebuild = true;
            needs_redraw = true;
        } else if hover_changed {
            if self.hover_is_paint_only() {
                needs_redraw = true;
            } else {
                needs_rebuild = true;
            }
        }

        let cursor = self.resolved_cursor_at_with_hit(x, y, shared_hit.as_deref());
        self.current_cursor = cursor;
        (needs_rebuild, needs_redraw, cursor)
    }

    /// Dispatches W3C boundary events (`mouseout`, `mouseleave`, `mouseover`, `mouseenter`)
    /// between the previous hover path and the newly active hover path.
    pub fn dispatch_boundary_events(
        &self,
        old_path: Option<&[usize]>,
        new_path: Option<&[usize]>,
        px: f32,
        py: f32,
    ) {
        let old_slice = old_path.unwrap_or(&[]);
        let new_slice = new_path.unwrap_or(&[]);

        let mut common_len = 0;
        if old_path.is_some() && new_path.is_some() {
            while common_len < old_slice.len()
                && common_len < new_slice.len()
                && old_slice[common_len] == new_slice[common_len]
            {
                common_len += 1;
            }
        }

        // Dispatches exit events for nodes no longer hovered (from deepest child up)
        if old_path.is_some() {
            let min_len = if new_path.is_some() {
                common_len + 1
            } else {
                0
            };
            for len in (min_len..=old_slice.len()).rev() {
                let subpath = &old_slice[..len];
                if let Some((bp, layout)) =
                    Self::find_node_by_path(&self.root_blueprint, &self.layout_root, subpath)
                {
                    self.dispatch_node_events(
                        bp,
                        layout,
                        &[
                            strata_dom::EventType::MouseOut,
                            strata_dom::EventType::MouseLeave,
                        ],
                        px,
                        py,
                    );
                }
            }
        }

        // Dispatches enter events for newly hovered nodes (from shallowest ancestor down)
        if new_path.is_some() {
            let start_len = if old_path.is_some() {
                common_len + 1
            } else {
                0
            };
            for len in start_len..=new_slice.len() {
                let subpath = &new_slice[..len];
                if let Some((bp, layout)) =
                    Self::find_node_by_path(&self.root_blueprint, &self.layout_root, subpath)
                {
                    self.dispatch_node_events(
                        bp,
                        layout,
                        &[
                            strata_dom::EventType::MouseOver,
                            strata_dom::EventType::MouseEnter,
                        ],
                        px,
                        py,
                    );
                }
            }
        }
    }

    /// Helper to invoke registered event listeners of specified types on a single blueprint node.
    pub(crate) fn dispatch_node_events(
        &self,
        bp: &NodeBlueprint,
        layout: &LayoutNode,
        event_types: &[strata_dom::EventType],
        px: f32,
        py: f32,
    ) {
        if let NodeBlueprint::Element { attributes, .. } = bp {
            for attr in attributes {
                if let strata_dom::Attribute::EventListener { event, handler } = attr {
                    if event_types.contains(event) {
                        let ev = self.create_mouse_event(
                            *event,
                            px,
                            py,
                            0,
                            0,
                            Some(&layout.geometry.border_box),
                        );
                        handler(ev);
                    }
                }
            }
        }
    }

    /// Continuously updates hover state from pointer coordinates.
    /// Dispatches boundary events and restyles paint-only hover subtrees without rebuilding on no-op listeners.
    /// Returns true if the hover target changed and a repaint or rebuild is required.
    pub fn update_hover(&mut self, px: f32, py: f32) -> bool {
        let new_path = Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py);
        self.update_hover_with_hit(px, py, new_path)
    }

    /// Shared-hit variant of [`Self::update_hover`] that reuses a precomputed visual hit-test path
    /// (R2) and evaluates hover boundary listeners in a signal-aware manner (R1) so no-op
    /// `onmouseenter`/`onmouseleave`/`onmouseover`/`onmouseout` handlers never trigger full rebuilds
    /// or fail `HoverFastPath`.
    pub fn update_hover_with_hit(
        &mut self,
        px: f32,
        py: f32,
        new_path: Option<Vec<usize>>,
    ) -> bool {
        self.last_mouse_pos = (px, py);
        if new_path == self.current_hover_path {
            if self.hover_tooltip_since.is_some() && !self.hover_tooltip_visible {
                self.hover_tooltip_anchor = (px, py);
            }
            return false;
        }

        let old_path = self.current_hover_path.take();
        self.current_hover_path = new_path.clone();

        let signals_before = strata_dom::reactive::has_dirty_signals();
        let focus_cmds_before = strata_dom::has_pending_focus_commands();
        let canvas2d_before = strata_dom::has_canvas2d_dirty();

        let listener_start = std::time::Instant::now();
        self.dispatch_boundary_events(old_path.as_deref(), new_path.as_deref(), px, py);
        self.frame_profile.dom_listener += listener_start.elapsed();

        let signals_mutated = !signals_before && strata_dom::reactive::has_dirty_signals();
        let focus_mutated = !focus_cmds_before && strata_dom::has_pending_focus_commands();
        let canvas2d_mutated = !canvas2d_before && strata_dom::has_canvas2d_dirty();
        let dynamic_text_mutated = self.sync_dynamic_text();
        if canvas2d_mutated {
            self.mark_canvas2d_dirty();
        }
        let listener_mutated_app = signals_mutated || focus_mutated || dynamic_text_mutated;

        let tooltip_changed = self.sync_hover_tooltip(px, py);

        // When both old and new hover paths exist and no sibling `:hover` combinator is active,
        // every ancestor along their longest common prefix remained `:hover` before AND after.
        // Only nodes strictly below the shared prefix flipped `:hover` state, eliminating
        // spurious repaints when moving between static children inside a hovered button or modal.
        let shared_prefix_len = match (old_path.as_deref(), new_path.as_deref()) {
            (Some(op), Some(np)) if !self.stylesheet_index.has_sibling_hover_rule => {
                Some(op.iter().zip(np.iter()).take_while(|(a, b)| a == b).count())
            }
            _ => None,
        };

        let restyle_start = std::time::Instant::now();
        let old_has_effects = old_path
            .as_deref()
            .is_some_and(|p| self.layout_path_has_visual_hover_effects_from_depth(p, shared_prefix_len));
        let new_has_effects = new_path
            .as_deref()
            .is_some_and(|p| self.layout_path_has_visual_hover_effects_from_depth(p, shared_prefix_len));

        if old_has_effects || new_has_effects {
            let layout_required = old_path.as_deref().is_some_and(|p| {
                self.layout_path_hover_affects_layout_from_depth(p, shared_prefix_len)
            }) || new_path.as_deref().is_some_and(|p| {
                self.layout_path_hover_affects_layout_from_depth(p, shared_prefix_len)
            });
            if layout_required {
                self.hover_paint_only = false;
                self.last_hover_fast_path_used = false;
                self.last_hover_fast_path_bailout = Some("HoverAffectsLayout".to_string());
                self.last_rebuild_reason =
                    RebuildReason::HoverFastPathFailed("HoverAffectsLayout".to_string());
                self.rebuild_layout_tree();
                self.frame_profile.hover_restyle += restyle_start.elapsed();
            } else {
                // Paint-only hover (even if boundary listeners existed, as long as they did not
                // mutate layout-affecting app state; if they mutated signals, caller runs update_view).
                self.hover_paint_only = !listener_mutated_app;
                let hover_start = std::time::Instant::now();
                let fast_ok = self.restyle_hover_subtrees_fast_with_skip(
                    if old_has_effects {
                        old_path.as_deref()
                    } else {
                        None
                    },
                    if new_has_effects {
                        new_path.as_deref()
                    } else {
                        None
                    },
                    shared_prefix_len,
                );
                self.last_hover_fast_path_used = fast_ok;
                if fast_ok {
                    self.last_hover_fast_path_bailout = None;
                    self.last_rebuild_reason = RebuildReason::HoverFastPath;
                } else {
                    if let Some(ref reason) = self.last_hover_fast_path_bailout {
                        self.last_rebuild_reason =
                            RebuildReason::HoverFastPathFailed(reason.clone());
                    }
                    self.restyle_for_hover_paint();
                }
                let elapsed = hover_start.elapsed();
                self.frame_profile.style_cascade += elapsed;
                self.frame_profile.hover_restyle += restyle_start.elapsed();
                if perf_logging_enabled() {
                    perf_log_ms(
                        "hover_repaint",
                        hover_start,
                        if fast_ok {
                            "paint-only hover (fast)"
                        } else {
                            "paint-only hover (full)"
                        },
                    );
                }
            }
            true
        } else if listener_mutated_app {
            self.hover_paint_only = false;
            self.frame_profile.hover_restyle += restyle_start.elapsed();
            true
        } else if tooltip_changed {
            if !self.hover_tooltip_visible && self.last_hover_tooltip_bounds.is_none() {
                self.hover_paint_only = false;
                self.frame_profile.hover_restyle += restyle_start.elapsed();
                false
            } else {
                self.hover_paint_only = true;
                if !self.refresh_display_list_overlay_tail_and_bump() {
                    self.compile_display_list_preserving_damage(None, true);
                }
                self.frame_profile.hover_restyle += restyle_start.elapsed();
                true
            }
        } else {
            self.hover_paint_only = false;
            false
        }
    }

    /// Re-applies hover/active styles, synchronizes CSS transitions, and recompiles paint commands without re-running layout when paint-only.
    ///
    /// Paint-only hover variants (`hover:bg-*`, `hover:text-*`, `hover:underline`,
    /// shadows, opacity, `<style>` `:hover` color/background rules) do not change box geometry.
    /// Rebuilding the tree carries the new styles; the previous geometry, line boxes, and inline item streams
    /// are transplanted so the display list can be recompiled immediately.
    pub fn restyle_for_hover_paint(&mut self) {
        self.capture_previous_node_sizes();
        let ctx = self.interaction_context();
        let new_tree = Self::build_layout_tree_with_interaction(&self.root_blueprint, &ctx);
        self.last_built_is_mouse_down = self.is_mouse_down;
        let mut previous = std::mem::replace(&mut self.layout_root, new_tree);
        let transplanted = Self::transplant_layout_state(&mut previous, &mut self.layout_root);
        let now_ms = self.now_ms();
        self.sync_tree_animations(now_ms);
        let mut layout_node_ids = self.transition_manager.layout_affecting_node_ids();
        layout_node_ids.extend(self.animation_manager.layout_affecting_node_ids());
        let has_layout_transition = self.transition_manager.has_layout_affecting_transitions()
            || self.animation_manager.has_layout_affecting_animations();
        if transplanted && !has_layout_transition {
            strata_layout::box_model::refresh_inline_fragment_styles(&mut self.layout_root);
        } else {
            if transplanted {
                self.unapply_scroll_offsets();
            } else {
                self.applied_scroll_offsets.clear();
                self.applied_portal_offsets.clear();
            }
            if has_layout_transition {
                self.invalidate_layout_for_node_ids(&layout_node_ids);
            }
            let localized_layout = if let Some(ref path) = self.current_hover_path {
                self.layout_root.compute_subgrid_or_boundary_layout(path)
            } else {
                false
            };
            if !localized_layout {
                self.layout_root
                    .compute_layout(self.viewport_width, self.viewport_height);
            }
            Self::sync_layout_to_ir(&self.layout_root, &mut self.ir_graph);
            self.layout_computations += 1;
            self.apply_viewport_clamps();
            self.apply_scroll_offsets();
        }
        self.sync_active_input_layout();
        self.compile_display_list_preserving_damage(None, transplanted && !has_layout_transition);
    }

    /// Fast paint-only hover restyle that updates only the diverging subtrees along
    /// `old_path` and `new_path`, supporting static `<style>` sheets (`:root` variables,
    /// `.class:hover`, `.parent:hover .child`), `group-hover:`, and unrelated active transitions.
    pub(crate) fn restyle_hover_subtrees_fast(
        &mut self,
        old_path: Option<&[usize]>,
        new_path: Option<&[usize]>,
    ) -> bool {
        self.restyle_interaction_subtrees_fast_with_skip(old_path, new_path, false, None)
    }

    pub(crate) fn restyle_hover_subtrees_fast_with_skip(
        &mut self,
        old_path: Option<&[usize]>,
        new_path: Option<&[usize]>,
        shared_prefix_len: Option<usize>,
    ) -> bool {
        self.restyle_interaction_subtrees_fast_with_skip(
            old_path,
            new_path,
            false,
            shared_prefix_len,
        )
    }

    pub(crate) fn restyle_interaction_subtrees_fast(
        &mut self,
        old_path: Option<&[usize]>,
        new_path: Option<&[usize]>,
        include_active: bool,
    ) -> bool {
        self.restyle_interaction_subtrees_fast_with_skip(old_path, new_path, include_active, None)
    }

    pub(crate) fn restyle_interaction_subtrees_fast_with_skip(
        &mut self,
        old_path: Option<&[usize]>,
        new_path: Option<&[usize]>,
        include_active: bool,
        shared_prefix_len: Option<usize>,
    ) -> bool {
        let root_hover_flipped = include_active || shared_prefix_len.is_none();
        let root_has_effect = if (self.layout_root.interaction_flags
            & strata_layout::NODE_INTERACTION_FLAGS_VALID)
            != 0
        {
            (self.layout_root.interaction_flags & strata_layout::NODE_HAS_HOVER_EFFECT) != 0
                || (include_active
                    && (self.layout_root.interaction_flags & strata_layout::NODE_HAS_ACTIVE_EFFECT)
                        != 0)
        } else {
            Self::node_has_visual_hover_effects(&self.root_blueprint)
                || Self::single_node_matches_stylesheet_hover(
                    &self.root_blueprint,
                    &self.cached_stylesheets,
                    &self.stylesheet_index,
                )
                || (include_active
                    && (Self::node_has_active_classes(&self.root_blueprint)
                        || Self::path_nodes_match_stylesheet_active(
                            &[&self.root_blueprint],
                            &self.cached_stylesheets,
                        )))
        };
        if root_hover_flipped && root_has_effect {
            self.last_hover_fast_path_bailout = Some("RootHasHoverEffects".to_string());
            return false;
        }
        if self.stylesheet_index.has_sibling_hover_rule {
            self.last_hover_fast_path_bailout =
                Some("StylesheetSiblingHoverCombinator".to_string());
            return false;
        }

        let skip_shared_depth = if include_active {
            0
        } else {
            shared_prefix_len.unwrap_or(0)
        };

        let hovered_owned = self.current_hover_path.clone();
        let focused_owned = self.current_focus_path.clone();
        let ctx = InteractionContext {
            hovered_path: hovered_owned.as_deref(),
            focused_path: focused_owned.as_deref(),
            is_mouse_down: self.is_mouse_down,
            is_dark_mode: self.is_dark_mode,
        };
        let mut restyled_paths: Vec<(Vec<usize>, bool, Option<strata_layout::Rect>)> = Vec::new();
        let mut bailout: Option<String> = None;

        if let Some(p) = old_path {
            if !restyle_one_interaction_path(
                &self.root_blueprint,
                &mut self.layout_root,
                p,
                include_active,
                skip_shared_depth,
                &ctx,
                &self.cached_stylesheets,
                &self.stylesheet_index,
                &self.path_node_ids,
                &self.base_node_styles,
                &mut restyled_paths,
                &mut bailout,
            ) {
                self.last_hover_fast_path_bailout = bailout;
                return false;
            }
        }
        if let Some(p) = new_path {
            if !restyle_one_interaction_path(
                &self.root_blueprint,
                &mut self.layout_root,
                p,
                include_active,
                skip_shared_depth,
                &ctx,
                &self.cached_stylesheets,
                &self.stylesheet_index,
                &self.path_node_ids,
                &self.base_node_styles,
                &mut restyled_paths,
                &mut bailout,
            ) {
                self.last_hover_fast_path_bailout = bailout;
                return false;
            }
        }

        // Sync paint-only transitions strictly on restyled subtrees BEFORE refreshing
        // inline fragment styles so frame 0 paints the interpolated start color rather
        // than flashing the final target text color.
        let now_ms = self.now_ms();
        let anims_active = self.had_active_animations || self.has_active_animations();
        for (path, has_trans, _) in &restyled_paths {
            if *has_trans {
                self.sync_subtree_paint_transitions(path, now_ms);
            } else if anims_active {
                self.sync_subtree_base_styles(path);
            }
        }
        let mut all_damage_known = !restyled_paths.is_empty();
        let mut damage_rects = Vec::with_capacity(restyled_paths.len() * 2);
        for (path, _, pre_damage) in &restyled_paths {
            if let Some(node) = Self::find_layout_node_mut(&mut self.layout_root, path) {
                strata_layout::box_model::refresh_inline_fragment_styles(node);
            }
            if all_damage_known {
                match (
                    *pre_damage,
                    Self::get_layout_node(&self.layout_root, path)
                        .and_then(Self::compute_node_paint_damage_rect),
                ) {
                    (Some(pre), Some(post)) => {
                        let x1 = pre.x.min(post.x);
                        let y1 = pre.y.min(post.y);
                        let x2 = (pre.x + pre.width).max(post.x + post.width);
                        let y2 = (pre.y + pre.height).max(post.y + post.height);
                        damage_rects.push(strata_layout::Rect::new(
                            x1,
                            y1,
                            (x2 - x1).max(0.0),
                            (y2 - y1).max(0.0),
                        ));
                    }
                    _ => {
                        all_damage_known = false;
                    }
                }
            }
        }

        self.last_built_is_mouse_down = self.is_mouse_down;
        self.last_hover_fast_path_bailout = None;
        self.sync_active_input_layout();

        let restyled_only_paths: Vec<Vec<usize>> =
            restyled_paths.into_iter().map(|(p, _, _)| p).collect();
        let damage_opt = if all_damage_known && !damage_rects.is_empty() {
            Some(damage_rects)
        } else {
            None
        };
        if !self.try_patch_display_list_for_restyled_paths(&restyled_only_paths, damage_opt.clone())
        {
            self.compile_display_list_preserving_damage(damage_opt, true);
        }
        true
    }

    /// Returns `true` when the currently hovered path matches any `active:` utility class
    /// or stylesheet `:active` rule that can visually respond to pointer press/release.
    pub(crate) fn path_has_active_styles(&self) -> bool {
        let Some(ref path) = self.current_hover_path else {
            return false;
        };
        let mut cur_layout = &self.layout_root;
        let mut all_flags_valid =
            (cur_layout.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0;
        if all_flags_valid
            && (cur_layout.interaction_flags & strata_layout::NODE_HAS_ACTIVE_EFFECT) != 0
        {
            return true;
        }
        for &idx in path {
            let Some(child) = cur_layout.children.get(idx) else {
                break;
            };
            cur_layout = child;
            if (cur_layout.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0 {
                if (cur_layout.interaction_flags & strata_layout::NODE_HAS_ACTIVE_EFFECT) != 0 {
                    return true;
                }
            } else {
                all_flags_valid = false;
            }
        }
        if all_flags_valid {
            return false;
        }
        let mut path_nodes: Vec<&NodeBlueprint> = Vec::with_capacity(path.len() + 1);
        let mut cur_bp = &self.root_blueprint;
        if Self::node_has_active_classes(cur_bp) {
            return true;
        }
        path_nodes.push(cur_bp);
        for &idx in path {
            let mut flat = Vec::new();
            match cur_bp {
                NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                }
                _ => break,
            }
            if idx >= flat.len() {
                break;
            }
            cur_bp = flat[idx];
            if Self::node_has_active_classes(cur_bp) {
                return true;
            }
            path_nodes.push(cur_bp);
        }
        Self::path_nodes_match_stylesheet_active(&path_nodes, &self.cached_stylesheets)
    }

    /// Re-applies `:active` styles only when the hovered path can visually react
    /// to pointer press/release, returning `true` if a repaint is needed.
    pub fn restyle_for_active_change(&mut self) -> bool {
        if !self.path_has_active_styles() {
            return false;
        }
        let hovered = self.current_hover_path.clone();
        if self.restyle_interaction_subtrees_fast(None, hovered.as_deref(), true) {
            return true;
        }
        self.restyle_for_hover_paint();
        true
    }

    /// Copies resolved geometry and text state from a previous tree into a newly styled tree.
    pub(crate) fn transplant_layout_state(
        previous: &mut LayoutNode,
        next: &mut LayoutNode,
    ) -> bool {
        if previous.children.len() != next.children.len() {
            return false;
        }
        next.geometry = previous.geometry;
        next.line_boxes = std::mem::take(&mut previous.line_boxes);
        next.inline_items = std::mem::take(&mut previous.inline_items);
        next.layout_cache = previous.layout_cache;
        next.measure_cache = previous.measure_cache;
        next.intrinsic_cache = previous.intrinsic_cache.clone();
        next.last_child_layout_content = previous.last_child_layout_content;
        next.children_layout_clean = previous.children_layout_clean;
        next.last_preserved_box = previous.last_preserved_box;
        next.applied_relative_offset = previous.applied_relative_offset;
        next.subtree_hit_flags = previous.subtree_hit_flags;
        next.subtree_bounds = previous.subtree_bounds;
        for (prev_child, next_child) in previous.children.iter_mut().zip(next.children.iter_mut()) {
            if !Self::transplant_layout_state(prev_child, next_child) {
                return false;
            }
        }
        true
    }

    /// Clears any active hover state when the pointer departs the window surface.
    pub fn clear_hover(&mut self) -> bool {
        if self.current_hover_path.is_none() {
            if self.dismiss_hover_tooltip() {
                self.hover_paint_only = true;
                self.compile_display_list_preserving_damage(None, true);
                return true;
            }
            return false;
        }
        let old_path = self.current_hover_path.take();
        let signals_before = strata_dom::reactive::has_dirty_signals();
        let focus_cmds_before = strata_dom::has_pending_focus_commands();
        let canvas2d_before = strata_dom::has_canvas2d_dirty();
        self.dispatch_boundary_events(
            old_path.as_deref(),
            None,
            self.last_mouse_pos.0,
            self.last_mouse_pos.1,
        );
        let signals_mutated = !signals_before && strata_dom::reactive::has_dirty_signals();
        let focus_mutated = !focus_cmds_before && strata_dom::has_pending_focus_commands();
        let canvas2d_mutated = !canvas2d_before && strata_dom::has_canvas2d_dirty();
        let dynamic_text_mutated = self.sync_dynamic_text();
        if canvas2d_mutated {
            self.mark_canvas2d_dirty();
        }
        let listener_mutated_app = signals_mutated || focus_mutated || dynamic_text_mutated;

        let tooltip_dismissed = self.dismiss_hover_tooltip();
        let old_has_effects = old_path
            .as_deref()
            .is_some_and(|p| self.layout_path_has_visual_hover_effects_from_depth(p, None));
        if old_has_effects {
            let layout_required = old_path
                .as_deref()
                .is_some_and(|p| self.layout_path_hover_affects_layout_from_depth(p, None));
            if layout_required {
                self.hover_paint_only = false;
                self.last_hover_fast_path_used = false;
                self.last_hover_fast_path_bailout = Some("HoverAffectsLayout".to_string());
                self.rebuild_layout_tree();
            } else {
                self.hover_paint_only = !listener_mutated_app;
                let hover_start = std::time::Instant::now();
                let fast_ok = self.restyle_hover_subtrees_fast(old_path.as_deref(), None);
                self.last_hover_fast_path_used = fast_ok;
                if !fast_ok {
                    self.restyle_for_hover_paint();
                }
                self.frame_profile.style_cascade += hover_start.elapsed();
                if perf_logging_enabled() {
                    perf_log_ms(
                        "hover_repaint",
                        hover_start,
                        if fast_ok {
                            "paint-only clear_hover (fast)"
                        } else {
                            "paint-only clear_hover (full)"
                        },
                    );
                }
            }
            true
        } else if listener_mutated_app {
            self.hover_paint_only = false;
            true
        } else if tooltip_dismissed {
            self.hover_paint_only = true;
            self.compile_display_list_preserving_damage(None, true);
            true
        } else {
            self.hover_paint_only = false;
            false
        }
    }
}
