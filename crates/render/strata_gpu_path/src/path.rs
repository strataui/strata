//! SVG path construction, verb sequence, and stroke/fill styling.

use crate::curve::{CubicBezier, Point2D, QuadraticBezier, Rect2D};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathVerb {
    MoveTo(Point2D),
    LineTo(Point2D),
    QuadTo(Point2D, Point2D),
    CubicTo(Point2D, Point2D, Point2D),
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRule {
    NonZero,
    EvenOdd,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeStyle {
    pub width: f32,
    pub miter_limit: f32,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            width: 1.0,
            miter_limit: 4.0,
        }
    }
}

/// A 2D vector path composed of a sequence of path verbs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Path {
    pub verbs: Vec<PathVerb>,
    pub fill_rule: Option<FillRule>,
    pub stroke: Option<StrokeStyle>,
}

impl Path {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_fill(mut self, rule: FillRule) -> Self {
        self.fill_rule = Some(rule);
        self
    }

    pub fn with_stroke(mut self, stroke: StrokeStyle) -> Self {
        self.stroke = Some(stroke);
        self
    }

    /// Decomposes all path verbs into a flat sequence of Quadratic Bézier curves.
    pub fn to_quadratics(&self, tolerance: f32) -> Vec<QuadraticBezier> {
        let mut quadratics = Vec::new();
        let mut current_pt = Point2D::new(0.0, 0.0);
        let mut start_subpath = Point2D::new(0.0, 0.0);

        for verb in &self.verbs {
            match *verb {
                PathVerb::MoveTo(pt) => {
                    current_pt = pt;
                    start_subpath = pt;
                }
                PathVerb::LineTo(pt) => {
                    // Represent line segment as degenerate quadratic with control point at midpoint
                    let mid = current_pt.lerp(pt, 0.5);
                    quadratics.push(QuadraticBezier::new(current_pt, mid, pt));
                    current_pt = pt;
                }
                PathVerb::QuadTo(p1, p2) => {
                    quadratics.push(QuadraticBezier::new(current_pt, p1, p2));
                    current_pt = p2;
                }
                PathVerb::CubicTo(p1, p2, p3) => {
                    let cubic = CubicBezier::new(current_pt, p1, p2, p3);
                    quadratics.extend(cubic.to_quadratics(tolerance));
                    current_pt = p3;
                }
                PathVerb::Close => {
                    if current_pt != start_subpath {
                        let mid = current_pt.lerp(start_subpath, 0.5);
                        quadratics.push(QuadraticBezier::new(current_pt, mid, start_subpath));
                        current_pt = start_subpath;
                    }
                }
            }
        }

        quadratics
    }

    /// Computes the bounding box for the entire path.
    pub fn bounding_box(&self) -> Option<Rect2D> {
        let quads = self.to_quadratics(0.1);
        if quads.is_empty() {
            return None;
        }

        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;

        for q in quads {
            let bb = q.bounding_box();
            min_x = min_x.min(bb.min_x);
            min_y = min_y.min(bb.min_y);
            max_x = max_x.max(bb.max_x);
            max_y = max_y.max(bb.max_y);
        }

        Some(Rect2D::new(min_x, min_y, max_x, max_y))
    }
}

/// Fluent builder for constructing vector paths, including SVG path string parsing.
pub struct PathBuilder {
    path: Path,
}

impl Default for PathBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl PathBuilder {
    pub fn new() -> Self {
        Self { path: Path::new() }
    }

    pub fn move_to(mut self, x: f32, y: f32) -> Self {
        self.path.verbs.push(PathVerb::MoveTo(Point2D::new(x, y)));
        self
    }

    pub fn line_to(mut self, x: f32, y: f32) -> Self {
        self.path.verbs.push(PathVerb::LineTo(Point2D::new(x, y)));
        self
    }

    pub fn quad_to(mut self, cx: f32, cy: f32, x: f32, y: f32) -> Self {
        self.path
            .verbs
            .push(PathVerb::QuadTo(Point2D::new(cx, cy), Point2D::new(x, y)));
        self
    }

    pub fn cubic_to(mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) -> Self {
        self.path.verbs.push(PathVerb::CubicTo(
            Point2D::new(c1x, c1y),
            Point2D::new(c2x, c2y),
            Point2D::new(x, y),
        ));
        self
    }

    pub fn close(mut self) -> Self {
        self.path.verbs.push(PathVerb::Close);
        self
    }

    pub fn fill(mut self, rule: FillRule) -> Self {
        self.path.fill_rule = Some(rule);
        self
    }

