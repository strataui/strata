//! CSS 2.1 Section 8.3.1 Box Model and Vertical Margin Collapsing Engine.

mod block_children;
mod dimensions;
mod inline;

pub use block_children::{
    is_empty_collapsible_block, node_establishes_bfc, solve_block_children,
    solve_block_children_with_exclusions, solve_block_children_with_exclusions_guarded,
};
pub(crate) use dimensions::{
    active_layout_viewport, push_layout_viewport, push_layout_viewport_if_unset,
    resolve_max_dimension, resolve_max_dimension_with_node,
};
pub use dimensions::{
    clamp_dimension, clamp_dimension_with_node, collapse_margins, resolve_dimension,
    resolve_dimension_with_node,
};
pub(self) use inline::{
    collect_inline_items_from_children, propagate_atomic_bounds_to_inline_descendants,
    truncate_inline_overflow,
};
pub use inline::{
    clear_inline_descendant_line_boxes, inline_style_from_computed_style,
    is_inline_phrasing_node, refresh_inline_fragment_styles, translate_node_and_descendants,
};

use crate::geometry::{LayoutGeometry, Rect};
use crate::tree::LayoutNode;
use strata_style::types::BoxSizing;

/// Executes normal-flow block layout with vertical margin collapsing.
pub fn solve_block(node: &mut LayoutNode, available_width: f32, available_height: f32) {
    solve_block_with_exclusions_guarded(
        node,
        available_width,
        available_height,
        None,
        0.0,
        crate::tree::LayoutDepthGuard::root(),
    );
}

/// Executes normal-flow block layout passing parent exclusion space for float obstructions.
pub fn solve_block_with_exclusions(
    node: &mut LayoutNode,
    available_width: f32,
    available_height: f32,
    parent_exclusions: Option<&mut crate::exclusions::ExclusionSpace>,
    bfc_offset_y: f32,
) {
    solve_block_with_exclusions_guarded(
        node,
        available_width,
        available_height,
        parent_exclusions,
        bfc_offset_y,
        crate::tree::LayoutDepthGuard::root(),
    );
}

#[cold]
#[inline(never)]
fn solve_block_depth_exhausted(
    node: &mut LayoutNode,
    available_width: f32,
    available_height: f32,
    guard: crate::tree::LayoutDepthGuard,
) {
    crate::tree::record_layout_overflow(guard.current_depth(), guard.max_depth());
    let padding = node.style.padding;
    let border = node.style.border_width;
    let margin = node.style.margin;
    let border_box_width =
        match resolve_dimension_with_node(node.style.width, available_width, node) {
            Some(w) => clamp_dimension_with_node(
                w,
                node.style.min_width,
                node.style.max_width,
                available_width,
                node,
            ),
            None => (available_width - margin.left - margin.right).max(0.0),
        };
    let border_box_height = match resolve_dimension(node.style.height, available_height) {
        Some(h) => clamp_dimension(
            h,
            node.style.min_height,
            node.style.max_height,
            available_height,
        ),
        None => 0.0,
    };
    let border_box = Rect::new(
        node.geometry.border_box.x,
        node.geometry.border_box.y,
        border_box_width,
        border_box_height,
    );
    node.geometry = LayoutGeometry::from_border_box(border_box, padding, border, margin);
    node.geometry.snap_to_pixel();
}

