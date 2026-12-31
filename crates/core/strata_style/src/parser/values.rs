//! Primitive CSS value decoders: dimensions, colors, keywords, time, angles, and splitters.

use crate::types::{
    BorderStyle, Color, Cursor, Dimension, EdgeInsets, PointerEvents, TextDecoration,
    TextTransform, UserSelect, VerticalAlign, Visibility, WhiteSpace,
};

/// Decodes CSS dimension values into `Dimension`.
pub fn parse_dimension(val: &str) -> Option<Dimension> {
    let s = val.trim().to_ascii_lowercase();
    if s == "auto" {
        return Some(Dimension::Auto);
    }
    if s == "min-content" {
        return Some(Dimension::MinContent);
    }
    if s == "max-content" {
        return Some(Dimension::MaxContent);
    }
    if s == "fit-content" {
        return Some(Dimension::FitContent(0.0));
    }
    if let Some(arg) = s
        .strip_prefix("fit-content(")
        .and_then(|r| r.strip_suffix(')'))
    {
        let arg_trimmed = arg.trim();
        if let Some(arg_dim) = parse_dimension(arg_trimmed) {
            match arg_dim {
                Dimension::Px(px) => return Some(Dimension::FitContent(px)),
                Dimension::Rem(rem) => return Some(Dimension::FitContent(rem * 16.0)),
                Dimension::Em(em) => return Some(Dimension::FitContent(em * 16.0)),
                _ => return Some(Dimension::FitContent(0.0)),
            }
        }
        return Some(Dimension::FitContent(0.0));
    }
    if let Some(px) = s.strip_suffix("px") {
        if let Ok(n) = px.trim().parse::<f32>() {
            return Some(Dimension::Px(n));
        }
    }
    if let Some(pct) = s.strip_suffix('%') {
        if let Ok(n) = pct.trim().parse::<f32>() {
            return Some(Dimension::Percent(n));
        }
    }
    if let Some(rem) = s.strip_suffix("rem") {
        if let Ok(n) = rem.trim().parse::<f32>() {
            return Some(Dimension::Rem(n));
        }
    }
    if let Some(em) = s.strip_suffix("em") {
        if let Ok(n) = em.trim().parse::<f32>() {
            return Some(Dimension::Em(n));
        }
    }
    if let Some(vw) = s.strip_suffix("vw") {
        if let Ok(n) = vw.trim().parse::<f32>() {
            return Some(Dimension::Vw(n));
        }
    }
    if let Some(vh) = s.strip_suffix("vh") {
        if let Ok(n) = vh.trim().parse::<f32>() {
            return Some(Dimension::Vh(n));
        }
    }
    if let Ok(n) = s.parse::<f32>() {
        // Raw 0 or unitless zero is 0px
        if n == 0.0 {
            return Some(Dimension::Px(0.0));
        }
    }
    None
}

/// Splits whitespace-delimited tokens while keeping parenthesized expressions (such as `rgba(15, 23, 42, 0.8)`) intact.
pub fn split_whitespace_outside_parens(input: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut paren_depth = 0usize;
    let mut start: Option<usize> = None;

    for (idx, ch) in input.char_indices() {
        match ch {
            '(' => {
                if start.is_none() {
                    start = Some(idx);
                }
                paren_depth += 1;
            }
            ')' => {
                if start.is_none() {
                    start = Some(idx);
                }
                paren_depth = paren_depth.saturating_sub(1);
            }
            c if c.is_whitespace() && paren_depth == 0 => {
                if let Some(s) = start.take() {
                    tokens.push(&input[s..idx]);
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(idx);
                }
            }
        }
    }

    if let Some(s) = start {
        tokens.push(&input[s..]);
    }
    tokens
}

fn parse_rgb_channel(s: &str) -> Option<u8> {
    let t = s.trim();
    if let Some(pct) = t.strip_suffix('%') {
        let p = pct.trim().parse::<f32>().ok()?;
        if !p.is_finite() {
            return None;
        }
        Some(((p / 100.0).clamp(0.0, 1.0) * 255.0).round() as u8)
    } else {
        let v = t.parse::<f32>().ok()?;
        if !v.is_finite() {
            return None;
        }
        Some(v.clamp(0.0, 255.0).round() as u8)
    }
}

