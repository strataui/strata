use super::batch::GpuBatch;
use super::clip::{GpuClipMask, GpuClipSpan};
use super::frame_builder::HardwareFrameBuilder;
use super::gradient::GpuGradientBatch;
use super::path_batch::GpuPathBatch;
use super::slug_text::GpuSlugTextPipeline;
use crate::compositor::DisplayList;
use strata_layout::Rect;
use strata_style::types::BorderRadius;

/// Statistics and primitive breakdown for batched GPU dispatches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GpuBatchSummary {
    pub total_commands: usize,
    pub quad_instances: usize,
    pub slug_glyphs: usize,
    pub path_segments: usize,
    pub total_draw_calls: usize,
}

/// Instanced UI Draw Call Batch Collector for complex layouts (Goal 07).
///
/// Batches heterogeneous display lists with 10,000+ commands into <= 5 GPU draw calls.
#[derive(Debug, Clone)]
pub struct GpuBatchCollector {
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub quad_batch: GpuBatch,
    pub text_pipeline: GpuSlugTextPipeline,
    pub path_batch: GpuPathBatch,
    pub summary: GpuBatchSummary,
}

impl GpuBatchCollector {
    pub fn new(viewport_width: f32, viewport_height: f32) -> Self {
        Self {
            viewport_width,
            viewport_height,
            quad_batch: GpuBatch::new(),
            text_pipeline: GpuSlugTextPipeline::new(),
            path_batch: GpuPathBatch::new(),
            summary: GpuBatchSummary::default(),
        }
    }

    fn count_span_draw_calls(
        total_items: usize,
        spans: &[GpuClipSpan],
        masks: &[GpuClipMask],
    ) -> usize {
        if total_items == 0 {
            return 0;
        }
        if spans.is_empty() || masks.is_empty() {
            return 1;
        }
        let mut calls = 0usize;
        for span in spans {
            if span.end <= span.start {
                continue;
            }
            if let Some(mask_id) = span.clip_mask {
                if let Some(mask) = masks.get(mask_id) {
                    calls += mask
                        .stencil_layers
                        .iter()
                        .filter(|layer| !layer.is_empty())
                        .count();
                }
            }
            calls += 1;
        }
        calls.max(1)
    }

    /// Collects and batches all compatible primitives from a DisplayList.
    pub fn collect(&mut self, list: &DisplayList, damage: Option<Rect>) -> GpuBatchSummary {
        self.quad_batch = GpuBatch::from_display_list_damaged(
            list,
            damage,
            self.viewport_width,
            self.viewport_height,
        );

        let glyph_count = self.text_pipeline.compile_display_list(
            list,
            self.viewport_width,
            self.viewport_height,
            damage,
        );

        self.path_batch = GpuPathBatch::from_display_list_damaged(
            list,
            damage,
            self.viewport_width,
            self.viewport_height,
        );

        let mut draw_calls = 0;
        draw_calls += Self::count_span_draw_calls(
            self.quad_batch.len(),
            &self.quad_batch.clip_spans,
            &self.quad_batch.clip_masks,
        );
        if glyph_count > 0 {
            draw_calls += 1;
        }
        draw_calls += Self::count_span_draw_calls(
            self.path_batch.len(),
            &self.path_batch.clip_spans,
            &self.path_batch.clip_masks,
        );

        self.summary = GpuBatchSummary {
            total_commands: list.len(),
            quad_instances: self.quad_batch.len(),
            slug_glyphs: glyph_count,
            path_segments: self.path_batch.len(),
            total_draw_calls: draw_calls,
        };

        self.summary
    }

    fn dispatch_masked_spans(
        encoder: &mut crate::gpu_context::GpuCommandEncoder,
        total_items: usize,
        spans: &[GpuClipSpan],
        masks: &[GpuClipMask],
    ) {
        if total_items == 0 {
            return;
        }
        if spans.is_empty() || masks.is_empty() {
            encoder.draw_instanced(6, total_items);
            return;
        }
        for span in spans {
            let count = span.end.saturating_sub(span.start);
            if count == 0 {
                continue;
            }
            if let Some(mask_id) = span.clip_mask {
                if let Some(mask) = masks.get(mask_id) {
                    for layer in &mask.stencil_layers {
                        if !layer.is_empty() {
                            encoder.draw_instanced(layer.len(), 1);
                        }
                    }
                }
            }
            encoder.draw_instanced(6, count);
        }
    }

