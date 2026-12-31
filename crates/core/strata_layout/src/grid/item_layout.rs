//! Column/row track intrinsic sizing and final placed grid item layout.

use super::placement::PlacedItem;
use super::tracks::{
    calculate_offset_with_collapsed, calculate_span_size_with_collapsed,
    compute_collapsed_auto_fit_mask, resolve_tracks_with_collapsed,
};
use super::solve_grid_with_subgrid_guarded;
use crate::box_model::clamp_dimension_with_node;
use crate::geometry::{LayoutGeometry, Rect};
use crate::tree::LayoutNode;
use strata_style::types::{Display, GridTrack, GridTrackBreadth};

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_column_tracks(
    container: &LayoutNode,
    is_subgrid_cols: bool,
    inherited_cols: Option<&[f32]>,
    expanded_col_template: Vec<GridTrack>,
    col_auto_fit_mask: &[bool],
    placed_items: &[PlacedItem],
    total_cols: usize,
    inner_width: f32,
    gap_col: f32,
) -> (Vec<f32>, Vec<bool>) {
    let mut col_collapsed: Vec<bool> = Vec::new();
    let col_sizes = if let (true, Some(cols)) = (is_subgrid_cols, inherited_cols) {
        cols.to_vec()
    } else {
        let mut col_tracks = if expanded_col_template.is_empty() {
            vec![GridTrack::Fr(1.0)]
        } else {
            expanded_col_template
        };
        while col_tracks.len() < total_cols {
            col_tracks.push(GridTrack::Auto);
        }
        col_collapsed = compute_collapsed_auto_fit_mask(
            col_tracks.len(),
            &col_auto_fit_mask,
            &placed_items,
            true,
        );
        let has_col_fr = col_tracks.iter().enumerate().any(|(i, t)| {
            !col_collapsed.get(i).copied().unwrap_or(false)
                && matches!(
                    t,
                    GridTrack::Fr(_) | GridTrack::MinMax(_, GridTrackBreadth::Fr(_))
                )
        });
        let needs_col_intrinsic = col_tracks.iter().enumerate().any(|(i, t)| {
            !col_collapsed.get(i).copied().unwrap_or(false)
                && matches!(
                    t,
                    GridTrack::Auto
                        | GridTrack::MinContent
                        | GridTrack::MaxContent
                        | GridTrack::MinMax(
                            _,
                            GridTrackBreadth::Auto
                                | GridTrackBreadth::MinContent
                                | GridTrackBreadth::MaxContent
                        )
                )
        });
        if needs_col_intrinsic {
            let mut intrinsic_cols = vec![0.0f32; col_tracks.len()];
            for item in placed_items {
                let child = &container.children[item.child_index];
                let mut track_spans_intrinsic = false;
                for c in 0..item.col_span {
                    let col = item.col_start + c;
                    if let Some(t) = col_tracks.get(col) {
                        if matches!(
                            t,
                            GridTrack::Auto
                                | GridTrack::MinContent
                                | GridTrack::MaxContent
                                | GridTrack::MinMax(
                                    _,
                                    GridTrackBreadth::Auto
                                        | GridTrackBreadth::MinContent
                                        | GridTrackBreadth::MaxContent
                                )
                        ) {
                            track_spans_intrinsic = true;
                            break;
                        }
                    }
                }
                if !track_spans_intrinsic {
                    continue;
                }
                let sizes = crate::intrinsic::compute_min_max_sizes(child, Some(inner_width));
                let margin_h = child.style.margin.left + child.style.margin.right;
                for c in 0..item.col_span {
                    let col = item.col_start + c;
                    let Some(track) = col_tracks.get(col) else {
                        continue;
                    };
                    let contrib = match track {
                        GridTrack::MinContent
                        | GridTrack::MinMax(_, GridTrackBreadth::MinContent) => {
                            sizes.min_content + margin_h
                        }
                        GridTrack::MaxContent
                        | GridTrack::MinMax(_, GridTrackBreadth::MaxContent) => {
                            sizes.max_content + margin_h
                        }
                        GridTrack::Auto | GridTrack::MinMax(_, GridTrackBreadth::Auto) => {
                            if has_col_fr {
                                (sizes.max_content + margin_h).min(inner_width)
                            } else {
                                (sizes.min_content + margin_h).min(inner_width)
                            }
                        }
                        _ => continue,
                    };
                    intrinsic_cols[col] = intrinsic_cols[col].max(contrib / item.col_span as f32);
                }
            }
            resolve_tracks_with_collapsed(
                &col_tracks,
                &col_collapsed,
                inner_width,
                gap_col,
                Some(&intrinsic_cols),
                true,
            )
        } else {
            resolve_tracks_with_collapsed(
                &col_tracks,
                &col_collapsed,
                inner_width,
                gap_col,
                None,
                true,
            )
        }
    };
    (col_sizes, col_collapsed)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_row_tracks(
    container: &mut LayoutNode,
    inherited_rows: Option<&[f32]>,
    expanded_row_template: Vec<GridTrack>,
    row_auto_fit_mask: &[bool],
    placed_items: &[PlacedItem],
    col_sizes: &[f32],
    col_collapsed: &[bool],
    total_rows: usize,
    inner_height: Option<f32>,
    available_height: f32,
    gap_col: f32,
    gap_row: f32,
    guard: crate::tree::LayoutDepthGuard,
) -> (Vec<f32>, Vec<bool>) {
    let is_subgrid_rows = container.style.grid_template_rows.first() == Some(&GridTrack::Subgrid);
    let mut row_collapsed: Vec<bool> = Vec::new();
    let row_sizes = if let (true, Some(rows)) = (is_subgrid_rows, inherited_rows) {
        rows.to_vec()
    } else {
        let mut row_tracks = expanded_row_template;
        while row_tracks.len() < total_rows {
            row_tracks.push(GridTrack::Auto);
        }
        row_collapsed = compute_collapsed_auto_fit_mask(
            row_tracks.len(),
            &row_auto_fit_mask,
            &placed_items,
            false,
        );

        let needs_intrinsic_rows = inner_height.is_none()
            || row_tracks.iter().any(|t| {
                matches!(
                    t,
                    GridTrack::Auto
                        | GridTrack::MinContent
                        | GridTrack::MaxContent
                        | GridTrack::MinMax(
                            _,
                            GridTrackBreadth::Auto
                                | GridTrackBreadth::MinContent
                                | GridTrackBreadth::MaxContent
                        )
                )
            });

        let mut intrinsic_rows = vec![0.0f32; row_tracks.len()];
        if needs_intrinsic_rows {
            let cg = guard.enter().unwrap_or(guard);
            for item in placed_items {
                let child = &mut container.children[item.child_index];
                let item_width = calculate_span_size_with_collapsed(
                    &col_sizes,
                    &col_collapsed,
                    item.col_start,
                    item.col_span,
                    gap_col,
                );
                child.compute_layout_guarded(item_width, available_height, None, 0.0, cg);
                let item_h = child.geometry.border_box.height
                    + child.style.margin.top
                    + child.style.margin.bottom;
                let h_per_row = item_h / item.row_span as f32;
                for r in 0..item.row_span {
                    let row = item.row_start + r;
                    if row >= intrinsic_rows.len()
                        || matches!(
                            row_tracks.get(row),
                            Some(GridTrack::Px(_) | GridTrack::Percent(_))
                        )
                    {
                        continue;
                    }
                    intrinsic_rows[row] = intrinsic_rows[row].max(h_per_row);
                }
            }
        }

        if let Some(h) = inner_height {
            let stretch_auto_rows =
                container.style.overflow_y == strata_style::types::Overflow::Visible;
            resolve_tracks_with_collapsed(
                &row_tracks,
                &row_collapsed,
                h,
                gap_row,
                Some(&intrinsic_rows),
                stretch_auto_rows,
            )
        } else {
            row_tracks
                .iter()
                .enumerate()
                .map(|(r, track)| {
                    if row_collapsed.get(r).copied().unwrap_or(false) {
                        return 0.0;
                    }
                    match track {
                        GridTrack::Px(px) => px.max(0.0),
                        _ => intrinsic_rows.get(r).copied().unwrap_or(0.0),
                    }
                })
                .collect()
        }
    };
    (row_sizes, row_collapsed)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn layout_placed_items(
    container: &mut LayoutNode,
    placed_items: Vec<PlacedItem>,
    col_sizes: &[f32],
    col_collapsed: &[bool],
    row_sizes: &[f32],
    row_collapsed: &[bool],
    gap_col: f32,
    gap_row: f32,
    guard: crate::tree::LayoutDepthGuard,
) {
    let child_guard = guard.enter();
    for item in placed_items {
        let child = &mut container.children[item.child_index];

        let offset_x =
            calculate_offset_with_collapsed(&col_sizes, &col_collapsed, item.col_start, gap_col);
        let span_width = calculate_span_size_with_collapsed(
            &col_sizes,
            &col_collapsed,
            item.col_start,
            item.col_span,
            gap_col,
        );

        let offset_y =
            calculate_offset_with_collapsed(&row_sizes, &row_collapsed, item.row_start, gap_row);
        let span_height = calculate_span_size_with_collapsed(
            &row_sizes,
            &row_collapsed,
            item.row_start,
            item.row_span,
            gap_row,
        );

        let child_margin = child.style.margin;
        let item_w = (span_width - child_margin.left - child_margin.right).max(0.0);
        let item_h = (span_height - child_margin.top - child_margin.bottom).max(0.0);
        let item_x = container.geometry.content_box.x + offset_x + child_margin.left;
        let item_y = container.geometry.content_box.y + offset_y + child_margin.top;

        // Subgrid handling: if child is display: grid with subgrid columns or rows, inherit tracks
        if child.style.display == strata_style::types::Display::Grid {
            let is_child_subgrid_cols =
                child.style.grid_template_columns.first() == Some(&GridTrack::Subgrid);
            let is_child_subgrid_rows =
                child.style.grid_template_rows.first() == Some(&GridTrack::Subgrid);
            if is_child_subgrid_cols || is_child_subgrid_rows {
                child.geometry = LayoutGeometry::from_border_box(
                    Rect::new(item_x, item_y, item_w, item_h),
                    child.style.padding,
                    child.style.border_width,
                    child.style.margin,
                );
                child.applied_relative_offset = (0.0, 0.0);
                child.geometry.snap_to_pixel();
                let sub_cols = if is_child_subgrid_cols {
                    let end = (item.col_start + item.col_span).min(col_sizes.len());
                    Some(&col_sizes[item.col_start..end])
                } else {
                    None
                };
                let sub_rows = if is_child_subgrid_rows {
                    let end = (item.row_start + item.row_span).min(row_sizes.len());
                    Some(&row_sizes[item.row_start..end])
                } else {
                    None
                };
                if let Some(cg) = child_guard {
                    solve_grid_with_subgrid_guarded(child, item_w, item_h, sub_cols, sub_rows, cg);
                }
                continue;
            }
        }

        if let Some(cg) = child_guard {
            child.geometry.border_box.x = 0.0;
            child.geometry.border_box.y = 0.0;
            child.applied_relative_offset = (0.0, 0.0);
            child.compute_layout_guarded(span_width, span_height, None, 0.0, cg);

            let stretch_w = if child.style.width == strata_style::types::Dimension::Auto
                && (child.geometry.border_box.width > item_w + 0.5
                    || (matches!(
                        child.style.display,
                        Display::Block | Display::Flex | Display::Grid | Display::Table
                    ) && child.geometry.border_box.width < item_w))
            {
                clamp_dimension_with_node(
                    item_w,
                    child.style.min_width,
                    child.style.max_width,
                    span_width,
                    child,
                )
            } else {
                child.geometry.border_box.width
            };

            let can_stretch_h = child.style.height == strata_style::types::Dimension::Auto
                && !matches!(
                    child.style.align_self,
                    strata_style::types::AlignSelf::FlexStart
                        | strata_style::types::AlignSelf::FlexEnd
                        | strata_style::types::AlignSelf::Center
                        | strata_style::types::AlignSelf::Baseline
                );
            let stretch_h = if can_stretch_h && child.geometry.border_box.height < item_h {
                clamp_dimension_with_node(
                    item_h,
                    child.style.min_height,
                    child.style.max_height,
                    span_height,
                    child,
                )
            } else {
                child.geometry.border_box.height
            };

            if (stretch_w - child.geometry.border_box.width).abs() > 0.01
                || (stretch_h - child.geometry.border_box.height).abs() > 0.01
            {
                child.geometry = LayoutGeometry::from_border_box(
                    Rect::new(
                        child.geometry.border_box.x,
                        child.geometry.border_box.y,
                        stretch_w,
                        stretch_h,
                    ),
                    child.style.effective_padding_with_scrollbar_gutter(),
                    child.style.border_width,
                    child.style.margin,
                );
                child.applied_relative_offset = (0.0, 0.0);
                if !child.children.is_empty() {
                    child.layout_children_guarded(cg);
                } else {
                    child.update_scroll_metrics();
                }
            }

            child.translate(
                item_x - child.geometry.border_box.x,
                item_y - child.geometry.border_box.y,
            );
            child.geometry.snap_to_pixel();
        }
    }
}
