//! Hardware-accelerated `wgpu` 3D renderer with double-single RTE precision and
//! single-draw-call programmable vertex pulling for planetary/terrain tile pyramids.

use crate::scene3d::{
    AlphaMode3D, Background3D, Camera3D, Geometry3D, Light3D, Material3D, OffscreenRenderOptions,
    OffscreenRgbaImage, RetainedCameraUniforms, RetainedEnvironmentAssets, RetainedGeoInstance,
    RetainedLineBatch, RetainedLineVertex, RetainedMeshAsset, RetainedOceanSurface,
    RetainedParticleBillboard, RetainedParticleLayer, RetainedParticleSprite, RetainedScene3D,
    RetainedStar, RetainedTerrainFrame, RetainedTileMesh, RetainedTileTexture, RteTileVertex,
    Scene3D, ShaderSource, TileKeyId,
};
use bytemuck::{Pod, Zeroable};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
pub use wgpu::TextureFormat;

mod cache_types;
mod fallback;
mod init;
mod offscreen;
mod pipelines;
mod profiler;
mod render_frame;
mod render_pass;
mod renderer;
mod resources;
mod shaders;
mod slab;
mod targets;
mod textures;
mod uniforms;

use self::cache_types::*;
use self::fallback::*;
use self::profiler::*;
use self::render_pass::*;
use self::shaders::*;
use self::slab::*;
use self::textures::*;
use self::uniforms::*;

pub use self::fallback::fallback_frame_from_scene3d;
pub(crate) use self::fallback::transform3d_model_cols;
pub use self::offscreen::OffscreenRenderTexture;
pub use self::profiler::GpuPassTimings;
pub use self::renderer::{
    preferred_wgpu_limits, request_working_adapter_and_device, Wgpu3DRenderer,
};
pub use self::uniforms::build_terrain_grid_indices;

#[inline]
fn gpu_perf_logging_enabled() -> bool {
    static PERF_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PERF_ENABLED.get_or_init(|| std::env::var_os("STRATA_PERF_LOG").is_some())
}

/// Default maximum new tile textures uploaded to the GPU atlas per frame during continuous flight.
pub const DEFAULT_TEXTURE_UPLOAD_BUDGET: usize = 512;
/// Default maximum new tile meshes copied to the GPU storage slab per frame.
pub const DEFAULT_MESH_UPLOAD_BUDGET: usize = 512;
/// Standard terrain imagery tile dimension in the GPU `Texture2DArray` atlas.
pub const ATLAS_TILE_SIZE: u32 = 256;
/// Maximum imagery layers pre-allocated in the GPU `Texture2DArray` atlas.
pub const MAX_ATLAS_LAYERS: u32 = 1024;

/// Splits a 64-bit float into `(hi, lo)` 32-bit floats for GPU double-single emulation.
#[inline]
pub fn split_f64_to_f32(v: f64) -> (f32, f32) {
    let hi = v as f32;
    let lo = (v - hi as f64) as f32;
    (hi, lo)
}

#[cfg(test)]
#[path = "tests.rs"]
mod slab_tests;