    pub fn stroke(mut self, style: StrokeStyle) -> Self {
        self.path.stroke = Some(style);
        self
    }

    pub fn build(self) -> Path {
        self.path
    }

    /// Parses an SVG path data string (compact or whitespace-delimited).
    ///
    /// Supports the full SVG path command set (`M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `S/s`,
    /// `Q/q`, `T/t`, `A/a`, `Z/z`), compact syntax without spaces around commands or negative
    /// signs (e.g. `M13.39 25.5V15.68H15.63ZM22.73 25.5-5 10`), compact arc flags (`01`),
    /// relative coordinate accumulation, and implicit repeated coordinate pairs.
    pub fn from_svg(svg_data: &str) -> Path {
        let mut builder = PathBuilder::new();
        let mut parser = SvgPathScanner::new(svg_data);

        let mut cur_x = 0.0f32;
        let mut cur_y = 0.0f32;
        let mut start_x = 0.0f32;
        let mut start_y = 0.0f32;
        let mut last_cubic_ctrl: Option<(f32, f32)> = None;
        let mut last_quad_ctrl: Option<(f32, f32)> = None;
        let mut active_cmd: Option<u8> = None;

        while !parser.is_eof() {
            parser.skip_ws_and_commas();
            if parser.is_eof() {
                break;
            }
            if let Some(cmd) = parser.take_command() {
                active_cmd = Some(cmd);
            } else if active_cmd.is_none() {
                // Skip unexpected byte to guarantee forward progress
                parser.bump();
                continue;
            }

            let cmd = active_cmd.unwrap();
            match cmd {
                b'M' | b'm' => {
                    let is_rel = cmd == b'm';
                    let Some(x) = parser.next_number() else {
                        active_cmd = None;
                        continue;
                    };
                    let Some(y) = parser.next_number() else {
                        active_cmd = None;
                        continue;
                    };
                    let (nx, ny) = if is_rel {
                        (cur_x + x, cur_y + y)
                    } else {
                        (x, y)
                    };
                    builder = builder.move_to(nx, ny);
                    cur_x = nx;
                    cur_y = ny;
                    start_x = nx;
                    start_y = ny;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    // Subsequent coordinate pairs after M/m are implicitly L/l per SVG spec.
                    active_cmd = Some(if is_rel { b'l' } else { b'L' });
                }
                b'L' | b'l' => {
                    let is_rel = cmd == b'l';
                    let Some(x) = parser.next_number() else {
                        active_cmd = None;
                        continue;
                    };
                    let Some(y) = parser.next_number() else {
                        active_cmd = None;
                        continue;
                    };
                    let (nx, ny) = if is_rel {
                        (cur_x + x, cur_y + y)
                    } else {
                        (x, y)
                    };
                    builder = builder.line_to(nx, ny);
                    cur_x = nx;
                    cur_y = ny;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                }
                b'H' | b'h' => {
                    let is_rel = cmd == b'h';
                    let Some(x) = parser.next_number() else {
                        active_cmd = None;
                        continue;
                    };
                    let nx = if is_rel { cur_x + x } else { x };
                    builder = builder.line_to(nx, cur_y);
                    cur_x = nx;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                }
                b'V' | b'v' => {
                    let is_rel = cmd == b'v';
                    let Some(y) = parser.next_number() else {
                        active_cmd = None;
                        continue;
                    };
                    let ny = if is_rel { cur_y + y } else { y };
                    builder = builder.line_to(cur_x, ny);
                    cur_y = ny;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                }
                b'C' | b'c' => {
                    let is_rel = cmd == b'c';
                    let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                        parser.next_number(),
                        parser.next_number(),
                        parser.next_number(),
                        parser.next_number(),
                        parser.next_number(),
                        parser.next_number(),
                    ) else {
                        active_cmd = None;
                        continue;
                    };
                    let (c1x, c1y, c2x, c2y, nx, ny) = if is_rel {
                        (
                            cur_x + x1,
                            cur_y + y1,
                            cur_x + x2,
                            cur_y + y2,
                            cur_x + x,
                            cur_y + y,
                        )
                    } else {
                        (x1, y1, x2, y2, x, y)
                    };
                    builder = builder.cubic_to(c1x, c1y, c2x, c2y, nx, ny);
                    cur_x = nx;
                    cur_y = ny;
                    last_cubic_ctrl = Some((c2x, c2y));
                    last_quad_ctrl = None;
                }
                b'S' | b's' => {
                    let is_rel = cmd == b's';
                    let (Some(x2), Some(y2), Some(x), Some(y)) = (
                        parser.next_number(),
                        parser.next_number(),
                        parser.next_number(),
                        parser.next_number(),
                    ) else {
                        active_cmd = None;
                        continue;
                    };
                    let (c1x, c1y) = match last_cubic_ctrl {
                        Some((px, py)) => (2.0 * cur_x - px, 2.0 * cur_y - py),
                        None => (cur_x, cur_y),
                    };
                    let (c2x, c2y, nx, ny) = if is_rel {
                        (cur_x + x2, cur_y + y2, cur_x + x, cur_y + y)
                    } else {
                        (x2, y2, x, y)
                    };
                    builder = builder.cubic_to(c1x, c1y, c2x, c2y, nx, ny);
                    cur_x = nx;
                    cur_y = ny;
                    last_cubic_ctrl = Some((c2x, c2y));
                    last_quad_ctrl = None;
                }
                b'Q' | b'q' => {
                    let is_rel = cmd == b'q';
                    let (Some(qx), Some(qy), Some(x), Some(y)) = (
                        parser.next_number(),
                        parser.next_number(),
                        parser.next_number(),
                        parser.next_number(),
                    ) else {
                        active_cmd = None;
                        continue;
                    };
                    let (cx, cy, nx, ny) = if is_rel {
                        (cur_x + qx, cur_y + qy, cur_x + x, cur_y + y)
                    } else {
                        (qx, qy, x, y)
                    };
                    builder = builder.quad_to(cx, cy, nx, ny);
                    cur_x = nx;
                    cur_y = ny;
                    last_quad_ctrl = Some((cx, cy));
                    last_cubic_ctrl = None;
                }
                b'T' | b't' => {
                    let is_rel = cmd == b't';
                    let (Some(x), Some(y)) = (parser.next_number(), parser.next_number()) else {
                        active_cmd = None;
                        continue;
                    };
                    let (cx, cy) = match last_quad_ctrl {
                        Some((px, py)) => (2.0 * cur_x - px, 2.0 * cur_y - py),
                        None => (cur_x, cur_y),
                    };
                    let (nx, ny) = if is_rel {
                        (cur_x + x, cur_y + y)
                    } else {
                        (x, y)
                    };
                    builder = builder.quad_to(cx, cy, nx, ny);
                    cur_x = nx;
                    cur_y = ny;
                    last_quad_ctrl = Some((cx, cy));
                    last_cubic_ctrl = None;
                }
                b'A' | b'a' => {
                    let is_rel = cmd == b'a';
                    let (
                        Some(rx),
                        Some(ry),
                        Some(x_rot),
                        Some(large_arc),
                        Some(sweep),
                        Some(x),
                        Some(y),
                    ) = (
                        parser.next_number(),
                        parser.next_number(),
                        parser.next_number(),
                        parser.next_flag(),
                        parser.next_flag(),
                        parser.next_number(),
                        parser.next_number(),
                    )
                    else {
                        active_cmd = None;
                        continue;
                    };
                    let (nx, ny) = if is_rel {
                        (cur_x + x, cur_y + y)
                    } else {
                        (x, y)
                    };
                    builder = append_svg_arc_as_cubics(
                        builder,
                        cur_x,
                        cur_y,
                        rx,
                        ry,
                        x_rot,
                        large_arc != 0,
                        sweep != 0,
                        nx,
                        ny,
                    );
                    cur_x = nx;
                    cur_y = ny;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                }
                b'Z' | b'z' => {
                    builder = builder.close();
                    cur_x = start_x;
                    cur_y = start_y;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    active_cmd = None;
                }
                _ => {
                    active_cmd = None;
                }
            }
        }