    /// Dispatches all collected batches onto the GPU device in unified passes.
    pub fn dispatch(
        &self,
        device: &mut crate::gpu_context::GpuDevice,
        damage: Option<Rect>,
    ) -> Result<GpuBatchSummary, crate::swapchain::PresentError> {
        let mut encoder = device.create_command_encoder();
        let pass = crate::gpu_context::GpuRenderPassDescriptor {
            color_texture_id: device.swapchain_texture.id,
            depth_texture_id: Some(device.depth_texture.id),
            clear_color: Some([0.0, 0.0, 0.0, 1.0]),
            clear_depth: Some(1.0),
            scissor_rect: damage,
        };
        encoder.begin_render_pass(pass);

        Self::dispatch_masked_spans(
            &mut encoder,
            self.quad_batch.len(),
            &self.quad_batch.clip_spans,
            &self.quad_batch.clip_masks,
        );
        if self.summary.slug_glyphs > 0 {
            encoder.draw_instanced(6, self.summary.slug_glyphs);
        }
        Self::dispatch_masked_spans(
            &mut encoder,
            self.path_batch.len(),
            &self.path_batch.clip_spans,
            &self.path_batch.clip_masks,
        );

        encoder.end_render_pass();
        device.submit(encoder);

        Ok(self.summary)
    }

    /// Updates viewport dimensions for subsequent batch compilations.
    pub fn resize(&mut self, viewport_width: f32, viewport_height: f32) {
        self.viewport_width = viewport_width;
        self.viewport_height = viewport_height;
    }

    /// Compiles a `DisplayList` into coalesced painter's-order hardware GPU batches
    /// (`GpuBatch`, `GpuPathBatch`, `GpuSlugTextPipeline`, `GpuClipMask`s, and `DrawViewport3D` split points),
    /// eliminating duplicate `FillRect`/`StrokeRect` emission and triangulating/stencil-filling closed vector shapes.
    pub fn collect_hardware_frame(
        &mut self,
        list: &DisplayList,
        damage: Option<Rect>,
    ) -> Hardware2DFrame {
        self.quad_batch.clear();
        self.path_batch.clear();
        self.text_pipeline.clear();

        let glyph_cache = std::mem::take(&mut self.text_pipeline.glyph_cache);
        let text = GpuSlugTextPipeline {
            glyph_cache,
            buffer: strata_gpu_path::SlugGlyphBuffer::new(),
            total_glyphs: 0,
            total_curves: 0,
        };
        static NEXT_HARDWARE_FRAME_ID: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(1);
        let frame_id = NEXT_HARDWARE_FRAME_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut frame = Hardware2DFrame {
            frame_id,
            quads: GpuBatch::with_capacity(list.len()),
            gradients: GpuGradientBatch::default(),
            images: Vec::new(),
            paths: GpuPathBatch::new(),
            text,
            items: Vec::with_capacity(list.len().min(64)),
            clip_masks: Vec::new(),
            summary: GpuBatchSummary::default(),
        };

        let viewport_rect = Rect::new(0.0, 0.0, self.viewport_width, self.viewport_height);
        let default_clip = damage.unwrap_or(viewport_rect);
        let mut builder = HardwareFrameBuilder {
            frame: &mut frame,
            viewport_rect,
            default_clip,
            clip_stack: Vec::new(),
            poly_clip_stack: Vec::new(),
            poly_mask_id: None,
            transform_stack: Vec::new(),
            opacity_stack: Vec::new(),
            cur_alpha: 1.0,
        };
        builder.compile_list(list);

        frame.text.total_curves = frame.text.buffer.curves.len();
        let draw_calls = frame.count_draw_calls();
        frame.summary = GpuBatchSummary {
            total_commands: list.len(),
            quad_instances: frame.quads.len(),
            slug_glyphs: frame.text.total_glyphs,
            path_segments: frame.paths.len(),
            total_draw_calls: draw_calls,
        };

        // Move the standard ASCII glyph cache back without cloning the entire map per frame.
        self.text_pipeline.glyph_cache = std::mem::take(&mut frame.text.glyph_cache);
        self.summary = frame.summary;
        frame
    }
}

