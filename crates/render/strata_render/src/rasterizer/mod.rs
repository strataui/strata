//! Analytical Signed Distance Field (SDF) 2D Rasterizer & Headless Software FrameBuffer.

mod display_list;
mod effects;
mod encode;
mod image;
mod shapes;
mod svg;

pub use image::{decode_image_dimensions, decode_image_to_rgba8};

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use strata_layout::Rect;
use strata_style::types::Color;

pub(super) const SVG_MASK_CACHE_MAX_ENTRIES: usize = 512;
pub(super) const SVG_MASK_CACHE_MAX_DIM: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct SvgMaskCacheKey {
    pub(super) path_hash: u64,
    pub(super) width_q: u32,
    pub(super) height_q: u32,
    pub(super) vb_w_bits: u32,
    pub(super) vb_h_bits: u32,
    pub(super) is_stroke: bool,
    pub(super) stroke_w_bits: u32,
    pub(super) linecap: u8,
    pub(super) linejoin: u8,
    pub(super) dash_hash: u64,
    pub(super) fill_rule: u8,
    pub(super) frac_x_bucket: u8,
    pub(super) frac_y_bucket: u8,
}

#[derive(Debug, Clone)]
pub(super) struct SvgRasterizedMask {
    pub(super) offset_x: i32,
    pub(super) offset_y: i32,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) alpha: Vec<u8>,
}

pub(super) fn hash_bytes_fnv(bytes: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

pub(super) fn hash_f32_slice(vals: &[f32]) -> u64 {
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

/// Headless in-memory RGBA pixel canvas for software rasterization and automated testing.
#[derive(Debug, Clone)]
pub struct FrameBuffer {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>, // 4 bytes per pixel: [R, G, B, A]
    pub clip_mask_stack: Vec<Vec<u8>>,
    pub(super) blur_work: Vec<f32>,
    pub(super) blur_temp: Vec<f32>,
    pub(super) blur_kernel: Vec<f32>,
    pub(super) svg_mask_cache: HashMap<SvgMaskCacheKey, SvgRasterizedMask>,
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

    pub(super) fn compute_clamped_bounds(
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
}
