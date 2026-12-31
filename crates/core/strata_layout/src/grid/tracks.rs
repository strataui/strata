//! Grid track auto-repeat expansion, auto-fit collapsing, sizing, and span geometry.

use super::placement::PlacedItem;
use super::MAX_GRID_TRACKS;
use strata_style::types::{GridAutoRepeatMode, GridTrack, GridTrackBreadth};

/// Computes the definite track size contribution used for CSS Grid Level 2 §7.2.2.2
/// `repeat(auto-fill | auto-fit, ...)` repetition count calculation.
fn definite_auto_repeat_track_size(track: &GridTrack, available: f32) -> f32 {
    match track {
        GridTrack::Px(px) => px.max(0.0),
        GridTrack::Percent(pct) => (available * (pct / 100.0)).max(0.0),
        GridTrack::MinMax(min_b, max_b) => match *min_b {
            GridTrackBreadth::Px(px) => px.max(0.0),
            GridTrackBreadth::Percent(pct) => (available * (pct / 100.0)).max(0.0),
            _ => match *max_b {
                GridTrackBreadth::Px(px) => px.max(0.0),
                GridTrackBreadth::Percent(pct) => (available * (pct / 100.0)).max(0.0),
                _ => 0.0,
            },
        },
        _ => 0.0,
    }
}

/// Expands `GridTrack::AutoRepeat(AutoFill | AutoFit, pattern)` entries against the
/// container's available inner size and gap, returning `(expanded_tracks, is_auto_fit_mask)`.
pub(super) fn expand_auto_repeat_tracks(
    template: &[GridTrack],
    available_size: Option<f32>,
    gap: f32,
) -> (Vec<GridTrack>, Vec<bool>) {
    if !template
        .iter()
        .any(|t| matches!(t, GridTrack::AutoRepeat(_, _)))
    {
        return (template.to_vec(), vec![false; template.len()]);
    }

    let avail = available_size.unwrap_or(0.0).max(0.0);
    let mut fixed_count = 0usize;
    let mut fixed_size = 0.0f32;
    for t in template {
        if !matches!(t, GridTrack::AutoRepeat(_, _)) {
            fixed_count += 1;
            fixed_size += definite_auto_repeat_track_size(t, avail);
        }
    }

    let mut out = Vec::with_capacity(template.len());
    let mut auto_fit_mask = Vec::with_capacity(template.len());
    for t in template {
        match t {
            GridTrack::AutoRepeat(mode, pattern) => {
                let pat_len = pattern.len();
                if pat_len == 0 {
                    continue;
                }
                let pat_size: f32 = pattern
                    .iter()
                    .map(|pt| definite_auto_repeat_track_size(pt, avail))
                    .sum();
                let reps = if available_size.is_some() && avail > 0.0 && pat_size > 0.0 {
                    let unit = pat_size + pat_len as f32 * gap;
                    let numerator = avail + gap - fixed_size - fixed_count as f32 * gap + 1e-3;
                    let raw = if unit > 0.0 && numerator > 0.0 {
                        (numerator / unit).floor() as usize
                    } else {
                        1
                    };
                    let remaining_cap = MAX_GRID_TRACKS.saturating_sub(out.len());
                    let max_reps = (remaining_cap / pat_len).max(1);
                    raw.clamp(1, max_reps)
                } else {
                    1
                };
                let is_fit = *mode == GridAutoRepeatMode::AutoFit;
                for _ in 0..reps {
                    for pt in pattern {
                        if out.len() >= MAX_GRID_TRACKS {
                            break;
                        }
                        out.push(pt.clone());
                        auto_fit_mask.push(is_fit);
                    }
                    if out.len() >= MAX_GRID_TRACKS {
                        break;
                    }
                }
            }
            other => {
                if out.len() < MAX_GRID_TRACKS {
                    out.push(other.clone());
                    auto_fit_mask.push(false);
                }
            }
        }
    }
    (out, auto_fit_mask)
}

/// Computes which track indices are collapsed empty `auto-fit` tracks after item placement.
pub(super) fn compute_collapsed_auto_fit_mask(
    track_count: usize,
    auto_fit_mask: &[bool],
    placed_items: &[PlacedItem],
    is_column_axis: bool,
) -> Vec<bool> {
    if !auto_fit_mask.iter().any(|&b| b) {
        return Vec::new();
    }
    let mut occupied = vec![false; track_count];
    for item in placed_items {
        let (start, span) = if is_column_axis {
            (item.col_start, item.col_span)
        } else {
            (item.row_start, item.row_span)
        };
        let end = (start + span).min(track_count);
        for slot in &mut occupied[start.min(track_count)..end] {
            *slot = true;
        }
    }
    (0..track_count)
        .map(|i| auto_fit_mask.get(i).copied().unwrap_or(false) && !occupied[i])
        .collect()
}

