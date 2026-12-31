//! W3C CSS Grid Layout Level 2 Solver.

mod item_layout;
mod placement;
mod tracks;

use crate::box_model::{
    clamp_dimension, clamp_dimension_with_node, resolve_dimension, resolve_dimension_with_node,
};
use crate::geometry::{LayoutGeometry, Rect};
use crate::tree::LayoutNode;
use strata_style::types::GridTrack;

/// Maximum allowable tracks in either dimension per CSS Grid Level 1 specifications
/// (prevents unbounded memory allocation DoS on pathological or adversarial CSS).
pub const MAX_GRID_TRACKS: usize = 1000;

/// Solves W3C CSS Grid Layout Level 2 for a container and its items.
pub fn solve_grid(container: &mut LayoutNode, available_width: f32, available_height: f32) {
    solve_grid_guarded(
        container,
        available_width,
        available_height,
        crate::tree::LayoutDepthGuard::root(),
    );
}

/// Solves W3C CSS Grid Layout Level 2 with an active depth guard to prevent stack overflow.
pub fn solve_grid_guarded(
    container: &mut LayoutNode,
    available_width: f32,
    available_height: f32,
    guard: crate::tree::LayoutDepthGuard,
) {
    solve_grid_with_subgrid_guarded(
        container,
        available_width,
        available_height,
        None,
        None,
        guard,
    );
}

/// Solves W3C CSS Grid Layout Level 2 with subgrid track inheritance and active depth guard.
pub fn solve_grid_with_subgrid_guarded(
    container: &mut LayoutNode,
    available_width: f32,
    available_height: f32,
    inherited_cols: Option<&[f32]>,
    inherited_rows: Option<&[f32]>,
    guard: crate::tree::LayoutDepthGuard,
) {
    let _prof = crate::prof::Scope::new(crate::prof::Slot::Grid);
    if guard.is_exhausted() {
        crate::tree::record_layout_overflow(guard.current_depth(), guard.max_depth());
        return;
    }
    let padding = container.style.effective_padding_with_scrollbar_gutter();
    let border = container.style.border_width;
    let margin = container.style.margin;

    // 1. Resolve container dimensions
    let resolved_width =
        match resolve_dimension_with_node(container.style.width, available_width, container) {
            Some(w) => clamp_dimension_with_node(
                w,
                container.style.min_width,
                container.style.max_width,
                available_width,
                container,
            ),
            None => {
                let auto_w = (available_width - margin.left - margin.right).max(0.0);
                clamp_dimension_with_node(
                    auto_w,
                    container.style.min_width,
                    container.style.max_width,
                    available_width,
                    container,
                )
            }
        };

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
    let base_inner_h = resolved_height
        .map(|h| (h - padding.top - padding.bottom - border.top - border.bottom).max(0.0));
    let inner_height = match (base_inner_h, container.transition_content_height()) {
        (Some(h), Some(th)) => Some(h.max(th)),
        (other, _) => other,
    };

    let gap_col = container.style.gap_col.max(container.style.gap);
    let gap_row = container.style.gap_row.max(container.style.gap);

    // 2. Pre-calculate Column Bounds and Grid Dimensions (supporting named areas and implicit tracks)
    let area_rows = container.style.grid_template_areas.len();
    let area_cols = container
        .style
        .grid_template_areas
        .iter()
        .map(|r| r.len())
        .max()
        .unwrap_or(0);

    placement::synthesize_named_grid_areas(container);

    let is_subgrid_cols =
        container.style.grid_template_columns.first() == Some(&GridTrack::Subgrid);
    let (expanded_col_template, col_auto_fit_mask) = if is_subgrid_cols {
        (Vec::new(), Vec::new())
    } else {
        tracks::expand_auto_repeat_tracks(
            &container.style.grid_template_columns,
            Some(inner_width),
            gap_col,
        )
    };
    let is_subgrid_rows_early =
        container.style.grid_template_rows.first() == Some(&GridTrack::Subgrid);
    let (expanded_row_template, row_auto_fit_mask) = if is_subgrid_rows_early {
        (Vec::new(), Vec::new())
    } else {
        tracks::expand_auto_repeat_tracks(&container.style.grid_template_rows, inner_height, gap_row)
    };
    let explicit_cols = if is_subgrid_cols {
        inherited_cols.map_or(1, |c| c.len().max(1))
    } else {
        expanded_col_template.len().max(area_cols).max(1)
    };
    let explicit_rows = expanded_row_template.len().max(area_rows).max(1);
    let (placed_items, total_cols, total_rows) = placement::place_grid_items(
        container,
        explicit_cols,
        explicit_rows,
        &expanded_row_template,
    );

    // 4. Resolve Column Tracks
    let (col_sizes, col_collapsed) = item_layout::resolve_column_tracks(
        container,
        is_subgrid_cols,
        inherited_cols,
        expanded_col_template,
        &col_auto_fit_mask,
        &placed_items,
        total_cols,
        inner_width,
        gap_col,
    );

    // 5. Resolve Row Tracks
    let (row_sizes, row_collapsed) = item_layout::resolve_row_tracks(
        container,
        inherited_rows,
        expanded_row_template,
        &row_auto_fit_mask,
        &placed_items,
        &col_sizes,
        &col_collapsed,
        total_rows,
        inner_height,
        available_height,
        gap_col,
        gap_row,
        guard,
    );

    // 5. Finalize container geometry
    let total_rows_h: f32 = row_sizes.iter().sum();
    let active_rows = if row_collapsed.is_empty() {
        total_rows
    } else {
        row_collapsed.iter().filter(|&&c| !c).count()
    };
    let total_row_gaps = if active_rows > 1 {
        (active_rows - 1) as f32 * gap_row
    } else {
        0.0
    };
    let content_height = total_rows_h + total_row_gaps;

    let natural_height = content_height + padding.top + padding.bottom + border.top + border.bottom;
    let final_height = resolved_height.unwrap_or_else(|| {
        clamp_dimension_with_node(
            natural_height,
            container.style.min_height,
            container.style.max_height,
            available_height,
            container,
        )
    });

    let border_box = Rect::new(
        container.geometry.border_box.x,
        container.geometry.border_box.y,
        resolved_width,
        final_height,
    );
    container.geometry = LayoutGeometry::from_border_box(border_box, padding, border, margin);


    // 6. Layout and position placed grid items (recursively solving subgrids)
    item_layout::layout_placed_items(
        container,
        placed_items,
        &col_sizes,
        &col_collapsed,
        &row_sizes,
        &row_collapsed,
        gap_col,
        gap_row,
        guard,
    );

    container.geometry.snap_to_pixel();
}
