//! Analytical Signed Distance Field (SDF) 2D Rasterizer & Headless Software FrameBuffer.

use crate::compositor::{DisplayList, DrawCommand};
use std::collections::HashMap;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::Path;
use strata_layout::Rect;
use strata_style::effects::ClipPath;
use strata_style::types::{BlendMode, BoxShadow, Color, ColorStop};

const SVG_MASK_CACHE_MAX_ENTRIES: usize = 512;
const SVG_MASK_CACHE_MAX_DIM: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SvgMaskCacheKey {
    path_hash: u64,
    width_q: u32,
    height_q: u32,
    vb_w_bits: u32,
    vb_h_bits: u32,
    is_stroke: bool,
    stroke_w_bits: u32,
    linecap: u8,
    linejoin: u8,
    dash_hash: u64,
    fill_rule: u8,
    frac_x_bucket: u8,
    frac_y_bucket: u8,
}

#[derive(Debug, Clone)]
struct SvgRasterizedMask {
    offset_x: i32,
    offset_y: i32,
    width: usize,
    height: usize,
    alpha: Vec<u8>,
}

fn hash_bytes_fnv(bytes: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

fn hash_f32_slice(vals: &[f32]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for &v in vals {
        v.to_bits().hash(&mut h);
    }
    h.finish()
}

/// Analytical Signed Distance Field for a rounded rectangle.
///
/// Mathematical formula:
/// Given point `p` relative to center of box with half-extents `b` and corner radius `r`:
/// `q = |p| - b + r`
/// `d = length(max(q, 0)) + min(max(q.x, q.y), 0) - r`
#[inline(always)]
pub fn sd_rounded_rect(px: f32, py: f32, half_w: f32, half_h: f32, r: f32) -> f32 {
    let r = r.min(half_w).min(half_h).max(0.0);
    let qx = px.abs() - half_w + r;
    let qy = py.abs() - half_h + r;

    let len = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    len + inside - r
}

/// Computes pixel coverage weight [0.0, 1.0] from signed distance.
#[inline(always)]
pub fn sdf_coverage(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

/// Standard sRGB gamma exponent for perceptual linearity compensation.
pub const SRGB_GAMMA: f32 = 2.2;

/// Converts an 8-bit sRGB value [0..255] to linear luminance [0.0..1.0].
#[inline]
pub fn srgb_to_linear(v: u8) -> f32 {
    let s = v as f32 / 255.0;
    s.powf(SRGB_GAMMA)
}

/// Converts linear luminance [0.0..1.0] to an 8-bit sRGB value [0..255].
#[inline]
pub fn linear_to_srgb(l: f32) -> u8 {
    let l_clamped = l.clamp(0.0, 1.0);
    let s = l_clamped.powf(1.0 / SRGB_GAMMA);
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Authentic analytical software rasterizer alias matching FrameBuffer.
pub type Rasterizer = FrameBuffer;

/// Computes 3 box-blur half-radii approximating a Gaussian with standard deviation `sigma`.
fn fill_gaussian_kernel(kernel: &mut Vec<f32>, radius: f32) -> isize {
    let radius_clamped = radius.min(64.0);
    let sigma = (radius_clamped * 0.5).max(0.5);
    let n = 3.0f32;
    let w_ideal = ((12.0 * sigma * sigma / n) + 1.0).sqrt();
    let mut wl = (w_ideal.floor() as usize).max(1);
    if wl % 2 == 0 {
        wl = wl.saturating_sub(1).max(1);
    }
    let wu = wl + 2;
    let m_ideal =
        (12.0 * sigma * sigma - n * (wl * wl) as f32 - 4.0 * n * wl as f32 - 3.0 * n)
            / (-4.0 * wl as f32 - 4.0);
    let m = m_ideal.round().clamp(0.0, n) as usize;
    let r0 = (if 0 < m { wl } else { wu } / 2) as f32;
    let r1 = (if 1 < m { wl } else { wu } / 2) as f32;
    let r2 = (if 2 < m { wl } else { wu } / 2) as f32;
    kernel.clear();
    if kernel.capacity() < 3 {
        kernel.reserve(3 - kernel.capacity());
    }
    kernel.push(r0);
    kernel.push(r1);
    kernel.push(r2);
    r2.max(1.0) as isize
}

/// Runs a single O(rw * rh) horizontal sliding-window box blur (`src -> dst`) with edge clamping.
#[inline]
fn box_blur_h_rgba(src: &[f32], dst: &mut [f32], rw: usize, rh: usize, radius: usize) {
    if radius == 0 || rw == 0 || rh == 0 {
        dst[..rw * rh * 4].copy_from_slice(&src[..rw * rh * 4]);
        return;
    }
    let r = radius.min(rw.saturating_sub(1).max(1));
    let inv = 1.0 / (2 * r + 1) as f32;
    let max_x = rw - 1;
    for y in 0..rh {
        let row = y * rw * 4;
        let first_i = row;
        let last_i = row + max_x * 4;
        let mut acc0 = src[first_i] * (r + 1) as f32;
        let mut acc1 = src[first_i + 1] * (r + 1) as f32;
        let mut acc2 = src[first_i + 2] * (r + 1) as f32;
        let mut acc3 = src[first_i + 3] * (r + 1) as f32;
        for j in 1..=r {
            let si = row + j.min(max_x) * 4;
            acc0 += src[si];
            acc1 += src[si + 1];
            acc2 += src[si + 2];
            acc3 += src[si + 3];
        }
        for x in 0..rw {
            let di = row + x * 4;
            dst[di] = acc0 * inv;
            dst[di + 1] = acc1 * inv;
            dst[di + 2] = acc2 * inv;
            dst[di + 3] = acc3 * inv;

            let rem_i = if x >= r { row + (x - r) * 4 } else { first_i };
            let add_x = x + r + 1;
            let add_i = if add_x <= max_x {
                row + add_x * 4
            } else {
                last_i
            };
            acc0 += src[add_i] - src[rem_i];
            acc1 += src[add_i + 1] - src[rem_i + 1];
            acc2 += src[add_i + 2] - src[rem_i + 2];
            acc3 += src[add_i + 3] - src[rem_i + 3];
        }
    }
}

/// Runs a single O(rw * rh) vertical sliding-window box blur (`src -> dst`) with edge clamping.
#[inline]
fn box_blur_v_rgba(src: &[f32], dst: &mut [f32], rw: usize, rh: usize, radius: usize) {
    if radius == 0 || rw == 0 || rh == 0 {
        dst[..rw * rh * 4].copy_from_slice(&src[..rw * rh * 4]);
        return;
    }
    let r = radius.min(rh.saturating_sub(1).max(1));
    let inv = 1.0 / (2 * r + 1) as f32;
    let stride = rw * 4;
    let max_y = rh - 1;
    for x in 0..rw {
        let col = x * 4;
        let first_i = col;
        let last_i = max_y * stride + col;
        let mut acc0 = src[first_i] * (r + 1) as f32;
        let mut acc1 = src[first_i + 1] * (r + 1) as f32;
        let mut acc2 = src[first_i + 2] * (r + 1) as f32;
        let mut acc3 = src[first_i + 3] * (r + 1) as f32;
        for j in 1..=r {
            let si = j.min(max_y) * stride + col;
            acc0 += src[si];
            acc1 += src[si + 1];
            acc2 += src[si + 2];
            acc3 += src[si + 3];
        }
        for y in 0..rh {
            let di = y * stride + col;
            dst[di] = acc0 * inv;
            dst[di + 1] = acc1 * inv;
            dst[di + 2] = acc2 * inv;
            dst[di + 3] = acc3 * inv;

            let rem_i = if y >= r {
                (y - r) * stride + col
            } else {
                first_i
            };
            let add_y = y + r + 1;
            let add_i = if add_y <= max_y {
                add_y * stride + col
            } else {
                last_i
            };
            acc0 += src[add_i] - src[rem_i];
            acc1 += src[add_i + 1] - src[rem_i + 1];
            acc2 += src[add_i + 2] - src[rem_i + 2];
            acc3 += src[add_i + 3] - src[rem_i + 3];
        }
    }
}

/// Runs an O(rw * rh) 3-pass sliding-window box blur approximating a Gaussian in-place on `work`
/// (`rw * rh * 4` floats), reusing `temp` with zero per-call heap allocations.
/// For large radii (`r >= 8.0 && rw >= 32 && rh >= 32`), downsamples 2x into `temp` and upsamples
/// back into `work` for 4x lower CPU cost.
fn separable_gaussian_blur_rgba(
    work: &mut [f32],
    temp: &mut Vec<f32>,
    kernel: &[f32],
    _half_k: isize,
    rw: usize,
    rh: usize,
) {
    let needed = rw * rh * 4;
    if temp.len() < needed {
        temp.resize(needed, 0.0);
    }
    let r0 = kernel.first().copied().unwrap_or(1.0).max(0.0);
    let r1 = kernel.get(1).copied().unwrap_or(r0).max(0.0);
    let r2 = kernel.get(2).copied().unwrap_or(r1).max(0.0);

    // 2x downsample path fits comfortably inside `temp` (2 * dw * dh <= rw * rh / 2 <= rw * rh).
    if r2 >= 4.0 && rw >= 32 && rh >= 32 {
        let dw = (rw / 2).max(1);
        let dh = (rh / 2).max(1);
        let dlen = dw * dh * 4;
        let (da, db) = temp[..dlen * 2].split_at_mut(dlen);
        for dy in 0..dh {
            let sy0 = (dy * 2).min(rh - 1);
            let sy1 = (dy * 2 + 1).min(rh - 1);
            for dx in 0..dw {
                let sx0 = (dx * 2).min(rw - 1);
                let sx1 = (dx * 2 + 1).min(rw - 1);
                let i00 = (sy0 * rw + sx0) * 4;
                let i10 = (sy0 * rw + sx1) * 4;
                let i01 = (sy1 * rw + sx0) * 4;
                let i11 = (sy1 * rw + sx1) * 4;
                let di = (dy * dw + dx) * 4;
                for c in 0..4 {
                    da[di + c] =
                        0.25 * (work[i00 + c] + work[i10 + c] + work[i01 + c] + work[i11 + c]);
                }
            }
        }
        for r in [
            (r0 * 0.5).round() as usize,
            (r1 * 0.5).round() as usize,
            (r2 * 0.5).round() as usize,
        ] {
            if r > 0 {
                box_blur_h_rgba(da, db, dw, dh, r);
                box_blur_v_rgba(db, da, dw, dh, r);
            }
        }
        // Bilinear upsample `da` back into `work`.
        let max_dx = (dw - 1) as f32;
        let max_dy = (dh - 1) as f32;
        let sx_scale = dw as f32 / rw as f32;
        let sy_scale = dh as f32 / rh as f32;
        for y in 0..rh {
            let fy = ((y as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, max_dy);
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(dh - 1);
            let ty = fy - y0 as f32;
            let ity = 1.0 - ty;
            for x in 0..rw {
                let fx = ((x as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, max_dx);
                let x0 = fx.floor() as usize;
                let x1 = (x0 + 1).min(dw - 1);
                let tx = fx - x0 as f32;
                let itx = 1.0 - tx;
                let i00 = (y0 * dw + x0) * 4;
                let i10 = (y0 * dw + x1) * 4;
                let i01 = (y1 * dw + x0) * 4;
                let i11 = (y1 * dw + x1) * 4;
                let wi = (y * rw + x) * 4;
                for c in 0..4 {
                    let top = da[i00 + c] * itx + da[i10 + c] * tx;
                    let bot = da[i01 + c] * itx + da[i11 + c] * tx;
                    work[wi + c] = top * ity + bot * ty;
                }
            }
        }
        return;
    }

    let tmp = &mut temp[..needed];
    let src = &mut work[..needed];
    for r in [r0.round() as usize, r1.round() as usize, r2.round() as usize] {
        if r > 0 {
            box_blur_h_rgba(src, tmp, rw, rh, r);
            box_blur_v_rgba(tmp, src, rw, rh, r);
        }
    }
}

/// Headless in-memory RGBA pixel canvas for software rasterization and automated testing.
#[derive(Debug, Clone)]
pub struct FrameBuffer {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>, // 4 bytes per pixel: [R, G, B, A]
    pub clip_mask_stack: Vec<Vec<u8>>,
    blur_work: Vec<f32>,
    blur_temp: Vec<f32>,
    blur_kernel: Vec<f32>,
    svg_mask_cache: HashMap<SvgMaskCacheKey, SvgRasterizedMask>,
}

impl PartialEq for FrameBuffer {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.pixels == other.pixels
            && self.clip_mask_stack == other.clip_mask_stack
    }
}

impl FrameBuffer {
    /// Creates a new frame buffer initialized to transparent black.
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width * height * 4],
            clip_mask_stack: Vec::new(),
            blur_work: Vec::new(),
            blur_temp: Vec::new(),
            blur_kernel: Vec::new(),
            svg_mask_cache: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn svg_mask_cache_len(&self) -> usize {
        self.svg_mask_cache.len()
    }

    #[cfg(test)]
    pub(crate) fn blur_scratch_capacities(&self) -> (usize, usize, usize) {
        (
            self.blur_work.capacity(),
            self.blur_temp.capacity(),
            self.blur_kernel.capacity(),
        )
    }

    /// Clears the entire buffer with a solid color.
    pub fn clear(&mut self, color: Color) {
        let (r, g, b, a) = color.to_rgba8();
        for chunk in self.pixels.chunks_exact_mut(4) {
            chunk[0] = r;
            chunk[1] = g;
            chunk[2] = b;
            chunk[3] = a;
        }
    }

    /// Clears an axis-aligned rectangular region with a solid color.
    pub fn clear_rect(&mut self, rect: Rect, color: Color) {
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(rect, None);
        let (r, g, b, a) = color.to_rgba8();
        for y in min_y..max_y {
            let row_start = (y * self.width + min_x) * 4;
            let row_end = (y * self.width + max_x) * 4;
            for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                chunk[0] = r;
                chunk[1] = g;
                chunk[2] = b;
                chunk[3] = a;
            }
        }
    }

    /// Reads a pixel at (x, y).
    #[inline]
    pub fn get_pixel(&self, x: usize, y: usize) -> Color {
        if x >= self.width || y >= self.height {
            return Color::TRANSPARENT;
        }
        let idx = (y * self.width + x) * 4;
        Color::rgba(
            self.pixels[idx],
            self.pixels[idx + 1],
            self.pixels[idx + 2],
            self.pixels[idx + 3],
        )
    }

    /// Safe zero-copy byte slice view of raw RGBA pixel data.
    #[inline]
    pub fn as_raw_bytes(&self) -> &[u8] {
        &self.pixels
    }

    /// Writes a pixel at (x, y) with standard alpha blending (Porter-Duff Over).
    #[inline]
    pub fn set_pixel(&mut self, x: usize, y: usize, mut src: Color) {
        if x >= self.width || y >= self.height {
            return;
        }
        if let Some(mask) = self.clip_mask_stack.last() {
            let mask_val = mask[y * self.width + x];
            if mask_val == 0 {
                return;
            }
            if mask_val < 255 {
                let cov = mask_val as f32 / 255.0;
                src = Color::from_f32(src.r(), src.g(), src.b(), src.a() * cov);
            }
        }
        let src_a = src.a();
        if src_a <= 0.001 {
            return;
        }

        let idx = (y * self.width + x) * 4;
        let dst_r = self.pixels[idx] as f32 / 255.0;
        let dst_g = self.pixels[idx + 1] as f32 / 255.0;
        let dst_b = self.pixels[idx + 2] as f32 / 255.0;
        let dst_a = self.pixels[idx + 3] as f32 / 255.0;

        let out_a = src_a + dst_a * (1.0 - src_a);
        if out_a > 1e-5 {
            let out_r = (src.r() * src_a + dst_r * dst_a * (1.0 - src_a)) / out_a;
            let out_g = (src.g() * src_a + dst_g * dst_a * (1.0 - src_a)) / out_a;
            let out_b = (src.b() * src_a + dst_b * dst_a * (1.0 - src_a)) / out_a;

            self.pixels[idx] = (out_r * 255.0).round() as u8;
            self.pixels[idx + 1] = (out_g * 255.0).round() as u8;
            self.pixels[idx + 2] = (out_b * 255.0).round() as u8;
            self.pixels[idx + 3] = (out_a * 255.0).round() as u8;
        }
    }

    /// Blends glyph coverage into the framebuffer at (x, y) with non-linear sRGB gamma compensation (gamma = 2.2).
    ///
    /// Prevents optical thinning and dark halos when rendering light text on dark backgrounds
    /// by performing alpha compositing in physically linear luminance space.
    pub fn blend_glyph_coverage(&mut self, x: usize, y: usize, color: Color, mut coverage: f32) {
        if x >= self.width || y >= self.height || coverage <= 0.001 {
            return;
        }

        if let Some(mask) = self.clip_mask_stack.last() {
            let mask_val = mask[y * self.width + x];
            if mask_val == 0 {
                return;
            }
            if mask_val < 255 {
                coverage *= mask_val as f32 / 255.0;
            }
        }

        let src_a = (color.a() * coverage).clamp(0.0, 1.0);
        if src_a <= 0.001 {
            return;
        }

        let idx = (y * self.width + x) * 4;
        let dst_r_byte = self.pixels[idx];
        let dst_g_byte = self.pixels[idx + 1];
        let dst_b_byte = self.pixels[idx + 2];
        let dst_a = self.pixels[idx + 3] as f32 / 255.0;

        // Convert destination sRGB values to linear luminance
        let dst_r_lin = srgb_to_linear(dst_r_byte);
        let dst_g_lin = srgb_to_linear(dst_g_byte);
        let dst_b_lin = srgb_to_linear(dst_b_byte);

        // Convert source sRGB values to linear luminance
        let (sr, sg, sb, _) = color.to_rgba8();
        let src_r_lin = srgb_to_linear(sr);
        let src_g_lin = srgb_to_linear(sg);
        let src_b_lin = srgb_to_linear(sb);

        // Porter-Duff Over in linear space
        let out_a = src_a + dst_a * (1.0 - src_a);
        if out_a > 1e-5 {
            let out_r_lin = (src_r_lin * src_a + dst_r_lin * dst_a * (1.0 - src_a)) / out_a;
            let out_g_lin = (src_g_lin * src_a + dst_g_lin * dst_a * (1.0 - src_a)) / out_a;
            let out_b_lin = (src_b_lin * src_a + dst_b_lin * dst_a * (1.0 - src_a)) / out_a;

            self.pixels[idx] = linear_to_srgb(out_r_lin);
            self.pixels[idx + 1] = linear_to_srgb(out_g_lin);
            self.pixels[idx + 2] = linear_to_srgb(out_b_lin);
            self.pixels[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    /// Renders an axis-aligned solid rectangle.
    pub fn draw_rect(&mut self, bounds: Rect, color: Color, clip: Option<Rect>) {
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);

        for y in min_y..max_y {
            for x in min_x..max_x {
                self.set_pixel(x, y, color);
            }
        }
    }

    /// Renders an anti-aliased rounded rectangle via Signed Distance Fields.
    pub fn draw_rounded_rect(
        &mut self,
        bounds: Rect,
        color: Color,
        radius: f32,
        border_width: f32,
        border_color: Option<Color>,
        clip: Option<Rect>,
    ) {
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);
        let center_x = bounds.x + bounds.width * 0.5;
        let center_y = bounds.y + bounds.height * 0.5;
        let half_w = bounds.width * 0.5;
        let half_h = bounds.height * 0.5;

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - center_y;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - center_x;

                let d = sd_rounded_rect(px, py, half_w, half_h, radius);
                let alpha = sdf_coverage(d);

                if alpha > 0.0 {
                    if let Some(b_color) = border_color.filter(|_| border_width > 0.0) {
                        let inner_d = d + border_width;
                        let inner_alpha = sdf_coverage(inner_d);

                        // Blend border with inner fill
                        let effective_color = Color::rgba(
                            (b_color.r() * 255.0) as u8,
                            (b_color.g() * 255.0) as u8,
                            (b_color.b() * 255.0) as u8,
                            (b_color.a() * alpha * (1.0 - inner_alpha) * 255.0) as u8,
                        );
                        self.set_pixel(x, y, effective_color);

                        let fill_color = Color::rgba(
                            (color.r() * 255.0) as u8,
                            (color.g() * 255.0) as u8,
                            (color.b() * 255.0) as u8,
                            (color.a() * inner_alpha * 255.0) as u8,
                        );
                        self.set_pixel(x, y, fill_color);
                    } else {
                        let blended = Color::rgba(
                            (color.r() * 255.0) as u8,
                            (color.g() * 255.0) as u8,
                            (color.b() * 255.0) as u8,
                            (color.a() * alpha * 255.0) as u8,
                        );
                        self.set_pixel(x, y, blended);
                    }
                }
            }
        }
    }

    /// Renders a CSS box-shadow using smoothed SDF drop shadow approximation.
    pub fn draw_shadow(&mut self, bounds: Rect, shadow: &BoxShadow, clip: Option<Rect>) {
        if shadow.color.a() <= 0.001 {
            return;
        }

        let shadow_bounds = Rect::new(
            bounds.x + shadow.offset_x - shadow.spread_radius - shadow.blur_radius,
            bounds.y + shadow.offset_y - shadow.spread_radius - shadow.blur_radius,
            bounds.width + (shadow.spread_radius + shadow.blur_radius) * 2.0,
            bounds.height + (shadow.spread_radius + shadow.blur_radius) * 2.0,
        );

        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(shadow_bounds, clip);
        if min_x >= max_x || min_y >= max_y {
            return;
        }
        let center_x = bounds.x + shadow.offset_x + bounds.width * 0.5;
        let center_y = bounds.y + shadow.offset_y + bounds.height * 0.5;
        let half_w = bounds.width * 0.5 + shadow.spread_radius;
        let half_h = bounds.height * 0.5 + shadow.spread_radius;

        let blur = shadow.blur_radius.max(1.0);
        let inv_neg_blur = -1.0 / blur;
        let sr = (shadow.color.r() * 255.0) as u8;
        let sg = (shadow.color.g() * 255.0) as u8;
        let sb = (shadow.color.b() * 255.0) as u8;
        let sa = shadow.color.a();

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - center_y;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - center_x;

                let d = sd_rounded_rect(px, py, half_w, half_h, 0.0);
                // Gaussian blur roll-off approximation:
                let alpha = (d * inv_neg_blur).exp().clamp(0.0, 1.0) * sa;

                if alpha > 0.005 {
                    let c = Color::rgba(sr, sg, sb, (alpha * 255.0) as u8);
                    self.set_pixel(x, y, c);
                }
            }
        }
    }

    /// Renders text using the embedded 8x16 bitmap font with proportional horizontal metrics.
    pub fn draw_text(
        &mut self,
        origin: (f32, f32),
        text: &str,
        font_size: f32,
        color: Color,
        clip: Option<Rect>,
    ) {
        self.draw_text_with_spacing(origin, text, font_size, color, clip, false);
    }

    /// Renders text using either proportional metrics (`monospace == false`) or fixed 8px cell spacing.
    pub fn draw_text_with_spacing(
        &mut self,
        origin: (f32, f32),
        text: &str,
        font_size: f32,
        color: Color,
        clip: Option<Rect>,
        monospace: bool,
    ) {
        if color.a() <= 0.001 {
            return;
        }

        let scale = (font_size / 16.0).max(0.65);
        let char_w = 8.0 * scale;
        let char_h = 16.0 * scale;

        let mut cursor_x = origin.0;
        let mut cursor_y = origin.1;

        for ch in text.chars() {
            if ch == '\n' {
                cursor_y += char_h * 1.25;
                cursor_x = origin.0;
                continue;
            }

            let glyph = crate::font::get_glyph_or_fallback(ch);
            let (advance, draw_x) = if monospace {
                (char_w, cursor_x)
            } else {
                let adv = crate::font::proportional_glyph_advance(ch, scale);
                let lsb = crate::font::glyph_ink_x_range_for_char(ch)
                    .map(|(min_c, _)| min_c as f32)
                    .unwrap_or(0.0);
                (adv, cursor_x - lsb * scale + 0.5 * scale)
            };
            if (scale - 1.0).abs() < 1e-4
                && draw_x.fract().abs() < 1e-4
                && cursor_y.fract().abs() < 1e-4
            {
                let base_x = draw_x.round() as isize;
                let base_y = cursor_y.round() as usize;
                for (row_idx, &row) in glyph.iter().enumerate() {
                    if row == 0 {
                        continue;
                    }
                    let y = base_y + row_idx;
                    if y >= self.height {
                        continue;
                    }
                    for col_idx in 0..8 {
                        if (row & (1 << (7 - col_idx))) != 0 {
                            let xi = base_x + col_idx as isize;
                            if xi < 0 || xi >= self.width as isize {
                                continue;
                            }
                            let x = xi as usize;
                            if let Some(c) = clip {
                                if !c.contains_point(x as f32 + 0.5, y as f32 + 0.5) {
                                    continue;
                                }
                            }
                            self.blend_glyph_coverage(x, y, color, 1.0);
                        }
                    }
                }
            } else {
                let min_x = (draw_x.floor() as isize).max(0).min(self.width as isize) as usize;
                let max_x = ((draw_x + char_w).ceil() as isize)
                    .max(0)
                    .min(self.width as isize) as usize;
                let min_y = (cursor_y.floor() as isize).max(0).min(self.height as isize) as usize;
                let max_y = ((cursor_y + char_h).ceil() as isize)
                    .max(0)
                    .min(self.height as isize) as usize;

                for y in min_y..max_y {
                    let py = y as f32 + 0.5;
                    let gy = (py - cursor_y) / scale;
                    if gy < 0.0 || gy >= 16.0 {
                        continue;
                    }
                    let row_f = gy.clamp(0.0, 15.99);
                    let r0 = row_f.floor() as usize;
                    let r1 = (r0 + 1).min(15);
                    let fr = row_f - r0 as f32;

                    for x in min_x..max_x {
                        let px = x as f32 + 0.5;
                        let gx = (px - draw_x) / scale;
                        if gx < 0.0 || gx >= 8.0 {
                            continue;
                        }
                        if let Some(c) = clip {
                            if !c.contains_point(px, py) {
                                continue;
                            }
                        }

                        let col_f = gx.clamp(0.0, 7.99);
                        let c0 = col_f.floor() as usize;
                        let c1 = (c0 + 1).min(7);
                        let fc = col_f - c0 as f32;

                        let b00 = if (glyph[r0] & (1 << (7 - c0))) != 0 {
                            1.0f32
                        } else {
                            0.0f32
                        };
                        let b10 = if (glyph[r0] & (1 << (7 - c1))) != 0 {
                            1.0f32
                        } else {
                            0.0f32
                        };
                        let b01 = if (glyph[r1] & (1 << (7 - c0))) != 0 {
                            1.0f32
                        } else {
                            0.0f32
                        };
                        let b11 = if (glyph[r1] & (1 << (7 - c1))) != 0 {
                            1.0f32
                        } else {
                            0.0f32
                        };

                        let top = b00 * (1.0 - fc) + b10 * fc;
                        let bot = b01 * (1.0 - fc) + b11 * fc;
                        let cov = top * (1.0 - fr) + bot * fr;

                        if cov > 0.01 {
                            self.blend_glyph_coverage(x, y, color, cov);
                        }
                    }
                }
            }
            cursor_x += advance;
        }
    }

    /// Applies CSS filter operations to the specified rectangle in the FrameBuffer.
    pub fn apply_filter(&mut self, bounds: Rect, filter: &strata_style::effects::BackdropFilter) {
        if filter.is_empty() {
            return;
        }
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, None);
        if min_x >= max_x || min_y >= max_y {
            return;
        }

        for op in &filter.operations {
            match *op {
                strata_style::effects::FilterOp::Brightness(factor) => {
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            chunk[0] = ((chunk[0] as f32 * factor).round() as u32).min(255) as u8;
                            chunk[1] = ((chunk[1] as f32 * factor).round() as u32).min(255) as u8;
                            chunk[2] = ((chunk[2] as f32 * factor).round() as u32).min(255) as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Contrast(factor) => {
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            for ch in &mut chunk[..3] {
                                let norm = *ch as f32 / 255.0;
                                let adjusted = ((norm - 0.5) * factor + 0.5).clamp(0.0, 1.0);
                                *ch = (adjusted * 255.0).round() as u8;
                            }
                        }
                    }
                }
                strata_style::effects::FilterOp::Grayscale(amt) => {
                    let amt = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - amt;
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            let r = chunk[0] as f32;
                            let g = chunk[1] as f32;
                            let b = chunk[2] as f32;
                            let gray = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                            chunk[0] = (r * inv + gray * amt).round() as u8;
                            chunk[1] = (g * inv + gray * amt).round() as u8;
                            chunk[2] = (b * inv + gray * amt).round() as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Invert(amt) => {
                    let amt = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - amt;
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            chunk[0] = (chunk[0] as f32 * inv + (255 - chunk[0]) as f32 * amt)
                                .round() as u8;
                            chunk[1] = (chunk[1] as f32 * inv + (255 - chunk[1]) as f32 * amt)
                                .round() as u8;
                            chunk[2] = (chunk[2] as f32 * inv + (255 - chunk[2]) as f32 * amt)
                                .round() as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Sepia(amt) => {
                    let amt = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - amt;
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            let r = chunk[0] as f32;
                            let g = chunk[1] as f32;
                            let b = chunk[2] as f32;
                            let sr = (0.393 * r + 0.769 * g + 0.189 * b).min(255.0);
                            let sg = (0.349 * r + 0.686 * g + 0.168 * b).min(255.0);
                            let sb = (0.272 * r + 0.534 * g + 0.131 * b).min(255.0);
                            chunk[0] = (r * inv + sr * amt).round() as u8;
                            chunk[1] = (g * inv + sg * amt).round() as u8;
                            chunk[2] = (b * inv + sb * amt).round() as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Saturate(factor) => {
                    let s = factor.max(0.0);
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            let r = chunk[0] as f32 / 255.0;
                            let g = chunk[1] as f32 / 255.0;
                            let b = chunk[2] as f32 / 255.0;
                            let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                            chunk[0] = ((lum + (r - lum) * s).clamp(0.0, 1.0) * 255.0).round() as u8;
                            chunk[1] = ((lum + (g - lum) * s).clamp(0.0, 1.0) * 255.0).round() as u8;
                            chunk[2] = ((lum + (b - lum) * s).clamp(0.0, 1.0) * 255.0).round() as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Opacity(amt) => {
                    let amt = amt.clamp(0.0, 1.0);
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            chunk[3] = (chunk[3] as f32 * amt).round() as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Blur(r) if r.is_finite() && r > 0.01 => {
                    let rw = max_x - min_x;
                    let rh = max_y - min_y;
                    let needed = rw * rh * 4;
                    if self.blur_work.len() < needed {
                        self.blur_work.resize(needed, 0.0);
                    }
                    let work = &mut self.blur_work[..needed];
                    for y in 0..rh {
                        let dst_row = y * rw * 4;
                        let src_row = ((min_y + y) * self.width + min_x) * 4;
                        for x in 0..rw {
                            let s = src_row + x * 4;
                            let d = dst_row + x * 4;
                            work[d] = self.pixels[s] as f32 / 255.0;
                            work[d + 1] = self.pixels[s + 1] as f32 / 255.0;
                            work[d + 2] = self.pixels[s + 2] as f32 / 255.0;
                            work[d + 3] = self.pixels[s + 3] as f32 / 255.0;
                        }
                    }
                    let half_k = fill_gaussian_kernel(&mut self.blur_kernel, r);
                    separable_gaussian_blur_rgba(
                        work,
                        &mut self.blur_temp,
                        &self.blur_kernel,
                        half_k,
                        rw,
                        rh,
                    );
                    for y in 0..rh {
                        let src_row = y * rw * 4;
                        let dst_row = ((min_y + y) * self.width + min_x) * 4;
                        for x in 0..rw {
                            let s = src_row + x * 4;
                            let d = dst_row + x * 4;
                            self.pixels[d] = (work[s] * 255.0).round().clamp(0.0, 255.0) as u8;
                            self.pixels[d + 1] =
                                (work[s + 1] * 255.0).round().clamp(0.0, 255.0) as u8;
                            self.pixels[d + 2] =
                                (work[s + 2] * 255.0).round().clamp(0.0, 255.0) as u8;
                            self.pixels[d + 3] =
                                (work[s + 3] * 255.0).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Applies CSS `backdrop-filter` operations (`blur`, `saturate`, `brightness`, `contrast`,
    /// `grayscale`, `invert`, `sepia`, `hue-rotate`, `opacity`) to the existing framebuffer
    /// pixels behind `bounds`, clipped smoothly to the element's per-corner `border_radius`.
    pub fn apply_backdrop_filter(
        &mut self,
        bounds: Rect,
        radius: strata_style::types::BorderRadius,
        filter: &strata_style::effects::BackdropFilter,
        clip: Option<Rect>,
    ) {
        if filter.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);
        if min_x >= max_x || min_y >= max_y {
            return;
        }

        // Compute blur padding so pixels near the edges of `bounds` sample real surrounding backdrop.
        let mut max_blur = 0.0f32;
        for op in &filter.operations {
            if let strata_style::effects::FilterOp::Blur(r) = *op {
                if r.is_finite() && r > max_blur {
                    max_blur = r;
                }
            }
        }
        let pad = (max_blur * 1.5).ceil().clamp(0.0, 64.0) as isize;

        let src_min_x = (min_x as isize - pad).max(0) as usize;
        let src_max_x = (max_x as isize + pad).min(self.width as isize) as usize;
        let src_min_y = (min_y as isize - pad).max(0) as usize;
        let src_max_y = (max_y as isize + pad).min(self.height as isize) as usize;
        let rw = src_max_x - src_min_x;
        let rh = src_max_y - src_min_y;
        if rw == 0 || rh == 0 {
            return;
        }

        // Extract working RGBA f32 buffer [0.0..=1.0] for the padded backdrop region,
        // reusing persistent scratch capacity across calls.
        let needed = rw * rh * 4;
        if self.blur_work.len() < needed {
            self.blur_work.resize(needed, 0.0);
        }
        let work = &mut self.blur_work[..needed];
        for y in 0..rh {
            let sy = src_min_y + y;
            let dst_row = y * rw * 4;
            let src_row = (sy * self.width + src_min_x) * 4;
            for x in 0..rw {
                let s = src_row + x * 4;
                let d = dst_row + x * 4;
                work[d] = self.pixels[s] as f32 / 255.0;
                work[d + 1] = self.pixels[s + 1] as f32 / 255.0;
                work[d + 2] = self.pixels[s + 2] as f32 / 255.0;
                work[d + 3] = self.pixels[s + 3] as f32 / 255.0;
            }
        }

        // Execute every filter operation in exact CSS declaration order.
        for op in &filter.operations {
            match *op {
                strata_style::effects::FilterOp::Blur(r) if r.is_finite() && r > 0.01 => {
                    let half_k = fill_gaussian_kernel(&mut self.blur_kernel, r);
                    separable_gaussian_blur_rgba(
                        work,
                        &mut self.blur_temp,
                        &self.blur_kernel,
                        half_k,
                        rw,
                        rh,
                    );
                }
                strata_style::effects::FilterOp::Saturate(factor) => {
                    let s = factor.max(0.0);
                    for px in work.chunks_exact_mut(4) {
                        let lum = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                        px[0] = (lum + (px[0] - lum) * s).clamp(0.0, 1.0);
                        px[1] = (lum + (px[1] - lum) * s).clamp(0.0, 1.0);
                        px[2] = (lum + (px[2] - lum) * s).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Brightness(factor) => {
                    let b = factor.max(0.0);
                    for px in work.chunks_exact_mut(4) {
                        px[0] = (px[0] * b).clamp(0.0, 1.0);
                        px[1] = (px[1] * b).clamp(0.0, 1.0);
                        px[2] = (px[2] * b).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Contrast(factor) => {
                    let c = factor.max(0.0);
                    for px in work.chunks_exact_mut(4) {
                        px[0] = ((px[0] - 0.5) * c + 0.5).clamp(0.0, 1.0);
                        px[1] = ((px[1] - 0.5) * c + 0.5).clamp(0.0, 1.0);
                        px[2] = ((px[2] - 0.5) * c + 0.5).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Grayscale(amt) => {
                    let a = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - a;
                    for px in work.chunks_exact_mut(4) {
                        let lum = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                        px[0] = (px[0] * inv + lum * a).clamp(0.0, 1.0);
                        px[1] = (px[1] * inv + lum * a).clamp(0.0, 1.0);
                        px[2] = (px[2] * inv + lum * a).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Invert(amt) => {
                    let a = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - a;
                    for px in work.chunks_exact_mut(4) {
                        px[0] = (px[0] * inv + (1.0 - px[0]) * a).clamp(0.0, 1.0);
                        px[1] = (px[1] * inv + (1.0 - px[1]) * a).clamp(0.0, 1.0);
                        px[2] = (px[2] * inv + (1.0 - px[2]) * a).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Sepia(amt) => {
                    let a = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - a;
                    for px in work.chunks_exact_mut(4) {
                        let (r, g, b) = (px[0], px[1], px[2]);
                        let sr = (0.393 * r + 0.769 * g + 0.189 * b).min(1.0);
                        let sg = (0.349 * r + 0.686 * g + 0.168 * b).min(1.0);
                        let sb = (0.272 * r + 0.534 * g + 0.131 * b).min(1.0);
                        px[0] = (r * inv + sr * a).clamp(0.0, 1.0);
                        px[1] = (g * inv + sg * a).clamp(0.0, 1.0);
                        px[2] = (b * inv + sb * a).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::HueRotate(deg) => {
                    let rad = deg.to_radians();
                    let cos_a = rad.cos();
                    let sin_a = rad.sin();
                    let m00 = 0.213 + cos_a * 0.787 - sin_a * 0.213;
                    let m01 = 0.715 - cos_a * 0.715 - sin_a * 0.715;
                    let m02 = 0.072 - cos_a * 0.072 + sin_a * 0.928;
                    let m10 = 0.213 - cos_a * 0.213 + sin_a * 0.143;
                    let m11 = 0.715 + cos_a * 0.285 + sin_a * 0.140;
                    let m12 = 0.072 - cos_a * 0.072 - sin_a * 0.283;
                    let m20 = 0.213 - cos_a * 0.213 - sin_a * 0.787;
                    let m21 = 0.715 - cos_a * 0.715 + sin_a * 0.715;
                    let m22 = 0.072 + cos_a * 0.928 + sin_a * 0.072;
                    for px in work.chunks_exact_mut(4) {
                        let (r, g, b) = (px[0], px[1], px[2]);
                        px[0] = (r * m00 + g * m01 + b * m02).clamp(0.0, 1.0);
                        px[1] = (r * m10 + g * m11 + b * m12).clamp(0.0, 1.0);
                        px[2] = (r * m20 + g * m21 + b * m22).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Opacity(amt) => {
                    let a = amt.clamp(0.0, 1.0);
                    for px in work.chunks_exact_mut(4) {
                        px[3] = (px[3] * a).clamp(0.0, 1.0);
                    }
                }
                _ => {}
            }
        }

        // Composite filtered backdrop back onto self.pixels with anti-aliased per-corner rounded-rect SDF.
        let half_w = bounds.width * 0.5;
        let half_h = bounds.height * 0.5;
        let cx = bounds.x + half_w;
        let cy = bounds.y + half_h;
        let has_clip_mask = !self.clip_mask_stack.is_empty();

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - cy;
            let wy = y - src_min_y;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - cx;
                let corner_r = if px < 0.0 {
                    if py < 0.0 {
                        radius.top_left
                    } else {
                        radius.bottom_left
                    }
                } else if py < 0.0 {
                    radius.top_right
                } else {
                    radius.bottom_right
                };
                let mut cov = sdf_coverage(sd_rounded_rect(px, py, half_w, half_h, corner_r));
                if has_clip_mask && cov > 0.001 {
                    let m_idx = y * self.width + x;
                    for mask in &self.clip_mask_stack {
                        cov *= mask[m_idx] as f32 / 255.0;
                    }
                }
                if cov <= 0.001 {
                    continue;
                }
                let wx = x - src_min_x;
                let wi = (wy * rw + wx) * 4;
                let di = (y * self.width + x) * 4;
                if cov >= 0.999 {
                    self.pixels[di] = (work[wi] * 255.0).round().clamp(0.0, 255.0) as u8;
                    self.pixels[di + 1] = (work[wi + 1] * 255.0).round().clamp(0.0, 255.0) as u8;
                    self.pixels[di + 2] = (work[wi + 2] * 255.0).round().clamp(0.0, 255.0) as u8;
                    self.pixels[di + 3] = (work[wi + 3] * 255.0).round().clamp(0.0, 255.0) as u8;
                } else {
                    let inv = 1.0 - cov;
                    for c in 0..4 {
                        let dst_v = self.pixels[di + c] as f32 / 255.0;
                        let out_v = dst_v * inv + work[wi + c] * cov;
                        self.pixels[di + c] = (out_v * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }

    /// Renders an anti-aliased circle.
    pub fn draw_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Color, clip: Option<Rect>) {
        if radius <= 0.0 || color.a() <= 0.001 {
            return;
        }
        let bounds = Rect::new(cx - radius, cy - radius, radius * 2.0, radius * 2.0);
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - cy;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - cx;
                let d = (px * px + py * py).sqrt() - radius;
                let cov = sdf_coverage(d);
                if cov > 0.001 {
                    let mut blended = color;
                    let out_a = blended.a() * cov;
                    blended = Color::from_f32(blended.r(), blended.g(), blended.b(), out_a);
                    self.set_pixel(x, y, blended);
                }
            }
        }
    }

    /// Renders a multi-stop linear gradient with analytical corner clipping.
    pub fn draw_linear_gradient(
        &mut self,
        bounds: Rect,
        angle_deg: f32,
        stops: &[ColorStop],
        radius: f32,
        clip: Option<Rect>,
    ) {
        if stops.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);
        if min_x >= max_x || min_y >= max_y {
            return;
        }
        let norm_stops = normalize_color_stops(stops);
        let center_x = bounds.x + bounds.width * 0.5;
        let center_y = bounds.y + bounds.height * 0.5;
        let half_w = bounds.width * 0.5;
        let half_h = bounds.height * 0.5;

        let rad = angle_deg.to_radians();
        let dx = rad.sin();
        let dy = -rad.cos();
        let length = (bounds.width * dx.abs() + bounds.height * dy.abs()).max(1e-4);

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - center_y;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - center_x;

                let d = sd_rounded_rect(px, py, half_w, half_h, radius);
                let cov = sdf_coverage(d);
                if cov <= 0.001 {
                    continue;
                }

                let proj = px * dx + py * dy;
                let t = (proj + length * 0.5) / length;
                let col = sample_gradient(&norm_stops, t);

                if cov >= 0.999 {
                    self.set_pixel(x, y, col);
                } else {
                    let mut blended = col;
                    let out_a = blended.a() * cov;
                    blended = Color::from_f32(blended.r(), blended.g(), blended.b(), out_a);
                    self.set_pixel(x, y, blended);
                }
            }
        }
    }

    /// Renders a multi-stop radial gradient with analytical corner clipping.
    pub fn draw_radial_gradient(
        &mut self,
        bounds: Rect,
        center: (f32, f32),
        stops: &[ColorStop],
        radius: f32,
        clip: Option<Rect>,
    ) {
        if stops.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);
        if min_x >= max_x || min_y >= max_y {
            return;
        }
        let norm_stops = normalize_color_stops(stops);
        let center_x = bounds.x + bounds.width * 0.5;
        let center_y = bounds.y + bounds.height * 0.5;
        let half_w = bounds.width * 0.5;
        let half_h = bounds.height * 0.5;

        let focal_x = if center.0 <= 1.0 {
            bounds.x + bounds.width * center.0
        } else {
            center.0
        };
        let focal_y = if center.1 <= 1.0 {
            bounds.y + bounds.height * center.1
        } else {
            center.1
        };
        let rx = half_w.max(1e-4);
        let ry = half_h.max(1e-4);

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - center_y;
            let actual_y = y as f32 + 0.5;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - center_x;
                let actual_x = x as f32 + 0.5;

                let d = sd_rounded_rect(px, py, half_w, half_h, radius);
                let cov = sdf_coverage(d);
                if cov <= 0.001 {
                    continue;
                }

                let ndx = (actual_x - focal_x) / rx;
                let ndy = (actual_y - focal_y) / ry;
                let t = (ndx * ndx + ndy * ndy).sqrt();
                let col = sample_gradient(&norm_stops, t);

                if cov >= 0.999 {
                    self.set_pixel(x, y, col);
                } else {
                    let mut blended = col;
                    let out_a = blended.a() * cov;
                    blended = Color::from_f32(blended.r(), blended.g(), blended.b(), out_a);
                    self.set_pixel(x, y, blended);
                }
            }
        }
    }

    /// Renders an image with bilinear scaling and alpha blending (`object-fit: fill`).
    pub fn draw_image(
        &mut self,
        bounds: Rect,
        image: &strata_layout::ImageResource,
        clip: Option<Rect>,
    ) {
        self.draw_image_with_fit(bounds, image, strata_style::types::ObjectFit::Fill, clip);
    }

    /// Renders an image with bilinear scaling, alpha blending, and CSS `object-fit` sizing.
    pub fn draw_image_with_fit(
        &mut self,
        bounds: Rect,
        image: &strata_layout::ImageResource,
        object_fit: strata_style::types::ObjectFit,
        clip: Option<Rect>,
    ) {
        if bounds.width <= 0.0 || bounds.height <= 0.0 || image.width == 0 || image.height == 0 {
            return;
        }

        let raw_pixels =
            decode_or_get_rgba(&image.data, image.width as usize, image.height as usize);
        let src_w = image.width as usize;
        let src_h = image.height as usize;
        if raw_pixels.len() < src_w * src_h * 4 {
            return;
        }

        let dest = crate::compositor::compute_object_fit_rect(
            bounds,
            image.width,
            image.height,
            object_fit,
        );
        if dest.width <= 0.0 || dest.height <= 0.0 {
            return;
        }

        // Always clip to the container `bounds` (intersected with any ancestor `clip`),
        // and iterate only over pixels covered by `dest`.
        let container_clip = match clip {
            Some(c) => {
                let x0 = c.x.max(bounds.x);
                let y0 = c.y.max(bounds.y);
                let x1 = (c.x + c.width).min(bounds.x + bounds.width);
                let y1 = (c.y + c.height).min(bounds.y + bounds.height);
                if x1 <= x0 || y1 <= y0 {
                    return;
                }
                Rect::new(x0, y0, x1 - x0, y1 - y0)
            }
            None => bounds,
        };
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(dest, Some(container_clip));

        for y in min_y..max_y {
            let v = ((y as f32 + 0.5 - dest.y) / dest.height * src_h as f32 - 0.5)
                .clamp(0.0, (src_h - 1) as f32);
            let y_low = v.floor() as usize;
            let y_high = (y_low + 1).min(src_h - 1);
            let fy = v - v.floor();

            for x in min_x..max_x {
                let u = ((x as f32 + 0.5 - dest.x) / dest.width * src_w as f32 - 0.5)
                    .clamp(0.0, (src_w - 1) as f32);
                let x_low = u.floor() as usize;
                let x_high = (x_low + 1).min(src_w - 1);
                let fx = u - u.floor();

                let idx_tl = (y_low * src_w + x_low) * 4;
                let idx_tr = (y_low * src_w + x_high) * 4;
                let idx_bl = (y_high * src_w + x_low) * 4;
                let idx_br = (y_high * src_w + x_high) * 4;

                let r_t = (raw_pixels[idx_tl] as f32 * (1.0 - fx) + raw_pixels[idx_tr] as f32 * fx)
                    / 255.0;
                let g_t = (raw_pixels[idx_tl + 1] as f32 * (1.0 - fx)
                    + raw_pixels[idx_tr + 1] as f32 * fx)
                    / 255.0;
                let b_t = (raw_pixels[idx_tl + 2] as f32 * (1.0 - fx)
                    + raw_pixels[idx_tr + 2] as f32 * fx)
                    / 255.0;
                let a_t = (raw_pixels[idx_tl + 3] as f32 * (1.0 - fx)
                    + raw_pixels[idx_tr + 3] as f32 * fx)
                    / 255.0;

                let r_b = (raw_pixels[idx_bl] as f32 * (1.0 - fx) + raw_pixels[idx_br] as f32 * fx)
                    / 255.0;
                let g_b = (raw_pixels[idx_bl + 1] as f32 * (1.0 - fx)
                    + raw_pixels[idx_br + 1] as f32 * fx)
                    / 255.0;
                let b_b = (raw_pixels[idx_bl + 2] as f32 * (1.0 - fx)
                    + raw_pixels[idx_br + 2] as f32 * fx)
                    / 255.0;
                let a_b = (raw_pixels[idx_bl + 3] as f32 * (1.0 - fx)
                    + raw_pixels[idx_br + 3] as f32 * fx)
                    / 255.0;

                let r = r_t * (1.0 - fy) + r_b * fy;
                let g = g_t * (1.0 - fy) + g_b * fy;
                let b = b_t * (1.0 - fy) + b_b * fy;
                let a = a_t * (1.0 - fy) + a_b * fy;

                self.set_pixel(x, y, Color::from_f32(r, g, b, a));
            }
        }
    }

    /// Renders an SVG vector path with solid fill and stroke.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_svg_path(
        &mut self,
        bounds: Rect,
        path_data: &str,
        stroke_color: Option<Color>,
        fill_color: Option<Color>,
        stroke_width: f32,
        stroke_linecap: strata_layout::StrokeLineCap,
        stroke_linejoin: strata_layout::StrokeLineJoin,
        stroke_dasharray: &[f32],
        fill_rule: strata_layout::FillRule,
        view_box: (f32, f32),
        clip: Option<Rect>,
    ) {
        self.draw_svg_path_with_gradients(
            bounds,
            path_data,
            stroke_color,
            fill_color,
            None,
            None,
            stroke_width,
            stroke_linecap,
            stroke_linejoin,
            stroke_dasharray,
            fill_rule,
            view_box,
            clip,
        );
    }

    /// Renders an SVG vector path with optional `<linearGradient>` fill and/or stroke.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_svg_path_with_gradients(
        &mut self,
        bounds: Rect,
        path_data: &str,
        stroke_color: Option<Color>,
        fill_color: Option<Color>,
        fill_gradient: Option<&strata_layout::SvgLinearGradient>,
        stroke_gradient: Option<&strata_layout::SvgLinearGradient>,
        stroke_width: f32,
        stroke_linecap: strata_layout::StrokeLineCap,
        stroke_linejoin: strata_layout::StrokeLineJoin,
        stroke_dasharray: &[f32],
        fill_rule: strata_layout::FillRule,
        view_box: (f32, f32),
        clip: Option<Rect>,
    ) {
        let want_solid_fill = fill_gradient.is_none() && fill_color.is_some_and(|fc| fc.a() > 0.001);
        let want_solid_stroke = stroke_gradient.is_none()
            && stroke_color.is_some_and(|sc| sc.a() > 0.001)
            && stroke_width > 0.0;
        let has_grad = fill_gradient.is_some_and(|g| !g.stops.is_empty())
            || stroke_gradient.is_some_and(|g| !g.stops.is_empty());

        let origin_x = bounds.x.floor();
        let origin_y = bounds.y.floor();
        let frac_x_bucket = ((bounds.x - origin_x) * 4.0).round().clamp(0.0, 4.0) as u8;
        let frac_y_bucket = ((bounds.y - origin_y) * 4.0).round().clamp(0.0, 4.0) as u8;
        let path_hash = hash_bytes_fnv(path_data.as_bytes());
        let width_q = (bounds.width * 4.0).round().max(0.0) as u32;
        let height_q = (bounds.height * 4.0).round().max(0.0) as u32;
        let dash_hash = hash_f32_slice(stroke_dasharray);
        let cap_code = match stroke_linecap {
            strata_layout::StrokeLineCap::Round => 1u8,
            strata_layout::StrokeLineCap::Square => 2u8,
            _ => 0u8,
        };
        let join_code = match stroke_linejoin {
            strata_layout::StrokeLineJoin::Round => 1u8,
            strata_layout::StrokeLineJoin::Bevel => 2u8,
            _ => 0u8,
        };
        let fill_rule_code = match fill_rule {
            strata_layout::FillRule::NonZero => 0u8,
            strata_layout::FillRule::EvenOdd => 1u8,
        };
        let fill_key = SvgMaskCacheKey {
            path_hash,
            width_q,
            height_q,
            vb_w_bits: view_box.0.to_bits(),
            vb_h_bits: view_box.1.to_bits(),
            is_stroke: false,
            stroke_w_bits: 0,
            linecap: 0,
            linejoin: 0,
            dash_hash: 0,
            fill_rule: fill_rule_code,
            frac_x_bucket,
            frac_y_bucket,
        };
        let stroke_key = SvgMaskCacheKey {
            path_hash,
            width_q,
            height_q,
            vb_w_bits: view_box.0.to_bits(),
            vb_h_bits: view_box.1.to_bits(),
            is_stroke: true,
            stroke_w_bits: stroke_width.to_bits(),
            linecap: cap_code,
            linejoin: join_code,
            dash_hash,
            fill_rule: 0,
            frac_x_bucket,
            frac_y_bucket,
        };

        // Fast path: composite directly from cached alpha masks when no gradients are needed.
        if !has_grad && (want_solid_fill || want_solid_stroke) {
            let fill_hit = !want_solid_fill || self.svg_mask_cache.contains_key(&fill_key);
            let stroke_hit = !want_solid_stroke || self.svg_mask_cache.contains_key(&stroke_key);
            if fill_hit && stroke_hit {
                if want_solid_fill {
                    if let Some(fc) = fill_color {
                        self.composite_cached_svg_mask(&fill_key, origin_x as isize, origin_y as isize, fc, clip);
                    }
                }
                if want_solid_stroke {
                    if let Some(sc) = stroke_color {
                        self.composite_cached_svg_mask(&stroke_key, origin_x as isize, origin_y as isize, sc, clip);
                    }
                }
                return;
            }
        }

        let path = strata_gpu_path::PathBuilder::from_svg(path_data);
        let scale_x = if view_box.0 > 0.0 {
            bounds.width / view_box.0
        } else {
            1.0
        };
        let scale_y = if view_box.1 > 0.0 {
            bounds.height / view_box.1
        } else {
            1.0
        };

        let quads = path.to_quadratics(0.25);
        if quads.is_empty() {
            return;
        }

        let transformed_quads: Vec<strata_gpu_path::QuadraticBezier> = quads
            .into_iter()
            .map(|q| {
                strata_gpu_path::QuadraticBezier::new(
                    strata_gpu_path::Point2D::new(
                        bounds.x + q.p0.x * scale_x,
                        bounds.y + q.p0.y * scale_y,
                    ),
                    strata_gpu_path::Point2D::new(
                        bounds.x + q.p1.x * scale_x,
                        bounds.y + q.p1.y * scale_y,
                    ),
                    strata_gpu_path::Point2D::new(
                        bounds.x + q.p2.x * scale_x,
                        bounds.y + q.p2.y * scale_y,
                    ),
                )
            })
            .collect();

        // Precompute exact transformed path object bounding box for ObjectBoundingBox gradients.
        let path_bbox = Self::curves_bounding_rect(&transformed_quads).unwrap_or(bounds);

        let gpu_fill_rule = match fill_rule {
            strata_layout::FillRule::NonZero => strata_gpu_path::FillRule::NonZero,
            strata_layout::FillRule::EvenOdd => strata_gpu_path::FillRule::EvenOdd,
        };

        if let Some(grad) = fill_gradient {
            if !grad.stops.is_empty() {
                self.rasterize_curves_fill_gradient(
                    &transformed_quads,
                    bounds,
                    path_bbox,
                    scale_x,
                    scale_y,
                    grad,
                    gpu_fill_rule,
                    clip,
                );
            }
        } else if let Some(fc) = fill_color {
            if fc.a() > 0.001 {
                if !self.rasterize_and_cache_svg_mask(
                    fill_key,
                    &transformed_quads,
                    bounds,
                    origin_x,
                    origin_y,
                    fc,
                    gpu_fill_rule,
                    clip,
                ) {
                    self.rasterize_curves_fill(&transformed_quads, bounds, fc, gpu_fill_rule, clip);
                }
            }
        }

        let has_stroke_grad = stroke_gradient.is_some_and(|g| !g.stops.is_empty());
        let has_stroke_solid = stroke_color.is_some_and(|sc| sc.a() > 0.001);
        if (has_stroke_grad || has_stroke_solid) && stroke_width > 0.0 {
            let cap = match stroke_linecap {
                strata_layout::StrokeLineCap::Round => strata_gpu_path::LineCap::Round,
                strata_layout::StrokeLineCap::Square => strata_gpu_path::LineCap::Square,
                _ => strata_gpu_path::LineCap::Butt,
            };
            let join = match stroke_linejoin {
                strata_layout::StrokeLineJoin::Round => strata_gpu_path::LineJoin::Round,
                strata_layout::StrokeLineJoin::Bevel => strata_gpu_path::LineJoin::Bevel,
                _ => strata_gpu_path::LineJoin::Miter,
            };
            let avg_scale = ((scale_x + scale_y) * 0.5).max(0.001);
            let stroke_opts = strata_gpu_path::StrokeOptions {
                width: stroke_width * avg_scale,
                miter_limit: 4.0,
                cap,
                join,
            };
            let inflated = Rect::new(
                bounds.x - stroke_width * avg_scale,
                bounds.y - stroke_width * avg_scale,
                bounds.width + stroke_width * avg_scale * 2.0,
                bounds.height + stroke_width * avg_scale * 2.0,
            );
            let has_dashes = stroke_dasharray.iter().any(|&d| d > 0.0);
            if has_dashes {
                let scaled_dashes: Vec<f32> =
                    stroke_dasharray.iter().map(|&d| d * avg_scale).collect();
                let mut combined_stroked = Vec::new();
                for dash_subpath in
                    strata_gpu_path::dash_quadratics(&transformed_quads, &scaled_dashes)
                {
                    let stroked_quads =
                        strata_gpu_path::expand_stroke_quadratics(&dash_subpath, &stroke_opts);
                    if let Some(grad) = stroke_gradient.filter(|g| !g.stops.is_empty()) {
                        self.rasterize_curves_fill_gradient(
                            &stroked_quads,
                            inflated,
                            path_bbox,
                            scale_x,
                            scale_y,
                            grad,
                            strata_gpu_path::FillRule::NonZero,
                            clip,
                        );
                    } else {
                        combined_stroked.extend(stroked_quads);
                    }
                }
                if !combined_stroked.is_empty() {
                    if let Some(sc) = stroke_color {
                        if !self.rasterize_and_cache_svg_mask(
                            stroke_key,
                            &combined_stroked,
                            inflated,
                            origin_x,
                            origin_y,
                            sc,
                            strata_gpu_path::FillRule::NonZero,
                            clip,
                        ) {
                            self.rasterize_curves_fill(
                                &combined_stroked,
                                inflated,
                                sc,
                                strata_gpu_path::FillRule::NonZero,
                                clip,
                            );
                        }
                    }
                }
            } else {
                let stroked_quads =
                    strata_gpu_path::expand_stroke_quadratics(&transformed_quads, &stroke_opts);
                if let Some(grad) = stroke_gradient.filter(|g| !g.stops.is_empty()) {
                    self.rasterize_curves_fill_gradient(
                        &stroked_quads,
                        inflated,
                        path_bbox,
                        scale_x,
                        scale_y,
                        grad,
                        strata_gpu_path::FillRule::NonZero,
                        clip,
                    );
                } else if let Some(sc) = stroke_color {
                    if !self.rasterize_and_cache_svg_mask(
                        stroke_key,
                        &stroked_quads,
                        inflated,
                        origin_x,
                        origin_y,
                        sc,
                        strata_gpu_path::FillRule::NonZero,
                        clip,
                    ) {
                        self.rasterize_curves_fill(
                            &stroked_quads,
                            inflated,
                            sc,
                            strata_gpu_path::FillRule::NonZero,
                            clip,
                        );
                    }
                }
            }
        }
    }

    fn composite_cached_svg_mask(
        &mut self,
        key: &SvgMaskCacheKey,
        origin_x: isize,
        origin_y: isize,
        color: Color,
        clip: Option<Rect>,
    ) {
        let Some(mask) = self.svg_mask_cache.get(key) else {
            return;
        };
        let mw = mask.width;
        let mh = mask.height;
        let base_x = origin_x + mask.offset_x as isize;
        let base_y = origin_y + mask.offset_y as isize;
        let cr = color.r();
        let cg = color.g();
        let cb = color.b();
        let ca = color.a();
        let alpha_buf = mask.alpha.clone();
        for my in 0..mh {
            let yi = base_y + my as isize;
            if yi < 0 || yi >= self.height as isize {
                continue;
            }
            let y = yi as usize;
            let row = my * mw;
            for mx in 0..mw {
                let a8 = alpha_buf[row + mx];
                if a8 == 0 {
                    continue;
                }
                let xi = base_x + mx as isize;
                if xi < 0 || xi >= self.width as isize {
                    continue;
                }
                let x = xi as usize;
                if let Some(c) = clip {
                    if !c.contains_point(x as f32 + 0.5, y as f32 + 0.5) {
                        continue;
                    }
                }
                let cov = a8 as f32 / 255.0;
                self.set_pixel(x, y, Color::from_f32(cr, cg, cb, ca * cov));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rasterize_and_cache_svg_mask(
        &mut self,
        key: SvgMaskCacheKey,
        curves: &[strata_gpu_path::QuadraticBezier],
        bounds: Rect,
        origin_x: f32,
        origin_y: f32,
        color: Color,
        fill_rule: strata_gpu_path::FillRule,
        clip: Option<Rect>,
    ) -> bool {
        if curves.is_empty() || color.a() <= 0.001 {
            return true;
        }
        let mut min_x_f = bounds.x;
        let mut min_y_f = bounds.y;
        let mut max_x_f = bounds.max_x();
        let mut max_y_f = bounds.max_y();
        for q in curves {
            let bb = q.bounding_box();
            min_x_f = min_x_f.min(bb.min_x);
            min_y_f = min_y_f.min(bb.min_y);
            max_x_f = max_x_f.max(bb.max_x);
            max_y_f = max_y_f.max(bb.max_y);
        }
        let min_x = min_x_f.floor() as isize;
        let min_y = min_y_f.floor() as isize;
        let max_x = max_x_f.ceil() as isize;
        let max_y = max_y_f.ceil() as isize;
        let mw = (max_x - min_x).max(0) as usize;
        let mh = (max_y - min_y).max(0) as usize;
        if mw == 0 || mh == 0 || mw > SVG_MASK_CACHE_MAX_DIM || mh > SVG_MASK_CACHE_MAX_DIM {
            return false;
        }

        let mut alpha = vec![0u8; mw * mh];
        let sub_offsets = [(0.25f32, 0.25f32), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
        for my in 0..mh {
            let py = (min_y + my as isize) as f32;
            let row = my * mw;
            for mx in 0..mw {
                let px = (min_x + mx as isize) as f32;
                let mut hits = 0u8;
                for (ox, oy) in sub_offsets {
                    let pt = strata_gpu_path::Point2D::new(px + ox, py + oy);
                    if strata_gpu_path::is_point_inside_closed_path_rule(pt, curves, fill_rule) {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    alpha[row + mx] = hits.saturating_mul(64).min(255);
                }
            }
        }
        if self.svg_mask_cache.len() >= SVG_MASK_CACHE_MAX_ENTRIES {
            self.svg_mask_cache.clear();
        }
        self.svg_mask_cache.insert(
            key,
            SvgRasterizedMask {
                offset_x: (min_x - origin_x as isize) as i32,
                offset_y: (min_y - origin_y as isize) as i32,
                width: mw,
                height: mh,
                alpha,
            },
        );
        self.composite_cached_svg_mask(&key, origin_x as isize, origin_y as isize, color, clip);
        true
    }

    /// Renders a GPU vector path with fill and stroke.
    pub fn draw_gpu_path(
        &mut self,
        bounds: Rect,
        path: &strata_gpu_path::Path,
        stroke: Option<strata_gpu_path::StrokeOptions>,
        fill_color: Option<Color>,
        stroke_color: Option<Color>,
        transform: Option<strata_primitives::geom::Matrix4x4>,
        clip: Option<Rect>,
    ) {
        let quads = path.to_quadratics(0.25);
        if quads.is_empty() {
            return;
        }

        let transformed_quads: Vec<strata_gpu_path::QuadraticBezier> = quads
            .into_iter()
            .map(|q| {
                let p0 = if let Some(ref m) = transform {
                    let (tx, ty) = m.transform_point(q.p0.x, q.p0.y);
                    strata_gpu_path::Point2D::new(bounds.x + tx, bounds.y + ty)
                } else {
                    strata_gpu_path::Point2D::new(bounds.x + q.p0.x, bounds.y + q.p0.y)
                };
                let p1 = if let Some(ref m) = transform {
                    let (tx, ty) = m.transform_point(q.p1.x, q.p1.y);
                    strata_gpu_path::Point2D::new(bounds.x + tx, bounds.y + ty)
                } else {
                    strata_gpu_path::Point2D::new(bounds.x + q.p1.x, bounds.y + q.p1.y)
                };
                let p2 = if let Some(ref m) = transform {
                    let (tx, ty) = m.transform_point(q.p2.x, q.p2.y);
                    strata_gpu_path::Point2D::new(bounds.x + tx, bounds.y + ty)
                } else {
                    strata_gpu_path::Point2D::new(bounds.x + q.p2.x, bounds.y + q.p2.y)
                };
                strata_gpu_path::QuadraticBezier::new(p0, p1, p2)
            })
            .collect();

        let path_fill_rule = path.fill_rule.unwrap_or(strata_gpu_path::FillRule::NonZero);
        if let Some(fc) = fill_color {
            if fc.a() > 0.001 {
                self.rasterize_curves_fill(&transformed_quads, bounds, fc, path_fill_rule, clip);
            }
        }

        if let Some(sc) = stroke_color {
            if sc.a() > 0.001 {
                let opts = stroke.unwrap_or_else(|| strata_gpu_path::StrokeOptions::new(1.0));
                let stroked_quads =
                    strata_gpu_path::expand_stroke_quadratics(&transformed_quads, &opts);
                let inflated = Rect::new(
                    bounds.x - opts.width,
                    bounds.y - opts.width,
                    bounds.width + opts.width * 2.0,
                    bounds.height + opts.width * 2.0,
                );
                self.rasterize_curves_fill(
                    &stroked_quads,
                    inflated,
                    sc,
                    strata_gpu_path::FillRule::NonZero,
                    clip,
                );
            }
        }
    }

    fn rasterize_curves_fill(
        &mut self,
        curves: &[strata_gpu_path::QuadraticBezier],
        bounds: Rect,
        color: Color,
        fill_rule: strata_gpu_path::FillRule,
        clip: Option<Rect>,
    ) {
        if curves.is_empty() || color.a() <= 0.001 {
            return;
        }

        let mut min_x_f = bounds.x;
        let mut min_y_f = bounds.y;
        let mut max_x_f = bounds.max_x();
        let mut max_y_f = bounds.max_y();

        for q in curves {
            let bb = q.bounding_box();
            min_x_f = min_x_f.min(bb.min_x);
            min_y_f = min_y_f.min(bb.min_y);
            max_x_f = max_x_f.max(bb.max_x);
            max_y_f = max_y_f.max(bb.max_y);
        }

        let effective_bounds = Rect::new(min_x_f, min_y_f, max_x_f - min_x_f, max_y_f - min_y_f);
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(effective_bounds, clip);

        for y in min_y..max_y {
            let py = y as f32;
            for x in min_x..max_x {
                let px = x as f32;
                let mut hits = 0;
                let sub_offsets = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
                for (ox, oy) in sub_offsets {
                    let pt = strata_gpu_path::Point2D::new(px + ox, py + oy);
                    if strata_gpu_path::is_point_inside_closed_path_rule(pt, curves, fill_rule) {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    let cov = hits as f32 / 4.0;
                    let mut blended = color;
                    let out_a = blended.a() * cov;
                    blended = Color::from_f32(blended.r(), blended.g(), blended.b(), out_a);
                    self.set_pixel(x, y, blended);
                }
            }
        }
    }

    fn curves_bounding_rect(curves: &[strata_gpu_path::QuadraticBezier]) -> Option<Rect> {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for q in curves {
            let bb = q.bounding_box();
            min_x = min_x.min(bb.min_x);
            min_y = min_y.min(bb.min_y);
            max_x = max_x.max(bb.max_x);
            max_y = max_y.max(bb.max_y);
        }
        if min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite() {
            Some(Rect::new(
                min_x,
                min_y,
                (max_x - min_x).max(0.0),
                (max_y - min_y).max(0.0),
            ))
        } else {
            None
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rasterize_curves_fill_gradient(
        &mut self,
        curves: &[strata_gpu_path::QuadraticBezier],
        bounds: Rect,
        object_bbox: Rect,
        scale_x: f32,
        scale_y: f32,
        gradient: &strata_layout::SvgLinearGradient,
        fill_rule: strata_gpu_path::FillRule,
        clip: Option<Rect>,
    ) {
        if curves.is_empty() || gradient.stops.is_empty() {
            return;
        }

        let mut min_x_f = bounds.x;
        let mut min_y_f = bounds.y;
        let mut max_x_f = bounds.max_x();
        let mut max_y_f = bounds.max_y();

        for q in curves {
            let bb = q.bounding_box();
            min_x_f = min_x_f.min(bb.min_x);
            min_y_f = min_y_f.min(bb.min_y);
            max_x_f = max_x_f.max(bb.max_x);
            max_y_f = max_y_f.max(bb.max_y);
        }

        let effective_bounds = Rect::new(min_x_f, min_y_f, max_x_f - min_x_f, max_y_f - min_y_f);
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(effective_bounds, clip);

        let (gx1, gy1, gx2, gy2) = match gradient.units {
            strata_layout::SvgGradientUnits::ObjectBoundingBox => {
                let bw = object_bbox.width.max(1e-6);
                let bh = object_bbox.height.max(1e-6);
                (
                    object_bbox.x + gradient.x1 * bw,
                    object_bbox.y + gradient.y1 * bh,
                    object_bbox.x + gradient.x2 * bw,
                    object_bbox.y + gradient.y2 * bh,
                )
            }
            strata_layout::SvgGradientUnits::UserSpaceOnUse => (
                bounds.x + gradient.x1 * scale_x,
                bounds.y + gradient.y1 * scale_y,
                bounds.x + gradient.x2 * scale_x,
                bounds.y + gradient.y2 * scale_y,
            ),
        };
        let dx = gx2 - gx1;
        let dy = gy2 - gy1;
        let len_sq = dx * dx + dy * dy;

        for y in min_y..max_y {
            let py = y as f32;
            for x in min_x..max_x {
                let px = x as f32;
                let mut hits = 0;
                let sub_offsets = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
                for (ox, oy) in sub_offsets {
                    let pt = strata_gpu_path::Point2D::new(px + ox, py + oy);
                    if strata_gpu_path::is_point_inside_closed_path_rule(pt, curves, fill_rule) {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    let cov = hits as f32 / 4.0;
                    let t = if len_sq > 1e-8 {
                        ((px + 0.5 - gx1) * dx + (py + 0.5 - gy1) * dy) / len_sq
                    } else {
                        0.0
                    };
                    let color = gradient.sample(t);
                    let out_a = color.a() * cov;
                    if out_a > 0.001 {
                        self.set_pixel(x, y, Color::from_f32(color.r(), color.g(), color.b(), out_a));
                    }
                }
            }
        }
    }

    /// Pushes an arbitrary geometric clip mask.
    pub fn push_clip_path(&mut self, bounds: Rect, clip_path: &ClipPath) {
        let mut mask = vec![0u8; self.width * self.height];

        match clip_path {
            ClipPath::None => {
                mask.fill(255);
            }
            ClipPath::Circle {
                radius,
                center_x,
                center_y,
            } => {
                let cx = bounds.x + center_x;
                let cy = bounds.y + center_y;
                let r = *radius;
                for y in 0..self.height {
                    let py = y as f32 + 0.5 - cy;
                    for x in 0..self.width {
                        let px = x as f32 + 0.5 - cx;
                        let d = (px * px + py * py).sqrt() - r;
                        let cov = sdf_coverage(d);
                        mask[y * self.width + x] = (cov * 255.0).round() as u8;
                    }
                }
            }
            ClipPath::Ellipse {
                radius_x,
                radius_y,
                center_x,
                center_y,
            } => {
                let cx = bounds.x + center_x;
                let cy = bounds.y + center_y;
                let rx = (*radius_x).max(1e-4);
                let ry = (*radius_y).max(1e-4);
                for y in 0..self.height {
                    let py = (y as f32 + 0.5 - cy) / ry;
                    for x in 0..self.width {
                        let px = (x as f32 + 0.5 - cx) / rx;
                        let d = (px * px + py * py).sqrt() - 1.0;
                        let cov = (0.5 - d * rx.min(ry)).clamp(0.0, 1.0);
                        mask[y * self.width + x] = (cov * 255.0).round() as u8;
                    }
                }
            }
            ClipPath::Inset {
                top,
                right,
                bottom,
                left,
                border_radius,
            } => {
                let ix = bounds.x + left;
                let iy = bounds.y + top;
                let iw = (bounds.width - left - right).max(0.0);
                let ih = (bounds.height - top - bottom).max(0.0);
                let half_w = iw * 0.5;
                let half_h = ih * 0.5;
                let cx = ix + half_w;
                let cy = iy + half_h;
                for y in 0..self.height {
                    let py = y as f32 + 0.5 - cy;
                    for x in 0..self.width {
                        let px = x as f32 + 0.5 - cx;
                        let d = sd_rounded_rect(px, py, half_w, half_h, *border_radius);
                        let cov = sdf_coverage(d);
                        mask[y * self.width + x] = (cov * 255.0).round() as u8;
                    }
                }
            }
            ClipPath::Polygon(pts) => {
                if pts.len() >= 3 {
                    let poly_pts: Vec<(f32, f32)> = pts
                        .iter()
                        .map(|p| (bounds.x + p.x, bounds.y + p.y))
                        .collect();
                    for y in 0..self.height {
                        let py = y as f32 + 0.5;
                        for x in 0..self.width {
                            let px = x as f32 + 0.5;
                            let mut inside = false;
                            let n = poly_pts.len();
                            let mut j = n - 1;
                            for i in 0..n {
                                let (xi, yi) = poly_pts[i];
                                let (xj, yj) = poly_pts[j];
                                if ((yi > py) != (yj > py))
                                    && (px < (xj - xi) * (py - yi) / (yj - yi) + xi)
                                {
                                    inside = !inside;
                                }
                                j = i;
                            }
                            if inside {
                                mask[y * self.width + x] = 255;
                            }
                        }
                    }
                }
            }
            ClipPath::Path(svg_data) => {
                let path = strata_gpu_path::PathBuilder::from_svg(svg_data);
                let curves = path.to_quadratics(0.2);
                let offset_curves: Vec<strata_gpu_path::QuadraticBezier> = curves
                    .into_iter()
                    .map(|q| {
                        strata_gpu_path::QuadraticBezier::new(
                            strata_gpu_path::Point2D::new(q.p0.x + bounds.x, q.p0.y + bounds.y),
                            strata_gpu_path::Point2D::new(q.p1.x + bounds.x, q.p1.y + bounds.y),
                            strata_gpu_path::Point2D::new(q.p2.x + bounds.x, q.p2.y + bounds.y),
                        )
                    })
                    .collect();

                for y in 0..self.height {
                    let py = y as f32 + 0.5;
                    for x in 0..self.width {
                        let pt = strata_gpu_path::Point2D::new(x as f32 + 0.5, py);
                        if strata_gpu_path::is_point_inside_closed_path(pt, &offset_curves) {
                            mask[y * self.width + x] = 255;
                        }
                    }
                }
            }
        }

        if let Some(parent) = self.clip_mask_stack.last() {
            for i in 0..mask.len() {
                mask[i] = ((mask[i] as u16 * parent[i] as u16) / 255) as u8;
            }
        }

        self.clip_mask_stack.push(mask);
    }

    /// Pops the active geometric clip mask.
    pub fn pop_clip_path(&mut self) {
        self.clip_mask_stack.pop();
    }

    /// Convenience alias for execute_display_list.
    pub fn render_display_list(&mut self, list: &DisplayList) {
        self.execute_display_list(list);
    }

    /// Executes an entire DisplayList onto this FrameBuffer.
    pub fn execute_display_list(&mut self, list: &DisplayList) {
        let full_bounds = Rect::new(0.0, 0.0, self.width as f32, self.height as f32);
        self.execute_display_list_damaged(list, full_bounds);
    }

    /// Executes a display list scissored strictly to the clustered damage regions tracked by the DamageTracker.
    pub fn rasterize_damaged(
        &mut self,
        list: &DisplayList,
        damage: &crate::compositor::DamageTracker,
    ) {
        let clusters = damage.cluster_damage_rects();
        if clusters.is_empty() {
            return;
        }

        for damage_rect in clusters {
            self.execute_display_list_damaged(list, damage_rect);
        }
    }

    /// Executes drawing commands strictly scissored to the specified damage rectangle.
    /// Commands that do not intersect damage are skipped in O(1).
    pub fn execute_display_list_damaged(&mut self, list: &DisplayList, damage: Rect) {
        if damage.width <= 0.0 || damage.height <= 0.0 {
            return;
        }

        let mut clip_stack: Vec<Rect> = Vec::new();
        let mut transform_stack: Vec<strata_primitives::geom::Matrix4x4> = Vec::new();
        let mut filter_stack: Vec<(Rect, strata_style::effects::BackdropFilter)> = Vec::new();
        let mut layer_stack: Vec<LayerState> = Vec::new();
        let mut layer_pool: Vec<FrameBuffer> = Vec::new();

        let alloc_layer = |pool: &mut Vec<FrameBuffer>, w: usize, h: usize| -> FrameBuffer {
            if let Some(pos) = pool.iter().position(|b| b.width == w && b.height == h) {
                let mut fb = pool.swap_remove(pos);
                fb.pixels.fill(0);
                fb.clip_mask_stack.clear();
                fb
            } else {
                FrameBuffer::new(w, h)
            }
        };
        let layer_rect_for = |clip_stack: &[Rect], damage: Rect, fb_w: usize, fb_h: usize| -> (isize, isize, usize, usize) {
            let eff = match clip_stack.last() {
                Some(prev) => prev.intersect(damage),
                None => Some(damage),
            };
            let Some(r) = eff else {
                return (0, 0, 0, 0);
            };
            let x0 = (r.x.floor() as isize).clamp(0, fb_w as isize);
            let y0 = (r.y.floor() as isize).clamp(0, fb_h as isize);
            let x1 = (r.max_x().ceil() as isize).clamp(0, fb_w as isize);
            let y1 = (r.max_y().ceil() as isize).clamp(0, fb_h as isize);
            if x1 <= x0 || y1 <= y0 {
                (0, 0, 0, 0)
            } else {
                (x0, y0, (x1 - x0) as usize, (y1 - y0) as usize)
            }
        };
        let active_layer_offset = |layers: &[LayerState]| -> (isize, isize) {
            layers
                .iter()
                .rev()
                .find(|l| !l.passthrough)
                .map(|l| (l.offset_x, l.offset_y))
                .unwrap_or((0, 0))
        };
        let pop_and_composite = |layers: &mut Vec<LayerState>,
                                 pool: &mut Vec<FrameBuffer>,
                                 root: &mut FrameBuffer,
                                 clip_stack: &[Rect],
                                 damage: Rect| {
            let Some(popped) = layers.pop() else {
                return;
            };
            if popped.passthrough {
                return;
            }
            if popped.buffer.width > 0 && popped.buffer.height > 0 {
                let effective_clip = match clip_stack.last() {
                    Some(prev) => prev.intersect(damage),
                    None => Some(damage),
                };
                if let Some(top_idx) = layers.iter().rposition(|l| !l.passthrough) {
                    let (dst_ox, dst_oy) = (layers[top_idx].offset_x, layers[top_idx].offset_y);
                    composite_layer_offset(
                        &mut layers[top_idx].buffer,
                        dst_ox,
                        dst_oy,
                        &popped.buffer,
                        popped.offset_x,
                        popped.offset_y,
                        popped.opacity,
                        popped.blend_mode,
                        effective_clip,
                    );
                } else {
                    composite_layer_offset(
                        root,
                        0,
                        0,
                        &popped.buffer,
                        popped.offset_x,
                        popped.offset_y,
                        popped.opacity,
                        popped.blend_mode,
                        effective_clip,
                    );
                }
                if pool.len() < 8 {
                    pool.push(popped.buffer);
                }
            }
        };

        for cmd in list.commands() {
            // 1. Process state stack push/pop operations
            match cmd {
                DrawCommand::PushClip { bounds, .. } => {
                    let combined = match clip_stack.last() {
                        Some(prev) => prev
                            .intersect(*bounds)
                            .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0)),
                        None => *bounds,
                    };
                    clip_stack.push(combined);
                    continue;
                }
                DrawCommand::PopClip => {
                    clip_stack.pop();
                    continue;
                }
                DrawCommand::PushTransform { matrix } => {
                    let combined = match transform_stack.last() {
                        Some(prev) => prev.multiply(matrix),
                        None => *matrix,
                    };
                    transform_stack.push(combined);
                    continue;
                }
                DrawCommand::PopTransform => {
                    transform_stack.pop();
                    continue;
                }
                DrawCommand::PushFilter { bounds, filter } => {
                    filter_stack.push((*bounds, filter.clone()));
                    continue;
                }
                DrawCommand::PopFilter => {
                    if let Some((bounds, filter)) = filter_stack.pop() {
                        let active_matrix = transform_stack.last();
                        let tb = if let Some(mat) = active_matrix {
                            if !mat.is_identity() {
                                let (x, y, w, h) = mat.transform_bounds(
                                    bounds.x,
                                    bounds.y,
                                    bounds.width,
                                    bounds.height,
                                );
                                Rect::new(x, y, w, h)
                            } else {
                                bounds
                            }
                        } else {
                            bounds
                        };
                        let (lox, loy) = active_layer_offset(&layer_stack);
                        let local_tb = Rect::new(tb.x - lox as f32, tb.y - loy as f32, tb.width, tb.height);
                        let target = match layer_stack.iter_mut().rev().find(|l| !l.passthrough) {
                            Some(top) => &mut top.buffer,
                            None => &mut *self,
                        };
                        target.apply_filter(local_tb, &filter);
                    }
                    continue;
                }
                DrawCommand::PushBackdropFilter {
                    bounds,
                    radius,
                    filter,
                } => {
                    if !filter.is_empty() && bounds.width > 0.0 && bounds.height > 0.0 {
                        let tb = if let Some(mat) = transform_stack.last() {
                            if *mat != strata_primitives::geom::Matrix4x4::identity() {
                                let (x, y, w, h) = mat.transform_bounds(
                                    bounds.x,
                                    bounds.y,
                                    bounds.width,
                                    bounds.height,
                                );
                                Rect::new(x, y, w, h)
                            } else {
                                *bounds
                            }
                        } else {
                            *bounds
                        };
                        let effective_clip = match clip_stack.last() {
                            Some(prev) => prev.intersect(damage),
                            None => Some(damage),
                        };
                        if let Some(clip_r) = effective_clip {
                            let (lox, loy) = active_layer_offset(&layer_stack);
                            let local_tb = Rect::new(tb.x - lox as f32, tb.y - loy as f32, tb.width, tb.height);
                            let local_clip = Rect::new(
                                clip_r.x - lox as f32,
                                clip_r.y - loy as f32,
                                clip_r.width,
                                clip_r.height,
                            );
                            let target = match layer_stack.iter_mut().rev().find(|l| !l.passthrough) {
                                Some(top) => &mut top.buffer,
                                None => &mut *self,
                            };
                            target.apply_backdrop_filter(local_tb, *radius, filter, Some(local_clip));
                        }
                    }
                    continue;
                }
                DrawCommand::PopBackdropFilter => {
                    continue;
                }
                DrawCommand::PushOpacity { alpha } => {
                    if *alpha >= 0.999 {
                        layer_stack.push(LayerState {
                            buffer: FrameBuffer::new(0, 0),
                            opacity: 1.0,
                            blend_mode: BlendMode::Normal,
                            offset_x: 0,
                            offset_y: 0,
                            passthrough: true,
                        });
                    } else {
                        let (lx0, ly0, lw, lh) =
                            layer_rect_for(&clip_stack, damage, self.width, self.height);
                        let buffer = if lw == 0 || lh == 0 {
                            FrameBuffer::new(0, 0)
                        } else {
                            alloc_layer(&mut layer_pool, lw, lh)
                        };
                        layer_stack.push(LayerState {
                            buffer,
                            opacity: *alpha,
                            blend_mode: BlendMode::Normal,
                            offset_x: lx0,
                            offset_y: ly0,
                            passthrough: false,
                        });
                    }
                    continue;
                }
                DrawCommand::PopOpacity => {
                    pop_and_composite(&mut layer_stack, &mut layer_pool, self, &clip_stack, damage);
                    continue;
                }
                DrawCommand::PushBlendMode { mode } => {
                    let (lx0, ly0, lw, lh) =
                        layer_rect_for(&clip_stack, damage, self.width, self.height);
                    let buffer = if lw == 0 || lh == 0 {
                        FrameBuffer::new(0, 0)
                    } else {
                        alloc_layer(&mut layer_pool, lw, lh)
                    };
                    layer_stack.push(LayerState {
                        buffer,
                        opacity: 1.0,
                        blend_mode: *mode,
                        offset_x: lx0,
                        offset_y: ly0,
                        passthrough: false,
                    });
                    continue;
                }
                DrawCommand::PopBlendMode => {
                    pop_and_composite(&mut layer_stack, &mut layer_pool, self, &clip_stack, damage);
                    continue;
                }
                DrawCommand::PushIsolation { .. } => {
                    let (lx0, ly0, lw, lh) =
                        layer_rect_for(&clip_stack, damage, self.width, self.height);
                    let buffer = if lw == 0 || lh == 0 {
                        FrameBuffer::new(0, 0)
                    } else {
                        alloc_layer(&mut layer_pool, lw, lh)
                    };
                    layer_stack.push(LayerState {
                        buffer,
                        opacity: 1.0,
                        blend_mode: BlendMode::Normal,
                        offset_x: lx0,
                        offset_y: ly0,
                        passthrough: false,
                    });
                    continue;
                }
                DrawCommand::PopIsolation => {
                    pop_and_composite(&mut layer_stack, &mut layer_pool, self, &clip_stack, damage);
                    continue;
                }
                DrawCommand::PushClipPath { bounds, clip_path } => {
                    let active_matrix = transform_stack.last();
                    let tb = if let Some(mat) = active_matrix {
                        if !mat.is_identity() {
                            let (x, y, w, h) = mat.transform_bounds(
                                bounds.x,
                                bounds.y,
                                bounds.width,
                                bounds.height,
                            );
                            Rect::new(x, y, w, h)
                        } else {
                            *bounds
                        }
                    } else {
                        *bounds
                    };
                    let (lox, loy) = active_layer_offset(&layer_stack);
                    let local_tb = Rect::new(tb.x - lox as f32, tb.y - loy as f32, tb.width, tb.height);
                    let target = match layer_stack.iter_mut().rev().find(|l| !l.passthrough) {
                        Some(top) => &mut top.buffer,
                        None => &mut *self,
                    };
                    target.push_clip_path(local_tb, clip_path);
                    continue;
                }
                DrawCommand::PopClipPath => {
                    let target = match layer_stack.iter_mut().rev().find(|l| !l.passthrough) {
                        Some(top) => &mut top.buffer,
                        None => &mut *self,
                    };
                    target.pop_clip_path();
                    continue;
                }
                _ => {}
            }

            // 2. Compute effective damage / clip rectangle
            let world_clip = match clip_stack.last() {
                Some(prev) => match prev.intersect(damage) {
                    Some(c) => c,
                    None => continue,
                },
                None => damage,
            };

            let active_matrix = transform_stack.last();
            let world_transform_rect = |r: Rect| -> Rect {
                if let Some(mat) = active_matrix {
                    if !mat.is_identity() {
                        let (x, y, w, h) = mat.transform_bounds(r.x, r.y, r.width, r.height);
                        return Rect::new(x, y, w, h);
                    }
                }
                r
            };

            // 3. Skip drawing commands whose bounds do not intersect effective clip
            let transformed_cmd_bounds = cmd.bounds().map(world_transform_rect);
            if let Some(cmd_bounds) = transformed_cmd_bounds {
                if cmd_bounds.intersect(world_clip).is_none() {
                    continue;
                }
            }

            // Translate into active offscreen layer's local coordinate space (if any).
            let (lox_i, loy_i) = active_layer_offset(&layer_stack);
            let (lox, loy) = (lox_i as f32, loy_i as f32);
            let effective_clip = Rect::new(
                world_clip.x - lox,
                world_clip.y - loy,
                world_clip.width,
                world_clip.height,
            );
            let transform_rect_fn = |r: Rect| -> Rect {
                let tr = world_transform_rect(r);
                Rect::new(tr.x - lox, tr.y - loy, tr.width, tr.height)
            };

            // 4. Dispatch drawing commands to target
            let target = match layer_stack.iter_mut().rev().find(|l| !l.passthrough) {
                Some(top) => {
                    if top.buffer.width == 0 || top.buffer.height == 0 {
                        continue;
                    }
                    &mut top.buffer
                }
                None => &mut *self,
            };

            match cmd {
                DrawCommand::DrawRect { bounds, color } => {
                    target.draw_rect(transform_rect_fn(*bounds), *color, Some(effective_clip));
                }
                DrawCommand::DrawRoundedRect {
                    bounds,
                    color,
                    border_radius,
                    border_width,
                    border_color,
                } => {
                    target.draw_rounded_rect(
                        transform_rect_fn(*bounds),
                        *color,
                        border_radius.top_left,
                        border_width.top,
                        *border_color,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawShadow { bounds, shadow, .. } => {
                    target.draw_shadow(transform_rect_fn(*bounds), shadow, Some(effective_clip));
                }
                DrawCommand::DrawBorder {
                    bounds,
                    widths,
                    color,
                    border_radius,
                    ..
                } => {
                    target.draw_rounded_rect(
                        transform_rect_fn(*bounds),
                        Color::TRANSPARENT,
                        border_radius.top_left,
                        widths.top,
                        Some(*color),
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawText {
                    origin,
                    bounds_width,
                    bounds_height,
                    text_align,
                    text,
                    font_size,
                    line_height,
                    color,
                    is_monospace,
                    font_family,
                    ..
                } => {
                    let scale = (*font_size / 16.0).max(0.65);
                    let mono = *is_monospace || *font_family == strata_primitives::AtomId::FONT_MONO;
                    let char_w = 8.0 * scale;
                    let step_y = crate::compositor::effective_draw_text_line_height(
                        *font_size,
                        *line_height,
                    );
                    let (lines, start_y_off) = crate::compositor::layout_draw_text_lines(
                        text,
                        *bounds_width,
                        *bounds_height,
                        *font_size,
                        *line_height,
                        *text_align,
                        |ch| {
                            if mono {
                                char_w
                            } else {
                                crate::font::proportional_glyph_advance(ch, scale)
                            }
                        },
                    );
                    for (line_idx, (line_ox, line_str)) in lines.into_iter().enumerate() {
                        let lx = origin.0 + line_ox;
                        let ly = origin.1 + start_y_off + line_idx as f32 * step_y;
                        let (ox, oy) = if let Some(m) = active_matrix {
                            m.transform_point(lx, ly)
                        } else {
                            (lx, ly)
                        };
                        let local_ox = ox - lox;
                        let local_oy = oy - loy;
                        if local_oy + step_y < effective_clip.y
                            || local_oy > effective_clip.max_y()
                        {
                            continue;
                        }
                        target.draw_text_with_spacing(
                            (local_ox, local_oy),
                            line_str,
                            *font_size,
                            *color,
                            Some(effective_clip),
                            mono,
                        );
                    }
                }
                DrawCommand::DrawViewport3D { bounds, scene } => {
                    crate::rasterizer3d::render_scene_3d_with_textures(
                        target,
                        transform_rect_fn(*bounds),
                        scene,
                        Some(effective_clip),
                        scene.textures_deref(),
                    );
                }
                DrawCommand::DrawCanvas2D { bounds, commands } => {
                    let tb = transform_rect_fn(*bounds);
                    crate::canvas2d::rasterize_canvas_commands(
                        target,
                        commands,
                        tb.x,
                        tb.y,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawGpuSurface { bounds, callback } => {
                    let tb = transform_rect_fn(*bounds);
                    if tb.width > 0.0 && tb.height > 0.0 {
                        let mut ctx = crate::custom_shader::GpuRenderContext::new(tb, 0.0, 0);
                        callback.invoke(&mut ctx);
                    }
                }
                DrawCommand::DrawTextFragments { fragments } => {
                    for frag in fragments {
                        if !frag.text.is_empty() {
                            let fb = transform_rect_fn(frag.bounds);
                            target.draw_text(
                                (fb.x, fb.y),
                                &frag.text,
                                frag.style.font_size,
                                frag.style.color,
                                Some(effective_clip),
                            );
                        }
                    }
                }
                DrawCommand::DrawInsetShadow { bounds, shadow, .. } => {
                    target.draw_shadow(transform_rect_fn(*bounds), shadow, Some(effective_clip));
                }
                DrawCommand::DrawLinearGradient {
                    bounds,
                    angle_deg,
                    stops,
                    border_radius,
                } => {
                    target.draw_linear_gradient(
                        transform_rect_fn(*bounds),
                        *angle_deg,
                        stops,
                        border_radius.top_left,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawRadialGradient {
                    bounds,
                    center,
                    stops,
                    border_radius,
                } => {
                    target.draw_radial_gradient(
                        transform_rect_fn(*bounds),
                        *center,
                        stops,
                        border_radius.top_left,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawImage {
                    bounds,
                    image,
                    object_fit,
                } => {
                    target.draw_image_with_fit(
                        transform_rect_fn(*bounds),
                        image,
                        *object_fit,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawSvgPath {
                    bounds,
                    path_data,
                    stroke_color,
                    fill_color,
                    fill_gradient,
                    stroke_gradient,
                    stroke_width,
                    stroke_linecap,
                    stroke_linejoin,
                    stroke_dasharray,
                    fill_rule,
                    view_box,
                } => {
                    target.draw_svg_path_with_gradients(
                        transform_rect_fn(*bounds),
                        path_data,
                        *stroke_color,
                        *fill_color,
                        fill_gradient.as_ref(),
                        stroke_gradient.as_ref(),
                        *stroke_width,
                        *stroke_linecap,
                        *stroke_linejoin,
                        stroke_dasharray,
                        *fill_rule,
                        *view_box,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawGpuPath {
                    bounds,
                    path,
                    stroke,
                    fill_color,
                    stroke_color,
                    transform,
                } => {
                    let mut combined_transform = *transform;
                    if let Some(m) = active_matrix {
                        combined_transform = Some(match combined_transform {
                            Some(t) => m.multiply(&t),
                            None => *m,
                        });
                    }
                    target.draw_gpu_path(
                        transform_rect_fn(*bounds),
                        path,
                        *stroke,
                        *fill_color,
                        *stroke_color,
                        combined_transform,
                        Some(effective_clip),
                    );
                }
                _ => {}
            }
        }

        // Flush any remaining active layers
        while !layer_stack.is_empty() {
            pop_and_composite(&mut layer_stack, &mut layer_pool, self, &clip_stack, damage);
        }
    }

    fn compute_clamped_bounds(
        &self,
        bounds: Rect,
        clip: Option<Rect>,
    ) -> (usize, usize, usize, usize) {
        let rect = match clip {
            Some(c) => bounds.intersect(c).unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0)),
            None => bounds,
        };

        let min_x = (rect.x.floor() as isize).max(0).min(self.width as isize) as usize;
        let max_x = (rect.max_x().ceil() as isize)
            .max(0)
            .min(self.width as isize) as usize;
        let min_y = (rect.y.floor() as isize).max(0).min(self.height as isize) as usize;
        let max_y = (rect.max_y().ceil() as isize)
            .max(0)
            .min(self.height as isize) as usize;

        (min_x, max_x, min_y, max_y)
    }

    /// Encodes the current RGBA framebuffer into a standard, spec-compliant PNG byte buffer
    /// using fast zlib/deflate compression (level 1).
    pub fn to_png_bytes(&self) -> Result<Vec<u8>, String> {
        self.to_png_bytes_with_compression(1)
    }

    /// Encodes the current RGBA framebuffer into a PNG byte buffer with selectable deflate level
    /// (`0` writes uncompressed RFC 1951 store blocks; `1..=10` compresses with `miniz_oxide`).
    pub fn to_png_bytes_with_compression(&self, level: u8) -> Result<Vec<u8>, String> {
        if self.width == 0 || self.height == 0 {
            return Err("FrameBuffer dimensions must be non-zero to encode PNG".to_string());
        }

        let mut out = Vec::new();
        // 1. PNG 8-byte signature
        out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

        // 2. IHDR Chunk (13 bytes)
        let mut ihdr_data = Vec::with_capacity(13);
        ihdr_data.extend_from_slice(&(self.width as u32).to_be_bytes());
        ihdr_data.extend_from_slice(&(self.height as u32).to_be_bytes());
        ihdr_data.push(8); // Bit depth: 8 bits per channel
        ihdr_data.push(6); // Color type: 6 = RGBA
        ihdr_data.push(0); // Compression method: 0 = Deflate
        ihdr_data.push(0); // Filter method: 0 = Standard
        ihdr_data.push(0); // Interlace method: 0 = None
        write_png_chunk(&mut out, b"IHDR", &ihdr_data);

        // 3. Raw Scanlines with Filter None (0)
        let row_stride = self.width * 4;
        let mut raw_scanlines = Vec::with_capacity(self.height * (1 + row_stride));
        for y in 0..self.height {
            raw_scanlines.push(0); // Filter type: None
            let row_start = y * row_stride;
            raw_scanlines.extend_from_slice(&self.pixels[row_start..row_start + row_stride]);
        }

        // 4. Deflate zlib stream (RFC 1950 & RFC 1951)
        let deflate_stream = if level == 0 {
            let mut stream = Vec::new();
            stream.push(0x78); // CMF: Deflate, 32K window
            stream.push(0x01); // FLG: No preset dict, check bits

            const CHUNK_SIZE: usize = 65535;
            let total = raw_scanlines.len();
            let mut offset = 0;
            while offset < total {
                let chunk_len = (total - offset).min(CHUNK_SIZE);
                let is_last = (offset + chunk_len) >= total;
                let bfinal_btype: u8 = if is_last { 0x01 } else { 0x00 };
                stream.push(bfinal_btype);

                let len_u16 = chunk_len as u16;
                let nlen_u16 = !len_u16;
                stream.extend_from_slice(&len_u16.to_le_bytes());
                stream.extend_from_slice(&nlen_u16.to_le_bytes());
                stream.extend_from_slice(&raw_scanlines[offset..offset + chunk_len]);
                offset += chunk_len;
            }

            let adler = adler32(&raw_scanlines);
            stream.extend_from_slice(&adler.to_be_bytes());
            stream
        } else {
            miniz_oxide::deflate::compress_to_vec_zlib(&raw_scanlines, level.min(10))
        };

        // 5. IDAT Chunk
        write_png_chunk(&mut out, b"IDAT", &deflate_stream);

        // 6. IEND Chunk
        write_png_chunk(&mut out, b"IEND", &[]);

        Ok(out)
    }

    /// Exports the current framebuffer to a PNG image file at the specified path.
    pub fn export_png<P: AsRef<Path>>(&self, path: P) -> std::io::Result<()> {
        let bytes = self.to_png_bytes().map_err(std::io::Error::other)?;
        let mut file = File::create(path)?;
        file.write_all(&bytes)?;
        file.flush()?;
        Ok(())
    }

    /// Computes a 64-bit difference hash (dHash) for visual regression testing and perceptual diffing.
    #[allow(clippy::needless_range_loop)]
    pub fn compute_phash(&self) -> u64 {
        if self.width == 0 || self.height == 0 {
            return 0;
        }

        let mut grid = [[0.0f32; 9]; 8];
        for y in 0..8 {
            for x in 0..9 {
                let px = (((x as f32 + 0.5) * self.width as f32 / 9.0).floor() as usize)
                    .min(self.width - 1);
                let py = (((y as f32 + 0.5) * self.height as f32 / 8.0).floor() as usize)
                    .min(self.height - 1);
                let idx = (py * self.width + px) * 4;
                let r = self.pixels[idx] as f32;
                let g = self.pixels[idx + 1] as f32;
                let b = self.pixels[idx + 2] as f32;
                grid[y][x] = 0.299 * r + 0.587 * g + 0.114 * b;
            }
        }

        let mut hash = 0u64;
        for y in 0..8 {
            for x in 0..8 {
                if grid[y][x] > grid[y][x + 1] {
                    hash |= 1u64 << (y * 8 + x);
                }
            }
        }
        hash
    }

    /// Computes the Hamming distance (number of differing bits) between two perceptual hashes.
    pub fn phash_distance(hash_a: u64, hash_b: u64) -> u32 {
        (hash_a ^ hash_b).count_ones()
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
            j += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn adler32(data: &[u8]) -> u32 {
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in data {
        s1 = (s1 + b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    (s2 << 16) | s1
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);

    let mut crc = 0xFFFF_FFFFu32;
    for &byte in chunk_type {
        let idx = ((crc ^ (byte as u32)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC_TABLE[idx];
    }
    for &byte in data {
        let idx = ((crc ^ (byte as u32)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC_TABLE[idx];
    }
    let final_crc = !crc;
    out.extend_from_slice(&final_crc.to_be_bytes());
}

struct LayerState {
    buffer: FrameBuffer,
    opacity: f32,
    blend_mode: BlendMode,
    offset_x: isize,
    offset_y: isize,
    passthrough: bool,
}

#[allow(clippy::too_many_arguments)]
fn composite_layer_offset(
    dst: &mut FrameBuffer,
    dst_off_x: isize,
    dst_off_y: isize,
    src: &FrameBuffer,
    src_off_x: isize,
    src_off_y: isize,
    opacity: f32,
    blend_mode: BlendMode,
    world_clip: Option<Rect>,
) {
    if opacity <= 0.0 || src.width == 0 || src.height == 0 || dst.width == 0 || dst.height == 0 {
        return;
    }
    let opacity = opacity.clamp(0.0, 1.0);
    let mut x0 = src_off_x.max(dst_off_x);
    let mut y0 = src_off_y.max(dst_off_y);
    let mut x1 = (src_off_x + src.width as isize).min(dst_off_x + dst.width as isize);
    let mut y1 = (src_off_y + src.height as isize).min(dst_off_y + dst.height as isize);
    if let Some(c) = world_clip {
        x0 = x0.max(c.x.floor() as isize);
        y0 = y0.max(c.y.floor() as isize);
        x1 = x1.min(c.max_x().ceil() as isize);
        y1 = y1.min(c.max_y().ceil() as isize);
    }
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let has_mask = dst.clip_mask_stack.last();
    for wy in y0..y1 {
        let sy = (wy - src_off_y) as usize;
        let dy = (wy - dst_off_y) as usize;
        let src_row = sy * src.width;
        let dst_row = dy * dst.width;
        for wx in x0..x1 {
            let sx = (wx - src_off_x) as usize;
            let src_idx = (src_row + sx) * 4;
            let src_raw_a = src.pixels[src_idx + 3] as f32 / 255.0;
            if src_raw_a <= 0.001 {
                continue;
            }

            let dx = (wx - dst_off_x) as usize;
            let clip_cov = if let Some(mask) = has_mask {
                mask[dst_row + dx] as f32 / 255.0
            } else {
                1.0
            };
            if clip_cov <= 0.001 {
                continue;
            }

            let cs_r = src.pixels[src_idx] as f32 / 255.0;
            let cs_g = src.pixels[src_idx + 1] as f32 / 255.0;
            let cs_b = src.pixels[src_idx + 2] as f32 / 255.0;
            let alpha_s = (src_raw_a * opacity * clip_cov).clamp(0.0, 1.0);

            let dst_idx = (dst_row + dx) * 4;
            let cb_r = dst.pixels[dst_idx] as f32 / 255.0;
            let cb_g = dst.pixels[dst_idx + 1] as f32 / 255.0;
            let cb_b = dst.pixels[dst_idx + 2] as f32 / 255.0;
            let alpha_b = dst.pixels[dst_idx + 3] as f32 / 255.0;

            let b_r = blend_channel(cb_r, cs_r, blend_mode);
            let b_g = blend_channel(cb_g, cs_g, blend_mode);
            let b_b = blend_channel(cb_b, cs_b, blend_mode);

            let alpha_o = alpha_s + alpha_b * (1.0 - alpha_s);
            if alpha_o > 1e-5 {
                let out_r = ((1.0 - alpha_b) * alpha_s * cs_r
                    + (1.0 - alpha_s) * alpha_b * cb_r
                    + alpha_b * alpha_s * b_r)
                    / alpha_o;
                let out_g = ((1.0 - alpha_b) * alpha_s * cs_g
                    + (1.0 - alpha_s) * alpha_b * cb_g
                    + alpha_b * alpha_s * b_g)
                    / alpha_o;
                let out_b = ((1.0 - alpha_b) * alpha_s * cs_b
                    + (1.0 - alpha_s) * alpha_b * cb_b
                    + alpha_b * alpha_s * b_b)
                    / alpha_o;

                dst.pixels[dst_idx] = (out_r.clamp(0.0, 1.0) * 255.0).round() as u8;
                dst.pixels[dst_idx + 1] = (out_g.clamp(0.0, 1.0) * 255.0).round() as u8;
                dst.pixels[dst_idx + 2] = (out_b.clamp(0.0, 1.0) * 255.0).round() as u8;
                dst.pixels[dst_idx + 3] = (alpha_o.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
}

fn blend_channel(cb: f32, cs: f32, mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Normal => cs,
        BlendMode::Multiply => cb * cs,
        BlendMode::Screen => cb + cs - cb * cs,
        BlendMode::Darken => cb.min(cs),
        BlendMode::Lighten => cb.max(cs),
        BlendMode::Difference => (cb - cs).abs(),
        BlendMode::Exclusion => cb + cs - 2.0 * cb * cs,
        BlendMode::Overlay => {
            if cb <= 0.5 {
                2.0 * cb * cs
            } else {
                1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
            }
        }
        BlendMode::HardLight => {
            if cs <= 0.5 {
                2.0 * cb * cs
            } else {
                1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
            }
        }
        BlendMode::SoftLight => {
            if cs <= 0.5 {
                cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
            } else {
                let d = if cb <= 0.25 {
                    ((16.0 * cb - 12.0) * cb + 4.0) * cb
                } else {
                    cb.sqrt()
                };
                cb + (2.0 * cs - 1.0) * (d - cb)
            }
        }
        BlendMode::ColorDodge => {
            if cb == 0.0 {
                0.0
            } else if cs >= 1.0 {
                1.0
            } else {
                (cb / (1.0 - cs)).min(1.0)
            }
        }
        BlendMode::ColorBurn => {
            if cb >= 1.0 {
                1.0
            } else if cs <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - cb) / cs).min(1.0)
            }
        }
        _ => cs,
    }
}

fn normalize_color_stops(stops: &[ColorStop]) -> Vec<(f32, Color)> {
    if stops.is_empty() {
        return Vec::new();
    }
    if stops.len() == 1 {
        return vec![(0.0, stops[0].color), (1.0, stops[0].color)];
    }

    let mut result: Vec<(f32, Color)> = stops
        .iter()
        .map(|s| (s.position.unwrap_or(-1.0), s.color))
        .collect();

    // 1. First stop default is 0.0
    if result[0].0 < 0.0 {
        result[0].0 = 0.0;
    }
    // 2. Last stop default is 1.0
    let last_idx = result.len() - 1;
    if result[last_idx].0 < 0.0 {
        result[last_idx].0 = 1.0;
    }

    // 3. Interpolate missing intermediate positions
    let mut i = 0;
    while i < result.len() {
        if result[i].0 < 0.0 {
            let start_idx = i - 1;
            let start_pos = result[start_idx].0;
            let mut end_idx = i;
            while end_idx < result.len() && result[end_idx].0 < 0.0 {
                end_idx += 1;
            }
            let end_pos = if end_idx < result.len() {
                result[end_idx].0
            } else {
                1.0
            };
            let count = (end_idx - start_idx) as f32;
            let step = (end_pos - start_pos) / count;
            for (k, entry) in result[(start_idx + 1)..end_idx].iter_mut().enumerate() {
                entry.0 = start_pos + step * (k + 1) as f32;
            }
            i = end_idx;
        } else {
            i += 1;
        }
    }

    // 4. Ensure monotonicity
    let mut current_max = 0.0f32;
    for entry in &mut result {
        if entry.0 < current_max {
            entry.0 = current_max;
        } else {
            current_max = entry.0;
        }
    }

    result
}

fn sample_gradient(stops: &[(f32, Color)], t: f32) -> Color {
    if stops.is_empty() {
        return Color::TRANSPARENT;
    }
    let t = t.clamp(0.0, 1.0);
    if t <= stops[0].0 {
        return stops[0].1;
    }
    if t >= stops.last().unwrap().0 {
        return stops.last().unwrap().1;
    }

    for i in 0..stops.len() - 1 {
        let (p0, c0) = stops[i];
        let (p1, c1) = stops[i + 1];
        if t >= p0 && t <= p1 {
            let factor = if p1 > p0 { (t - p0) / (p1 - p0) } else { 0.0 };
            let r = c0.r() + (c1.r() - c0.r()) * factor;
            let g = c0.g() + (c1.g() - c0.g()) * factor;
            let b = c0.b() + (c1.b() - c0.b()) * factor;
            let a = c0.a() + (c1.a() - c0.a()) * factor;
            return Color::from_f32(r, g, b, a);
        }
    }

    stops.last().unwrap().1
}

fn decode_or_get_rgba(data: &[u8], width: usize, height: usize) -> Vec<u8> {
    if data.len() == width * height * 4 {
        return data.to_vec();
    }
    if data.len() >= 8 && data[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        if let Ok(decoded) = decode_png_to_rgba(data, width, height) {
            return decoded;
        }
    }
    if data.len() == width * height * 3 {
        let mut out = Vec::with_capacity(width * height * 4);
        for chunk in data.chunks_exact(3) {
            out.push(chunk[0]);
            out.push(chunk[1]);
            out.push(chunk[2]);
            out.push(255);
        }
        return out;
    }

    vec![0u8; width * height * 4]
}

fn decode_png_to_rgba(
    data: &[u8],
    expected_w: usize,
    expected_h: usize,
) -> Result<Vec<u8>, String> {
    if data.len() < 8 || data[0..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Err("Invalid PNG signature".to_string());
    }

    let mut cursor = 8;
    let mut width = 0usize;
    let mut height = 0usize;
    let mut color_type = 6u8;
    let mut idat_data = Vec::new();

    while cursor + 12 <= data.len() {
        let chunk_len = u32::from_be_bytes(data[cursor..cursor + 4].try_into().unwrap()) as usize;
        let chunk_type = &data[cursor + 4..cursor + 8];
        let chunk_payload = &data[cursor + 8..cursor + 8 + chunk_len];
        cursor += 12 + chunk_len;

        if chunk_type == b"IHDR" {
            if chunk_len < 13 {
                return Err("IHDR chunk too short".to_string());
            }
            width = u32::from_be_bytes(chunk_payload[0..4].try_into().unwrap()) as usize;
            height = u32::from_be_bytes(chunk_payload[4..8].try_into().unwrap()) as usize;
            color_type = chunk_payload[9];
        } else if chunk_type == b"IDAT" {
            idat_data.extend_from_slice(chunk_payload);
        } else if chunk_type == b"IEND" {
            break;
        }
    }

    if width == 0 || height == 0 {
        width = expected_w;
        height = expected_h;
    }

    let decompressed = miniz_oxide::inflate::decompress_to_vec_zlib(&idat_data)
        .map_err(|e| format!("PNG zlib inflation failed: {e:?}"))?;

    let bpp: usize = match color_type {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => 4,
    };

    let stride = 1 + width * bpp;
    if decompressed.len() < height * stride {
        return Err("Decompressed PNG data truncated".to_string());
    }

    let mut uncompressed_rows: Vec<u8> = vec![0u8; height * width * bpp];
    let mut prev_row: Vec<u8> = vec![0u8; width * bpp];

    for y in 0..height {
        let filter_type = decompressed[y * stride];
        let raw_row = &decompressed[y * stride + 1..y * stride + stride];
        let row_out_start = y * width * bpp;
        let row_out = &mut uncompressed_rows[row_out_start..row_out_start + width * bpp];

        match filter_type {
            0 => {
                row_out.copy_from_slice(raw_row);
            }
            1 => {
                for x in 0..raw_row.len() {
                    let a = if x >= bpp { row_out[x - bpp] } else { 0 };
                    row_out[x] = raw_row[x].wrapping_add(a);
                }
            }
            2 => {
                for x in 0..raw_row.len() {
                    let b = prev_row[x];
                    row_out[x] = raw_row[x].wrapping_add(b);
                }
            }
            3 => {
                for x in 0..raw_row.len() {
                    let a = if x >= bpp { row_out[x - bpp] as u16 } else { 0 };
                    let b = prev_row[x] as u16;
                    row_out[x] = raw_row[x].wrapping_add(((a + b) / 2) as u8);
                }
            }
            4 => {
                for x in 0..raw_row.len() {
                    let a = if x >= bpp { row_out[x - bpp] as i32 } else { 0 };
                    let b = prev_row[x] as i32;
                    let c = if x >= bpp {
                        prev_row[x - bpp] as i32
                    } else {
                        0
                    };
                    let p = a + b - c;
                    let pa = (p - a).abs();
                    let pb = (p - b).abs();
                    let pc = (p - c).abs();
                    let pr = if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    };
                    row_out[x] = raw_row[x].wrapping_add(pr as u8);
                }
            }
            _ => {
                row_out.copy_from_slice(raw_row);
            }
        }

        prev_row.copy_from_slice(row_out);
    }

    let mut rgba_out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let row_start = y * width * bpp;
        for x in 0..width {
            let px_start = row_start + x * bpp;
            match color_type {
                6 => {
                    rgba_out.extend_from_slice(&uncompressed_rows[px_start..px_start + 4]);
                }
                2 => {
                    rgba_out.push(uncompressed_rows[px_start]);
                    rgba_out.push(uncompressed_rows[px_start + 1]);
                    rgba_out.push(uncompressed_rows[px_start + 2]);
                    rgba_out.push(255);
                }
                0 => {
                    let g = uncompressed_rows[px_start];
                    rgba_out.push(g);
                    rgba_out.push(g);
                    rgba_out.push(g);
                    rgba_out.push(255);
                }
                4 => {
                    let g = uncompressed_rows[px_start];
                    let a = uncompressed_rows[px_start + 1];
                    rgba_out.push(g);
                    rgba_out.push(g);
                    rgba_out.push(g);
                    rgba_out.push(a);
                }
                _ => {
                    rgba_out.extend_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
    }

    Ok(rgba_out)
}

#[cfg(test)]
mod blur_scratch_buffer_tests {
    use super::*;
    use strata_style::effects::{BackdropFilter, FilterOp};
    use strata_style::types::BorderRadius;

    #[test]
    fn backdrop_and_filter_blur_reuse_scratch_buffers_and_ignore_them_in_eq() {
        let make_pattern = || {
            let mut fb = FrameBuffer::new(48, 36);
            fb.clear(Color::rgb(10, 20, 40));
            fb.clear_rect(Rect::new(16.0, 10.0, 16.0, 16.0), Color::rgb(255, 255, 255));
            fb
        };

        let mut fb = make_pattern();
        let clean = make_pattern();
        assert_eq!(fb, clean);

        let filter = BackdropFilter::new(vec![FilterOp::Blur(4.0)]);
        fb.apply_backdrop_filter(
            Rect::new(10.0, 6.0, 28.0, 24.0),
            BorderRadius::all(4.0),
            &filter,
            None,
        );
        let cap_after_first = fb.blur_scratch_capacities();
        assert!(cap_after_first.0 > 0);
        assert!(cap_after_first.1 > 0);
        assert!(cap_after_first.2 > 0);

        // Edge pixel just outside the white square should have gained brightness from blur.
        let edge_idx = (10 * fb.width + 15) * 4;
        assert!(
            fb.pixels[edge_idx] > 10,
            "expected backdrop blur to bleed white edge, got {}",
            fb.pixels[edge_idx]
        );

        // Repeat with same/smaller region: zero reallocation on all 3 scratch buffers.
        fb.apply_backdrop_filter(
            Rect::new(12.0, 8.0, 20.0, 18.0),
            BorderRadius::all(2.0),
            &filter,
            None,
        );
        assert_eq!(fb.blur_scratch_capacities(), cap_after_first);

        fb.apply_filter(Rect::new(12.0, 8.0, 20.0, 18.0), &filter);
        assert_eq!(fb.blur_scratch_capacities(), cap_after_first);

        // PartialEq must ignore scratch buffer allocations/contents.
        let mut fb_a = make_pattern();
        fb_a.apply_filter(Rect::new(10.0, 6.0, 28.0, 24.0), &filter);
        let mut fb_b = make_pattern();
        fb_b.apply_filter(Rect::new(10.0, 6.0, 28.0, 24.0), &filter);
        fb_b.blur_work.reserve(1024);
        assert_eq!(fb_a, fb_b);
    }

    #[test]
    fn dirty_rect_backdrop_blur_leaves_outside_untouched_and_supports_large_radius() {
        let mut fb = FrameBuffer::new(160, 120);
        fb.clear(Color::rgb(15, 25, 45));
        fb.clear_rect(Rect::new(40.0, 20.0, 40.0, 40.0), Color::rgb(255, 255, 255));
        let before = fb.pixels.clone();

        let filter = BackdropFilter::new(vec![FilterOp::Blur(24.0)]);
        let dirty = Rect::new(30.0, 18.0, 24.0, 20.0);
        fb.apply_backdrop_filter(
            Rect::new(0.0, 0.0, 160.0, 120.0),
            BorderRadius::all(0.0),
            &filter,
            Some(dirty),
        );

        // Inside dirty rect near the white edge must be blurred.
        let inside_idx = (25 * fb.width + 38) * 4;
        assert!(fb.pixels[inside_idx] > 20, "expected blur inside dirty rect");

        // Strictly outside dirty rect must remain byte-for-byte identical.
        let outside_idx = (100 * fb.width + 120) * 4;
        assert_eq!(&fb.pixels[outside_idx..outside_idx + 4], &before[outside_idx..outside_idx + 4]);
    }

    #[test]
    fn svg_path_mask_cache_reuses_mask_with_identical_pixels() {
        let path = "M 2 2 L 22 2 L 22 22 L 2 22 Z";
        let bounds = Rect::new(10.0, 10.0, 24.0, 24.0);
        let mut fb = FrameBuffer::new(80, 60);
        assert_eq!(fb.svg_mask_cache_len(), 0);
        fb.draw_svg_path_with_gradients(
            bounds,
            path,
            Some(Color::rgb(0, 255, 128)),
            Some(Color::rgb(40, 120, 240)),
            None,
            None,
            2.0,
            strata_layout::StrokeLineCap::Round,
            strata_layout::StrokeLineJoin::Round,
            &[],
            strata_layout::FillRule::NonZero,
            (24.0, 24.0),
            None,
        );
        let cached = fb.svg_mask_cache_len();
        assert!(cached >= 2, "expected fill+stroke masks cached, got {cached}");
        let px_first = fb.pixels.clone();

        fb.clear(Color::rgba(0, 0, 0, 0));
        fb.draw_svg_path_with_gradients(
            bounds,
            path,
            Some(Color::rgb(0, 255, 128)),
            Some(Color::rgb(40, 120, 240)),
            None,
            None,
            2.0,
            strata_layout::StrokeLineCap::Round,
            strata_layout::StrokeLineJoin::Round,
            &[],
            strata_layout::FillRule::NonZero,
            (24.0, 24.0),
            None,
        );
        assert_eq!(fb.svg_mask_cache_len(), cached);
        assert_eq!(fb.pixels, px_first);
    }

    #[test]
    fn dirty_rect_push_opacity_matches_full_frame_inside_damage_and_preserves_outside() {
        let mut dl = DisplayList::new();
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 0.0, 120.0, 80.0),
            color: Color::rgb(20, 40, 80),
        });
        dl.push(DrawCommand::PushClip {
            bounds: Rect::new(10.0, 10.0, 80.0, 50.0),
            radius: strata_style::types::BorderRadius::default(),
        });
        dl.push(DrawCommand::PushOpacity { alpha: 0.5 });
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(15.0, 15.0, 70.0, 40.0),
            color: Color::rgb(240, 80, 40),
        });
        dl.push(DrawCommand::PopOpacity);
        dl.push(DrawCommand::PopClip);

        let mut full = FrameBuffer::new(120, 80);
        full.execute_display_list(&dl);

        let mut damaged = FrameBuffer::new(120, 80);
        damaged.clear(Color::rgb(0, 255, 0));
        let before = damaged.pixels.clone();
        let dirty = Rect::new(20.0, 20.0, 30.0, 20.0);
        damaged.execute_display_list_damaged(&dl, dirty);

        for y in 20..40 {
            for x in 20..50 {
                let i = (y * 120 + x) * 4;
                assert_eq!(&damaged.pixels[i..i + 4], &full.pixels[i..i + 4], "mismatch at ({x},{y})");
            }
        }
        let out_i = (5 * 120 + 5) * 4;
        assert_eq!(&damaged.pixels[out_i..out_i + 4], &before[out_i..out_i + 4]);
    }

    #[test]
    fn png_deflate_compression_round_trips_and_shrinks_output() {
        let mut fb = FrameBuffer::new(256, 256);
        fb.clear(Color::rgb(24, 30, 42));
        fb.clear_rect(Rect::new(32.0, 48.0, 192.0, 160.0), Color::rgb(56, 189, 248));

        let raw = fb.to_png_bytes_with_compression(0).expect("uncompressed png");
        let cmp = fb.to_png_bytes().expect("compressed png");
        assert!(
            cmp.len() * 5 < raw.len(),
            "expected compressed PNG ({}) to be >5x smaller than uncompressed ({})",
            cmp.len(),
            raw.len()
        );
        let decoded = decode_png_to_rgba(&cmp, 256, 256).expect("decode compressed png");
        assert_eq!(decoded, fb.pixels);
    }
}
