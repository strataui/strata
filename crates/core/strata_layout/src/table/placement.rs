//! Table caption, cell, row, and row-group positioning plus vertical alignment.

use super::{get_cell_mut, get_row_mut, PlacedCell, RowLocation, TableBorderGrid};
use crate::geometry::{LayoutGeometry, Rect};
use crate::tree::LayoutNode;
use strata_style::types::{Display, EdgeInsets, VerticalAlign};

#[allow(clippy::too_many_arguments)]
pub(super) fn position_table_elements(
    container: &mut LayoutNode,
    rows: &[RowLocation],
    placed_cells: &[PlacedCell],
    top_captions: &[usize],
    bottom_captions: &[usize],
    col_w: &[f32],
    col_x: &[f32],
    row_h: &[f32],
    row_max_baseline: &[f32],
    num_rows: usize,
    num_cols: usize,
    available_height: f32,
    padding: EdgeInsets<f32>,
    border: EdgeInsets<f32>,
    margin: EdgeInsets<f32>,
    h_spacing: f32,
    v_spacing: f32,
    collapsed: bool,
    table_grid: Option<TableBorderGrid>,
    guard: crate::tree::LayoutDepthGuard,
    child_guard: Option<crate::tree::LayoutDepthGuard>,
) {
    let total_h_spacing = (num_cols.saturating_sub(1)) as f32 * h_spacing;
    // 5. Position Rows, Captions, and Cells
    let mut row_y = vec![0.0f32; num_rows];
    let mut current_rel_y = 0.0f32;
    for r in 0..num_rows {
        row_y[r] = current_rel_y;
        current_rel_y += row_h[r] + v_spacing;
    }

    let table_origin_x = container.geometry.border_box.x;
    let table_origin_y = container.geometry.border_box.y;
    let table_inner_w = col_w.iter().sum::<f32>() + total_h_spacing;
    let final_table_w = table_inner_w + padding.left + padding.right + border.left + border.right;

    let mut current_offset_y = border.top + padding.top;

    // Layout top captions (§17.4)
    for &cap_idx in top_captions {
        let cap = &mut container.children[cap_idx];
        let cg = child_guard.unwrap_or(guard);
        cap.compute_layout_guarded(final_table_w, available_height, None, 0.0, cg);
        let cap_h = cap.geometry.border_box.height;
        let cap_m = cap.style.margin;
        let cap_x = table_origin_x + border.left + padding.left + cap_m.left;
        let cap_y = table_origin_y + current_offset_y + cap_m.top;
        let dx = cap_x - cap.geometry.border_box.x;
        let dy = cap_y - cap.geometry.border_box.y;
        cap.translate(dx, dy);
        cap.geometry.border_box.x = cap_x;
        cap.geometry.border_box.y = cap_y;
        current_offset_y += cap_m.top + cap_h + cap_m.bottom;
    }

    let grid_origin_y = current_offset_y;

    // Position each cell
    for pc in placed_cells {
        let span_cols = pc.col_start..pc.col_start + pc.col_span;
        let cell_w: f32 =
            span_cols.map(|c| col_w[c]).sum::<f32>() + (pc.col_span - 1) as f32 * h_spacing;

        let span_rows = pc.row_start..pc.row_start + pc.row_span;
        let cell_h: f32 =
            span_rows.map(|r| row_h[r]).sum::<f32>() + (pc.row_span - 1) as f32 * v_spacing;

        let target_x = table_origin_x + col_x[pc.col_start];
        let target_y = table_origin_y + grid_origin_y + row_y[pc.row_start];

        let cell = get_cell_mut(container, pc.loc);
        let old_x = cell.geometry.border_box.x;
        let old_y = cell.geometry.border_box.y;
        let dx = target_x - old_x;
        let dy = target_y - old_y;
        cell.translate(dx, dy);

        let cell_padding = cell.style.padding;
        let cell_border = cell.style.border_width;
        let cell_margin = cell.style.margin;

        let measured_content_h = cell.geometry.content_box.height;
        cell.geometry = LayoutGeometry::from_border_box(
            Rect::new(target_x, target_y, cell_w, cell_h),
            cell_padding,
            cell_border,
            cell_margin,
        );

        // Apply cell vertical alignment (§17.5.3)
        let inner_avail_h = cell.geometry.content_box.height;
        let shift_y = match cell.style.vertical_align {
            VerticalAlign::Baseline => (row_max_baseline[pc.row_start] - pc.baseline).max(0.0),
            VerticalAlign::Middle => ((inner_avail_h - measured_content_h) / 2.0).max(0.0),
            VerticalAlign::Bottom => (inner_avail_h - measured_content_h).max(0.0),
            _ => 0.0,
        };

        if shift_y > 0.0 {
            for line in &mut cell.line_boxes {
                line.bounds.y += shift_y;
                for frag in &mut line.text_fragments {
                    frag.bounds.y += shift_y;
                    frag.baseline_y += shift_y;
                }
                for atomic in &mut line.atomic_fragments {
                    atomic.bounds.y += shift_y;
                }
            }
            for child in &mut cell.children {
                child.translate(0.0, shift_y);
            }
        }
    }

    // Set row container geometries
    for (r_idx, row_loc) in rows.iter().enumerate() {
        let r_y = table_origin_y + grid_origin_y + row_y[r_idx];
        let r_h = row_h[r_idx];
        let row = get_row_mut(container, *row_loc);
        row.geometry = LayoutGeometry::from_border_box(
            Rect::new(
                table_origin_x + border.left + padding.left,
                r_y,
                table_inner_w,
                r_h,
            ),
            row.style.padding,
            row.style.border_width,
            row.style.margin,
        );
    }

    // Set row group geometries
    for child in &mut container.children {
        if matches!(
            child.style.display,
            Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup
        ) {
            let mut min_y = f32::MAX;
            let mut max_y = f32::MIN;
            for row in &child.children {
                if row.geometry.border_box.height > 0.0 {
                    min_y = min_y.min(row.geometry.border_box.y);
                    max_y = max_y.max(row.geometry.border_box.y + row.geometry.border_box.height);
                }
            }
            let group_y = if min_y < f32::MAX {
                min_y
            } else {
                table_origin_y + grid_origin_y
            };
            let group_h = if max_y > f32::MIN {
                (max_y - min_y).max(0.0)
            } else {
                0.0
            };
            child.geometry = LayoutGeometry::from_border_box(
                Rect::new(
                    table_origin_x + border.left + padding.left,
                    group_y,
                    table_inner_w,
                    group_h,
                ),
                child.style.padding,
                child.style.border_width,
                child.style.margin,
            );
        }
    }

    let total_v_spacing = (num_rows.saturating_sub(1)) as f32 * v_spacing;
    let grid_h = row_h.iter().sum::<f32>() + total_v_spacing;
    current_offset_y = grid_origin_y + grid_h;

    // Layout bottom captions (§17.4)
    for &cap_idx in bottom_captions {
        let cap = &mut container.children[cap_idx];
        let cg = child_guard.unwrap_or(guard);
        cap.compute_layout_guarded(final_table_w, available_height, None, 0.0, cg);
        let cap_h = cap.geometry.border_box.height;
        let cap_m = cap.style.margin;
        let cap_x = table_origin_x + border.left + padding.left + cap_m.left;
        let cap_y = table_origin_y + current_offset_y + cap_m.top;
        let dx = cap_x - cap.geometry.border_box.x;
        let dy = cap_y - cap.geometry.border_box.y;
        cap.translate(dx, dy);
        cap.geometry.border_box.x = cap_x;
        cap.geometry.border_box.y = cap_y;
        current_offset_y += cap_m.top + cap_h + cap_m.bottom;
    }

    let final_table_h = current_offset_y + padding.bottom + border.bottom;

    if collapsed {
        if let Some(mut grid) = table_grid {
            grid.row_positions = vec![0.0f32; num_rows + 1];
            for r in 0..num_rows {
                grid.row_positions[r] = table_origin_y + grid_origin_y + row_y[r];
            }
            grid.row_positions[num_rows] =
                table_origin_y + grid_origin_y + row_y[num_rows - 1] + row_h[num_rows - 1];

            grid.col_positions = vec![0.0f32; num_cols + 1];
            for c in 0..num_cols {
                grid.col_positions[c] = table_origin_x + col_x[c];
            }
            grid.col_positions[num_cols] =
                table_origin_x + col_x[num_cols - 1] + col_w[num_cols - 1];

            container.table_grid = Some(grid);
        }
    } else {
        container.table_grid = None;
    }

    container.geometry = LayoutGeometry::from_border_box(
        Rect::new(table_origin_x, table_origin_y, final_table_w, final_table_h),
        padding,
        border,
        margin,
    );
}
