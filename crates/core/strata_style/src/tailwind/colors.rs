//! Tailwind background, text color/arbitrary-size, and border color/arbitrary-width utilities.

use strata_primitives::geom::EdgeInsets;

use crate::palette::lookup_tailwind_color;
use crate::types::{Color, ComputedStyle};

use super::tokens::{extract_bracket_content, replace_tailwind_underscores};
use super::values::{lookup_color_or_arbitrary_opt, resolve_arbitrary_px, split_opacity};

pub(super) fn apply_color_utility(
    style: &mut ComputedStyle,
    class: &str,
    allow_underscore_space: bool,
) -> bool {
    // 6. Colors: Background, Text, Border
    if let Some(rest) = class.strip_prefix("bg-") {
        if rest == "transparent" {
            style.background_color = Some(Color::TRANSPARENT);
            style.background_gradient = None;
            return true;
        }
        if rest == "current" {
            style.background_color = Some(style.color);
            style.background_gradient = None;
            return true;
        }
        if let Some(inner) = extract_bracket_content(rest) {
            let trimmed = inner.trim();
            if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("transparent")
            {
                style.background_color = Some(Color::TRANSPARENT);
                style.background_gradient = None;
                return true;
            }
            if trimmed.eq_ignore_ascii_case("currentColor") {
                style.background_color = Some(style.color);
                style.background_gradient = None;
                return true;
            }
            let normalized = if allow_underscore_space {
                std::borrow::Cow::Owned(replace_tailwind_underscores(trimmed))
            } else {
                std::borrow::Cow::Borrowed(trimmed)
            };
            if normalized.contains("gradient(") {
                if let Some(grad) = crate::parser::parse_gradient(&normalized) {
                    style.background_gradient = Some(grad);
                    return true;
                }
            }
        }
        let (color_part, opacity) = split_opacity(rest);
        if let Some(c) = lookup_color_or_arbitrary_opt(
            color_part,
            opacity,
            allow_underscore_space,
            Some(style.color),
        ) {
            style.background_color = Some(c);
            style.background_gradient = None;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("text-") {
        if rest == "transparent" {
            style.color = Color::TRANSPARENT;
            return true;
        }
        if rest == "current" {
            return true;
        }
        if let Some(inner) = extract_bracket_content(rest) {
            let inner_trimmed = inner.trim();
            let explicit_color = inner_trimmed.strip_prefix("color:");
            let length_candidate = inner_trimmed
                .strip_prefix("length:")
                .unwrap_or(inner_trimmed)
                .trim();
            if explicit_color.is_none() {
                if let Some(px_str) = length_candidate.strip_suffix("px") {
                    if let Ok(px) = px_str.trim().parse::<f32>() {
                        if px.is_finite() {
                            style.font_size = px;
                            style.line_height = 1.35;
                            return true;
                        }
                    }
                } else if let Some(rem_str) = length_candidate.strip_suffix("rem") {
                    if let Ok(rem) = rem_str.trim().parse::<f32>() {
                        if rem.is_finite() {
                            style.font_size = rem * style.root_font_size;
                            style.line_height = 1.35;
                            return true;
                        }
                    }
                } else if let Some(em_str) = length_candidate.strip_suffix("em") {
                    if let Ok(em) = em_str.trim().parse::<f32>() {
                        if em.is_finite() {
                            style.font_size = em * style.font_size;
                            style.line_height = 1.35;
                            return true;
                        }
                    }
                } else if let Some(pct_str) = length_candidate.strip_suffix('%') {
                    if let Ok(pct) = pct_str.trim().parse::<f32>() {
                        if pct.is_finite() {
                            style.font_size = style.font_size * (pct / 100.0);
                            style.line_height = 1.35;
                            return true;
                        }
                    }
                } else if let Some(pt_str) = length_candidate.strip_suffix("pt") {
                    if let Ok(pt) = pt_str.trim().parse::<f32>() {
                        if pt.is_finite() {
                            style.font_size = pt * (96.0 / 72.0);
                            style.line_height = 1.35;
                            return true;
                        }
                    }
                }
            }
        }
        let (color_part, opacity) = split_opacity(rest);
        if let Some(c) = lookup_color_or_arbitrary_opt(
            color_part,
            opacity,
            allow_underscore_space,
            Some(style.color),
        ) {
            style.color = c;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("border-") {
        if rest == "transparent" {
            style.border_color = Some(Color::TRANSPARENT);
            return true;
        }
        if rest == "current" {
            style.border_color = Some(style.color);
            return true;
        }
        let mut color_rest = rest;
        for side in ["t-", "r-", "b-", "l-", "x-", "y-", "s-", "e-"] {
            if let Some(stripped) = rest.strip_prefix(side) {
                if stripped.starts_with('[')
                    || lookup_tailwind_color(split_opacity(stripped).0, None).is_some()
                {
                    color_rest = stripped;
                }
                break;
            }
        }
        if let Some(inner) = extract_bracket_content(color_rest) {
            let inner_trimmed = inner.trim();
            if !inner_trimmed.starts_with("color:") {
                if let Some(px) = resolve_arbitrary_px(
                    inner_trimmed
                        .strip_prefix("length:")
                        .unwrap_or(inner_trimmed),
                ) {
                    if rest.starts_with("t-[") {
                        style.border_width.top = px;
                    } else if rest.starts_with("r-[") || rest.starts_with("e-[") {
                        style.border_width.right = px;
                    } else if rest.starts_with("b-[") {
                        style.border_width.bottom = px;
                    } else if rest.starts_with("l-[") || rest.starts_with("s-[") {
                        style.border_width.left = px;
                    } else if rest.starts_with("x-[") {
                        style.border_width.left = px;
                        style.border_width.right = px;
                    } else if rest.starts_with("y-[") {
                        style.border_width.top = px;
                        style.border_width.bottom = px;
                    } else {
                        style.border_width = EdgeInsets::all(px);
                    }
                    return true;
                }
            }
        }
        let (color_part, opacity) = split_opacity(color_rest);
        if let Some(c) = lookup_color_or_arbitrary_opt(
            color_part,
            opacity,
            allow_underscore_space,
            Some(style.color),
        ) {
            style.border_color = Some(c);
            return true;
        }
    }
    false
}
