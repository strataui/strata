use strata_layout::Rect;
use strata_style::types::{BorderRadius, Color};

/// 2D vertex coordinate for triangulated GPU stencil clip mask geometry.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuClipVertex {
    pub position: [f32; 2],
}

impl GpuClipVertex {
    pub const BYTE_SIZE: usize = std::mem::size_of::<Self>();

    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { position: [x, y] }
    }

    #[inline]
    pub fn slice_to_bytes(slice: &[Self]) -> &[u8] {
        unsafe {
            std::slice::from_raw_parts(slice.as_ptr() as *const u8, slice.len() * Self::BYTE_SIZE)
        }
    }
}

/// Spatial containment relation of a primitive or quad against an active polygonal clip stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipContainment {
    /// Primitive lies completely outside at least one clip layer (cullable).
    Outside,
    /// Primitive crosses a non-rectangular clip boundary (requires stencil masking).
    Partial,
    /// Primitive lies strictly inside every active clip layer (no stencil needed).
    Inside,
}

/// Compiled polygonal/stencil clip mask for circular, rounded, or arbitrary CAD clip paths.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuClipMask {
    /// Conservative axis-aligned bounding box of the intersected clip region.
    pub bounds: Rect,
    /// Active non-rectangular clip layers; each layer contains closed/open subpaths evaluated even-odd.
    pub layers: Vec<Vec<Vec<(f32, f32)>>>,
    /// Triangulated vertex triplets per clip layer (3 vertices per triangle) for GPU stencil passes.
    pub stencil_layers: Vec<Vec<GpuClipVertex>>,
}

impl GpuClipMask {
    /// Constructs and triangulates a stencil clip mask from a stack of subpath layers.
    pub fn from_layers(bounds: Rect, layers: Vec<Vec<Vec<(f32, f32)>>>) -> Self {
        let stencil_layers = layers
            .iter()
            .map(|subpaths| {
                let mut verts = Vec::new();
                for sub in subpaths {
                    verts.extend(triangulate_subpath_pts(sub));
                }
                verts
            })
            .collect();
        Self {
            bounds,
            layers,
            stencil_layers,
        }
    }

    /// Returns `true` if `(x, y)` passes the intersected AABB and all even-odd polygon layers.
    #[inline]
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        if x < self.bounds.x
            || x >= self.bounds.max_x()
            || y < self.bounds.y
            || y >= self.bounds.max_y()
        {
            return false;
        }
        self.layers
            .iter()
            .all(|poly| crate::canvas2d::point_in_subpaths_even_odd(poly, x, y))
    }

    /// Evaluates containment of `rect` against all clip layers in this mask.
    #[inline]
    pub fn rect_containment(&self, rect: Rect) -> ClipContainment {
        if self.bounds.intersect(rect).is_none() {
            return ClipContainment::Outside;
        }
        rect_relation_to_clip_polys(rect, &self.layers)
    }

    /// Total number of stencil triangle vertices across all active clip layers.
    #[inline]
    pub fn total_stencil_vertices(&self) -> usize {
        self.stencil_layers.iter().map(|v| v.len()).sum()
    }
}

/// Maps a contiguous slice `[start..end)` of batched GPU primitives to an optional [`GpuClipMask`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuClipSpan {
    pub start: usize,
    pub end: usize,
    pub clip_mask: Option<usize>,
}

