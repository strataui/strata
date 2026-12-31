//! Flex line wrapping and W3C Flexbox §9.7 flexible length resolution.

use super::{compute_line_cross_and_baseline, FlexItemMeta, FlexLine};
use crate::box_model::{
    clamp_dimension, resolve_dimension, resolve_dimension_with_node, resolve_max_dimension,
    resolve_max_dimension_with_node,
};
use crate::tree::LayoutNode;
use strata_style::types::{Dimension, FlexWrap, Overflow};

#[allow(clippy::too_many_arguments)]
pub(super) fn build_flex_lines(
    item_metas: Vec<FlexItemMeta>,
    container: &LayoutNode,
    inner_width: f32,
    inner_height: Option<f32>,
    container_main: f32,
    main_gap: f32,
    is_row: bool,
) -> Vec<FlexLine> {
    let is_wrap = matches!(
        container.style.flex_wrap,
        FlexWrap::Wrap | FlexWrap::WrapReverse
    );
    let mut lines: Vec<FlexLine> = Vec::new();

    if !item_metas.is_empty() {
        if !is_wrap || container_main <= 0.0 {
            // Single line (nowrap)
            let (cross_size, max_baseline) = compute_line_cross_and_baseline(
                &item_metas,
                container.style.align_items,
                is_row,
                false,
            );
            let cross_size = if is_row {
                if let Some(h) = inner_height {
                    h
                } else {
                    cross_size
                }
            } else {
                inner_width
            };
            lines.push(FlexLine {
                items: item_metas,
                cross_size,
                max_baseline_ascent: max_baseline,
            });
        } else {
            // Multi-line wrapping
            let mut current_line_items = Vec::new();
            let mut current_line_main = 0.0;

            for it in item_metas {
                let item_len = it.hypothetical_main + it.margin_main_start + it.margin_main_end;
                let needed = if current_line_items.is_empty() {
                    item_len
                } else {
                    current_line_main + main_gap + item_len
                };

                if !current_line_items.is_empty() && needed > container_main {
                    let (cross, max_baseline) = compute_line_cross_and_baseline(
                        &current_line_items,
                        container.style.align_items,
                        is_row,
                        false,
                    );
                    lines.push(FlexLine {
                        items: current_line_items,
                        cross_size: cross,
                        max_baseline_ascent: max_baseline,
                    });
                    current_line_items = vec![it];
                    current_line_main = item_len;
                } else {
                    current_line_main = needed;
                    current_line_items.push(it);
                }
            }

            if !current_line_items.is_empty() {
                let (cross, max_baseline) = compute_line_cross_and_baseline(
                    &current_line_items,
                    container.style.align_items,
                    is_row,
                    false,
                );
                lines.push(FlexLine {
                    items: current_line_items,
                    cross_size: cross,
                    max_baseline_ascent: max_baseline,
                });
            }
        }
    }
    lines
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_flexible_lengths(
    lines: &mut [FlexLine],
    container: &LayoutNode,
    available_width: f32,
    available_height: f32,
    inner_width: f32,
    inner_height: Option<f32>,
    container_main: f32,
    target_avail_h: f32,
    main_gap: f32,
    is_row: bool,
    is_main_definite: bool,
    padding: strata_style::types::EdgeInsets<f32>,
    border: strata_style::types::EdgeInsets<f32>,
) {
    for line in lines.iter_mut() {
        let count = line.items.len();
        if count == 0 {
            continue;
        }

        let total_gaps = if count > 1 {
            (count - 1) as f32 * main_gap
        } else {
            0.0
        };
        let sum_hypothetical: f32 = line
            .items
            .iter()
            .map(|it| it.hypothetical_main + it.margin_main_start + it.margin_main_end)
            .sum();

        let min_container_main = if is_row {
            resolve_dimension_with_node(container.style.min_width, available_width, container)
        } else {
            resolve_dimension_with_node(container.style.min_height, available_height, container)
        };
        let max_container_main = if is_row {
            resolve_max_dimension_with_node(container.style.max_width, available_width, container)
                .map(|w| (w - padding.left - padding.right - border.left - border.right).max(0.0))
        } else {
            resolve_max_dimension(container.style.max_height, available_height)
                .map(|h| (h - padding.top - padding.bottom - border.top - border.bottom).max(0.0))
        };

        let item_min_max = |ch: &LayoutNode, hyp_main: f32, is_scroll_main: bool| -> (f32, f32) {
            let min_main = if is_row {
                if is_scroll_main {
                    let explicit_min =
                        resolve_dimension(ch.style.min_width, inner_width).unwrap_or(0.0);
                    hyp_main.max(explicit_min)
                } else if ch.style.min_width == Dimension::Auto {
                    let ch_has_content =
                        !ch.children.is_empty() || ch.text.is_some() || !ch.inline_items.is_empty();
                    let content_size = if ch.style.overflow_x == Overflow::Visible && ch_has_content
                    {
                        crate::intrinsic::compute_min_max_sizes(ch, Some(inner_width)).min_content
                    } else {
                        0.0
                    };
                    // W3C CSS Flexbox §4.5: automatic minimum size = min(specified_size, content_size)
                    let specified_size =
                        resolve_dimension_with_node(ch.style.width, inner_width, ch)
                            .map(|w| match ch.style.box_sizing {
                                strata_style::types::BoxSizing::BorderBox => w,
                                strata_style::types::BoxSizing::ContentBox => {
                                    w + ch.style.padding.left
                                        + ch.style.padding.right
                                        + ch.style.border_width.left
                                        + ch.style.border_width.right
                                }
                            })
                            .unwrap_or(f32::INFINITY);
                    let mut auto_min = content_size.min(specified_size);
                    if let Some(max_w) =
                        resolve_max_dimension_with_node(ch.style.max_width, inner_width, ch)
                    {
                        auto_min = auto_min.min(max_w);
                    }
                    auto_min
                } else {
                    resolve_dimension_with_node(ch.style.min_width, inner_width, ch).unwrap_or(0.0)
                }
            } else if is_scroll_main {
                let explicit_min =
                    resolve_dimension(ch.style.min_height, target_avail_h).unwrap_or(0.0);
                hyp_main.max(explicit_min)
            } else if ch.style.min_height == Dimension::Auto {
                if ch.style.overflow_y == Overflow::Visible
                    && (!ch.children.is_empty() || ch.text.is_some() || !ch.inline_items.is_empty())
                {
                    hyp_main
                } else {
                    0.0
                }
            } else {
                resolve_dimension(ch.style.min_height, target_avail_h).unwrap_or(0.0)
            };

            let max_main = if is_row {
                resolve_max_dimension_with_node(ch.style.max_width, inner_width, ch)
                    .unwrap_or(f32::INFINITY)
            } else {
                resolve_max_dimension(ch.style.max_height, target_avail_h).unwrap_or(f32::INFINITY)
            };

            (min_main, max_main.max(min_main))
        };

        let distribute_grow = |items: &mut [FlexItemMeta],
                               target_main: f32,
                               bounds: &[(f32, f32)]| {
            let n = items.len();
            let mut frozen: Vec<bool> = items.iter().map(|it| it.flex_grow <= 0.0).collect();
            for _ in 0..=n {
                let used_frozen: f32 = items
                    .iter()
                    .zip(&frozen)
                    .filter(|(_, &f)| f)
                    .map(|(it, _)| it.resolved_main + it.margin_main_start + it.margin_main_end)
                    .sum();
                let used_unfrozen: f32 = items
                    .iter()
                    .zip(&frozen)
                    .filter(|(_, &f)| !f)
                    .map(|(it, _)| it.hypothetical_main + it.margin_main_start + it.margin_main_end)
                    .sum();
                let rem_free = target_main - total_gaps - used_frozen - used_unfrozen;
                if rem_free <= 0.001 {
                    break;
                }
                let total_grow: f32 = items
                    .iter()
                    .zip(&frozen)
                    .filter(|(_, &f)| !f)
                    .map(|(it, _)| it.flex_grow)
                    .sum();
                if total_grow <= 0.0 {
                    break;
                }
                if strata_primitives::target::is_tui_target() {
                    let grow_shares: Vec<f32> = items
                        .iter()
                        .zip(&frozen)
                        .map(|(it, &f)| if f { 0.0 } else { it.flex_grow })
                        .collect();
                    let free_cells = rem_free.round().max(0.0) as u16;
                    let quants = strata_primitives::quantization::largest_remainder_quantization(
                        &grow_shares,
                        free_cells,
                    );
                    for (it, &q) in items.iter_mut().zip(&quants) {
                        if it.flex_grow > 0.0 {
                            it.resolved_main = it.hypothetical_main.round() + q as f32;
                        }
                    }
                    break;
                }
                let mut hit_max = false;
                for i in 0..n {
                    if frozen[i] {
                        continue;
                    }
                    let delta = (items[i].flex_grow / total_grow) * rem_free;
                    let cand = items[i].hypothetical_main + delta;
                    let max_m = bounds[i].1;
                    if cand > max_m + 0.001 && items[i].hypothetical_main <= max_m + 0.001 {
                        items[i].resolved_main = max_m;
                        frozen[i] = true;
                        hit_max = true;
                    }
                }
                if !hit_max {
                    for i in 0..n {
                        if !frozen[i] {
                            let delta = (items[i].flex_grow / total_grow) * rem_free;
                            items[i].resolved_main = items[i].hypothetical_main + delta;
                        }
                    }
                    break;
                }
            }
        };

        let is_scroll_main = if is_row {
            matches!(
                container.style.overflow_x,
                Overflow::Auto | Overflow::Scroll
            )
        } else {
            matches!(
                container.style.overflow_y,
                Overflow::Auto | Overflow::Scroll
            )
        };
        let bounds: Vec<(f32, f32)> = line
            .items
            .iter()
            .map(|it| {
                item_min_max(
                    &container.children[it.index],
                    it.hypothetical_main,
                    is_scroll_main,
                )
            })
            .collect();

        let distribute_shrink = |items: &mut [FlexItemMeta],
                                 target_main: f32,
                                 bounds: &[(f32, f32)]| {
            // W3C CSS Flexbox §9.7 iterative contraction via flex-shrink
            let n = items.len();
            let mut frozen: Vec<bool> = items
                .iter()
                .map(|it| it.flex_shrink <= 0.0 || it.hypothetical_main <= 0.0)
                .collect();

            for _ in 0..=n {
                let used_frozen: f32 = items
                    .iter()
                    .zip(&frozen)
                    .filter(|(_, &f)| f)
                    .map(|(it, _)| it.resolved_main + it.margin_main_start + it.margin_main_end)
                    .sum();
                let used_unfrozen: f32 = items
                    .iter()
                    .zip(&frozen)
                    .filter(|(_, &f)| !f)
                    .map(|(it, _)| it.hypothetical_main + it.margin_main_start + it.margin_main_end)
                    .sum();
                let rem_free = target_main - total_gaps - used_frozen - used_unfrozen;
                if rem_free >= -0.001 {
                    break;
                }
                let total_scaled_shrink: f32 = items
                    .iter()
                    .zip(&frozen)
                    .filter(|(_, &f)| !f)
                    .map(|(it, _)| it.flex_shrink * it.hypothetical_main)
                    .sum();
                if total_scaled_shrink <= 0.0 {
                    break;
                }
                let abs_free = -rem_free;
                let mut clamped_any = false;
                for i in 0..n {
                    if frozen[i] {
                        continue;
                    }
                    let scaled = items[i].flex_shrink * items[i].hypothetical_main;
                    let reduction = (scaled / total_scaled_shrink) * abs_free;
                    let cand = items[i].hypothetical_main - reduction;
                    let min_main = bounds[i].0;
                    if cand < min_main - 0.001 {
                        items[i].resolved_main = min_main;
                        frozen[i] = true;
                        clamped_any = true;
                    }
                }
                if !clamped_any {
                    for i in 0..n {
                        if !frozen[i] {
                            let scaled = items[i].flex_shrink * items[i].hypothetical_main;
                            let reduction = (scaled / total_scaled_shrink) * abs_free;
                            items[i].resolved_main =
                                (items[i].hypothetical_main - reduction).max(bounds[i].0);
                        }
                    }
                    break;
                }
            }
        };

        if is_main_definite {
            let free_space = container_main - sum_hypothetical - total_gaps;

            if free_space > 0.0 {
                distribute_grow(&mut line.items, container_main, &bounds);
            } else if free_space < 0.0 {
                distribute_shrink(&mut line.items, container_main, &bounds);
            }
        } else {
            let mut grew = false;
            if let Some(min_main) = min_container_main {
                let free_space = min_main - sum_hypothetical - total_gaps;
                if free_space > 0.0 {
                    distribute_grow(&mut line.items, min_main, &bounds);
                    grew = true;
                }
            }
            if !grew && !is_scroll_main {
                if let Some(max_main) = max_container_main {
                    if sum_hypothetical + total_gaps > max_main + 0.001 {
                        distribute_shrink(&mut line.items, max_main, &bounds);
                    }
                }
            }
        }

        // Apply the item's resolved min/max constraints to the final flexed
        // size, not only to the hypothetical size. A `flex: 1` item with
        // `max-width` (for example `flex-1 max-w-md`) must stop growing at the
        // max size; the leftover free space stays available for alignment.
        for it in &mut line.items {
            let child = &container.children[it.index];
            if is_row {
                it.resolved_main = clamp_dimension(
                    it.resolved_main,
                    child.style.min_width,
                    child.style.max_width,
                    inner_width,
                );
                it.resolved_cross = clamp_dimension(
                    it.resolved_cross,
                    child.style.min_height,
                    child.style.max_height,
                    inner_height.unwrap_or(available_height),
                );
            } else {
                it.resolved_main = clamp_dimension(
                    it.resolved_main,
                    child.style.min_height,
                    child.style.max_height,
                    inner_height.unwrap_or(available_height),
                );
                it.resolved_cross = clamp_dimension(
                    it.resolved_cross,
                    child.style.min_width,
                    child.style.max_width,
                    inner_width,
                );
            }
        }
    }
}
