//! W3C CSS 2.1 Chapter 17 Table Layout Engine.
//!
//! Implements W3C CSS 2.1 §17.5 (Table Layout), §17.5.1 (Fixed & Auto Sizing),
//! §17.5.2 (Auto Table Sizing Algorithm), §17.5.3 (Cell Vertical Alignment),
//! §17.4 (Table Captions & Wrapper Box), and §17.6 (Borders: Separated vs Collapsed).

#![allow(clippy::needless_range_loop)]


mod borders;
mod placement;
mod sizing;

pub use borders::{
    border_style_priority, resolve_collapsed_border, CollapsedBorderEdge, ElementSource,
    TableBorderGrid,
};

use crate::box_model::resolve_dimension;
use crate::geometry::{LayoutGeometry, Rect};
use crate::tree::LayoutNode;
use strata_style::types::{BorderCollapse, CaptionSide, Display, Position};

/// Location of a table cell within the container's hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellLocation {
    pub group_idx: Option<usize>,
    pub row_idx: usize,
    pub cell_idx: usize,
}

/// A cell placed within the 2D table grid matrix.
#[derive(Debug, Clone)]
struct PlacedCell {
    loc: CellLocation,
    row_start: usize,
    col_start: usize,
    col_span: usize,
    row_span: usize,
    min_w: f32,
    max_w: f32,
    baseline: f32,
}

/// Reference to a row within the table hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RowLocation {
    group_idx: Option<usize>,
    row_idx: usize,
}

/// Solves W3C CSS Table Layout for a table container and its rows/cells.
pub fn solve_table(container: &mut LayoutNode, available_width: f32, available_height: f32) {
    solve_table_guarded(
        container,
        available_width,
        available_height,
        crate::tree::LayoutDepthGuard::root(),
    );
}