#[inline]
fn orient2d(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

#[inline]
fn on_segment_bbox(a: (f32, f32), b: (f32, f32), p: (f32, f32)) -> bool {
    p.0 >= a.0.min(b.0) - 1e-4
        && p.0 <= a.0.max(b.0) + 1e-4
        && p.1 >= a.1.min(b.1) - 1e-4
        && p.1 <= a.1.max(b.1) + 1e-4
}

fn segments_intersect_2d(a0: (f32, f32), a1: (f32, f32), b0: (f32, f32), b1: (f32, f32)) -> bool {
    let o1 = orient2d(a0, a1, b0);
    let o2 = orient2d(a0, a1, b1);
    let o3 = orient2d(b0, b1, a0);
    let o4 = orient2d(b0, b1, a1);
    if ((o1 > 1e-4 && o2 < -1e-4) || (o1 < -1e-4 && o2 > 1e-4))
        && ((o3 > 1e-4 && o4 < -1e-4) || (o3 < -1e-4 && o4 > 1e-4))
    {
        return true;
    }
    (o1.abs() <= 1e-4 && on_segment_bbox(a0, a1, b0))
        || (o2.abs() <= 1e-4 && on_segment_bbox(a0, a1, b1))
        || (o3.abs() <= 1e-4 && on_segment_bbox(b0, b1, a0))
        || (o4.abs() <= 1e-4 && on_segment_bbox(b0, b1, a1))
}

pub(super) fn subpaths_are_axis_aligned_rect(subpaths: &[Vec<(f32, f32)>]) -> bool {
    if subpaths.len() != 1 {
        return false;
    }
    let raw = &subpaths[0];
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(raw.len());
    for &p in raw {
        if pts
            .last()
            .is_none_or(|&prev| (p.0 - prev.0).hypot(p.1 - prev.1) > 1e-3)
        {
            pts.push(p);
        }
    }
    if pts.len() >= 2 {
        let first = pts[0];
        let last = *pts.last().unwrap();
        if (first.0 - last.0).hypot(first.1 - last.1) <= 1e-3 {
            pts.pop();
        }
    }
    if pts.len() != 4 {
        return false;
    }
    let mut prev_horiz: Option<bool> = None;
    for i in 0..4 {
        let a = pts[i];
        let b = pts[(i + 1) % 4];
        let dx = (b.0 - a.0).abs();
        let dy = (b.1 - a.1).abs();
        let is_horiz = if dy <= 1e-3 && dx > 1e-3 {
            true
        } else if dx <= 1e-3 && dy > 1e-3 {
            false
        } else {
            return false;
        };
        if prev_horiz == Some(is_horiz) {
            return false;
        }
        prev_horiz = Some(is_horiz);
    }
    true
}

#[inline]
fn point_in_triangle_ccw(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    orient2d(a, b, p) >= -1e-4 && orient2d(b, c, p) >= -1e-4 && orient2d(c, a, p) >= -1e-4
}

fn triangulate_subpath_pts(raw_pts: &[(f32, f32)]) -> Vec<GpuClipVertex> {
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(raw_pts.len());
    for &p in raw_pts {
        if pts
            .last()
            .is_none_or(|&prev| (p.0 - prev.0).hypot(p.1 - prev.1) > 1e-4)
        {
            pts.push(p);
        }
    }
    if pts.len() >= 2 {
        let first = pts[0];
        let last = *pts.last().unwrap();
        if (first.0 - last.0).hypot(first.1 - last.1) <= 1e-4 {
            pts.pop();
        }
    }
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }

    let mut area2 = 0.0_f32;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        area2 += a.0 * b.1 - b.0 * a.1;
    }
    if area2.abs() <= 1e-4 {
        return Vec::new();
    }
    if area2 < 0.0 {
        pts.reverse();
    }

    let mut out = Vec::with_capacity((n - 2) * 3);
    let mut indices: Vec<usize> = (0..n).collect();
    let mut guard = 0usize;
    let max_iters = n * n;

    while indices.len() > 3 && guard < max_iters {
        guard += 1;
        let m = indices.len();
        let mut clipped = false;
        for i in 0..m {
            let i_prev = indices[(i + m - 1) % m];
            let i_curr = indices[i];
            let i_next = indices[(i + 1) % m];
            let a = pts[i_prev];
            let b = pts[i_curr];
            let c = pts[i_next];
            if orient2d(a, b, c) <= 1e-5 {
                continue;
            }
            let mut empty = true;
            for (k_idx, &idx) in indices.iter().enumerate() {
                if k_idx == (i + m - 1) % m || k_idx == i || k_idx == (i + 1) % m {
                    continue;
                }
                if point_in_triangle_ccw(pts[idx], a, b, c) {
                    empty = false;
                    break;
                }
            }
            if empty {
                out.push(GpuClipVertex::new(a.0, a.1));
                out.push(GpuClipVertex::new(b.0, b.1));
                out.push(GpuClipVertex::new(c.0, c.1));
                indices.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Self-intersecting subpath fallback: centroid fan pairs cleanly with Invert even-odd stencil.
            out.clear();
            let inv = 1.0 / (n as f32);
            let mut cx = 0.0_f32;
            let mut cy = 0.0_f32;
            for &(px, py) in &pts {
                cx += px;
                cy += py;
            }
            cx *= inv;
            cy *= inv;
            for i in 0..n {
                let a = pts[i];
                let b = pts[(i + 1) % n];
                out.push(GpuClipVertex::new(cx, cy));
                out.push(GpuClipVertex::new(a.0, a.1));
                out.push(GpuClipVertex::new(b.0, b.1));
            }
            return out;
        }
    }

    if indices.len() == 3 {
        let a = pts[indices[0]];
        let b = pts[indices[1]];
        let c = pts[indices[2]];
        out.push(GpuClipVertex::new(a.0, a.1));
        out.push(GpuClipVertex::new(b.0, b.1));
        out.push(GpuClipVertex::new(c.0, c.1));
    }
    out
}