#[cold]
#[inline(never)]
fn solve_block_content_visibility_hidden(
    node: &mut LayoutNode,
    available_width: f32,
    available_height: f32,
) {
    let padding = node.style.padding;
    let border = node.style.border_width;
    let margin = node.style.margin;
    let intrinsic_w = node
        .style
        .contain_intrinsic_width
        .and_then(|dim| resolve_dimension_with_node(dim, available_width, node));
    let intrinsic_h = node
        .style
        .contain_intrinsic_height
        .and_then(|dim| resolve_dimension(dim, available_height))
        .unwrap_or(0.0);
    let border_box_width = match resolve_dimension_with_node(
        node.style.width,
        available_width,
        node,
    )
    .or(intrinsic_w)
    {
        Some(w) => clamp_dimension_with_node(
            w,
            node.style.min_width,
            node.style.max_width,
            available_width,
            node,
        ),
        None => (available_width - margin.left - margin.right).max(0.0),
    };
    let border_box_height = match resolve_dimension(node.style.height, available_height) {
        Some(h) => clamp_dimension(
            h,
            node.style.min_height,
            node.style.max_height,
            available_height,
        ),
        None => clamp_dimension(
            intrinsic_h,
            node.style.min_height,
            node.style.max_height,
            available_height,
        ),
    };
    let border_box = Rect::new(
        node.geometry.border_box.x,
        node.geometry.border_box.y,
        border_box_width,
        border_box_height,
    );
    node.geometry = LayoutGeometry::from_border_box(border_box, padding, border, margin);
    node.geometry.snap_to_pixel();
}

#[inline(never)]
fn measure_block_leaf_inline_or_text(
    node: &LayoutNode,
    text_avail_w: f32,
    parent_exclusions: Option<&crate::exclusions::ExclusionSpace>,
    bfc_offset_y: f32,
) -> (f32, f32) {
    if node.children.is_empty() && !node.inline_items.is_empty() {
        let ifc = crate::typography::InlineFormattingContext::new();
        let opt = crate::typography::InlineLayoutOptions {
            font_size: node.style.font_size,
            line_height: Some(node.style.font_size * node.style.line_height),
            max_width: Some(text_avail_w),
            white_space: match node.style.white_space {
                strata_style::types::WhiteSpace::Normal => {
                    crate::typography::WhiteSpaceMode::Normal
                }
                strata_style::types::WhiteSpace::NoWrap => {
                    crate::typography::WhiteSpaceMode::NoWrap
                }
                strata_style::types::WhiteSpace::Pre => crate::typography::WhiteSpaceMode::Pre,
                strata_style::types::WhiteSpace::PreWrap => {
                    crate::typography::WhiteSpaceMode::PreWrap
                }
                strata_style::types::WhiteSpace::PreLine => {
                    crate::typography::WhiteSpaceMode::PreLine
                }
            },
            vertical_align: crate::typography::VerticalAlignment::Baseline,
            is_monospace: crate::text::is_monospace_family(node.style.font_family),
            exclusion_space: parent_exclusions,
            bfc_offset_y,
        };
        let res = ifc.layout_inline_stream(&node.inline_items, &opt);
        (res.total_width, res.total_height)
    } else if let Some(ref text) = node.text {
        let is_mono = crate::text::is_monospace_family(node.style.font_family);
        crate::text::measure_text_bounds_with_white_space_styled(
            text,
            node.style.font_size,
            node.style.line_height,
            Some(text_avail_w),
            is_mono,
            node.style.white_space,
            node.style.font_family,
            node.style.font_weight,
            node.style.font_style,
        )
    } else {
        (0.0, 0.0)
    }
}

#[inline(never)]
fn finalize_block_geometry(node: &mut LayoutNode, border_box_width: f32, border_box_height: f32) {
    let border_box = Rect::new(
        node.geometry.border_box.x,
        node.geometry.border_box.y,
        border_box_width,
        border_box_height,
    );
    node.geometry = LayoutGeometry::from_border_box(
        border_box,
        node.style.effective_padding_with_scrollbar_gutter(),
        node.style.border_width,
        node.style.margin,
    );
    node.geometry.snap_to_pixel();
}

