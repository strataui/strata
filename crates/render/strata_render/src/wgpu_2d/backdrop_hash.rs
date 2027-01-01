use super::layouts::{make_path_instance_layout, make_slug_instance_layout};
use super::types::{
    BackdropBlurUniformData, BackdropCompositeUniformData, KawaseBlurUniformData,
    Wgpu2DRenderer,
};
use crate::gpu_pipeline::{
    GpuGradientInstance, GpuQuadInstance, Hardware2DFrame, HardwareDrawOpKind, HardwareRenderItem,
};
use strata_layout::Rect;

impl Wgpu2DRenderer {
    /// Computes a deterministic 64-bit hash over all 2D `Batch` items in `frame.items[..end_idx]`,
    /// viewport/target dimensions, clear color, damage rect, and effective shared blur radius.
    /// Used to invalidate the cached 1/4-res shared backdrop blur texture only when underlying
    /// pixels actually change.
    #[allow(clippy::too_many_arguments)]
    pub fn hash_2d_items_prefix(
        frame: &Hardware2DFrame,
        end_idx: usize,
        target_w: u32,
        target_h: u32,
        color_format: wgpu::TextureFormat,
        logical_w: f32,
        logical_h: f32,
        clear_color: Option<[f32; 4]>,
        _damage: Option<Rect>,
        effective_blur_px: f32,
    ) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        target_w.hash(&mut h);
        target_h.hash(&mut h);
        color_format.hash(&mut h);
        logical_w.to_bits().hash(&mut h);
        logical_h.to_bits().hash(&mut h);
        ((effective_blur_px * 4.0).round() as i32).hash(&mut h);
        if let Some(c) = clear_color {
            1u8.hash(&mut h);
            for ch in c {
                ch.to_bits().hash(&mut h);
            }
        } else {
            0u8.hash(&mut h);
        }

        let quad_bytes = frame.quads.as_bytes();
        let path_bytes = frame.paths.as_bytes();
        let slug_inst_bytes = frame.text.instance_bytes();
        let path_stride = make_path_instance_layout().array_stride as usize;
        let slug_stride = make_slug_instance_layout().array_stride as usize;
        let mut saw_text = false;

