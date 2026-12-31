//! Tailwind opacity, box-shadow, ring, and outline utilities.

use crate::types::{BorderStyle, BoxShadow, Color, ComputedStyle};

use super::tokens::{extract_bracket_content, replace_tailwind_underscores};
use super::values::{lookup_color_or_arbitrary_opt, resolve_arbitrary_px, split_opacity};

pub(super) fn apply_opacity_shadow_ring_outline(
    style: &mut ComputedStyle,
    class: &str,
    allow_underscore_space: bool,
) -> bool {
    // 9. Opacity, Shadows, Rings, & Outlines
    if let Some(rest) = class.strip_prefix("opacity-") {
        let bracketed = extract_bracket_content(rest);
        let num_str = bracketed.unwrap_or(rest).trim();
        if let Some(pct_str) = num_str.strip_suffix('%') {
            if let Ok(pct) = pct_str.trim().parse::<f32>() {
                if pct.is_finite() {
                    style.opacity = (pct / 100.0).clamp(0.0, 1.0);
                    return true;
                }
            }
        }
        if let Ok(val) = num_str.parse::<f32>() {
            if val.is_finite() {
                let op = if bracketed.is_some() && val <= 1.0 {
                    val
                } else {
                    val / 100.0
                };
                style.opacity = op.clamp(0.0, 1.0);
                return true;
            }
        }
    }
    match class {
        "shadow-sm" => {
            style.box_shadow = vec![BoxShadow {
                offset_x: 0.0,
                offset_y: 1.0,
                blur_radius: 2.0,
                spread_radius: 0.0,
                color: Color::new(0, 0, 0, 13),
                inset: false,
            }];
            append_current_ring_shadows(style);
            return true;
        }
        "shadow" => {
            style.box_shadow = vec![BoxShadow {
                offset_x: 0.0,
                offset_y: 1.0,
                blur_radius: 3.0,
                spread_radius: 0.0,
                color: Color::new(0, 0, 0, 26),
                inset: false,
            }];
            append_current_ring_shadows(style);
            return true;
        }
        "shadow-md" => {
            style.box_shadow = vec![BoxShadow {
                offset_x: 0.0,
                offset_y: 4.0,
                blur_radius: 6.0,
                spread_radius: -1.0,
                color: Color::new(0, 0, 0, 26),
                inset: false,
            }];
            append_current_ring_shadows(style);
            return true;
        }
        "shadow-lg" => {
            style.box_shadow = vec![BoxShadow {
                offset_x: 0.0,
                offset_y: 10.0,
                blur_radius: 15.0,
                spread_radius: -3.0,
                color: Color::new(0, 0, 0, 26),
                inset: false,
            }];
            append_current_ring_shadows(style);
            return true;
        }
        "shadow-xl" => {
            style.box_shadow = vec![BoxShadow {
                offset_x: 0.0,
                offset_y: 20.0,
                blur_radius: 25.0,
                spread_radius: -5.0,
                color: Color::new(0, 0, 0, 26),
                inset: false,
            }];
            append_current_ring_shadows(style);
            return true;
        }
        "shadow-2xl" => {
            style.box_shadow = vec![BoxShadow {
                offset_x: 0.0,
                offset_y: 25.0,
                blur_radius: 50.0,
                spread_radius: -12.0,
                color: Color::new(0, 0, 0, 64),
                inset: false,
            }];
            append_current_ring_shadows(style);
            return true;
        }
        "shadow-inner" => {
            style.box_shadow = vec![BoxShadow {
                offset_x: 0.0,
                offset_y: 2.0,
                blur_radius: 4.0,
                spread_radius: 0.0,
                color: Color::new(0, 0, 0, 15),
                inset: true,
            }];
            append_current_ring_shadows(style);
            return true;
        }
        "shadow-none" => {
            style.box_shadow.clear();
            append_current_ring_shadows(style);
            return true;
        }
        _ => {}
    }
    if let Some(rest) = class.strip_prefix("shadow-") {
        if let Some(inner) = extract_bracket_content(rest) {
            let normalized = if allow_underscore_space {
                std::borrow::Cow::Owned(replace_tailwind_underscores(inner.trim()))
            } else {
                std::borrow::Cow::Borrowed(inner.trim())
            };
            if normalized.eq_ignore_ascii_case("none") {
                style.box_shadow.clear();
                append_current_ring_shadows(style);
                return true;
            }
            let parsed = crate::parser::parse_box_shadow(&normalized);
            if !parsed.is_empty() {
                style.box_shadow = parsed;
                append_current_ring_shadows(style);
                return true;
            }
        }
    }
    if apply_ring_utility(style, class, allow_underscore_space) {
        return true;
    }
    if apply_outline_utility(style, class, allow_underscore_space) {
        return true;
    }
    false
}