/// Evaluates whether axis-aligned `r` is completely outside, partially clipped by, or strictly
/// inside a stack of non-rectangular clip subpath layers (`even-odd` fill per layer).
pub fn rect_relation_to_clip_polys(
    r: Rect,
    clip_polys: &[Vec<Vec<(f32, f32)>>],
) -> ClipContainment {
    if clip_polys.is_empty() {
        return ClipContainment::Inside;
    }
    if r.width <= 0.0 || r.height <= 0.0 {
        return ClipContainment::Outside;
    }

    let x0 = r.x;
    let y0 = r.y;
    let x1 = r.max_x();
    let y1 = r.max_y();
    let rect_edges = [
        ((x0, y0), (x1, y0)),
        ((x1, y0), (x1, y1)),
        ((x1, y1), (x0, y1)),
        ((x0, y1), (x0, y0)),
    ];
    let samples = [
        (x0, y0),
        (x1, y0),
        (x1, y1),
        (x0, y1),
        ((x0 + x1) * 0.5, (y0 + y1) * 0.5),
    ];

    let mut all_inside = true;
    for poly in clip_polys {
        let mut any_vertex_in_rect = false;
        let mut any_edge_cross = false;

        'poly_scan: for sub in poly {
            if sub.len() < 2 {
                continue;
            }
            for &v in sub {
                if v.0 > x0 + 1e-4 && v.0 < x1 - 1e-4 && v.1 > y0 + 1e-4 && v.1 < y1 - 1e-4 {
                    any_vertex_in_rect = true;
                    break 'poly_scan;
                }
            }
            let closed_sub = sub.len() >= 3;
            let edge_count = if closed_sub { sub.len() } else { sub.len() - 1 };
            for i in 0..edge_count {
                let a = sub[i];
                let b = sub[(i + 1) % sub.len()];
                for &(e0, e1) in &rect_edges {
                    if segments_intersect_2d(a, b, e0, e1) {
                        any_edge_cross = true;
                        break 'poly_scan;
                    }
                }
            }
        }

        if any_vertex_in_rect || any_edge_cross {
            all_inside = false;
            continue;
        }

        let mut inside_count = 0usize;
        for &(sx, sy) in &samples {
            if crate::canvas2d::point_in_subpaths_even_odd(poly, sx, sy) {
                inside_count += 1;
            }
        }
        if inside_count == 0 {
            return ClipContainment::Outside;
        }
        if inside_count < samples.len() {
            all_inside = false;
        }
    }

    if all_inside {
        ClipContainment::Inside
    } else {
        ClipContainment::Partial
    }
}

pub(super) fn push_clip_span(spans: &mut Vec<GpuClipSpan>, count: usize, index: usize, mask: Option<usize>) {
    if let Some(last) = spans.last_mut() {
        if last.end == index && last.clip_mask == mask {
            last.end = index + count;
            return;
        }
    }
    spans.push(GpuClipSpan {
        start: index,
        end: index + count,
        clip_mask: mask,
    });
}

pub(super) fn resolve_or_push_clip_mask(
    masks: &mut Vec<GpuClipMask>,
    active_clip: Option<Rect>,
    clip_polys: &[Vec<Vec<(f32, f32)>>],
) -> Option<usize> {
    if clip_polys.is_empty() {
        return None;
    }
    let bounds = active_clip?;
    if let Some((idx, _)) = masks
        .iter()
        .enumerate()
        .find(|(_, m)| m.bounds == bounds && m.layers == clip_polys)
    {
        Some(idx)
    } else {
        let idx = masks.len();
        masks.push(GpuClipMask::from_layers(bounds, clip_polys.to_vec()));
        Some(idx)
    }
}