#[inline(never)]
fn publish_truncated_ellipsis_text_leaf(node: &mut LayoutNode, content_width: f32) {
    let Some(ref text) = node.text else {
        return;
    };
    let inline_style = inline_style_from_computed_style(&node.style);
    let item = crate::typography::InlineItem::text(text.clone(), inline_style);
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
        vertical_align: crate::typography::VerticalAlignment::Baseline,
        is_monospace: crate::text::is_monospace_family(node.style.font_family),
        exclusion_space: None,
        bfc_offset_y: 0.0,
    };
    let mut res = ifc.layout_inline_stream(&[item], &opt);
    truncate_inline_overflow(node, &mut res, content_width);
    let origin_x = node.geometry.content_box.x;
    let origin_y = node.geometry.content_box.y;
    for line in &mut res.lines {
        let align_offset_x = match node.style.text_align {
            strata_style::types::TextAlign::Center => {
                ((content_width - line.bounds.width) / 2.0).max(0.0)
            }
            strata_style::types::TextAlign::Right => (content_width - line.bounds.width).max(0.0),
            _ => 0.0,
        };
        line.bounds.x += origin_x + align_offset_x;
        line.bounds.y += origin_y;
        for frag in &mut line.text_fragments {
            frag.bounds.x += origin_x + align_offset_x;
            frag.bounds.y += origin_y;
            frag.baseline_y += origin_y;
        }
    }
    node.line_boxes = res.lines;
}

