use strata_layout::Rect;
use strata_style::types::{BorderRadius, Color};

/// Exact 144-byte GPU instance representation for a linear or radial gradient quad (up to 8 stops).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuGradientInstance {
    pub bounds: [f32; 4],
    pub border_radius: [f32; 4],
    pub clip_rect: [f32; 4],
    pub params: [f32; 4],        // [kind (0=linear, 1=radial), stop_count, 0, 0]
    pub geom: [f32; 4],          // linear: [x0, y0, x1, y1]; radial: [cx, cy, rx, ry]
    pub stop_offsets0: [f32; 4],
    pub stop_offsets1: [f32; 4],
    pub stop_colors0: [u32; 4],
    pub stop_colors1: [u32; 4],
}

impl GpuGradientInstance {
    pub const BYTE_SIZE: usize = std::mem::size_of::<Self>();

    #[inline]
    fn pack_color(c: Color, alpha: f32) -> u32 {
        let (r, g, b, a) = c.to_rgba8();
        let a_eff = ((a as f32) * alpha.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u32;
        (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) | (a_eff << 24)
    }

    fn pack_stops(stops: &[(f32, Color)], alpha: f32) -> (f32, [f32; 4], [f32; 4], [u32; 4], [u32; 4]) {
        if stops.is_empty() {
            return (0.0, [0.0; 4], [0.0; 4], [0; 4], [0; 4]);
        }
        let mut sorted: Vec<(f32, Color)> = stops.iter().map(|&(t, c)| (t.clamp(0.0, 1.0), c)).collect();
        sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut chosen: Vec<(f32, Color)> = Vec::with_capacity(8);
        if sorted.len() <= 8 {
            chosen.extend(sorted);
        } else {
            let last = sorted.len() - 1;
            for i in 0..8 {
                let idx = (i * last + 3) / 7;
                chosen.push(sorted[idx.min(last)]);
            }
        }
        if chosen.len() == 1 {
            chosen.push((1.0, chosen[0].1));
        }
        let mut off0 = [1.0f32; 4];
        let mut off1 = [1.0f32; 4];
        let mut col0 = [0u32; 4];
        let mut col1 = [0u32; 4];
        for (i, &(t, c)) in chosen.iter().enumerate() {
            let packed = Self::pack_color(c, alpha);
            if i < 4 {
                off0[i] = t;
                col0[i] = packed;
            } else {
                off1[i - 4] = t;
                col1[i - 4] = packed;
            }
        }
        (chosen.len() as f32, off0, off1, col0, col1)
    }

    pub fn linear(
        bounds: Rect,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        stops: &[(f32, Color)],
        radius: BorderRadius,
        clip: Rect,
        alpha: f32,
    ) -> Option<Self> {
        let (count, off0, off1, col0, col1) = Self::pack_stops(stops, alpha);
        if count < 1.0 {
            return None;
        }
        Some(Self {
            bounds: [bounds.x, bounds.y, bounds.width, bounds.height],
            border_radius: [radius.top_left, radius.top_right, radius.bottom_right, radius.bottom_left],
            clip_rect: [clip.x, clip.y, clip.width, clip.height],
            params: [0.0, count, 0.0, 0.0],
            geom: [x0, y0, x1, y1],
            stop_offsets0: off0,
            stop_offsets1: off1,
            stop_colors0: col0,
            stop_colors1: col1,
        })
    }

    pub fn radial(
        bounds: Rect,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        stops: &[(f32, Color)],
        radius: BorderRadius,
        clip: Rect,
        alpha: f32,
    ) -> Option<Self> {
        let (count, off0, off1, col0, col1) = Self::pack_stops(stops, alpha);
        if count < 1.0 {
            return None;
        }
        Some(Self {
            bounds: [bounds.x, bounds.y, bounds.width, bounds.height],
            border_radius: [radius.top_left, radius.top_right, radius.bottom_right, radius.bottom_left],
            clip_rect: [clip.x, clip.y, clip.width, clip.height],
            params: [1.0, count, 0.0, 0.0],
            geom: [cx, cy, rx.max(1e-4), ry.max(1e-4)],
            stop_offsets0: off0,
            stop_offsets1: off1,
            stop_colors0: col0,
            stop_colors1: col1,
        })
    }
}

/// CPU staging buffer for instanced linear & radial gradient quads.
#[derive(Debug, Clone, Default)]
pub struct GpuGradientBatch {
    pub instances: Vec<GpuGradientInstance>,
}

impl GpuGradientBatch {
    #[inline]
    pub fn len(&self) -> usize {
        self.instances.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    #[inline]
    pub fn push(&mut self, inst: GpuGradientInstance) {
        self.instances.push(inst);
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        // SAFETY: `GpuGradientInstance` is `#[repr(C)]` POD with zero padding bytes.
        unsafe {
            std::slice::from_raw_parts(
                self.instances.as_ptr() as *const u8,
                self.instances.len() * GpuGradientInstance::BYTE_SIZE,
            )
        }
    }
}
