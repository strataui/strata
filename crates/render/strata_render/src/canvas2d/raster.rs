use super::stroke::rasterize_stroke_run;
use super::{
    canvas_verbs_bounds, flatten_canvas_verbs, measure_canvas_text_metrics, CanvasCommand,
    CanvasLineCap, CanvasLineJoin, CanvasTextAlign, CanvasTextBaseline,
};
use crate::rasterizer::FrameBuffer;
use strata_layout::Rect;
use strata_style::types::Color;

#[derive(Clone)]
pub(super) struct RasterState {
    pub(super) clip: Option<Rect>,
    pub(super) clip_polys: Vec<Vec<Vec<(f32, f32)>>>,
    pub(super) line_dash: Vec<f32>,
    pub(super) dash_offset: f32,
    pub(super) line_cap: CanvasLineCap,
    pub(super) line_join: CanvasLineJoin,
}

pub fn point_in_subpaths_even_odd(subpaths: &[Vec<(f32, f32)>], px: f32, py: f32) -> bool {
    let mut inside = false;
    for sub in subpaths {
        if sub.len() < 3 {
            continue;
        }
        let mut j = sub.len() - 1;
        for i in 0..sub.len() {
            let (xi, yi) = sub[i];
            let (xj, yj) = sub[j];
            let intersects =
                ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / (yj - yi) + xi);
            if intersects {
                inside = !inside;
            }
            j = i;
        }
    }
    inside
}

pub(super) fn point_passes_clip(state: &RasterState, x: f32, y: f32) -> bool {
    if let Some(c) = state.clip {
        if x < c.x || x >= c.max_x() || y < c.y || y >= c.max_y() {
            return false;
        }
    }
    for poly in &state.clip_polys {
        if !point_in_subpaths_even_odd(poly, x, y) {
            return false;
        }
    }
    true
}

fn rasterize_fill_subpaths(
    fb: &mut FrameBuffer,
    subpaths: &[Vec<(f32, f32)>],
    color: Color,
    state: &RasterState,
) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for sub in subpaths {
        for &(x, y) in sub {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }
    if !min_x.is_finite() || max_x <= min_x || max_y <= min_y {
        return;
    }

    let x0 = (min_x.floor() as isize).max(0) as usize;
    let x1 = (max_x.ceil() as usize).min(fb.width);
    let y0 = (min_y.floor() as isize).max(0) as usize;
    let y1 = (max_y.ceil() as usize).min(fb.height);

    for y in y0..y1 {
        let py = y as f32 + 0.5;
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            if !point_passes_clip(state, px, py) {
                continue;
            }
            if point_in_subpaths_even_odd(subpaths, px, py) {
                fb.set_pixel(x, y, color);
            }
        }
    }
}

fn rasterize_polyline(
    fb: &mut FrameBuffer,
    pts: &[(f32, f32)],
    color: Color,
    line_width: f32,
    state: &RasterState,
) {
    if pts.len() < 2 {
        return;
    }

    let is_closed = pts.len() >= 3
        && (pts[0].0 - pts[pts.len() - 1].0).hypot(pts[0].1 - pts[pts.len() - 1].1) <= 1e-3;

    let period: f32 = state.line_dash.iter().copied().sum();
    if state.line_dash.is_empty() || period <= 1e-4 {
        rasterize_stroke_run(fb, pts, is_closed, color, line_width, state);
        return;
    }

    let mut phase = state.dash_offset.rem_euclid(period);
    let mut dash_idx = 0usize;
    while dash_idx < state.line_dash.len() && phase >= state.line_dash[dash_idx] {
        phase -= state.line_dash[dash_idx];
        dash_idx = (dash_idx + 1) % state.line_dash.len();
    }
    let mut rem = (state.line_dash[dash_idx] - phase).max(0.0);

    let mut runs: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut cur_run: Vec<(f32, f32)> = Vec::new();
    let started_on = dash_idx.is_multiple_of(2) && rem > 1e-4;

    for seg in pts.windows(2) {
        let (x0, y0) = seg[0];
        let (x1, y1) = seg[1];
        let dx = x1 - x0;
        let dy = y1 - y0;
        let seg_len = dx.hypot(dy);
        if seg_len <= 1e-4 {
            continue;
        }
        let mut cursor = 0.0_f32;
        while cursor < seg_len {
            if rem <= 1e-4 {
                dash_idx = (dash_idx + 1) % state.line_dash.len();
                rem = state.line_dash[dash_idx];
                if !dash_idx.is_multiple_of(2) && cur_run.len() >= 2 {
                    runs.push(std::mem::take(&mut cur_run));
                } else if !dash_idx.is_multiple_of(2) {
                    cur_run.clear();
                }
                if rem <= 1e-4 {
                    break;
                }
            }
            let step = rem.min(seg_len - cursor);
            let t0 = cursor / seg_len;
            let t1 = (cursor + step) / seg_len;
            if dash_idx.is_multiple_of(2) {
                let p_start = (x0 + dx * t0, y0 + dy * t0);
                let p_end = (x0 + dx * t1, y0 + dy * t1);
                if cur_run.is_empty() {
                    cur_run.push(p_start);
                }
                cur_run.push(p_end);
            }
            cursor += step;
            rem -= step;
        }
    }
    let ended_on = !cur_run.is_empty();
    if cur_run.len() >= 2 {
        runs.push(cur_run);
    }

    if is_closed && started_on && ended_on && runs.len() >= 2 {
        let mut last = runs.pop().unwrap();
        let first = runs.remove(0);
        last.extend(first.into_iter().skip(1));
        rasterize_stroke_run(fb, &last, false, color, line_width, state);
    } else if is_closed && started_on && ended_on && runs.len() == 1 {
        rasterize_stroke_run(fb, &runs[0], true, color, line_width, state);
        return;
    }

    for run in &runs {
        rasterize_stroke_run(fb, run, false, color, line_width, state);
    }
}

