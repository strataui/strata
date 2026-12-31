use super::*;

impl AppRuntime {
    pub(super) fn subtree_has_top_layer_portal(node: &LayoutNode) -> bool {
        let mut stack = vec![node];
        while let Some(curr) = stack.pop() {
            if curr.is_top_layer {
                return true;
            }
            for child in &curr.children {
                stack.push(child);
            }
        }
        false
    }

    pub(super) fn subtree_has_scrollable(node: &LayoutNode) -> bool {
        let mut stack = vec![node];
        while let Some(curr) = stack.pop() {
            if matches!(
                curr.style.overflow_x,
                strata_style::types::Overflow::Scroll | strata_style::types::Overflow::Auto
            ) || matches!(
                curr.style.overflow_y,
                strata_style::types::Overflow::Scroll | strata_style::types::Overflow::Auto
            ) {
                return true;
            }
            for child in &curr.children {
                stack.push(child);
            }
        }
        false
    }

    pub(super) fn subtree_has_scene_3d(node: &LayoutNode) -> bool {
        let mut stack = vec![node];
        while let Some(curr) = stack.pop() {
            if curr.scene_3d.is_some() {
                return true;
            }
            for child in &curr.children {
                stack.push(child);
            }
        }
        false
    }

    /// Resolves a list of `EntityId`s against `root` into their hierarchical tree paths prefixed by `prefix`.
    fn resolve_entity_paths(
        root: &LayoutNode,
        prefix: &[usize],
        entity_ids: impl Iterator<Item = strata_primitives::EntityId>,
        len: usize,
    ) -> Vec<Option<Vec<usize>>> {
        let mut by_eid: std::collections::HashMap<strata_primitives::EntityId, Vec<usize>> =
            std::collections::HashMap::with_capacity(len);
        for (idx, eid) in entity_ids.enumerate() {
            if eid.is_valid() {
                by_eid.entry(eid).or_default().push(idx);
            }
        }
        if by_eid.is_empty() {
            return Vec::new();
        }
        let mut resolved: Vec<Option<Vec<usize>>> = vec![None; len];
        let mut path_buf = prefix.to_vec();
        fn walk(
            node: &LayoutNode,
            path_buf: &mut Vec<usize>,
            by_eid: &std::collections::HashMap<strata_primitives::EntityId, Vec<usize>>,
            resolved: &mut [Option<Vec<usize>>],
        ) {
            if node.entity_id.is_valid() {
                if let Some(indices) = by_eid.get(&node.entity_id) {
                    for &slot_idx in indices {
                        resolved[slot_idx] = Some(path_buf.clone());
                    }
                }
            }
            for (i, child) in node.children.iter().enumerate() {
                path_buf.push(i);
                walk(child, path_buf, by_eid, resolved);
                path_buf.pop();
            }
        }
        walk(root, &mut path_buf, &by_eid, &mut resolved);
        resolved
    }

    /// Resolves raw compositor `IsolatedPaintSlot`s (keyed by current-frame `EntityId`) into
    /// path- and z-index-annotated runtime slots so subsequent `update_view()` passes (which mint
    /// fresh `EntityId`s) still match every isolated boundary deterministically.
    pub(super) fn bind_isolated_paint_slots(
        root: &LayoutNode,
        prefix: &[usize],
        raw_slots: Vec<strata_render::compositor::IsolatedPaintSlot>,
    ) -> Vec<RuntimeIsolatedPaintSlot> {
        if raw_slots.is_empty() {
            return Vec::new();
        }
        let mut by_eid: std::collections::HashMap<strata_primitives::EntityId, Vec<usize>> =
            std::collections::HashMap::with_capacity(raw_slots.len());
        for (idx, s) in raw_slots.iter().enumerate() {
            if s.entity_id.is_valid() {
                by_eid.entry(s.entity_id).or_default().push(idx);
            }
        }
        if by_eid.is_empty() {
            return Vec::new();
        }
        let mut resolved: Vec<Option<(Vec<usize>, Option<i32>)>> = vec![None; raw_slots.len()];
        let mut path_buf = prefix.to_vec();
        fn walk(
            node: &LayoutNode,
            path_buf: &mut Vec<usize>,
            by_eid: &std::collections::HashMap<strata_primitives::EntityId, Vec<usize>>,
            resolved: &mut [Option<(Vec<usize>, Option<i32>)>],
        ) {
            if node.entity_id.is_valid() {
                if let Some(indices) = by_eid.get(&node.entity_id) {
                    for &slot_idx in indices {
                        resolved[slot_idx] = Some((path_buf.clone(), node.style.z_index));
                    }
                }
            }
            for (i, child) in node.children.iter().enumerate() {
                path_buf.push(i);
                walk(child, path_buf, by_eid, resolved);
                path_buf.pop();
            }
        }
        walk(root, &mut path_buf, &by_eid, &mut resolved);
        raw_slots
            .into_iter()
            .zip(resolved)
            .filter_map(|(slot, info)| {
                info.map(|(path, z_index)| RuntimeIsolatedPaintSlot {
                    path,
                    z_index,
                    slot,
                })
            })
            .collect()
    }

