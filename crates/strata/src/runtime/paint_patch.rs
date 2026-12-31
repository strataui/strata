use super::*;

fn splice_isolated_paint_slots(
    isolated_paint_slots: &mut Vec<RuntimeIsolatedPaintSlot>,
    old_start: usize,
    old_end: usize,
    delta: isize,
    node: &LayoutNode,
    prefix: &[usize],
    mut new_iso_slots: Vec<strata_render::compositor::IsolatedPaintSlot>,
) {
    isolated_paint_slots.retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
    for s in isolated_paint_slots.iter_mut() {
        if s.slot.start >= old_end {
            s.slot.start = (s.slot.start as isize + delta) as usize;
            s.slot.end = (s.slot.end as isize + delta) as usize;
        } else if s.slot.start <= old_start && s.slot.end >= old_end {
            s.slot.end = (s.slot.end as isize + delta) as usize;
        }
    }
    for s in &mut new_iso_slots {
        s.start += old_start;
        s.end += old_start;
    }
    let bound_iso = AppRuntime::bind_isolated_paint_slots(node, prefix, new_iso_slots);
    isolated_paint_slots.extend(bound_iso);
}

#[allow(clippy::too_many_arguments)]
fn splice_scroll_paint_slots(
    scroll_paint_slots: &mut Vec<RuntimeScrollPaintSlot>,
    old_start: usize,
    old_end: usize,
    delta: isize,
    node: &LayoutNode,
    prefix: &[usize],
    mut new_scroll_slots: Vec<strata_render::compositor::ScrollPaintSlot>,
    self_thumb_override: Option<(&[usize], usize)>,
) {
    scroll_paint_slots.retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
    for s in scroll_paint_slots.iter_mut() {
        if s.slot.start >= old_end {
            s.slot.start = (s.slot.start as isize + delta) as usize;
            s.slot.end = (s.slot.end as isize + delta) as usize;
        } else if s.slot.start <= old_start && s.slot.end >= old_end {
            s.slot.end = (s.slot.end as isize + delta) as usize;
        }
        if let Some(ref mut tidx) = s.slot.thumb_cmd_idx {
            if *tidx >= old_end {
                *tidx = (*tidx as isize + delta) as usize;
            }
        }
    }
    for s in &mut new_scroll_slots {
        s.start += old_start;
        s.end += old_start;
        if let Some(ref mut tidx) = s.thumb_cmd_idx {
            *tidx += old_start;
        }
    }
    let mut bound_scroll = AppRuntime::bind_scroll_paint_slots(node, prefix, new_scroll_slots);
    if let Some((target_path, tidx)) = self_thumb_override {
        if let Some(self_slot) = bound_scroll
            .iter_mut()
            .find(|s| s.path.as_slice() == target_path)
        {
            self_slot.slot.thumb_cmd_idx = Some(tidx);
        }
    }
    scroll_paint_slots.extend(bound_scroll);
}

fn splice_canvas2d_paint_slots(
    canvas_2d_paint_slots: &mut Vec<strata_render::compositor::Canvas2DPaintSlot>,
    old_start: usize,
    old_end: usize,
    delta: isize,
    mut new_canvas2d_slots: Vec<strata_render::compositor::Canvas2DPaintSlot>,
) {
    canvas_2d_paint_slots.retain(|s| !(s.cmd_idx >= old_start && s.cmd_idx < old_end));
    for s in canvas_2d_paint_slots.iter_mut() {
        if s.cmd_idx >= old_end {
            s.cmd_idx = (s.cmd_idx as isize + delta) as usize;
        }
    }
    for s in &mut new_canvas2d_slots {
        s.cmd_idx += old_start;
    }
    canvas_2d_paint_slots.extend(new_canvas2d_slots);
}

fn splice_node_paint_slots(
    node_paint_slots: &mut Vec<RuntimeNodePaintSlot>,
    old_start: usize,
    old_end: usize,
    delta: isize,
    node: &LayoutNode,
    prefix: &[usize],
    mut new_node_slots: Vec<strata_render::compositor::NodePaintSlot>,
) {
    node_paint_slots.retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
    for s in node_paint_slots.iter_mut() {
        if s.slot.start >= old_end {
            s.slot.start = (s.slot.start as isize + delta) as usize;
            s.slot.end = (s.slot.end as isize + delta) as usize;
        } else if s.slot.start <= old_start && s.slot.end >= old_end {
            s.slot.end = (s.slot.end as isize + delta) as usize;
        }
    }
    for s in &mut new_node_slots {
        s.start += old_start;
        s.end += old_start;
    }
    let bound_nodes = AppRuntime::bind_node_paint_slots(node, prefix, new_node_slots);
    node_paint_slots.extend(bound_nodes);
}

