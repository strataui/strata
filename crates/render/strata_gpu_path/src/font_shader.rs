//! Analytical GPU Font Curve Shaders and In-VRAM Text Rasterization (Slug / Loop-Blinn algorithm).
//!
//! Provides hardware-accelerated resolution-independent vector font rendering by evaluating
//! quadratic Bézier curves and winding numbers directly in fragment shaders.

use crate::curve::{QuadraticBezier, Rect2D};
use crate::font_cache::AnalyticGlyph;

/// Embedded WGSL shader for Slug / Loop-Blinn analytical GPU font curve rasterization.
pub const WGSL_SLUG_FONT_SHADER: &str = r#"
struct VertexInput {
    @location(0) position: vec2<f32>, // Unit quad [0, 0] to [1, 1]
};

struct InstanceInput {
    @location(1) bounds: vec4<f32>,      // [x, y, width, height] in screen pixels
    @location(2) color: vec4<f32>,       // Text color RGBA
    @location(3) curve_range: vec2<u32>, // [start_index, count] in glyph curve storage buffer
    @location(4) clip_rect: vec4<f32>,   // Scissor clipping rectangle
    @location(5) glyph_bounds: vec4<f32>,// Normalized [min_x, min_y, max_x, max_y] of glyph design space
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) pixel_pos: vec2<f32>,
    @location(1) glyph_coord: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) @interpolate(flat) curve_range: vec2<u32>,
    @location(4) clip_rect: vec4<f32>,
    @location(5) @interpolate(flat) pixel_to_glyph_scale: f32,
};

struct Uniforms {
    viewport_size: vec2<f32>,
    dpr: f32,
    _pad: f32,
};

