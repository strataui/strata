use std::fmt::Write as _;
use strata_layout::Rect;
use strata_style::types::Color;

use super::ops::{emit_alpha_state, emit_fill_rgb, emit_stroke_rgb, escape_pdf_string};

/// Emits native vector PDF 1.7 operators for [`crate::compositor::DrawCommand::DrawCanvas2D`],
/// clipped to `bounds`.
pub(super) fn emit_canvas2d_pdf_commands(
    out: &mut String,
    ext_gstates: &mut Vec<(String, f32)>,
    bounds: Rect,
    commands: &[crate::canvas2d::CanvasCommand],
) {
    use crate::canvas2d::{
        CanvasCommand, CanvasLineCap, CanvasLineJoin, CanvasTextAlign, CanvasTextBaseline,
    };

    let flip_y = |y: f32| -y;
    let alpha_f = |a: u8| a as f32 / 255.0;
    let ox = bounds.x;
    let oy = bounds.y;

    let _ = writeln!(out, "q");
    let _ = writeln!(
        out,
        "{:.3} {:.3} {:.3} {:.3} re W n",
        bounds.x,
        flip_y(bounds.y + bounds.height),
        bounds.width,
        bounds.height
    );

    let mut save_depth: usize = 0;

    for cmd in commands {
        match cmd {
            CanvasCommand::Save => {
                save_depth += 1;
                let _ = writeln!(out, "q");
            }
            CanvasCommand::Restore => {
                if save_depth > 0 {
                    save_depth -= 1;
                    let _ = writeln!(out, "Q");
                }
            }
            CanvasCommand::SetLineCap(cap) => {
                let code = match cap {
                    CanvasLineCap::Butt => 0,
                    CanvasLineCap::Round => 1,
                    CanvasLineCap::Square => 2,
                };
                let _ = writeln!(out, "{code} J");
            }
            CanvasCommand::SetLineJoin(join) => {
                let code = match join {
                    CanvasLineJoin::Miter => 0,
                    CanvasLineJoin::Round => 1,
                    CanvasLineJoin::Bevel => 2,
                };
                let _ = writeln!(out, "{code} j");
            }
            CanvasCommand::SetLineDash { segments, offset } => {
                if segments.is_empty() {
                    let _ = writeln!(out, "[] 0 d");
                } else {
                    let parts: Vec<String> = segments
                        .iter()
                        .map(|s| format!("{:.3}", s.max(0.0)))
                        .collect();
                    let _ = writeln!(out, "[{}] {:.3} d", parts.join(" "), offset);
                }
            }
            CanvasCommand::ClipPath { verbs } => {
                if emit_canvas_verbs_pdf(out, verbs, ox, oy) {
                    let _ = writeln!(out, "W n");
                }
            }
            CanvasCommand::ClearRect { .. } => {}
            CanvasCommand::FillGradientRect {
                bounds: r, stops, ..
            } => {
                if stops.is_empty() || r.width <= 0.0 || r.height <= 0.0 {
                    continue;
                }
                let bands = 16usize;
                let bw = r.width / bands as f32;
                let sample = |t: f32| -> Color {
                    if t <= stops[0].0 {
                        return stops[0].1;
                    }
                    for pair in stops.windows(2) {
                        if t <= pair[1].0 {
                            let span = (pair[1].0 - pair[0].0).max(1e-6);
                            let u = ((t - pair[0].0) / span).clamp(0.0, 1.0);
                            return Color::from_f32(
                                pair[0].1.r() + (pair[1].1.r() - pair[0].1.r()) * u,
                                pair[0].1.g() + (pair[1].1.g() - pair[0].1.g()) * u,
                                pair[0].1.b() + (pair[1].1.b() - pair[0].1.b()) * u,
                                pair[0].1.a() + (pair[1].1.a() - pair[0].1.a()) * u,
                            );
                        }
                    }
                    stops.last().unwrap().1
                };
                for i in 0..bands {
                    let t = (i as f32 + 0.5) / bands as f32;
                    let col = sample(t);
                    if col.a == 0 {
                        continue;
                    }
                    emit_alpha_state(out, ext_gstates, alpha_f(col.a));
                    emit_fill_rgb(out, col);
                    let _ = writeln!(
                        out,
                        "{:.3} {:.3} {:.3} {:.3} re f",
                        ox + r.x + i as f32 * bw,
                        flip_y(oy + r.y + r.height),
                        bw + 0.1,
                        r.height
                    );
                }
            }
            CanvasCommand::FillRect { bounds: r, color } => {
                if color.a == 0 || r.width <= 0.0 || r.height <= 0.0 {
                    continue;
                }
                emit_alpha_state(out, ext_gstates, alpha_f(color.a));
                emit_fill_rgb(out, *color);
                let _ = writeln!(
                    out,
                    "{:.3} {:.3} {:.3} {:.3} re f",
                    ox + r.x,
                    flip_y(oy + r.y + r.height),
                    r.width,
                    r.height
                );
            }
            CanvasCommand::StrokeRect {
                bounds: r,
                color,
                line_width,
            } => {
                if color.a == 0 || *line_width <= 0.0 || r.width <= 0.0 || r.height <= 0.0 {
                    continue;
                }
                emit_alpha_state(out, ext_gstates, alpha_f(color.a));
                emit_stroke_rgb(out, *color);
                let _ = writeln!(out, "{:.3} w", line_width);
                let _ = writeln!(
                    out,
                    "{:.3} {:.3} {:.3} {:.3} re S",
                    ox + r.x,
                    flip_y(oy + r.y + r.height),
                    r.width,
                    r.height
                );
            }
            CanvasCommand::DrawLine {
                p0,
                p1,
                color,
                line_width,
            } => {
                if color.a == 0 || *line_width <= 0.0 {
                    continue;
                }
                emit_alpha_state(out, ext_gstates, alpha_f(color.a));
                emit_stroke_rgb(out, *color);
                let _ = writeln!(out, "{:.3} w", line_width);
                let _ = writeln!(
                    out,
                    "{:.3} {:.3} m {:.3} {:.3} l S",
                    ox + p0.0,
                    flip_y(oy + p0.1),
                    ox + p1.0,
                    flip_y(oy + p1.1)
                );
            }
            CanvasCommand::DrawCircle {
                center,
                radius,
                fill_color,
                stroke_color,
                line_width,
            } => {
                if *radius <= 0.0 {
                    continue;
                }
                let do_fill = fill_color.filter(|c| c.a > 0);
                let do_stroke = stroke_color.filter(|c| c.a > 0 && *line_width > 0.0);
                if do_fill.is_none() && do_stroke.is_none() {
                    continue;
                }
                let cx = ox + center.0;
                let cy = flip_y(oy + center.1);
                let r = *radius;
                let k = r * 0.552_284_8;
                let emit_circle = |dst: &mut String| {
                    let _ = writeln!(dst, "{:.3} {:.3} m", cx + r, cy);
                    let _ = writeln!(
                        dst,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                        cx + r,
                        cy + k,
                        cx + k,
                        cy + r,
                        cx,
                        cy + r
                    );
                    let _ = writeln!(
                        dst,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                        cx - k,
                        cy + r,
                        cx - r,
                        cy + k,
                        cx - r,
                        cy
                    );
                    let _ = writeln!(
                        dst,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                        cx - r,
                        cy - k,
                        cx - k,
                        cy - r,
                        cx,
                        cy - r
                    );
                    let _ = writeln!(
                        dst,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c h",
                        cx + k,
                        cy - r,
                        cx + r,
                        cy - k,
                        cx + r,
                        cy
                    );
                };
                if let Some(fc) = do_fill {
                    emit_alpha_state(out, ext_gstates, alpha_f(fc.a));
                    emit_fill_rgb(out, fc);
                    emit_circle(out);
                    let _ = writeln!(out, "f");
                }
                if let Some(sc) = do_stroke {
                    emit_alpha_state(out, ext_gstates, alpha_f(sc.a));
                    emit_stroke_rgb(out, sc);
                    let _ = writeln!(out, "{:.3} w", line_width);
                    emit_circle(out);
                    let _ = writeln!(out, "S");
                }
            }
            CanvasCommand::DrawPath {
                verbs,
                fill_color,
                stroke_color,
                line_width,
            } => {
                if verbs.is_empty() {
                    continue;
                }
                if let Some(fc) = fill_color {
                    if fc.a > 0 {
                        emit_alpha_state(out, ext_gstates, alpha_f(fc.a));
                        emit_fill_rgb(out, *fc);
                        if emit_canvas_verbs_pdf(out, verbs, ox, oy) {
                            let _ = writeln!(out, "f");
                        }
                    }
                }
                if let Some(sc) = stroke_color {
                    if sc.a > 0 && *line_width > 0.0 {
                        emit_alpha_state(out, ext_gstates, alpha_f(sc.a));
                        emit_stroke_rgb(out, *sc);
                        let _ = writeln!(out, "{:.3} w", line_width);
                        if emit_canvas_verbs_pdf(out, verbs, ox, oy) {
                            let _ = writeln!(out, "S");
                        }
                    }
                }
            }
            CanvasCommand::FillText {
                text,
                x,
                y,
                color,
                font_size,
                font_family,
                font_weight,
                text_align,
                text_baseline,
                ..
            } => {
                if text.is_empty() || color.a == 0 {
                    continue;
                }
                emit_alpha_state(out, ext_gstates, alpha_f(color.a));
                emit_fill_rgb(out, *color);
                let is_mono = font_family.to_ascii_lowercase().contains("mono")
                    || font_family.to_ascii_lowercase().contains("courier");
                let font_key = if is_mono {
                    "/F3"
                } else if *font_weight >= 600 {
                    "/F2"
                } else {
                    "/F1"
                };
                let metrics = crate::canvas2d::measure_canvas_text_metrics(
                    text,
                    *font_size,
                    font_family,
                    *font_weight,
                    false,
                );
                let aligned_x = match text_align {
                    CanvasTextAlign::Center => *x - metrics.width * 0.5,
                    CanvasTextAlign::Right | CanvasTextAlign::End => *x - metrics.width,
                    CanvasTextAlign::Left | CanvasTextAlign::Start => *x,
                };
                let baseline_y_css = match text_baseline {
                    CanvasTextBaseline::Top | CanvasTextBaseline::Hanging => *y + font_size * 0.82,
                    CanvasTextBaseline::Middle => *y + font_size * 0.32,
                    CanvasTextBaseline::Bottom | CanvasTextBaseline::Ideographic => {
                        *y - font_size * 0.18
                    }
                    CanvasTextBaseline::Alphabetic => *y,
                };
                let _ = writeln!(
                    out,
                    "BT {font_key} {:.2} Tf 0 Tr 1 0 0 1 {:.3} {:.3} Tm ({}) Tj ET",
                    font_size.max(1.0),
                    ox + aligned_x,
                    flip_y(oy + baseline_y_css),
                    escape_pdf_string(text)
                );
            }
            CanvasCommand::StrokeText {
                text,
                x,
                y,
                color,
                line_width,
                font_size,
                font_family,
                font_weight,
                text_align,
                text_baseline,
                ..
            } => {
                if text.is_empty() || color.a == 0 || *line_width <= 0.0 {
                    continue;
                }
                emit_alpha_state(out, ext_gstates, alpha_f(color.a));
                emit_stroke_rgb(out, *color);
                let _ = writeln!(out, "{:.3} w", line_width);
                let is_mono = font_family.to_ascii_lowercase().contains("mono")
                    || font_family.to_ascii_lowercase().contains("courier");
                let font_key = if is_mono {
                    "/F3"
                } else if *font_weight >= 600 {
                    "/F2"
                } else {
                    "/F1"
                };
                let metrics = crate::canvas2d::measure_canvas_text_metrics(
                    text,
                    *font_size,
                    font_family,
                    *font_weight,
                    false,
                );
                let aligned_x = match text_align {
                    CanvasTextAlign::Center => *x - metrics.width * 0.5,
                    CanvasTextAlign::Right | CanvasTextAlign::End => *x - metrics.width,
                    CanvasTextAlign::Left | CanvasTextAlign::Start => *x,
                };
                let baseline_y_css = match text_baseline {
                    CanvasTextBaseline::Top | CanvasTextBaseline::Hanging => *y + font_size * 0.82,
                    CanvasTextBaseline::Middle => *y + font_size * 0.32,
                    CanvasTextBaseline::Bottom | CanvasTextBaseline::Ideographic => {
                        *y - font_size * 0.18
                    }
                    CanvasTextBaseline::Alphabetic => *y,
                };
                let _ = writeln!(
                    out,
                    "BT {font_key} {:.2} Tf 1 Tr 1 0 0 1 {:.3} {:.3} Tm ({}) Tj ET",
                    font_size.max(1.0),
                    ox + aligned_x,
                    flip_y(oy + baseline_y_css),
                    escape_pdf_string(text)
                );
            }
        }
    }

    while save_depth > 0 {
        save_depth -= 1;
        let _ = writeln!(out, "Q");
    }
    let _ = writeln!(out, "Q");
}

