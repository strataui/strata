//! Main/cross axis flex item alignment, auto-margin distribution, and final placement.

use super::FlexLine;
use crate::box_model::clamp_dimension;
use crate::geometry::{LayoutGeometry, Rect};
use crate::tree::LayoutNode;
use strata_style::types::{AlignItems, AlignSelf, Dimension, JustifyContent};

#[allow(clippy::too_many_arguments)]
pub(super) fn position_flex_lines(
    lines: Vec<FlexLine>,
    container: &mut LayoutNode,
    available_height: f32,
    inner_width: f32,
    inner_height: Option<f32>,
    container_main: f32,
    main_gap: f32,
    cross_gap: f32,
    is_row: bool,
    is_reverse: bool,
    is_main_definite: bool,
    guard: crate::tree::LayoutDepthGuard,
) {
    // 6. Positioning flex items across lines
    let mut current_line_cross = if is_row {
        container.geometry.content_box.y
    } else {
        container.geometry.content_box.x
    };

    for line in lines {
        let count = line.items.len();
        if count == 0 {
            continue;
        }

        let mut line_items = line.items;
        let total_item_main: f32 = line_items
            .iter()
            .map(|it| it.resolved_main + it.margin_main_start + it.margin_main_end)
            .sum();
        let total_gaps = if count > 1 {
            (count - 1) as f32 * main_gap
        } else {
            0.0
        };
        let remaining_main = if is_main_definite {
            (container_main - total_item_main - total_gaps).max(0.0)
        } else {
            0.0
        };

        // Section 8.1: Distribute remaining positive free space to auto margins on main axis
        let num_auto_main: usize = line_items
            .iter()
            .map(|it| (it.auto_margin_main_start as usize) + (it.auto_margin_main_end as usize))
            .sum();

        let (effective_remaining_main, auto_margin_px) =
            if num_auto_main > 0 && remaining_main > 0.0 {
                (0.0, remaining_main / num_auto_main as f32)
            } else {
                (remaining_main, 0.0)
            };

        if num_auto_main > 0 {
            for it in &mut line_items {
                if it.auto_margin_main_start {
                    it.margin_main_start = auto_margin_px;
                }
                if it.auto_margin_main_end {
                    it.margin_main_end = auto_margin_px;
                }
            }
        }

        // Main axis alignment distribution
        let (start_offset, step_between) = match container.style.justify_content {
            JustifyContent::FlexStart => (0.0, main_gap),
            JustifyContent::FlexEnd => (effective_remaining_main, main_gap),
            JustifyContent::Center => (effective_remaining_main / 2.0, main_gap),
            JustifyContent::SpaceBetween => {
                if count > 1 {
                    (
                        0.0,
                        main_gap + (effective_remaining_main / (count - 1) as f32),
                    )
                } else {
                    (0.0, main_gap)
                }
            }
            JustifyContent::SpaceAround => {
                let item_space = effective_remaining_main / count as f32;
                (item_space / 2.0, main_gap + item_space)
            }
            JustifyContent::SpaceEvenly => {
                let item_space = effective_remaining_main / (count + 1) as f32;
                (item_space, main_gap + item_space)
            }
        };

        let mut current_main = if is_row {
            container.geometry.content_box.x + start_offset
        } else {
            container.geometry.content_box.y + start_offset
        };

        let mut ordered_items = line_items;
        if is_reverse {
            ordered_items.reverse();
        }

        for mut it in ordered_items {
            let child = &mut container.children[it.index];

            // Cross-axis auto margins and alignment per Section 8.1 and Section 9.5
            let has_cross_auto = it.auto_margin_cross_start || it.auto_margin_cross_end;
            let (cross_offset, final_cross_size, actual_m_cross_start) = if has_cross_auto {
                let remaining_cross = (line.cross_size
                    - it.resolved_cross
                    - (if it.auto_margin_cross_start {
                        0.0
                    } else {
                        it.margin_cross_start
                    })
                    - (if it.auto_margin_cross_end {
                        0.0
                    } else {
                        it.margin_cross_end
                    }))
                .max(0.0);
                let (m_start, m_end) = if it.auto_margin_cross_start && it.auto_margin_cross_end {
                    (remaining_cross / 2.0, remaining_cross / 2.0)
                } else if it.auto_margin_cross_start {
                    (remaining_cross, it.margin_cross_end)
                } else {
                    (it.margin_cross_start, remaining_cross)
                };
                it.margin_cross_start = m_start;
                it.margin_cross_end = m_end;
                (0.0, it.resolved_cross, m_start)
            } else {
                let effective_align = match it.align_self {
                    AlignSelf::Auto => container.style.align_items,
                    AlignSelf::Stretch => AlignItems::Stretch,
                    AlignSelf::FlexStart => AlignItems::FlexStart,
                    AlignSelf::FlexEnd => AlignItems::FlexEnd,
                    AlignSelf::Center => AlignItems::Center,
                    AlignSelf::Baseline => AlignItems::Baseline,
                };

                let mut size = it.resolved_cross;
                let offset = match effective_align {
                    AlignItems::FlexStart => 0.0,
                    AlignItems::FlexEnd => {
                        line.cross_size - (size + it.margin_cross_start + it.margin_cross_end)
                    }
                    AlignItems::Center => {
                        (line.cross_size - (size + it.margin_cross_start + it.margin_cross_end))
                            / 2.0
                    }
                    AlignItems::Stretch => {
                        let text_leaf_align_stretch = !is_row
                            && child.text.is_some()
                            && matches!(
                                child.style.text_align,
                                strata_style::types::TextAlign::Center
                                    | strata_style::types::TextAlign::Right
                                    | strata_style::types::TextAlign::Justify
                            );
                        let has_auto_cross = if is_row {
                            child.style.height == Dimension::Auto
                                || matches!(child.style.height, Dimension::Percent(_))
                        } else {
                            child.style.width == Dimension::Auto
                                || matches!(child.style.width, Dimension::Percent(_))
                                || text_leaf_align_stretch
                        };
                        if has_auto_cross {
                            let stretched =
                                (line.cross_size - it.margin_cross_start - it.margin_cross_end)
                                    .max(0.0);
                            size = if is_row {
                                clamp_dimension(
                                    stretched,
                                    child.style.min_height,
                                    child.style.max_height,
                                    inner_height.unwrap_or(available_height),
                                )
                            } else {
                                clamp_dimension(
                                    stretched,
                                    child.style.min_width,
                                    child.style.max_width,
                                    inner_width,
                                )
                            };
                        }
                        0.0
                    }
                    AlignItems::Baseline => {
                        if is_row && line.max_baseline_ascent > 0.0 {
                            (line.max_baseline_ascent
                                - (it.margin_cross_start + it.baseline_offset))
                                .max(0.0)
                        } else {
                            0.0
                        }
                    }
                };
                (offset, size, it.margin_cross_start)
            };

            let (item_x, item_y, item_w, item_h) = if is_row {
                (
                    current_main + it.margin_main_start,
                    current_line_cross + actual_m_cross_start + cross_offset,
                    it.resolved_main,
                    final_cross_size,
                )
            } else {
                (
                    current_line_cross + actual_m_cross_start + cross_offset,
                    current_main + it.margin_main_start,
                    final_cross_size,
                    it.resolved_main,
                )
            };

            let mut child_margin = child.style.margin;
            if is_row {
                child_margin.left = it.margin_main_start;
                child_margin.right = it.margin_main_end;
                child_margin.top = it.margin_cross_start;
                child_margin.bottom = it.margin_cross_end;
            } else {
                child_margin.top = it.margin_main_start;
                child_margin.bottom = it.margin_main_end;
                child_margin.left = it.margin_cross_start;
                child_margin.right = it.margin_cross_end;
            }

            let old_x = child.geometry.border_box.x;
            let old_y = child.geometry.border_box.y;
            let old_w = child.geometry.border_box.width;
            let old_h = child.geometry.border_box.height;

            let child_eff_pad = child.style.effective_padding_with_scrollbar_gutter();
            let desired_content_w = (item_w
                - child_eff_pad.left
                - child_eff_pad.right
                - child.style.border_width.left
                - child.style.border_width.right)
                .max(0.0);
            let desired_content_h = (item_h
                - child_eff_pad.top
                - child_eff_pad.bottom
                - child.style.border_width.top
                - child.style.border_width.bottom)
                .max(0.0);
            // A previous pass may have formatted the descendants for a
            // different content size while the border box already matches the
            // final placement size. Trusting the border box alone would leave
            // children laid out at their max-content width after a cross-axis
            // stretch. Re-run child layout whenever the content size changed,
            // regardless of `flex-shrink`.
            let children_current = child.children_layout_clean
                && child.last_child_layout_content.map_or(
                    child.children.is_empty()
                        && child.inline_items.is_empty()
                        && child.text.is_none(),
                    |(w, h)| {
                        (w - desired_content_w).abs() < 0.05 && (h - desired_content_h).abs() < 0.05
                    },
                );

            if children_current
                && old_w > 0.0
                && (item_w - old_w).abs() < 0.05
                && (item_h - old_h).abs() < 0.05
            {
                let saved_scroll_bounds = child.geometry.scroll_bounds;
                let saved_has_scroll = child.geometry.has_scroll;
                let saved_scroll_offset = child.geometry.scroll_offset;
                let mut new_geom = LayoutGeometry::from_border_box(
                    Rect::new(item_x, item_y, item_w, item_h),
                    child_eff_pad,
                    child.style.border_width,
                    child_margin,
                );
                new_geom.snap_to_pixel();
                let dx = new_geom.border_box.x - old_x;
                let dy = new_geom.border_box.y - old_y;
                if dx.abs() > 0.001 || dy.abs() > 0.001 {
                    child.translate(dx, dy);
                }
                child.geometry = new_geom;
                child.applied_relative_offset = (0.0, 0.0);
                child.geometry.scroll_bounds = saved_scroll_bounds;
                child.geometry.has_scroll = saved_has_scroll;
                child.geometry.scroll_offset = saved_scroll_offset;
                child.last_child_layout_content = Some((desired_content_w, desired_content_h));
            } else {
                child.geometry = LayoutGeometry::from_border_box(
                    Rect::new(item_x, item_y, item_w, item_h),
                    child_eff_pad,
                    child.style.border_width,
                    child_margin,
                );
                child.applied_relative_offset = (0.0, 0.0);
                child.geometry.snap_to_pixel();
                if !child.children.is_empty() {
                    if let Some(cg) = guard.enter() {
                        child.layout_children_guarded(cg);
                    }
                } else if !child.inline_items.is_empty() || child.text.is_some() {
                    let content_w = child.geometry.content_box.width;
                    let content_h = child.geometry.content_box.height;
                    if let Some(cg) = guard.enter() {
                        crate::box_model::solve_block_children_with_exclusions_guarded(
                            child, content_w, content_h, None, 0.0, cg,
                        );
                    }
                    child.subtree_hit_flags &= !crate::tree::SUBTREE_META_VALID;
                    child.update_scroll_metrics();
                    child.last_child_layout_content = Some((content_w, content_h));
                    child.children_layout_clean = true;
                } else {
                    child.subtree_hit_flags &= !crate::tree::SUBTREE_META_VALID;
                    child.update_scroll_metrics();
                    child.last_child_layout_content = Some((desired_content_w, desired_content_h));
                    child.children_layout_clean = true;
                }
            }

            current_main +=
                it.margin_main_start + it.resolved_main + it.margin_main_end + step_between;
        }

        current_line_cross += line.cross_size + cross_gap;
    }

}