/// Executes normal-flow block layout with an active depth guard to prevent stack overflow.
pub fn solve_block_with_exclusions_guarded(
    node: &mut LayoutNode,
    available_width: f32,
    available_height: f32,
    parent_exclusions: Option<&mut crate::exclusions::ExclusionSpace>,
    bfc_offset_y: f32,
    guard: crate::tree::LayoutDepthGuard,
) {
    if guard.is_exhausted() {
        solve_block_depth_exhausted(node, available_width, available_height, guard);
        return;
    }

    // Content-Visibility: Hidden virtualization (W3C CSS Containment Level 2)
    if node.style.content_visibility == strata_style::types::ContentVisibility::Hidden {
        solve_block_content_visibility_hidden(node, available_width, available_height);
        return;
    }

    let padding = node.style.effective_padding_with_scrollbar_gutter();
    let border = node.style.border_width;
    let margin = node.style.margin;

    let inset_h = padding.left + padding.right + border.left + border.right;
    let avail_border_w = (available_width - margin.left - margin.right).max(0.0);
    let max_border_limit = if let Some(explicit_w) =
        resolve_dimension_with_node(node.style.width, available_width, node)
    {
        let clamped = clamp_dimension_with_node(
            explicit_w,
            node.style.min_width,
            node.style.max_width,
            available_width,
            node,
        );
        match node.style.box_sizing {
            BoxSizing::BorderBox => clamped,
            BoxSizing::ContentBox => clamped + inset_h,
        }
    } else {
        let mut limit = avail_border_w;
        if let Some(max_w) =
            resolve_dimension_with_node(node.style.max_width, available_width, node)
        {
            let max_border = match node.style.box_sizing {
                BoxSizing::BorderBox => max_w,
                BoxSizing::ContentBox => max_w + inset_h,
            };
            limit = limit.min(max_border.max(0.0));
        }
        if let Some(min_w) =
            resolve_dimension_with_node(node.style.min_width, available_width, node)
        {
            let min_border = match node.style.box_sizing {
                BoxSizing::BorderBox => min_w,
                BoxSizing::ContentBox => min_w + inset_h,
            };
            limit = limit.max(min_border.max(0.0));
        }
        limit
    };
    let base_text_avail_w = (max_border_limit - inset_h).max(0.0);
    let text_avail_w = node
        .transition_content_width()
        .map_or(base_text_avail_w, |tw| base_text_avail_w.max(tw));

    let (text_w, text_h) =
        if (node.children.is_empty() && !node.inline_items.is_empty()) || node.text.is_some() {
            measure_block_leaf_inline_or_text(
                node,
                text_avail_w,
                parent_exclusions.as_deref(),
                bfc_offset_y,
            )
        } else {
            (0.0, 0.0)
        };

    // 1. Resolve element width
    let resolved_width = match resolve_dimension_with_node(node.style.width, available_width, node)
    {
        Some(w) => clamp_dimension_with_node(
            w,
            node.style.min_width,
            node.style.max_width,
            available_width,
            node,
        ),
        None => {
            if node.text.is_some()
                || matches!(
                    node.style.display,
                    strata_style::types::Display::Inline
                        | strata_style::types::Display::InlineBlock
                )
            {
                // Shrink-to-fit for text or inline-block elements per W3C CSS 2.1 §10.3.9:
                // shrink_to_fit = min(max(min_content, available_width), max_content)
                let base_w = if !node.children.is_empty() {
                    let min_max =
                        crate::intrinsic::compute_min_max_sizes(node, Some(available_width));
                    let avail_content_w = (available_width
                        - padding.left
                        - padding.right
                        - border.left
                        - border.right
                        - margin.left
                        - margin.right)
                        .max(0.0);
                    min_max
                        .min_content
                        .max(avail_content_w)
                        .min(min_max.max_content)
                        .max(text_w)
                } else {
                    text_w
                };
                let mut fit_w = base_w + padding.left + padding.right + border.left + border.right;
                if node.style.overflow_x != strata_style::types::Overflow::Visible {
                    fit_w = fit_w.min(max_border_limit);
                }
                clamp_dimension_with_node(
                    fit_w,
                    node.style.min_width,
                    node.style.max_width,
                    available_width,
                    node,
                )
            } else {
                // In CSS block layout, auto width fills available width minus margins
                let auto_w = (available_width - margin.left - margin.right).max(0.0);
                clamp_dimension_with_node(
                    auto_w,
                    node.style.min_width,
                    node.style.max_width,
                    available_width,
                    node,
                )
            }
        }
    };

    let border_box_width = match node.style.box_sizing {
        BoxSizing::BorderBox => resolved_width,
        BoxSizing::ContentBox => {
            resolved_width + padding.left + padding.right + border.left + border.right
        }
    };

    let content_width =
        (border_box_width - padding.left - padding.right - border.left - border.right).max(0.0);
    let child_layout_width = node
        .transition_content_width()
        .map_or(content_width, |tw| content_width.max(tw));

    // 2. Lay out in-flow children vertically with margin collapsing and floats
    let children_height = if node.children.is_empty() && node.text.is_some() {
        text_h + padding.top + padding.bottom + border.top + border.bottom
    } else {
        solve_block_children_with_exclusions_guarded(
            node,
            child_layout_width,
            available_height,
            parent_exclusions,
            bfc_offset_y,
            guard,
        )
    };

    // 3. Resolve element height
    let resolved_height = match resolve_dimension(node.style.height, available_height) {
        Some(h) => {
            let clamped_h = clamp_dimension(
                h,
                node.style.min_height,
                node.style.max_height,
                available_height,
            );
            match node.style.box_sizing {
                BoxSizing::BorderBox => clamped_h,
                BoxSizing::ContentBox => {
                    clamped_h + padding.top + padding.bottom + border.top + border.bottom
                }
            }
        }
        None => {
            // Auto height wraps children
            clamp_dimension(
                children_height,
                node.style.min_height,
                node.style.max_height,
                available_height,
            )
        }
    };

    // 4. Finalize concentric geometry boxes
    finalize_block_geometry(node, border_box_width, resolved_height);

    // A text leaf that truncates must publish positioned line boxes so paint
    // renders the clipped ellipsis fragment instead of the full string.
    if node.children.is_empty()
        && node.style.text_overflow == strata_style::types::TextOverflow::Ellipsis
        && node.style.overflow_x != strata_style::types::Overflow::Visible
        && content_width > 0.0
        && node.text.is_some()
    {
        publish_truncated_ellipsis_text_leaf(node, content_width);
    }
}