struct GpuGlyphCurve {
    p0: vec2<f32>,
    p1: vec2<f32>,
    p2: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var<storage, read> glyph_curves: array<GpuGlyphCurve>;

@vertex
fn vs_main(model: VertexInput, instance: InstanceInput) -> VertexOutput {
    var out: VertexOutput;

    let pixel_coords = instance.bounds.xy + model.position * instance.bounds.zw;
    let ndc_x = (pixel_coords.x / uniforms.viewport_size.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (pixel_coords.y / uniforms.viewport_size.y) * 2.0;

    out.clip_position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.pixel_pos = pixel_coords;

    // Map unit quad to normalized glyph design coordinates
    let glyph_size = instance.glyph_bounds.zw - instance.glyph_bounds.xy;
    out.glyph_coord = instance.glyph_bounds.xy + model.position * glyph_size;

    out.color = instance.color;
    out.curve_range = instance.curve_range;
    out.clip_rect = instance.clip_rect;
    out.pixel_to_glyph_scale = glyph_size.y / max(instance.bounds.w, 1.0);

    return out;
}

// Solves quadratic equation a*t^2 - 2*b*t + c = 0 returning (t1_downward, t2_upward)
// or (-1.0, -1.0) when discriminant < 0.
fn solve_quadratic_roots(a: f32, b: f32, c: f32) -> vec2<f32> {
    if (abs(a) < 1e-6) {
        if (abs(b) < 1e-6) {
            return vec2<f32>(-1.0, -1.0);
        }
        let t = c / (2.0 * b);
        return vec2<f32>(t, t);
    }
    let discr = b * b - a * c;
    if (discr < 0.0) {
        return vec2<f32>(-1.0, -1.0);
    }
    let d = sqrt(discr);
    // t1 always has dy/dt = -2*d <= 0 (downward); t2 always has dy/dt = +2*d >= 0 (upward).
    return vec2<f32>((b - d) / a, (b + d) / a);
}

// Distance from point P to line segment
fn dist_to_segment(p: vec2<f32>, p0: vec2<f32>, p2: vec2<f32>) -> f32 {
    let v = p2 - p0;
    let w = p - p0;
    let c1 = dot(w, v);
    let c2 = dot(v, v);
    let t = clamp(c1 / max(c2, 1e-6), 0.0, 1.0);
    let proj = p0 + t * v;
    return length(p - proj);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // 1. Scissor clipping
    if (in.pixel_pos.x < in.clip_rect.x || in.pixel_pos.x > in.clip_rect.x + in.clip_rect.z ||
        in.pixel_pos.y < in.clip_rect.y || in.pixel_pos.y > in.clip_rect.y + in.clip_rect.w) {
        discard;
    }

    let p = in.glyph_coord;
    var winding: i32 = 0;
    var min_dist: f32 = 1e6;

    let start = in.curve_range.x;
    let count = in.curve_range.y;
    let total_curves = arrayLength(&glyph_curves);

    for (var i = 0u; i < count; i = i + 1u) {
        let curve_idx = start + i;
        if (curve_idx >= total_curves) {
            break;
        }
        let curve = glyph_curves[curve_idx];

        let p0 = curve.p0;
        let p1 = curve.p1;
        let p2 = curve.p2;

        // Shift curve relative to sample point p for exact half-open horizontal ray (+X) crossing.
        let q0 = p0 - p;
        let q1 = p1 - p;
        let q2 = p2 - p;

        // Exact 3-bit Slug root eligibility classification (half-open: y <= 0 vs y > 0)
        // Guarantees shared contour vertices are never double-counted or missed.
        let s0 = select(0u, 1u, q0.y > 0.0);
        let s1 = select(0u, 2u, q1.y > 0.0);
        let s2 = select(0u, 4u, q2.y > 0.0);
        let code = s0 | s1 | s2;

        if (code != 0u && code != 7u) {
            // y(t) = a * t^2 - 2 * b * t + c
            let a = q0.y - 2.0 * q1.y + q2.y;
            let b = q0.y - q1.y;
            let c = q0.y;

            let use_t1 = (code == 1u || code == 2u || code == 3u || code == 5u);
            let use_t2 = (code == 2u || code == 4u || code == 5u || code == 6u);

            let roots = solve_quadratic_roots(a, b, c);
            if (roots.x >= -0.5 || roots.y >= -0.5) {
                if (use_t1 && !(abs(a) < 1e-6 && use_t2)) {
                    let t1 = roots.x;
                    let u1 = 1.0 - t1;
                    let x1 = u1 * u1 * q0.x + 2.0 * u1 * t1 * q1.x + t1 * t1 * q2.x;
                    if (x1 > 0.0) {
                        winding = winding - 1;
                    }
                }
                if (use_t2 && !(abs(a) < 1e-6 && use_t1)) {
                    let t2 = roots.y;
                    let u2 = 1.0 - t2;
                    let x2 = u2 * u2 * q0.x + 2.0 * u2 * t2 * q1.x + t2 * t2 * q2.x;
                    if (x2 > 0.0) {
                        winding = winding + 1;
                    }
                }
            }
        }

        // 2-segment quadratic midpoint distance for smooth anti-aliasing on curved strokes
        let mid = 0.25 * p0 + 0.5 * p1 + 0.25 * p2;
        let d = min(dist_to_segment(p, p0, mid), dist_to_segment(p, mid, p2));
        min_dist = min(min_dist, d);
    }

    // Convert glyph-space distance to screen pixels
    let pixel_dist = min_dist / max(in.pixel_to_glyph_scale, 1e-4);

    let inside = (winding != 0);
    var alpha: f32 = 0.0;
    if (inside) {
        alpha = clamp(0.5 + pixel_dist, 0.0, 1.0);
    } else {
        alpha = clamp(0.5 - pixel_dist, 0.0, 1.0);
    }

    if (alpha <= 0.001) {
        discard;
    }

    return vec4<f32>(in.color.rgb, in.color.a * alpha);
}
"#;

/// GPU representation of a glyph quad instance.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuGlyphInstance {
    pub bounds: [f32; 4],       // [x, y, width, height] in screen pixels
    pub color: [f32; 4],        // RGBA
    pub curve_range: [u32; 2],  // [start_index, count] in curve storage buffer
    pub clip_rect: [f32; 4],    // [x, y, width, height]
    pub glyph_bounds: [f32; 4], // [min_x, min_y, max_x, max_y] design space
}

/// GPU representation of a packed quadratic Bézier curve contour.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuGlyphCurve {
    pub p0: [f32; 2],
    pub p1: [f32; 2],
    pub p2: [f32; 2],
    pub _pad: [f32; 2],
}

