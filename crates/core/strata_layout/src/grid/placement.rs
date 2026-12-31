//! Named grid area synthesis, multi-pass item placement, and occupancy tracking.

use super::MAX_GRID_TRACKS;
use crate::tree::LayoutNode;
use strata_style::types::{Display, GridTrack, Position};

#[derive(Clone, Copy)]
pub(super) struct PlacedItem {
    pub(super) child_index: usize,
    pub(super) col_start: usize,
    pub(super) col_span: usize,
    pub(super) row_start: usize,
    pub(super) row_span: usize,
}

pub(super) fn synthesize_named_grid_areas(container: &mut LayoutNode) {
    // Synthesize named grid areas into row/column lines (W3C CSS Grid Level 2 §7.3)
    if !container.style.grid_template_areas.is_empty() {
        for child in &mut container.children {
            if let Some(ref area_name) = child.style.grid_area {
                if child.style.grid_column_start.is_none() && child.style.grid_row_start.is_none() {
                    let mut min_r = None;
                    let mut max_r = None;
                    let mut min_c = None;
                    let mut max_c = None;
                    for (r_idx, row) in container.style.grid_template_areas.iter().enumerate() {
                        for (c_idx, cell) in row.iter().enumerate() {
                            if cell == area_name {
                                min_r = Some(min_r.map_or(r_idx, |m: usize| m.min(r_idx)));
                                max_r = Some(max_r.map_or(r_idx, |m: usize| m.max(r_idx)));
                                min_c = Some(min_c.map_or(c_idx, |m: usize| m.min(c_idx)));
                                max_c = Some(max_c.map_or(c_idx, |m: usize| m.max(c_idx)));
                            }
                        }
                    }
                    if let (Some(r_min), Some(r_max), Some(c_min), Some(c_max)) =
                        (min_r, max_r, min_c, max_c)
                    {
                        child.style.grid_row_start = Some((r_min + 1) as i32);
                        child.style.grid_row_span = Some((r_max - r_min + 1) as u32);
                        child.style.grid_column_start = Some((c_min + 1) as i32);
                        child.style.grid_column_span = Some((c_max - c_min + 1) as u32);
                    }
                }
            }
        }
    }
}

