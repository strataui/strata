//! Box sizing dimensions, margin, and padding cascade handlers.

use crate::parser::parse_dimension;
use crate::types::{ComputedStyle, EdgeInsets};

use super::var::resolve_length_px;

pub(super) fn apply_box_model_property(style: &mut ComputedStyle, prop: &str, val: &str) -> bool {
    match prop {
        "width" => {
            if let Some(dim) = parse_dimension(val) {
                style.width = dim;
            }
        }
        "height" => {
            if let Some(dim) = parse_dimension(val) {
                style.height = dim;
            }
        }
        "min-width" => {
            if let Some(dim) = parse_dimension(val) {
                style.min_width = dim;
            }
        }
        "max-width" => {
            if let Some(dim) = parse_dimension(val) {
                style.max_width = dim;
            }
        }
        "min-height" => {
            if let Some(dim) = parse_dimension(val) {
                style.min_height = dim;
            }
        }
        "max-height" => {
            if let Some(dim) = parse_dimension(val) {
                style.max_height = dim;
            }
        }
        "margin" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            let parse_side = |tok: &str| -> (f32, bool) {
                if tok.eq_ignore_ascii_case("auto") {
                    (0.0, true)
                } else if let Some(px) =
                    resolve_length_px(tok, style.font_size, style.root_font_size)
                {
                    (px, false)
                } else {
                    (0.0, false)
                }
            };
            match parts.len() {
                1 => {
                    let (v, a) = parse_side(parts[0]);
                    style.margin = EdgeInsets::all(v);
                    style.margin_auto_top = a;
                    style.margin_auto_right = a;
                    style.margin_auto_bottom = a;
                    style.margin_auto_left = a;
                }
                2 => {
                    let (v_tb, a_tb) = parse_side(parts[0]);
                    let (v_lr, a_lr) = parse_side(parts[1]);
                    style.margin = EdgeInsets::symmetric(v_tb, v_lr);
                    style.margin_auto_top = a_tb;
                    style.margin_auto_bottom = a_tb;
                    style.margin_auto_left = a_lr;
                    style.margin_auto_right = a_lr;
                }
                3 => {
                    let (v_t, a_t) = parse_side(parts[0]);
                    let (v_lr, a_lr) = parse_side(parts[1]);
                    let (v_b, a_b) = parse_side(parts[2]);
                    style.margin = EdgeInsets::new(v_t, v_lr, v_b, v_lr);
                    style.margin_auto_top = a_t;
                    style.margin_auto_left = a_lr;
                    style.margin_auto_right = a_lr;
                    style.margin_auto_bottom = a_b;
                }
                4 => {
                    let (v_t, a_t) = parse_side(parts[0]);
                    let (v_r, a_r) = parse_side(parts[1]);
                    let (v_b, a_b) = parse_side(parts[2]);
                    let (v_l, a_l) = parse_side(parts[3]);
                    style.margin = EdgeInsets::new(v_t, v_r, v_b, v_l);
                    style.margin_auto_top = a_t;
                    style.margin_auto_right = a_r;
                    style.margin_auto_bottom = a_b;
                    style.margin_auto_left = a_l;
                }
                _ => {}
            }
        }
        "margin-top" => {
            if val.trim() == "auto" {
                style.margin_auto_top = true;
            } else if let Some(px) =
                resolve_length_px(val, style.font_size, style.root_font_size)
            {
                style.margin.top = px;
                style.margin_auto_top = false;
            }
        }
        "margin-right" => {
            if val.trim() == "auto" {
                style.margin_auto_right = true;
            } else if let Some(px) =
                resolve_length_px(val, style.font_size, style.root_font_size)
            {
                style.margin.right = px;
                style.margin_auto_right = false;
            }
        }
        "margin-bottom" => {
            if val.trim() == "auto" {
                style.margin_auto_bottom = true;
            } else if let Some(px) =
                resolve_length_px(val, style.font_size, style.root_font_size)
            {
                style.margin.bottom = px;
                style.margin_auto_bottom = false;
            }
        }
        "margin-left" => {
            if val.trim() == "auto" {
                style.margin_auto_left = true;
            } else if let Some(px) =
                resolve_length_px(val, style.font_size, style.root_font_size)
            {
                style.margin.left = px;
                style.margin_auto_left = false;
            }
        }
        "margin-block" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            if parts.len() == 1 {
                if parts[0] == "auto" {
                    style.margin_auto_top = true;
                    style.margin_auto_bottom = true;
                } else if let Some(px) =
                    resolve_length_px(parts[0], style.font_size, style.root_font_size)
                {
                    style.margin.top = px;
                    style.margin.bottom = px;
                    style.margin_auto_top = false;
                    style.margin_auto_bottom = false;
                }
            } else if parts.len() >= 2 {
                if parts[0] == "auto" {
                    style.margin_auto_top = true;
                } else if let Some(top) =
                    resolve_length_px(parts[0], style.font_size, style.root_font_size)
                {
                    style.margin.top = top;
                    style.margin_auto_top = false;
                }
                if parts[1] == "auto" {
                    style.margin_auto_bottom = true;
                } else if let Some(bot) =
                    resolve_length_px(parts[1], style.font_size, style.root_font_size)
                {
                    style.margin.bottom = bot;
                    style.margin_auto_bottom = false;
                }
            }
        }
        "margin-block-start" => {
            if val.trim() == "auto" {
                style.margin_auto_top = true;
            } else if let Some(px) =
                resolve_length_px(val, style.font_size, style.root_font_size)
            {
                style.margin.top = px;
                style.margin_auto_top = false;
            }
        }
        "margin-block-end" => {
            if val.trim() == "auto" {
                style.margin_auto_bottom = true;
            } else if let Some(px) =
                resolve_length_px(val, style.font_size, style.root_font_size)
            {
                style.margin.bottom = px;
                style.margin_auto_bottom = false;
            }
        }
        "margin-inline" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            if parts.len() == 1 {
                if parts[0] == "auto" {
                    style.margin_auto_left = true;
                    style.margin_auto_right = true;
                } else if let Some(px) =
                    resolve_length_px(parts[0], style.font_size, style.root_font_size)
                {
                    style.margin.left = px;
                    style.margin.right = px;
                    style.margin_auto_left = false;
                    style.margin_auto_right = false;
                }
            } else if parts.len() >= 2 {
                if parts[0] == "auto" {
                    style.margin_auto_left = true;
                } else if let Some(left) =
                    resolve_length_px(parts[0], style.font_size, style.root_font_size)
                {
                    style.margin.left = left;
                    style.margin_auto_left = false;
                }
                if parts[1] == "auto" {
                    style.margin_auto_right = true;
                } else if let Some(right) =
                    resolve_length_px(parts[1], style.font_size, style.root_font_size)
                {
                    style.margin.right = right;
                    style.margin_auto_right = false;
                }
            }
        }
        "margin-inline-start" => {
            if val.trim() == "auto" {
                style.margin_auto_left = true;
            } else if let Some(px) =
                resolve_length_px(val, style.font_size, style.root_font_size)
            {
                style.margin.left = px;
                style.margin_auto_left = false;
            }
        }
        "margin-inline-end" => {
            if val.trim() == "auto" {
                style.margin_auto_right = true;
            } else if let Some(px) =
                resolve_length_px(val, style.font_size, style.root_font_size)
            {
                style.margin.right = px;
                style.margin_auto_right = false;
            }
        }
        "padding" => {
            if let Some(insets) = crate::parser::parse_edge_insets_with_context(
                val,
                style.font_size,
                style.root_font_size,
            ) {
                style.padding = insets;
            }
        }
        "padding-top" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.padding.top = px;
            }
        }
        "padding-right" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.padding.right = px;
            }
        }
        "padding-bottom" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.padding.bottom = px;
            }
        }
        "padding-left" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.padding.left = px;
            }
        }
        "padding-block" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            if parts.len() == 1 {
                if let Some(px) =
                    resolve_length_px(parts[0], style.font_size, style.root_font_size)
                {
                    style.padding.top = px;
                    style.padding.bottom = px;
                }
            } else if parts.len() >= 2 {
                if let Some(top) =
                    resolve_length_px(parts[0], style.font_size, style.root_font_size)
                {
                    style.padding.top = top;
                }
                if let Some(bot) =
                    resolve_length_px(parts[1], style.font_size, style.root_font_size)
                {
                    style.padding.bottom = bot;
                }
            }
        }
        "padding-block-start" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.padding.top = px;
            }
        }
        "padding-block-end" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.padding.bottom = px;
            }
        }
        "padding-inline" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            if parts.len() == 1 {
                if let Some(px) =
                    resolve_length_px(parts[0], style.font_size, style.root_font_size)
                {
                    style.padding.left = px;
                    style.padding.right = px;
                }
            } else if parts.len() >= 2 {
                if let Some(left) =
                    resolve_length_px(parts[0], style.font_size, style.root_font_size)
                {
                    style.padding.left = left;
                }
                if let Some(right) =
                    resolve_length_px(parts[1], style.font_size, style.root_font_size)
                {
                    style.padding.right = right;
                }
            }
        }
        "padding-inline-start" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.padding.left = px;
            }
        }
        "padding-inline-end" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.padding.right = px;
            }
        }
        _ => return false,
    }
    true
}