    /// Resolves raw compositor `ScrollPaintSlot`s (keyed by current-frame `EntityId`) into
    /// path-annotated runtime slots.
    pub(super) fn bind_scroll_paint_slots(
        root: &LayoutNode,
        prefix: &[usize],
        raw_slots: Vec<strata_render::compositor::ScrollPaintSlot>,
    ) -> Vec<RuntimeScrollPaintSlot> {
        if raw_slots.is_empty() {
            return Vec::new();
        }
        let resolved = Self::resolve_entity_paths(
            root,
            prefix,
            raw_slots.iter().map(|s| s.entity_id),
            raw_slots.len(),
        );
        raw_slots
            .into_iter()
            .zip(resolved)
            .filter_map(|(slot, path_opt)| {
                path_opt.map(|path| RuntimeScrollPaintSlot { path, slot })
            })
            .collect()
    }

    /// Fuses resolution of isolated, scroll, portal, and per-node paint slots into a single
    /// layout-tree traversal (F5) using inline single-entry storage to avoid per-entity `Vec`
    /// allocations.
    #[allow(clippy::type_complexity)]
    pub(super) fn bind_all_paint_slots(
        root: &LayoutNode,
        prefix: &[usize],
        raw_iso: Vec<strata_render::compositor::IsolatedPaintSlot>,
        raw_scroll: Vec<strata_render::compositor::ScrollPaintSlot>,
        raw_portal: Vec<strata_render::compositor::PortalPaintSlot>,
        raw_node: Vec<strata_render::compositor::NodePaintSlot>,
    ) -> (
        Vec<RuntimeIsolatedPaintSlot>,
        Vec<RuntimeScrollPaintSlot>,
        Vec<RuntimePortalPaintSlot>,
        Vec<RuntimeNodePaintSlot>,
    ) {
        #[derive(Clone, Copy)]
        enum SlotRef {
            Iso(usize),
            Scroll(usize),
            Portal(usize),
            Node(usize),
        }
        enum SlotRefList {
            One(SlotRef),
            Many(Vec<SlotRef>),
        }
        impl SlotRefList {
            #[inline]
            fn push(&mut self, r: SlotRef) {
                match self {
                    Self::One(first) => {
                        let prev = *first;
                        *self = Self::Many(vec![prev, r]);
                    }
                    Self::Many(v) => v.push(r),
                }
            }
        }

        let total = raw_iso.len() + raw_scroll.len() + raw_portal.len() + raw_node.len();
        if total == 0 {
            return (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        }
        let mut by_eid: std::collections::HashMap<strata_primitives::EntityId, SlotRefList> =
            std::collections::HashMap::with_capacity(total);
        let insert_ref = |map: &mut std::collections::HashMap<
            strata_primitives::EntityId,
            SlotRefList,
        >,
                          eid: strata_primitives::EntityId,
                          r: SlotRef| {
            if !eid.is_valid() {
                return;
            }
            match map.entry(eid) {
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert(SlotRefList::One(r));
                }
                std::collections::hash_map::Entry::Occupied(mut o) => {
                    o.get_mut().push(r);
                }
            }
        };
        for (i, s) in raw_iso.iter().enumerate() {
            insert_ref(&mut by_eid, s.entity_id, SlotRef::Iso(i));
        }
        for (i, s) in raw_scroll.iter().enumerate() {
            insert_ref(&mut by_eid, s.entity_id, SlotRef::Scroll(i));
        }
        for (i, s) in raw_portal.iter().enumerate() {
            insert_ref(&mut by_eid, s.entity_id, SlotRef::Portal(i));
        }
        for (i, s) in raw_node.iter().enumerate() {
            insert_ref(&mut by_eid, s.entity_id, SlotRef::Node(i));
        }
        if by_eid.is_empty() {
            return (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        }

        let mut res_iso: Vec<Option<(Vec<usize>, Option<i32>)>> = vec![None; raw_iso.len()];
        let mut res_scroll: Vec<Option<Vec<usize>>> = vec![None; raw_scroll.len()];
        let mut res_portal: Vec<Option<Vec<usize>>> = vec![None; raw_portal.len()];
        let mut res_node: Vec<Option<Vec<usize>>> = vec![None; raw_node.len()];
        let mut path_buf = prefix.to_vec();

        #[allow(clippy::too_many_arguments)]
        fn walk(
            node: &LayoutNode,
            path_buf: &mut Vec<usize>,
            by_eid: &std::collections::HashMap<strata_primitives::EntityId, SlotRefList>,
            res_iso: &mut [Option<(Vec<usize>, Option<i32>)>],
            res_scroll: &mut [Option<Vec<usize>>],
            res_portal: &mut [Option<Vec<usize>>],
            res_node: &mut [Option<Vec<usize>>],
        ) {
            if node.entity_id.is_valid() {
                if let Some(refs) = by_eid.get(&node.entity_id) {
                    let assign = |r: SlotRef,
                                  path_buf: &Vec<usize>,
                                  z: Option<i32>,
                                  res_iso: &mut [Option<(Vec<usize>, Option<i32>)>],
                                  res_scroll: &mut [Option<Vec<usize>>],
                                  res_portal: &mut [Option<Vec<usize>>],
                                  res_node: &mut [Option<Vec<usize>>]| match r {
                        SlotRef::Iso(idx) => res_iso[idx] = Some((path_buf.clone(), z)),
                        SlotRef::Scroll(idx) => res_scroll[idx] = Some(path_buf.clone()),
                        SlotRef::Portal(idx) => res_portal[idx] = Some(path_buf.clone()),
                        SlotRef::Node(idx) => res_node[idx] = Some(path_buf.clone()),
                    };
                    match refs {
                        SlotRefList::One(r) => assign(
                            *r,
                            path_buf,
                            node.style.z_index,
                            res_iso,
                            res_scroll,
                            res_portal,
                            res_node,
                        ),
                        SlotRefList::Many(v) => {
                            for r in v {
                                assign(
                                    *r,
                                    path_buf,
                                    node.style.z_index,
                                    res_iso,
                                    res_scroll,
                                    res_portal,
                                    res_node,
                                );
                            }
                        }
                    }
                }
            }
            for (i, child) in node.children.iter().enumerate() {
                path_buf.push(i);
                walk(
                    child,
                    path_buf,
                    by_eid,
                    res_iso,
                    res_scroll,
                    res_portal,
                    res_node,
                );
                path_buf.pop();
            }
        }

        walk(
            root,
            &mut path_buf,
            &by_eid,
            &mut res_iso,
            &mut res_scroll,
            &mut res_portal,
            &mut res_node,
        );

        let bound_iso = raw_iso
            .into_iter()
            .zip(res_iso)
            .filter_map(|(slot, info)| {
                info.map(|(path, z_index)| RuntimeIsolatedPaintSlot {
                    path,
                    z_index,
                    slot,
                })
            })
            .collect();
        let bound_scroll = raw_scroll
            .into_iter()
            .zip(res_scroll)
            .filter_map(|(slot, p)| p.map(|path| RuntimeScrollPaintSlot { path, slot }))
            .collect();
        let bound_portal = raw_portal
            .into_iter()
            .zip(res_portal)
            .filter_map(|(slot, p)| p.map(|path| RuntimePortalPaintSlot { path, slot }))
            .collect();
        let bound_node = raw_node
            .into_iter()
            .zip(res_node)
            .filter_map(|(slot, p)| p.map(|path| RuntimeNodePaintSlot { path, slot }))
            .collect();
        (bound_iso, bound_scroll, bound_portal, bound_node)
    }

    /// Resolves raw compositor [`NodePaintSlot`]s into tree-path-annotated runtime slots (R4).
    pub(super) fn bind_node_paint_slots(
        root: &LayoutNode,
        prefix: &[usize],
        raw_slots: Vec<strata_render::compositor::NodePaintSlot>,
    ) -> Vec<RuntimeNodePaintSlot> {
        if raw_slots.is_empty() {
            return Vec::new();
        }
        let resolved = Self::resolve_entity_paths(
            root,
            prefix,
            raw_slots.iter().map(|s| s.entity_id),
            raw_slots.len(),
        );
        raw_slots
            .into_iter()
            .zip(resolved)
            .filter_map(|(slot, path_opt)| {
                path_opt.map(|path| RuntimeNodePaintSlot { path, slot })
            })
            .collect()
    }

    /// Returns the path of the deepest Top-Layer `<Portal>` root containing `path`, if any.
    pub(crate) fn owning_top_layer_portal_path(&self, path: &[usize]) -> Option<Vec<usize>> {
        let mut cur = &self.layout_root;
        let mut deepest_portal_len: Option<usize> = None;
        for (depth, &idx) in path.iter().enumerate() {
            cur = cur.children.get(idx)?;
            if cur.is_top_layer {
                deepest_portal_len = Some(depth + 1);
            }
        }
        deepest_portal_len.map(|len| path[..len].to_vec())
    }

    /// Computes a conservative screen-space paint damage rectangle for `node`, returning `None`
    /// if transforms may paint outside `node`'s local bounds.
    pub(crate) fn compute_node_paint_damage_rect(node: &LayoutNode) -> Option<strata_layout::Rect> {
        if !node.style.transform.is_empty()
            || (node.subtree_hit_flags & strata_layout::tree::SUBTREE_HAS_TRANSFORM) != 0
        {
            return None;
        }
        let mut rect = node.geometry.border_box;
        if (node.subtree_hit_flags & strata_layout::tree::SUBTREE_META_VALID) != 0
            && node.subtree_bounds.width > 0.0
            && node.subtree_bounds.height > 0.0
        {
            let x1 = rect.x.min(node.subtree_bounds.x);
            let y1 = rect.y.min(node.subtree_bounds.y);
            let x2 = (rect.x + rect.width).max(node.subtree_bounds.x + node.subtree_bounds.width);
            let y2 = (rect.y + rect.height).max(node.subtree_bounds.y + node.subtree_bounds.height);
            rect = strata_layout::Rect::new(x1, y1, (x2 - x1).max(0.0), (y2 - y1).max(0.0));
        }
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return None;
        }
        let mut pad_l = 4.0f32;
        let mut pad_t = 4.0f32;
        let mut pad_r = 4.0f32;
        let mut pad_b = 4.0f32;
        for sh in &node.style.box_shadow {
            if !sh.inset {
                let blur_spread = sh.blur_radius * 2.5 + sh.spread_radius.max(0.0) + 2.0;
                pad_l = pad_l.max((blur_spread - sh.offset_x).max(0.0));
                pad_r = pad_r.max((blur_spread + sh.offset_x).max(0.0));
                pad_t = pad_t.max((blur_spread - sh.offset_y).max(0.0));
                pad_b = pad_b.max((blur_spread + sh.offset_y).max(0.0));
            }
        }
        if node.style.outline_width > 0.0 {
            let out_pad = node.style.outline_width + node.style.outline_offset.max(0.0) + 2.0;
            pad_l = pad_l.max(out_pad);
            pad_t = pad_t.max(out_pad);
            pad_r = pad_r.max(out_pad);
            pad_b = pad_b.max(out_pad);
        }
        let expand_filter_padding = |filter: &strata_style::effects::BackdropFilter,
                                     pad_l: &mut f32,
                                     pad_t: &mut f32,
                                     pad_r: &mut f32,
                                     pad_b: &mut f32| {
            for op in &filter.operations {
                match *op {
                    strata_style::effects::FilterOp::Blur(r) => {
                        let b = r.max(0.0).ceil() * 3.0 + 4.0;
                        *pad_l = pad_l.max(b);
                        *pad_t = pad_t.max(b);
                        *pad_r = pad_r.max(b);
                        *pad_b = pad_b.max(b);
                    }
                    strata_style::effects::FilterOp::DropShadow {
                        offset_x,
                        offset_y,
                        blur_radius,
                        ..
                    } => {
                        let b = blur_radius.max(0.0).ceil() * 3.0 + 4.0;
                        *pad_l = pad_l.max((b - offset_x).max(0.0));
                        *pad_r = pad_r.max((b + offset_x).max(0.0));
                        *pad_t = pad_t.max((b - offset_y).max(0.0));
                        *pad_b = pad_b.max((b + offset_y).max(0.0));
                    }
                    _ => {}
                }
            }
        };
        if let Some(ref filter) = node.style.filter {
            expand_filter_padding(filter, &mut pad_l, &mut pad_t, &mut pad_r, &mut pad_b);
        }
        if let Some(ref backdrop_filter) = node.style.backdrop_filter {
            expand_filter_padding(
                backdrop_filter,
                &mut pad_l,
                &mut pad_t,
                &mut pad_r,
                &mut pad_b,
            );
        }
        Some(strata_layout::Rect::new(
            rect.x - pad_l,
            rect.y - pad_t,
            rect.width + pad_l + pad_r,
            rect.height + pad_t + pad_b,
        ))
    }

