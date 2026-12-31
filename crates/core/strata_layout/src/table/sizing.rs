//! Table column width distribution (fixed & auto) and row height measurement.

use super::{get_cell, get_cell_mut, PlacedCell};
use crate::box_model::{clamp_dimension, resolve_dimension};
use crate::intrinsic::compute_min_max_sizes;
use crate::tree::LayoutNode;
use strata_style::types::{EdgeInsets, TableLayout, VerticalAlign};

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_column_widths(
    container: &mut LayoutNode,
    placed_cells: &mut [PlacedCell],
    num_cols: usize,
    available_width: f32,
    padding: EdgeInsets<f32>,
    border: EdgeInsets<f32>,
    margin: EdgeInsets<f32>,
    h_spacing: f32,
) -> Vec<f32> {
    let total_h_spacing = (num_cols.saturating_sub(1)) as f32 * h_spacing;
    let table_h_extras =
        padding.left + padding.right + border.left + border.right + total_h_spacing;

    let is_fixed = container.style.table_layout == TableLayout::Fixed;

    let col_w = if is_fixed {
        // W3C CSS 2.1 §17.5.1 Fixed Table Layout
        let target_inner_w = match resolve_dimension(container.style.width, available_width) {
            Some(w) => {
                let clamped = clamp_dimension(
                    w,
                    container.style.min_width,
                    container.style.max_width,
                    available_width,
                );
                (clamped - table_h_extras).max(0.0)
            }
            None => (available_width - margin.left - margin.right - table_h_extras).max(0.0),
        };

        let mut fixed_col_w = vec![0.0f32; num_cols];
        let mut assigned = vec![false; num_cols];
        let mut assigned_sum = 0.0f32;
        let mut unassigned_count = 0;

        // Inspect cells in row 0 for explicit column widths
        for pc in placed_cells.iter() {
            if pc.row_start == 0 && pc.col_span == 1 {
                let cell = get_cell(container, pc.loc);
                let col = pc.col_start;
                if let Some(explicit_w) = resolve_dimension(cell.style.width, target_inner_w) {
                    fixed_col_w[col] = explicit_w;
                    assigned[col] = true;
                    assigned_sum += explicit_w;
                }
            }
        }

        for c in 0..num_cols {
            if !assigned[c] {
                unassigned_count += 1;
            }
        }

        if unassigned_count > 0 {
            let remaining_w = (target_inner_w - assigned_sum).max(0.0);
            let per_col = remaining_w / unassigned_count as f32;
            for c in 0..num_cols {
                if !assigned[c] {
                    fixed_col_w[c] = per_col;
                }
            }
        } else if assigned_sum > 0.0 && assigned_sum < target_inner_w {
            let extra = target_inner_w - assigned_sum;
            for c in 0..num_cols {
                fixed_col_w[c] += extra * (fixed_col_w[c] / assigned_sum);
            }
        } else if target_inner_w > 0.0 && assigned_sum == 0.0 {
            let equal_w = target_inner_w / num_cols as f32;
            for c in 0..num_cols {
                fixed_col_w[c] = equal_w;
            }
        }

        fixed_col_w
    } else {
        // W3C CSS 2.1 §17.5.2 Auto Table Layout Pass
        let mut col_min = vec![0.0f32; num_cols];
        let mut col_max = vec![0.0f32; num_cols];

        for pc in placed_cells.iter_mut() {
            let cell = get_cell_mut(container, pc.loc);
            let min_max = compute_min_max_sizes(cell, None);
            let cell_padding = cell.style.padding;
            let cell_border = cell.style.border_width;
            let h_extra =
                cell_padding.left + cell_padding.right + cell_border.left + cell_border.right;

            let mut min_w = min_max.min_content + h_extra;
            let mut max_w = min_max.max_content + h_extra;

            if let Some(explicit_w) = resolve_dimension(cell.style.width, available_width) {
                min_w = min_w.max(explicit_w);
                max_w = max_w.max(explicit_w);
            }

            pc.min_w = min_w;
            pc.max_w = max_w;
        }

        // Step 3a: Non-spanning cells (colspan == 1)
        for pc in placed_cells.iter() {
            if pc.col_span == 1 {
                let col = pc.col_start;
                col_min[col] = col_min[col].max(pc.min_w);
                col_max[col] = col_max[col].max(pc.max_w);
            }
        }

        // Step 3b: Spanning cells (colspan > 1) - distribute excess
        for pc in placed_cells.iter() {
            if pc.col_span > 1 {
                let span_cols = pc.col_start..pc.col_start + pc.col_span;
                let current_span_min: f32 = span_cols.clone().map(|c| col_min[c]).sum();
                if pc.min_w > current_span_min {
                    let excess = pc.min_w - current_span_min;
                    let per_col = excess / pc.col_span as f32;
                    for c in span_cols.clone() {
                        col_min[c] += per_col;
                    }
                }

                let current_span_max: f32 = span_cols.clone().map(|c| col_max[c]).sum();
                if pc.max_w > current_span_max {
                    let excess = pc.max_w - current_span_max;
                    let per_col = excess / pc.col_span as f32;
                    for c in span_cols {
                        col_max[c] += per_col;
                    }
                }
            }
        }

        for c in 0..num_cols {
            col_max[c] = col_max[c].max(col_min[c]);
        }

        let target_inner_w = match resolve_dimension(container.style.width, available_width) {
            Some(w) => {
                let clamped = clamp_dimension(
                    w,
                    container.style.min_width,
                    container.style.max_width,
                    available_width,
                );
                (clamped - table_h_extras).max(0.0)
            }
            None => {
                let avail_inner =
                    (available_width - margin.left - margin.right - table_h_extras).max(0.0);
                let sum_max: f32 = col_max.iter().sum();
                if sum_max <= avail_inner {
                    sum_max
                } else {
                    avail_inner
                }
            }
        };

        let sum_col_min: f32 = col_min.iter().sum();
        let sum_col_max: f32 = col_max.iter().sum();
        let mut auto_col_w = vec![0.0f32; num_cols];

        if target_inner_w <= sum_col_min || sum_col_min == 0.0 {
            if sum_col_min > 0.0 {
                for c in 0..num_cols {
                    auto_col_w[c] = col_min[c] * (target_inner_w / sum_col_min);
                }
            } else {
                let equal_w = target_inner_w / num_cols as f32;
                for c in 0..num_cols {
                    auto_col_w[c] = equal_w;
                }
            }
        } else if target_inner_w >= sum_col_max {
            let extra = target_inner_w - sum_col_max;
            if sum_col_max > 0.0 {
                for c in 0..num_cols {
                    auto_col_w[c] = col_max[c] + extra * (col_max[c] / sum_col_max);
                }
            } else {
                let equal_w = target_inner_w / num_cols as f32;
                for c in 0..num_cols {
                    auto_col_w[c] = equal_w;
                }
            }
        } else {
            let factor = (target_inner_w - sum_col_min) / (sum_col_max - sum_col_min);
            for c in 0..num_cols {
                auto_col_w[c] = col_min[c] + factor * (col_max[c] - col_min[c]);
            }
        }

        auto_col_w
    };
    col_w
}