/// Alias matching hardware swapchain batch collection across `strata_render` and `strata_platform`.
pub type UnifiedGpuCollector = GpuBatchCollector;

/// GPU primitive kind for a coalesced hardware draw call inside [`Hardware2DFrame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareDrawOpKind {
    Quads,
    Gradients,
    Images,
    Paths,
    Text,
}

/// CPU-side description of a textured image quad collected from `DrawCommand::DrawImage`.
#[derive(Debug, Clone)]
pub struct GpuImageDraw {
    pub dest_rect: Rect,
    pub clip_rect: Rect,
    pub alpha: f32,
    pub image: strata_layout::ImageResource,
}

/// Contiguous range `[start..end)` of batched GPU instances/segments sharing clip mask and scissor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HardwareDrawOp {
    pub kind: HardwareDrawOpKind,
    pub start: usize,
    pub end: usize,
    pub clip_mask: Option<usize>,
    pub scissor_rect: Option<Rect>,
}

/// Ordered hardware render step preserving exact Z-order across 2D GPU batches and 3D viewports.
#[derive(Debug, Clone)]
pub enum HardwareRenderItem {
    Batch(HardwareDrawOp),
    Viewport3D {
        bounds: Rect,
        scene: std::sync::Arc<crate::scene3d::Scene3D>,
    },
    GpuSurface {
        bounds: Rect,
        callback: crate::custom_shader::GpuSurfaceCallback,
    },
    BackdropFilter {
        bounds: Rect,
        radius: BorderRadius,
        filter: strata_style::effects::BackdropFilter,
        clip_rect: Rect,
    },
}

/// Complete compiled hardware 2D/3D frame ready for live `wgpu` swapchain or offscreen execution.
#[derive(Debug, Clone, Default)]
pub struct Hardware2DFrame {
    /// Monotonic identifier assigned by [`UnifiedGpuCollector::collect_hardware_frame`] (`0` for
    /// manually constructed frames). Used by [`crate::wgpu_2d::Wgpu2DRenderer::prepare_frame`] to
    /// skip redundant VRAM uploads when replaying a cached frame on 3D-only ticks.
    pub frame_id: u64,
    pub quads: GpuBatch,
    pub gradients: GpuGradientBatch,
    pub images: Vec<GpuImageDraw>,
    pub paths: GpuPathBatch,
    pub text: GpuSlugTextPipeline,
    pub items: Vec<HardwareRenderItem>,
    pub clip_masks: Vec<GpuClipMask>,
    pub summary: GpuBatchSummary,
}

impl Hardware2DFrame {
    /// Returns `true` if this frame contains at least one `HardwareRenderItem::BackdropFilter`.
    pub fn has_backdrop_filters(&self) -> bool {
        self.items
            .iter()
            .any(|it| matches!(it, HardwareRenderItem::BackdropFilter { .. }))
    }

    /// Counts hardware draw calls including stencil clip mask passes and batched content spans.
    pub fn count_draw_calls(&self) -> usize {
        let mut calls = 0usize;
        let mut active_mask: Option<usize> = None;
        for item in &self.items {
            match item {
                HardwareRenderItem::Batch(op) => {
                    if let Some(mask_id) = op.clip_mask {
                        if active_mask != Some(mask_id) {
                            if let Some(mask) = self.clip_masks.get(mask_id) {
                                calls +=
                                    mask.stencil_layers.iter().filter(|l| !l.is_empty()).count();
                            }
                            active_mask = Some(mask_id);
                        }
                    }
                    calls += 1;
                }
                HardwareRenderItem::Viewport3D { .. }
                | HardwareRenderItem::GpuSurface { .. }
                | HardwareRenderItem::BackdropFilter { .. } => {
                    calls += 1;
                    active_mask = None;
                }
            }
        }
        calls
    }
}
