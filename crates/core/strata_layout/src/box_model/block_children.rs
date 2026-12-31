//! Block formatting context child layout, floats, margin collapsing, and IFC dispatch.

use super::{
    clear_inline_descendant_line_boxes, collapse_margins, collect_inline_items_from_children,
    inline_style_from_computed_style, is_inline_phrasing_node,
    propagate_atomic_bounds_to_inline_descendants, resolve_dimension_with_node,
    translate_node_and_descendants, truncate_inline_overflow,
};
use crate::tree::LayoutNode;
use strata_style::types::{Dimension, Position};

/// Positions in-flow block children vertically with CSS 2.1 §8.3.1 margin collapsing, IFC, and floats.
pub fn solve_block_children(
    node: &mut LayoutNode,
    content_width: f32,
    available_height: f32,
) -> f32 {
    solve_block_children_with_exclusions(node, content_width, available_height, None, 0.0)
}

/// Positions in-flow block children with active exclusion space tracking and float dispatch.
pub fn solve_block_children_with_exclusions(
    node: &mut LayoutNode,
    content_width: f32,
    available_height: f32,
    parent_exclusions: Option<&mut crate::exclusions::ExclusionSpace>,
    bfc_offset_y: f32,
) -> f32 {
    solve_block_children_with_exclusions_guarded(
        node,
        content_width,
        available_height,
        parent_exclusions,
        bfc_offset_y,
        crate::tree::LayoutDepthGuard::root(),
    )
}

/// Returns true if an in-flow block element has zero computed height, no padding or border,
/// and no in-flow content, allowing its top and bottom margins to collapse through under CSS 2.1 §8.3.1.
#[inline]
pub fn is_empty_collapsible_block(node: &LayoutNode) -> bool {
    node.children.is_empty()
        && node.text.is_none()
        && node.inline_items.is_empty()
        && node.style.border_width.top == 0.0
        && node.style.border_width.bottom == 0.0
        && node.style.padding.top == 0.0
        && node.style.padding.bottom == 0.0
        && matches!(node.style.height, Dimension::Auto | Dimension::Px(0.0))
        && matches!(node.style.min_height, Dimension::Auto | Dimension::Px(0.0))
        && node.style.clear == strata_style::types::Clear::None
        && node.style.float == strata_style::types::Float::None
        && node.style.overflow_x == strata_style::types::Overflow::Visible
        && node.style.overflow_y == strata_style::types::Overflow::Visible
}

/// Returns true if an element establishes an independent formatting context (BFC, FFC, GFC),
/// preventing margin collapsing across its boundaries under W3C CSS 2.1 §8.3.1 and CSS Display Level 3.
#[inline]
pub fn node_establishes_bfc(node: &LayoutNode) -> bool {
    node.style.float != strata_style::types::Float::None
        || matches!(node.style.position, Position::Absolute | Position::Fixed)
        || matches!(
            node.style.display,
            strata_style::types::Display::InlineBlock
                | strata_style::types::Display::TableCell
                | strata_style::types::Display::TableCaption
                | strata_style::types::Display::Flex
                | strata_style::types::Display::Grid
                | strata_style::types::Display::InlineFlex
                | strata_style::types::Display::InlineGrid
                | strata_style::types::Display::Table
                | strata_style::types::Display::InlineTable
        )
        || node.style.overflow_x != strata_style::types::Overflow::Visible
        || node.style.overflow_y != strata_style::types::Overflow::Visible
        || node.style.contain.layout
        || child_is_layout_boundary(node)
}

#[inline]
fn child_is_layout_boundary(node: &LayoutNode) -> bool {
    node.is_layout_boundary()
}