#[allow(clippy::too_many_arguments)]
pub(super) fn measure_row_heights(
    container: &mut LayoutNode,
    placed_cells: &mut [PlacedCell],
    col_w: &[f32],
    row_boundary: &[f32],
    num_rows: usize,
    num_cols: usize,
    available_height: f32,
    padding: EdgeInsets<f32>,
    border: EdgeInsets<f32>,
    h_spacing: f32,
    v_spacing: f32,
    collapsed: bool,
    guard: crate::tree::LayoutDepthGuard,
    child_guard: Option<crate::tree::LayoutDepthGuard>,
) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    // 4. Measure Row Heights with Computed Column Widths
    let mut col_x = vec![0.0f32; num_cols];
    let mut current_col_x = border.left + padding.left;
    for c in 0..num_cols {
        col_x[c] = current_col_x;
        current_col_x += col_w[c] + h_spacing;
    }

    let mut row_h = vec![0.0f32; num_rows];
    let mut row_content_h = vec![0.0f32; num_rows];

    // Measure unspanned cells first
    for pc in placed_cells.iter_mut() {
        if pc.row_span == 1 {
            let span_cols = pc.col_start..pc.col_start + pc.col_span;
            let cell_width: f32 =
                span_cols.map(|c| col_w[c]).sum::<f32>() + (pc.col_span - 1) as f32 * h_spacing;

            let cell = get_cell_mut(container, pc.loc);
            let cg = child_guard.unwrap_or(guard);
            cell.compute_layout_guarded(cell_width, available_height, None, 0.0, cg);
            let measured_h = cell.geometry.border_box.height;
            if collapsed {
                let border = cell.style.border_width;
                let content_h = (measured_h - border.top - border.bottom).max(0.0);
                row_content_h[pc.row_start] = row_content_h[pc.row_start].max(content_h);
            } else {
                row_h[pc.row_start] = row_h[pc.row_start].max(measured_h);
            }

            // Compute baseline per W3C CSS 2.1 §17.5.3
            pc.baseline = if !cell.line_boxes.is_empty() {
                (cell.line_boxes[0].bounds.y - cell.geometry.border_box.y)
                    + cell.line_boxes[0].baseline
            } else {
                measured_h - cell.style.padding.bottom - cell.style.border_width.bottom
            };
        }
    }

    if collapsed {
        // Split each resolved boundary evenly between the two rows it joins, so
        // the shared border contributes its width once to the row pitch.
        for r in 0..num_rows {
            row_h[r] = row_content_h[r] + 0.5 * (row_boundary[r] + row_boundary[r + 1]);
        }
    }

    // Measure spanned cells and distribute excess height
    for pc in placed_cells.iter_mut() {
        if pc.row_span > 1 {
            let span_cols = pc.col_start..pc.col_start + pc.col_span;
            let cell_width: f32 =
                span_cols.map(|c| col_w[c]).sum::<f32>() + (pc.col_span - 1) as f32 * h_spacing;

            let cell = get_cell_mut(container, pc.loc);
            let cg = child_guard.unwrap_or(guard);
            cell.compute_layout_guarded(cell_width, available_height, None, 0.0, cg);
            let measured_h = cell.geometry.border_box.height;

            pc.baseline = if !cell.line_boxes.is_empty() {
                (cell.line_boxes[0].bounds.y - cell.geometry.border_box.y)
                    + cell.line_boxes[0].baseline
            } else {
                measured_h - cell.style.padding.bottom - cell.style.border_width.bottom
            };

            let required_h = if collapsed {
                let border = cell.style.border_width;
                let end_row = pc.row_start + pc.row_span;
                (measured_h - border.top - border.bottom).max(0.0)
                    + 0.5 * (row_boundary[pc.row_start] + row_boundary[end_row])
            } else {
                measured_h
            };

            let span_rows = pc.row_start..pc.row_start + pc.row_span;
            let current_span_h: f32 = span_rows.clone().map(|r| row_h[r]).sum::<f32>()
                + (pc.row_span - 1) as f32 * v_spacing;
            if required_h > current_span_h {
                let excess = required_h - current_span_h;
                let per_row = excess / pc.row_span as f32;
                for r in span_rows {
                    row_h[r] += per_row;
                }
            }
        }
    }

    // Baseline alignment pass (§17.5.3): calculate row maximum baseline distance
    let mut row_max_baseline = vec![0.0f32; num_rows];
    for pc in placed_cells.iter() {
        let cell = get_cell(container, pc.loc);
        if matches!(cell.style.vertical_align, VerticalAlign::Baseline) {
            row_max_baseline[pc.row_start] = row_max_baseline[pc.row_start].max(pc.baseline);
        }
    }

    // Expand row heights if baseline shifting increases the required height
    for pc in placed_cells.iter() {
        let cell = get_cell(container, pc.loc);
        if matches!(cell.style.vertical_align, VerticalAlign::Baseline) && pc.row_span == 1 {
            let shift = row_max_baseline[pc.row_start] - pc.baseline;
            let required_h = if collapsed {
                let border = cell.style.border_width;
                (cell.geometry.border_box.height - border.top - border.bottom).max(0.0)
                    + 0.5 * (row_boundary[pc.row_start] + row_boundary[pc.row_start + 1])
            } else {
                cell.geometry.border_box.height
            };
            row_h[pc.row_start] = row_h[pc.row_start].max(shift + required_h);
        }
    }
    (col_x, row_h, row_max_baseline)
}