/// Solves W3C CSS Table Layout with an active depth guard to prevent stack overflow.
pub fn solve_table_guarded(
    container: &mut LayoutNode,
    available_width: f32,
    available_height: f32,
    guard: crate::tree::LayoutDepthGuard,
) {
    let _prof = crate::prof::Scope::new(crate::prof::Slot::Table);
    if guard.is_exhausted() {
        crate::tree::record_layout_overflow(guard.current_depth(), guard.max_depth());
        return;
    }
    let padding = container.style.padding;
    let border = container.style.border_width;
    let margin = container.style.margin;

    let (h_spacing, v_spacing) = match container.style.border_collapse {
        BorderCollapse::Collapse => (0.0, 0.0),
        BorderCollapse::Separate => container.style.border_spacing,
    };

    // 1. Discover Table Captions and Rows
    let mut top_captions: Vec<usize> = Vec::new();
    let mut bottom_captions: Vec<usize> = Vec::new();
    let mut rows: Vec<RowLocation> = Vec::new();

    for (i, child) in container.children.iter().enumerate() {
        match child.style.display {
            Display::TableCaption => {
                if child.style.caption_side == CaptionSide::Bottom {
                    bottom_captions.push(i);
                } else {
                    top_captions.push(i);
                }
            }
            Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup => {
                for (r, row) in child.children.iter().enumerate() {
                    if row.style.display == Display::TableRow {
                        rows.push(RowLocation {
                            group_idx: Some(i),
                            row_idx: r,
                        });
                    }
                }
            }
            Display::TableRow => {
                rows.push(RowLocation {
                    group_idx: None,
                    row_idx: i,
                });
            }
            _ => {}
        }
    }

    let child_guard = guard.enter();

    if rows.is_empty() {
        let mut total_h = padding.top + padding.bottom + border.top + border.bottom;
        let w = resolve_dimension(container.style.width, available_width).unwrap_or(0.0);
        let table_origin_x = container.geometry.border_box.x;
        let table_origin_y = container.geometry.border_box.y;

        let cg = child_guard.unwrap_or(guard);
        for &cap_idx in top_captions.iter().chain(bottom_captions.iter()) {
            let cap = &mut container.children[cap_idx];
            cap.compute_layout_guarded(w, available_height, None, 0.0, cg);
            let cap_h = cap.geometry.border_box.height;
            let cap_m = cap.style.margin;
            cap.geometry = LayoutGeometry::from_border_box(
                Rect::new(
                    table_origin_x + border.left + padding.left + cap_m.left,
                    table_origin_y + total_h + cap_m.top,
                    w,
                    cap_h,
                ),
                cap.style.padding,
                cap.style.border_width,
                cap_m,
            );
            total_h += cap_m.top + cap_h + cap_m.bottom;
        }

        container.geometry = LayoutGeometry::from_border_box(
            Rect::new(table_origin_x, table_origin_y, w, total_h),
            padding,
            border,
            margin,
        );
        return;
    }

    // 2. Build 2D Grid Matrix and place cells considering colspans and rowspans
    let mut occupied: Vec<Vec<bool>> = Vec::new();
    let mut placed_cells: Vec<PlacedCell> = Vec::new();

    for (r_idx, row_loc) in rows.iter().enumerate() {
        if occupied.len() <= r_idx {
            occupied.resize(r_idx + 1, Vec::new());
        }

        let cell_count = get_row(container, *row_loc).children.len();
        let mut col_cursor = 0;

        for c_idx in 0..cell_count {
            let (col_span, row_span) = {
                let cell = get_cell(
                    container,
                    CellLocation {
                        group_idx: row_loc.group_idx,
                        row_idx: row_loc.row_idx,
                        cell_idx: c_idx,
                    },
                );
                if cell.style.display == Display::None
                    || cell.style.position == Position::Absolute
                    || cell.style.position == Position::Fixed
                {
                    continue;
                }
                (
                    cell.style.colspan.max(1) as usize,
                    cell.style.rowspan.max(1) as usize,
                )
            };

            // Advance cursor past occupied cells
            while col_cursor < occupied[r_idx].len() && occupied[r_idx][col_cursor] {
                col_cursor += 1;
            }

            let start_col = col_cursor;
            let end_col = start_col + col_span;
            let end_row = r_idx + row_span;

            // Expand occupancy matrix
            if occupied.len() < end_row {
                occupied.resize(end_row, Vec::new());
            }
            for r in r_idx..end_row {
                if occupied[r].len() < end_col {
                    occupied[r].resize(end_col, false);
                }
                for c in start_col..end_col {
                    occupied[r][c] = true;
                }
            }

            placed_cells.push(PlacedCell {
                loc: CellLocation {
                    group_idx: row_loc.group_idx,
                    row_idx: row_loc.row_idx,
                    cell_idx: c_idx,
                },
                row_start: r_idx,
                col_start: start_col,
                col_span,
                row_span,
                min_w: 0.0,
                max_w: 0.0,
                baseline: 0.0,
            });

            col_cursor = end_col;
        }
    }

    let num_cols = occupied.iter().map(|r| r.len()).max().unwrap_or(0);
    let num_rows = occupied.len();

    if num_cols == 0 || num_rows == 0 {
        return;
    }

    // Resolve shared horizontal and vertical borders (CSS 2.1 §17.6.2).
    let collapsed = container.style.border_collapse == BorderCollapse::Collapse;

    let (table_grid, row_boundary) = borders::resolve_table_border_grid(
        container,
        &rows,
        &placed_cells,
        num_rows,
        num_cols,
        collapsed,
    );

    let col_w = sizing::compute_column_widths(
        container,
        &mut placed_cells,
        num_cols,
        available_width,
        padding,
        border,
        margin,
        h_spacing,
    );

    let (col_x, row_h, row_max_baseline) = sizing::measure_row_heights(
        container,
        &mut placed_cells,
        &col_w,
        &row_boundary,
        num_rows,
        num_cols,
        available_height,
        padding,
        border,
        h_spacing,
        v_spacing,
        collapsed,
        guard,
        child_guard,
    );

    placement::position_table_elements(
        container,
        &rows,
        &placed_cells,
        &top_captions,
        &bottom_captions,
        &col_w,
        &col_x,
        &row_h,
        &row_max_baseline,
        num_rows,
        num_cols,
        available_height,
        padding,
        border,
        margin,
        h_spacing,
        v_spacing,
        collapsed,
        table_grid,
        guard,
        child_guard,
    );
}

#[inline(always)]
fn get_row(container: &LayoutNode, loc: RowLocation) -> &LayoutNode {
    match loc.group_idx {
        Some(g) => &container.children[g].children[loc.row_idx],
        None => &container.children[loc.row_idx],
    }
}

#[inline(always)]
fn get_row_mut(container: &mut LayoutNode, loc: RowLocation) -> &mut LayoutNode {
    match loc.group_idx {
        Some(g) => &mut container.children[g].children[loc.row_idx],
        None => &mut container.children[loc.row_idx],
    }
}

#[inline(always)]
fn get_cell(container: &LayoutNode, loc: CellLocation) -> &LayoutNode {
    match loc.group_idx {
        Some(g) => &container.children[g].children[loc.row_idx].children[loc.cell_idx],
        None => &container.children[loc.row_idx].children[loc.cell_idx],
    }
}

#[inline(always)]
fn get_cell_mut(container: &mut LayoutNode, loc: CellLocation) -> &mut LayoutNode {
    match loc.group_idx {
        Some(g) => &mut container.children[g].children[loc.row_idx].children[loc.cell_idx],
        None => &mut container.children[loc.row_idx].children[loc.cell_idx],
    }
}