/// Positions in-flow block children with active exclusion space tracking and depth guard.
#[inline(never)]
fn layout_ellipsis_text_leaf_children(node: &mut LayoutNode, content_width: f32) -> Option<f32> {
    let text = node.text.clone()?;
    let padding = node.style.padding;
    let border = node.style.border_width;
    let style = inline_style_from_computed_style(&node.style);
    let items = vec![crate::typography::InlineItem::text(text, style)];
    let opt = crate::typography::InlineLayoutOptions {
        font_size: node.style.font_size,
        line_height: Some(node.style.font_size * node.style.line_height),
        max_width: Some(content_width),
        white_space: match node.style.white_space {
            strata_style::types::WhiteSpace::Normal => crate::typography::WhiteSpaceMode::Normal,
            strata_style::types::WhiteSpace::NoWrap => crate::typography::WhiteSpaceMode::NoWrap,
            strata_style::types::WhiteSpace::Pre => crate::typography::WhiteSpaceMode::Pre,
            strata_style::types::WhiteSpace::PreWrap => crate::typography::WhiteSpaceMode::PreWrap,
            strata_style::types::WhiteSpace::PreLine => crate::typography::WhiteSpaceMode::PreLine,
        },
        vertical_align: crate::typography::VerticalAlignment::Baseline,
        is_monospace: crate::text::is_monospace_family(node.style.font_family),
        exclusion_space: None,
        bfc_offset_y: 0.0,
    };
    let ifc = crate::typography::InlineFormattingContext::new();
    let mut res = ifc.layout_inline_stream(&items, &opt);
    truncate_inline_overflow(node, &mut res, content_width);

    let origin_x = node.geometry.border_box.x + border.left + padding.left;
    let origin_y = node.geometry.border_box.y + border.top + padding.top;
    let mut lines = res.lines;
    for line in &mut lines {
        let align_offset_x = match node.style.text_align {
            strata_style::types::TextAlign::Center => {
                ((content_width - line.bounds.width) / 2.0).max(0.0)
            }
            strata_style::types::TextAlign::Right => (content_width - line.bounds.width).max(0.0),
            _ => 0.0,
        };
        let total_shift_x = origin_x + align_offset_x;
        line.bounds.x += total_shift_x;
        line.bounds.y += origin_y;
        for frag in &mut line.text_fragments {
            frag.bounds.x += total_shift_x;
            frag.bounds.y += origin_y;
            frag.baseline_y += origin_y;
        }
        for atomic in &mut line.atomic_fragments {
            atomic.bounds.x += total_shift_x;
            atomic.bounds.y += origin_y;
        }
    }
    let total_h = res.total_height;
    node.inline_items = items;
    node.line_boxes = lines;
    Some(total_h + padding.top + padding.bottom + border.top + border.bottom)
}