pub(super) fn place_grid_items(
    container: &LayoutNode,
    explicit_cols: usize,
    explicit_rows: usize,
    expanded_row_template: &[GridTrack],
) -> (Vec<PlacedItem>, usize, usize) {
    let mut num_cols = explicit_cols;

    for child in &container.children {
        if child.style.position == Position::Absolute
            || child.style.position == Position::Fixed
            || child.style.display == Display::None
        {
            continue;
        }
        let (c_start, c_span) = resolve_axis_placement(
            child.style.grid_column_start,
            child.style.grid_column_end,
            child.style.grid_column_span,
            explicit_cols,
        );
        if let Some(start) = c_start {
            num_cols = num_cols.max(start + c_span).min(MAX_GRID_TRACKS);
        } else {
            num_cols = num_cols.max(c_span).min(MAX_GRID_TRACKS);
        }
    }

    // 3. Grid Item Multi-Pass Placement (W3C CSS Grid Layout Level 2 §8.5)
    let mut placed: Vec<Option<PlacedItem>> = vec![None; container.children.len()];
    let mut grid_occupancy: Vec<Vec<bool>> = Vec::new(); // grid_occupancy[row][col]

    let is_dense = container.style.grid_auto_flow.is_dense();
    let is_col_flow = !container.style.grid_auto_flow.is_row();

    // Step 1: Position items with definite row and definite column
    for (child_idx, child) in container.children.iter().enumerate() {
        if child.style.position == Position::Absolute
            || child.style.position == Position::Fixed
            || child.style.display == Display::None
        {
            continue;
        }
        let (c_opt, col_span) = resolve_axis_placement(
            child.style.grid_column_start,
            child.style.grid_column_end,
            child.style.grid_column_span,
            explicit_cols,
        );
        let (r_opt, row_span) = resolve_axis_placement(
            child.style.grid_row_start,
            child.style.grid_row_end,
            child.style.grid_row_span,
            explicit_rows,
        );
        if let (Some(c), Some(r)) = (c_opt, r_opt) {
            mark_cell_range_occupied(&mut grid_occupancy, r, c, row_span, col_span);
            placed[child_idx] = Some(PlacedItem {
                child_index: child_idx,
                col_start: c,
                col_span,
                row_start: r,
                row_span,
            });
            num_cols = num_cols.max(c + col_span).min(MAX_GRID_TRACKS);
        }
    }

    // Step 2: Position items with definite row, auto column
    for (child_idx, child) in container.children.iter().enumerate() {
        if child.style.position == Position::Absolute
            || child.style.position == Position::Fixed
            || child.style.display == Display::None
        {
            continue;
        }
        let (c_opt, col_span) = resolve_axis_placement(
            child.style.grid_column_start,
            child.style.grid_column_end,
            child.style.grid_column_span,
            explicit_cols,
        );
        let (r_opt, row_span) = resolve_axis_placement(
            child.style.grid_row_start,
            child.style.grid_row_end,
            child.style.grid_row_span,
            explicit_rows,
        );
        if let (None, Some(r)) = (c_opt, r_opt) {
            let mut c = 0;
            loop {
                if c + col_span > MAX_GRID_TRACKS {
                    c = MAX_GRID_TRACKS.saturating_sub(col_span);
                    mark_cell_range_occupied(&mut grid_occupancy, r, c, row_span, col_span);
                    placed[child_idx] = Some(PlacedItem {
                        child_index: child_idx,
                        col_start: c,
                        col_span,
                        row_start: r,
                        row_span,
                    });
                    num_cols = num_cols.max(c + col_span).min(MAX_GRID_TRACKS);
                    break;
                }
                ensure_grid_dimensions(&mut grid_occupancy, r + row_span, c + col_span);
                if is_cell_range_free(&grid_occupancy, r, c, row_span, col_span) {
                    mark_cell_range_occupied(&mut grid_occupancy, r, c, row_span, col_span);
                    placed[child_idx] = Some(PlacedItem {
                        child_index: child_idx,
                        col_start: c,
                        col_span,
                        row_start: r,
                        row_span,
                    });
                    num_cols = num_cols.max(c + col_span).min(MAX_GRID_TRACKS);
                    break;
                }
                c += 1;
            }
        }
    }

    // Step 3: Position items with definite column, auto row
    for (child_idx, child) in container.children.iter().enumerate() {
        if child.style.position == Position::Absolute
            || child.style.position == Position::Fixed
            || child.style.display == Display::None
        {
            continue;
        }
        let (c_opt, col_span) = resolve_axis_placement(
            child.style.grid_column_start,
            child.style.grid_column_end,
            child.style.grid_column_span,
            explicit_cols,
        );
        let (r_opt, row_span) = resolve_axis_placement(
            child.style.grid_row_start,
            child.style.grid_row_end,
            child.style.grid_row_span,
            explicit_rows,
        );
        if let (Some(c), None) = (c_opt, r_opt) {
            let mut r = 0;
            loop {
                if r + row_span > MAX_GRID_TRACKS {
                    r = MAX_GRID_TRACKS.saturating_sub(row_span);
                    mark_cell_range_occupied(&mut grid_occupancy, r, c, row_span, col_span);
                    placed[child_idx] = Some(PlacedItem {
                        child_index: child_idx,
                        col_start: c,
                        col_span,
                        row_start: r,
                        row_span,
                    });
                    num_cols = num_cols.max(c + col_span).min(MAX_GRID_TRACKS);
                    break;
                }
                ensure_grid_dimensions(&mut grid_occupancy, r + row_span, c + col_span);
                if is_cell_range_free(&grid_occupancy, r, c, row_span, col_span) {
                    mark_cell_range_occupied(&mut grid_occupancy, r, c, row_span, col_span);
                    placed[child_idx] = Some(PlacedItem {
                        child_index: child_idx,
                        col_start: c,
                        col_span,
                        row_start: r,
                        row_span,
                    });
                    num_cols = num_cols.max(c + col_span).min(MAX_GRID_TRACKS);
                    break;
                }
                r += 1;
            }
        }
    }

    // Step 4: Position remaining auto items (and advance cursor in DOM order)
    let mut cursor_row = 0;
    let mut cursor_col = 0;

    for (child_idx, child) in container.children.iter().enumerate() {
        if child.style.position == Position::Absolute
            || child.style.position == Position::Fixed
            || child.style.display == Display::None
        {
            continue;
        }

        if let Some(existing) = placed[child_idx] {
            if !is_dense {
                if !is_col_flow {
                    if existing.row_start > cursor_row
                        || (existing.row_start == cursor_row
                            && existing.col_start + existing.col_span > cursor_col)
                    {
                        cursor_row = existing.row_start;
                        cursor_col = existing.col_start + existing.col_span;
                    }
                } else if existing.col_start > cursor_col
                    || (existing.col_start == cursor_col
                        && existing.row_start + existing.row_span > cursor_row)
                {
                    cursor_col = existing.col_start;
                    cursor_row = existing.row_start + existing.row_span;
                }
            }
            continue;
        }

        let (_, col_span) = resolve_axis_placement(
            child.style.grid_column_start,
            child.style.grid_column_end,
            child.style.grid_column_span,
            explicit_cols,
        );
        let (_, row_span) = resolve_axis_placement(
            child.style.grid_row_start,
            child.style.grid_row_end,
            child.style.grid_row_span,
            explicit_rows,
        );

        if !is_col_flow {
            // Row-major auto placement
            let mut r = if is_dense { 0 } else { cursor_row };
            let mut c = if is_dense { 0 } else { cursor_col };

            loop {
                if r + row_span > MAX_GRID_TRACKS {
                    break;
                }
                ensure_grid_dimensions(&mut grid_occupancy, r + row_span, num_cols);

                if c + col_span > num_cols {
                    r += 1;
                    c = 0;
                    continue;
                }

                if is_cell_range_free(&grid_occupancy, r, c, row_span, col_span) {
                    mark_cell_range_occupied(&mut grid_occupancy, r, c, row_span, col_span);
                    placed[child_idx] = Some(PlacedItem {
                        child_index: child_idx,
                        col_start: c,
                        col_span,
                        row_start: r,
                        row_span,
                    });
                    if !is_dense {
                        cursor_row = r;
                        cursor_col = c + col_span;
                    }
                    break;
                }

                c += 1;
            }
        } else {
            // Column-major auto placement
            let explicit_rows = expanded_row_template.len();
            let max_rows = if explicit_rows == 0 {
                grid_occupancy.len().max(1)
            } else {
                explicit_rows
            };

            let mut c = if is_dense { 0 } else { cursor_col };
            let mut r = if is_dense { 0 } else { cursor_row };

            loop {
                if c + col_span > MAX_GRID_TRACKS {
                    break;
                }
                ensure_grid_dimensions(
                    &mut grid_occupancy,
                    max_rows.max(r + row_span),
                    c + col_span,
                );

                if r + row_span > max_rows && max_rows > 0 {
                    c += 1;
                    r = 0;
                    continue;
                }

                if is_cell_range_free(&grid_occupancy, r, c, row_span, col_span) {
                    mark_cell_range_occupied(&mut grid_occupancy, r, c, row_span, col_span);
                    placed[child_idx] = Some(PlacedItem {
                        child_index: child_idx,
                        col_start: c,
                        col_span,
                        row_start: r,
                        row_span,
                    });
                    if !is_dense {
                        cursor_col = c;
                        cursor_row = r + row_span;
                    }
                    num_cols = num_cols.max(c + col_span).min(MAX_GRID_TRACKS);
                    break;
                }

                r += 1;
            }
        }
    }

    let placed_items: Vec<PlacedItem> = placed.into_iter().flatten().collect();

    let total_cols = num_cols
        .max(grid_occupancy.first().map_or(1, |row| row.len()))
        .clamp(1, MAX_GRID_TRACKS);
    let total_rows = grid_occupancy.len().clamp(1, MAX_GRID_TRACKS);
    (placed_items, total_cols, total_rows)
}