const DEFAULT_RING_COLOR: Color = Color::new(59, 130, 246, 128);

fn current_ring_shadows(style: &ComputedStyle) -> Vec<BoxShadow> {
    let width = match style.ring_width {
        Some(w) => w,
        None if style.ring_color.is_some() => 1.0,
        None => return Vec::new(),
    };
    if width <= 0.0 {
        return Vec::new();
    }
    let color = style.ring_color.unwrap_or(DEFAULT_RING_COLOR);
    let mut out = Vec::with_capacity(2);
    if style.ring_offset_width > 0.0 {
        out.push(BoxShadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur_radius: 0.0,
            spread_radius: style.ring_offset_width,
            color: style.ring_offset_color.unwrap_or(Color::WHITE),
            inset: style.ring_inset,
        });
    }
    out.push(BoxShadow {
        offset_x: 0.0,
        offset_y: 0.0,
        blur_radius: 0.0,
        spread_radius: style.ring_offset_width + width,
        color,
        inset: style.ring_inset,
    });
    out
}

fn remove_matching_ring_shadows(style: &mut ComputedStyle, prev: &[BoxShadow]) {
    for target in prev {
        if let Some(pos) = style.box_shadow.iter().position(|s| s == target) {
            style.box_shadow.remove(pos);
        }
    }
}

fn append_current_ring_shadows(style: &mut ComputedStyle) {
    let shadows = current_ring_shadows(style);
    if !shadows.is_empty() {
        style.box_shadow.extend(shadows);
    }
}

fn apply_ring_utility(
    style: &mut ComputedStyle,
    class: &str,
    allow_underscore_space: bool,
) -> bool {
    let prev = current_ring_shadows(style);
    if class == "ring" {
        style.ring_width = Some(3.0);
        remove_matching_ring_shadows(style, &prev);
        append_current_ring_shadows(style);
        return true;
    }
    if class == "ring-inset" {
        style.ring_inset = true;
        remove_matching_ring_shadows(style, &prev);
        append_current_ring_shadows(style);
        return true;
    }
    let Some(rest) = class.strip_prefix("ring-") else {
        return false;
    };
    if let Some(offset_rest) = rest.strip_prefix("offset-") {
        if offset_rest == "transparent" {
            style.ring_offset_color = Some(Color::TRANSPARENT);
            remove_matching_ring_shadows(style, &prev);
            append_current_ring_shadows(style);
            return true;
        }
        if offset_rest == "current" {
            style.ring_offset_color = Some(style.color);
            remove_matching_ring_shadows(style, &prev);
            append_current_ring_shadows(style);
            return true;
        }
        let width_opt = match offset_rest {
            "0" => Some(0.0),
            "1" => Some(1.0),
            "2" => Some(2.0),
            "4" => Some(4.0),
            "8" => Some(8.0),
            other => extract_bracket_content(other).and_then(|inner| {
                let trimmed = inner.trim();
                if trimmed.starts_with("color:") {
                    None
                } else {
                    resolve_arbitrary_px(trimmed.strip_prefix("length:").unwrap_or(trimmed))
                }
            }),
        };
        if let Some(w) = width_opt {
            style.ring_offset_width = w.max(0.0);
            remove_matching_ring_shadows(style, &prev);
            append_current_ring_shadows(style);
            return true;
        }
        let (color_part, opacity) = split_opacity(offset_rest);
        if let Some(c) = lookup_color_or_arbitrary_opt(
            color_part,
            opacity,
            allow_underscore_space,
            Some(style.color),
        ) {
            style.ring_offset_color = Some(c);
            remove_matching_ring_shadows(style, &prev);
            append_current_ring_shadows(style);
            return true;
        }
        return false;
    }

    if rest == "transparent" {
        style.ring_color = Some(Color::TRANSPARENT);
        remove_matching_ring_shadows(style, &prev);
        append_current_ring_shadows(style);
        return true;
    }
    if rest == "current" {
        style.ring_color = Some(style.color);
        remove_matching_ring_shadows(style, &prev);
        append_current_ring_shadows(style);
        return true;
    }
    let width_opt = match rest {
        "0" => Some(0.0),
        "1" => Some(1.0),
        "2" => Some(2.0),
        "4" => Some(4.0),
        "8" => Some(8.0),
        other => extract_bracket_content(other).and_then(|inner| {
            let trimmed = inner.trim();
            if trimmed.starts_with("color:") {
                None
            } else {
                resolve_arbitrary_px(trimmed.strip_prefix("length:").unwrap_or(trimmed))
            }
        }),
    };
    if let Some(w) = width_opt {
        style.ring_width = Some(w.max(0.0));
        remove_matching_ring_shadows(style, &prev);
        append_current_ring_shadows(style);
        return true;
    }
    let (color_part, opacity) = split_opacity(rest);
    if let Some(c) = lookup_color_or_arbitrary_opt(
        color_part,
        opacity,
        allow_underscore_space,
        Some(style.color),
    ) {
        style.ring_color = Some(c);
        remove_matching_ring_shadows(style, &prev);
        append_current_ring_shadows(style);
        return true;
    }
    false
}