#[inline]
pub(super) fn apply_color_opacity(c: Color, alpha_mul: f32) -> Color {
    if (alpha_mul - 1.0).abs() <= 1e-4 {
        return c;
    }
    let (r, g, b, a) = c.to_f32();
    Color::from_f32(r, g, b, (a * alpha_mul).clamp(0.0, 1.0))
}

pub(super) fn rounded_rect_subpath(bounds: Rect, radius: BorderRadius) -> Vec<(f32, f32)> {
    let hw = bounds.width * 0.5;
    let hh = bounds.height * 0.5;
    let max_r = hw.min(hh).max(0.0);
    let r_tl = radius.top_left.clamp(0.0, max_r);
    let r_tr = radius.top_right.clamp(0.0, max_r);
    let r_br = radius.bottom_right.clamp(0.0, max_r);
    let r_bl = radius.bottom_left.clamp(0.0, max_r);

    let mut pts = Vec::with_capacity(32);
    let corners = [
        (
            bounds.x + bounds.width - r_tr,
            bounds.y + r_tr,
            r_tr,
            -std::f32::consts::FRAC_PI_2,
            0.0,
        ),
        (
            bounds.x + bounds.width - r_br,
            bounds.y + bounds.height - r_br,
            r_br,
            0.0,
            std::f32::consts::FRAC_PI_2,
        ),
        (
            bounds.x + r_bl,
            bounds.y + bounds.height - r_bl,
            r_bl,
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            bounds.x + r_tl,
            bounds.y + r_tl,
            r_tl,
            std::f32::consts::PI,
            std::f32::consts::PI * 1.5,
        ),
    ];
    for (cx, cy, r, a0, a1) in corners {
        if r <= 0.25 {
            pts.push((cx, cy));
        } else {
            let steps = 6usize;
            for i in 0..=steps {
                let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
                pts.push((cx + r * a.cos(), cy + r * a.sin()));
            }
        }
    }
    pts
}

pub(super) fn compute_dashed_stroke_rect_segments(
    r: Rect,
    lw: f32,
    line_dash: &[f32],
    dash_offset: f32,
) -> Vec<Rect> {
    let mut out = Vec::new();
    let period: f32 = line_dash.iter().copied().sum();
    if line_dash.is_empty() || period <= 1e-4 || lw <= 0.0 || r.width <= 0.0 || r.height <= 0.0 {
        return out;
    }
    let half = lw * 0.5;
    let mut phase = dash_offset.rem_euclid(period);
    let mut dash_idx = 0usize;
    while dash_idx < line_dash.len() && phase >= line_dash[dash_idx] {
        phase -= line_dash[dash_idx];
        dash_idx = (dash_idx + 1) % line_dash.len();
    }
    let mut rem = (line_dash[dash_idx] - phase).max(0.0);

    // Edges clockwise matching Cairo/framebuffer: Top, Right, Bottom, Left
    let edges = [
        (0u8, r.width),
        (1u8, r.height),
        (2u8, r.width),
        (3u8, r.height),
    ];
    for (edge_id, edge_len) in edges {
        if edge_len <= 1e-4 {
            continue;
        }
        let mut cursor = 0.0_f32;
        while cursor < edge_len {
            if rem <= 1e-4 {
                dash_idx = (dash_idx + 1) % line_dash.len();
                rem = line_dash[dash_idx];
                if rem <= 1e-4 {
                    break;
                }
            }
            let step = rem.min(edge_len - cursor);
            if dash_idx.is_multiple_of(2) && step > 1e-4 {
                let s0 = cursor;
                let s1 = cursor + step;
                let seg_rect = match edge_id {
                    0 => Rect::new(r.x + s0, r.y - half, s1 - s0, lw),
                    1 => Rect::new(r.x + r.width - half, r.y + s0, lw, s1 - s0),
                    2 => Rect::new(r.x + r.width - s1, r.y + r.height - half, s1 - s0, lw),
                    _ => Rect::new(r.x - half, r.y + r.height - s1, lw, s1 - s0),
                };
                out.push(seg_rect);
            }
            cursor += step;
            rem -= step;
        }
    }
    out
}