        builder.build()
    }
}

struct SvgPathScanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> SvgPathScanner<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    #[inline]
    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    #[inline]
    fn bump(&mut self) {
        if self.pos < self.bytes.len() {
            self.pos += 1;
        }
    }

    fn skip_ws_and_commas(&mut self) {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() || b == b',' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn take_command(&mut self) -> Option<u8> {
        self.skip_ws_and_commas();
        if self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if matches!(
                b,
                b'M' | b'm'
                    | b'L'
                    | b'l'
                    | b'H'
                    | b'h'
                    | b'V'
                    | b'v'
                    | b'C'
                    | b'c'
                    | b'S'
                    | b's'
                    | b'Q'
                    | b'q'
                    | b'T'
                    | b't'
                    | b'A'
                    | b'a'
                    | b'Z'
                    | b'z'
            ) {
                self.pos += 1;
                return Some(b);
            }
        }
        None
    }

    fn next_flag(&mut self) -> Option<u8> {
        self.skip_ws_and_commas();
        if self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'0' || b == b'1' {
                self.pos += 1;
                return Some(b - b'0');
            }
        }
        None
    }

    fn next_number(&mut self) -> Option<f32> {
        self.skip_ws_and_commas();
        if self.pos >= self.bytes.len() {
            return None;
        }
        let start = self.pos;
        if matches!(self.bytes[self.pos], b'+' | b'-') {
            self.pos += 1;
        }
        let mut has_digits = false;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            has_digits = true;
            self.pos += 1;
        }
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'.' {
            self.pos += 1;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                has_digits = true;
                self.pos += 1;
            }
        }
        if !has_digits {
            self.pos = start;
            return None;
        }
        // Optional scientific exponent (e.g. 1e-5, 2.5E+3)
        let exp_mark = self.pos;
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
            self.pos += 1;
            if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
                self.pos += 1;
            }
            let mut exp_digits = false;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                exp_digits = true;
                self.pos += 1;
            }
            if !exp_digits {
                self.pos = exp_mark;
            }
        }
        let slice = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        slice.parse::<f32>().ok()
    }
}

