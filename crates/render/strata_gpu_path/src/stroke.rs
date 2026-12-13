//! Analytical stroke offset expansion, unit normal evaluation, and cap/join generation.

use crate::curve::{Point2D, QuadraticBezier};

/// Line termination cap style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// Line segment junction style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// Stroke styling parameters for analytical hardware expansion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeOptions {
    pub width: f32,
    pub miter_limit: f32,
    pub cap: LineCap,
    pub join: LineJoin,
}

impl Default for StrokeOptions {
    fn default() -> Self {
        Self {
            width: 1.0,
            miter_limit: 4.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
        }
    }
}

impl StrokeOptions {
    pub fn new(width: f32) -> Self {
        Self {
            width,
            ..Default::default()
        }
    }

    pub fn with_cap(mut self, cap: LineCap) -> Self {
        self.cap = cap;
        self
    }

    pub fn with_join(mut self, join: LineJoin) -> Self {
        self.join = join;
        self
    }

    pub fn with_miter_limit(mut self, limit: f32) -> Self {
        self.miter_limit = limit;
        self
    }
}

/// Computes the 2D unit normal vector (-dy, dx) for a given tangent vector.
pub fn unit_normal(tangent: Point2D) -> Point2D {
    let len_sq = tangent.x * tangent.x + tangent.y * tangent.y;
    if len_sq < 1e-8 {
        return Point2D::new(0.0, 1.0);
    }
    let inv_len = 1.0 / len_sq.sqrt();
    Point2D::new(-tangent.y * inv_len, tangent.x * inv_len)
}

/// Expands a quadratic curve into parallel offset curves at distance `+offset` and `-offset`.
pub fn offset_quadratic(
    curve: &QuadraticBezier,
    offset: f32,
) -> (QuadraticBezier, QuadraticBezier) {
    let n0 = unit_normal(curve.tangent(0.0));
    let n1 = unit_normal(curve.tangent(0.5));
    let n2 = unit_normal(curve.tangent(1.0));

    let p0_outer = Point2D::new(curve.p0.x + n0.x * offset, curve.p0.y + n0.y * offset);
    let p1_outer = Point2D::new(curve.p1.x + n1.x * offset, curve.p1.y + n1.y * offset);
    let p2_outer = Point2D::new(curve.p2.x + n2.x * offset, curve.p2.y + n2.y * offset);

    let p0_inner = Point2D::new(curve.p0.x - n0.x * offset, curve.p0.y - n0.y * offset);
    let p1_inner = Point2D::new(curve.p1.x - n1.x * offset, curve.p1.y - n1.y * offset);
    let p2_inner = Point2D::new(curve.p2.x - n2.x * offset, curve.p2.y - n2.y * offset);

    (
        QuadraticBezier::new(p0_outer, p1_outer, p2_outer),
        QuadraticBezier::new(p0_inner, p1_inner, p2_inner),
    )
}