fn parse_alpha_value(s: &str) -> Option<u8> {
    let t = s.trim();
    if let Some(pct) = t.strip_suffix('%') {
        let p = pct.trim().parse::<f32>().ok()?;
        if !p.is_finite() {
            return None;
        }
        Some(((p / 100.0).clamp(0.0, 1.0) * 255.0).round() as u8)
    } else {
        let a = t.parse::<f32>().ok()?;
        if !a.is_finite() {
            return None;
        }
        Some((a.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

fn hsl_to_rgb_u8(h_deg: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let h = h_deg.rem_euclid(360.0) / 360.0;
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    if s <= 1e-6 {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    }
    let r = (hue_to_rgb(p, q, h + 1.0 / 3.0) * 255.0).round() as u8;
    let g = (hue_to_rgb(p, q, h) * 255.0).round() as u8;
    let b = (hue_to_rgb(p, q, h - 1.0 / 3.0) * 255.0).round() as u8;
    (r, g, b)
}

/// Decodes CSS colors: `#hex`, `rgb(...)`, `rgba(...)`, `hsl(...)`, `hsla(...)`, or named colors.
pub fn parse_color(val: &str) -> Option<Color> {
    let s = val.trim();
    if s.starts_with('#') {
        return Color::parse_hex(s);
    }

    let lower = s.to_ascii_lowercase();

    if (lower.starts_with("rgb(") || lower.starts_with("rgba(")) && lower.ends_with(')') {
        let start = if lower.starts_with("rgba(") { 5 } else { 4 };
        let inner = lower[start..lower.len() - 1].trim();
        if inner.contains(',') {
            let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
            if parts.len() == 3 {
                let r = parse_rgb_channel(parts[0])?;
                let g = parse_rgb_channel(parts[1])?;
                let b = parse_rgb_channel(parts[2])?;
                return Some(Color::new(r, g, b, 255));
            } else if parts.len() == 4 {
                let r = parse_rgb_channel(parts[0])?;
                let g = parse_rgb_channel(parts[1])?;
                let b = parse_rgb_channel(parts[2])?;
                let a = parse_alpha_value(parts[3])?;
                return Some(Color::new(r, g, b, a));
            }
        } else {
            // Modern CSS Color Level 4 syntax: rgb(15 23 42 / 0.85) or rgb(15 23 42)
            let (rgb_part, alpha_part) = match inner.split_once('/') {
                Some((rgb, a)) => (rgb.trim(), Some(a.trim())),
                None => (inner, None),
            };
            let chans: Vec<&str> = rgb_part.split_whitespace().collect();
            if chans.len() == 3 {
                let r = parse_rgb_channel(chans[0])?;
                let g = parse_rgb_channel(chans[1])?;
                let b = parse_rgb_channel(chans[2])?;
                let a = match alpha_part {
                    Some(a_str) => parse_alpha_value(a_str)?,
                    None => 255,
                };
                return Some(Color::new(r, g, b, a));
            }
        }
    }

    if (lower.starts_with("hsl(") || lower.starts_with("hsla(")) && lower.ends_with(')') {
        let start = if lower.starts_with("hsla(") { 5 } else { 4 };
        let inner = lower[start..lower.len() - 1].trim();
        let (hsl_tokens, alpha_str): (Vec<&str>, Option<&str>) = if inner.contains(',') {
            let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
            if parts.len() == 3 {
                (parts, None)
            } else if parts.len() == 4 {
                (parts[..3].to_vec(), Some(parts[3]))
            } else {
                return None;
            }
        } else {
            let (hsl_part, alpha_part) = match inner.split_once('/') {
                Some((hsl, a)) => (hsl.trim(), Some(a.trim())),
                None => (inner, None),
            };
            let parts: Vec<&str> = hsl_part.split_whitespace().collect();
            if parts.len() != 3 {
                return None;
            }
            (parts, alpha_part)
        };
        let h_raw = hsl_tokens[0];
        let h_deg = if let Some(rad) = parse_angle_rad(h_raw) {
            rad.to_degrees()
        } else {
            h_raw.parse::<f32>().ok()?
        };
        let sat = hsl_tokens[1]
            .strip_suffix('%')?
            .trim()
            .parse::<f32>()
            .ok()?
            / 100.0;
        let lig = hsl_tokens[2]
            .strip_suffix('%')?
            .trim()
            .parse::<f32>()
            .ok()?
            / 100.0;
        let a = match alpha_str {
            Some(a_s) => parse_alpha_value(a_s)?,
            None => 255,
        };
        let (r, g, b) = hsl_to_rgb_u8(h_deg, sat, lig);
        return Some(Color::new(r, g, b, a));
    }

    // Common CSS color keywords
    match lower.as_str() {
        "transparent" => Some(Color::TRANSPARENT),
        "black" => Some(Color::BLACK),
        "white" => Some(Color::WHITE),
        "red" => Some(Color::RED),
        "green" => Some(Color::GREEN),
        "blue" => Some(Color::BLUE),
        "gray" | "grey" => Some(Color::new(128, 128, 128, 255)),
        "silver" => Some(Color::new(192, 192, 192, 255)),
        "yellow" => Some(Color::new(255, 255, 0, 255)),
        "cyan" | "aqua" => Some(Color::new(0, 255, 255, 255)),
        "magenta" | "fuchsia" => Some(Color::new(255, 0, 255, 255)),
        "orange" => Some(Color::new(255, 165, 0, 255)),
        _ => None,
    }
}

/// Decodes CSS 4-directional insets shorthand with font-size and root-font-size context.
pub fn parse_edge_insets_with_context(
    val: &str,
    font_size: f32,
    root_font_size: f32,
) -> Option<EdgeInsets<f32>> {
    let parts: Vec<f32> = val
        .split_whitespace()
        .filter_map(|p| match parse_dimension(p) {
            Some(Dimension::Px(px)) => Some(px),
            Some(Dimension::Em(em)) => Some(em * font_size),
            Some(Dimension::Rem(rem)) => Some(rem * root_font_size),
            Some(Dimension::Percent(pct)) => Some(font_size * (pct / 100.0)),
            _ => None,
        })
        .collect();

    match parts.len() {
        1 => Some(EdgeInsets::all(parts[0])),
        2 => Some(EdgeInsets::symmetric(parts[0], parts[1])),
        3 => Some(EdgeInsets::new(parts[0], parts[1], parts[2], parts[1])),
        4 => Some(EdgeInsets::new(parts[0], parts[1], parts[2], parts[3])),
        _ => None,
    }
}

/// Decodes CSS 4-directional insets shorthand with font-size context (e.g. `10px`, `1em 2em`, `10px 20px 30px 40px`).
pub fn parse_edge_insets_with_font_size(val: &str, font_size: f32) -> Option<EdgeInsets<f32>> {
    parse_edge_insets_with_context(val, font_size, 16.0)
}

/// Decodes CSS 4-directional insets shorthand (e.g. `10px`, `10px 20px`, `10px 20px 30px 40px`).
pub fn parse_edge_insets_px(val: &str) -> Option<EdgeInsets<f32>> {
    parse_edge_insets_with_context(val, 16.0, 16.0)
}

/// Parses CSS `text-decoration` or `text-decoration-line`.
pub fn parse_text_decoration(val: &str) -> Option<TextDecoration> {
    match val.trim().to_ascii_lowercase().as_str() {
        "none" => Some(TextDecoration::None),
        "underline" => Some(TextDecoration::Underline),
        "line-through" => Some(TextDecoration::LineThrough),
        "overline" => Some(TextDecoration::Overline),
        _ => None,
    }
}

/// Parses CSS `text-transform`.
pub fn parse_text_transform(val: &str) -> Option<TextTransform> {
    match val.trim().to_ascii_lowercase().as_str() {
        "none" => Some(TextTransform::None),
        "uppercase" => Some(TextTransform::Uppercase),
        "lowercase" => Some(TextTransform::Lowercase),
        "capitalize" => Some(TextTransform::Capitalize),
        _ => None,
    }
}

/// Parses CSS `white-space`.
pub fn parse_white_space(val: &str) -> Option<WhiteSpace> {
    match val.trim().to_ascii_lowercase().as_str() {
        "normal" => Some(WhiteSpace::Normal),
        "nowrap" => Some(WhiteSpace::NoWrap),
        "pre" => Some(WhiteSpace::Pre),
        "pre-wrap" => Some(WhiteSpace::PreWrap),
        "pre-line" => Some(WhiteSpace::PreLine),
        _ => None,
    }
}

/// Parses CSS `vertical-align`.
pub fn parse_vertical_align(val: &str) -> Option<VerticalAlign> {
    match val.trim().to_ascii_lowercase().as_str() {
        "baseline" => Some(VerticalAlign::Baseline),
        "top" => Some(VerticalAlign::Top),
        "middle" => Some(VerticalAlign::Middle),
        "bottom" => Some(VerticalAlign::Bottom),
        "text-top" => Some(VerticalAlign::TextTop),
        "text-bottom" => Some(VerticalAlign::TextBottom),
        "sub" => Some(VerticalAlign::Sub),
        "super" => Some(VerticalAlign::Super),
        _ => None,
    }
}

/// Parses CSS `cursor`.
pub fn parse_cursor(val: &str) -> Option<Cursor> {
    match val.trim().to_ascii_lowercase().as_str() {
        "default" | "auto" => Some(Cursor::Default),
        "pointer" => Some(Cursor::Pointer),
        "text" => Some(Cursor::Text),
        "move" => Some(Cursor::Move),
        "not-allowed" => Some(Cursor::NotAllowed),
        "crosshair" => Some(Cursor::Crosshair),
        "grab" => Some(Cursor::Grab),
        "grabbing" => Some(Cursor::Grabbing),
        "col-resize" => Some(Cursor::ColResize),
        "row-resize" => Some(Cursor::RowResize),
        "ns-resize" => Some(Cursor::NsResize),
        "ew-resize" => Some(Cursor::EwResize),
        "nwse-resize" => Some(Cursor::NwseResize),
        "nesw-resize" => Some(Cursor::NeswResize),
        "n-resize" => Some(Cursor::NResize),
        "s-resize" => Some(Cursor::SResize),
        "e-resize" => Some(Cursor::EResize),
        "w-resize" => Some(Cursor::WResize),
        "ne-resize" => Some(Cursor::NeResize),
        "nw-resize" => Some(Cursor::NwResize),
        "se-resize" => Some(Cursor::SeResize),
        "sw-resize" => Some(Cursor::SwResize),
        "wait" => Some(Cursor::Wait),
        "help" => Some(Cursor::Help),
        "none" => Some(Cursor::None),
        _ => None,
    }
}

/// Parses CSS `user-select`.
pub fn parse_user_select(val: &str) -> Option<UserSelect> {
    match val.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(UserSelect::Auto),
        "none" => Some(UserSelect::None),
        "text" => Some(UserSelect::Text),
        "all" => Some(UserSelect::All),
        _ => None,
    }
}

/// Parses CSS `pointer-events`.
pub fn parse_pointer_events(val: &str) -> Option<PointerEvents> {
    match val.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(PointerEvents::Auto),
        "none" => Some(PointerEvents::None),
        _ => None,
    }
}

/// Parses CSS `visibility`.
pub fn parse_visibility(val: &str) -> Option<Visibility> {
    match val.trim().to_ascii_lowercase().as_str() {
        "visible" => Some(Visibility::Visible),
        "hidden" => Some(Visibility::Hidden),
        "collapse" => Some(Visibility::Collapse),
        _ => None,
    }
}

/// Parses CSS `border-style`.
pub fn parse_border_style(val: &str) -> Option<BorderStyle> {
    match val.trim().to_ascii_lowercase().as_str() {
        "solid" => Some(BorderStyle::Solid),
        "dashed" => Some(BorderStyle::Dashed),
        "dotted" => Some(BorderStyle::Dotted),
        "double" => Some(BorderStyle::Double),
        "none" => Some(BorderStyle::None),
        "hidden" => Some(BorderStyle::Hidden),
        _ => None,
    }
}

/// Parses CSS `aspect-ratio` (e.g., `16 / 9`, `16/9`, `1.5`, `1`).
pub fn parse_aspect_ratio(val: &str) -> Option<f32> {
    let s = val.trim();
    if let Some((w, h)) = s.split_once('/') {
        let width = w.trim().parse::<f32>().ok()?;
        let height = h.trim().parse::<f32>().ok()?;
        if height > 0.0 {
            Some(width / height)
        } else {
            None
        }
    } else if let Ok(val) = s.parse::<f32>() {
        if val > 0.0 {
            Some(val)
        } else {
            None
        }
    } else {
        None
    }
}

/// Splits a CSS value string by commas that are outside of parentheses (e.g. for comma-separated box-shadows or gradients).
pub fn split_comma_outside_parens(val: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut paren_depth = 0;
    let mut start = 0;

    for (i, ch) in val.char_indices() {
        match ch {
            '(' => paren_depth += 1,
            ')' => {
                if paren_depth > 0 {
                    paren_depth -= 1;
                }
            }
            ',' if paren_depth == 0 => {
                let trimmed = val[start..i].trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed);
                }
                start = i + 1;
            }
            _ => {}
        }
    }

    let tail = val[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }

    parts
}

