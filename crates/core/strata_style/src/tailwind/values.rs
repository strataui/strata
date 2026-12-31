//! Tailwind opacity, color, spacing, sizing dimension, and arbitrary pixel resolvers.

use crate::palette::lookup_tailwind_color;
use crate::types::{Color, Dimension};

use super::tokens::{extract_bracket_content, replace_tailwind_underscores};

pub(super) fn parse_fraction_or_percent(val: &str) -> Option<f32> {
    let clean = val.trim();
    if let Some(pct) = clean.strip_suffix('%') {
        return pct
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|f| f.is_finite())
            .map(|p| p / 100.0);
    }
    clean.parse::<f32>().ok().filter(|f| f.is_finite())
}

/// Splits an opacity suffix (`/50`, `/[0.75]`) from a class token,
/// ignoring forward slashes located within arbitrary value brackets `[...]`.
pub(super) fn split_opacity(token: &str) -> (&str, Option<f32>) {
    let mut bracket_depth = 0;
    let mut split_idx = None;
    for (idx, ch) in token.char_indices() {
        match ch {
            '[' => bracket_depth += 1,
            ']' => {
                if bracket_depth > 0 {
                    bracket_depth -= 1;
                }
            }
            '/' if bracket_depth == 0 => {
                split_idx = Some(idx);
                break;
            }
            _ => {}
        }
    }

    if let Some(idx) = split_idx {
        let color = &token[..idx];
        let op_str = &token[idx + 1..];
        let op_trimmed = extract_bracket_content(op_str).unwrap_or(op_str);
        if let Some(pct) = op_trimmed.strip_suffix('%') {
            if let Ok(p) = pct.parse::<f32>() {
                if p.is_finite() {
                    return (color, Some((p / 100.0).clamp(0.0, 1.0)));
                }
            }
        }
        if let Ok(val) = op_trimmed.parse::<f32>() {
            if val.is_finite() {
                let alpha = if val <= 1.0 { val } else { val / 100.0 };
                return (color, Some(alpha.clamp(0.0, 1.0)));
            }
        }
        (color, None)
    } else {
        (token, None)
    }
}

pub(super) fn lookup_color_or_arbitrary(token: &str, opacity: Option<f32>) -> Option<Color> {
    lookup_color_or_arbitrary_opt(token, opacity, true, None)
}

pub(super) fn lookup_color_or_arbitrary_opt(
    token: &str,
    opacity: Option<f32>,
    allow_underscore_space: bool,
    current_color: Option<Color>,
) -> Option<Color> {
    if let Some(inner) = extract_bracket_content(token) {
        let clean = inner.trim();
        let clean = clean.strip_prefix("color:").unwrap_or(clean).trim();
        let normalized = if allow_underscore_space {
            std::borrow::Cow::Owned(replace_tailwind_underscores(clean))
        } else {
            std::borrow::Cow::Borrowed(clean)
        };
        let mut parsed = if normalized.eq_ignore_ascii_case("currentColor") {
            current_color
        } else {
            crate::parser::parse_color(&normalized)
        };
        if let Some(mut c) = parsed.take() {
            if let Some(op) = opacity {
                c.a = (c.a as f32 * op.clamp(0.0, 1.0)).round() as u8;
            }
            return Some(c);
        }
    }
    lookup_tailwind_color(token, opacity)
}

pub(super) fn resolve_spacing(token: &str) -> Option<f32> {
    if let Some(inner) = extract_bracket_content(token) {
        return resolve_arbitrary_px(inner);
    }

    match token {
        "0" => Some(0.0),
        "px" => Some(1.0),
        "0.5" => Some(2.0),
        "1" => Some(4.0),
        "1.5" => Some(6.0),
        "2" => Some(8.0),
        "2.5" => Some(10.0),
        "3" => Some(12.0),
        "3.5" => Some(14.0),
        "4" => Some(16.0),
        "5" => Some(20.0),
        "6" => Some(24.0),
        "7" => Some(28.0),
        "8" => Some(32.0),
        "9" => Some(36.0),
        "10" => Some(40.0),
        "11" => Some(44.0),
        "12" => Some(48.0),
        "14" => Some(56.0),
        "16" => Some(64.0),
        "20" => Some(80.0),
        "24" => Some(96.0),
        "28" => Some(112.0),
        "32" => Some(128.0),
        "36" => Some(144.0),
        "40" => Some(160.0),
        "44" => Some(176.0),
        "48" => Some(192.0),
        "52" => Some(208.0),
        "56" => Some(224.0),
        "60" => Some(240.0),
        "64" => Some(256.0),
        "72" => Some(288.0),
        "80" => Some(320.0),
        "96" => Some(384.0),
        _ => None,
    }
}

