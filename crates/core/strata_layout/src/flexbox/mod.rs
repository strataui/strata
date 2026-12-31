//! W3C Flexible Box Layout Level 1 Multi-Pass Solver.

mod cross;
mod lines;
mod position;
mod sizing;

use crate::box_model::{clamp_dimension, resolve_dimension};
use crate::geometry::{LayoutGeometry, Rect};
use crate::tree::LayoutNode;
use strata_style::types::{AlignItems, AlignSelf, FlexDirection, Position};

struct FlexItemMeta {
    index: usize,
    hypothetical_main: f32,
    hypothetical_cross: f32,
    resolved_main: f32,
    resolved_cross: f32,
    flex_grow: f32,
    flex_shrink: f32,
    align_self: AlignSelf,
    margin_main_start: f32,
    margin_main_end: f32,
    margin_cross_start: f32,
    margin_cross_end: f32,
    auto_margin_main_start: bool,
    auto_margin_main_end: bool,
    auto_margin_cross_start: bool,
    auto_margin_cross_end: bool,
    baseline_offset: f32,
    /// Pass 1 skipped the speculative layout (definite size + flex-grow); Pass 2 must lay out.
    pass1_layout_skipped: bool,
}

struct FlexLine {
    items: Vec<FlexItemMeta>,
    cross_size: f32,
    max_baseline_ascent: f32,
}

/// Computes the first baseline offset from the top border box of a layout node iteratively (O(1) call stack).
fn compute_first_baseline(node: &LayoutNode) -> f32 {
    let mut cur = node;
    let mut acc_y = 0.0f32;
    loop {
        if let Some(first_line) = cur.line_boxes.first() {
            return acc_y
                + (first_line.bounds.y - cur.geometry.border_box.y).max(0.0)
                + first_line.baseline;
        }
        if cur.text.is_some() {
            return acc_y
                + cur.style.padding.top
                + cur.style.border_width.top
                + cur.style.font_size * 0.8;
        }
        let next = cur.children.iter().find(|c| {
            c.style.position != Position::Absolute && c.style.position != Position::Fixed
        });
        if let Some(child) = next {
            acc_y += (child.geometry.border_box.y - cur.geometry.border_box.y).max(0.0);
            cur = child;
        } else {
            return acc_y + cur.geometry.border_box.height;
        }
    }
}

/// Computes the line cross size and maximum baseline ascent for a flex line.
fn compute_line_cross_and_baseline(
    items: &[FlexItemMeta],
    container_align_items: AlignItems,
    is_row: bool,
    use_resolved: bool,
) -> (f32, f32) {
    if items.is_empty() {
        return (0.0, 0.0);
    }
    let mut max_non_baseline_cross = 0.0f32;
    let mut max_baseline_ascent = 0.0f32;
    let mut max_baseline_descent = 0.0f32;
    let mut has_baseline = false;

    for it in items {
        let cross = if use_resolved {
            it.resolved_cross
        } else {
            it.hypothetical_cross
        };
        let effective_align = match it.align_self {
            AlignSelf::Auto => container_align_items,
            AlignSelf::Stretch => AlignItems::Stretch,
            AlignSelf::FlexStart => AlignItems::FlexStart,
            AlignSelf::FlexEnd => AlignItems::FlexEnd,
            AlignSelf::Center => AlignItems::Center,
            AlignSelf::Baseline => AlignItems::Baseline,
        };

        let is_baseline = is_row
            && effective_align == AlignItems::Baseline
            && !it.auto_margin_cross_start
            && !it.auto_margin_cross_end;

        if is_baseline {
            has_baseline = true;
            let ascent = it.margin_cross_start + it.baseline_offset;
            let descent = (cross - it.baseline_offset).max(0.0) + it.margin_cross_end;
            if ascent > max_baseline_ascent {
                max_baseline_ascent = ascent;
            }
            if descent > max_baseline_descent {
                max_baseline_descent = descent;
            }
        } else {
            let total_cross = cross + it.margin_cross_start + it.margin_cross_end;
            if total_cross > max_non_baseline_cross {
                max_non_baseline_cross = total_cross;
            }
        }
    }

    let cross_size = if has_baseline {
        max_non_baseline_cross.max(max_baseline_ascent + max_baseline_descent)
    } else {
        max_non_baseline_cross
    };

    (cross_size, max_baseline_ascent)
}

/// Solves W3C Flexbox Level 1 layout for a flex container and its children.
pub fn solve_flexbox(container: &mut LayoutNode, available_width: f32, available_height: f32) {
    solve_flexbox_guarded(
        container,
        available_width,
        available_height,
        crate::tree::LayoutDepthGuard::root(),
    );
}

/// Solves W3C Flexbox Level 1 layout with an active depth guard to prevent stack overflow.
pub fn solve_flexbox_guarded(
    container: &mut LayoutNode,
    available_width: f32,
    available_height: f32,
    guard: crate::tree::LayoutDepthGuard,
) {
    solve_flexbox_with_definite_cross_guarded(
        container,
        available_width,
        available_height,
        None,
        guard,
    );
}

