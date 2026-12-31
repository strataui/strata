//! Typography, text decoration, cursor, and interaction cascade handlers.

use crate::parser::{
    parse_color, parse_cursor, parse_dimension, parse_pointer_events, parse_text_decoration,
    parse_text_transform, parse_user_select, parse_vertical_align, parse_visibility,
    parse_white_space,
};
use crate::types::{
    ComputedStyle, Dimension, FontStyle, FontWeight, ObjectFit, TextAlign, TextOverflow,
};

pub(super) fn apply_typography_property(style: &mut ComputedStyle, prop: &str, val: &str) -> bool {
    match prop {
        "font-size" => match val.trim().to_ascii_lowercase().as_str() {
            "xx-small" => style.font_size = 9.0,
            "x-small" => style.font_size = 10.0,
            "small" => style.font_size = 13.0,
            "medium" => style.font_size = 16.0,
            "large" => style.font_size = 18.0,
            "x-large" => style.font_size = 24.0,
            "xx-large" => style.font_size = 32.0,
            "smaller" => style.font_size = (style.font_size * 0.833).max(8.0),
            "larger" => style.font_size *= 1.2,
            _ => {
                if let Some(dim) = parse_dimension(val) {
                    match dim {
                        Dimension::Px(px) => style.font_size = px,
                        Dimension::Em(em) => style.font_size = (style.font_size * em).max(1.0),
                        Dimension::Rem(rem) => {
                            style.font_size = (style.root_font_size * rem).max(1.0)
                        }
                        Dimension::Percent(pct) => {
                            style.font_size = (style.font_size * (pct / 100.0)).max(1.0)
                        }
                        _ => {}
                    }
                }
            }
        },
        "font-weight" => match val.trim().to_ascii_lowercase().as_str() {
            "bold" => style.font_weight = FontWeight::Bold,
            "bolder" => style.font_weight = FontWeight::ExtraBold,
            "lighter" => style.font_weight = FontWeight::Light,
            "normal" => style.font_weight = FontWeight::Normal,
            other => {
                if let Ok(w) = other.parse::<u16>() {
                    style.font_weight = FontWeight::from_u16(w);
                }
            }
        },
        "font-style" => match val {
            "italic" | "oblique" => style.font_style = FontStyle::Italic,
            "normal" => style.font_style = FontStyle::Normal,
            _ => {}
        },
        "text-align" => match val {
            "left" => style.text_align = TextAlign::Left,
            "center" => style.text_align = TextAlign::Center,
            "right" => style.text_align = TextAlign::Right,
            "justify" => style.text_align = TextAlign::Justify,
            _ => {}
        },
        "object-fit" => match val.trim().to_ascii_lowercase().as_str() {
            "fill" => style.object_fit = ObjectFit::Fill,
            "contain" => style.object_fit = ObjectFit::Contain,
            "cover" => style.object_fit = ObjectFit::Cover,
            "none" => style.object_fit = ObjectFit::None,
            "scale-down" => style.object_fit = ObjectFit::ScaleDown,
            _ => {}
        },
        "line-height" => {
            let trimmed = val.trim().to_ascii_lowercase();
            if trimmed == "normal" {
                style.line_height = 1.2;
            } else if let Ok(lh) = trimmed.parse::<f32>() {
                style.line_height = lh;
            } else if let Some(dim) = parse_dimension(&trimmed) {
                match dim {
                    Dimension::Px(px) => {
                        if style.font_size > 0.0 {
                            style.line_height = px / style.font_size;
                        }
                    }
                    Dimension::Em(em) => style.line_height = em,
                    Dimension::Rem(rem) => {
                        if style.font_size > 0.0 {
                            style.line_height = (rem * 16.0) / style.font_size;
                        }
                    }
                    Dimension::Percent(pct) => style.line_height = pct / 100.0,
                    _ => {}
                }
            }
        }
        "letter-spacing" => {
            if let Some(Dimension::Px(px)) = parse_dimension(val) {
                style.letter_spacing = px;
            }
        }
        "font-family" => {
            let trimmed = val.trim_matches('"').trim_matches('\'').trim();
            if !trimmed.is_empty() {
                style.font_family = strata_primitives::atom::intern(trimmed);
            }
        }
        "text-decoration" | "text-decoration-line" => {
            if let Some(td) = parse_text_decoration(val) {
                style.text_decoration = td;
            }
        }
        "text-transform" => {
            if let Some(tt) = parse_text_transform(val) {
                style.text_transform = tt;
            }
        }
        "text-overflow" => match val {
            "ellipsis" => style.text_overflow = TextOverflow::Ellipsis,
            "clip" => style.text_overflow = TextOverflow::Clip,
            _ => {}
        },
        "white-space" => {
            if let Some(ws) = parse_white_space(val) {
                style.white_space = ws;
            }
        }
        "vertical-align" => {
            if let Some(va) = parse_vertical_align(val) {
                style.vertical_align = va;
            }
        }
        "cursor" => {
            if let Some(c) = parse_cursor(val) {
                style.cursor = c;
            }
        }
        "caret-color" => {
            if val.trim().eq_ignore_ascii_case("auto") {
                style.caret_color = None;
            } else if let Some(c) = parse_color(val) {
                style.caret_color = Some(c);
            }
        }
        "user-select" => {
            if let Some(us) = parse_user_select(val) {
                style.user_select = us;
            }
        }
        "pointer-events" => {
            if let Some(pe) = parse_pointer_events(val) {
                style.pointer_events = pe;
            }
        }
        "visibility" => {
            if let Some(v) = parse_visibility(val) {
                style.visibility = v;
            }
        }
        _ => return false,
    }
    true
}
