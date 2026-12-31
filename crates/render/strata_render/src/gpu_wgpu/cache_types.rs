use super::*;

pub(super) struct CachedIndexTopology {
    pub(super) buffer: wgpu::Buffer,
    pub(super) index_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuGeoVertex {
    pub(super) pos_u: [f32; 4],
    pub(super) norm_v: [f32; 4],
    pub(super) color: [f32; 4],
}

pub(super) struct CachedDynamicGpuMesh {
    pub(super) revision: u64,
    pub(super) vbuf: wgpu::Buffer,
    pub(super) ibuf: wgpu::Buffer,
    pub(super) index_count: u32,
    pub(super) last_used_seq: u64,
}

pub(super) struct CachedGeoGpuMesh {
    pub(super) revision: u64,
    pub(super) vbuf: wgpu::Buffer,
    pub(super) ibuf: wgpu::Buffer,
    pub(super) index_count: u32,
    pub(super) has_vertex_alpha: bool,
    pub(super) albedo_tex_id: Option<u64>,
    pub(super) last_used_seq: u64,
}

/// Composite 10-slot PBR texture cache key:
/// `[albedo, normal, metallic_roughness, ao, emissive, clearcoat, anisotropy, sheen, transmission, height]`.
pub(super) type GeoMaterialTexKey = [Option<u64>; 10];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct GeoBatchKey {
    pub(super) mesh_id: u64,
    pub(super) tex_key: GeoMaterialTexKey,
    pub(super) double_sided: bool,
    pub(super) wireframe: bool,
    pub(super) cast_shadows: bool,
}

pub(super) struct CachedGeoTexture {
    pub(super) revision: u64,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) has_alpha: bool,
    pub(super) _texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) last_used_seq: u64,
}

pub(super) struct OffscreenTarget {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) format: wgpu::TextureFormat,
    pub(super) color: wgpu::Texture,
    pub(super) color_view: wgpu::TextureView,
    pub(super) readback: wgpu::Buffer,
    pub(super) padded_bytes_per_row: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuLineUniforms {
    pub(super) anchor_rel_eye: [f32; 4],
}

pub(super) struct CachedLineBatch {
    pub(super) revision: u64,
    pub(super) vbuf: wgpu::Buffer,
    pub(super) vertex_count: u32,
    pub(super) last_used_seq: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuCustomShaderVertex {
    pub(super) position: [f32; 3],
    pub(super) normal: [f32; 3],
    pub(super) uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuCustomShaderUniforms {
    pub(super) view_proj_rte: [[f32; 4]; 4],
    pub(super) model_col0: [f32; 4],
    pub(super) model_col1: [f32; 4],
    pub(super) model_col2: [f32; 4],
    pub(super) eye_time: [f32; 4],
    pub(super) sun_dir: [f32; 4],
    pub(super) custom_f32: [[f32; 4]; 16],
}

pub(super) struct CachedCustomShaderMesh {
    pub(super) vbuf: wgpu::Buffer,
    pub(super) ibuf: wgpu::Buffer,
    pub(super) index_count: u32,
    pub(super) last_used_seq: u64,
}

pub(super) struct CachedSceneOverlay3D {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fingerprint: u64,
    pub(super) texture: wgpu::Texture,
    pub(super) bind_group: wgpu::BindGroup,
}

pub(super) struct GpuEnvironmentState {
    pub(super) land_mask_id_rev: Option<(u64, u64)>,
    pub(super) cloud_map_id_rev: Option<(u64, u64)>,
    pub(super) moon_tex_id_rev: Option<(u64, u64)>,
    pub(super) skybox_cube_id_rev: Option<(u64, u64)>,
    pub(super) stars_ptr: usize,
    pub(super) stars_len: usize,
    pub(super) land_mask_view: wgpu::TextureView,
    pub(super) cloud_map_view: wgpu::TextureView,
    pub(super) cloud_noise_view: wgpu::TextureView,
    pub(super) moon_view: wgpu::TextureView,
    pub(super) skybox_cube_view: wgpu::TextureView,
    pub(super) env_sampler: wgpu::Sampler,
    pub(super) cloud_noise_sampler: wgpu::Sampler,
    pub(super) star_buffer: wgpu::Buffer,
    pub(super) star_capacity: usize,
    pub(super) star_count: u32,
}


pub(super) struct CachedParticleTexture {
    pub(super) revision: u64,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) _texture: wgpu::Texture,
    pub(super) bind_group: wgpu::BindGroup,
}