pub(super) fn resolve_tracks_with_collapsed(
    tracks: &[GridTrack],
    collapsed: &[bool],
    available_space: f32,
    gap: f32,
    intrinsic_sizes: Option<&[f32]>,
    stretch_auto: bool,
) -> Vec<f32> {
    if !collapsed.iter().any(|&c| c) {
        return resolve_tracks(tracks, available_space, gap, intrinsic_sizes, stretch_auto);
    }
    let mut active_indices = Vec::with_capacity(tracks.len());
    let mut active_tracks = Vec::with_capacity(tracks.len());
    let mut active_intrinsic = intrinsic_sizes.map(|_| Vec::with_capacity(tracks.len()));
    for (i, t) in tracks.iter().enumerate() {
        if !collapsed.get(i).copied().unwrap_or(false) {
            active_indices.push(i);
            active_tracks.push(t.clone());
            if let (Some(src), Some(dst)) = (intrinsic_sizes, active_intrinsic.as_mut()) {
                dst.push(src.get(i).copied().unwrap_or(0.0));
            }
        }
    }
    let active_sizes = resolve_tracks(
        &active_tracks,
        available_space,
        gap,
        active_intrinsic.as_deref(),
        stretch_auto,
    );
    let mut full = vec![0.0f32; tracks.len()];
    for (pos, &orig_idx) in active_indices.iter().enumerate() {
        full[orig_idx] = active_sizes[pos];
    }
    full
}

#[inline(always)]
fn snap_subpixel_grid(v: f32) -> f32 {
    (v * 64.0).round() / 64.0
}

