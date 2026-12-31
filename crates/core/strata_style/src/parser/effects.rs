//! CSS `box-shadow`, gradient, `filter`/`backdrop-filter`, and `clip-path` parsing.

use crate::types::{BoxShadow, Color, ColorStop, Dimension, Gradient};

use super::values::{
    parse_color, parse_dimension, split_comma_outside_parens, split_whitespace_outside_parens,
};

/// Parses CSS `box-shadow` property containing one or more comma-separated shadow definitions.
pub fn parse_box_shadow(val: &str) -> Vec<BoxShadow> {
    let trimmed = val.trim();
    if trimmed.eq_ignore_ascii_case("none") || trimmed.is_empty() {
        return Vec::new();
    }

    let mut shadows = Vec::new();
    for shadow_str in split_comma_outside_parens(trimmed) {
        if let Some(shadow) = parse_single_box_shadow(shadow_str) {
            shadows.push(shadow);
        }
    }

    shadows
}

fn parse_single_box_shadow(s: &str) -> Option<BoxShadow> {
    let mut tokens = Vec::new();
    let mut paren_depth = 0;
    let mut start = 0;

    for (i, ch) in s.char_indices() {
        match ch {
            '(' => paren_depth += 1,
            ')' => {
                if paren_depth > 0 {
                    paren_depth -= 1;
                }
            }
            ' ' | '\t' | '\n' | '\r' if paren_depth == 0 => {
                let tok = s[start..i].trim();
                if !tok.is_empty() {
                    tokens.push(tok);
                }
                start = i + ch.len_utf8();
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        tokens.push(tail);
    }

    if tokens.is_empty() {
        return None;
    }

    let mut inset = false;
    let mut lengths = Vec::new();
    let mut color = None;

    for tok in tokens {
        if tok.eq_ignore_ascii_case("inset") {
            inset = true;
        } else if let Some(c) = parse_color(tok) {
            color = Some(c);
        } else if let Some(dim) = parse_dimension(tok) {
            let px = match dim {
                Dimension::Px(p) => p,
                Dimension::Em(em) => em * 16.0,
                Dimension::Rem(rem) => rem * 16.0,
                _ => 0.0,
            };
            lengths.push(px);
        }
    }

    if lengths.len() < 2 {
        return None;
    }

    let offset_x = lengths[0];
    let offset_y = lengths[1];
    let blur_radius = if lengths.len() >= 3 {
        lengths[2].max(0.0)
    } else {
        0.0
    };
    let spread_radius = if lengths.len() >= 4 { lengths[3] } else { 0.0 };
    let color = color.unwrap_or(Color::BLACK);

    Some(BoxShadow {
        offset_x,
        offset_y,
        blur_radius,
        spread_radius,
        color,
        inset,
    })
}

/// Parses CSS `linear-gradient(...)`, `radial-gradient(...)`, or `conic-gradient(...)`.
pub fn parse_gradient(val: &str) -> Option<Gradient> {
    let s = val.trim();
    if let Some(inner) = s
        .strip_prefix("linear-gradient(")
        .and_then(|t| t.strip_suffix(')'))
    {
        parse_linear_gradient_body(inner)
    } else if let Some(inner) = s
        .strip_prefix("radial-gradient(")
        .and_then(|t| t.strip_suffix(')'))
    {
        parse_radial_gradient_body(inner)
    } else if let Some(inner) = s
        .strip_prefix("conic-gradient(")
        .and_then(|t| t.strip_suffix(')'))
    {
        parse_conic_gradient_body(inner)
    } else {
        None
    }
}

fn parse_linear_gradient_body(inner: &str) -> Option<Gradient> {
    let parts = split_comma_outside_parens(inner);
    if parts.is_empty() {
        return None;
    }

    let mut angle_deg = 180.0f32; // Default: to bottom
    let mut stop_start_idx = 0;

    let first = parts[0].trim();
    if let Some(angle) = parse_gradient_angle_or_direction(first) {
        angle_deg = angle;
        stop_start_idx = 1;
    }

    let mut stops = Vec::new();
    for &part in &parts[stop_start_idx..] {
        if let Some(stop) = parse_color_stop(part) {
            stops.push(stop);
        }
    }

    if stops.len() < 2 {
        return None;
    }

    Some(Gradient::Linear { angle_deg, stops })
}

fn parse_radial_gradient_body(inner: &str) -> Option<Gradient> {
    let parts = split_comma_outside_parens(inner);
    if parts.is_empty() {
        return None;
    }

    let mut center = (0.5f32, 0.5f32);
    let mut stop_start_idx = 0;

    let first = parts[0].trim();
    if first.starts_with("circle")
        || first.starts_with("ellipse")
        || first.starts_with("at ")
        || first.contains(" at ")
        || first.starts_with("closest-")
        || first.starts_with("farthest-")
    {
        if let Some(at_idx) = first.find("at ") {
            let pos_str = &first[at_idx + 3..].trim();
            center = parse_position_pair(pos_str);
        }
        stop_start_idx = 1;
    }

    let mut stops = Vec::new();
    for &part in &parts[stop_start_idx..] {
        if let Some(stop) = parse_color_stop(part) {
            stops.push(stop);
        }
    }

    if stops.len() < 2 {
        return None;
    }

    Some(Gradient::Radial { center, stops })
}

fn parse_conic_gradient_body(inner: &str) -> Option<Gradient> {
    let parts = split_comma_outside_parens(inner);
    if parts.is_empty() {
        return None;
    }

    let mut angle_deg = 0.0f32;
    let mut center = (0.5f32, 0.5f32);
    let mut stop_start_idx = 0;

    let first = parts[0].trim();
    if first.starts_with("from ") || first.starts_with("at ") {
        if let Some(from_idx) = first.find("from ") {
            let rem = &first[from_idx + 5..];
            let angle_token = rem.split_whitespace().next().unwrap_or("");
            if let Some(a) = parse_gradient_angle(angle_token) {
                angle_deg = a;
            }
        }
        if let Some(at_idx) = first.find("at ") {
            let pos_str = &first[at_idx + 3..].trim();
            center = parse_position_pair(pos_str);
        }
        stop_start_idx = 1;
    }

    let mut stops = Vec::new();
    for &part in &parts[stop_start_idx..] {
        if let Some(stop) = parse_color_stop(part) {
            stops.push(stop);
        }
    }

    if stops.len() < 2 {
        return None;
    }

    Some(Gradient::Conic {
        angle_deg,
        center,
        stops,
    })
}

fn parse_gradient_angle_or_direction(s: &str) -> Option<f32> {
    let lower = s.to_ascii_lowercase();
    match lower.as_str() {
        "to top" => Some(0.0),
        "to right" => Some(90.0),
        "to bottom" => Some(180.0),
        "to left" => Some(270.0),
        "to top right" | "to right top" => Some(45.0),
        "to bottom right" | "to right bottom" => Some(135.0),
        "to bottom left" | "to left bottom" => Some(225.0),
        "to top left" | "to left top" => Some(315.0),
        _ => parse_gradient_angle(&lower),
    }
}

fn parse_gradient_angle(s: &str) -> Option<f32> {
    if let Some(deg) = s.strip_suffix("deg") {
        deg.trim().parse::<f32>().ok()
    } else if let Some(rad) = s.strip_suffix("rad") {
        rad.trim().parse::<f32>().ok().map(|r| r.to_degrees())
    } else if let Some(turn) = s.strip_suffix("turn") {
        turn.trim().parse::<f32>().ok().map(|t| t * 360.0)
    } else {
        None
    }
}

fn parse_position_pair(s: &str) -> (f32, f32) {
    let tokens: Vec<&str> = s.split_whitespace().collect();
    if tokens.is_empty() {
        return (0.5, 0.5);
    }
    let x = match tokens[0] {
        "left" => 0.0,
        "center" => 0.5,
        "right" => 1.0,
        other => {
            if let Some(p) = other.strip_suffix('%').and_then(|t| t.parse::<f32>().ok()) {
                p / 100.0
            } else {
                0.5
            }
        }
    };
    let y = if tokens.len() >= 2 {
        match tokens[1] {
            "top" => 0.0,
            "center" => 0.5,
            "bottom" => 1.0,
            other => {
                if let Some(p) = other.strip_suffix('%').and_then(|t| t.parse::<f32>().ok()) {
                    p / 100.0
                } else {
                    0.5
                }
            }
        }
    } else {
        0.5
    };
    (x, y)
}

fn parse_color_stop(part: &str) -> Option<ColorStop> {
    let tokens = split_whitespace_outside_parens(part);
    if tokens.is_empty() {
        return None;
    }

    let mut color = None;
    let mut position = None;

    for tok in tokens {
        if let Some(c) = parse_color(tok) {
            color = Some(c);
        } else if let Some(pct) = tok.strip_suffix('%').and_then(|t| t.parse::<f32>().ok()) {
            position = Some((pct / 100.0).clamp(0.0, 1.0));
        } else if let Some(Dimension::Percent(p)) = parse_dimension(tok) {
            position = Some((p / 100.0).clamp(0.0, 1.0));
        }
    }

    color.map(|c| ColorStop { color: c, position })
}

/// Parses CSS `filter` and `backdrop-filter` function lists (e.g., `blur(8px) brightness(1.2)`).
pub fn parse_filter_list(val: &str) -> Option<crate::effects::BackdropFilter> {
    let s = val.trim();
    if s.eq_ignore_ascii_case("none") || s.is_empty() {
        return None;
    }

    let mut ops = Vec::new();
    let mut paren_depth = 0;
    let mut start = 0;
    let mut tokens = Vec::new();

    for (i, ch) in s.char_indices() {
        match ch {
            '(' => paren_depth += 1,
            ')' => {
                if paren_depth > 0 {
                    paren_depth -= 1;
                }
            }
            ' ' | '\t' if paren_depth == 0 => {
                let tok = s[start..i].trim();
                if !tok.is_empty() {
                    tokens.push(tok);
                }
                start = i + ch.len_utf8();
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        tokens.push(tail);
    }

    for tok in tokens {
        if let Some(open) = tok.find('(') {
            if let Some(close) = tok.rfind(')') {
                let name = tok[..open].trim().to_ascii_lowercase();
                let arg = tok[open + 1..close].trim();
                match name.as_str() {
                    "blur" => {
                        if let Some(dim) = parse_dimension(arg) {
                            let px = match dim {
                                Dimension::Px(p) => p,
                                Dimension::Em(em) => em * 16.0,
                                Dimension::Rem(rem) => rem * 16.0,
                                _ => 0.0,
                            };
                            ops.push(crate::effects::FilterOp::Blur(px));
                        }
                    }
                    "brightness" => {
                        if let Ok(v) = arg.parse::<f32>() {
                            ops.push(crate::effects::FilterOp::Brightness(v));
                        } else if let Some(pct) =
                            arg.strip_suffix('%').and_then(|t| t.parse::<f32>().ok())
                        {
                            ops.push(crate::effects::FilterOp::Brightness(pct / 100.0));
                        }
                    }
                    "contrast" => {
                        if let Ok(v) = arg.parse::<f32>() {
                            ops.push(crate::effects::FilterOp::Contrast(v));
                        } else if let Some(pct) =
                            arg.strip_suffix('%').and_then(|t| t.parse::<f32>().ok())
                        {
                            ops.push(crate::effects::FilterOp::Contrast(pct / 100.0));
                        }
                    }
                    "grayscale" => {
                        if let Ok(v) = arg.parse::<f32>() {
                            ops.push(crate::effects::FilterOp::Grayscale(v));
                        } else if let Some(pct) =
                            arg.strip_suffix('%').and_then(|t| t.parse::<f32>().ok())
                        {
                            ops.push(crate::effects::FilterOp::Grayscale(pct / 100.0));
                        }
                    }
                    "invert" => {
                        if let Ok(v) = arg.parse::<f32>() {
                            ops.push(crate::effects::FilterOp::Invert(v));
                        } else if let Some(pct) =
                            arg.strip_suffix('%').and_then(|t| t.parse::<f32>().ok())
                        {
                            ops.push(crate::effects::FilterOp::Invert(pct / 100.0));
                        }
                    }
                    "opacity" => {
                        if let Ok(v) = arg.parse::<f32>() {
                            ops.push(crate::effects::FilterOp::Opacity(v));
                        } else if let Some(pct) =
                            arg.strip_suffix('%').and_then(|t| t.parse::<f32>().ok())
                        {
                            ops.push(crate::effects::FilterOp::Opacity(pct / 100.0));
                        }
                    }
                    "saturate" => {
                        if let Ok(v) = arg.parse::<f32>() {
                            ops.push(crate::effects::FilterOp::Saturate(v));
                        } else if let Some(pct) =
                            arg.strip_suffix('%').and_then(|t| t.parse::<f32>().ok())
                        {
                            ops.push(crate::effects::FilterOp::Saturate(pct / 100.0));
                        }
                    }
                    "sepia" => {
                        if let Ok(v) = arg.parse::<f32>() {
                            ops.push(crate::effects::FilterOp::Sepia(v));
                        } else if let Some(pct) =
                            arg.strip_suffix('%').and_then(|t| t.parse::<f32>().ok())
                        {
                            ops.push(crate::effects::FilterOp::Sepia(pct / 100.0));
                        }
                    }
                    "hue-rotate" => {
                        let arg_lower = arg.to_ascii_lowercase();
                        let deg = if let Some(d) = arg_lower.strip_suffix("deg") {
                            d.trim().parse::<f32>().unwrap_or(0.0)
                        } else if let Some(rad) = arg_lower.strip_suffix("rad") {
                            rad.trim().parse::<f32>().unwrap_or(0.0)
                                * (180.0 / std::f32::consts::PI)
                        } else if let Some(turn) = arg_lower.strip_suffix("turn") {
                            turn.trim().parse::<f32>().unwrap_or(0.0) * 360.0
                        } else {
                            arg_lower.parse::<f32>().unwrap_or(0.0)
                        };
                        ops.push(crate::effects::FilterOp::HueRotate(deg));
                    }
                    "drop-shadow" => {
                        if let Some(ds) = parse_filter_drop_shadow(arg) {
                            ops.push(ds);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    if ops.is_empty() {
        None
    } else {
        Some(crate::effects::BackdropFilter::new(ops))
    }
}

/// Helper parsing drop-shadow arguments inside filter functions.
fn parse_filter_drop_shadow(arg: &str) -> Option<crate::effects::FilterOp> {
    let tokens: Vec<&str> = arg.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    let mut lengths = Vec::new();
    let mut color = None;

    for tok in tokens {
        if let Some(dim) = parse_dimension(tok) {
            let px = match dim {
                Dimension::Px(p) => p,
                Dimension::Em(em) => em * 16.0,
                Dimension::Rem(rem) => rem * 16.0,
                _ => 0.0,
            };
            lengths.push(px);
        } else if let Some(c) = parse_color(tok) {
            color = Some(c);
        }
    }

    if lengths.len() < 2 {
        return None;
    }

    let offset_x = lengths[0];
    let offset_y = lengths[1];
    let blur_radius = if lengths.len() >= 3 { lengths[2] } else { 0.0 };
    let color = color.unwrap_or(Color::BLACK);

    Some(crate::effects::FilterOp::DropShadow {
        offset_x,
        offset_y,
        blur_radius,
        color,
    })
}

/// Parses CSS `clip-path` property values into `ClipPath`.
pub fn parse_clip_path(val: &str) -> Option<crate::effects::ClipPath> {
    let s = val.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("none") {
        return Some(crate::effects::ClipPath::None);
    }

    let open = s.find('(')?;
    let close = s.rfind(')')?;
    if close <= open {
        return None;
    }

    let func_name = s[..open].trim().to_ascii_lowercase();
    let arg = s[open + 1..close].trim();

    match func_name.as_str() {
        "inset" => Some(parse_clip_inset(arg)),
        "circle" => Some(parse_clip_circle(arg)),
        "ellipse" => Some(parse_clip_ellipse(arg)),
        "polygon" => parse_clip_polygon(arg),
        "path" => {
            let unquoted = arg.trim_matches(|c| c == '\'' || c == '"').trim();
            Some(crate::effects::ClipPath::Path(unquoted.to_string()))
        }
        _ => None,
    }
}

fn parse_clip_inset(arg: &str) -> crate::effects::ClipPath {
    let mut parts = arg.split("round");
    let insets_part = parts.next().unwrap_or("").trim();
    let round_part = parts.next().map(|r| r.trim());

    let inset_tokens: Vec<f32> = insets_part
        .split_whitespace()
        .filter_map(|t| match parse_dimension(t) {
            Some(Dimension::Px(p)) => Some(p),
            Some(Dimension::Em(em)) => Some(em * 16.0),
            Some(Dimension::Rem(rem)) => Some(rem * 16.0),
            _ => t.parse::<f32>().ok(),
        })
        .collect();

    let (top, right, bottom, left) = match inset_tokens.len() {
        1 => (
            inset_tokens[0],
            inset_tokens[0],
            inset_tokens[0],
            inset_tokens[0],
        ),
        2 => (
            inset_tokens[0],
            inset_tokens[1],
            inset_tokens[0],
            inset_tokens[1],
        ),
        3 => (
            inset_tokens[0],
            inset_tokens[1],
            inset_tokens[2],
            inset_tokens[1],
        ),
        4 => (
            inset_tokens[0],
            inset_tokens[1],
            inset_tokens[2],
            inset_tokens[3],
        ),
        _ => (0.0, 0.0, 0.0, 0.0),
    };

    let border_radius = if let Some(rp) = round_part {
        rp.split_whitespace()
            .next()
            .and_then(|t| match parse_dimension(t) {
                Some(Dimension::Px(p)) => Some(p),
                Some(Dimension::Em(em)) => Some(em * 16.0),
                Some(Dimension::Rem(rem)) => Some(rem * 16.0),
                _ => t.parse::<f32>().ok(),
            })
            .unwrap_or(0.0)
    } else {
        0.0
    };

    crate::effects::ClipPath::Inset {
        top,
        right,
        bottom,
        left,
        border_radius,
    }
}

fn parse_clip_circle(arg: &str) -> crate::effects::ClipPath {
    let mut radius = 50.0f32;
    let mut center_x = 50.0f32;
    let mut center_y = 50.0f32;

    if let Some(at_idx) = arg.to_ascii_lowercase().find(" at ") {
        let r_part = arg[..at_idx].trim();
        let center_part = arg[at_idx + 4..].trim();
        if let Some(r) = parse_dimension(r_part) {
            radius = match r {
                Dimension::Px(p) => p,
                _ => 50.0,
            };
        }
        let c_tokens: Vec<&str> = center_part.split_whitespace().collect();
        if c_tokens.len() >= 2 {
            if let Some(cx) = parse_dimension(c_tokens[0]) {
                center_x = match cx {
                    Dimension::Px(p) => p,
                    _ => 50.0,
                };
            }
            if let Some(cy) = parse_dimension(c_tokens[1]) {
                center_y = match cy {
                    Dimension::Px(p) => p,
                    _ => 50.0,
                };
            }
        }
    } else if !arg.is_empty() {
        if let Some(r) = parse_dimension(arg) {
            radius = match r {
                Dimension::Px(p) => p,
                _ => 50.0,
            };
        }
    }

    crate::effects::ClipPath::Circle {
        radius,
        center_x,
        center_y,
    }
}

fn parse_clip_ellipse(arg: &str) -> crate::effects::ClipPath {
    let mut radius_x = 50.0f32;
    let mut radius_y = 50.0f32;
    let mut center_x = 50.0f32;
    let mut center_y = 50.0f32;

    if let Some(at_idx) = arg.to_ascii_lowercase().find(" at ") {
        let r_part = arg[..at_idx].trim();
        let center_part = arg[at_idx + 4..].trim();
        let r_tokens: Vec<&str> = r_part.split_whitespace().collect();
        if r_tokens.len() >= 2 {
            if let Some(rx) = parse_dimension(r_tokens[0]) {
                radius_x = match rx {
                    Dimension::Px(p) => p,
                    _ => 50.0,
                };
            }
            if let Some(ry) = parse_dimension(r_tokens[1]) {
                radius_y = match ry {
                    Dimension::Px(p) => p,
                    _ => 50.0,
                };
            }
        }
        let c_tokens: Vec<&str> = center_part.split_whitespace().collect();
        if c_tokens.len() >= 2 {
            if let Some(cx) = parse_dimension(c_tokens[0]) {
                center_x = match cx {
                    Dimension::Px(p) => p,
                    _ => 50.0,
                };
            }
            if let Some(cy) = parse_dimension(c_tokens[1]) {
                center_y = match cy {
                    Dimension::Px(p) => p,
                    _ => 50.0,
                };
            }
        }
    } else if !arg.is_empty() {
        let r_tokens: Vec<&str> = arg.split_whitespace().collect();
        if r_tokens.len() >= 2 {
            if let Some(rx) = parse_dimension(r_tokens[0]) {
                radius_x = match rx {
                    Dimension::Px(p) => p,
                    _ => 50.0,
                };
            }
            if let Some(ry) = parse_dimension(r_tokens[1]) {
                radius_y = match ry {
                    Dimension::Px(p) => p,
                    _ => 50.0,
                };
            }
        }
    }

    crate::effects::ClipPath::Ellipse {
        radius_x,
        radius_y,
        center_x,
        center_y,
    }
}

fn parse_clip_polygon(arg: &str) -> Option<crate::effects::ClipPath> {
    let mut vertices = Vec::new();
    for pair in arg.split(',') {
        let pt_str = pair.trim();
        let coords: Vec<&str> = pt_str.split_whitespace().collect();
        if coords.len() >= 2 {
            let x = parse_dimension(coords[0])
                .map(|d| match d {
                    Dimension::Px(p) => p,
                    Dimension::Percent(pct) => pct,
                    _ => 0.0,
                })
                .unwrap_or(0.0);
            let y = parse_dimension(coords[1])
                .map(|d| match d {
                    Dimension::Px(p) => p,
                    Dimension::Percent(pct) => pct,
                    _ => 0.0,
                })
                .unwrap_or(0.0);
            vertices.push(strata_primitives::geom::Point::new(x, y));
        }
    }
    if vertices.is_empty() {
        None
    } else {
        Some(crate::effects::ClipPath::Polygon(vertices))
    }
}
