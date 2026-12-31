use super::slots::SlotRecorder;
use super::{
    Canvas2DPaintSlot, Compositor, DisplayList, DrawCommand, IsolatedPaintSlot, NodePaintSlot,
    PortalPaintSlot, ScrollPaintSlot, ScrollbarOverlay,
};
use strata_layout::{LayoutNode, Rect};
use strata_primitives::geom::EdgeInsets;

impl Compositor {
    /// Compiles a layout tree root into an ordered DisplayList.
    pub fn build_display_list(root: &LayoutNode) -> DisplayList {
        Self::build_display_list_with_viewport(root, None)
    }

    #[inline]
    fn cull_rect_for_viewport(viewport: Option<Rect>) -> Option<Rect> {
        viewport.map(|vp| {
            let buffer_y = 1200.0;
            let buffer_x = 300.0;
            Rect::new(
                vp.x - buffer_x,
                vp.y - buffer_y,
                vp.width + buffer_x * 2.0,
                vp.height + buffer_y * 2.0,
            )
        })
    }

    #[inline]
    pub(super) fn has_scrollbar(node: &LayoutNode, scrollbars: &[ScrollbarOverlay]) -> bool {
        if scrollbars.is_empty() {
            return false;
        }
        let ptr = node as *const LayoutNode as usize;
        scrollbars.iter().any(|bar| bar.node_ptr == ptr)
    }

    #[inline]
    pub(super) fn emit_node_scrollbar(
        node: &LayoutNode,
        list: &mut DisplayList,
        scrollbars: &[ScrollbarOverlay],
    ) {
        if scrollbars.is_empty() {
            return;
        }
        let ptr = node as *const LayoutNode as usize;
        for bar in scrollbars {
            if bar.node_ptr == ptr {
                list.push(DrawCommand::PushClip {
                    bounds: bar.clip_bounds,
                    radius: bar.clip_radius,
                });
                list.push(DrawCommand::DrawRoundedRect {
                    bounds: bar.thumb_bounds,
                    color: bar.color,
                    border_radius: bar.thumb_radius,
                    border_width: EdgeInsets::all(0.0),
                    border_color: None,
                });
                list.push(DrawCommand::PopClip);
                break;
            }
        }
    }

    /// Compiles a layout tree root into an ordered DisplayList with spatial viewport culling.
    /// Elements outside the active viewport buffer zone are culled from command emission.
    pub fn build_display_list_with_viewport(
        root: &LayoutNode,
        viewport: Option<Rect>,
    ) -> DisplayList {
        Self::build_display_list_with_scrollbars(root, viewport, &[])
    }

