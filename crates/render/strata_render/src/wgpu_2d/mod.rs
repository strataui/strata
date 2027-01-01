//! Hardware `wgpu` 2D, Stencil Clip, Analytical Vector Path, and Slug Text Presenter Pipelines.
//!
//! Executes [`crate::gpu_pipeline::Hardware2DFrame`] batches compiled by
//! [`crate::gpu_pipeline::UnifiedGpuCollector`] directly on real `wgpu` hardware surfaces and
//! offscreen render targets, wiring [`crate::gpu_pipeline::WGSL_ANALYTICAL_QUAD_SHADER`],
//! [`crate::gpu_pipeline::WGSL_STENCIL_CLIP_SHADER`],
//! [`strata_gpu_path::WGSL_ANALYTICAL_PATH_RASTER_SHADER`], and
//! [`strata_gpu_path::font_shader::WGSL_SLUG_FONT_SHADER`].

mod backdrop_hash;
mod backdrop_passes;
mod backdrop_targets;
mod init;
mod layouts;
mod passes;
mod present;
mod state;
mod stencil;
mod types;

pub(super) const MAX_STENCIL_LAYERS: usize = 8;

pub(super) const WGSL_DUAL_KAWASE_DOWNSAMPLE_SHADER: &str =
    include_str!("shaders/dual_kawase_downsample.wgsl");
pub(super) const WGSL_DUAL_KAWASE_UPSAMPLE_SHADER: &str =
    include_str!("shaders/dual_kawase_upsample.wgsl");
pub(super) const WGSL_BACKDROP_BLUR_SHADER: &str = include_str!("shaders/backdrop_blur.wgsl");
pub(super) const WGSL_BACKDROP_COMPOSITE_SHADER: &str =
    include_str!("shaders/backdrop_composite.wgsl");
pub(super) const WGSL_BACKDROP_BLIT_SHADER: &str = include_str!("shaders/backdrop_blit.wgsl");
pub(super) const WGSL_IMAGE_QUAD_SHADER: &str = include_str!("shaders/image_quad.wgsl");

pub use stencil::GpuStencilClipPipeline;
pub use types::Wgpu2DRenderer;

#[cfg(test)]
#[path = "tests.rs"]
mod backdrop_prefix_hash_tests;
