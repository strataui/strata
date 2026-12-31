use strata_layout::Rect;

#[inline]
pub(super) fn layout_cap_to_gpu(cap: strata_layout::StrokeLineCap) -> strata_gpu_path::LineCap {
    match cap {
        strata_layout::StrokeLineCap::Butt => strata_gpu_path::LineCap::Butt,
        strata_layout::StrokeLineCap::Round => strata_gpu_path::LineCap::Round,
        strata_layout::StrokeLineCap::Square => strata_gpu_path::LineCap::Square,
    }
}

#[inline]
pub(super) fn layout_join_to_gpu(join: strata_layout::StrokeLineJoin) -> strata_gpu_path::LineJoin {
    match join {
        strata_layout::StrokeLineJoin::Miter => strata_gpu_path::LineJoin::Miter,
        strata_layout::StrokeLineJoin::Round => strata_gpu_path::LineJoin::Round,
        strata_layout::StrokeLineJoin::Bevel => strata_gpu_path::LineJoin::Bevel,
    }
}

#[inline]
pub(super) fn quad_world_bounds(q: &strata_gpu_path::QuadraticBezier, pad: f32) -> Rect {
    let min_x = q.p0.x.min(q.p1.x).min(q.p2.x) - pad;
    let max_x = q.p0.x.max(q.p1.x).max(q.p2.x) + pad;
    let min_y = q.p0.y.min(q.p1.y).min(q.p2.y) - pad;
    let max_y = q.p0.y.max(q.p1.y).max(q.p2.y) + pad;
    Rect::new(
        min_x,
        min_y,
        (max_x - min_x).max(1.0),
        (max_y - min_y).max(1.0),
    )
}

pub(super) type SvgSubpaths = Vec<(Vec<strata_gpu_path::QuadraticBezier>, bool)>;

pub(super) struct CachedSvgGeometry {
    /// Origin-normalized (0, 0) quadratic subpaths at scale `(sx, sy)`.
    pub(super) subpaths: SvgSubpaths,
    /// Origin-normalized (0, 0) flattened fill polygons (`steps_per_curve = 6`).
    pub(super) fill_polys: Vec<Vec<(f32, f32)>>,
}

#[derive(Hash, PartialEq, Eq)]
struct SvgGeometryCacheKey {
    path_data: String,
    sx_bits: u32,
    sy_bits: u32,
}

static GLOBAL_SVG_GEOMETRY_CACHE: std::sync::OnceLock<
    std::sync::RwLock<std::collections::HashMap<SvgGeometryCacheKey, std::sync::Arc<CachedSvgGeometry>>>,
> = std::sync::OnceLock::new();

pub(super) fn cached_svg_geometry(path_data: &str, sx: f32, sy: f32) -> std::sync::Arc<CachedSvgGeometry> {
    let key = SvgGeometryCacheKey {
        path_data: path_data.to_string(),
        sx_bits: sx.to_bits(),
        sy_bits: sy.to_bits(),
    };
    let cache = GLOBAL_SVG_GEOMETRY_CACHE
        .get_or_init(|| std::sync::RwLock::new(std::collections::HashMap::new()));
    if let Ok(read) = cache.read() {
        if let Some(entry) = read.get(&key) {
            return std::sync::Arc::clone(entry);
        }
    }

    let parsed = strata_gpu_path::PathBuilder::from_svg(path_data);
    let subpaths = subpaths_from_path_verbs(&parsed.verbs, 0.0, 0.0, sx, sy, 0.25);
    let fill_polys = flatten_quad_subpaths(&subpaths, 6);
    let geom = std::sync::Arc::new(CachedSvgGeometry {
        subpaths,
        fill_polys,
    });

    if let Ok(mut write) = cache.write() {
        if write.len() >= 4096 {
            write.clear();
        }
        write.insert(key, std::sync::Arc::clone(&geom));
    }
    geom
}

pub(super) fn translate_subpaths(src: &SvgSubpaths, dx: f32, dy: f32) -> SvgSubpaths {
    src.iter()
        .map(|(quads, closed)| {
            let shifted = quads
                .iter()
                .map(|q| {
                    strata_gpu_path::QuadraticBezier::new(
                        strata_gpu_path::Point2D::new(q.p0.x + dx, q.p0.y + dy),
                        strata_gpu_path::Point2D::new(q.p1.x + dx, q.p1.y + dy),
                        strata_gpu_path::Point2D::new(q.p2.x + dx, q.p2.y + dy),
                    )
                })
                .collect();
            (shifted, *closed)
        })
        .collect()
}

pub(super) fn translate_polys(src: &[Vec<(f32, f32)>], dx: f32, dy: f32) -> Vec<Vec<(f32, f32)>> {
    src.iter()
        .map(|poly| poly.iter().map(|&(x, y)| (x + dx, y + dy)).collect())
        .collect()
}

