//! CSS 2D/3D transform operations, transform-origin, transform-style, and backface-visibility parsing.

use crate::types::{BackfaceVisibility, Dimension, TransformOp, TransformOrigin, TransformStyle};

use super::stylesheet::skip_whitespace;
use super::values::{parse_angle_rad, parse_dimension};

/// Parses an individual CSS transform function (e.g. `rotate(45deg)` or `translate(10px, 20px)`).
pub fn parse_transform_op(func_name: &str, args_str: &str) -> Option<TransformOp> {
    let parts: Vec<&str> = args_str.split(',').map(|s| s.trim()).collect();
    match func_name {
        "translate" => {
            if parts.is_empty() {
                return None;
            }
            let dx = parse_dimension(parts[0])?;
            let dy = if parts.len() > 1 {
                parse_dimension(parts[1])?
            } else {
                Dimension::Px(0.0)
            };
            Some(TransformOp::Translate(dx, dy))
        }
        "translatex" => {
            let dx = parse_dimension(parts.first()?)?;
            Some(TransformOp::Translate(dx, Dimension::Px(0.0)))
        }
        "translatey" => {
            let dy = parse_dimension(parts.first()?)?;
            Some(TransformOp::Translate(Dimension::Px(0.0), dy))
        }
        "translatez" => {
            let dz = parse_dimension(parts.first()?)?;
            Some(TransformOp::Translate3d(
                Dimension::Px(0.0),
                Dimension::Px(0.0),
                dz,
            ))
        }
        "translate3d" => {
            if parts.len() < 3 {
                return None;
            }
            let dx = parse_dimension(parts[0])?;
            let dy = parse_dimension(parts[1])?;
            let dz = parse_dimension(parts[2])?;
            Some(TransformOp::Translate3d(dx, dy, dz))
        }
        "scale" => {
            if parts.is_empty() {
                return None;
            }
            let sx = parts[0].parse::<f32>().ok()?;
            let sy = if parts.len() > 1 {
                parts[1].parse::<f32>().ok()?
            } else {
                sx
            };
            Some(TransformOp::Scale(sx, sy))
        }
        "scalex" => {
            let sx = parts.first()?.parse::<f32>().ok()?;
            Some(TransformOp::Scale(sx, 1.0))
        }
        "scaley" => {
            let sy = parts.first()?.parse::<f32>().ok()?;
            Some(TransformOp::Scale(1.0, sy))
        }
        "scalez" => {
            let sz = parts.first()?.parse::<f32>().ok()?;
            Some(TransformOp::Scale3d(1.0, 1.0, sz))
        }
        "scale3d" => {
            if parts.len() < 3 {
                return None;
            }
            let sx = parts[0].parse::<f32>().ok()?;
            let sy = parts[1].parse::<f32>().ok()?;
            let sz = parts[2].parse::<f32>().ok()?;
            Some(TransformOp::Scale3d(sx, sy, sz))
        }
        "rotate" => {
            let rad = parse_angle_rad(parts.first()?)?;
            Some(TransformOp::Rotate(rad))
        }
        "rotatez" => {
            let rad = parse_angle_rad(parts.first()?)?;
            Some(TransformOp::RotateZ(rad))
        }
        "rotatex" => {
            let rad = parse_angle_rad(parts.first()?)?;
            Some(TransformOp::RotateX(rad))
        }
        "rotatey" => {
            let rad = parse_angle_rad(parts.first()?)?;
            Some(TransformOp::RotateY(rad))
        }
        "rotate3d" => {
            if parts.len() < 4 {
                return None;
            }
            let x = parts[0].parse::<f32>().ok()?;
            let y = parts[1].parse::<f32>().ok()?;
            let z = parts[2].parse::<f32>().ok()?;
            let rad = parse_angle_rad(parts[3])?;
            Some(TransformOp::Rotate3d(x, y, z, rad))
        }
        "skew" => {
            if parts.is_empty() {
                return None;
            }
            let ax = parse_angle_rad(parts[0])?;
            let ay = if parts.len() > 1 {
                parse_angle_rad(parts[1])?
            } else {
                0.0
            };
            Some(TransformOp::Skew(ax, ay))
        }
        "skewx" => {
            let ax = parse_angle_rad(parts.first()?)?;
            Some(TransformOp::Skew(ax, 0.0))
        }
        "skewy" => {
            let ay = parse_angle_rad(parts.first()?)?;
            Some(TransformOp::Skew(0.0, ay))
        }
        "perspective" => {
            let d = match parse_dimension(parts.first()?)? {
                Dimension::Px(px) => px,
                Dimension::Rem(rem) => rem * 16.0,
                Dimension::Em(em) => em * 16.0,
                _ => return None,
            };
            Some(TransformOp::Perspective(d))
        }
        "matrix" => {
            if parts.len() < 6 {
                return None;
            }
            let mut m = [0.0f32; 6];
            for i in 0..6 {
                m[i] = parts[i].parse::<f32>().ok()?;
            }
            Some(TransformOp::Matrix(m))
        }
        "matrix3d" => {
            if parts.len() < 16 {
                return None;
            }
            let mut m = [0.0f32; 16];
            for i in 0..16 {
                m[i] = parts[i].parse::<f32>().ok()?;
            }
            Some(TransformOp::Matrix3d(m))
        }
        _ => None,
    }
}