#[inline(never)]
fn finish_ifc_inline_layout(
    node: &mut LayoutNode,
    content_width: f32,
    parent_exclusions: Option<&crate::exclusions::ExclusionSpace>,
    bfc_offset_y: f32,
) -> f32 {
    let padding = node.style.padding;
    let border = node.style.border_width;
    let ifc = crate::typography::InlineFormattingContext::new();
    let opt = crate::typography::InlineLayoutOptions {
        font_size: node.style.font_size,
        line_height: Some(node.style.font_size * node.style.line_height),
        max_width: Some(content_width),
        white_space: match node.style.white_space {
            strata_style::types::WhiteSpace::Normal => crate::typography::WhiteSpaceMode::Normal,
            strata_style::types::WhiteSpace::NoWrap => crate::typography::WhiteSpaceMode::NoWrap,
            strata_style::types::WhiteSpace::Pre => crate::typography::WhiteSpaceMode::Pre,
            strata_style::types::WhiteSpace::PreWrap => crate::typography::WhiteSpaceMode::PreWrap,
            strata_style::types::WhiteSpace::PreLine => crate::typography::WhiteSpaceMode::PreLine,
        },
        vertical_align: match node.style.vertical_align {
            strata_style::types::VerticalAlign::Baseline => {
                crate::typography::VerticalAlignment::Baseline
            }
            strata_style::types::VerticalAlign::Top => crate::typography::VerticalAlignment::Top,
            strata_style::types::VerticalAlign::Bottom => {
                crate::typography::VerticalAlignment::Bottom
            }
            strata_style::types::VerticalAlign::Middle => {
                crate::typography::VerticalAlignment::Middle
            }
            strata_style::types::VerticalAlign::Sub => crate::typography::VerticalAlignment::Sub,
            strata_style::types::VerticalAlign::Super => {
                crate::typography::VerticalAlignment::Super
            }
            strata_style::types::VerticalAlign::TextTop => {
                crate::typography::VerticalAlignment::TextTop
            }
            strata_style::types::VerticalAlign::TextBottom => {
                crate::typography::VerticalAlignment::TextBottom
            }
        },
        is_monospace: crate::text::is_monospace_family(node.style.font_family),
        exclusion_space: parent_exclusions,
        bfc_offset_y: bfc_offset_y + padding.top + border.top,
    };

    let mut res = ifc.layout_inline_stream(&node.inline_items, &opt);
    truncate_inline_overflow(node, &mut res, content_width);
    let content_origin_x = node.geometry.border_box.x + border.left + padding.left;
    let content_origin_y = node.geometry.border_box.y + border.top + padding.top;

    let mut positioned_lines = res.lines;
    for line in &mut positioned_lines {
        let align_offset_x = match node.style.text_align {
            strata_style::types::TextAlign::Center => {
                ((content_width - line.bounds.width) / 2.0).max(0.0)
            }
            strata_style::types::TextAlign::Right => (content_width - line.bounds.width).max(0.0),
            _ => 0.0,
        };

        let total_shift_x = content_origin_x + align_offset_x;
        line.bounds.x += total_shift_x;
        line.bounds.y += content_origin_y;
        for frag in &mut line.text_fragments {
            frag.bounds.x += total_shift_x;
            frag.bounds.y += content_origin_y;
            frag.baseline_y += content_origin_y;
        }
        for at in &mut line.atomic_fragments {
            at.bounds.x += total_shift_x;
            at.bounds.y += content_origin_y;
            if at.node_index < node.children.len() {
                let child = &mut node.children[at.node_index];
                let dx = at.bounds.x - child.geometry.border_box.x;
                let dy = at.bounds.y - child.geometry.border_box.y;
                child.geometry.border_box.width = at.bounds.width;
                child.geometry.border_box.height = at.bounds.height;
                child.translate(dx, dy);

                let target_bounds = child.geometry.border_box;
                propagate_atomic_bounds_to_inline_descendants(child, target_bounds);
            }
        }
    }

    let total_h = res.total_height;
    for child in &mut node.children {
        if let Some(ref text) = child.text {
            let mut found = false;
            for line in &positioned_lines {
                for frag in &line.text_fragments {
                    if frag.text.contains(text.as_str()) || text.contains(frag.text.as_str()) {
                        child.geometry.border_box = frag.bounds;
                        found = true;
                        break;
                    }
                }
                if found {
                    break;
                }
            }
            if !found {
                child.geometry.border_box.x = content_origin_x;
                child.geometry.border_box.y = content_origin_y;
            }
        }
    }
    node.line_boxes = positioned_lines;
    total_h + padding.top + padding.bottom + border.top + border.bottom
}

#[allow(clippy::too_many_arguments)]
fn place_float_child(
    child: &mut LayoutNode,
    parent_origin: (f32, f32),
    left_inset: f32,
    content_width: f32,
    available_height: f32,
    base_bfc_y: f32,
    current_y: f32,
    exclusion_space: &mut crate::exclusions::ExclusionSpace,
    guard: crate::tree::LayoutDepthGuard,
) {
    // Layout float child as an independent BFC to compute its dimensions
    let child_guard = guard.enter();
    if let Some(cg) = child_guard {
        child.compute_layout_guarded(content_width, available_height, None, 0.0, cg);
    } else {
        child.compute_layout_guarded(content_width, available_height, None, 0.0, guard);
    }
    let float_margin = child.style.margin;
    let float_w = child.geometry.border_box.width + float_margin.left + float_margin.right;
    let float_h = child.geometry.border_box.height + float_margin.top + float_margin.bottom;

    // Query line opportunity at float_bfc_y in BFC coordinate space, respecting float's own clearance
    let mut float_bfc_y = base_bfc_y + current_y;
    if child.style.clear != strata_style::types::Clear::None {
        let cleared_bfc_y = exclusion_space.clearance_offset(child.style.clear, float_bfc_y);
        if cleared_bfc_y > float_bfc_y {
            float_bfc_y = cleared_bfc_y;
        }
    }
    let mut opp = exclusion_space.line_opportunity(float_bfc_y, float_h, content_width);
    if opp.available_width < float_w && content_width >= float_w {
        // Drop down if float does not fit horizontally
        while let Some(next_bfc_y) = exclusion_space.next_float_bottom_after(float_bfc_y) {
            float_bfc_y = next_bfc_y;
            opp = exclusion_space.line_opportunity(float_bfc_y, float_h, content_width);
            if opp.available_width >= float_w {
                break;
            }
        }
    }
    let local_float_y = float_bfc_y - base_bfc_y;

    let (target_x, target_y) = match child.style.float {
        strata_style::types::Float::Left | strata_style::types::Float::InlineStart => {
            let float_x = left_inset + opp.left_float_edge + float_margin.left;
            let float_y = local_float_y + float_margin.top;
            let excl_rect =
                crate::geometry::Rect::from_xywh(opp.left_float_edge, float_bfc_y, float_w, float_h);
            exclusion_space.add_exclusion(excl_rect, crate::exclusions::ExclusionKind::FloatLeft);
            (parent_origin.0 + float_x, parent_origin.1 + float_y)
        }
        strata_style::types::Float::Right | strata_style::types::Float::InlineEnd => {
            let start_r = opp.right_float_edge;
            let float_x = left_inset + start_r - float_w + float_margin.left;
            let float_y = local_float_y + float_margin.top;
            let excl_rect =
                crate::geometry::Rect::from_xywh(start_r - float_w, float_bfc_y, float_w, float_h);
            exclusion_space.add_exclusion(excl_rect, crate::exclusions::ExclusionKind::FloatRight);
            (parent_origin.0 + float_x, parent_origin.1 + float_y)
        }
        strata_style::types::Float::None => unreachable!(),
    };

    let dx = target_x - child.geometry.border_box.x;
    let dy = target_y - child.geometry.border_box.y;
    translate_node_and_descendants(child, dx, dy);
}