impl GpuGlyphCurve {
    /// Constructs a packed GPU curve from a `QuadraticBezier`.
    pub fn from_quadratic(curve: &QuadraticBezier) -> Self {
        Self {
            p0: [curve.p0.x, curve.p0.y],
            p1: [curve.p1.x, curve.p1.y],
            p2: [curve.p2.x, curve.p2.y],
            _pad: [0.0, 0.0],
        }
    }
}

/// Maximum number of quadratic Bézier curve segments permissible in a single GPU draw batch.
pub const MAX_GLYPH_CURVES: usize = 1_048_576;
/// Maximum number of glyph instances permissible in a single GPU draw batch.
pub const MAX_GLYPH_INSTANCES: usize = 65_536;

/// VRAM-ready batch buffer packing analytical glyph instances and curves.
#[derive(Debug, Default)]
pub struct SlugGlyphBuffer {
    pub instances: Vec<GpuGlyphInstance>,
    pub curves: Vec<GpuGlyphCurve>,
    current_fence: std::sync::atomic::AtomicU64,
}

impl Clone for SlugGlyphBuffer {
    fn clone(&self) -> Self {
        Self {
            instances: self.instances.clone(),
            curves: self.curves.clone(),
            current_fence: std::sync::atomic::AtomicU64::new(
                self.current_fence
                    .load(std::sync::atomic::Ordering::Relaxed),
            ),
        }
    }
}

impl SlugGlyphBuffer {
    /// Creates a new empty glyph buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears both instance and curve buffers for the next frame.
    pub fn clear(&mut self) {
        self.instances.clear();
        self.curves.clear();
    }

    /// Advances and returns the hardware synchronization fence.
    pub fn sync_barrier(&self) -> u64 {
        self.current_fence
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1
    }

    /// Verifies whether the hardware fence has been signaled.
    pub fn is_fence_synchronized(&self, fence: u64) -> bool {
        self.current_fence.load(std::sync::atomic::Ordering::SeqCst) >= fence
    }

    /// Appends an analytical glyph to the draw batch with buffer bounds validation.
    pub fn push_glyph(
        &mut self,
        glyph: &AnalyticGlyph,
        screen_bounds: Rect2D,
        color: [f32; 4],
        clip_rect: Rect2D,
    ) -> bool {
        self.push_glyph_with_bounds(glyph, screen_bounds, glyph.bounds, color, clip_rect)
    }

    /// Appends an analytical glyph to the draw batch with an explicit design-space `glyph_bounds`
    /// mapping (e.g., expanded by a 1px AA margin matching `screen_bounds`).
    pub fn push_glyph_with_bounds(
        &mut self,
        glyph: &AnalyticGlyph,
        screen_bounds: Rect2D,
        glyph_bounds: Rect2D,
        color: [f32; 4],
        clip_rect: Rect2D,
    ) -> bool {
        if self.instances.len() >= MAX_GLYPH_INSTANCES
            || self.curves.len() + glyph.curves.len() > MAX_GLYPH_CURVES
        {
            return false;
        }

        let start_index = self.curves.len() as u32;
        let count = glyph.curves.len() as u32;

        for c in &glyph.curves {
            self.curves.push(GpuGlyphCurve::from_quadratic(c));
        }

        let instance = GpuGlyphInstance {
            bounds: [
                screen_bounds.min_x,
                screen_bounds.min_y,
                screen_bounds.width(),
                screen_bounds.height(),
            ],
            color,
            curve_range: [start_index, count],
            clip_rect: [
                clip_rect.min_x,
                clip_rect.min_y,
                clip_rect.width(),
                clip_rect.height(),
            ],
            glyph_bounds: [
                glyph_bounds.min_x,
                glyph_bounds.min_y,
                glyph_bounds.max_x,
                glyph_bounds.max_y,
            ],
        };

        self.instances.push(instance);
        true
    }