fn shift_portal_paint_slots(
    portal_paint_slots: &mut [RuntimePortalPaintSlot],
    old_start: usize,
    old_end: usize,
    delta: isize,
) {
    for s in portal_paint_slots.iter_mut() {
        if s.slot.start >= old_end {
            s.slot.start = (s.slot.start as isize + delta) as usize;
            s.slot.end = (s.slot.end as isize + delta) as usize;
        } else if s.slot.start <= old_start && s.slot.end >= old_end {
            s.slot.end = (s.slot.end as isize + delta) as usize;
        }
    }
}

impl AppRuntime {
    fn refresh_display_list_overlay_tail(&mut self) {
        if self.active_focus.is_some()
            || self.hover_tooltip_visible
            || self.display_list.commands.len() > self.display_list_overlay_tail_start
        {
            self.display_list
                .commands
                .truncate(self.display_list_overlay_tail_start);
            self.render_active_input_caret();
            self.render_hover_tooltip();
        }
    }

    /// Re-emits only the transient overlay tail (caret + native hover tooltip), records tight
    /// damage rects for the previous and new tooltip bounds, and bumps `display_list_generation`
    /// with `last_display_list_patch_mode = "OverlayTail"`.
    pub(crate) fn refresh_display_list_overlay_tail_and_bump(&mut self) -> bool {
        if self.display_list_overlay_tail_start > self.display_list.commands.len() {
            return false;
        }
        let compile_start = std::time::Instant::now();
        let prev_bounds = self.last_hover_tooltip_bounds;
        self.display_list
            .commands
            .truncate(self.display_list_overlay_tail_start);
        self.render_active_input_caret();
        self.render_hover_tooltip();
        let next_bounds = self.last_hover_tooltip_bounds;

        let mut damage = Vec::new();
        for b in [prev_bounds, next_bounds].into_iter().flatten() {
            damage.push(strata_layout::Rect::new(
                (b.x - 4.0).max(0.0),
                (b.y - 4.0).max(0.0),
                b.width + 8.0,
                b.height + 8.0,
            ));
        }
        self.pending_overlay_damage_rects = if damage.is_empty() {
            None
        } else {
            Some(damage)
        };
        if self.gpu_2d_paths_enabled {
            self.gpu_path_pipeline
                .resize(self.viewport_width, self.viewport_height);
            self.gpu_path_pipeline
                .compile_frame(&self.display_list, None);
        }
        self.pending_scroll_blit = None;
        self.last_repaint_portal_only = false;
        self.last_repaint_2d_paint_only = true;
        self.last_display_list_patch_mode = "OverlayTail";
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);
        true
    }

    /// Splices freshly painted draw commands strictly for the dirty isolated stacking-context
    /// boundaries (`roots`) into `self.display_list` without re-walking clean siblings.
    ///
    /// Returns `true` when all boundaries were patched in place, or `false` when a full
    /// [`Self::compile_display_list`] pass is required.
    pub(super) fn patch_display_list_for_isolated_boundaries(&mut self, roots: &[&[usize]]) -> bool {
        if self.gpu_2d_paths_enabled
            || self.isolated_paint_slots.is_empty()
            || roots.is_empty()
            || self.display_list_overlay_tail_start > self.display_list.commands.len()
        {
            return false;
        }

        // Pre-validate every boundary root has a unique, valid, non-3D, same-z-index slot.
        let mut targets: Vec<(usize, &[usize])> = Vec::with_capacity(roots.len());
        for &bp_path in roots {
            let Some(node) = Self::get_layout_node(&self.layout_root, bp_path) else {
                return false;
            };
            if Self::subtree_has_scene_3d(node) {
                return false;
            }
            let mut matched_start: Option<usize> = None;
            let mut match_count = 0usize;
            for rslot in &self.isolated_paint_slots {
                if rslot.path.as_slice() == bp_path {
                    match_count += 1;
                    if rslot.z_index == node.style.z_index
                        && rslot.slot.start <= rslot.slot.end
                        && rslot.slot.end <= self.display_list_overlay_tail_start
                    {
                        matched_start = Some(rslot.slot.start);
                    }
                }
            }
            let Some(start) = matched_start else {
                return false;
            };
            if match_count != 1 {
                return false;
            }
            targets.push((start, bp_path));
        }

        // Patch right-to-left (descending start index) so splicing never invalidates earlier slots.
        targets.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));

        let compile_start = std::time::Instant::now();
        for (_orig_start, bp_path) in targets {
            let Some(slot_pos) = self
                .isolated_paint_slots
                .iter()
                .position(|s| s.path.as_slice() == bp_path)
            else {
                return false;
            };
            let rslot = self.isolated_paint_slots[slot_pos].clone();
            let Some(boundary_node) = Self::get_layout_node(&self.layout_root, bp_path) else {
                return false;
            };

            let (sub_list, new_sub_slots, new_scroll_slots, new_canvas2d_slots, new_node_slots) =
                strata_render::compositor::Compositor::paint_isolated_slot_with_all_slots(
                    boundary_node,
                    &rslot.slot,
                    &[],
                );

            let old_start = rslot.slot.start;
            let old_end = rslot.slot.end;
            let old_len = old_end - old_start;
            let new_len = sub_list.commands.len();
            let delta = new_len as isize - old_len as isize;

            self.display_list
                .commands
                .splice(old_start..old_end, sub_list.commands);

            splice_isolated_paint_slots(
                &mut self.isolated_paint_slots,
                old_start,
                old_end,
                delta,
                boundary_node,
                bp_path,
                new_sub_slots,
            );
            splice_scroll_paint_slots(
                &mut self.scroll_paint_slots,
                old_start,
                old_end,
                delta,
                boundary_node,
                bp_path,
                new_scroll_slots,
                None,
            );
            splice_canvas2d_paint_slots(
                &mut self.canvas_2d_paint_slots,
                old_start,
                old_end,
                delta,
                new_canvas2d_slots,
            );
            splice_node_paint_slots(
                &mut self.node_paint_slots,
                old_start,
                old_end,
                delta,
                boundary_node,
                bp_path,
                new_node_slots,
            );
            shift_portal_paint_slots(&mut self.portal_paint_slots, old_start, old_end, delta);
            self.display_list_overlay_tail_start =
                (self.display_list_overlay_tail_start as isize + delta) as usize;
        }

        // Refresh transient top-of-list caret / hover tooltip tail commands cleanly.
        self.refresh_display_list_overlay_tail();

        self.pending_scroll_blit = None;
        self.pending_overlay_damage_rects = None;
        self.last_repaint_portal_only = false;
        self.last_repaint_2d_paint_only = true;
        self.last_display_list_patch_mode = "IsolatedSlice";
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);
        self.isolated_display_list_patches += 1;
        true
    }

    /// Splices freshly painted draw commands strictly for a single scrolled container (`path`)
    /// into `self.display_list` without recompiling clean siblings, HUD overlays, or 3D viewports.
    ///
    /// Returns `true` when patched cleanly in-place, or `false` when a full
    /// [`Self::compile_display_list`] pass is required.
    pub(crate) fn patch_display_list_for_scroll(
        &mut self,
        path: &[usize],
        updated_thumb_bounds: Option<strata_layout::Rect>,
    ) -> bool {
        if self.gpu_2d_paths_enabled
            || self.has_anchored_portals
            || self.scroll_paint_slots.is_empty()
            || self.display_list_overlay_tail_start > self.display_list.commands.len()
        {
            return false;
        }
        let mut matched_pos: Option<usize> = None;
        let mut match_count = 0usize;
        for (idx, rslot) in self.scroll_paint_slots.iter().enumerate() {
            if rslot.path.as_slice() == path {
                match_count += 1;
                if rslot.slot.start <= rslot.slot.end
                    && rslot.slot.end <= self.display_list_overlay_tail_start
                {
                    matched_pos = Some(idx);
                }
            }
        }
        if match_count != 1 {
            return false;
        }
        let Some(slot_pos) = matched_pos else {
            return false;
        };
        let rslot = self.scroll_paint_slots[slot_pos].clone();
        // If this is a non-stacking-context slot whose thumb was hoisted into Layer 6,
        // require a valid thumb_cmd_idx so we never leave a stale scrollbar thumb behind.
        if !rslot.slot.is_stacking_context
            && rslot.slot.skip_hoisted
            && updated_thumb_bounds.is_some()
        {
            let Some(tidx) = rslot.slot.thumb_cmd_idx else {
                return false;
            };
            if tidx >= self.display_list_overlay_tail_start
                || !matches!(
                    self.display_list.commands.get(tidx),
                    Some(strata_render::compositor::DrawCommand::DrawRoundedRect { .. })
                )
            {
                return false;
            }
        }

        let Some(scroll_node) = Self::get_layout_node(&self.layout_root, path) else {
            return false;
        };
        if Self::subtree_has_scene_3d(scroll_node) {
            return false;
        }

        let compile_start = std::time::Instant::now();
        let target_ptr = scroll_node as *const LayoutNode as usize;
        let target_overlay = self
            .build_scrollbar_overlays()
            .into_iter()
            .find(|b| b.node_ptr == target_ptr);
        let local_scrollbars = if rslot.slot.is_stacking_context || !rslot.slot.skip_hoisted {
            target_overlay.iter().cloned().collect::<Vec<_>>()
        } else {
            Vec::new()
        };

        let (sub_list, new_iso_slots, new_scroll_slots, new_canvas2d_slots, new_node_slots) =
            strata_render::compositor::Compositor::paint_scroll_slot_with_all_slots(
                scroll_node,
                &rslot.slot,
                &local_scrollbars,
            );

        let old_start = rslot.slot.start;
        let old_end = rslot.slot.end;
        let old_len = old_end - old_start;
        let new_len = sub_list.commands.len();
        let delta = new_len as isize - old_len as isize;
        let shifted_thumb_idx = rslot.slot.thumb_cmd_idx.map(|tidx| {
            if tidx >= old_end {
                (tidx as isize + delta) as usize
            } else {
                tidx
            }
        });

        self.display_list
            .commands
            .splice(old_start..old_end, sub_list.commands);

        // Update hoisted Layer-6 scrollbar thumb bounds, color, and radius in-place if present.
        if let Some(tidx) = shifted_thumb_idx {
            if let Some(strata_render::compositor::DrawCommand::DrawRoundedRect {
                bounds,
                color,
                border_radius,
                ..
            }) = self.display_list.commands.get_mut(tidx)
            {
                if let Some(ref ov) = target_overlay {
                    *bounds = ov.thumb_bounds;
                    *color = ov.color;
                    *border_radius = ov.thumb_radius;
                } else if let Some(new_tb) = updated_thumb_bounds {
                    *bounds = new_tb;
                }
            }
        }

        splice_isolated_paint_slots(
            &mut self.isolated_paint_slots,
            old_start,
            old_end,
            delta,
            scroll_node,
            path,
            new_iso_slots,
        );
        splice_canvas2d_paint_slots(
            &mut self.canvas_2d_paint_slots,
            old_start,
            old_end,
            delta,
            new_canvas2d_slots,
        );
        splice_scroll_paint_slots(
            &mut self.scroll_paint_slots,
            old_start,
            old_end,
            delta,
            scroll_node,
            path,
            new_scroll_slots,
            shifted_thumb_idx.map(|tidx| (path, tidx)),
        );
        splice_node_paint_slots(
            &mut self.node_paint_slots,
            old_start,
            old_end,
            delta,
            scroll_node,
            path,
            new_node_slots,
        );
        shift_portal_paint_slots(&mut self.portal_paint_slots, old_start, old_end, delta);
        self.display_list_overlay_tail_start =
            (self.display_list_overlay_tail_start as isize + delta) as usize;

        // Refresh transient caret / hover tooltip tail commands cleanly.
        self.refresh_display_list_overlay_tail();

        self.pending_overlay_damage_rects = None;
        self.last_repaint_portal_only = false;
        self.last_repaint_2d_paint_only = true;
        self.last_display_list_patch_mode = "ScrollSlice";
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);
        self.scroll_display_list_patches += 1;
        true
    }

    /// Patches ONLY the 1–2 mutated [`RuntimeNodePaintSlot`] command slices in `self.display_list`
    /// without recompiling an entire `<Portal>` or full document (R4).
    ///
    /// When a node's repainted command slice has the exact same length as its recorded slice (the
    /// common case for `hover:bg-*`, `hover:text-*`, `active:*`, and `transition-colors`), this
    /// overwrites the commands strictly in place with zero `Vec::splice` shifting (`"InPlaceNode"`).
    /// Otherwise it splices only that node's slice (`"NodeSlice"`) and remaps affected slots.
    pub(crate) fn patch_display_list_for_nodes(
        &mut self,
        paths: &[Vec<usize>],
        damage_rects: Option<Vec<strata_layout::Rect>>,
    ) -> bool {
        if self.node_paint_slots.is_empty()
            || paths.is_empty()
            || self.display_list_overlay_tail_start > self.display_list.commands.len()
        {
            return false;
        }

        // Collapse nested paths so we never patch both an ancestor and its descendant slice.
        let mut sorted: Vec<&[usize]> = paths.iter().map(|p| p.as_slice()).collect();
        sorted.sort_unstable();
        let mut collapsed: Vec<&[usize]> = Vec::with_capacity(sorted.len());
        for p in sorted {
            if p.is_empty() {
                return false;
            }
            if collapsed.last().is_some_and(|prev| p.starts_with(prev)) {
                continue;
            }
            collapsed.push(p);
        }

        let mut targets: Vec<(usize, usize, Vec<usize>)> = Vec::with_capacity(collapsed.len());
        let mut seen_starts: Vec<usize> = Vec::with_capacity(collapsed.len());
        let lookup_node_slot = |slots: &[RuntimeNodePaintSlot], path: &[usize], tail_start: usize| -> Option<(usize, usize, bool)> {
            let mut matched: Option<(usize, usize, bool)> = None;
            let mut match_count = 0usize;
            for rslot in slots {
                if rslot.path.as_slice() == path {
                    match_count += 1;
                    if rslot.slot.start <= rslot.slot.end && rslot.slot.end <= tail_start {
                        matched = Some((rslot.slot.start, rslot.slot.end, rslot.slot.skip_hoisted));
                    }
                }
            }
            if match_count == 1 { matched } else { None }
        };
        let collect_hoisted_desc_slots = |root_node: &LayoutNode,
                                          root_path: &[usize],
                                          parent_cull: Option<strata_layout::Rect>,
                                          slots: &[RuntimeNodePaintSlot],
                                          tail_start: usize,
                                          targets: &mut Vec<(usize, usize, Vec<usize>)>,
                                          seen_starts: &mut Vec<usize>|
         -> bool {
            let mut stack: Vec<(&LayoutNode, Vec<usize>, strata_style::types::Display)> = Vec::new();
            for (i, ch) in root_node.children.iter().enumerate() {
                let mut cp = Vec::with_capacity(root_path.len() + 1);
                cp.extend_from_slice(root_path);
                cp.push(i);
                stack.push((ch, cp, root_node.style.display));
            }
            while let Some((child, child_path, parent_display)) = stack.pop() {
                if child.is_top_layer
                    || child.style.display == strata_style::types::Display::None
                    || child.style.content_visibility
                        == strata_style::types::ContentVisibility::Hidden
                {
                    continue;
                }
                let child_is_sc =
                    child.establishes_stacking_context_in(Some(parent_display), false);
                let is_hoisted =
                    child_is_sc || child.style.position != strata_style::types::Position::Static;
                if is_hoisted {
                    match lookup_node_slot(slots, &child_path, tail_start) {
                        Some((hs, he, _)) => {
                            if !seen_starts.contains(&hs) {
                                seen_starts.push(hs);
                                targets.push((hs, he, child_path.clone()));
                            }
                        }
                        None => {
                            let culled = parent_cull.is_some_and(|c| {
                                child.geometry.border_box.width > 0.0
                                    && child.geometry.border_box.height > 0.0
                                    && child.geometry.border_box.intersect(c).is_none()
                            });
                            if !culled {
                                return false;
                            }
                        }
                    }
                    // Stacking-context children paint all their own non-escaping descendants.
                    if child_is_sc {
                        continue;
                    }
                }
                for (i, gc) in child.children.iter().enumerate() {
                    let mut gp = Vec::with_capacity(child_path.len() + 1);
                    gp.extend_from_slice(&child_path);
                    gp.push(i);
                    stack.push((gc, gp, child.style.display));
                }
            }
            true
        };
        for &n_path in &collapsed {
            let Some(node) = Self::get_layout_node(&self.layout_root, n_path) else {
                return false;
            };
            if node.is_top_layer || Self::subtree_has_scene_3d(node) {
                return false;
            }
            let Some((start, end, skip_hoisted)) = lookup_node_slot(
                &self.node_paint_slots,
                n_path,
                self.display_list_overlay_tail_start,
            ) else {
                return false;
            };
            if !seen_starts.contains(&start) {
                seen_starts.push(start);
                targets.push((start, end, n_path.to_vec()));
            }
            if skip_hoisted {
                let parent_cull = self
                    .node_paint_slots
                    .iter()
                    .find(|s| s.path.as_slice() == n_path)
                    .and_then(|s| s.slot.cull());
                if !collect_hoisted_desc_slots(
                    node,
                    n_path,
                    parent_cull,
                    &self.node_paint_slots,
                    self.display_list_overlay_tail_start,
                    &mut targets,
                    &mut seen_starts,
                ) {
                    return false;
                }
            }
        }

        // Sort descending by start index so disjoint slices are patched right-to-left safely.
        targets.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
        // Ensure target command ranges are strictly disjoint (no overlapping slices).
        for win in targets.windows(2) {
            // Since sorted descending: win[0].start >= win[1].start; disjoint requires win[1].end <= win[0].start
            if win[1].1 > win[0].0 {
                return false;
            }
        }

        let compile_start = std::time::Instant::now();
        let scrollbar_overlays = self.build_scrollbar_overlays();
        let mut all_in_place = true;

        for (_orig_start, _orig_end, n_path) in &targets {
            let n_path = n_path.as_slice();
            let Some(slot_pos) = self
                .node_paint_slots
                .iter()
                .position(|s| s.path.as_slice() == n_path)
            else {
                return false;
            };
            let rslot = self.node_paint_slots[slot_pos].clone();
            let Some(node) = Self::get_layout_node(&self.layout_root, n_path) else {
                return false;
            };

            let (
                sub_list,
                new_iso_slots,
                new_scroll_slots,
                mut new_canvas2d_slots,
                mut new_node_slots,
            ) = strata_render::compositor::Compositor::paint_node_slot_full(
                node,
                &rslot.slot,
                &scrollbar_overlays,
            );

            let old_start = rslot.slot.start;
            let old_end = rslot.slot.end;
            let old_len = old_end - old_start;
            let new_len = sub_list.commands.len();

            if new_len == old_len {
                // Fast path: zero-splice in-place command overwrite (no Vec memmove or slot shift!).
                for (dst, src) in self.display_list.commands[old_start..old_end]
                    .iter_mut()
                    .zip(sub_list.commands)
                {
                    *dst = src;
                }
                if !new_canvas2d_slots.is_empty() {
                    self.canvas_2d_paint_slots
                        .retain(|s| !(s.cmd_idx >= old_start && s.cmd_idx < old_end));
                    for s in &mut new_canvas2d_slots {
                        s.cmd_idx += old_start;
                    }
                    self.canvas_2d_paint_slots.extend(new_canvas2d_slots);
                }
                if new_node_slots.len() > 1 {
                    self.node_paint_slots
                        .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
                    for s in &mut new_node_slots {
                        s.start += old_start;
                        s.end += old_start;
                    }
                    let bound = Self::bind_node_paint_slots(node, n_path, new_node_slots);
                    self.node_paint_slots.extend(bound);
                }
            } else {
                all_in_place = false;
                let delta = new_len as isize - old_len as isize;
                self.display_list
                    .commands
                    .splice(old_start..old_end, sub_list.commands);

                splice_node_paint_slots(
                    &mut self.node_paint_slots,
                    old_start,
                    old_end,
                    delta,
                    node,
                    n_path,
                    new_node_slots,
                );
                shift_portal_paint_slots(&mut self.portal_paint_slots, old_start, old_end, delta);
                splice_isolated_paint_slots(
                    &mut self.isolated_paint_slots,
                    old_start,
                    old_end,
                    delta,
                    node,
                    n_path,
                    new_iso_slots,
                );
                splice_scroll_paint_slots(
                    &mut self.scroll_paint_slots,
                    old_start,
                    old_end,
                    delta,
                    node,
                    n_path,
                    new_scroll_slots,
                    None,
                );
                splice_canvas2d_paint_slots(
                    &mut self.canvas_2d_paint_slots,
                    old_start,
                    old_end,
                    delta,
                    new_canvas2d_slots,
                );

                self.display_list_overlay_tail_start =
                    (self.display_list_overlay_tail_start as isize + delta) as usize;
            }
        }

        // Refresh transient top-of-list caret / hover tooltip tail commands cleanly.
        self.refresh_display_list_overlay_tail();

        if self.gpu_2d_paths_enabled {
            self.gpu_path_pipeline
                .resize(self.viewport_width, self.viewport_height);
            self.gpu_path_pipeline
                .compile_frame(&self.display_list, None);
        }

        let all_in_portals = collapsed
            .iter()
            .all(|p| self.owning_top_layer_portal_path(p).is_some());
        self.pending_scroll_blit = None;
        self.pending_overlay_damage_rects = damage_rects;
        self.last_repaint_portal_only = all_in_portals;
        self.last_repaint_2d_paint_only = true;
        self.last_display_list_patch_mode = if all_in_place {
            "InPlaceNode"
        } else {
            "NodeSlice"
        };
        if all_in_portals {
            self.portal_display_list_patches += 1;
        }
        self.node_display_list_patches += 1;
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);
        true
    }

    /// Splices freshly painted draw commands strictly for the specified Top-Layer `<Portal>` root
    /// slots into `self.display_list` without touching document chrome or underlying 3D viewports.
    pub(crate) fn patch_display_list_for_portals(
        &mut self,
        portal_paths: &[Vec<usize>],
        damage_rects: Option<Vec<strata_layout::Rect>>,
    ) -> bool {
        if self.portal_paint_slots.is_empty()
            || portal_paths.is_empty()
            || self.display_list_overlay_tail_start > self.display_list.commands.len()
        {
            return false;
        }

        let mut targets: Vec<(usize, &[usize])> = Vec::with_capacity(portal_paths.len());
        for p_path in portal_paths {
            let Some(node) = Self::get_layout_node(&self.layout_root, p_path) else {
                return false;
            };
            if !node.is_top_layer || Self::subtree_has_scene_3d(node) {
                return false;
            }
            let mut matched_start: Option<usize> = None;
            let mut match_count = 0usize;
            for rslot in &self.portal_paint_slots {
                if rslot.path.as_slice() == p_path.as_slice() {
                    match_count += 1;
                    if rslot.slot.start <= rslot.slot.end
                        && rslot.slot.end <= self.display_list_overlay_tail_start
                    {
                        matched_start = Some(rslot.slot.start);
                    }
                }
            }
            let Some(start) = matched_start else {
                return false;
            };
            if match_count != 1 {
                return false;
            }
            targets.push((start, p_path.as_slice()));
        }

        // Patch right-to-left (descending start index) so splicing never invalidates earlier slots.
        targets.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));

        let compile_start = std::time::Instant::now();
        let scrollbar_overlays = self.build_scrollbar_overlays();
        for (_orig_start, p_path) in targets {
            let Some(slot_pos) = self
                .portal_paint_slots
                .iter()
                .position(|s| s.path.as_slice() == p_path)
            else {
                return false;
            };
            let rslot = self.portal_paint_slots[slot_pos].clone();
            let Some(portal_node) = Self::get_layout_node(&self.layout_root, p_path) else {
                return false;
            };

            let (sub_list, new_iso_slots, new_scroll_slots, new_canvas2d_slots, new_node_slots) =
                strata_render::compositor::Compositor::paint_portal_slot_full_with_nodes(
                    portal_node,
                    &rslot.slot,
                    &scrollbar_overlays,
                );

            let old_start = rslot.slot.start;
            let old_end = rslot.slot.end;
            let old_len = old_end - old_start;
            let new_len = sub_list.commands.len();
            let delta = new_len as isize - old_len as isize;

            self.display_list
                .commands
                .splice(old_start..old_end, sub_list.commands);

            // Update this portal's end and shift any trailing portal slots.
            self.portal_paint_slots[slot_pos].slot.end = (old_end as isize + delta) as usize;
            for (idx, s) in self.portal_paint_slots.iter_mut().enumerate() {
                if idx != slot_pos && s.slot.start >= old_end {
                    s.slot.start = (s.slot.start as isize + delta) as usize;
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                }
            }

            splice_isolated_paint_slots(
                &mut self.isolated_paint_slots,
                old_start,
                old_end,
                delta,
                portal_node,
                p_path,
                new_iso_slots,
            );
            splice_scroll_paint_slots(
                &mut self.scroll_paint_slots,
                old_start,
                old_end,
                delta,
                portal_node,
                p_path,
                new_scroll_slots,
                None,
            );
            splice_canvas2d_paint_slots(
                &mut self.canvas_2d_paint_slots,
                old_start,
                old_end,
                delta,
                new_canvas2d_slots,
            );
            splice_node_paint_slots(
                &mut self.node_paint_slots,
                old_start,
                old_end,
                delta,
                portal_node,
                p_path,
                new_node_slots,
            );
            self.display_list_overlay_tail_start =
                (self.display_list_overlay_tail_start as isize + delta) as usize;
        }

        // Refresh transient top-of-list caret / hover tooltip tail commands cleanly.
        self.refresh_display_list_overlay_tail();

        if self.gpu_2d_paths_enabled {
            self.gpu_path_pipeline
                .resize(self.viewport_width, self.viewport_height);
            self.gpu_path_pipeline
                .compile_frame(&self.display_list, None);
        }

        self.pending_scroll_blit = None;
        self.pending_overlay_damage_rects = damage_rects;
        self.last_repaint_portal_only = true;
        self.last_repaint_2d_paint_only = true;
        self.last_display_list_patch_mode = "PortalSlice";
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);
        self.portal_display_list_patches += 1;
        true
    }

    /// Attempts to satisfy a paint-only restyle of `paths` by patching ONLY the 1–2 affected
    /// per-node slices (R4), falling back to Top-Layer `<Portal>` slots or isolated stacking-context
    /// slots before running a full document display-list compile.
    pub(crate) fn try_patch_display_list_for_restyled_paths(
        &mut self,
        paths: &[Vec<usize>],
        damage_rects: Option<Vec<strata_layout::Rect>>,
    ) -> bool {
        if paths.is_empty() {
            return false;
        }
        // 0. Priority fast path (R4): per-node display-list slice patching (zero-splice in-place
        //    overwrite when command count is unchanged, eliminating full portal & document recompiles).
        if self.patch_display_list_for_nodes(paths, damage_rects.clone()) {
            return true;
        }

        // 1. Check if EVERY mutated path belongs to a Top-Layer `<Portal>`.
        let mut portal_roots: Vec<Vec<usize>> = Vec::with_capacity(paths.len());
        let mut all_in_portals = true;
        for p in paths {
            if let Some(p_root) = self.owning_top_layer_portal_path(p) {
                if !portal_roots.contains(&p_root) {
                    portal_roots.push(p_root);
                }
            } else {
                all_in_portals = false;
                break;
            }
        }
        if all_in_portals
            && !portal_roots.is_empty()
            && self.patch_display_list_for_portals(&portal_roots, damage_rects.clone())
        {
            return true;
        }

        // 2. Otherwise check if EVERY mutated path sits inside a cached isolated stacking context
        //    (e.g., `position: fixed` HUD panel) without touching the rest of the document.
        if !self.isolated_paint_slots.is_empty() {
            let mut iso_roots: Vec<Vec<usize>> = Vec::with_capacity(paths.len());
            let mut all_isolated = true;
            for p in paths {
                let mut best: Option<&[usize]> = None;
                for slot in &self.isolated_paint_slots {
                    if p.starts_with(slot.path.as_slice())
                        && best.is_none_or(|b| slot.path.len() > b.len())
                    {
                        best = Some(slot.path.as_slice());
                    }
                }
                if let Some(b) = best {
                    let owned = b.to_vec();
                    if !iso_roots.contains(&owned) {
                        iso_roots.push(owned);
                    }
                } else {
                    all_isolated = false;
                    break;
                }
            }
            if all_isolated && !iso_roots.is_empty() {
                let root_slices: Vec<&[usize]> = iso_roots.iter().map(|v| v.as_slice()).collect();
                if self.patch_display_list_for_isolated_boundaries(&root_slices) {
                    self.pending_overlay_damage_rects = damage_rects;
                    return true;
                }
            }
        }

        false
    }
}