pub(super) fn resolve_sizing_dimension(token: &str) -> Option<Dimension> {
    if let Some(inner) = extract_bracket_content(token) {
        let trimmed = inner.trim();
        if trimmed.eq_ignore_ascii_case("auto") || trimmed.eq_ignore_ascii_case("none") {
            return Some(Dimension::Auto);
        }
        if trimmed.eq_ignore_ascii_case("min-content") {
            return Some(Dimension::MinContent);
        }
        if trimmed.eq_ignore_ascii_case("max-content") {
            return Some(Dimension::MaxContent);
        }
        if trimmed.eq_ignore_ascii_case("fit-content") || trimmed.starts_with("fit-content(") {
            if let Some(dim) = crate::parser::parse_dimension(trimmed) {
                return Some(dim);
            }
        }
        if let Some(px_str) = trimmed.strip_suffix("px") {
            if let Ok(n) = px_str.trim().parse::<f32>() {
                if n.is_finite() {
                    return Some(Dimension::Px(n));
                }
            }
        }
        if let Some(pct) = trimmed.strip_suffix('%') {
            if let Ok(n) = pct.trim().parse::<f32>() {
                if n.is_finite() {
                    return Some(Dimension::Percent(n));
                }
            }
        }
        if let Some(rem) = trimmed.strip_suffix("rem") {
            if let Ok(n) = rem.trim().parse::<f32>() {
                if n.is_finite() {
                    return Some(Dimension::Px(n * 16.0));
                }
            }
        }
        if let Some(em) = trimmed.strip_suffix("em") {
            if let Ok(n) = em.trim().parse::<f32>() {
                if n.is_finite() {
                    return Some(Dimension::Px(n * 16.0));
                }
            }
        }
        if let Some(pt) = trimmed.strip_suffix("pt") {
            if let Ok(n) = pt.trim().parse::<f32>() {
                if n.is_finite() {
                    return Some(Dimension::Px(n * (96.0 / 72.0)));
                }
            }
        }
        for unit in ["dvw", "svw", "lvw", "vw"] {
            if let Some(vw) = trimmed.strip_suffix(unit) {
                if let Ok(n) = vw.trim().parse::<f32>() {
                    if n.is_finite() {
                        return Some(Dimension::Vw(n));
                    }
                }
            }
        }
        for unit in ["dvh", "svh", "lvh", "vh"] {
            if let Some(vh) = trimmed.strip_suffix(unit) {
                if let Ok(n) = vh.trim().parse::<f32>() {
                    if n.is_finite() {
                        return Some(Dimension::Vh(n));
                    }
                }
            }
        }
        let calc_str = trimmed.replace('_', " ");
        if calc_str.starts_with("calc(")
            || calc_str.contains('+')
            || calc_str.contains('-')
            || calc_str.contains('*')
            || calc_str.contains('/')
        {
            if let Ok(expr) = crate::calc::parse_calc(&calc_str) {
                let id = crate::calc::intern_calc(expr);
                return Some(Dimension::Calc(id));
            }
        }
        if let Some(px) = resolve_arbitrary_px(trimmed) {
            return Some(Dimension::Px(px));
        }
        return None;
    }

    match token {
        "full" => return Some(Dimension::Percent(100.0)),
        "screen" => return Some(Dimension::Vh(100.0)),
        "none" => return Some(Dimension::Auto),
        "min" => return Some(Dimension::MinContent),
        "max" => return Some(Dimension::MaxContent),
        "fit" => return Some(Dimension::FitContent(0.0)),
        "0" => return Some(Dimension::Px(0.0)),
        "xs" => return Some(Dimension::Px(320.0)),
        "sm" => return Some(Dimension::Px(384.0)),
        "md" => return Some(Dimension::Px(448.0)),
        "lg" => return Some(Dimension::Px(512.0)),
        "xl" => return Some(Dimension::Px(576.0)),
        "2xl" => return Some(Dimension::Px(672.0)),
        "3xl" => return Some(Dimension::Px(768.0)),
        "4xl" => return Some(Dimension::Px(896.0)),
        "5xl" => return Some(Dimension::Px(1024.0)),
        "6xl" => return Some(Dimension::Px(1152.0)),
        "7xl" => return Some(Dimension::Px(1280.0)),
        _ => {}
    }

    if let Some((num, den)) = token.split_once('/') {
        if let (Ok(n), Ok(d)) = (num.parse::<f32>(), den.parse::<f32>()) {
            if d > 0.0 && n.is_finite() && d.is_finite() {
                return Some(Dimension::Percent((n / d) * 100.0));
            }
        }
    }

    resolve_spacing(token).map(Dimension::Px)
}

pub(super) fn resolve_arbitrary_px(val: &str) -> Option<f32> {
    let clean = val.trim();
    if let Some(px_str) = clean.strip_suffix("px") {
        return px_str.trim().parse::<f32>().ok().filter(|f| f.is_finite());
    }
    if let Some(rem_str) = clean.strip_suffix("rem") {
        return rem_str
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|f| f.is_finite())
            .map(|r| r * 16.0);
    }
    if let Some(em_str) = clean.strip_suffix("em") {
        return em_str
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|f| f.is_finite())
            .map(|e| e * 16.0);
    }
    if let Ok(n) = clean.parse::<f32>() {
        if n.is_finite() {
            return Some(n);
        }
    }
    None
}