    /// Returns `true` when a newly dispatched scroll impulse (discrete or continuous) is waiting
    /// to paint its first VSync-aligned frame.
    #[inline]
    pub fn has_pending_scroll_frame(&self) -> bool {
        self.smooth_scroll_phase.first_frame_pending || self.pending_direct_scroll.is_some()
    }

    /// Consumes and returns the pending pixel-exact Cairo scroll blit hint, if any.
    #[inline]
    pub fn take_pending_scroll_blit(
        &mut self,
    ) -> Option<strata_render::compositor::ScrollBlitHint> {
        self.pending_scroll_blit.take()
    }

    /// Clears any pending scroll blit hint when a non-scroll display-list mutation occurs.
    #[inline]
    pub(crate) fn clear_pending_scroll_blit(&mut self) {
        self.pending_scroll_blit = None;
    }

    /// Consumes localized screen-space dirty rectangles queued by the most recent in-place
    /// portal or isolated hover patch, if any.
    #[inline]
    pub fn take_pending_overlay_damage_rects(&mut self) -> Option<Vec<strata_layout::Rect>> {
        self.pending_overlay_damage_rects.take()
    }

    /// Peeks at localized screen-space dirty rectangles queued by the most recent in-place
    /// portal or isolated hover patch without consuming them.
    #[inline]
    pub fn peek_pending_overlay_damage_rects(&self) -> Option<&[strata_layout::Rect]> {
        self.pending_overlay_damage_rects.as_deref()
    }

