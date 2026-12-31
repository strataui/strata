use super::slots::{HoistedKind, HoistedParticipant, SlotRecorder};
use super::{
    Canvas2DPaintSlot, ClipScrollStep, Compositor, DisplayList, DrawCommand, NodePaintSlot,
    PortalPaintSlot, ScrollbarOverlay,
};
use strata_layout::{LayoutNode, Rect};
use strata_style::types::{BorderCollapse, BorderStyle, Color, Display, Overflow, Position};

impl Compositor {
    /// Collects the border boxes of every cell in a table subtree.
    fn collect_table_cells<'a>(node: &'a LayoutNode, out: &mut Vec<&'a LayoutNode>) {
        if node.style.display == Display::TableCell {
            out.push(node);
            return;
        }
        for child in &node.children {
            Self::collect_table_cells(child, out);
        }
    }

    /// Paints the shared grid of a collapsed-border table once.
    ///
    /// Each cell paints its own border box, so adjacent rows would otherwise
    /// draw the shared horizontal border twice (one row per side) and adjacent
    /// columns would draw parallel strokes. In the collapsed model every
    /// boundary is a single line snapped to whole device pixels, matching the
    /// Chromium reference. Cell borders are suppressed separately.
    pub(super) fn paint_collapsed_table_grid(node: &LayoutNode, list: &mut DisplayList) {
        if node.style.display != Display::Table
            || node.style.border_collapse != BorderCollapse::Collapse
        {
            return;
        }

        if let Some(ref grid) = node.table_grid {
            // CSS 2.1 §17.6.2: Draw collapsed horizontal border segments centered on grid lines
            for r in 0..=grid.num_rows {
                let y = grid.row_positions[r];
                for c in 0..grid.num_cols {
                    let edge = &grid.horizontal_edges[r][c];
                    if edge.style == BorderStyle::Hidden
                        || edge.style == BorderStyle::None
                        || edge.width <= 0.0
                    {
                        continue;
                    }
                    let x0 = grid.col_positions[c];
                    let x1 = grid.col_positions[c + 1];
                    let w = (x1 - x0).max(1.0);
                    let color = edge.color.unwrap_or(node.style.color);
                    let thickness = edge.width.round().max(1.0);
                    let draw_y = (y - 0.5 * thickness).round();
                    list.push(DrawCommand::DrawRect {
                        bounds: Rect::new(x0.round(), draw_y, w.round(), thickness),
                        color,
                    });
                }
            }

            // CSS 2.1 §17.6.2: Draw collapsed vertical border segments centered on grid lines
            for r in 0..grid.num_rows {
                let y0 = grid.row_positions[r];
                let y1 = grid.row_positions[r + 1];
                let h = (y1 - y0).max(1.0);
                for c in 0..=grid.num_cols {
                    let edge = &grid.vertical_edges[r][c];
                    if edge.style == BorderStyle::Hidden
                        || edge.style == BorderStyle::None
                        || edge.width <= 0.0
                    {
                        continue;
                    }
                    let x = grid.col_positions[c];
                    let color = edge.color.unwrap_or(node.style.color);
                    let thickness = edge.width.round().max(1.0);
                    let draw_x = (x - 0.5 * thickness).round();
                    list.push(DrawCommand::DrawRect {
                        bounds: Rect::new(draw_x, y0.round(), thickness, h.round()),
                        color,
                    });
                }
            }
            return;
        }

        let mut cells: Vec<&LayoutNode> = Vec::new();
        Self::collect_table_cells(node, &mut cells);
        cells.retain(|cell| {
            cell.geometry.border_box.width > 0.0 && cell.geometry.border_box.height > 0.0
        });
        if cells.is_empty() {
            return;
        }

        let mut stroke_width = 0.0f32;
        let mut stroke_color: Option<Color> = None;
        for cell in &cells {
            let widths = cell.style.border_width;
            let width = widths
                .top
                .max(widths.right)
                .max(widths.bottom)
                .max(widths.left);
            if width > stroke_width {
                stroke_width = width;
                stroke_color = cell.style.border_color;
            }
        }
        if stroke_width <= 0.0 {
            return;
        }
        let color = stroke_color.unwrap_or(node.style.color);

        let mut xs: Vec<f32> = Vec::new();
        let mut ys: Vec<f32> = Vec::new();
        for cell in &cells {
            let b = cell.geometry.border_box;
            xs.push(b.x);
            xs.push(b.x + b.width);
            ys.push(b.y);
            ys.push(b.y + b.height);
        }
        let snap = |v: f32| v.round();
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        xs.dedup_by(|a, b| (*a - *b).abs() < 0.01);
        ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        ys.dedup_by(|a, b| (*a - *b).abs() < 0.01);

        let top = snap(*ys.first().unwrap_or(&0.0));
        let bottom = snap(*ys.last().unwrap_or(&0.0));
        let line_h = (bottom - top + 1.0).max(1.0);
        let left = snap(node.geometry.border_box.x);
        let right = snap(*xs.last().unwrap_or(&0.0));
        let line_w = (right - left).max(1.0);
        let thickness = stroke_width.round().max(1.0);

        for x in xs {
            let snapped = snap(x);
            // The final right edge paints inside the table's right boundary.
            let draw_x = if (snapped - right).abs() < 0.01 {
                snapped - thickness
            } else {
                snapped
            };
            list.push(DrawCommand::DrawRect {
                bounds: Rect::new(draw_x, top, thickness, line_h),
                color,
            });
        }

        for y in ys {
            let snapped = snap(y);
            list.push(DrawCommand::DrawRect {
                bounds: Rect::new(left, snapped, line_w, thickness),
                color,
            });
        }
    }

    /// Returns a small right-side visual overhang margin (`3.0 px`) for `overflow-x: hidden`
    /// text leaves whose text does not actually overflow their layout box, preventing minor
    /// right side-bearing / hinting / TrueType Slug AA overhang from clipping the closing glyph
    /// against its own shrink-wrapped scissor box while still respecting all ancestor clips.
    pub(super) fn non_overflowing_text_clip_overhang_x(node: &LayoutNode) -> f32 {
        if node.style.overflow_x != Overflow::Hidden
            || node.geometry.scroll_offset.x != 0.0
            || !node.children.is_empty()
            || node.geometry.content_box.width <= 0.0
        {
            return 0.0;
        }
        let content_w = node.geometry.content_box.width;
        if !node.line_boxes.is_empty() {
            let orig_ended_with_ellipsis = node
                .text
                .as_deref()
                .is_some_and(|t| t.ends_with('\u{2026}'));
            for line in &node.line_boxes {
                if line.bounds.width > content_w + 0.5 {
                    return 0.0;
                }
                if !orig_ended_with_ellipsis
                    && line
                        .text_fragments
                        .iter()
                        .any(|f| f.text.ends_with('\u{2026}'))
                {
                    return 0.0;
                }
            }
            return 3.0;
        }
        if let Some(ref text) = node.text {
            let is_mono = strata_layout::is_monospace_family(node.style.font_family);
            let (tw, _) = strata_layout::text::measure_text_bounds_styled_with_family(
                text,
                node.style.font_size,
                node.style.line_height,
                None,
                is_mono,
                node.style.font_family,
                node.style.font_weight,
                node.style.font_style,
            );
            if tw <= content_w + 0.5 {
                return 3.0;
            }
        }
        0.0
    }

    /// Evaluates if an inline element or its descendants have paintable atomic/SVG non-text visual content.
    pub(super) fn inline_has_paintable_non_text_content(node: &LayoutNode) -> bool {
        if !node.svg_items.is_empty()
            || node.svg_path.is_some()
            || node.image.is_some()
            || node.scene_3d.is_some()
        {
            return true;
        }
        for c in &node.children {
            if c.style.display != Display::Inline || Self::inline_has_paintable_non_text_content(c)
            {
                return true;
            }
        }
        false
    }

    /// Maximum allowable recursion depth for stacking context and layout node display list composition.
    pub const MAX_COMPOSITOR_DEPTH: usize = 1024;

    /// Paints a stacking context according to the 7-layer CSS 2.1 Appendix E algorithm.
    pub fn paint_stacking_context(node: &LayoutNode, list: &mut DisplayList) {
        Self::paint_stacking_context_culled(node, list, None);
    }

    /// Paints a stacking context with optional spatial viewport culling.
    pub fn paint_stacking_context_culled(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
    ) {
        Self::paint_stacking_context_guarded(node, list, cull, 0);
    }

    /// Paints a stacking context with optional spatial viewport culling and active recursion depth guard.
    pub fn paint_stacking_context_guarded(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        depth: usize,
    ) {
        Self::paint_stacking_context_guarded_with_scrollbars(node, list, cull, &[], depth);
    }

    pub(super) fn paint_stacking_context_guarded_with_scrollbars(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
        depth: usize,
    ) {
        Self::paint_stacking_context_inner(
            node,
            list,
            cull,
            cull,
            &[],
            depth == 0,
            scrollbars,
            depth,
            None,
            false,
        );
        if depth == 0 {
            Self::paint_top_layer_portals(node, list, cull, scrollbars, None, None, None);
        }
    }

    fn collect_top_layer_portals<'a>(node: &'a LayoutNode, out: &mut Vec<&'a LayoutNode>) {
        let mut stack: Vec<(&'a LayoutNode, usize)> = vec![(node, 0)];
        while let Some((cur, depth)) = stack.pop() {
            if depth > 0 && cur.is_top_layer {
                out.push(cur);
            }
            if depth >= Self::MAX_COMPOSITOR_DEPTH {
                continue;
            }
            for child in cur.children.iter().rev() {
                if child.style.display == Display::None
                    || child.style.content_visibility
                        == strata_style::types::ContentVisibility::Hidden
                {
                    continue;
                }
                stack.push((child, depth + 1));
            }
        }
    }

    pub(super) fn paint_top_layer_portals(
        node: &LayoutNode,
        list: &mut DisplayList,
        root_cull: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
        mut canvas2d_slots: Option<&mut Vec<Canvas2DPaintSlot>>,
        mut portal_slots: Option<&mut Vec<PortalPaintSlot>>,
        mut node_slots: Option<&mut Vec<NodePaintSlot>>,
    ) {
        let mut portals = Vec::new();
        Self::collect_top_layer_portals(node, &mut portals);
        for portal in portals {
            let base_offset = list.commands.len();
            let mut portal_list = DisplayList::new();
            let mut p_isolated = Vec::new();
            let mut p_scroll = Vec::new();
            let mut p_canvas2d = Vec::new();
            let mut p_nodes = Vec::new();
            let record_any = canvas2d_slots.is_some() || node_slots.is_some();
            if record_any {
                let mut recorder = SlotRecorder {
                    isolated: &mut p_isolated,
                    scroll: &mut p_scroll,
                    canvas2d: &mut p_canvas2d,
                    nodes: &mut p_nodes,
                };
                Self::paint_stacking_context_inner(
                    portal,
                    &mut portal_list,
                    root_cull,
                    root_cull,
                    &[],
                    false,
                    scrollbars,
                    1,
                    Some(&mut recorder),
                    false,
                );
                portal_list.coalesce_redundant_clips_inner(
                    &mut p_isolated,
                    &mut p_scroll,
                    &mut p_canvas2d,
                    &mut p_nodes,
                    scrollbars,
                );
            } else {
                Self::paint_stacking_context_inner(
                    portal,
                    &mut portal_list,
                    root_cull,
                    root_cull,
                    &[],
                    false,
                    scrollbars,
                    1,
                    None,
                    false,
                );
                portal_list.coalesce_redundant_clips_inner(
                    &mut [],
                    &mut [],
                    &mut [],
                    &mut [],
                    scrollbars,
                );
            }
            list.commands.extend(portal_list.commands);
            let end = list.commands.len();
            if let Some(ref mut c2d_out) = canvas2d_slots {
                for mut c in p_canvas2d {
                    c.cmd_idx += base_offset;
                    c2d_out.push(c);
                }
            }
            if let Some(ref mut nodes_out) = node_slots {
                for mut ns in p_nodes {
                    ns.start += base_offset;
                    ns.end += base_offset;
                    nodes_out.push(ns);
                }
            }
            if let Some(ref mut slots) = portal_slots {
                if portal.entity_id.is_valid() {
                    slots.push(PortalPaintSlot {
                        entity_id: portal.entity_id,
                        start: base_offset,
                        end,
                        cull: root_cull,
                    });
                }
            }
        }
    }

    fn node_clip_scroll_step(node: &LayoutNode) -> Option<ClipScrollStep> {
        let bounds = node.geometry.border_box;
        let border_radius = node.style.border_radius;
        let has_any_radius = border_radius.top_left > 0.0
            || border_radius.top_right > 0.0
            || border_radius.bottom_left > 0.0
            || border_radius.bottom_right > 0.0;
        let clips_overflow = node.style.overflow_x != Overflow::Visible
            || node.style.overflow_y != Overflow::Visible
            || node.transition_layout_width_px.is_some()
            || node.transition_layout_height_px.is_some();
        let should_clip =
            clips_overflow || (has_any_radius && (node.image.is_some() || node.scene_3d.is_some()));
        let clip = if should_clip {
            let clip_bounds = if clips_overflow
                && node.geometry.padding_box.width > 0.0
                && node.geometry.padding_box.height > 0.0
            {
                node.geometry.padding_box
            } else {
                bounds
            };
            Some((clip_bounds, border_radius))
        } else {
            None
        };
        let scroll_offset = if node.geometry.scroll_offset_applied_to_children {
            (0.0, 0.0)
        } else {
            (node.geometry.scroll_offset.x, node.geometry.scroll_offset.y)
        };
        let is_fixed_cb = node.style.establishes_fixed_containing_block();
        let is_abs_cb = node.style.position != Position::Static || is_fixed_cb;

        if clip.is_some()
            || scroll_offset.0 != 0.0
            || scroll_offset.1 != 0.0
            || is_abs_cb
            || is_fixed_cb
        {
            Some(ClipScrollStep {
                clip,
                scroll_offset,
                is_abs_cb,
                is_fixed_cb,
            })
        } else {
            None
        }
    }

    #[inline]
    pub(super) fn effective_steps(position: Position, steps: &[ClipScrollStep]) -> &[ClipScrollStep] {
        match position {
            Position::Fixed => match steps.iter().rposition(|s| s.is_fixed_cb) {
                Some(idx) => &steps[..=idx],
                None => &[],
            },
            Position::Absolute => match steps.iter().rposition(|s| s.is_abs_cb) {
                Some(idx) => &steps[..=idx],
                None => &[],
            },
            Position::Static | Position::Relative | Position::Sticky => steps,
        }
    }

    pub(super) fn push_clip_scroll_steps(steps: &[ClipScrollStep], list: &mut DisplayList) {
        for step in steps {
            if let Some((bounds, radius)) = step.clip {
                list.push(DrawCommand::PushClip { bounds, radius });
            }
            if step.scroll_offset.0 != 0.0 || step.scroll_offset.1 != 0.0 {
                let mat = strata_primitives::geom::Matrix4x4::translation(
                    -step.scroll_offset.0,
                    -step.scroll_offset.1,
                    0.0,
                );
                list.push(DrawCommand::PushTransform { matrix: mat });
            }
        }
    }

    pub(super) fn pop_clip_scroll_steps(steps: &[ClipScrollStep], list: &mut DisplayList) {
        for step in steps.iter().rev() {
            if step.scroll_offset.0 != 0.0 || step.scroll_offset.1 != 0.0 {
                list.push(DrawCommand::PopTransform);
            }
            if step.clip.is_some() {
                list.push(DrawCommand::PopClip);
            }
        }
    }

    pub(super) fn cull_with_steps(base_cull: Option<Rect>, steps: &[ClipScrollStep]) -> Option<Rect> {
        let mut current = base_cull;
        for step in steps {
            if let Some((clip_bounds, _)) = step.clip {
                if clip_bounds.width > 0.0 && clip_bounds.height > 0.0 {
                    if let Some(c) = current {
                        current = Some(
                            clip_bounds
                                .intersect(c)
                                .unwrap_or_else(|| Rect::new(0.0, 0.0, -1.0, -1.0)),
                        );
                    }
                }
            }
        }
        current
    }

    pub(super) fn subtree_has_fixed_escape(node: &LayoutNode, depth: usize) -> bool {
        if depth >= Self::MAX_COMPOSITOR_DEPTH
            || node.style.display == Display::None
            || node.is_top_layer
        {
            return false;
        }
        if node.style.position == Position::Fixed {
            return true;
        }
        if node.style.establishes_fixed_containing_block() {
            return false;
        }
        node.children
            .iter()
            .any(|c| Self::subtree_has_fixed_escape(c, depth + 1))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn collect_hoisted_participants<'a>(
        parent: &'a LayoutNode,
        current_steps: &mut Vec<ClipScrollStep>,
        negative_z: &mut Vec<HoistedParticipant<'a>>,
        auto_or_zero_z: &mut Vec<HoistedParticipant<'a>>,
        positive_z: &mut Vec<HoistedParticipant<'a>>,
        scrollbars: &[ScrollbarOverlay],
        depth: usize,
        under_node_slot: bool,
    ) {
        if depth >= Self::MAX_COMPOSITOR_DEPTH {
            return;
        }
        let has_line_boxes = !parent.line_boxes.is_empty();
        let parent_display = parent.style.display;

        for child in &parent.children {
            if child.is_top_layer
                || child.style.display == Display::None
                || child.style.content_visibility == strata_style::types::ContentVisibility::Hidden
            {
                continue;
            }
            if has_line_boxes
                && (child.text.is_some()
                    || (matches!(child.style.display, Display::Inline)
                        && !Self::inline_has_paintable_non_text_content(child)))
            {
                continue;
            }

            if child.establishes_stacking_context_in(Some(parent_display), false) {
                let z = child.style.z_index.unwrap_or(0);
                let entry = HoistedParticipant {
                    node: child,
                    kind: HoistedKind::StackingContext,
                    steps: current_steps.clone(),
                    under_node_slot: under_node_slot && z == 0,
                };
                if z < 0 {
                    negative_z.push(entry);
                } else if z > 0 {
                    positive_z.push(entry);
                } else {
                    auto_or_zero_z.push(entry);
                }
            } else {
                if child.style.position != Position::Static {
                    auto_or_zero_z.push(HoistedParticipant {
                        node: child,
                        kind: HoistedKind::PositionedNode,
                        steps: current_steps.clone(),
                        under_node_slot,
                    });
                }
                if !child.children.is_empty() {
                    let child_is_slot_cand = child.entity_id.is_valid()
                        && !child.is_top_layer
                        && child.scene_3d.is_none()
                        && Self::should_record_node_paint_slot(child)
                        && !Self::has_scrollbar(child, scrollbars)
                        && !Self::subtree_has_escaping_descendants(child, scrollbars);
                    let child_under_node_slot = under_node_slot || child_is_slot_cand;
                    let step = Self::node_clip_scroll_step(child);
                    let pushed = step.is_some();
                    if let Some(s) = step {
                        current_steps.push(s);
                    }
                    Self::collect_hoisted_participants(
                        child,
                        current_steps,
                        negative_z,
                        auto_or_zero_z,
                        positive_z,
                        scrollbars,
                        depth + 1,
                        child_under_node_slot,
                    );
                    if pushed {
                        current_steps.pop();
                    }
                }
                if Self::has_scrollbar(child, scrollbars) {
                    auto_or_zero_z.push(HoistedParticipant {
                        node: child,
                        kind: HoistedKind::Scrollbar,
                        steps: current_steps.clone(),
                        under_node_slot: false,
                    });
                }
            }
        }
    }

    pub(super) fn subtree_has_hoisted_descendants(root: &LayoutNode) -> bool {
        let mut stack: Vec<(&LayoutNode, Display)> = Vec::new();
        for child in &root.children {
            stack.push((child, root.style.display));
        }
        while let Some((cur, parent_display)) = stack.pop() {
            if cur.style.display == Display::None
                || cur.style.content_visibility == strata_style::types::ContentVisibility::Hidden
            {
                continue;
            }
            if cur.is_top_layer
                || cur.scene_3d.is_some()
                || cur.style.position != Position::Static
                || cur.establishes_stacking_context_in(Some(parent_display), false)
                || matches!(cur.style.overflow_y, Overflow::Auto | Overflow::Scroll)
                || matches!(cur.style.overflow_x, Overflow::Auto | Overflow::Scroll)
            {
                return true;
            }
            for child in &cur.children {
                stack.push((child, cur.style.display));
            }
        }
        false
    }

    pub(super) fn subtree_has_escaping_descendants(
        root: &LayoutNode,
        scrollbars: &[ScrollbarOverlay],
    ) -> bool {
        let root_fixed_cb = root.style.establishes_fixed_containing_block();
        let mut stack: Vec<(&LayoutNode, bool, usize)> = Vec::new();
        for child in &root.children {
            stack.push((child, root_fixed_cb, 1));
        }
        while let Some((cur, has_fixed_cb, depth)) = stack.pop() {
            if depth >= Self::MAX_COMPOSITOR_DEPTH
                || cur.style.display == Display::None
                || cur.style.content_visibility == strata_style::types::ContentVisibility::Hidden
            {
                continue;
            }
            if cur.is_top_layer
                || cur.scene_3d.is_some()
                || (cur.style.position == Position::Fixed && !has_fixed_cb)
                || cur.style.z_index.is_some_and(|z| z != 0)
                || Self::has_scrollbar(cur, scrollbars)
            {
                return true;
            }
            let next_fixed_cb = has_fixed_cb || cur.style.establishes_fixed_containing_block();
            for child in &cur.children {
                stack.push((child, next_fixed_cb, depth + 1));
            }
        }
        false
    }

    pub(super) fn subtree_has_top_layer_or_escaping_fixed(root: &LayoutNode) -> bool {
        let root_fixed_cb = root.style.establishes_fixed_containing_block();
        let mut stack: Vec<(&LayoutNode, bool)> = Vec::new();
        for child in &root.children {
            stack.push((child, root_fixed_cb));
        }
        while let Some((cur, has_fixed_cb)) = stack.pop() {
            if cur.style.display == Display::None
                || cur.style.content_visibility == strata_style::types::ContentVisibility::Hidden
            {
                continue;
            }
            if cur.is_top_layer
                || cur.scene_3d.is_some()
                || (cur.style.position == Position::Fixed && !has_fixed_cb)
            {
                return true;
            }
            let next_fixed_cb = has_fixed_cb || cur.style.establishes_fixed_containing_block();
            for child in &cur.children {
                stack.push((child, next_fixed_cb));
            }
        }
        false
    }

    #[inline]
    pub(super) fn should_record_node_paint_slot(node: &LayoutNode) -> bool {
        const NODE_PATCH_MASK: u16 = strata_layout::NODE_HAS_HOVER_EFFECT
            | strata_layout::NODE_HAS_ACTIVE_EFFECT
            | strata_layout::NODE_HAS_GROUP_MARKER
            | strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT
            | strata_layout::NODE_SELF_GROUP_HOVER
            | strata_layout::NODE_HAS_TRANSITION_OR_ANIM;
        (node.interaction_flags & NODE_PATCH_MASK) != 0
            || node.active_transitions
            || !node.style.transitions.is_empty()
            || !node.style.animations.is_empty()
            || node.style.contain.paint
    }
}
