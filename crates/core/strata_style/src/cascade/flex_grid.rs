//! Flexbox and CSS Grid cascade property handlers.

use crate::parser::parse_dimension;
use crate::types::{
    AlignItems, AlignSelf, ComputedStyle, Dimension, FlexDirection, FlexWrap, GridAutoFlow,
    JustifyContent,
};

use super::var::resolve_length_px;

pub(super) fn apply_flex_grid_property(style: &mut ComputedStyle, prop: &str, val: &str) -> bool {
    match prop {
        "flex-direction" => match val {
            "row" => style.flex_direction = FlexDirection::Row,
            "row-reverse" => style.flex_direction = FlexDirection::RowReverse,
            "column" => style.flex_direction = FlexDirection::Column,
            "column-reverse" => style.flex_direction = FlexDirection::ColumnReverse,
            _ => {}
        },
        "flex-wrap" => match val {
            "nowrap" => style.flex_wrap = FlexWrap::NoWrap,
            "wrap" => style.flex_wrap = FlexWrap::Wrap,
            "wrap-reverse" => style.flex_wrap = FlexWrap::WrapReverse,
            _ => {}
        },
        "justify-content" => match val {
            "flex-start" | "start" => style.justify_content = JustifyContent::FlexStart,
            "flex-end" | "end" => style.justify_content = JustifyContent::FlexEnd,
            "center" => style.justify_content = JustifyContent::Center,
            "space-between" => style.justify_content = JustifyContent::SpaceBetween,
            "space-around" => style.justify_content = JustifyContent::SpaceAround,
            "space-evenly" => style.justify_content = JustifyContent::SpaceEvenly,
            _ => {}
        },
        "align-items" => match val {
            "stretch" => style.align_items = AlignItems::Stretch,
            "flex-start" | "start" => style.align_items = AlignItems::FlexStart,
            "flex-end" | "end" => style.align_items = AlignItems::FlexEnd,
            "center" => style.align_items = AlignItems::Center,
            "baseline" => style.align_items = AlignItems::Baseline,
            _ => {}
        },
        "align-self" => match val {
            "auto" => style.align_self = AlignSelf::Auto,
            "stretch" => style.align_self = AlignSelf::Stretch,
            "flex-start" | "start" => style.align_self = AlignSelf::FlexStart,
            "flex-end" | "end" => style.align_self = AlignSelf::FlexEnd,
            "center" => style.align_self = AlignSelf::Center,
            "baseline" => style.align_self = AlignSelf::Baseline,
            _ => {}
        },
        "flex-grow" => {
            if let Ok(fg) = val.parse::<f32>() {
                style.flex_grow = fg;
            }
        }
        "flex-shrink" => {
            if let Ok(fs) = val.parse::<f32>() {
                style.flex_shrink = fs;
            }
        }
        "flex-basis" => {
            if let Some(dim) = parse_dimension(val) {
                style.flex_basis = dim;
            }
        }
        "flex" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            match parts.len() {
                1 => {
                    let single = parts[0].to_ascii_lowercase();
                    if single == "none" {
                        style.flex_grow = 0.0;
                        style.flex_shrink = 0.0;
                        style.flex_basis = Dimension::Auto;
                    } else if single == "auto" {
                        style.flex_grow = 1.0;
                        style.flex_shrink = 1.0;
                        style.flex_basis = Dimension::Auto;
                    } else if single == "initial" {
                        style.flex_grow = 0.0;
                        style.flex_shrink = 1.0;
                        style.flex_basis = Dimension::Auto;
                    } else if let Ok(num) = single.parse::<f32>() {
                        style.flex_grow = num;
                        style.flex_shrink = 1.0;
                        style.flex_basis = Dimension::Px(0.0);
                    } else if let Some(dim) = parse_dimension(&single) {
                        style.flex_basis = dim;
                    }
                }
                2 => {
                    if let (Ok(g), Ok(s)) = (parts[0].parse::<f32>(), parts[1].parse::<f32>()) {
                        style.flex_grow = g;
                        style.flex_shrink = s;
                        style.flex_basis = Dimension::Px(0.0);
                    } else if let (Ok(g), Some(dim)) =
                        (parts[0].parse::<f32>(), parse_dimension(parts[1]))
                    {
                        style.flex_grow = g;
                        style.flex_shrink = 1.0;
                        style.flex_basis = dim;
                    }
                }
                3 => {
                    if let Ok(g) = parts[0].parse::<f32>() {
                        style.flex_grow = g;
                    }
                    if let Ok(s) = parts[1].parse::<f32>() {
                        style.flex_shrink = s;
                    }
                    if parts[2].eq_ignore_ascii_case("auto") {
                        style.flex_basis = Dimension::Auto;
                    } else if let Some(dim) = parse_dimension(parts[2]) {
                        style.flex_basis = dim;
                    }
                }
                _ => {}
            }
        }
        "gap" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.gap = px;
                style.gap_row = px;
                style.gap_col = px;
            }
        }
        "row-gap" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.gap_row = px;
            }
        }
        "column-gap" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.gap_col = px;
            }
        }
        "grid-template-columns" => {
            style.grid_template_columns = crate::parser::parse_grid_tracks(val);
        }
        "grid-template-rows" => {
            style.grid_template_rows = crate::parser::parse_grid_tracks(val);
        }
        "grid-auto-flow" => {
            if let Some(flow) = GridAutoFlow::parse(val) {
                style.grid_auto_flow = flow;
            }
        }
        "grid-template-areas" => {
            style.grid_template_areas = crate::parser::parse_grid_template_areas(val);
        }
        "grid-area" => {
            apply_grid_area_shorthand(val, style);
        }
        "grid-column" => {
            apply_grid_placement_shorthand(
                val,
                &mut style.grid_column_start,
                &mut style.grid_column_end,
                &mut style.grid_column_span,
            );
        }
        "grid-column-start" => {
            apply_grid_placement_line(
                val,
                &mut style.grid_column_start,
                &mut style.grid_column_span,
            );
        }
        "grid-column-end" => {
            apply_grid_placement_end(
                val,
                &mut style.grid_column_end,
                &mut style.grid_column_span,
            );
        }
        "grid-row" => {
            apply_grid_placement_shorthand(
                val,
                &mut style.grid_row_start,
                &mut style.grid_row_end,
                &mut style.grid_row_span,
            );
        }
        "grid-row-start" => {
            apply_grid_placement_line(val, &mut style.grid_row_start, &mut style.grid_row_span);
        }
        "grid-row-end" => {
            apply_grid_placement_end(val, &mut style.grid_row_end, &mut style.grid_row_span);
        }
        _ => return false,
    }
    true
}