pub(super) fn subpaths_from_path_verbs(
    verbs: &[strata_gpu_path::PathVerb],
    ox: f32,
    oy: f32,
    sx: f32,
    sy: f32,
    tolerance: f32,
) -> Vec<(Vec<strata_gpu_path::QuadraticBezier>, bool)> {
    let mut result = Vec::new();
    let mut cur_sub = Vec::new();
    let mut cur = strata_gpu_path::Point2D::new(ox, oy);
    let mut start = cur;

    let map_pt =
        |p: strata_gpu_path::Point2D| strata_gpu_path::Point2D::new(ox + p.x * sx, oy + p.y * sy);

    for &v in verbs {
        match v {
            strata_gpu_path::PathVerb::MoveTo(p) => {
                if !cur_sub.is_empty() {
                    result.push((std::mem::take(&mut cur_sub), false));
                }
                cur = map_pt(p);
                start = cur;
            }
            strata_gpu_path::PathVerb::LineTo(p) => {
                let next = map_pt(p);
                cur_sub.push(strata_gpu_path::QuadraticBezier::new(
                    cur,
                    cur.lerp(next, 0.5),
                    next,
                ));
                cur = next;
            }
            strata_gpu_path::PathVerb::QuadTo(p1, p2) => {
                let cp = map_pt(p1);
                let next = map_pt(p2);
                cur_sub.push(strata_gpu_path::QuadraticBezier::new(cur, cp, next));
                cur = next;
            }
            strata_gpu_path::PathVerb::CubicTo(p1, p2, p3) => {
                let cubic =
                    strata_gpu_path::CubicBezier::new(cur, map_pt(p1), map_pt(p2), map_pt(p3));
                cur_sub.extend(cubic.to_quadratics(tolerance));
                cur = map_pt(p3);
            }
            strata_gpu_path::PathVerb::Close => {
                if cur.distance_squared(start) > 1e-4 {
                    cur_sub.push(strata_gpu_path::QuadraticBezier::new(
                        cur,
                        cur.lerp(start, 0.5),
                        start,
                    ));
                    cur = start;
                }
                if !cur_sub.is_empty() {
                    result.push((std::mem::take(&mut cur_sub), true));
                }
            }
        }
    }
    if !cur_sub.is_empty() {
        result.push((cur_sub, false));
    }
    result
}

pub(super) fn circle_to_quads(cx: f32, cy: f32, r: f32) -> Vec<strata_gpu_path::QuadraticBezier> {
    let segs = 8usize;
    let mut circle_quads = Vec::with_capacity(segs);
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
        let am = (a0 + a1) * 0.5;
        let cos_half = ((a1 - a0) * 0.5).cos().max(0.1);
        let p0 = strata_gpu_path::Point2D::new(cx + r * a0.cos(), cy + r * a0.sin());
        let p2 = strata_gpu_path::Point2D::new(cx + r * a1.cos(), cy + r * a1.sin());
        let p1 = strata_gpu_path::Point2D::new(
            cx + (r / cos_half) * am.cos(),
            cy + (r / cos_half) * am.sin(),
        );
        circle_quads.push(strata_gpu_path::QuadraticBezier::new(p0, p1, p2));
    }
    circle_quads
}

