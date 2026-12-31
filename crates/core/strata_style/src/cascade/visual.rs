//! Backgrounds, colors, borders, outlines, shadows, and visual effect cascade handlers.

use crate::parser::{parse_border_style, parse_color, parse_dimension};
use crate::types::{
    BlendMode, BorderRadius, BorderStyle, ComputedStyle, Dimension, EdgeInsets, Isolation,
};

use super::var::resolve_length_px;

pub(super) fn apply_visual_property(style: &mut ComputedStyle, prop: &str, val: &str) -> bool {
    match prop {
        "background-color" => {
            if let Some(c) = parse_color(val) {
                style.background_color = Some(c);
            }
        }
        "background" => {
            let trimmed = val.trim();
            if trimmed.eq_ignore_ascii_case("none") {
                style.background_color = None;
                style.background_gradient = None;
            } else if trimmed.contains("gradient") {
                if let Some(grad) = crate::parser::parse_gradient(trimmed) {
                    style.background_gradient = Some(grad);
                }
            } else if let Some(c) = parse_color(trimmed) {
                style.background_color = Some(c);
                style.background_gradient = None;
            }
        }
        "background-image" => {
            let trimmed = val.trim();
            if trimmed.eq_ignore_ascii_case("none") {
                style.background_gradient = None;
            } else if let Some(grad) = crate::parser::parse_gradient(trimmed) {
                style.background_gradient = Some(grad);
            }
        }
        "color" => {
            if let Some(c) = parse_color(val) {
                style.color = c;
            }
        }
        "border" => {
            if val.trim() == "none" || val.trim() == "0" {
                style.border_width = EdgeInsets::ZERO;
                style.border_style = BorderStyle::None;
            } else {
                for part in crate::parser::split_whitespace_outside_parens(val) {
                    if let Some(bs) = parse_border_style(part) {
                        style.border_style = bs;
                    } else if let Some(px) =
                        resolve_length_px(part, style.font_size, style.root_font_size)
                    {
                        style.border_width = EdgeInsets::all(px);
                    } else if let Some(c) = parse_color(part) {
                        style.border_color = Some(c);
                    }
                }
            }
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            if val.trim() == "none" || val.trim() == "0" {
                match prop {
                    "border-top" => style.border_width.top = 0.0,
                    "border-right" => style.border_width.right = 0.0,
                    "border-bottom" => style.border_width.bottom = 0.0,
                    "border-left" => style.border_width.left = 0.0,
                    _ => {}
                }
            } else {
                for part in crate::parser::split_whitespace_outside_parens(val) {
                    if let Some(bs) = parse_border_style(part) {
                        style.border_style = bs;
                    } else if let Some(px) =
                        resolve_length_px(part, style.font_size, style.root_font_size)
                    {
                        match prop {
                            "border-top" => style.border_width.top = px,
                            "border-right" => style.border_width.right = px,
                            "border-bottom" => style.border_width.bottom = px,
                            "border-left" => style.border_width.left = px,
                            _ => {}
                        }
                    } else if let Some(c) = parse_color(part) {
                        style.border_color = Some(c);
                    }
                }
            }
        }
        "border-color" => {
            if let Some(c) = parse_color(val) {
                style.border_color = Some(c);
            }
        }
        "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color" => {
            if let Some(c) = parse_color(val) {
                style.border_color = Some(c);
            }
        }
        "border-width" => {
            if let Some(insets) = crate::parser::parse_edge_insets_with_context(
                val,
                style.font_size,
                style.root_font_size,
            ) {
                style.border_width = insets;
            }
        }
        "border-top-width" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.border_width.top = px;
            }
        }
        "border-right-width" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.border_width.right = px;
            }
        }
        "border-bottom-width" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.border_width.bottom = px;
            }
        }
        "border-left-width" => {
            if let Some(px) = resolve_length_px(val, style.font_size, style.root_font_size) {
                style.border_width.left = px;
            }
        }
        "border-radius" => {
            let parts: Vec<f32> = val
                .split_whitespace()
                .filter_map(|p| resolve_length_px(p, style.font_size, style.root_font_size))
                .collect();
            match parts.as_slice() {
                [all] => style.border_radius = BorderRadius::all(*all),
                [tl_br, tr_bl] => {
                    style.border_radius = BorderRadius::new(*tl_br, *tr_bl, *tl_br, *tr_bl);
                }
                [tl, tr_bl, br] => {
                    style.border_radius = BorderRadius::new(*tl, *tr_bl, *br, *tr_bl);
                }
                [tl, tr, br, bl, ..] => {
                    style.border_radius = BorderRadius::new(*tl, *tr, *br, *bl);
                }
                _ => {}
            }
        }
        "opacity" => {
            if let Ok(op) = val.parse::<f32>() {
                style.opacity = op.clamp(0.0, 1.0);
            }
        }
        "box-shadow" => {
            let trimmed = val.trim();
            if trimmed.eq_ignore_ascii_case("none") {
                style.box_shadow.clear();
            } else {
                style.box_shadow = crate::parser::parse_box_shadow(trimmed);
            }
        }
        "backdrop-filter" | "-webkit-backdrop-filter" => {
            let trimmed = val.trim();
            if trimmed.eq_ignore_ascii_case("none") {
                style.backdrop_filter = None;
            } else {
                style.backdrop_filter = crate::parser::parse_filter_list(trimmed);
            }
        }
        "filter" => {
            let trimmed = val.trim();
            if trimmed.eq_ignore_ascii_case("none") {
                style.filter = None;
            } else {
                style.filter = crate::parser::parse_filter_list(trimmed);
            }
        }
        "clip-path" => {
            let trimmed = val.trim();
            if trimmed.eq_ignore_ascii_case("none") {
                style.clip_path = None;
            } else {
                style.clip_path = crate::parser::parse_clip_path(trimmed);
            }
        }
        "mix-blend-mode" => {
            if let Some(bm) = BlendMode::parse(val) {
                style.mix_blend_mode = bm;
            }
        }
        "isolation" => {
            if let Some(iso) = Isolation::parse(val) {
                style.isolation = iso;
            }
        }
        "border-style" => {
            if let Some(bs) = parse_border_style(val) {
                style.border_style = bs;
            }
        }
        "outline" => {
            if val.trim() == "none" || val.trim() == "0" {
                style.outline_width = 0.0;
                style.outline_style = BorderStyle::None;
            } else {
                for part in crate::parser::split_whitespace_outside_parens(val) {
                    if let Some(bs) = parse_border_style(part) {
                        style.outline_style = bs;
                    } else if let Some(Dimension::Px(px)) = parse_dimension(part) {
                        style.outline_width = px;
                    } else if let Some(c) = parse_color(part) {
                        style.outline_color = Some(c);
                    }
                }
            }
        }
        "outline-width" => {
            if let Some(Dimension::Px(px)) = parse_dimension(val) {
                style.outline_width = px;
            }
        }
        "outline-style" => {
            if let Some(bs) = parse_border_style(val) {
                style.outline_style = bs;
            }
        }
        "outline-color" => {
            if let Some(c) = parse_color(val) {
                style.outline_color = Some(c);
            }
        }
        "outline-offset" => {
            if let Some(Dimension::Px(px)) = parse_dimension(val) {
                style.outline_offset = px;
            }
        }
        _ => return false,
    }
    true
}
