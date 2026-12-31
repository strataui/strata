//! Pass-2 cross-size re-measurement after main-axis flex resolution.

use super::{compute_first_baseline, compute_line_cross_and_baseline, FlexLine};
use crate::tree::LayoutNode;
use strata_style::types::Dimension;

#[allow(clippy::too_many_arguments)]
pub(super) fn recompute_line_cross_sizes(
    lines: &mut [FlexLine],
    container: &mut LayoutNode,
    inner_width: f32,
    inner_height: Option<f32>,
    target_avail_h: f32,
    is_row: bool,
    guard: crate::tree::LayoutDepthGuard,
) {
    for line in lines.iter_mut() {
        // Recompute line cross size after main sizing (CSS Flexbox Level 1 §9.4)
        let cg = guard.enter().unwrap_or(guard);
        for it in &mut line.items {
            let prev_main = if is_row {
                container.children[it.index].geometry.border_box.width
            } else {
                container.children[it.index].geometry.border_box.height
            };
            if it.pass1_layout_skipped
                || (it.resolved_main - it.hypothetical_main).abs() > 0.5
                || (is_row && (it.resolved_main - prev_main).abs() > 0.5)
            {
                let child = &mut container.children[it.index];
                if is_row {
                    let saved_w = child.style.width;
                    let saved_min_w = child.style.min_width;
                    let saved_max_w = child.style.max_width;
                    let saved_h = child.style.height;
                    child.style.width = Dimension::Px(it.resolved_main);
                    child.style.min_width = Dimension::Auto;
                    child.style.max_width = Dimension::Auto;
                    let pin_hash = crate::tree::layout_style_pin_hash(&child.style);
                    let (mut res_h, bl) = if let Some((_, mh, cached_bl)) =
                        child.lookup_measure_cache(it.resolved_main, target_avail_h, pin_hash)
                    {
                        (mh, cached_bl)
                    } else {
                        child.compute_layout_guarded(
                            it.resolved_main,
                            target_avail_h,
                            None,
                            0.0,
                            cg,
                        );
                        let mh = child.geometry.border_box.height;
                        let computed_bl = compute_first_baseline(child);
                        child.store_measure_cache(
                            1,
                            it.resolved_main,
                            target_avail_h,
                            pin_hash,
                            it.resolved_main,
                            mh,
                            computed_bl,
                        );
                        (mh, computed_bl)
                    };
                    if res_h <= 0.0 && child.children.is_empty() {
                        if let Some(ref text_str) = child.text {
                            let content_w = (it.resolved_main
                                - child.style.padding.left
                                - child.style.padding.right
                                - child.style.border_width.left
                                - child.style.border_width.right)
                                .max(0.0);
                            let (_, text_h) =
                                crate::text::measure_text_bounds_with_white_space_styled(
                                    text_str,
                                    child.style.font_size,
                                    child.style.line_height,
                                    if content_w > 0.0 {
                                        Some(content_w)
                                    } else {
                                        None
                                    },
                                    crate::text::is_monospace_family(child.style.font_family),
                                    child.style.white_space,
                                    child.style.font_family,
                                    child.style.font_weight,
                                    child.style.font_style,
                                );
                            res_h = text_h
                                + child.style.padding.top
                                + child.style.padding.bottom
                                + child.style.border_width.top
                                + child.style.border_width.bottom;
                        }
                    }
                    child.style.width = saved_w;
                    child.style.min_width = saved_min_w;
                    child.style.max_width = saved_max_w;
                    child.style.height = saved_h;
                    it.resolved_cross = res_h;
                    it.baseline_offset = bl;
                } else {
                    let saved_h = child.style.height;
                    let saved_min_h = child.style.min_height;
                    let saved_max_h = child.style.max_height;
                    child.style.height = Dimension::Px(it.resolved_main);
                    child.style.min_height = Dimension::Auto;
                    child.style.max_height = Dimension::Auto;
                    let pin_hash = crate::tree::layout_style_pin_hash(&child.style);
                    let (res_w, bl) = if let Some((mw, _, cached_bl)) =
                        child.lookup_measure_cache(inner_width, it.resolved_main, pin_hash)
                    {
                        (mw, cached_bl)
                    } else {
                        child.compute_layout_guarded(inner_width, it.resolved_main, None, 0.0, cg);
                        let mw = child.geometry.border_box.width;
                        let computed_bl = compute_first_baseline(child);
                        child.store_measure_cache(
                            1,
                            inner_width,
                            it.resolved_main,
                            pin_hash,
                            mw,
                            it.resolved_main,
                            computed_bl,
                        );
                        (mw, computed_bl)
                    };
                    child.style.height = saved_h;
                    child.style.min_height = saved_min_h;
                    child.style.max_height = saved_max_h;
                    it.resolved_cross = res_w;
                    it.baseline_offset = bl;
                }
            }
        }
        let (recomputed_cross, max_baseline) =
            compute_line_cross_and_baseline(&line.items, container.style.align_items, is_row, true);
        line.max_baseline_ascent = max_baseline;
        line.cross_size = if is_row && inner_height.is_none() {
            recomputed_cross
        } else {
            line.cross_size.max(recomputed_cross)
        };
    }

    if lines.len() == 1 {
        if is_row {
            if let Some(h) = inner_height {
                lines[0].cross_size = lines[0].cross_size.max(h);
            }
        } else {
            lines[0].cross_size = lines[0].cross_size.max(inner_width);
        }
    }
}