fn ensure_grid_dimensions(grid: &mut Vec<Vec<bool>>, rows: usize, cols: usize) {
    let bounded_rows = rows.min(MAX_GRID_TRACKS);
    let bounded_cols = cols.min(MAX_GRID_TRACKS);
    let current_cols = grid
        .first()
        .map_or(bounded_cols, |r| r.len())
        .max(bounded_cols)
        .min(MAX_GRID_TRACKS);
    if grid.len() < bounded_rows {
        grid.resize_with(bounded_rows, || vec![false; current_cols]);
    }
    for row in grid.iter_mut() {
        if row.len() < current_cols {
            row.resize(current_cols, false);
        }
    }
}

fn is_cell_range_free(
    grid: &[Vec<bool>],
    r_start: usize,
    c_start: usize,
    r_span: usize,
    c_span: usize,
) -> bool {
    for r in r_start..(r_start + r_span).min(MAX_GRID_TRACKS) {
        if r >= grid.len() {
            continue;
        }
        let row = &grid[r];
        for c in c_start..(c_start + c_span).min(MAX_GRID_TRACKS) {
            if c < row.len() && row[c] {
                return false;
            }
        }
    }
    true
}

fn mark_cell_range_occupied(
    grid: &mut Vec<Vec<bool>>,
    r_start: usize,
    c_start: usize,
    r_span: usize,
    c_span: usize,
) {
    let r_end = (r_start + r_span).min(MAX_GRID_TRACKS);
    let c_end = (c_start + c_span).min(MAX_GRID_TRACKS);
    ensure_grid_dimensions(grid, r_end, c_end);
    for row in grid
        .iter_mut()
        .skip(r_start)
        .take(r_end.saturating_sub(r_start))
    {
        for cell in row
            .iter_mut()
            .skip(c_start)
            .take(c_end.saturating_sub(c_start))
        {
            *cell = true;
        }
    }
}

