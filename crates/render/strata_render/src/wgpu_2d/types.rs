use super::stencil::{GpuStencilClipPipeline, Offscreen2DTarget, StencilDepthTarget};
use super::MAX_STENCIL_LAYERS;
use std::ops::Range;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct BackdropBlurUniformData {
    pub(super) texel_dir: [f32; 2],
    pub(super) sigma: f32,
    pub(super) taps: f32,
    pub(super) uv_min: [f32; 2],
    pub(super) uv_max: [f32; 2],
}

impl BackdropBlurUniformData {
    pub(super) fn as_bytes(&self) -> &[u8] {
        // SAFETY: POD repr(C) struct of 8 f32 fields (32 bytes), zero padding.
        unsafe {
            std::slice::from_raw_parts(
                (self as *const Self) as *const u8,
                std::mem::size_of::<Self>(),
            )
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct BackdropCompositeUniformData {
    pub(super) viewport_px: [f32; 2],
    pub(super) _pad0: [f32; 2],
    pub(super) rect_xywh: [f32; 4],
    pub(super) radii: [f32; 4],
    pub(super) color_params0: [f32; 4],
    pub(super) color_params1: [f32; 4],
}

impl BackdropCompositeUniformData {
    pub(super) fn as_bytes(&self) -> &[u8] {
        // SAFETY: POD repr(C) struct of 20 f32 fields (80 bytes), zero padding.
        unsafe {
            std::slice::from_raw_parts(
                (self as *const Self) as *const u8,
                std::mem::size_of::<Self>(),
            )
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct KawaseBlurUniformData {
    pub(super) halfpixel: [f32; 2],
    pub(super) offset: f32,
    pub(super) _pad: f32,
}

impl KawaseBlurUniformData {
    pub(super) fn as_bytes(&self) -> &[u8] {
        // SAFETY: POD repr(C) struct of 4 f32 fields (16 bytes), zero padding.
        unsafe {
            std::slice::from_raw_parts(
                (self as *const Self) as *const u8,
                std::mem::size_of::<Self>(),
            )
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct GpuImageInstance {
    pub(super) rect: [f32; 4],
    pub(super) clip_rect: [f32; 4],
    pub(super) params: [f32; 4],
}

impl GpuImageInstance {
    pub(super) const BYTE_SIZE: usize = std::mem::size_of::<Self>();

    pub(super) fn slice_to_bytes(items: &[Self]) -> &[u8] {
        // SAFETY: POD repr(C) struct of 12 f32 fields (48 bytes), zero padding.
        unsafe {
            std::slice::from_raw_parts(items.as_ptr() as *const u8, std::mem::size_of_val(items))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct GpuImageCacheKey {
    pub(super) ptr: usize,
    pub(super) byte_len: usize,
    pub(super) width: u32,
    pub(super) height: u32,
}

pub(super) struct CachedGpuImageTexture {
    pub(super) weak_data: std::sync::Weak<Vec<u8>>,
    pub(super) _texture: wgpu::Texture,
    pub(super) _view: wgpu::TextureView,
    pub(super) bind_group: wgpu::BindGroup,
    pub(super) byte_size: u64,
    pub(super) last_used_tick: u64,
}

pub(super) struct BackdropGpuTargets {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) format: wgpu::TextureFormat,
    pub(super) src_tex: wgpu::Texture,
    pub(super) _src_view: wgpu::TextureView,
    pub(super) _ping_tex: wgpu::Texture,
    pub(super) ping_view: wgpu::TextureView,
    pub(super) _pong_tex: wgpu::Texture,
    pub(super) pong_view: wgpu::TextureView,
    pub(super) src_blur_bg: wgpu::BindGroup,
    pub(super) ping_blur_bg: wgpu::BindGroup,
    pub(super) pong_comp_bg: wgpu::BindGroup,
    pub(super) src_comp_bg: wgpu::BindGroup,
}

pub(super) struct SharedBackdropBlurTargets {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) half_w: u32,
    pub(super) half_h: u32,
    pub(super) quarter_w: u32,
    pub(super) quarter_h: u32,
    pub(super) eighth_w: u32,
    pub(super) eighth_h: u32,
    pub(super) format: wgpu::TextureFormat,
    pub(super) src_tex: wgpu::Texture,
    pub(super) _src_view: wgpu::TextureView,
    pub(super) _half_tex: wgpu::Texture,
    pub(super) half_view: wgpu::TextureView,
    pub(super) _quarter_a_tex: wgpu::Texture,
    pub(super) quarter_a_view: wgpu::TextureView,
    pub(super) _eighth_tex: wgpu::Texture,
    pub(super) eighth_view: wgpu::TextureView,
    pub(super) _quarter_blur_tex: wgpu::Texture,
    pub(super) quarter_blur_view: wgpu::TextureView,
    pub(super) src_down_bg: wgpu::BindGroup,
    pub(super) half_down_bg: wgpu::BindGroup,
    pub(super) quarter_down_bg: wgpu::BindGroup,
    pub(super) eighth_up_bg: wgpu::BindGroup,
    pub(super) quarter_up_bg: wgpu::BindGroup,
    pub(super) shared_comp_bg: wgpu::BindGroup,
    pub(super) src_comp_bg: wgpu::BindGroup,
}

/// Consumes [`Hardware2DFrame`] batches compiled by [`crate::gpu_pipeline::UnifiedGpuCollector`]
/// and renders analytical quads, dashed strokes, vector path caps/joins, Slug glyphs,
/// non-rectangular stencil clip masks, and GPU backdrop-filter blur/vibrancy passes
/// directly into swapchain or offscreen `wgpu::TextureView`s.
pub struct Wgpu2DRenderer {
    pub(super) device: Arc<wgpu::Device>,
    pub(super) queue: Arc<wgpu::Queue>,
    pub(super) color_format: wgpu::TextureFormat,

    pub(super) stencil_clip_pipeline: GpuStencilClipPipeline,

    pub(super) quad_shader: wgpu::ShaderModule,
    pub(super) quad_pipeline: wgpu::RenderPipeline,
    pub(super) quad_stenciled: [Option<wgpu::RenderPipeline>; MAX_STENCIL_LAYERS],

    pub(super) gradient_shader: wgpu::ShaderModule,
    pub(super) gradient_pipeline: wgpu::RenderPipeline,
    pub(super) gradient_stenciled: [Option<wgpu::RenderPipeline>; MAX_STENCIL_LAYERS],

    pub(super) image_shader: wgpu::ShaderModule,
    pub(super) image_pl: wgpu::PipelineLayout,
    pub(super) image_pipeline: wgpu::RenderPipeline,
    pub(super) image_stenciled: [Option<wgpu::RenderPipeline>; MAX_STENCIL_LAYERS],

    pub(super) path_shader: wgpu::ShaderModule,
    pub(super) path_pipeline: wgpu::RenderPipeline,
    pub(super) path_stenciled: [Option<wgpu::RenderPipeline>; MAX_STENCIL_LAYERS],

    pub(super) slug_shader: wgpu::ShaderModule,
    pub(super) slug_bgl: wgpu::BindGroupLayout,
    pub(super) slug_pl: wgpu::PipelineLayout,
    pub(super) slug_pipeline: wgpu::RenderPipeline,
    pub(super) slug_stenciled: [Option<wgpu::RenderPipeline>; MAX_STENCIL_LAYERS],
    pub(super) slug_bind_group: wgpu::BindGroup,

    pub(super) uniform_buffer: wgpu::Buffer,
    pub(super) uniform_bind_group: wgpu::BindGroup,

    pub(super) backdrop_sampler: wgpu::Sampler,
    pub(super) backdrop_bgl: wgpu::BindGroupLayout,
    pub(super) backdrop_blur_pipeline: wgpu::RenderPipeline,
    pub(super) backdrop_composite_pipeline: wgpu::RenderPipeline,
    pub(super) backdrop_kawase_down_pipeline: wgpu::RenderPipeline,
    pub(super) backdrop_kawase_up_pipeline: wgpu::RenderPipeline,
    pub(super) backdrop_uniform_stride: u32,
    pub(super) backdrop_blur_ubuf: wgpu::Buffer,
    pub(super) backdrop_blur_ubuf_slots: u32,
    pub(super) backdrop_blur_slot_cursor: u32,
    pub(super) backdrop_kawase_ubuf: wgpu::Buffer,
    pub(super) backdrop_kawase_ubuf_slots: u32,
    pub(super) backdrop_kawase_slot_cursor: u32,
    pub(super) backdrop_composite_ubuf: wgpu::Buffer,
    pub(super) backdrop_composite_ubuf_slots: u32,
    pub(super) backdrop_composite_slot_cursor: u32,
    pub(super) backdrop_blit_bgl: wgpu::BindGroupLayout,
    pub(super) backdrop_blit_pipeline: wgpu::RenderPipeline,
    pub(super) backdrop_targets: Option<BackdropGpuTargets>,
    pub(super) shared_backdrop_targets: Option<SharedBackdropBlurTargets>,
    pub(super) backdrop_blur_mode: crate::blur::BackdropBlurMode,
    pub(super) shared_backdrop_cache_key: Option<u64>,
    pub(super) backdrop_cache_hits: u64,
    pub(super) backdrop_cache_misses: u64,
    pub(super) last_frame_submit_count: u32,

    pub(super) unit_quad_vbuf: wgpu::Buffer,
    pub(super) signed_quad_vbuf: wgpu::Buffer,
    pub(super) quad_ibuf: wgpu::Buffer,
    pub(super) quad_ibuf_cap_bytes: u64,
    pub(super) gradient_ibuf: wgpu::Buffer,
    pub(super) gradient_ibuf_cap_bytes: u64,
    pub(super) image_ibuf: wgpu::Buffer,
    pub(super) image_ibuf_cap_bytes: u64,
    pub(super) image_cache: std::collections::HashMap<GpuImageCacheKey, CachedGpuImageTexture>,
    pub(super) image_cache_tick: u64,
    pub(super) last_image_keys: Vec<Option<GpuImageCacheKey>>,
    pub(super) path_seg_ibuf: wgpu::Buffer,
    pub(super) path_seg_ibuf_cap_bytes: u64,
    pub(super) slug_inst_ibuf: wgpu::Buffer,
    pub(super) slug_inst_ibuf_cap_bytes: u64,
    pub(super) slug_curve_sbuf: wgpu::Buffer,
    pub(super) slug_curve_sbuf_cap_bytes: u64,
    pub(super) stencil_vbuf: wgpu::Buffer,
    pub(super) stencil_vbuf_cap_bytes: u64,

    pub(super) stencil_target: Option<StencilDepthTarget>,
    pub(super) offscreen: Option<Offscreen2DTarget>,
    pub(super) last_stencil_ranges: Vec<Vec<(Range<u64>, u32)>>,
    pub(super) last_prepared_frame_sig: Option<(u64, u32, u32, u32)>,
    pub(super) vram_reuse_hits: u64,
}