#[allow(clippy::too_many_arguments)]
fn align_block_child_horizontally(
    child: &mut LayoutNode,
    text_align: strata_style::types::TextAlign,
    content_width: f32,
    child_available_width: f32,
    parent_x: f32,
    child_x: f32,
    left_inset: f32,
) {
    let child_margin = child.style.margin;
    if child.style.margin_auto_left && child.style.margin_auto_right {
        let free_space = child_available_width - child.geometry.border_box.width;
        let auto_m = (free_space / 2.0).max(0.0);
        let target_x = parent_x + child_x - child_margin.left + auto_m;
        let dx = target_x - child.geometry.border_box.x;
        if dx != 0.0 {
            translate_node_and_descendants(child, dx, 0.0);
        }
    } else if child.style.margin_auto_left {
        let free_space =
            child_available_width - child.geometry.border_box.width - child_margin.right;
        let target_x = parent_x + child_x - child_margin.left + free_space.max(0.0);
        let dx = target_x - child.geometry.border_box.x;
        if dx != 0.0 {
            translate_node_and_descendants(child, dx, 0.0);
        }
    } else if text_align == strata_style::types::TextAlign::Center {
        let free_space = content_width - child.geometry.border_box.width;
        if free_space > 0.0 {
            let offset_x = (free_space / 2.0).max(0.0);
            let target_x = parent_x + left_inset + offset_x;
            let dx = target_x - child.geometry.border_box.x;
            if dx != 0.0 {
                translate_node_and_descendants(child, dx, 0.0);
            }
        }
    } else if text_align == strata_style::types::TextAlign::Right {
        let free_space = content_width - child.geometry.border_box.width;
        if free_space > 0.0 {
            let target_x = parent_x + left_inset + free_space;
            let dx = target_x - child.geometry.border_box.x;
            if dx != 0.0 {
                translate_node_and_descendants(child, dx, 0.0);
            }
        }
    }
}