/// Resolves a 1-based CSS grid line (positive or negative) against explicit track count.
/// Negative line numbers count backwards from the end of the explicit grid (W3C CSS Grid Level 1 §8.3).
fn resolve_grid_line(line: i32, explicit_tracks: usize) -> usize {
    if line < 0 {
        // In W3C Grid Level 1 §8.3, -1 represents line (explicit_tracks + 1),
        // -2 represents line explicit_tracks, etc.
        let resolved = explicit_tracks as i32 + 2 + line;
        (resolved.clamp(1, MAX_GRID_TRACKS as i32) - 1) as usize
    } else {
        (line.clamp(1, MAX_GRID_TRACKS as i32) - 1) as usize
    }
}

/// Resolves start track index (0-based) and span for a grid item axis.
fn resolve_axis_placement(
    start: Option<i32>,
    end: Option<i32>,
    span: Option<u32>,
    explicit_tracks: usize,
) -> (Option<usize>, usize) {
    match (start, end) {
        (Some(s), Some(e)) => {
            let s_track = resolve_grid_line(s, explicit_tracks);
            let e_track = resolve_grid_line(e, explicit_tracks);
            if e_track > s_track {
                let track_span =
                    (e_track - s_track).clamp(1, MAX_GRID_TRACKS.saturating_sub(s_track).max(1));
                (Some(s_track), track_span)
            } else if s_track > e_track {
                let track_span =
                    (s_track - e_track).clamp(1, MAX_GRID_TRACKS.saturating_sub(e_track).max(1));
                (Some(e_track), track_span)
            } else {
                (Some(s_track), 1)
            }
        }
        (Some(s), None) => {
            let s_track = resolve_grid_line(s, explicit_tracks);
            let s_span = (span.unwrap_or(1).max(1) as usize)
                .min(MAX_GRID_TRACKS.saturating_sub(s_track).max(1));
            (Some(s_track), s_span)
        }
        (None, Some(e)) => {
            let e_track = resolve_grid_line(e, explicit_tracks);
            let s_span = (span.unwrap_or(1).max(1) as usize).min(MAX_GRID_TRACKS);
            let s_track = e_track.saturating_sub(s_span);
            (Some(s_track), s_span.max(1))
        }
        (None, None) => {
            let s_span = (span.unwrap_or(1).max(1) as usize).min(MAX_GRID_TRACKS);
            (None, s_span)
        }
    }
}