pub(super) fn canvas_path_verbs_to_quad_subpaths(
    verbs: &[crate::canvas2d::CanvasPathVerb],
    ox: f32,
    oy: f32,
) -> Vec<(Vec<strata_gpu_path::QuadraticBezier>, bool)> {
    let mut subpaths: Vec<(Vec<strata_gpu_path::QuadraticBezier>, bool)> = Vec::new();
    let mut cur_sub = Vec::new();
    let mut start = strata_gpu_path::Point2D::new(ox, oy);
    let mut cur = start;
    let mut has_current = false;
    for v in verbs {
        match *v {
            crate::canvas2d::CanvasPathVerb::MoveTo(x, y) => {
                if !cur_sub.is_empty() {
                    subpaths.push((std::mem::take(&mut cur_sub), false));
                }
                cur = strata_gpu_path::Point2D::new(ox + x, oy + y);
                start = cur;
                has_current = true;
            }
            crate::canvas2d::CanvasPathVerb::LineTo(x, y) => {
                let next = strata_gpu_path::Point2D::new(ox + x, oy + y);
                cur_sub.push(strata_gpu_path::QuadraticBezier::new(
                    cur,
                    cur.lerp(next, 0.5),
                    next,
                ));
                cur = next;
                has_current = true;
            }
            crate::canvas2d::CanvasPathVerb::QuadraticCurveTo { cpx, cpy, x, y } => {
                let cp = strata_gpu_path::Point2D::new(ox + cpx, oy + cpy);
                let next = strata_gpu_path::Point2D::new(ox + x, oy + y);
                cur_sub.push(strata_gpu_path::QuadraticBezier::new(cur, cp, next));
                cur = next;
                has_current = true;
            }
            crate::canvas2d::CanvasPathVerb::BezierCurveTo {
                cp1x,
                cp1y,
                cp2x,
                cp2y,
                x,
                y,
            } => {
                let cp1 = strata_gpu_path::Point2D::new(ox + cp1x, oy + cp1y);
                let cp2 = strata_gpu_path::Point2D::new(ox + cp2x, oy + cp2y);
                let next = strata_gpu_path::Point2D::new(ox + x, oy + y);
                let cubic = strata_gpu_path::CubicBezier::new(cur, cp1, cp2, next);
                cur_sub.extend(cubic.to_quadratics(0.25));
                cur = next;
                has_current = true;
            }
            crate::canvas2d::CanvasPathVerb::Arc {
                cx,
                cy,
                radius,
                start_angle,
                end_angle,
                counter_clockwise,
            } => {
                let acx = ox + cx;
                let acy = oy + cy;
                let mut sweep = end_angle - start_angle;
                if counter_clockwise && sweep > 0.0 {
                    sweep -= std::f32::consts::TAU;
                } else if !counter_clockwise && sweep < 0.0 {
                    sweep += std::f32::consts::TAU;
                }
                let arc_start = strata_gpu_path::Point2D::new(
                    acx + radius * start_angle.cos(),
                    acy + radius * start_angle.sin(),
                );
                if !has_current {
                    start = arc_start;
                    cur = arc_start;
                    has_current = true;
                } else if cur.distance_squared(arc_start) > 1e-4 {
                    cur_sub.push(strata_gpu_path::QuadraticBezier::new(
                        cur,
                        cur.lerp(arc_start, 0.5),
                        arc_start,
                    ));
                    cur = arc_start;
                }
                let steps =
                    ((sweep.abs() / std::f32::consts::FRAC_PI_4).ceil() as usize).clamp(4, 16);
                for i in 0..steps {
                    let t0 = start_angle + sweep * (i as f32 / steps as f32);
                    let t1 = start_angle + sweep * ((i + 1) as f32 / steps as f32);
                    let tm = (t0 + t1) * 0.5;
                    let cos_h = ((t1 - t0) * 0.5).cos().max(0.1);
                    let p0 = strata_gpu_path::Point2D::new(
                        acx + radius * t0.cos(),
                        acy + radius * t0.sin(),
                    );
                    let p2 = strata_gpu_path::Point2D::new(
                        acx + radius * t1.cos(),
                        acy + radius * t1.sin(),
                    );
                    let p1 = strata_gpu_path::Point2D::new(
                        acx + (radius / cos_h) * tm.cos(),
                        acy + (radius / cos_h) * tm.sin(),
                    );
                    cur_sub.push(strata_gpu_path::QuadraticBezier::new(p0, p1, p2));
                    cur = p2;
                }
            }
            crate::canvas2d::CanvasPathVerb::Close => {
                if has_current && cur.distance_squared(start) > 1e-4 {
                    cur_sub.push(strata_gpu_path::QuadraticBezier::new(
                        cur,
                        cur.lerp(start, 0.5),
                        start,
                    ));
                    cur = start;
                }
                if !cur_sub.is_empty() {
                    subpaths.push((std::mem::take(&mut cur_sub), true));
                }
            }
        }
    }
    if !cur_sub.is_empty() {
        subpaths.push((cur_sub, false));
    }
    subpaths
}

pub(super) fn flatten_quad_subpaths(
    subpaths: &[(Vec<strata_gpu_path::QuadraticBezier>, bool)],
    steps_per_curve: usize,
) -> Vec<Vec<(f32, f32)>> {
    let steps = steps_per_curve.max(1);
    let mut polys = Vec::with_capacity(subpaths.len());
    for (quads, _) in subpaths {
        if quads.is_empty() {
            continue;
        }
        let mut pts = Vec::with_capacity(quads.len() * steps + 1);
        for (qi, q) in quads.iter().enumerate() {
            let a = (q.p0.x - 2.0 * q.p1.x + q.p2.x).hypot(q.p0.y - 2.0 * q.p1.y + q.p2.y);
            let seg_steps = if a <= 1e-3 { 1 } else { steps };
            let start_step = if qi == 0 { 0 } else { 1 };
            for s in start_step..=seg_steps {
                let t = s as f32 / seg_steps as f32;
                let u = 1.0 - t;
                let px = u * u * q.p0.x + 2.0 * u * t * q.p1.x + t * t * q.p2.x;
                let py = u * u * q.p0.y + 2.0 * u * t * q.p1.y + t * t * q.p2.y;
                pts.push((px, py));
            }
        }
        if pts.len() >= 3 {
            polys.push(pts);
        }
    }
    polys
}

pub(super) fn poly_layers_bbox(subpaths: &[Vec<(f32, f32)>]) -> Option<Rect> {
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
    if min_x.is_finite() && min_y.is_finite() && max_x > min_x && max_y > min_y {
        Some(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
    } else {
        None
    }
}
