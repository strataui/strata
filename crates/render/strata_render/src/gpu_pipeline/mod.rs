//! GPU Quad and Rounded Rectangle Presentation Pipeline.
//!
//! Provides instanced GPU memory representations (`GpuQuadInstance`, `GpuUniforms`, `GpuBatch`)
//! and analytical Signed Distance Field (SDF) WGSL shaders for zero-CPU hardware rendering.

mod batch;
mod clip;
mod collector;
mod frame_builder;
mod frame_builder_canvas;
mod gradient;
mod path_batch;
mod path_geom;
mod presentation;
mod quad;
mod shader_pipeline;
mod slug_text;

/// Embedded WGSL shader for instanced linear & radial gradient quads with analytical SDF
/// rounded-rect anti-aliasing and up to 8 packed RGBA8 color stops.
pub const WGSL_GRADIENT_QUAD_SHADER: &str = include_str!("shaders/gradient_quad.wgsl");

/// Embedded WGSL shader for instanced quad rendering with analytical SDF anti-aliased corners and borders.
pub const WGSL_ANALYTICAL_QUAD_SHADER: &str = include_str!("shaders/analytical_quad.wgsl");

/// Embedded WGSL shader for non-rectangular polygonal clip stencil masks.
pub const WGSL_STENCIL_CLIP_SHADER: &str = include_str!("shaders/stencil_clip.wgsl");

pub use batch::GpuBatch;
pub use clip::{
    rect_relation_to_clip_polys, ClipContainment, GpuClipMask, GpuClipSpan, GpuClipVertex,
};
pub use collector::{
    GpuBatchCollector, GpuBatchSummary, GpuImageDraw, Hardware2DFrame, HardwareDrawOp,
    HardwareDrawOpKind, HardwareRenderItem, UnifiedGpuCollector,
};
pub use gradient::{GpuGradientBatch, GpuGradientInstance};
pub use path_batch::GpuPathBatch;
pub use presentation::{GpuPathPipeline, GpuPresentationPipeline};
pub use quad::{GpuQuadInstance, GpuUniforms, GpuVertex, QUAD_VERTICES, SIGNED_QUAD_VERTICES};
pub use shader_pipeline::{
    GpuCompareFunction, GpuDepthStencilState, GpuPrimitiveTopology, GpuRenderPipeline,
    GpuShaderCompiler, GpuShaderModule, GpuVertexAttribute, GpuVertexBufferLayout, GpuVertexFormat,
    GpuVertexStepMode,
};
pub use slug_text::GpuSlugTextPipeline;

#[cfg(feature = "wgpu-backend")]
pub use crate::wgpu_2d::{GpuStencilClipPipeline, Wgpu2DRenderer};

#[cfg(test)]
mod tests;