    /// Returns byte slice of instance buffer for direct GPU upload.
    pub fn instances_as_bytes(&self) -> &[u8] {
        unsafe {
            std::slice::from_raw_parts(
                self.instances.as_ptr() as *const u8,
                self.instances.len() * std::mem::size_of::<GpuGlyphInstance>(),
            )
        }
    }

    /// Returns byte slice of curve storage buffer for direct GPU upload.
    pub fn curves_as_bytes(&self) -> &[u8] {
        unsafe {
            std::slice::from_raw_parts(
                self.curves.as_ptr() as *const u8,
                self.curves.len() * std::mem::size_of::<GpuGlyphCurve>(),
            )
        }
    }
}

/// Solves quadratic equation A*t^2 + B*t + C = 0 returning valid roots in [0, 1].
pub fn solve_quadratic_roots_f32(a: f32, b: f32, c: f32) -> (Option<f32>, Option<f32>) {
    if a.abs() < 1e-6 {
        if b.abs() < 1e-6 {
            return (None, None);
        }
        let t = -c / b;
        if (0.0..=1.0).contains(&t) {
            return (Some(t), None);
        }
        return (None, None);
    }

    let discr = b * b - 4.0 * a * c;
    if discr < 0.0 {
        return (None, None);
    }

    let sqrt_d = discr.sqrt();
    let t1 = (-b - sqrt_d) / (2.0 * a);
    let t2 = (-b + sqrt_d) / (2.0 * a);

    let r1 = if (0.0..=1.0).contains(&t1) {
        Some(t1)
    } else {
        None
    };
    let r2 = if (0.0..=1.0).contains(&t2) {
        Some(t2)
    } else {
        None
    };
    (r1, r2)
}

/// Evaluates Slug-tier analytical subpixel glyph coverage at a given design/glyph point.
///
/// Returns subpixel coverage alpha in [0.0, 1.0] without polygon tessellation at any zoom scale.
pub fn evaluate_slug_analytical_coverage(
    glyph: &AnalyticGlyph,
    p: [f32; 2],
    pixel_scale: f32,
) -> f32 {
    let mut winding: i32 = 0;
    let mut min_dist: f32 = 1e6;

    for curve in &glyph.curves {
        let p0 = [curve.p0.x, curve.p0.y];
        let p1 = [curve.p1.x, curve.p1.y];
        let p2 = [curve.p2.x, curve.p2.y];

        let a = p0[1] - 2.0 * p1[1] + p2[1];
        let b = 2.0 * (p1[1] - p0[1]);
        let c = p0[1] - p[1];

        let (r1, r2) = solve_quadratic_roots_f32(a, b, c);

        for t in [r1, r2].into_iter().flatten() {
            let u = 1.0 - t;
            let x = u * u * p0[0] + 2.0 * u * t * p1[0] + t * t * p2[0];
            if x > p[0] {
                let dy = 2.0 * a * t + b;
                if dy > 0.0 {
                    winding += 1;
                } else if dy < 0.0 {
                    winding -= 1;
                }
            }
        }

        // Segment distance
        let v = [p2[0] - p0[0], p2[1] - p0[1]];
        let w = [p[0] - p0[0], p[1] - p0[1]];
        let c1 = w[0] * v[0] + w[1] * v[1];
        let c2 = v[0] * v[0] + v[1] * v[1];
        let t = (c1 / c2.max(1e-6)).clamp(0.0, 1.0);
        let proj = [p0[0] + t * v[0], p0[1] + t * v[1]];
        let d = ((p[0] - proj[0]).powi(2) + (p[1] - proj[1]).powi(2)).sqrt();
        min_dist = min_dist.min(d);
    }

    let pixel_dist = min_dist / pixel_scale.max(1e-4);
    let inside = winding != 0;
    if inside {
        (0.5 + pixel_dist).clamp(0.0, 1.0)
    } else {
        (0.5 - pixel_dist).clamp(0.0, 1.0)
    }
}
