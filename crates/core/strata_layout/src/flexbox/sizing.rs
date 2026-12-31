//! Flex container outer width resolution and Pass-1 hypothetical item measurement.

use super::{compute_first_baseline, FlexItemMeta};
use crate::box_model::{
    clamp_dimension, clamp_dimension_with_node, resolve_dimension, resolve_dimension_with_node,
};
use crate::tree::LayoutNode;
use strata_style::types::{AlignItems, AlignSelf, Dimension, Overflow, Position};

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_container_width(
    container: &mut LayoutNode,
    available_width: f32,
    is_row: bool,
    padding: strata_style::types::EdgeInsets<f32>,
    border: strata_style::types::EdgeInsets<f32>,
    margin: strata_style::types::EdgeInsets<f32>,
) -> f32 {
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
                // Only inline-level flex containers shrink-to-fit. A block-level
                // flex container with `width: auto` fills its containing block
                // regardless of its own `flex-shrink`, which describes how the
                // container behaves as an item of its parent, not how it sizes
                // its content.
                let is_inline_or_shrink = container.style.display
                    == strata_style::types::Display::InlineFlex
                    || container.style.display == strata_style::types::Display::Inline;
                if is_inline_or_shrink {
                    let mut sum_children = 0.0f32;
                    for child in &mut container.children {
                        if child.style.position == Position::Absolute
                            || child.style.position == Position::Fixed
                        {
                            continue;
                        }
                        let cw =
                            resolve_dimension_with_node(child.style.width, available_width, child)
                                .unwrap_or_else(|| {
                                    if child.geometry.border_box.width > 0.0 {
                                        child.geometry.border_box.width
                                    } else {
                                        let min_max = crate::intrinsic::compute_min_max_sizes(
                                            child,
                                            Some(available_width),
                                        );
                                        min_max.max_content.min(available_width)
                                    }
                                });
                        let mw = child.style.margin.left + child.style.margin.right;
                        if is_row {
                            sum_children += cw + mw;
                        } else {
                            sum_children = sum_children.max(cw + mw);
                        }
                    }
                    let in_flow_count = container
                        .children
                        .iter()
                        .filter(|c| {
                            c.style.position != Position::Absolute
                                && c.style.position != Position::Fixed
                        })
                        .count();
                    let gap_val = if is_row {
                        container.style.gap_col.max(container.style.gap)
                    } else {
                        container.style.gap_row.max(container.style.gap)
                    };
                    let gaps = if is_row && in_flow_count > 1 {
                        (in_flow_count - 1) as f32 * gap_val
                    } else {
                        0.0
                    };
                    let fit_w = (sum_children
                        + gaps
                        + padding.left
                        + padding.right
                        + border.left
                        + border.right)
                        .min(available_width);
                    clamp_dimension(
                        fit_w,
                        container.style.min_width,
                        container.style.max_width,
                        available_width,
                    )
                } else {
                    let auto_w = (available_width - margin.left - margin.right).max(0.0);
                    clamp_dimension(
                        auto_w,
                        container.style.min_width,
                        container.style.max_width,
                        available_width,
                    )
                }
            }
        };
    resolved_width
}