fn emit_canvas_verbs_pdf(
    out: &mut String,
    verbs: &[crate::canvas2d::CanvasPathVerb],
    ox: f32,
    oy: f32,
) -> bool {
    use crate::canvas2d::CanvasPathVerb;

    let mut emitted = false;
    let mut cur_x = 0.0_f32;
    let mut cur_y = 0.0_f32;
    let mut has_point = false;

    for verb in verbs {
        match *verb {
            CanvasPathVerb::MoveTo(x, y) => {
                let px = ox + x;
                let py = -(oy + y);
                let _ = writeln!(out, "{px:.3} {py:.3} m");
                cur_x = px;
                cur_y = py;
                has_point = true;
                emitted = true;
            }
            CanvasPathVerb::LineTo(x, y) => {
                let px = ox + x;
                let py = -(oy + y);
                if !has_point {
                    let _ = writeln!(out, "{px:.3} {py:.3} m");
                } else {
                    let _ = writeln!(out, "{px:.3} {py:.3} l");
                }
                cur_x = px;
                cur_y = py;
                has_point = true;
                emitted = true;
            }
            CanvasPathVerb::QuadraticCurveTo { cpx, cpy, x, y } => {
                let qx = ox + cpx;
                let qy = -(oy + cpy);
                let ex = ox + x;
                let ey = -(oy + y);
                if !has_point {
                    cur_x = qx;
                    cur_y = qy;
                    let _ = writeln!(out, "{cur_x:.3} {cur_y:.3} m");
                    has_point = true;
                }
                // Exact quadratic-to-cubic Bezier degree elevation.
                let c1x = cur_x + (2.0 / 3.0) * (qx - cur_x);
                let c1y = cur_y + (2.0 / 3.0) * (qy - cur_y);
                let c2x = ex + (2.0 / 3.0) * (qx - ex);
                let c2y = ey + (2.0 / 3.0) * (qy - ey);
                let _ = writeln!(out, "{c1x:.3} {c1y:.3} {c2x:.3} {c2y:.3} {ex:.3} {ey:.3} c");
                cur_x = ex;
                cur_y = ey;
                emitted = true;
            }
            CanvasPathVerb::BezierCurveTo {
                cp1x,
                cp1y,
                cp2x,
                cp2y,
                x,
                y,
            } => {
                let c1x = ox + cp1x;
                let c1y = -(oy + cp1y);
                let c2x = ox + cp2x;
                let c2y = -(oy + cp2y);
                let ex = ox + x;
                let ey = -(oy + y);
                if !has_point {
                    let _ = writeln!(out, "{c1x:.3} {c1y:.3} m");
                    has_point = true;
                }
                let _ = writeln!(out, "{c1x:.3} {c1y:.3} {c2x:.3} {c2y:.3} {ex:.3} {ey:.3} c");
                cur_x = ex;
                cur_y = ey;
                emitted = true;
            }
            CanvasPathVerb::Arc {
                cx,
                cy,
                radius,
                start_angle,
                end_angle,
                counter_clockwise,
            } => {
                if radius <= 0.0 {
                    continue;
                }
                let mut sweep = end_angle - start_angle;
                if counter_clockwise {
                    while sweep > 0.0 {
                        sweep -= std::f32::consts::TAU;
                    }
                    if sweep < -std::f32::consts::TAU {
                        sweep = -std::f32::consts::TAU;
                    }
                } else {
                    while sweep < 0.0 {
                        sweep += std::f32::consts::TAU;
                    }
                    if sweep > std::f32::consts::TAU {
                        sweep = std::f32::consts::TAU;
                    }
                }
                let segs = ((sweep.abs() / std::f32::consts::FRAC_PI_2).ceil() as usize).max(1);
                let step = sweep / segs as f32;
                let alpha = (4.0 / 3.0) * (step * 0.25).tan();
                let sx = ox + cx + radius * start_angle.cos();
                let sy = -(oy + cy + radius * start_angle.sin());
                if !has_point {
                    let _ = writeln!(out, "{sx:.3} {sy:.3} m");
                    has_point = true;
                } else {
                    let _ = writeln!(out, "{sx:.3} {sy:.3} l");
                }
                for i in 0..segs {
                    let a0 = start_angle + step * i as f32;
                    let a1 = start_angle + step * (i + 1) as f32;
                    let (s0, c0) = a0.sin_cos();
                    let (s1, c1) = a1.sin_cos();
                    let p0x = ox + cx + radius * c0;
                    let p0y = -(oy + cy + radius * s0);
                    let p1x = ox + cx + radius * c1;
                    let p1y = -(oy + cy + radius * s1);
                    let c1x = p0x - alpha * radius * s0;
                    let c1y = p0y - alpha * radius * c0;
                    let c2x = p1x + alpha * radius * s1;
                    let c2y = p1y + alpha * radius * c1;
                    let _ = writeln!(
                        out,
                        "{c1x:.3} {c1y:.3} {c2x:.3} {c2y:.3} {p1x:.3} {p1y:.3} c"
                    );
                    cur_x = p1x;
                    cur_y = p1y;
                }
                emitted = true;
            }
            CanvasPathVerb::Close => {
                if has_point {
                    let _ = writeln!(out, "h");
                }
            }
        }
    }

    emitted
}