/// Parses a CSS time string into milliseconds (e.g. `200ms`, `0.3s`, `0`).
pub fn parse_time_ms(val: &str) -> Option<f32> {
    let s = val.trim().to_ascii_lowercase();
    if let Some(ms) = s.strip_suffix("ms") {
        ms.trim().parse::<f32>().ok()
    } else if let Some(sec) = s.strip_suffix('s') {
        sec.trim().parse::<f32>().map(|s| s * 1000.0).ok()
    } else if let Ok(n) = s.parse::<f32>() {
        if n == 0.0 {
            Some(0.0)
        } else {
            None
        }
    } else {
        None
    }
}

/// Splits a CSS value string by top-level commas, respecting parentheses.
pub fn split_comma_separated(s: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut depth: usize = 0;

    for c in s.chars() {
        if c == '(' {
            depth += 1;
            current.push(c);
        } else if c == ')' {
            depth = depth.saturating_sub(1);
            current.push(c);
        } else if c == ',' && depth == 0 {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                items.push(trimmed.to_string());
            }
            current = String::new();
        } else {
            current.push(c);
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        items.push(trimmed.to_string());
    }
    items
}

/// Parses a CSS angle string into radians (e.g. `45deg`, `0.5rad`, `1turn`, `100grad`, `0`).
pub fn parse_angle_rad(val: &str) -> Option<f32> {
    let s = val.trim().to_ascii_lowercase();
    if let Some(deg) = s.strip_suffix("deg") {
        deg.trim().parse::<f32>().map(|d| d.to_radians()).ok()
    } else if let Some(rad) = s.strip_suffix("rad") {
        rad.trim().parse::<f32>().ok()
    } else if let Some(turn) = s.strip_suffix("turn") {
        turn.trim()
            .parse::<f32>()
            .map(|t| t * 2.0 * std::f32::consts::PI)
            .ok()
    } else if let Some(grad) = s.strip_suffix("grad") {
        grad.trim()
            .parse::<f32>()
            .map(|g| g * (std::f32::consts::PI / 200.0))
            .ok()
    } else if let Ok(n) = s.parse::<f32>() {
        if n == 0.0 {
            Some(0.0)
        } else {
            None
        }
    } else {
        None
    }
}