fn parse_grid_line(value: &str) -> Option<i32> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return None;
    }
    trimmed.parse::<i32>().ok()
}

fn parse_grid_span(value: &str) -> Option<u32> {
    let mut parts = value.split_whitespace();
    let keyword = parts.next()?;
    if !keyword.eq_ignore_ascii_case("span") {
        return None;
    }
    parts.next()?.parse::<u32>().ok()
}

fn apply_grid_placement_line(value: &str, start: &mut Option<i32>, span: &mut Option<u32>) {
    if let Some(count) = parse_grid_span(value) {
        *span = Some(count);
    } else if value.trim().eq_ignore_ascii_case("auto") {
        *start = None;
    } else if let Some(line) = parse_grid_line(value) {
        *start = Some(line);
    }
}

fn apply_grid_placement_end(value: &str, end: &mut Option<i32>, span: &mut Option<u32>) {
    if let Some(count) = parse_grid_span(value) {
        *span = Some(count);
    } else if value.trim().eq_ignore_ascii_case("auto") {
        *end = None;
    } else if let Some(line) = parse_grid_line(value) {
        *end = Some(line);
    }
}

fn apply_grid_placement_shorthand(
    value: &str,
    start: &mut Option<i32>,
    end: &mut Option<i32>,
    span: &mut Option<u32>,
) {
    let parts: Vec<&str> = value
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();

    match parts.as_slice() {
        [single] => apply_grid_placement_line(single, start, span),
        [first, second] => {
            if let Some(count) = parse_grid_span(first) {
                *span = Some(count);
                if let Some(line) = parse_grid_line(second) {
                    *end = Some(line);
                }
                return;
            }

            apply_grid_placement_line(first, start, span);

            if let Some(count) = parse_grid_span(second) {
                *span = Some(count);
            } else if let Some(line) = parse_grid_line(second) {
                *end = Some(line);
                if let Some(s) = *start {
                    if line > s {
                        *span = Some((line - s) as u32);
                    }
                }
            }
        }
        _ => {}
    }
}

fn apply_grid_area_shorthand(value: &str, style: &mut ComputedStyle) {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return;
    }

    if !trimmed.contains('/') {
        if let Some(line) = parse_grid_line(trimmed) {
            style.grid_row_start = Some(line);
        } else if let Some(span) = parse_grid_span(trimmed) {
            style.grid_row_span = Some(span);
        } else {
            style.grid_area = Some(trimmed.to_string());
        }
        return;
    }

    let parts: Vec<&str> = trimmed
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();

    if let Some(&row_start) = parts.first() {
        apply_grid_placement_line(
            row_start,
            &mut style.grid_row_start,
            &mut style.grid_row_span,
        );
    }
    if let Some(&col_start) = parts.get(1) {
        apply_grid_placement_line(
            col_start,
            &mut style.grid_column_start,
            &mut style.grid_column_span,
        );
    }
    if let Some(&row_end) = parts.get(2) {
        apply_grid_placement_end(row_end, &mut style.grid_row_end, &mut style.grid_row_span);
    }
    if let Some(&col_end) = parts.get(3) {
        apply_grid_placement_end(
            col_end,
            &mut style.grid_column_end,
            &mut style.grid_column_span,
        );
    }
}