    /// Compiles a layout tree root (including Top-Layer portals) into a DisplayList while emitting
    /// each scroll container's scrollbar thumb inline inside its own stacking context and clip bounds.
    pub fn build_display_list_with_scrollbars(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> DisplayList {
        let mut list = DisplayList::new();
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        Self::paint_stacking_context_guarded_with_scrollbars(
            root, &mut list, cull_rect, scrollbars, 0,
        );
        list.coalesce_redundant_clips_inner(&mut [], &mut [], &mut [], &mut [], scrollbars);
        list
    }

    /// Compiles only the document stacking contexts (excluding Top-Layer `<Portal>` overlays)
    /// so document scrollbars can be emitted before Top-Layer overlays are composited.
    pub fn build_document_display_list_with_viewport(
        root: &LayoutNode,
        viewport: Option<Rect>,
    ) -> DisplayList {
        Self::build_document_display_list_with_scrollbars(root, viewport, &[])
    }

    /// Compiles only the document stacking contexts (excluding Top-Layer `<Portal>` overlays),
    /// emitting each document scroll container's scrollbar thumb inline inside its stacking context.
    pub fn build_document_display_list_with_scrollbars(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> DisplayList {
        let mut list = DisplayList::new();
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        Self::paint_stacking_context_inner(
            root,
            &mut list,
            cull_rect,
            cull_rect,
            &[],
            true,
            scrollbars,
            0,
            None,
            false,
        );
        list.coalesce_redundant_clips_inner(&mut [], &mut [], &mut [], &mut [], scrollbars);
        list
    }

    /// Compiles the document stacking contexts and records exact command ranges for each
    /// non-top-layer isolated relayout stacking context (e.g., `position: fixed` HUD overlays)
    /// so subsequent isolated boundary updates can splice ONLY the dirty overlay's draw commands.
    pub fn build_document_display_list_with_scrollbars_and_slots(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<IsolatedPaintSlot>) {
        let (list, isolated, _scroll) =
            Self::build_document_display_list_with_scrollbars_and_all_slots(
                root, viewport, scrollbars,
            );
        (list, isolated)
    }

    /// Compiles the document stacking contexts and records exact command ranges for both
    /// isolated relayout stacking contexts (`IsolatedPaintSlot`) and eligible scroll containers
    /// (`ScrollPaintSlot`) so isolated HUD updates and scroll ticks can splice ONLY their dirty
    /// subtrees without recompiling clean siblings.
    pub fn build_document_display_list_with_scrollbars_and_all_slots(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<IsolatedPaintSlot>, Vec<ScrollPaintSlot>) {
        let (list, isolated, scroll, _canvas2d) =
            Self::build_document_display_list_with_all_slots_and_canvases(
                root, viewport, scrollbars,
            );
        (list, isolated, scroll)
    }

    /// Compiles the document stacking contexts and records command slots for isolated stacking
    /// contexts, scroll containers, and callback-driven `<Canvas2D>` elements so lightweight
    /// dirty-canvas repaints can update `DrawCommand::DrawCanvas2D` commands in place.
    pub fn build_document_display_list_with_all_slots_and_canvases(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
    ) {
        let (list, isolated, scroll, canvas2d, _nodes) =
            Self::build_document_display_list_with_all_slots_and_nodes(root, viewport, scrollbars);
        (list, isolated, scroll, canvas2d)
    }

    /// Compiles the document stacking contexts and records command slots for isolated stacking
    /// contexts, scroll containers, callback-driven `<Canvas2D>` elements, and per-node hoverable/
    /// transitionable [`NodePaintSlot`]s so hover and transition-colors updates can patch only the
    /// affected 1–2 node slices in place without recompiling the document or portals.
    pub fn build_document_display_list_with_all_slots_and_nodes(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
        Vec<NodePaintSlot>,
    ) {
        let mut list = DisplayList::new();
        let mut isolated = Vec::new();
        let mut scroll = Vec::new();
        let mut canvas2d = Vec::new();
        let mut nodes = Vec::new();
        let mut recorder = SlotRecorder {
            isolated: &mut isolated,
            scroll: &mut scroll,
            canvas2d: &mut canvas2d,
            nodes: &mut nodes,
        };
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        Self::paint_stacking_context_inner(
            root,
            &mut list,
            cull_rect,
            cull_rect,
            &[],
            true,
            scrollbars,
            0,
            Some(&mut recorder),
            false,
        );
        list.coalesce_redundant_clips_inner(
            &mut isolated,
            &mut scroll,
            &mut canvas2d,
            &mut nodes,
            scrollbars,
        );
        (list, isolated, scroll, canvas2d, nodes)
    }

    /// Re-paints a single isolated stacking context node using the exact clip/cull/depth context
    /// captured during the last full document compile.
    pub fn paint_isolated_slot(
        node: &LayoutNode,
        slot: &IsolatedPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<IsolatedPaintSlot>) {
        let (list, child_slots, _child_canvas2d) =
            Self::paint_isolated_slot_with_canvases(node, slot, scrollbars);
        (list, child_slots)
    }

    /// Re-paints a single isolated stacking context node and also returns any callback-driven
    /// [`Canvas2DPaintSlot`]s emitted inside the re-painted subtree.
    pub fn paint_isolated_slot_with_canvases(
        node: &LayoutNode,
        slot: &IsolatedPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<IsolatedPaintSlot>, Vec<Canvas2DPaintSlot>) {
        let (list, child_slots, _child_scroll, child_canvas2d, _child_nodes) =
            Self::paint_isolated_slot_with_all_slots(node, slot, scrollbars);
        (list, child_slots, child_canvas2d)
    }

    /// Re-paints a single isolated stacking context node and returns all nested isolated, scroll,
    /// Canvas2D, and per-node paint slots emitted inside the re-painted subtree.
    pub fn paint_isolated_slot_with_all_slots(
        node: &LayoutNode,
        slot: &IsolatedPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
        Vec<NodePaintSlot>,
    ) {
        let mut list = DisplayList::new();
        let mut child_slots = Vec::new();
        let mut child_scroll = Vec::new();
        let mut child_canvas2d = Vec::new();
        let mut child_nodes = Vec::new();
        let mut recorder = SlotRecorder {
            isolated: &mut child_slots,
            scroll: &mut child_scroll,
            canvas2d: &mut child_canvas2d,
            nodes: &mut child_nodes,
        };
        Self::paint_stacking_context_inner(
            node,
            &mut list,
            slot.cull,
            slot.root_cull,
            &slot.inherited_steps,
            false,
            scrollbars,
            slot.depth,
            Some(&mut recorder),
            false,
        );
        (list, child_slots, child_scroll, child_canvas2d, child_nodes)
    }

    /// Re-paints a single scrollable container slot using the exact clip/cull/depth context
    /// captured during the last full document compile.
    pub fn paint_scroll_slot(
        node: &LayoutNode,
        slot: &ScrollPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<IsolatedPaintSlot>, Vec<ScrollPaintSlot>) {
        let (list, isolated, scroll, _canvas2d) =
            Self::paint_scroll_slot_with_canvases(node, slot, scrollbars);
        (list, isolated, scroll)
    }

    /// Re-paints a single scrollable container slot and also returns any callback-driven
    /// [`Canvas2DPaintSlot`]s emitted inside the scrolled subtree.
    pub fn paint_scroll_slot_with_canvases(
        node: &LayoutNode,
        slot: &ScrollPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
    ) {
        let (list, isolated, scroll, canvas2d, _nodes) =
            Self::paint_scroll_slot_with_all_slots(node, slot, scrollbars);
        (list, isolated, scroll, canvas2d)
    }

    /// Re-paints a single scrollable container slot and returns all nested isolated, scroll,
    /// Canvas2D, and per-node paint slots emitted inside the scrolled subtree.
    pub fn paint_scroll_slot_with_all_slots(
        node: &LayoutNode,
        slot: &ScrollPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
        Vec<NodePaintSlot>,
    ) {
        let mut list = DisplayList::new();
        let mut isolated = Vec::new();
        let mut scroll = Vec::new();
        let mut canvas2d = Vec::new();
        let mut nodes = Vec::new();
        let mut recorder = SlotRecorder {
            isolated: &mut isolated,
            scroll: &mut scroll,
            canvas2d: &mut canvas2d,
            nodes: &mut nodes,
        };
        if slot.is_stacking_context {
            Self::paint_stacking_context_inner(
                node,
                &mut list,
                slot.cull,
                slot.root_cull,
                &slot.inherited_steps,
                false,
                scrollbars,
                slot.depth,
                Some(&mut recorder),
                false,
            );
        } else {
            Self::paint_node_content_inner(
                node,
                &mut list,
                slot.cull,
                slot.skip_hoisted,
                scrollbars,
                slot.depth,
                Some(&mut recorder),
                false,
            );
        }
        (list, isolated, scroll, canvas2d, nodes)
    }

    /// Re-paints a single recorded [`NodePaintSlot`] using the exact paint/cull/clip context
    /// captured during display-list compilation, returning its replacement draw commands and any
    /// nested slots emitted within the node's subtree.
    pub fn paint_node_slot_full(
        node: &LayoutNode,
        slot: &NodePaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
        Vec<NodePaintSlot>,
    ) {
        let mut list = DisplayList::new();
        let mut isolated = Vec::new();
        let mut scroll = Vec::new();
        let mut canvas2d = Vec::new();
        let mut nodes = Vec::new();
        let mut recorder = SlotRecorder {
            isolated: &mut isolated,
            scroll: &mut scroll,
            canvas2d: &mut canvas2d,
            nodes: &mut nodes,
        };
        if slot.is_stacking_context {
            Self::paint_stacking_context_inner(
                node,
                &mut list,
                slot.cull,
                slot.root_cull,
                &slot.inherited_steps,
                false,
                scrollbars,
                slot.depth,
                Some(&mut recorder),
                false,
            );
        } else {
            Self::paint_node_content_inner(
                node,
                &mut list,
                slot.cull,
                slot.skip_hoisted,
                scrollbars,
                slot.depth,
                Some(&mut recorder),
                false,
            );
        }
        list.coalesce_redundant_clips_inner(
            &mut isolated,
            &mut scroll,
            &mut canvas2d,
            &mut nodes,
            scrollbars,
        );
        (list, isolated, scroll, canvas2d, nodes)
    }

    /// Appends all Top-Layer `<Portal>` overlays to an existing DisplayList.
    pub fn append_top_layer_portals(
        root: &LayoutNode,
        list: &mut DisplayList,
        viewport: Option<Rect>,
    ) {
        Self::append_top_layer_portals_with_scrollbars(root, list, viewport, &[]);
    }

    /// Appends all Top-Layer `<Portal>` overlays to an existing DisplayList while emitting
    /// portal scroll container thumbs inline inside each portal's stacking context.
    pub fn append_top_layer_portals_with_scrollbars(
        root: &LayoutNode,
        list: &mut DisplayList,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) {
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        Self::paint_top_layer_portals(root, list, cull_rect, scrollbars, None, None, None);
    }

    /// Appends all Top-Layer `<Portal>` overlays to `list` and appends any callback-driven
    /// [`Canvas2DPaintSlot`]s inside portals to `canvas2d_slots`.
    pub fn append_top_layer_portals_with_scrollbars_and_canvases(
        root: &LayoutNode,
        list: &mut DisplayList,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
        canvas2d_slots: &mut Vec<Canvas2DPaintSlot>,
    ) {
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        Self::paint_top_layer_portals(
            root,
            list,
            cull_rect,
            scrollbars,
            Some(canvas2d_slots),
            None,
            None,
        );
    }

    /// Appends all Top-Layer `<Portal>` overlays to `list`, recording exact [`PortalPaintSlot`]
    /// command ranges for each portal root alongside any callback-driven [`Canvas2DPaintSlot`]s
    /// so portal-local hover and transition updates can patch only the affected portal in place.
    pub fn append_top_layer_portals_with_slots(
        root: &LayoutNode,
        list: &mut DisplayList,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
        canvas2d_slots: &mut Vec<Canvas2DPaintSlot>,
    ) -> Vec<PortalPaintSlot> {
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        let mut portal_slots = Vec::new();
        Self::paint_top_layer_portals(
            root,
            list,
            cull_rect,
            scrollbars,
            Some(canvas2d_slots),
            Some(&mut portal_slots),
            None,
        );
        portal_slots
    }

    /// Appends all Top-Layer `<Portal>` overlays to `list`, recording [`PortalPaintSlot`]s,
    /// [`Canvas2DPaintSlot`]s, and per-node [`NodePaintSlot`]s inside portals so hovering an item
    /// inside a large `<Portal>` dropdown patches only that single item slice in place.
    pub fn append_top_layer_portals_with_all_slots(
        root: &LayoutNode,
        list: &mut DisplayList,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
        canvas2d_slots: &mut Vec<Canvas2DPaintSlot>,
        node_slots: &mut Vec<NodePaintSlot>,
    ) -> Vec<PortalPaintSlot> {
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        let mut portal_slots = Vec::new();
        Self::paint_top_layer_portals(
            root,
            list,
            cull_rect,
            scrollbars,
            Some(canvas2d_slots),
            Some(&mut portal_slots),
            Some(node_slots),
        );
        portal_slots
    }

    /// Re-paints a single Top-Layer `<Portal>` root stacking context using the exact cull context
    /// captured during display-list compilation, returning its new draw commands and any nested
    /// isolated, scroll, and callback-driven Canvas2D slots emitted inside the portal.
    pub fn paint_portal_slot_full(
        node: &LayoutNode,
        slot: &PortalPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
    ) {
        let (list, isolated, scroll, canvas2d, _nodes) =
            Self::paint_portal_slot_full_with_nodes(node, slot, scrollbars);
        (list, isolated, scroll, canvas2d)
    }

    /// Re-paints a single Top-Layer `<Portal>` root stacking context and returns all nested
    /// isolated, scroll, Canvas2D, and per-node paint slots emitted inside the portal.
    pub fn paint_portal_slot_full_with_nodes(
        node: &LayoutNode,
        slot: &PortalPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
        Vec<NodePaintSlot>,
    ) {
        let mut list = DisplayList::new();
        let mut isolated = Vec::new();
        let mut scroll = Vec::new();
        let mut canvas2d = Vec::new();
        let mut nodes = Vec::new();
        let mut recorder = SlotRecorder {
            isolated: &mut isolated,
            scroll: &mut scroll,
            canvas2d: &mut canvas2d,
            nodes: &mut nodes,
        };
        Self::paint_stacking_context_inner(
            node,
            &mut list,
            slot.cull,
            slot.cull,
            &[],
            false,
            scrollbars,
            1,
            Some(&mut recorder),
            false,
        );
        list.coalesce_redundant_clips_inner(
            &mut isolated,
            &mut scroll,
            &mut canvas2d,
            &mut nodes,
            scrollbars,
        );
        (list, isolated, scroll, canvas2d, nodes)
    }

    /// Re-paints a single Top-Layer `<Portal>` root stacking context using the exact cull context
    /// captured during display-list compilation, returning its new draw commands and any
    /// callback-driven [`Canvas2DPaintSlot`]s emitted inside the portal.
    pub fn paint_portal_slot_with_canvases(
        node: &LayoutNode,
        slot: &PortalPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<Canvas2DPaintSlot>) {
        let (list, _, _, canvas2d) = Self::paint_portal_slot_full(node, slot, scrollbars);
        (list, canvas2d)
    }

    /// Determines if an element establishes a new Stacking Context (without parent display context).
    ///
    /// For flex/grid item `z-index` awareness, tree traversals use
    /// [`LayoutNode::establishes_stacking_context_in`].
    #[inline]
    pub fn establishes_stacking_context(node: &LayoutNode, is_root: bool) -> bool {
        node.establishes_stacking_context_in(None, is_root)
    }
}