#[allow(clippy::too_many_arguments)]
pub(super) fn measure_flex_items(
    container: &mut LayoutNode,
    available_height: f32,
    inner_width: f32,
    inner_height: Option<f32>,
    container_main: f32,
    target_avail_h: f32,
    is_row: bool,
    guard: crate::tree::LayoutDepthGuard,
) -> Vec<FlexItemMeta> {
    let mut item_metas = Vec::new();
    for (idx, child) in container.children.iter_mut().enumerate() {
        if child.style.position == Position::Absolute || child.style.position == Position::Fixed {
            continue;
        }

        let effective_align = match child.style.align_self {
            AlignSelf::Auto => container.style.align_items,
            AlignSelf::Stretch => AlignItems::Stretch,
            AlignSelf::FlexStart => AlignItems::FlexStart,
            AlignSelf::FlexEnd => AlignItems::FlexEnd,
            AlignSelf::Center => AlignItems::Center,
            AlignSelf::Baseline => AlignItems::Baseline,
        };

        let item_w_opt = resolve_dimension_with_node(child.style.width, inner_width, child)
            .or_else(|| {
                if is_row && child.style.flex_basis != Dimension::Auto {
                    let basis =
                        resolve_dimension_with_node(child.style.flex_basis, inner_width, child)?;
                    if basis > 0.0 {
                        Some(basis)
                    } else {
                        // When flex-basis is 0 (e.g. flex: 1), the item will receive distributed space.
                        // For measuring its cross size, give it the available inner_width so text doesn't wrap to 0px.
                        None
                    }
                } else if is_row || effective_align != AlignItems::Stretch {
                    let min_max = crate::intrinsic::compute_min_max_sizes(child, Some(inner_width));
                    let avail_child_w =
                        (inner_width - child.style.margin.left - child.style.margin.right).max(0.0);
                    Some(min_max.max_content.min(avail_child_w))
                } else {
                    None
                }
            });

        // `text-overflow` is not inherited, but in flex layout the text is an
        // anonymous item of the flex container. Apply the container's clipping
        // and ellipsis mode to the text item so its glyph runs can be truncated
        // even though the class/style lives on the container.
        if child.text.is_some()
            && container.style.text_overflow == strata_style::types::TextOverflow::Ellipsis
            && container.style.overflow_x != Overflow::Visible
        {
            let mut mutated = false;
            if child.style.text_overflow != strata_style::types::TextOverflow::Ellipsis {
                child.style.text_overflow = strata_style::types::TextOverflow::Ellipsis;
                mutated = true;
            }
            if child.style.overflow_x != Overflow::Hidden {
                child.style.overflow_x = Overflow::Hidden;
                mutated = true;
            }
            if child.style.overflow_y != Overflow::Hidden {
                child.style.overflow_y = Overflow::Hidden;
                mutated = true;
            }
            if container.style.white_space == strata_style::types::WhiteSpace::NoWrap
                && child.style.white_space != strata_style::types::WhiteSpace::NoWrap
            {
                child.style.white_space = strata_style::types::WhiteSpace::NoWrap;
                mutated = true;
            }
            if mutated {
                child.invalidate_self_caches();
            }
        }

        let cg = guard.enter().unwrap_or(guard);
        let clamped_item_w = item_w_opt.map(|w| {
            clamp_dimension_with_node(
                w,
                child.style.min_width,
                child.style.max_width,
                inner_width,
                child,
            )
        });
        let resolved_item_h = resolve_dimension(child.style.height, target_avail_h).map(|h| {
            clamp_dimension(
                h,
                child.style.min_height,
                child.style.max_height,
                target_avail_h,
            )
        });
        // A grow item with a definite size gets re-laid out at its final size in Pass 2 anyway;
        // skipping the speculative Pass 1 layout avoids O(2^depth) nested re-layout.
        let skip_pass1 = effective_align != AlignItems::Baseline
            && child.style.flex_grow > 0.0
            && (is_row || inner_height.is_some());
        let (mut child_w, mut child_h, cached_baseline_opt) =
            match (clamped_item_w, resolved_item_h) {
                (Some(w), Some(h)) if skip_pass1 => (w, h, None),
                (Some(w), Some(h)) => {
                    let saved_w = child.style.width;
                    let saved_min_w = child.style.min_width;
                    let saved_max_w = child.style.max_width;
                    let saved_h = child.style.height;
                    let saved_min_h = child.style.min_height;
                    let saved_max_h = child.style.max_height;
                    child.style.width = Dimension::Px(w);
                    child.style.min_width = Dimension::Auto;
                    child.style.max_width = Dimension::Auto;
                    child.style.height = Dimension::Px(h);
                    child.style.min_height = Dimension::Auto;
                    child.style.max_height = Dimension::Auto;
                    let pin_hash = crate::tree::layout_style_pin_hash(&child.style);
                    let res = if let Some((_, _, bl)) = child.lookup_measure_cache(w, h, pin_hash) {
                        (w, h, Some(bl))
                    } else {
                        child.compute_layout_guarded(w, h, None, 0.0, cg);
                        let bl = compute_first_baseline(child);
                        child.store_measure_cache(0, w, h, pin_hash, w, h, bl);
                        (w, h, Some(bl))
                    };
                    child.style.width = saved_w;
                    child.style.min_width = saved_min_w;
                    child.style.max_width = saved_max_w;
                    child.style.height = saved_h;
                    child.style.min_height = saved_min_h;
                    child.style.max_height = saved_max_h;
                    res
                }
                (Some(w), None) => {
                    let saved_w = child.style.width;
                    let saved_min_w = child.style.min_width;
                    let saved_max_w = child.style.max_width;
                    child.style.width = Dimension::Px(w);
                    child.style.min_width = Dimension::Auto;
                    child.style.max_width = Dimension::Auto;
                    let pin_hash = crate::tree::layout_style_pin_hash(&child.style);
                    let res = if let Some((_, mh, bl)) =
                        child.lookup_measure_cache(w, target_avail_h, pin_hash)
                    {
                        (w, mh, Some(bl))
                    } else {
                        child.compute_layout_guarded(w, target_avail_h, None, 0.0, cg);
                        let mh = child.geometry.border_box.height;
                        let bl = compute_first_baseline(child);
                        child.store_measure_cache(0, w, target_avail_h, pin_hash, w, mh, bl);
                        (w, mh, Some(bl))
                    };
                    child.style.width = saved_w;
                    child.style.min_width = saved_min_w;
                    child.style.max_width = saved_max_w;
                    res
                }
                (None, Some(h)) => {
                    let saved_h = child.style.height;
                    let saved_min_h = child.style.min_height;
                    let saved_max_h = child.style.max_height;
                    child.style.height = Dimension::Px(h);
                    child.style.min_height = Dimension::Auto;
                    child.style.max_height = Dimension::Auto;
                    let pin_hash = crate::tree::layout_style_pin_hash(&child.style);
                    let res = if let Some((mw, _, bl)) =
                        child.lookup_measure_cache(inner_width, h, pin_hash)
                    {
                        (mw, h, Some(bl))
                    } else {
                        child.compute_layout_guarded(inner_width, h, None, 0.0, cg);
                        let mw = child.geometry.border_box.width;
                        let bl = compute_first_baseline(child);
                        child.store_measure_cache(0, inner_width, h, pin_hash, mw, h, bl);
                        (mw, h, Some(bl))
                    };
                    child.style.height = saved_h;
                    child.style.min_height = saved_min_h;
                    child.style.max_height = saved_max_h;
                    res
                }
                (None, None) => {
                    let pin_hash = crate::tree::layout_style_pin_hash(&child.style);
                    if let Some((mw, mh, bl)) =
                        child.lookup_measure_cache(inner_width, target_avail_h, pin_hash)
                    {
                        (mw, mh, Some(bl))
                    } else {
                        child.compute_layout_guarded(inner_width, target_avail_h, None, 0.0, cg);
                        let mw = child.geometry.border_box.width;
                        let mh = child.geometry.border_box.height;
                        let bl = compute_first_baseline(child);
                        child.store_measure_cache(
                            0,
                            inner_width,
                            target_avail_h,
                            pin_hash,
                            mw,
                            mh,
                            bl,
                        );
                        (mw, mh, Some(bl))
                    }
                }
            };

        if let Some(ref text_str) = child.text {
            if inner_width > 0.0 && child_w > inner_width {
                let (_, wrapped_h) = crate::text::measure_text_bounds_with_white_space_styled(
                    text_str,
                    child.style.font_size,
                    child.style.line_height,
                    Some(inner_width),
                    crate::text::is_monospace_family(child.style.font_family),
                    child.style.white_space,
                    child.style.font_family,
                    child.style.font_weight,
                    child.style.font_style,
                );
                child_w = inner_width;
                child_h = wrapped_h;
                let new_w = Dimension::Px(child_w);
                let new_h = Dimension::Px(child_h);
                if child.style.width != new_w || child.style.height != new_h {
                    child.style.width = new_w;
                    child.style.height = new_h;
                    child.invalidate_self_caches();
                }
            }
        }

        let (mut main_size, mut cross_size) = if is_row {
            (child_w, child_h)
        } else {
            (child_h, child_w)
        };

        let has_content =
            !child.children.is_empty() || child.text.is_some() || !child.inline_items.is_empty();

        let auto_min_main = if !has_content {
            0.0
        } else if is_row {
            crate::intrinsic::compute_min_max_sizes(child, Some(inner_width)).min_content
        } else {
            child_h
        };

        // If flex-basis is specified, use flex-basis for hypothetical main size.
        // Per W3C Flexbox Level 1 §9.2: If container main size is indefinite (column with height: auto),
        // percentage or 0 flex-basis falls back to content size.
        let mut has_explicit_basis = false;
        if child.style.flex_basis != Dimension::Auto && (is_row || inner_height.is_some()) {
            if let Some(basis_px) =
                resolve_dimension_with_node(child.style.flex_basis, container_main, child)
            {
                main_size = basis_px;
                has_explicit_basis = true;
            }
        }

        // Automatic minimum size per W3C Flexbox Section 4.5:
        // For a flex item with min-size: auto (the initial value) and visible overflow,
        // the minimum main size is clamped by its content size when flex-basis is auto.
        let is_auto_min = if is_row {
            child.style.min_width == Dimension::Auto && child.style.overflow_x == Overflow::Visible
        } else {
            child.style.min_height == Dimension::Auto && child.style.overflow_y == Overflow::Visible
        };
        if is_auto_min && !has_explicit_basis {
            main_size = main_size.max(auto_min_main);
        }

        // Clamp main and cross sizes
        if is_row {
            main_size = clamp_dimension(
                main_size,
                child.style.min_width,
                child.style.max_width,
                inner_width,
            );
            cross_size = clamp_dimension(
                cross_size,
                child.style.min_height,
                child.style.max_height,
                inner_height.unwrap_or(available_height),
            );
        } else {
            main_size = clamp_dimension(
                main_size,
                child.style.min_height,
                child.style.max_height,
                inner_height.unwrap_or(available_height),
            );
            cross_size = clamp_dimension(
                cross_size,
                child.style.min_width,
                child.style.max_width,
                inner_width,
            );
        }

        let (m_main_start, m_main_end, m_cross_start, m_cross_end) = if is_row {
            (
                child.style.margin.left,
                child.style.margin.right,
                child.style.margin.top,
                child.style.margin.bottom,
            )
        } else {
            (
                child.style.margin.top,
                child.style.margin.bottom,
                child.style.margin.left,
                child.style.margin.right,
            )
        };

        let (auto_m_main_start, auto_m_main_end, auto_m_cross_start, auto_m_cross_end) = if is_row {
            (
                child.style.margin_auto_left,
                child.style.margin_auto_right,
                child.style.margin_auto_top,
                child.style.margin_auto_bottom,
            )
        } else {
            (
                child.style.margin_auto_top,
                child.style.margin_auto_bottom,
                child.style.margin_auto_left,
                child.style.margin_auto_right,
            )
        };

        let baseline_offset = cached_baseline_opt.unwrap_or_else(|| compute_first_baseline(child));

        item_metas.push(FlexItemMeta {
            index: idx,
            hypothetical_main: main_size,
            hypothetical_cross: cross_size,
            resolved_main: main_size,
            resolved_cross: cross_size,
            flex_grow: child.style.flex_grow,
            flex_shrink: child.style.flex_shrink,
            align_self: child.style.align_self,
            margin_main_start: m_main_start,
            margin_main_end: m_main_end,
            margin_cross_start: m_cross_start,
            margin_cross_end: m_cross_end,
            auto_margin_main_start: auto_m_main_start,
            auto_margin_main_end: auto_m_main_end,
            auto_margin_cross_start: auto_m_cross_start,
            auto_margin_cross_end: auto_m_cross_end,
            baseline_offset,
            pass1_layout_skipped: skip_pass1 && clamped_item_w.is_some() && resolved_item_h.is_some(),
        });
    }
    item_metas
}