/// Expands a sequence of connected quadratic curves into a closed outline representing the stroked envelope.
pub fn expand_stroke_quadratics(
    quads: &[QuadraticBezier],
    options: &StrokeOptions,
) -> Vec<QuadraticBezier> {
    if quads.is_empty() {
        return Vec::new();
    }

    let half_width = options.width * 0.5;
    let mut outer_curves = Vec::with_capacity(quads.len());
    let mut inner_curves = Vec::with_capacity(quads.len());

    for q in quads {
        let (outer, inner) = offset_quadratic(q, half_width);
        outer_curves.push(outer);
        inner_curves.push(inner);
    }

    let push_outline_join = |result: &mut Vec<QuadraticBezier>,
                             cur_end: Point2D,
                             next_start: Point2D,
                             junction: Point2D,
                             t0: Point2D,
                             t1: Point2D| {
        if cur_end.distance_squared(next_start) <= 1e-4 {
            return;
        }
        match options.join {
            LineJoin::Bevel => {
                let mid = cur_end.lerp(next_start, 0.5);
                result.push(QuadraticBezier::new(cur_end, mid, next_start));
            }
            LineJoin::Miter => {
                let denom = t0.x * t1.y - t0.y * t1.x;
                let miter_pt = if denom.abs() > 1e-4 {
                    let dx = next_start.x - cur_end.x;
                    let dy = next_start.y - cur_end.y;
                    let s = (dx * t1.y - dy * t1.x) / denom;
                    let u = (t0.x * dy - t0.y * dx) / denom;
                    if s >= 0.0 && u >= 0.0 {
                        let candidate = Point2D::new(cur_end.x + s * t0.x, cur_end.y + s * t0.y);
                        let dist = ((candidate.x - junction.x).powi(2)
                            + (candidate.y - junction.y).powi(2))
                        .sqrt();
                        if dist <= half_width * options.miter_limit.max(1.0) {
                            Some(candidate)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(apex) = miter_pt {
                    result.push(QuadraticBezier::new(cur_end, cur_end.lerp(apex, 0.5), apex));
                    result.push(QuadraticBezier::new(
                        apex,
                        apex.lerp(next_start, 0.5),
                        next_start,
                    ));
                } else {
                    let mid = cur_end.lerp(next_start, 0.5);
                    result.push(QuadraticBezier::new(cur_end, mid, next_start));
                }
            }
            LineJoin::Round => {
                result.push(QuadraticBezier::new(cur_end, junction, next_start));
            }
        }
    };

    let mut result = Vec::new();

    // 1. Forward outer curves with joins
    for i in 0..outer_curves.len() {
        result.push(outer_curves[i]);
        if i + 1 < outer_curves.len() {
            push_outline_join(
                &mut result,
                outer_curves[i].p2,
                outer_curves[i + 1].p0,
                quads[i].p2,
                quads[i].tangent(1.0),
                quads[i + 1].tangent(0.0),
            );
        }
    }

    // 2. End cap connecting outer to inner
    let last_outer = outer_curves.last().unwrap().p2;
    let last_inner = inner_curves.last().unwrap().p2;
    match options.cap {
        LineCap::Butt => {
            let mid = last_outer.lerp(last_inner, 0.5);
            result.push(QuadraticBezier::new(last_outer, mid, last_inner));
        }
        LineCap::Square => {
            let tangent = quads.last().unwrap().tangent(1.0);
            let len = (tangent.x * tangent.x + tangent.y * tangent.y)
                .sqrt()
                .max(1e-4);
            let forward = Point2D::new(tangent.x / len * half_width, tangent.y / len * half_width);

            let ext_outer = Point2D::new(last_outer.x + forward.x, last_outer.y + forward.y);
            let ext_inner = Point2D::new(last_inner.x + forward.x, last_inner.y + forward.y);

            let mid1 = last_outer.lerp(ext_outer, 0.5);
            result.push(QuadraticBezier::new(last_outer, mid1, ext_outer));
            let mid2 = ext_outer.lerp(ext_inner, 0.5);
            result.push(QuadraticBezier::new(ext_outer, mid2, ext_inner));
            let mid3 = ext_inner.lerp(last_inner, 0.5);
            result.push(QuadraticBezier::new(ext_inner, mid3, last_inner));
        }
        LineCap::Round => {
            let tangent = quads.last().unwrap().tangent(1.0);
            let len = (tangent.x * tangent.x + tangent.y * tangent.y)
                .sqrt()
                .max(1e-4);
            let forward = Point2D::new(tangent.x / len * half_width, tangent.y / len * half_width);
            let apex = Point2D::new(
                (last_outer.x + last_inner.x) * 0.5 + forward.x,
                (last_outer.y + last_inner.y) * 0.5 + forward.y,
            );
            result.push(QuadraticBezier::new(last_outer, apex, last_inner));
        }
    }

    // 3. Reversed inner curves with symmetric joins
    for i in (0..inner_curves.len()).rev() {
        let q = inner_curves[i];
        let reversed = QuadraticBezier::new(q.p2, q.p1, q.p0);
        result.push(reversed);
        if i > 0 {
            let t_prev = quads[i].tangent(0.0);
            let t_next = quads[i - 1].tangent(1.0);
            push_outline_join(
                &mut result,
                inner_curves[i].p0,
                inner_curves[i - 1].p2,
                quads[i - 1].p2,
                Point2D::new(-t_prev.x, -t_prev.y),
                Point2D::new(-t_next.x, -t_next.y),
            );
        }
    }

    // 4. Start cap connecting inner to outer
    let first_inner = inner_curves.first().unwrap().p0;
    let first_outer = outer_curves.first().unwrap().p0;
    match options.cap {
        LineCap::Butt => {
            let mid = first_inner.lerp(first_outer, 0.5);
            result.push(QuadraticBezier::new(first_inner, mid, first_outer));
        }
        LineCap::Square => {
            let tangent = quads.first().unwrap().tangent(0.0);
            let len = (tangent.x * tangent.x + tangent.y * tangent.y)
                .sqrt()
                .max(1e-4);
            let backward =
                Point2D::new(-tangent.x / len * half_width, -tangent.y / len * half_width);

            let ext_inner = Point2D::new(first_inner.x + backward.x, first_inner.y + backward.y);
            let ext_outer = Point2D::new(first_outer.x + backward.x, first_outer.y + backward.y);

            let mid1 = first_inner.lerp(ext_inner, 0.5);
            result.push(QuadraticBezier::new(first_inner, mid1, ext_inner));
            let mid2 = ext_inner.lerp(ext_outer, 0.5);
            result.push(QuadraticBezier::new(ext_inner, mid2, ext_outer));
            let mid3 = ext_outer.lerp(first_outer, 0.5);
            result.push(QuadraticBezier::new(ext_outer, mid3, first_outer));
        }
        LineCap::Round => {
            let tangent = quads.first().unwrap().tangent(0.0);
            let len = (tangent.x * tangent.x + tangent.y * tangent.y)
                .sqrt()
                .max(1e-4);
            let backward =
                Point2D::new(-tangent.x / len * half_width, -tangent.y / len * half_width);
            let apex = Point2D::new(
                (first_inner.x + first_outer.x) * 0.5 + backward.x,
                (first_inner.y + first_outer.y) * 0.5 + backward.y,
            );
            result.push(QuadraticBezier::new(first_inner, apex, first_outer));
        }
    }

    result
}

/// Extracts the sub-curve of `q` over parameter interval `[t0, t1]` (`0.0 <= t0 <= t1 <= 1.0`)
/// via exact De Casteljau subdivision.
pub fn quadratic_subcurve(q: &QuadraticBezier, t0: f32, t1: f32) -> QuadraticBezier {
    let t0 = t0.clamp(0.0, 1.0);
    let t1 = t1.clamp(t0, 1.0);
    if t1 <= 1e-6 {
        return QuadraticBezier::new(q.p0, q.p0, q.p0);
    }
    let a = q.p0.lerp(q.p1, t1);
    let b = q.p1.lerp(q.p2, t1);
    let end = a.lerp(b, t1);
    if t0 <= 1e-6 {
        return QuadraticBezier::new(q.p0, a, end);
    }
    let u = (t0 / t1).clamp(0.0, 1.0);
    let c = q.p0.lerp(a, u);
    let d = a.lerp(end, u);
    let start = c.lerp(d, u);
    QuadraticBezier::new(start, d, end)
}

fn quadratic_arc_length(q: &QuadraticBezier) -> f32 {
    let mut len = 0.0f32;
    let mut prev = q.p0;
    for i in 1..=4 {
        let pt = q.evaluate(i as f32 * 0.25);
        let dx = pt.x - prev.x;
        let dy = pt.y - prev.y;
        len += (dx * dx + dy * dy).sqrt();
        prev = pt;
    }
    len
}

/// Subdivides a sequence of quadratic Bézier curves into contiguous "on" dash sub-paths
/// according to an SVG `stroke-dasharray` pattern with phase offset `0.0`.
pub fn dash_quadratics(quads: &[QuadraticBezier], dasharray: &[f32]) -> Vec<Vec<QuadraticBezier>> {
    dash_quadratics_with_offset(quads, dasharray, 0.0)
}

/// Subdivides a sequence of quadratic Bézier curves into contiguous "on" dash sub-paths
/// according to a `dasharray` pattern and phase `offset` (Canvas2D `lineDashOffset` / SVG
/// `stroke-dashoffset`).
pub fn dash_quadratics_with_offset(
    quads: &[QuadraticBezier],
    dasharray: &[f32],
    offset: f32,
) -> Vec<Vec<QuadraticBezier>> {
    let mut pattern: Vec<f32> = dasharray
        .iter()
        .copied()
        .filter(|&d| d >= 0.0 && d.is_finite())
        .collect();
    let period: f32 = pattern.iter().copied().sum();
    if pattern.is_empty() || period <= 1e-4 || quads.is_empty() {
        return if quads.is_empty() {
            Vec::new()
        } else {
            vec![quads.to_vec()]
        };
    }
    if pattern.len() % 2 == 1 {
        let copy = pattern.clone();
        pattern.extend(copy);
    }
    let period: f32 = pattern.iter().copied().sum();

    let mut phase = if offset.is_finite() {
        offset.rem_euclid(period)
    } else {
        0.0
    };
    let mut start_idx = 0usize;
    while start_idx < pattern.len() && phase >= pattern[start_idx] {
        phase -= pattern[start_idx];
        start_idx = (start_idx + 1) % pattern.len();
    }
    let start_rem = (pattern[start_idx] - phase).max(0.0);

    let mut out: Vec<Vec<QuadraticBezier>> = Vec::new();
    let mut current_dash: Vec<QuadraticBezier> = Vec::new();
    let mut dash_idx = start_idx;
    let mut dash_remaining = start_rem;
    let mut is_draw = dash_idx.is_multiple_of(2);
    let mut prev_end: Option<Point2D> = None;

    for q in quads {
        if let Some(pe) = prev_end {
            if pe.distance_squared(q.p0) > 1e-3 {
                if !current_dash.is_empty() {
                    out.push(std::mem::take(&mut current_dash));
                }
                dash_idx = start_idx;
                dash_remaining = start_rem;
                is_draw = dash_idx.is_multiple_of(2);
            }
        }
        prev_end = Some(q.p2);

        let seg_len = quadratic_arc_length(q);
        if seg_len <= 1e-4 {
            continue;
        }
        let mut t_cur = 0.0f32;
        let mut len_left = seg_len;
        while len_left > 1e-4 {
            if dash_remaining <= 1e-4 {
                dash_idx = (dash_idx + 1) % pattern.len();
                dash_remaining = pattern[dash_idx];
                is_draw = dash_idx.is_multiple_of(2);
                if !is_draw && !current_dash.is_empty() {
                    out.push(std::mem::take(&mut current_dash));
                }
                if dash_remaining <= 1e-4 {
                    break;
                }
            }
            let take = len_left.min(dash_remaining);
            let dt = (take / seg_len).clamp(0.0, 1.0 - t_cur);
            let t_next = (t_cur + dt).min(1.0);
            if is_draw && t_next > t_cur + 1e-5 {
                current_dash.push(quadratic_subcurve(q, t_cur, t_next));
            }
            t_cur = t_next;
            len_left -= take;
            dash_remaining -= take;
            if dash_remaining <= 1e-4 {
                if is_draw && !current_dash.is_empty() {
                    out.push(std::mem::take(&mut current_dash));
                }
                dash_idx = (dash_idx + 1) % pattern.len();
                dash_remaining = pattern[dash_idx];
                is_draw = dash_idx.is_multiple_of(2);
            }
        }
    }
    if !current_dash.is_empty() {
        out.push(current_dash);
    }
    out
}