/// Software analytical anti-aliased rasterization of canvas commands directly onto a FrameBuffer.
pub fn rasterize_canvas_commands(
    fb: &mut FrameBuffer,
    commands: &[CanvasCommand],
    origin_x: f32,
    origin_y: f32,
    clip: Option<Rect>,
) {
    let mut state = RasterState {
        clip,
        clip_polys: Vec::new(),
        line_dash: Vec::new(),
        dash_offset: 0.0,
        line_cap: CanvasLineCap::Butt,
        line_join: CanvasLineJoin::Miter,
    };
    let mut stack: Vec<RasterState> = Vec::new();

    for cmd in commands {
        match cmd {
            CanvasCommand::Save => {
                stack.push(state.clone());
            }
            CanvasCommand::Restore => {
                if let Some(prev) = stack.pop() {
                    state = prev;
                }
            }
            CanvasCommand::SetLineDash { segments, offset } => {
                state.line_dash = segments.clone();
                state.dash_offset = *offset;
            }
            CanvasCommand::SetLineCap(cap) => {
                state.line_cap = *cap;
            }
            CanvasCommand::SetLineJoin(join) => {
                state.line_join = *join;
            }
            CanvasCommand::ClipPath { verbs } => {
                let subpaths = flatten_canvas_verbs(verbs, origin_x, origin_y);
                if let Some(bbox) = canvas_verbs_bounds(verbs, origin_x, origin_y) {
                    state.clip = match state.clip {
                        Some(existing) => existing.intersect(bbox).or(Some(Rect::zero())),
                        None => Some(bbox),
                    };
                }
                if !subpaths.is_empty() {
                    state.clip_polys.push(subpaths);
                }
            }
            CanvasCommand::FillGradientRect {
                bounds,
                x0,
                y0,
                x1,
                y1,
                stops,
            } => {
                if stops.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
                    continue;
                }
                let translated = Rect::new(
                    bounds.x + origin_x,
                    bounds.y + origin_y,
                    bounds.width,
                    bounds.height,
                );
                let (x_min, x_max, y_min, y_max) = match state.clip {
                    Some(c) => (
                        translated.x.max(c.x),
                        translated.max_x().min(c.max_x()),
                        translated.y.max(c.y),
                        translated.max_y().min(c.max_y()),
                    ),
                    None => (
                        translated.x,
                        translated.max_x(),
                        translated.y,
                        translated.max_y(),
                    ),
                };
                let min_x = (x_min.floor() as isize).max(0).min(fb.width as isize) as usize;
                let max_x = (x_max.ceil() as isize).max(0).min(fb.width as isize) as usize;
                let min_y = (y_min.floor() as isize).max(0).min(fb.height as isize) as usize;
                let max_y = (y_max.ceil() as isize).max(0).min(fb.height as isize) as usize;
                let gx0 = x0 + origin_x;
                let gy0 = y0 + origin_y;
                let dx = x1 - x0;
                let dy = y1 - y0;
                let len_sq = (dx * dx + dy * dy).max(1e-6);
                let mut sorted = stops.clone();
                sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                let sample = |t: f32| -> Color {
                    let tc = t.clamp(0.0, 1.0);
                    if tc <= sorted[0].0 {
                        return sorted[0].1;
                    }
                    for pair in sorted.windows(2) {
                        let (t0, c0) = pair[0];
                        let (t1, c1) = pair[1];
                        if tc <= t1 {
                            let span = (t1 - t0).max(1e-6);
                            let u = ((tc - t0) / span).clamp(0.0, 1.0);
                            return Color::from_f32(
                                c0.r() + (c1.r() - c0.r()) * u,
                                c0.g() + (c1.g() - c0.g()) * u,
                                c0.b() + (c1.b() - c0.b()) * u,
                                c0.a() + (c1.a() - c0.a()) * u,
                            );
                        }
                    }
                    sorted.last().unwrap().1
                };
                for y in min_y..max_y {
                    let py = y as f32 + 0.5;
                    for x in min_x..max_x {
                        let px = x as f32 + 0.5;
                        if !state.clip_polys.is_empty() && !point_passes_clip(&state, px, py) {
                            continue;
                        }
                        let t = ((px - gx0) * dx + (py - gy0) * dy) / len_sq;
                        let col = sample(t);
                        fb.set_pixel(x, y, col);
                    }
                }
            }
            CanvasCommand::FillRect { bounds, color } => {
                let translated = Rect::new(
                    bounds.x + origin_x,
                    bounds.y + origin_y,
                    bounds.width,
                    bounds.height,
                );
                if state.clip_polys.is_empty() {
                    fb.draw_rect(translated, *color, state.clip);
                } else {
                    let poly = vec![vec![
                        (translated.x, translated.y),
                        (translated.max_x(), translated.y),
                        (translated.max_x(), translated.max_y()),
                        (translated.x, translated.max_y()),
                        (translated.x, translated.y),
                    ]];
                    rasterize_fill_subpaths(fb, &poly, *color, &state);
                }
            }
            CanvasCommand::ClearRect { bounds } => {
                let translated = Rect::new(
                    bounds.x + origin_x,
                    bounds.y + origin_y,
                    bounds.width,
                    bounds.height,
                );
                fb.clear_rect(translated, Color::TRANSPARENT);
            }
            CanvasCommand::StrokeRect {
                bounds,
                color,
                line_width,
            } => {
                let translated = Rect::new(
                    bounds.x + origin_x,
                    bounds.y + origin_y,
                    bounds.width,
                    bounds.height,
                );
                if state.line_dash.is_empty() && state.clip_polys.is_empty() {
                    let lw = *line_width;
                    fb.draw_rect(
                        Rect::new(translated.x, translated.y, translated.width, lw),
                        *color,
                        state.clip,
                    );
                    fb.draw_rect(
                        Rect::new(translated.x, translated.max_y() - lw, translated.width, lw),
                        *color,
                        state.clip,
                    );
                    fb.draw_rect(
                        Rect::new(translated.x, translated.y, lw, translated.height),
                        *color,
                        state.clip,
                    );
                    fb.draw_rect(
                        Rect::new(translated.max_x() - lw, translated.y, lw, translated.height),
                        *color,
                        state.clip,
                    );
                } else {
                    let pts = [
                        (translated.x, translated.y),
                        (translated.max_x(), translated.y),
                        (translated.max_x(), translated.max_y()),
                        (translated.x, translated.max_y()),
                        (translated.x, translated.y),
                    ];
                    rasterize_polyline(fb, &pts, *color, *line_width, &state);
                }
            }
            CanvasCommand::DrawLine {
                p0,
                p1,
                color,
                line_width,
            } => {
                let pts = [
                    (p0.0 + origin_x, p0.1 + origin_y),
                    (p1.0 + origin_x, p1.1 + origin_y),
                ];
                rasterize_polyline(fb, &pts, *color, *line_width, &state);
            }
            CanvasCommand::DrawCircle {
                center,
                radius,
                fill_color,
                stroke_color,
                line_width,
            } => {
                let cx = center.0 + origin_x;
                let cy = center.1 + origin_y;
                let r = *radius;
                let lw = *line_width;

                if let Some(fc) = fill_color {
                    let min_x = ((cx - r - lw).floor() as isize).max(0) as usize;
                    let max_x = ((cx + r + lw).ceil() as usize).min(fb.width);
                    let min_y = ((cy - r - lw).floor() as isize).max(0) as usize;
                    let max_y = ((cy + r + lw).ceil() as usize).min(fb.height);

                    for y in min_y..max_y {
                        let py = y as f32 + 0.5;
                        let dy = py - cy;
                        for x in min_x..max_x {
                            let px = x as f32 + 0.5;
                            if !point_passes_clip(&state, px, py) {
                                continue;
                            }
                            let dx = px - cx;
                            let dist = (dx * dx + dy * dy).sqrt();
                            let coverage = (0.5 + r - dist).clamp(0.0, 1.0);
                            if coverage > 0.005 {
                                fb.set_pixel(
                                    x,
                                    y,
                                    Color::rgba(
                                        fc.r,
                                        fc.g,
                                        fc.b,
                                        (fc.a() * coverage * 255.0) as u8,
                                    ),
                                );
                            }
                        }
                    }
                }

                if let Some(sc) = stroke_color {
                    if !state.line_dash.is_empty() {
                        let steps =
                            ((r * std::f32::consts::TAU / 3.0).ceil() as usize).clamp(24, 128);
                        let pts: Vec<(f32, f32)> = (0..=steps)
                            .map(|i| {
                                let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                                (cx + r * a.cos(), cy + r * a.sin())
                            })
                            .collect();
                        rasterize_polyline(fb, &pts, *sc, lw, &state);
                    } else {
                        let min_x = ((cx - r - lw).floor() as isize).max(0) as usize;
                        let max_x = ((cx + r + lw).ceil() as usize).min(fb.width);
                        let min_y = ((cy - r - lw).floor() as isize).max(0) as usize;
                        let max_y = ((cy + r + lw).ceil() as usize).min(fb.height);
                        for y in min_y..max_y {
                            let py = y as f32 + 0.5;
                            let dy = py - cy;
                            for x in min_x..max_x {
                                let px = x as f32 + 0.5;
                                if !point_passes_clip(&state, px, py) {
                                    continue;
                                }
                                let dx = px - cx;
                                let dist = (dx * dx + dy * dy).sqrt();
                                let stroke_dist = (dist - r).abs();
                                let coverage = (0.5 + lw * 0.5 - stroke_dist).clamp(0.0, 1.0);
                                if coverage > 0.005 {
                                    fb.set_pixel(
                                        x,
                                        y,
                                        Color::rgba(
                                            sc.r,
                                            sc.g,
                                            sc.b,
                                            (sc.a() * coverage * 255.0) as u8,
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            CanvasCommand::DrawPath {
                verbs,
                fill_color,
                stroke_color,
                line_width,
            } => {
                let subpaths = flatten_canvas_verbs(verbs, origin_x, origin_y);
                if let Some(fc) = fill_color {
                    rasterize_fill_subpaths(fb, &subpaths, *fc, &state);
                }
                if let Some(sc) = stroke_color {
                    for sub in &subpaths {
                        rasterize_polyline(fb, sub, *sc, *line_width, &state);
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
                italic,
                text_align,
                text_baseline,
                max_width,
                ..
            }
            | CanvasCommand::StrokeText {
                text,
                x,
                y,
                color,
                font_size,
                font_family,
                font_weight,
                italic,
                text_align,
                text_baseline,
                max_width,
                ..
            } => {
                let metrics = measure_canvas_text_metrics(
                    text,
                    *font_size,
                    font_family,
                    *font_weight,
                    *italic,
                );
                let measured_w = if let Some(mw) = *max_width {
                    metrics.width.min(mw.max(0.0))
                } else {
                    metrics.width
                };
                let est_h = metrics.height.max(*font_size);
                let tx = origin_x
                    + match text_align {
                        CanvasTextAlign::Left | CanvasTextAlign::Start => *x,
                        CanvasTextAlign::Center => *x - measured_w * 0.5,
                        CanvasTextAlign::Right | CanvasTextAlign::End => *x - measured_w,
                    };
                let ty = origin_y
                    + match text_baseline {
                        CanvasTextBaseline::Top | CanvasTextBaseline::Hanging => *y,
                        CanvasTextBaseline::Middle => *y - est_h * 0.5,
                        CanvasTextBaseline::Bottom | CanvasTextBaseline::Ideographic => *y - est_h,
                        CanvasTextBaseline::Alphabetic => *y - metrics.font_bounding_box_ascent,
                    };
                fb.draw_text((tx, ty), text, *font_size, *color, state.clip);
            }
        }
    }
}