/// Solves flexbox layout with an explicitly definite inner cross size.
///
/// Absolutely positioned boxes can derive their final height from `top`/`bottom`
/// insets after the normal flow pass. When that happens the flex algorithm must
/// treat the resolved inner height as definite, otherwise a single flex line is
/// only as tall as its items and `align-items: center` has no free space to
/// distribute.
pub fn solve_flexbox_with_definite_cross(
    container: &mut LayoutNode,
    available_width: f32,
    available_height: f32,
    definite_inner_cross: Option<f32>,
) {
    solve_flexbox_with_definite_cross_guarded(
        container,
        available_width,
        available_height,
        definite_inner_cross,
        crate::tree::LayoutDepthGuard::root(),
    );
}

/// Solves flexbox layout with definite inner cross size and an active depth guard.
pub fn solve_flexbox_with_definite_cross_guarded(
    container: &mut LayoutNode,
    available_width: f32,
    available_height: f32,
    definite_inner_cross: Option<f32>,
    guard: crate::tree::LayoutDepthGuard,
) {
    let _prof = crate::prof::Scope::new(crate::prof::Slot::Flex);
    if guard.is_exhausted() {
        crate::tree::record_layout_overflow(guard.current_depth(), guard.max_depth());
        return;
    }
    let padding = container.style.effective_padding_with_scrollbar_gutter();
    let border = container.style.border_width;
    let margin = container.style.margin;

    let is_row = matches!(
        container.style.flex_direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let is_reverse = matches!(
        container.style.flex_direction,
        FlexDirection::RowReverse | FlexDirection::ColumnReverse
    );

    // 1. Resolve container dimensions
    let resolved_width =
        sizing::resolve_container_width(container, available_width, is_row, padding, border, margin);

    let base_inner_w =
        (resolved_width - padding.left - padding.right - border.left - border.right).max(0.0);
    let inner_width = container
        .transition_content_width()
        .map_or(base_inner_w, |tw| base_inner_w.max(tw));
    let resolved_height = resolve_dimension(container.style.height, available_height).map(|h| {
        clamp_dimension(
            h,
            container.style.min_height,
            container.style.max_height,
            available_height,
        )
    });

    let base_inner_h = match resolved_height {
        Some(h) => Some((h - padding.top - padding.bottom - border.top - border.bottom).max(0.0)),
        None => definite_inner_cross,
    };
    let inner_height = match (base_inner_h, container.transition_content_height()) {
        (Some(h), Some(th)) => Some(h.max(th)),
        (None, Some(th)) => Some(th),
        (other, _) => other,
    };

    let main_gap = if is_row {
        container.style.gap_col.max(container.style.gap)
    } else {
        container.style.gap_row.max(container.style.gap)
    };
    let cross_gap = if is_row {
        container.style.gap_row.max(container.style.gap)
    } else {
        container.style.gap_col.max(container.style.gap)
    };

    let container_main = if is_row {
        inner_width
    } else {
        inner_height.unwrap_or(0.0)
    };

    let target_avail_h = inner_height.unwrap_or(available_height);

    // 2. Collect in-flow flex items and determine hypothetical sizes
    let item_metas = sizing::measure_flex_items(
        container,
        available_height,
        inner_width,
        inner_height,
        container_main,
        target_avail_h,
        is_row,
        guard,
    );

    // 3. Break flex items into flex lines (wrapping)
    let mut lines = lines::build_flex_lines(
        item_metas,
        container,
        inner_width,
        inner_height,
        container_main,
        main_gap,
        is_row,
    );

    // 4. Resolve flexible lengths on main axis for each line
    let is_main_definite = if is_row { true } else { inner_height.is_some() };
    lines::resolve_flexible_lengths(
        &mut lines,
        container,
        available_width,
        available_height,
        inner_width,
        inner_height,
        container_main,
        target_avail_h,
        main_gap,
        is_row,
        is_main_definite,
        padding,
        border,
    );

    cross::recompute_line_cross_sizes(
        &mut lines,
        container,
        inner_width,
        inner_height,
        target_avail_h,
        is_row,
        guard,
    );

    // 5. Total container height if Auto
    let total_lines_cross: f32 = lines.iter().map(|l| l.cross_size).sum();
    let total_cross_gaps = if lines.len() > 1 {
        (lines.len() - 1) as f32 * cross_gap
    } else {
        0.0
    };
    let content_cross_size = total_lines_cross + total_cross_gaps;

    let raw_height = match resolved_height {
        Some(h) => h,
        None => {
            if is_row {
                content_cross_size + padding.top + padding.bottom + border.top + border.bottom
            } else {
                let sum_main: f32 = lines
                    .iter()
                    .flat_map(|l| {
                        l.items
                            .iter()
                            .map(|i| i.resolved_main + i.margin_main_start + i.margin_main_end)
                    })
                    .sum();
                let gaps = if lines.iter().flat_map(|l| &l.items).count() > 1 {
                    (lines.iter().flat_map(|l| &l.items).count() - 1) as f32 * main_gap
                } else {
                    0.0
                };
                sum_main + gaps + padding.top + padding.bottom + border.top + border.bottom
            }
        }
    };
    let final_height = clamp_dimension(
        raw_height,
        container.style.min_height,
        container.style.max_height,
        available_height,
    );

    let border_box = Rect::new(
        container.geometry.border_box.x,
        container.geometry.border_box.y,
        resolved_width,
        final_height,
    );
    container.geometry = LayoutGeometry::from_border_box(border_box, padding, border, margin);


    position::position_flex_lines(
        lines,
        container,
        available_height,
        inner_width,
        inner_height,
        container_main,
        main_gap,
        cross_gap,
        is_row,
        is_reverse,
        is_main_definite,
        guard,
    );

    container.geometry.snap_to_pixel();
}