    /// Returns `true` when the most recent display-list repaint patched ONLY Top-Layer `<Portal>`
    /// slots without recompiling the underlying document or 3D viewports.
    #[inline]
    pub fn last_repaint_was_portal_only(&self) -> bool {
        self.last_repaint_portal_only
    }

    /// Number of display-list updates satisfied by splicing ONLY Top-Layer `<Portal>` slots.
    #[inline]
    pub fn portal_display_list_patches(&self) -> u64 {
        self.portal_display_list_patches
    }

    /// Returns `true` when the most recent display-list mutation touched only 2D paint/hover/
    /// transition/scroll/portal/Canvas2D state without modifying 3D viewports or layout (R3).
    #[inline]
    pub fn last_repaint_was_2d_paint_only(&self) -> bool {
        self.last_repaint_2d_paint_only
    }

    /// Number of display-list updates satisfied by per-node slice/in-place patching (R4).
    #[inline]
    pub fn node_display_list_patches(&self) -> u64 {
        self.node_display_list_patches
    }

    /// Display-list compilation/patching mode recorded for the most recent frame (R7).
    #[inline]
    pub fn last_display_list_patch_mode(&self) -> &'static str {
        self.last_display_list_patch_mode
    }

    /// Records whether the current presented frame reused the offscreen 3D scene cache (R3/R7).
    #[inline]
    pub fn set_last_overlay_only_reuse_3d(&mut self, reuse: bool) {
        self.last_overlay_only_reuse_3d = reuse;
    }

    /// System cursor theme, loaded on first use. Reading cursor files from disk costs
    /// several milliseconds and only the MCP cursor overlay needs it.
    pub fn cursor_theme(&self) -> &strata_platform::CursorTheme {
        self.cursor_theme
            .get_or_init(strata_platform::CursorTheme::load_active)
    }

    /// Marks only 3D viewports dirty without invalidating 2D layout or recompiling the display list.
    pub fn mark_viewport_3d_dirty(&mut self) {
        self.viewport_3d_dirty = true;
    }

    /// Marks callback-driven `Canvas2D` elements dirty for lightweight in-place repainting
    /// without rebuilding the DOM tree or running flex layout.
    pub fn mark_canvas2d_dirty(&mut self) {
        self.canvas_2d_dirty = true;
    }

    /// Returns `true` when any callback-driven `Canvas2D` has been marked dirty via
    /// [`Self::mark_canvas2d_dirty`], [`strata_dom::mark_canvas2d_dirty`], or `FrameOutcome`.
    pub fn poll_canvas2d_dirty(&self) -> bool {
        self.canvas_2d_dirty || strata_dom::has_canvas2d_dirty()
    }

    /// Marks a DOM/signal rebuild as deferred to the next VSync `AnimationTick` (or discrete event).
    #[inline]
    pub(crate) fn mark_deferred_rebuild(&mut self) {
        self.deferred_rebuild = true;
    }

    /// Marks a paint-only redraw as deferred to the next VSync `AnimationTick` (or discrete event).
    #[inline]
    pub(crate) fn mark_deferred_redraw(&mut self) {
        self.deferred_redraw = true;
    }

    /// Returns `true` when a high-frequency pointer/wheel event deferred a rebuild or redraw.
    #[inline]
    pub(crate) fn has_pending_deferred_commit(&self) -> bool {
        self.deferred_rebuild || self.deferred_redraw
    }

    /// Drains and returns `(deferred_rebuild, deferred_redraw)` flags.
    #[inline]
    pub(crate) fn take_deferred_commit(&mut self) -> (bool, bool) {
        let out = (self.deferred_rebuild, self.deferred_redraw);
        self.deferred_rebuild = false;
        self.deferred_redraw = false;
        out
    }

    /// Re-invokes all recorded callback-driven `Canvas2D` paint closures and patches their
    /// `DrawCommand::DrawCanvas2D` entries inside `self.display_list` in place without rebuilding
    /// the DOM tree or recalculating layout.
    ///
    /// Returns the dirty bounding rectangles of every patched canvas so software and GPU tile
    /// presenters can re-rasterize strictly the affected canvas regions.
    pub fn repaint_canvas2d_in_place(&mut self) -> Vec<strata_layout::Rect> {
        self.canvas_2d_dirty = false;
        let _ = strata_dom::take_canvas2d_dirty();
        let mut dirty_rects = Vec::with_capacity(self.canvas_2d_paint_slots.len());
        let compile_start = std::time::Instant::now();
        for slot in &self.canvas_2d_paint_slots {
            if let Some(strata_render::compositor::DrawCommand::DrawCanvas2D { bounds, commands }) =
                self.display_list.commands.get_mut(slot.cmd_idx)
            {
                let new_cmds = slot.callback.paint_with_css_vars(
                    slot.bounds.width,
                    slot.bounds.height,
                    &slot.css_vars,
                );
                *bounds = slot.bounds;
                *commands = new_cmds;
                dirty_rects.push(slot.bounds);
            }
        }
        if !dirty_rects.is_empty() {
            if self.gpu_2d_paths_enabled {
                self.gpu_path_pipeline
                    .resize(self.viewport_width, self.viewport_height);
                self.gpu_path_pipeline
                    .compile_frame(&self.display_list, None);
            }
            self.pending_scroll_blit = None;
            self.pending_overlay_damage_rects = Some(dirty_rects.clone());
            self.last_repaint_2d_paint_only = true;
            self.last_display_list_patch_mode = "Canvas2DInPlace";
            self.display_list_generation = self.display_list_generation.wrapping_add(1);
            self.frame_profile.compile += compile_start.elapsed();
        }
        dirty_rects
    }

    /// Returns `true` when any retained 3D viewport has newer camera/geometry/overlay generations
    /// than what was last presented, or when `viewport_3d_dirty` was set explicitly.
    pub fn poll_retained_3d_dirty(&self) -> bool {
        if self.viewport_3d_dirty {
            return true;
        }
        self.tracked_retained_3d
            .iter()
            .any(|(handle, last_gens)| handle.generations() != *last_gens)
    }

    /// Records the current generations of all tracked [`RetainedScene3D`] handles as presented.
    pub fn acknowledge_retained_3d_presented(&mut self) {
        self.viewport_3d_dirty = false;
        for (handle, last_gens) in &mut self.tracked_retained_3d {
            *last_gens = handle.generations();
        }
    }

    /// Returns `true` if any `<Canvas3D>` in the current blueprint opted into uncapped presentation.
    pub fn has_uncapped_canvas3d(&self) -> bool {
        fn walk(node: &NodeBlueprint) -> bool {
            if let NodeBlueprint::Element {
                attributes,
                children,
                ..
            } = node
            {
                if attributes.iter().any(|a| {
                    matches!(
                        a,
                        strata_dom::Attribute::Property { key, value }
                            if key == "data-strata-uncapped" && value == "true"
                    )
                }) {
                    return true;
                }
                if children.iter().any(walk) {
                    return true;
                }
            }
            false
        }
        walk(&self.root_blueprint)
    }

    /// Marks the compiled display list stale so the next dirty-gated compile rebuilds it.
    pub fn mark_paint_dirty(&mut self) {
        self.paint_dirty = true;
    }

    /// Whether the display list is stale relative to runtime state.
    pub fn is_paint_dirty(&self) -> bool {
        self.paint_dirty
    }

    /// Number of dirty-gated compiles that were skipped as unchanged.
    pub fn compiles_skipped(&self) -> u64 {
        self.compiles_skipped
    }

    /// Compiles the display list only when something changed since the last compile.
    /// Returns true when a compile ran.
    pub fn compile_display_list_if_dirty(&mut self) -> bool {
        if !self.paint_dirty {
            self.compiles_skipped += 1;
            return false;
        }
        self.compile_display_list();
        true
    }

    /// Generates draw commands for all computed layout rectangles using the 7-layer CSS compositor with spatial viewport scissoring.
    pub fn compile_display_list(&mut self) {
        self.compile_display_list_preserving_damage(None, false);
    }

    /// Compiles a full display list while optionally preserving localized overlay `damage_rects`
    /// and marking `last_repaint_2d_paint_only` (R3) so pure 2D hover/transition fallbacks still
    /// reuse the offscreen 3D scene cache and localize 2D rasterization to the dirty rects.
    pub(crate) fn compile_display_list_preserving_damage(
        &mut self,
        preserved_damage: Option<Vec<strata_layout::Rect>>,
        is_2d_paint_only: bool,
    ) {
        let compile_start = std::time::Instant::now();
        let viewport = if self.viewport_width > 0.0 && self.viewport_height > 0.0 {
            Some(strata_layout::Rect::new(
                0.0,
                0.0,
                self.viewport_width,
                self.viewport_height,
            ))
        } else {
            None
        };
        let scrollbar_overlays = self.build_scrollbar_overlays();
        let (
            display_list,
            raw_slots,
            raw_scroll_slots,
            mut raw_canvas2d_slots,
            mut raw_node_slots,
        ) = strata_render::compositor::Compositor::build_document_display_list_with_all_slots_and_nodes(
            &self.layout_root,
            viewport,
            &scrollbar_overlays,
        );
        self.display_list = display_list;
        let raw_portal_slots =
            strata_render::compositor::Compositor::append_top_layer_portals_with_all_slots(
                &self.layout_root,
                &mut self.display_list,
                viewport,
                &scrollbar_overlays,
                &mut raw_canvas2d_slots,
                &mut raw_node_slots,
            );
        let (iso_slots, scroll_slots, portal_slots, node_slots) = Self::bind_all_paint_slots(
            &self.layout_root,
            &[],
            raw_slots,
            raw_scroll_slots,
            raw_portal_slots,
            raw_node_slots,
        );
        self.isolated_paint_slots = iso_slots;
        self.scroll_paint_slots = scroll_slots;
        self.portal_paint_slots = portal_slots;
        self.node_paint_slots = node_slots;
        self.pending_overlay_damage_rects = preserved_damage;
        self.last_repaint_portal_only = false;
        self.last_repaint_2d_paint_only = is_2d_paint_only;
        self.last_display_list_patch_mode = "FullCompile";
        self.canvas_2d_paint_slots = raw_canvas2d_slots;
        self.canvas_2d_dirty = false;
        let _ = strata_dom::take_canvas2d_dirty();
        self.tracked_retained_3d.clear();
        for cmd in &self.display_list.commands {
            if let strata_render::compositor::DrawCommand::DrawViewport3D { scene, .. } = cmd {
                if let Some(handle) = scene.retained_handle() {
                    self.tracked_retained_3d
                        .push((handle.clone(), handle.generations()));
                }
            }
        }
        self.display_list_overlay_tail_start = self.display_list.commands.len();
        self.render_active_input_caret();
        self.render_hover_tooltip();
        if self.gpu_2d_paths_enabled {
            self.gpu_path_pipeline
                .resize(self.viewport_width, self.viewport_height);
            self.gpu_path_pipeline
                .compile_frame(&self.display_list, None);
        }
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);

        static COMPILE_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let frame = COMPILE_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if frame < 6 || frame.is_multiple_of(120) {
            perf_log_ms(
                "compile_display_list",
                compile_start,
                format!(
                    "frame {} {}x{} {} commands (gpu_2d_paths={})",
                    frame,
                    self.viewport_width,
                    self.viewport_height,
                    self.display_list.commands.len(),
                    self.gpu_2d_paths_enabled
                ),
            );
        }
    }

    /// Monotonically increasing counter bumped whenever [`Self::compile_display_list`] produces
    /// a new display list (including during in-place relayouts such as split-pane drags).
    pub fn display_list_generation(&self) -> u64 {
        self.display_list_generation
    }

    /// Controls whether [`Self::compile_display_list`] tessellates 2D GPU path segments.
    /// Backends that rasterize 2D UI via Cairo software should leave this `false` unless
    /// `STRATA_GPU_2D=1` is active.
    pub fn set_gpu_2d_paths_enabled(&mut self, enabled: bool) {
        self.gpu_2d_paths_enabled = enabled;
    }

    /// Returns whether 2D GPU path compilation is active during display-list builds.
    pub fn gpu_2d_paths_enabled(&self) -> bool {
        self.gpu_2d_paths_enabled
    }

    /// Explicitly compiles 2D GPU path segments from the current display list on demand.
    pub fn compile_gpu_paths_now(&mut self) -> usize {
        self.gpu_path_pipeline
            .resize(self.viewport_width, self.viewport_height);
        self.gpu_path_pipeline
            .compile_frame(&self.display_list, None)
    }

    /// Returns the compiled GPU path segments from the latest frame.
    #[inline]
    pub fn gpu_path_segments(&self) -> &[strata_render::gpu_path::GpuPathSegment] {
        &self.gpu_path_pipeline.batch.segments
    }

    /// Returns the raw uniform bytes for the GPU path compute pipeline.
    #[inline]
    pub fn gpu_path_uniform_bytes(&self) -> &[u8] {
        self.gpu_path_pipeline.uniform_bytes()
    }
}