/// Parses a complete CSS `transform` property value into a list of `TransformOp`s.
pub fn parse_transform_list(val: &str) -> Vec<TransformOp> {
    let trimmed = val.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return Vec::new();
    }

    let mut ops = Vec::new();
    let mut chars = trimmed.chars().peekable();

    while chars.peek().is_some() {
        skip_whitespace(&mut chars);
        if chars.peek().is_none() {
            break;
        }

        // Read function name up to '('
        let mut name = String::new();
        while let Some(&c) = chars.peek() {
            if c == '(' {
                chars.next();
                break;
            }
            if c.is_whitespace() {
                chars.next();
                continue;
            }
            name.push(c);
            chars.next();
        }

        if name.is_empty() {
            break;
        }

        // Read arguments up to ')'
        let mut args = String::new();
        let mut depth = 1;
        for c in chars.by_ref() {
            if c == '(' {
                depth += 1;
                args.push(c);
            } else if c == ')' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                args.push(c);
            } else {
                args.push(c);
            }
        }

        let func_lower = name.trim().to_ascii_lowercase();
        if let Some(op) = parse_transform_op(&func_lower, &args) {
            ops.push(op);
        }
    }

    ops
}

/// Parses a CSS `transform-origin` property string.
pub fn parse_transform_origin(val: &str) -> Option<TransformOrigin> {
    let parts: Vec<&str> = val.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }

    let (x, y) = if parts.len() == 1 {
        let p = parts[0].to_ascii_lowercase();
        match p.as_str() {
            "top" => (
                Some(Dimension::Percent(50.0)),
                Some(Dimension::Percent(0.0)),
            ),
            "bottom" => (
                Some(Dimension::Percent(50.0)),
                Some(Dimension::Percent(100.0)),
            ),
            "left" => (
                Some(Dimension::Percent(0.0)),
                Some(Dimension::Percent(50.0)),
            ),
            "right" => (
                Some(Dimension::Percent(100.0)),
                Some(Dimension::Percent(50.0)),
            ),
            "center" => (
                Some(Dimension::Percent(50.0)),
                Some(Dimension::Percent(50.0)),
            ),
            _ => {
                let d = parse_dimension(parts[0])?;
                (Some(d), Some(Dimension::Percent(50.0)))
            }
        }
    } else {
        let p0 = parts[0].to_ascii_lowercase();
        let p1 = parts[1].to_ascii_lowercase();

        if p0 == "top" || p0 == "bottom" {
            let y_val = if p0 == "top" {
                Dimension::Percent(0.0)
            } else {
                Dimension::Percent(100.0)
            };
            let x_val = match p1.as_str() {
                "left" => Some(Dimension::Percent(0.0)),
                "right" => Some(Dimension::Percent(100.0)),
                "center" => Some(Dimension::Percent(50.0)),
                _ => parse_dimension(parts[1]),
            };
            (x_val, Some(y_val))
        } else if p1 == "top" || p1 == "bottom" {
            let y_val = if p1 == "top" {
                Dimension::Percent(0.0)
            } else {
                Dimension::Percent(100.0)
            };
            let x_val = match p0.as_str() {
                "left" => Some(Dimension::Percent(0.0)),
                "right" => Some(Dimension::Percent(100.0)),
                "center" => Some(Dimension::Percent(50.0)),
                _ => parse_dimension(parts[0]),
            };
            (x_val, Some(y_val))
        } else {
            let x_val = match p0.as_str() {
                "left" => Some(Dimension::Percent(0.0)),
                "right" => Some(Dimension::Percent(100.0)),
                "center" => Some(Dimension::Percent(50.0)),
                _ => parse_dimension(parts[0]),
            };
            let y_val = match p1.as_str() {
                "top" => Some(Dimension::Percent(0.0)),
                "bottom" => Some(Dimension::Percent(100.0)),
                "center" => Some(Dimension::Percent(50.0)),
                _ => parse_dimension(parts[1]),
            };
            (x_val, y_val)
        }
    };

    let z = if parts.len() > 2 {
        match parse_dimension(parts[2]) {
            Some(Dimension::Px(px)) => px,
            _ => 0.0,
        }
    } else {
        0.0
    };

    Some(TransformOrigin {
        x: x.unwrap_or(Dimension::Percent(50.0)),
        y: y.unwrap_or(Dimension::Percent(50.0)),
        z,
    })
}

/// Parses a CSS `transform-style` property string.
pub fn parse_transform_style(val: &str) -> Option<TransformStyle> {
    match val.trim().to_ascii_lowercase().as_str() {
        "flat" => Some(TransformStyle::Flat),
        "preserve-3d" => Some(TransformStyle::Preserve3d),
        _ => None,
    }
}

/// Parses a CSS `backface-visibility` property string.
pub fn parse_backface_visibility(val: &str) -> Option<BackfaceVisibility> {
    match val.trim().to_ascii_lowercase().as_str() {
        "visible" => Some(BackfaceVisibility::Visible),
        "hidden" => Some(BackfaceVisibility::Hidden),
        _ => None,
    }
}
