use super::batch::GpuBatch;
use super::path_batch::GpuPathBatch;
use super::quad::GpuUniforms;
use super::slug_text::GpuSlugTextPipeline;
use crate::compositor::{DisplayList, DrawCommand};
use strata_layout::Rect;

/// High-level orchestration pipeline for compiling display lists into GPU instance buffers.
#[derive(Debug, Clone)]
pub struct GpuPresentationPipeline {
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub uniforms: GpuUniforms,
    pub batch: GpuBatch,
    pub text_pipeline: GpuSlugTextPipeline,
    pub total_uploaded_bytes: usize,
    pub compiled_frames: u64,
}

impl GpuPresentationPipeline {
    pub fn new(viewport_width: f32, viewport_height: f32) -> Self {
        Self {
            viewport_width,
            viewport_height,
            uniforms: GpuUniforms::new(viewport_width, viewport_height),
            batch: GpuBatch::new(),
            text_pipeline: GpuSlugTextPipeline::new(),
            total_uploaded_bytes: 0,
            compiled_frames: 0,
        }
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        self.viewport_width = width;
        self.viewport_height = height;
        self.uniforms = GpuUniforms::new(width, height);
    }

    /// Compiles a frame from a DisplayList and optional damage rectangle into internal buffers.
    /// Returns the total number of primitives (quads + text glyphs) emitted.
    pub fn compile_frame(&mut self, list: &DisplayList, damage: Option<Rect>) -> usize {
        self.batch = GpuBatch::from_display_list_damaged(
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

        let byte_count = self.batch.as_bytes().len()
            + self.uniforms.as_bytes().len()
            + self.text_pipeline.instance_bytes().len()
            + self.text_pipeline.curve_bytes().len();
        self.total_uploaded_bytes += byte_count;
        self.compiled_frames += 1;

        self.batch.len() + glyph_count
    }

    #[inline]
    pub fn instance_bytes(&self) -> &[u8] {
        self.batch.as_bytes()
    }

    #[inline]
    pub fn uniform_bytes(&self) -> &[u8] {
        self.uniforms.as_bytes()
    }
}

/// High-level orchestration pipeline for compiling vector paths into GPU compute/render buffers.
#[derive(Debug, Clone)]
pub struct GpuPathPipeline {
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub uniforms: strata_gpu_path::GpuPathUniforms,
    pub batch: GpuPathBatch,
    pub total_uploaded_bytes: usize,
    pub compiled_frames: u64,
}

impl GpuPathPipeline {
    pub fn new(viewport_width: f32, viewport_height: f32) -> Self {
        Self {
            viewport_width,
            viewport_height,
            uniforms: strata_gpu_path::GpuPathUniforms::new(
                viewport_width,
                viewport_height,
                0.25,
                0,
            ),
            batch: GpuPathBatch::new(),
            total_uploaded_bytes: 0,
            compiled_frames: 0,
        }
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        self.viewport_width = width;
        self.viewport_height = height;
        self.uniforms =
            strata_gpu_path::GpuPathUniforms::new(width, height, 0.25, self.batch.len() as u32);
    }

    /// Compiles a frame from a DisplayList and optional damage rectangle into the internal path batch buffer.
    pub fn compile_frame(&mut self, list: &DisplayList, damage: Option<Rect>) -> usize {
        // Most frames contain no vector paths; avoid walking clips and
        // rebuilding an empty batch when nothing needs compiling.
        let has_paths = list.commands().iter().any(|cmd| {
            matches!(
                cmd,
                DrawCommand::DrawGpuPath { .. }
                    | DrawCommand::DrawSvgPath { .. }
                    | DrawCommand::DrawCanvas2D { .. }
            )
        });
        if !has_paths {
            if !self.batch.is_empty() {
                self.batch.clear();
                self.uniforms.curve_count = 0;
            }
            return 0;
        }
        self.batch = GpuPathBatch::from_display_list_damaged(
            list,
            damage,
            self.viewport_width,
            self.viewport_height,
        );

        self.uniforms.curve_count = self.batch.len() as u32;
        let byte_count = self.batch.as_bytes().len() + self.uniforms.as_bytes().len();
        self.total_uploaded_bytes += byte_count;
        self.compiled_frames += 1;

        self.batch.len()
    }

    #[inline]
    pub fn segment_bytes(&self) -> &[u8] {
        self.batch.as_bytes()
    }

    #[inline]
    pub fn uniform_bytes(&self) -> &[u8] {
        self.uniforms.as_bytes()
    }
}