fn apply_outline_utility(
    style: &mut ComputedStyle,
    class: &str,
    allow_underscore_space: bool,
) -> bool {
    if class == "outline-none" {
        style.outline_style = BorderStyle::None;
        style.outline_width = 0.0;
        style.outline_offset = 0.0;
        return true;
    }
    if class == "outline" {
        style.outline_style = BorderStyle::Solid;
        if style.outline_width == 0.0 {
            style.outline_width = 1.0;
        }
        return true;
    }
    let Some(rest) = class.strip_prefix("outline-") else {
        return false;
    };
    if let Some(offset_rest) = rest.strip_prefix("offset-") {
        let off = match offset_rest {
            "0" => Some(0.0),
            "1" => Some(1.0),
            "2" => Some(2.0),
            "4" => Some(4.0),
            "8" => Some(8.0),
            other => extract_bracket_content(other).and_then(resolve_arbitrary_px),
        };
        if let Some(px) = off {
            style.outline_offset = px;
            return true;
        }
        return false;
    }
    match rest {
        "solid" => {
            style.outline_style = BorderStyle::Solid;
            return true;
        }
        "dashed" => {
            style.outline_style = BorderStyle::Dashed;
            return true;
        }
        "dotted" => {
            style.outline_style = BorderStyle::Dotted;
            return true;
        }
        "double" => {
            style.outline_style = BorderStyle::Double;
            return true;
        }
        "transparent" => {
            style.outline_color = Some(Color::TRANSPARENT);
            return true;
        }
        "current" => {
            style.outline_color = Some(style.color);
            return true;
        }
        _ => {}
    }
    let width_opt = match rest {
        "0" => Some(0.0),
        "1" => Some(1.0),
        "2" => Some(2.0),
        "4" => Some(4.0),
        "8" => Some(8.0),
        other => extract_bracket_content(other).and_then(|inner| {
            let trimmed = inner.trim();
            if trimmed.starts_with("color:") {
                None
            } else {
                resolve_arbitrary_px(trimmed.strip_prefix("length:").unwrap_or(trimmed))
            }
        }),
    };
    if let Some(w) = width_opt {
        style.outline_width = w.max(0.0);
        if w > 0.0 && style.outline_style == BorderStyle::None {
            style.outline_style = BorderStyle::Solid;
        }
        return true;
    }
    let (color_part, opacity) = split_opacity(rest);
    if let Some(c) = lookup_color_or_arbitrary_opt(
        color_part,
        opacity,
        allow_underscore_space,
        Some(style.color),
    ) {
        style.outline_color = Some(c);
        if style.outline_style == BorderStyle::None {
            style.outline_style = BorderStyle::Solid;
        }
        if style.outline_width == 0.0 {
            style.outline_width = 1.0;
        }
        return true;
    }
    false
}