        let end = end_idx.min(frame.items.len());
        for item in &frame.items[..end] {
            if let HardwareRenderItem::Batch(op) = item {
                std::mem::discriminant(&op.kind).hash(&mut h);
                op.clip_mask.hash(&mut h);
                if let Some(sr) = op.scissor_rect {
                    1u8.hash(&mut h);
                    sr.x.to_bits().hash(&mut h);
                    sr.y.to_bits().hash(&mut h);
                    sr.width.to_bits().hash(&mut h);
                    sr.height.to_bits().hash(&mut h);
                } else {
                    0u8.hash(&mut h);
                }
                match op.kind {
                    HardwareDrawOpKind::Gradients => {
                        let grad_bytes = frame.gradients.as_bytes();
                        let s = op.start.saturating_mul(GpuGradientInstance::BYTE_SIZE);
                        let e = op.end.saturating_mul(GpuGradientInstance::BYTE_SIZE);
                        if s <= e && e <= grad_bytes.len() {
                            grad_bytes[s..e].hash(&mut h);
                        }
                    }
                    HardwareDrawOpKind::Images => {
                        let s = op.start.min(frame.images.len());
                        let e = op.end.min(frame.images.len());
                        for img in &frame.images[s..e] {
                            img.dest_rect.x.to_bits().hash(&mut h);
                            img.dest_rect.y.to_bits().hash(&mut h);
                            img.dest_rect.width.to_bits().hash(&mut h);
                            img.dest_rect.height.to_bits().hash(&mut h);
                            img.clip_rect.x.to_bits().hash(&mut h);
                            img.clip_rect.y.to_bits().hash(&mut h);
                            img.clip_rect.width.to_bits().hash(&mut h);
                            img.clip_rect.height.to_bits().hash(&mut h);
                            img.alpha.to_bits().hash(&mut h);
                            (std::sync::Arc::as_ptr(&img.image.data) as usize).hash(&mut h);
                            img.image.data.len().hash(&mut h);
                            img.image.width.hash(&mut h);
                            img.image.height.hash(&mut h);
                        }
                    }
                    HardwareDrawOpKind::Quads => {
                        let s = op.start.saturating_mul(GpuQuadInstance::BYTE_SIZE);
                        let e = op.end.saturating_mul(GpuQuadInstance::BYTE_SIZE);
                        if s <= e && e <= quad_bytes.len() {
                            quad_bytes[s..e].hash(&mut h);
                        }
                    }
                    HardwareDrawOpKind::Paths => {
                        let s = op.start.saturating_mul(path_stride);
                        let e = op.end.saturating_mul(path_stride);
                        if s <= e && e <= path_bytes.len() {
                            path_bytes[s..e].hash(&mut h);
                        }
                    }
                    HardwareDrawOpKind::Text => {
                        saw_text = true;
                        let s = op.start.saturating_mul(slug_stride);
                        let e = op.end.saturating_mul(slug_stride);
                        if s <= e && e <= slug_inst_bytes.len() {
                            slug_inst_bytes[s..e].hash(&mut h);
                        }
                    }
                }
                if let Some(mask_idx) = op.clip_mask {
                    if let Some(mask) = frame.clip_masks.get(mask_idx) {
                        mask.layers.len().hash(&mut h);
                        for layer in &mask.layers {
                            layer.len().hash(&mut h);
                            for poly in layer {
                                poly.len().hash(&mut h);
                                for &(px, py) in poly {
                                    px.to_bits().hash(&mut h);
                                    py.to_bits().hash(&mut h);
                                }
                            }
                        }
                    }
                }
            }
        }
        if saw_text {
            frame.text.curve_bytes().hash(&mut h);
        }
        h.finish()
    }

    /// Computes the effective shared blur radius (in physical pixels) across all blurred
    /// `BackdropFilter` items in `frame.items`.
    pub fn compute_shared_blur_radius_px(
        frame: &Hardware2DFrame,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
    ) -> f32 {
        let sx = target_w.max(1) as f32 / logical_w.max(1.0);
        let sy = target_h.max(1) as f32 / logical_h.max(1.0);
        let avg_scale = ((sx + sy) * 0.5).max(0.01);
        let mut max_blur = 0.0f32;
        for item in &frame.items {
            if let HardwareRenderItem::BackdropFilter { filter, .. } = item {
                let mut blur = 0.0f32;
                for op in &filter.operations {
                    if let strata_style::effects::FilterOp::Blur(r) = op {
                        if r.is_finite() && *r > 0.0 {
                            blur += *r;
                        }
                    }
                }
                max_blur = max_blur.max(blur * avg_scale);
            }
        }
        max_blur
    }

    /// Resets per-frame dynamic uniform cursors and pre-grows the backdrop uniform arenas
    /// BEFORE recording into a single frame `CommandEncoder` so buffers are never reallocated
    /// mid-encoder.
    pub fn begin_backdrop_frame(
        &mut self,
        blur_slots_needed: u32,
        kawase_slots_needed: u32,
        comp_slots_needed: u32,
    ) {
        self.backdrop_blur_slot_cursor = 0;
        self.backdrop_kawase_slot_cursor = 0;
        self.backdrop_composite_slot_cursor = 0;

        let stride = self.backdrop_uniform_stride as u64;
        let mut targets_invalidated = false;

        if blur_slots_needed > self.backdrop_blur_ubuf_slots {
            let next = blur_slots_needed.next_power_of_two().max(32);
            self.backdrop_blur_ubuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strata_2d_backdrop_blur_ubuf"),
                size: stride * (next as u64),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.backdrop_blur_ubuf_slots = next;
            targets_invalidated = true;
        }
        if kawase_slots_needed > self.backdrop_kawase_ubuf_slots {
            let next = kawase_slots_needed.next_power_of_two().max(16);
            self.backdrop_kawase_ubuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strata_2d_backdrop_kawase_ubuf"),
                size: stride * (next as u64),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.backdrop_kawase_ubuf_slots = next;
            targets_invalidated = true;
        }
        if comp_slots_needed > self.backdrop_composite_ubuf_slots {
            let next = comp_slots_needed.next_power_of_two().max(32);
            self.backdrop_composite_ubuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strata_2d_backdrop_composite_ubuf"),
                size: stride * (next as u64),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.backdrop_composite_ubuf_slots = next;
            targets_invalidated = true;
        }

        if targets_invalidated {
            self.backdrop_targets = None;
            self.shared_backdrop_targets = None;
            self.shared_backdrop_cache_key = None;
        }
    }

    /// Pre-sizes backdrop uniform arenas for all `BackdropFilter` items in `frame`.
    pub fn prepare_backdrop_frame_for_items(&mut self, frame: &Hardware2DFrame) {
        let bf_count = frame
            .items
            .iter()
            .filter(|it| matches!(it, HardwareRenderItem::BackdropFilter { .. }))
            .count() as u32;
        if bf_count == 0 {
            self.backdrop_blur_slot_cursor = 0;
            self.backdrop_kawase_slot_cursor = 0;
            self.backdrop_composite_slot_cursor = 0;
            return;
        }
        let blur_slots = bf_count.saturating_mul(2).max(4);
        let kawase_slots = 16u32.max(bf_count.saturating_mul(4));
        let comp_slots = bf_count.max(4);
        self.begin_backdrop_frame(blur_slots, kawase_slots, comp_slots);
    }

    pub(super) fn alloc_blur_uniform_offset(&mut self, data: &BackdropBlurUniformData) -> u32 {
        let slot = self.backdrop_blur_slot_cursor;
        debug_assert!(slot < self.backdrop_blur_ubuf_slots);
        self.backdrop_blur_slot_cursor = slot.saturating_add(1);
        let off = slot * self.backdrop_uniform_stride;
        self.queue
            .write_buffer(&self.backdrop_blur_ubuf, off as u64, data.as_bytes());
        off
    }

    pub(super) fn alloc_kawase_uniform_offset(&mut self, data: &KawaseBlurUniformData) -> u32 {
        let slot = self.backdrop_kawase_slot_cursor;
        debug_assert!(slot < self.backdrop_kawase_ubuf_slots);
        self.backdrop_kawase_slot_cursor = slot.saturating_add(1);
        let off = slot * self.backdrop_uniform_stride;
        self.queue
            .write_buffer(&self.backdrop_kawase_ubuf, off as u64, data.as_bytes());
        off
    }

    pub(super) fn alloc_composite_uniform_offset(&mut self, data: &BackdropCompositeUniformData) -> u32 {
        let slot = self.backdrop_composite_slot_cursor;
        debug_assert!(slot < self.backdrop_composite_ubuf_slots);
        self.backdrop_composite_slot_cursor = slot.saturating_add(1);
        let off = slot * self.backdrop_uniform_stride;
        self.queue
            .write_buffer(&self.backdrop_composite_ubuf, off as u64, data.as_bytes());
        off
    }

    pub(super) fn parse_backdrop_filter_params(
        filter: &strata_style::effects::BackdropFilter,
        avg_scale: f32,
    ) -> (f32, f32, f32, f32, f32, f32, f32, f32, f32) {
        let mut blur_radius_px = 0.0f32;
        let mut saturate = 1.0f32;
        let mut brightness = 1.0f32;
        let mut contrast = 1.0f32;
        let mut grayscale = 0.0f32;
        let mut invert = 0.0f32;
        let mut sepia = 0.0f32;
        let mut hue_rotate_deg = 0.0f32;
        let mut opacity = 1.0f32;

        for op in &filter.operations {
            match *op {
                strata_style::effects::FilterOp::Blur(r) if r.is_finite() && r > 0.0 => {
                    blur_radius_px += r * avg_scale;
                }
                strata_style::effects::FilterOp::Saturate(v) if v.is_finite() => {
                    saturate *= v.max(0.0);
                }
                strata_style::effects::FilterOp::Brightness(v) if v.is_finite() => {
                    brightness *= v.max(0.0);
                }
                strata_style::effects::FilterOp::Contrast(v) if v.is_finite() => {
                    contrast *= v.max(0.0);
                }
                strata_style::effects::FilterOp::Grayscale(v) if v.is_finite() => {
                    grayscale = (grayscale + v.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                }
                strata_style::effects::FilterOp::Invert(v) if v.is_finite() => {
                    invert = (invert + v.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                }
                strata_style::effects::FilterOp::Sepia(v) if v.is_finite() => {
                    sepia = (sepia + v.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                }
                strata_style::effects::FilterOp::HueRotate(v) if v.is_finite() => {
                    hue_rotate_deg += v;
                }
                strata_style::effects::FilterOp::Opacity(v) if v.is_finite() => {
                    opacity *= v.clamp(0.0, 1.0);
                }
                _ => {}
            }
        }
        (
            blur_radius_px,
            saturate,
            brightness,
            contrast,
            grayscale,
            invert,
            sepia,
            hue_rotate_deg,
            opacity,
        )
    }
}