pub fn solve_block_children_with_exclusions_guarded(
    node: &mut LayoutNode,
    content_width: f32,
    available_height: f32,
    parent_exclusions: Option<&mut crate::exclusions::ExclusionSpace>,
    bfc_offset_y: f32,
    guard: crate::tree::LayoutDepthGuard,
) -> f32 {
    let _prof = crate::prof::Scope::new(crate::prof::Slot::Block);
    let padding = node.style.effective_padding_with_scrollbar_gutter();
    let border = node.style.border_width;

    if guard.is_exhausted() {
        crate::tree::record_layout_overflow(guard.current_depth(), guard.max_depth());
        return padding.top + border.top + padding.bottom + border.bottom;
    }

    if node.children.is_empty()
        && node.inline_items.is_empty()
        && node.style.text_overflow == strata_style::types::TextOverflow::Ellipsis
    {
        if let Some(h) = layout_ellipsis_text_leaf_children(node, content_width) {
            return h;
        }
    }

    // Check if this container establishes an Inline Formatting Context (IFC)
    let has_implicit_inlines =
        !node.children.is_empty() && node.children.iter().all(is_inline_phrasing_node);
    let has_explicit_inlines = node.children.is_empty() && !node.inline_items.is_empty();

    if has_explicit_inlines || has_implicit_inlines {
        if has_implicit_inlines {
            let child_guard = guard.enter();
            for child in &mut node.children {
                if let Some(cg) = child_guard {
                    child.compute_layout_guarded(content_width, available_height, None, 0.0, cg);
                } else {
                    child.compute_layout_guarded(content_width, available_height, None, 0.0, guard);
                }
                clear_inline_descendant_line_boxes(child);
            }
            let mut items = Vec::new();
            collect_inline_items_from_children(
                &node.children,
                None,
                None,
                &mut items,
                content_width,
                available_height,
            );
            node.inline_items = items;
        }
        return finish_ifc_inline_layout(
            node,
            content_width,
            parent_exclusions.as_deref(),
            bfc_offset_y,
        );
    }

    // W3C CSS 2.1 §9.4.1 Block Formatting Context (BFC) root determination:
    // Normal in-flow block boxes with overflow: visible share their parent BFC's ExclusionSpace
    // so floats inside a <section> or <div> overhang into subsequent sibling sections.
    let establishes_bfc = node_establishes_bfc(node);

    let is_root_exclusion_context = parent_exclusions.is_none();
    let mut local_exclusions = crate::exclusions::ExclusionSpace::new();
    let (exclusion_space, base_bfc_y): (&mut crate::exclusions::ExclusionSpace, f32) =
        if establishes_bfc || is_root_exclusion_context {
            (&mut local_exclusions, 0.0)
        } else if let Some(pe) = parent_exclusions {
            (pe, bfc_offset_y)
        } else {
            (&mut local_exclusions, 0.0)
        };
    let initial_exclusions_count = exclusion_space.exclusions().len();
    let parent_top_adjoining = !establishes_bfc && border.top == 0.0 && padding.top == 0.0;
    let parent_bottom_adjoining = !establishes_bfc
        && border.bottom == 0.0
        && padding.bottom == 0.0
        && node.style.height == Dimension::Auto;

    let mut current_y = border.top + padding.top;
    let mut pending_margin: Option<f32> = None;
    let mut is_first_in_flow = true;
    let mut last_child_establishes_bfc = false;

    for child in &mut node.children {
        if child.style.position == Position::Absolute || child.style.position == Position::Fixed {
            continue;
        }

        // Handle CSS clear in BFC coordinate space for in-flow blocks
        if child.style.float == strata_style::types::Float::None
            && child.style.clear != strata_style::types::Clear::None
        {
            let cleared_bfc_y =
                exclusion_space.clearance_offset(child.style.clear, base_bfc_y + current_y);
            if cleared_bfc_y > base_bfc_y + current_y {
                current_y = cleared_bfc_y - base_bfc_y;
                pending_margin = None;
            }
        }

        // Handle CSS float
        if child.style.float != strata_style::types::Float::None {
            place_float_child(
                child,
                (node.geometry.border_box.x, node.geometry.border_box.y),
                border.left + padding.left,
                content_width,
                available_height,
                base_bfc_y,
                current_y,
                exclusion_space,
                guard,
            );
            // Floats do not advance in-flow block cursor or participate in margin collapsing
            continue;
        }

        let child_margin = child.style.margin;

        // CSS 2.1 §8.3.1: An empty block's top and bottom margins collapse through
        if is_empty_collapsible_block(child) {
            let through_margin = collapse_margins(child_margin.top, child_margin.bottom);
            let combined = match pending_margin {
                Some(pm) => collapse_margins(pm, through_margin),
                None => through_margin,
            };

            if is_first_in_flow && parent_top_adjoining {
                node.style.margin.top = collapse_margins(node.style.margin.top, combined);
                pending_margin = None;
            } else {
                pending_margin = Some(combined);
            }

            child.geometry.border_box.x =
                node.geometry.border_box.x + border.left + padding.left + child_margin.left;
            child.geometry.border_box.y =
                node.geometry.border_box.y + current_y + pending_margin.unwrap_or(0.0);
            child.geometry.border_box.width = content_width;
            child.geometry.border_box.height = 0.0;
            continue;
        }

        let child_establishes_bfc = node_establishes_bfc(child);

        let mut collapsed_v_margin = match pending_margin.take() {
            Some(prev_m) => collapse_margins(prev_m, child_margin.top),
            None => child_margin.top,
        };

        if is_first_in_flow {
            is_first_in_flow = false;
            if parent_top_adjoining && !child_establishes_bfc {
                node.style.margin.top = collapse_margins(node.style.margin.top, collapsed_v_margin);
                collapsed_v_margin = 0.0;
            }
        }

        current_y += collapsed_v_margin;

        let mut child_available_width = content_width;
        let mut child_x = border.left + padding.left + child_margin.left;

        // CSS 2.1 §9.5: An in-flow element that establishes a new BFC must not overlap the margin box of any floats in the same BFC
        if child_establishes_bfc && !exclusion_space.exclusions().is_empty() {
            let mut child_bfc_y = base_bfc_y + current_y;
            let mut opp = exclusion_space.line_opportunity(child_bfc_y, 0.0, content_width);

            if opp.available_width < content_width || opp.left_float_edge > 0.0 {
                let child_desired_w =
                    resolve_dimension_with_node(child.style.width, content_width, child);
                if let Some(w) = child_desired_w {
                    if w + child_margin.left + child_margin.right > opp.available_width {
                        // Element does not fit beside the float; clear by placing it below preceding floats
                        while let Some(next_y) =
                            exclusion_space.next_float_bottom_after(child_bfc_y)
                        {
                            child_bfc_y = next_y;
                            opp = exclusion_space.line_opportunity(child_bfc_y, 0.0, content_width);
                            if opp.available_width >= w + child_margin.left + child_margin.right {
                                break;
                            }
                        }
                        current_y = child_bfc_y - base_bfc_y;
                    }
                }

                child_available_width =
                    (opp.available_width - child_margin.left - child_margin.right).max(0.0);
                child_x = border.left + padding.left + opp.left_float_edge + child_margin.left;
            }
        }

        child.geometry.border_box.x = node.geometry.border_box.x + child_x;
        child.geometry.border_box.y = node.geometry.border_box.y + current_y;

        // Pass the active BFC exclusion space down to in-flow block children so floats can overhang across sections,
        // EXCEPT when child establishes its own BFC or exclusion space is currently empty.
        let passed_exclusions = if child_establishes_bfc || exclusion_space.exclusions().is_empty()
        {
            None
        } else {
            Some(&mut *exclusion_space)
        };

        let child_guard = guard.enter();
        if let Some(cg) = child_guard {
            child.compute_layout_guarded(
                child_available_width,
                available_height,
                passed_exclusions,
                base_bfc_y + current_y,
                cg,
            );
        } else {
            child.compute_layout_guarded(
                child_available_width,
                available_height,
                passed_exclusions,
                base_bfc_y + current_y,
                guard,
            );
        }

        align_block_child_horizontally(
            child,
            node.style.text_align,
            content_width,
            child_available_width,
            node.geometry.border_box.x,
            child_x,
            border.left + padding.left,
        );

        current_y += child.geometry.border_box.height;
        pending_margin = Some(child_margin.bottom);
        last_child_establishes_bfc = child_establishes_bfc;
    }

    if let Some(trailing_margin) = pending_margin {
        if parent_bottom_adjoining && !last_child_establishes_bfc {
            node.style.margin.bottom = collapse_margins(node.style.margin.bottom, trailing_margin);
        } else {
            current_y += trailing_margin;
        }
    }

    // CSS 2.1 §10.6.7 BFC float containment: BFC roots or layout tree root expand auto height to enclose floats
    if (establishes_bfc || is_root_exclusion_context)
        && exclusion_space.exclusions().len() > initial_exclusions_count
    {
        let max_float_bottom = exclusion_space.max_float_bottom();
        if max_float_bottom > current_y {
            current_y = max_float_bottom;
        }
    }

    current_y += padding.bottom + border.bottom;

    current_y
}
