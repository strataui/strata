use std::fmt::Write as _;
use strata_layout::Rect;
use strata_style::types::{BorderRadius, Color};

pub(super) fn emit_fill_rgb(out: &mut String, color: Color) {
    let _ = writeln!(
        out,
        "{:.4} {:.4} {:.4} rg",
        color.r as f32 / 255.0,
        color.g as f32 / 255.0,
        color.b as f32 / 255.0
    );
}

pub(super) fn emit_stroke_rgb(out: &mut String, color: Color) {
    let _ = writeln!(
        out,
        "{:.4} {:.4} {:.4} RG",
        color.r as f32 / 255.0,
        color.g as f32 / 255.0,
        color.b as f32 / 255.0
    );
}

pub(super) fn emit_alpha_state(out: &mut String, gstates: &mut Vec<(String, f32)>, alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if (a - 1.0).abs() < 0.005 {
        return;
    }
    let key = if let Some((existing, _)) = gstates.iter().find(|(_, v)| (*v - a).abs() < 0.005) {
        existing.clone()
    } else {
        let name = format!("GS{}", gstates.len() + 1);
        gstates.push((name.clone(), a));
        name
    };
    let _ = writeln!(out, "/{key} gs");
}

/// Emits a closed rounded rectangle path using exact cubic Bezier corner arcs ($\kappa = 0.55228475$).
pub(super) fn emit_rounded_rect_path(out: &mut String, b: Rect, r: BorderRadius) {
    let max_r = (b.width * 0.5).min(b.height * 0.5).max(0.0);
    let tl = r.top_left.clamp(0.0, max_r);
    let tr = r.top_right.clamp(0.0, max_r);
    let br = r.bottom_right.clamp(0.0, max_r);
    let bl = r.bottom_left.clamp(0.0, max_r);

    let x0 = b.x;
    let x1 = b.x + b.width;
    let y_top = -b.y;
    let y_bot = -(b.y + b.height);

    if tl < 0.01 && tr < 0.01 && br < 0.01 && bl < 0.01 {
        let _ = writeln!(out, "{x0:.3} {y_bot:.3} {:.3} {:.3} re", b.width, b.height);
        return;
    }

    const K: f32 = 0.552_284_8;
    let _ = writeln!(out, "{:.3} {:.3} m", x0 + tl, y_top);
    let _ = writeln!(out, "{:.3} {:.3} l", x1 - tr, y_top);
    if tr > 0.01 {
        let _ = writeln!(
            out,
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
            x1 - tr * (1.0 - K),
            y_top,
            x1,
            y_top - tr * (1.0 - K),
            x1,
            y_top - tr
        );
    }
    let _ = writeln!(out, "{:.3} {:.3} l", x1, y_bot + br);
    if br > 0.01 {
        let _ = writeln!(
            out,
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
            x1,
            y_bot + br * (1.0 - K),
            x1 - br * (1.0 - K),
            y_bot,
            x1 - br,
            y_bot
        );
    }
    let _ = writeln!(out, "{:.3} {:.3} l", x0 + bl, y_bot);
    if bl > 0.01 {
        let _ = writeln!(
            out,
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
            x0 + bl * (1.0 - K),
            y_bot,
            x0,
            y_bot + bl * (1.0 - K),
            x0,
            y_bot + bl
        );
    }
    let _ = writeln!(out, "{:.3} {:.3} l", x0, y_top - tl);
    if tl > 0.01 {
        let _ = writeln!(
            out,
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
            x0,
            y_top - tl * (1.0 - K),
            x0 + tl * (1.0 - K),
            y_top,
            x0 + tl,
            y_top
        );
    }
    let _ = writeln!(out, "h");
}

/// Minimal SVG `d` path translator (`M`/`m`, `L`/`l`, `H`/`h`, `V`/`v`, `C`/`c`, `Z`/`z`) to PDF operators.
pub(super) fn svg_path_to_pdf_ops(d: &str, ox: f32, oy: f32, sx: f32, sy: f32) -> String {
    let mut out = String::new();
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            tokens.push(ch.to_string());
        } else if ch.is_ascii_whitespace() || ch == ',' {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    let mut i = 0;
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    let mut cmd = ' ';
    let tx = |x: f32| ox + x * sx;
    let ty = |y: f32| -(oy + y * sy);

    while i < tokens.len() {
        if tokens[i].len() == 1 && tokens[i].chars().next().unwrap().is_ascii_alphabetic() {
            cmd = tokens[i].chars().next().unwrap();
            i += 1;
        }
        match cmd {
            'M' | 'L' if i + 1 < tokens.len() => {
                if let (Ok(x), Ok(y)) = (tokens[i].parse::<f32>(), tokens[i + 1].parse::<f32>()) {
                    cx = x;
                    cy = y;
                    let op = if cmd == 'M' { 'm' } else { 'l' };
                    let _ = writeln!(out, "{:.3} {:.3} {op}", tx(cx), ty(cy));
                    if cmd == 'M' {
                        cmd = 'L';
                    }
                }
                i += 2;
            }
            'm' | 'l' if i + 1 < tokens.len() => {
                if let (Ok(dx), Ok(dy)) = (tokens[i].parse::<f32>(), tokens[i + 1].parse::<f32>()) {
                    cx += dx;
                    cy += dy;
                    let op = if cmd == 'm' { 'm' } else { 'l' };
                    let _ = writeln!(out, "{:.3} {:.3} {op}", tx(cx), ty(cy));
                    if cmd == 'm' {
                        cmd = 'l';
                    }
                }
                i += 2;
            }
            'H' if i < tokens.len() => {
                if let Ok(x) = tokens[i].parse::<f32>() {
                    cx = x;
                    let _ = writeln!(out, "{:.3} {:.3} l", tx(cx), ty(cy));
                }
                i += 1;
            }
            'V' if i < tokens.len() => {
                if let Ok(y) = tokens[i].parse::<f32>() {
                    cy = y;
                    let _ = writeln!(out, "{:.3} {:.3} l", tx(cx), ty(cy));
                }
                i += 1;
            }
            'C' if i + 5 < tokens.len() => {
                if let (Ok(x1), Ok(y1), Ok(x2), Ok(y2), Ok(x), Ok(y)) = (
                    tokens[i].parse::<f32>(),
                    tokens[i + 1].parse::<f32>(),
                    tokens[i + 2].parse::<f32>(),
                    tokens[i + 3].parse::<f32>(),
                    tokens[i + 4].parse::<f32>(),
                    tokens[i + 5].parse::<f32>(),
                ) {
                    cx = x;
                    cy = y;
                    let _ = writeln!(
                        out,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                        tx(x1),
                        ty(y1),
                        tx(x2),
                        ty(y2),
                        tx(x),
                        ty(y)
                    );
                }
                i += 6;
            }
            'Z' | 'z' => {
                let _ = writeln!(out, "h");
                cmd = ' ';
            }
            _ => i += 1,
        }
    }
    out
}

pub(super) fn escape_pdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\n' | '\r' => out.push(' '),
            c if c.is_ascii() => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}