/// Converts an SVG elliptical arc (F.6.5 / F.6.6 endpoint-to-center parameterization)
/// into one or more cubic Bézier segments (each <= 90 degrees).
#[allow(clippy::too_many_arguments)]
fn append_svg_arc_as_cubics(
    mut builder: PathBuilder,
    x1: f32,
    y1: f32,
    rx_in: f32,
    ry_in: f32,
    x_rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    x2: f32,
    y2: f32,
) -> PathBuilder {
    if (x1 - x2).abs() < 1e-6 && (y1 - y2).abs() < 1e-6 {
        return builder;
    }
    let mut rx = rx_in.abs() as f64;
    let mut ry = ry_in.abs() as f64;
    if rx < 1e-6 || ry < 1e-6 {
        return builder.line_to(x2, y2);
    }

    let phi = (x_rot_deg as f64).to_radians();
    let cos_phi = phi.cos();
    let sin_phi = phi.sin();

    let dx2 = (x1 as f64 - x2 as f64) * 0.5;
    let dy2 = (y1 as f64 - y2 as f64) * 0.5;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;

    // Scale radii up if too small to bridge endpoints
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let den = (rx2 * y1p2 + ry2 * x1p2).max(1e-12);
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let coef = sign * (num / den).sqrt();
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * -(ry * x1p / rx);

    let cx = cos_phi * cxp - sin_phi * cyp + (x1 as f64 + x2 as f64) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (y1 as f64 + y2 as f64) * 0.5;

    let angle_between = |ux: f64, uy: f64, vx: f64, vy: f64| -> f64 {
        let dot = ux * vx + uy * vy;
        let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt().max(1e-12);
        let cos_a = (dot / len).clamp(-1.0, 1.0);
        let a = cos_a.acos();
        if ux * vy - uy * vx < 0.0 {
            -a
        } else {
            a
        }
    };

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta1 = angle_between(1.0, 0.0, ux, uy);
    let mut dtheta = angle_between(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= std::f64::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += std::f64::consts::TAU;
    }

    let segs = ((dtheta.abs() / std::f64::consts::FRAC_PI_2).ceil() as usize).clamp(1, 16);
    let delta = dtheta / segs as f64;
    let k = (4.0 / 3.0) * (delta * 0.25).tan();

    let map_pt = |a: f64| -> (f64, f64) {
        let ca = a.cos();
        let sa = a.sin();
        (
            cx + rx * cos_phi * ca - ry * sin_phi * sa,
            cy + rx * sin_phi * ca + ry * cos_phi * sa,
        )
    };
    let map_tan = |a: f64| -> (f64, f64) {
        let ca = a.cos();
        let sa = a.sin();
        (
            -rx * cos_phi * sa - ry * sin_phi * ca,
            -rx * sin_phi * sa + ry * cos_phi * ca,
        )
    };

    let mut t0 = theta1;
    for s in 0..segs {
        let t1 = t0 + delta;
        let (p0x, p0y) = map_pt(t0);
        let (p3x, p3y) = if s + 1 == segs {
            (x2 as f64, y2 as f64)
        } else {
            map_pt(t1)
        };
        let (d0x, d0y) = map_tan(t0);
        let (d1x, d1y) = map_tan(t1);
        let c1x = p0x + k * d0x;
        let c1y = p0y + k * d0y;
        let c2x = p3x - k * d1x;
        let c2y = p3y - k * d1y;
        builder = builder.cubic_to(
            c1x as f32, c1y as f32, c2x as f32, c2y as f32, p3x as f32, p3y as f32,
        );
        t0 = t1;
    }
    builder
}