fn resolve_tracks(
    tracks: &[GridTrack],
    available_space: f32,
    gap: f32,
    intrinsic_sizes: Option<&[f32]>,
    stretch_auto: bool,
) -> Vec<f32> {
    let count = tracks.len();
    if count == 0 {
        return Vec::new();
    }

    let is_tui = strata_primitives::target::is_tui_target();

    let total_gaps = if count > 1 {
        (count - 1) as f32 * gap
    } else {
        0.0
    };
    let has_fr = tracks.iter().any(|t| {
        matches!(
            t,
            GridTrack::Fr(_) | GridTrack::MinMax(_, GridTrackBreadth::Fr(_))
        )
    });
    let should_stretch_auto = stretch_auto && !has_fr;

    let mut resolved = vec![0.0f32; count];
    let mut total_fixed = 0.0;
    let mut total_fr = 0.0;

    for (i, track) in tracks.iter().enumerate() {
        let intrinsic = intrinsic_sizes
            .and_then(|s| s.get(i).copied())
            .unwrap_or(0.0)
            .max(0.0);
        match track {
            GridTrack::Px(px) => {
                let val = if is_tui {
                    px.round()
                } else {
                    snap_subpixel_grid(*px)
                };
                resolved[i] = val;
                total_fixed += val;
            }
            GridTrack::Percent(pct) => {
                let px = available_space * (*pct / 100.0);
                let val = if is_tui {
                    px.round()
                } else {
                    snap_subpixel_grid(px)
                };
                resolved[i] = val;
                total_fixed += val;
            }
            GridTrack::Fr(fr) => {
                total_fr += *fr;
            }
            GridTrack::Auto | GridTrack::Subgrid | GridTrack::AutoRepeat(_, _) => {
                let val = if is_tui {
                    intrinsic.round()
                } else {
                    snap_subpixel_grid(intrinsic)
                };
                resolved[i] = val;
                total_fixed += val;
                if should_stretch_auto {
                    total_fr += 1.0;
                }
            }
            GridTrack::MinContent | GridTrack::MaxContent => {
                let val = if is_tui {
                    intrinsic.round()
                } else {
                    snap_subpixel_grid(intrinsic)
                };
                resolved[i] = val;
                total_fixed += val;
            }
            GridTrack::MinMax(min_b, max_b) => {
                let min_px = match *min_b {
                    GridTrackBreadth::Px(px) => px,
                    GridTrackBreadth::Percent(pct) => available_space * (pct / 100.0),
                    _ => 0.0,
                };
                let min_px = if is_tui {
                    min_px.round()
                } else {
                    snap_subpixel_grid(min_px)
                };
                match *max_b {
                    GridTrackBreadth::Fr(fr) => {
                        resolved[i] = min_px;
                        total_fixed += min_px;
                        total_fr += fr;
                    }
                    GridTrackBreadth::Px(px) => {
                        let sz = px.max(min_px);
                        let val = if is_tui {
                            sz.round()
                        } else {
                            snap_subpixel_grid(sz)
                        };
                        resolved[i] = val;
                        total_fixed += val;
                    }
                    GridTrackBreadth::Percent(pct) => {
                        let sz = (available_space * (pct / 100.0)).max(min_px);
                        let val = if is_tui {
                            sz.round()
                        } else {
                            snap_subpixel_grid(sz)
                        };
                        resolved[i] = val;
                        total_fixed += val;
                    }
                    GridTrackBreadth::Auto => {
                        let sz = intrinsic.max(min_px);
                        let val = if is_tui {
                            sz.round()
                        } else {
                            snap_subpixel_grid(sz)
                        };
                        resolved[i] = val;
                        total_fixed += val;
                        if should_stretch_auto {
                            total_fr += 1.0;
                        }
                    }
                    GridTrackBreadth::MaxContent | GridTrackBreadth::MinContent => {
                        let sz = intrinsic.max(min_px);
                        let val = if is_tui {
                            sz.round()
                        } else {
                            snap_subpixel_grid(sz)
                        };
                        resolved[i] = val;
                        total_fixed += val;
                    }
                }
            }
        }
    }

    let remaining_space = (available_space - total_fixed - total_gaps).max(0.0);
    if total_fr > 0.0 {
        let fr_indices: Vec<usize> = tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| match t {
                GridTrack::Fr(_) => Some(i),
                GridTrack::Auto | GridTrack::Subgrid if should_stretch_auto => Some(i),
                GridTrack::MinMax(_, GridTrackBreadth::Fr(_)) => Some(i),
                GridTrack::MinMax(_, GridTrackBreadth::Auto) if should_stretch_auto => Some(i),
                _ => None,
            })
            .collect();

        if is_tui {
            let factors: Vec<f32> = fr_indices
                .iter()
                .map(|&i| match &tracks[i] {
                    GridTrack::Fr(fr) | GridTrack::MinMax(_, GridTrackBreadth::Fr(fr)) => *fr,
                    _ => 1.0,
                })
                .collect();
            let total_avail = remaining_space.round().max(0.0) as u16;
            let quants = strata_primitives::quantization::largest_remainder_quantization(
                &factors,
                total_avail,
            );
            for (idx, &i) in fr_indices.iter().enumerate() {
                resolved[i] += quants[idx] as f32;
            }
        } else {
            let mut allocated = 0.0f32;
            let fr_count = fr_indices.len();
            for (idx, &i) in fr_indices.iter().enumerate() {
                let factor = match &tracks[i] {
                    GridTrack::Fr(fr) => *fr,
                    GridTrack::Auto
                    | GridTrack::MinContent
                    | GridTrack::MaxContent
                    | GridTrack::Subgrid => 1.0,
                    GridTrack::MinMax(_, max_b) => match *max_b {
                        GridTrackBreadth::Fr(fr) => fr,
                        _ => 1.0,
                    },
                    _ => continue,
                };
                if idx == fr_count - 1 {
                    // Chromium FindFrSize residue absorption: guarantee exact space conservation on final flex track
                    resolved[i] += (remaining_space - allocated).max(0.0);
                } else {
                    let size = ((factor / total_fr) * remaining_space * 64.0).round() / 64.0;
                    resolved[i] += size;
                    allocated += size;
                }
            }
        }
    }

    resolved
}

pub(super) fn calculate_offset_with_collapsed(
    sizes: &[f32],
    collapsed: &[bool],
    index: usize,
    gap: f32,
) -> f32 {
    let mut offset = 0.0;
    for (i, &size) in sizes[..index.min(sizes.len())].iter().enumerate() {
        if !collapsed.get(i).copied().unwrap_or(false) {
            offset += size + gap;
        }
    }
    offset
}

pub(super) fn calculate_span_size_with_collapsed(
    sizes: &[f32],
    collapsed: &[bool],
    start: usize,
    span: usize,
    gap: f32,
) -> f32 {
    let mut total = 0.0;
    let mut active = 0usize;
    let end = (start + span).min(sizes.len());
    for (i, &size) in sizes[start.min(sizes.len())..end].iter().enumerate() {
        if !collapsed.get(start + i).copied().unwrap_or(false) {
            total += size;
            active += 1;
        }
    }
    if active > 1 {
        total += (active - 1) as f32 * gap;
    }
    total
}
