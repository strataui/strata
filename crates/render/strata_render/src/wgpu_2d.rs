//! Hardware `wgpu` 2D, Stencil Clip, Analytical Vector Path, and Slug Text Presenter Pipelines.
//!
//! Executes [`crate::gpu_pipeline::Hardware2DFrame`] batches compiled by
//! [`crate::gpu_pipeline::UnifiedGpuCollector`] directly on real `wgpu` hardware surfaces and
//! offscreen render targets, wiring [`WGSL_ANALYTICAL_QUAD_SHADER`],
//! [`WGSL_STENCIL_CLIP_SHADER`], [`strata_gpu_path::WGSL_ANALYTICAL_PATH_RASTER_SHADER`], and
//! [`strata_gpu_path::font_shader::WGSL_SLUG_FONT_SHADER`].

use crate::gpu_pipeline::{
    GpuClipVertex, GpuGradientInstance, GpuQuadInstance, GpuUniforms, GpuVertex, Hardware2DFrame,
    HardwareDrawOpKind, HardwareRenderItem, QUAD_VERTICES, SIGNED_QUAD_VERTICES,
    WGSL_ANALYTICAL_QUAD_SHADER, WGSL_GRADIENT_QUAD_SHADER, WGSL_STENCIL_CLIP_SHADER,
};
use std::ops::Range;
use std::sync::Arc;
use strata_layout::Rect;

const MAX_STENCIL_LAYERS: usize = 8;

/// Uniform layout shared across `WGSL_ANALYTICAL_QUAD_SHADER`, `WGSL_STENCIL_CLIP_SHADER`,
/// `WGSL_ANALYTICAL_PATH_RASTER_SHADER`, and `WGSL_SLUG_FONT_SHADER` (first vec2 is `viewport_size`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Gpu2DUniformData {
    viewport_size: [f32; 2],
    dpr: f32,
    _pad: f32,
}

impl Gpu2DUniformData {
    #[inline]
    fn as_bytes(&self) -> &[u8] {
        unsafe {
            std::slice::from_raw_parts(
                (self as *const Self) as *const u8,
                std::mem::size_of::<Self>(),
            )
        }
    }
}

/// Hardware `wgpu` polygonal/even-odd stencil clip pipeline built from [`WGSL_STENCIL_CLIP_SHADER`].
///
/// Pre-builds `StencilOperation::Invert` write pipelines across bits `0..8` of the
/// `Depth24PlusStencil8` attachment so nested arbitrary clip layers compose via exact
/// hardware even-odd intersection.
pub struct GpuStencilClipPipeline {
    uniform_bgl: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    color_format: wgpu::TextureFormat,
    invert_bit_pipelines: [wgpu::RenderPipeline; MAX_STENCIL_LAYERS],
}

impl GpuStencilClipPipeline {
    /// Constructs a hardware stencil clip pipeline on `device` matching `color_format`.
    pub fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strata_2d_uniform_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_2d_stencil_clip_pl"),
            bind_group_layouts: &[&uniform_bgl],
            push_constant_ranges: &[],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_stencil_clip_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL_STENCIL_CLIP_SHADER.into()),
        });

        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: GpuClipVertex::BYTE_SIZE as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            }],
        };

        let invert_bit_pipelines = std::array::from_fn(|bit_idx| {
            let bit_mask = 1u32 << bit_idx;
            let invert_face = wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Always,
                fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep,
                pass_op: wgpu::StencilOperation::Invert,
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_2d_stencil_clip_bit_pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: std::slice::from_ref(&vertex_layout),
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::empty(),
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth24PlusStencil8,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::Always,
                    stencil: wgpu::StencilState {
                        front: invert_face,
                        back: invert_face,
                        read_mask: bit_mask,
                        write_mask: bit_mask,
                    },
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        });

        Self {
            uniform_bgl,
            pipeline_layout,
            shader,
            color_format,
            invert_bit_pipelines,
        }
    }

    #[inline]
    pub fn uniform_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.uniform_bgl
    }

    #[inline]
    pub fn uniform_pipeline_layout(&self) -> &wgpu::PipelineLayout {
        &self.pipeline_layout
    }

    #[inline]
    pub fn color_format(&self) -> wgpu::TextureFormat {
        self.color_format
    }

    #[inline]
    pub fn shader(&self) -> &wgpu::ShaderModule {
        &self.shader
    }

    #[inline]
    pub fn layer_pipeline(&self, layer_bit: usize) -> &wgpu::RenderPipeline {
        &self.invert_bit_pipelines[layer_bit.min(MAX_STENCIL_LAYERS - 1)]
    }

    /// Writes all active even-odd stencil layers `(vertex_byte_range, vertex_count)` into the
    /// stencil attachment and returns the packed reference bitmask `(1 << count) - 1`.
    fn record_mask<'pass>(
        &'pass self,
        pass: &mut wgpu::RenderPass<'pass>,
        uniform_bg: &'pass wgpu::BindGroup,
        stencil_vbuf: &'pass wgpu::Buffer,
        layers: &[(Range<u64>, u32)],
    ) -> usize {
        let mut active_layers = 0usize;
        for (byte_range, vert_count) in layers.iter().take(MAX_STENCIL_LAYERS) {
            if *vert_count == 0 {
                continue;
            }
            pass.set_pipeline(&self.invert_bit_pipelines[active_layers]);
            pass.set_bind_group(0, uniform_bg, &[]);
            pass.set_vertex_buffer(0, stencil_vbuf.slice(byte_range.clone()));
            pass.set_stencil_reference(0);
            pass.draw(0..*vert_count, 0..1);
            active_layers += 1;
        }
        active_layers
    }
}

struct StencilDepthTarget {
    width: u32,
    height: u32,
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

struct Offscreen2DTarget {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    color: wgpu::Texture,
    view: wgpu::TextureView,
    blit_bg: wgpu::BindGroup,
    readback: wgpu::Buffer,
    padded_bytes_per_row: u32,
}

const WGSL_DUAL_KAWASE_DOWNSAMPLE_SHADER: &str = r#"
struct KawaseUniforms {
    halfpixel: vec2<f32>,
    offset: f32,
    _pad: f32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: KawaseUniforms;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var src_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VsOut;
    let p = pos[vid];
    out.clip_pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let hp = u.halfpixel * u.offset;
    var sum = textureSampleLevel(src_tex, src_sampler, uv, 0.0) * 4.0;
    sum += textureSampleLevel(src_tex, src_sampler, uv - hp, 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv + hp, 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(hp.x, -hp.y), 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv - vec2<f32>(hp.x, -hp.y), 0.0);
    return sum * 0.125;
}
"#;

const WGSL_DUAL_KAWASE_UPSAMPLE_SHADER: &str = r#"
struct KawaseUniforms {
    halfpixel: vec2<f32>,
    offset: f32,
    _pad: f32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: KawaseUniforms;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var src_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VsOut;
    let p = pos[vid];
    out.clip_pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let hp = u.halfpixel * u.offset;
    var sum = textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(-hp.x * 2.0, 0.0), 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(-hp.x, hp.y), 0.0) * 2.0;
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(0.0, hp.y * 2.0), 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(hp.x, hp.y), 0.0) * 2.0;
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(hp.x * 2.0, 0.0), 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(hp.x, -hp.y), 0.0) * 2.0;
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(0.0, -hp.y * 2.0), 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(-hp.x, -hp.y), 0.0) * 2.0;
    return sum * (1.0 / 12.0);
}
"#;

/// Hardware `wgpu` 2D Batch, Stencil Clip, Vector Path, and Slug Text Renderer.
///
const WGSL_BACKDROP_BLUR_SHADER: &str = r#"
struct BlurUniforms {
    texel_dir: vec2<f32>,
    sigma: f32,
    taps: f32,
    uv_min: vec2<f32>,
    uv_max: vec2<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: BlurUniforms;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var src_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    var out: VsOut;
    out.clip_pos = vec4<f32>(x, -y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, y * 0.5 + 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let n = i32(clamp(u.taps, 1.0, 16.0));
    let inv_two_sigma_sq = 0.5 / max(u.sigma * u.sigma, 0.0001);
    var acc = vec4<f32>(0.0);
    var wsum = 0.0;
    for (var i = -n; i <= n; i = i + 1) {
        let fi = f32(i);
        let w = exp(-(fi * fi) * inv_two_sigma_sq);
        let sample_uv = clamp(in.uv + u.texel_dir * fi, u.uv_min, u.uv_max);
        acc = acc + textureSampleLevel(src_tex, src_sampler, sample_uv, 0.0) * w;
        wsum = wsum + w;
    }
    return acc / max(wsum, 1e-6);
}
"#;

const WGSL_BACKDROP_COMPOSITE_SHADER: &str = r#"
struct CompositeUniforms {
    viewport_px: vec2<f32>,
    _pad0: vec2<f32>,
    rect_xywh: vec4<f32>,
    radii: vec4<f32>,
    color_params0: vec4<f32>, // saturate, brightness, contrast, grayscale
    color_params1: vec4<f32>, // invert, sepia, hue_rotate_rad, opacity
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: CompositeUniforms;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var src_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    var out: VsOut;
    out.clip_pos = vec4<f32>(x, -y, 0.0, 1.0);
    return out;
}

fn sd_rounded_rect_per_corner(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    var r = radii.x;
    if p.x >= 0.0 && p.y < 0.0 {
        r = radii.y;
    } else if p.x >= 0.0 && p.y >= 0.0 {
        r = radii.z;
    } else if p.x < 0.0 && p.y >= 0.0 {
        r = radii.w;
    }
    r = clamp(r, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let half_size = u.rect_xywh.zw * 0.5;
    let center = u.rect_xywh.xy + half_size;
    let p = in.clip_pos.xy - center;
    let d = sd_rounded_rect_per_corner(p, half_size, u.radii);
    let cov = clamp(0.5 - d, 0.0, 1.0);
    if cov <= 0.001 {
        discard;
    }

    let uv = clamp(in.clip_pos.xy / max(u.viewport_px, vec2<f32>(1.0, 1.0)), vec2<f32>(0.0), vec2<f32>(1.0));
    var c = textureSampleLevel(src_tex, src_sampler, uv, 0.0);
    var rgb = c.rgb;

    // 1. saturate()
    let sat = max(u.color_params0.x, 0.0);
    if abs(sat - 1.0) > 0.0001 {
        let lum = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        rgb = clamp(vec3<f32>(lum) + (rgb - vec3<f32>(lum)) * sat, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // 2. brightness()
    let bri = max(u.color_params0.y, 0.0);
    if abs(bri - 1.0) > 0.0001 {
        rgb = clamp(rgb * bri, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // 3. contrast()
    let con = max(u.color_params0.z, 0.0);
    if abs(con - 1.0) > 0.0001 {
        rgb = clamp((rgb - vec3<f32>(0.5)) * con + vec3<f32>(0.5), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // 4. grayscale()
    let gray_amt = clamp(u.color_params0.w, 0.0, 1.0);
    if gray_amt > 0.0001 {
        let lum = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        rgb = mix(rgb, vec3<f32>(lum), gray_amt);
    }

    // 5. invert()
    let inv_amt = clamp(u.color_params1.x, 0.0, 1.0);
    if inv_amt > 0.0001 {
        rgb = mix(rgb, vec3<f32>(1.0) - rgb, inv_amt);
    }

    // 6. sepia()
    let sep_amt = clamp(u.color_params1.y, 0.0, 1.0);
    if sep_amt > 0.0001 {
        let sep = vec3<f32>(
            min(dot(rgb, vec3<f32>(0.393, 0.769, 0.189)), 1.0),
            min(dot(rgb, vec3<f32>(0.349, 0.686, 0.168)), 1.0),
            min(dot(rgb, vec3<f32>(0.272, 0.534, 0.131)), 1.0),
        );
        rgb = mix(rgb, sep, sep_amt);
    }

    // 7. hue-rotate()
    let hue_rad = u.color_params1.z;
    if abs(hue_rad) > 0.0001 {
        let ca = cos(hue_rad);
        let sa = sin(hue_rad);
        let r0 = rgb.r * (0.213 + ca * 0.787 - sa * 0.213)
               + rgb.g * (0.715 - ca * 0.715 - sa * 0.715)
               + rgb.b * (0.072 - ca * 0.072 + sa * 0.928);
        let g0 = rgb.r * (0.213 - ca * 0.213 + sa * 0.143)
               + rgb.g * (0.715 + ca * 0.285 + sa * 0.140)
               + rgb.b * (0.072 - ca * 0.072 - sa * 0.283);
        let b0 = rgb.r * (0.213 - ca * 0.213 - sa * 0.787)
               + rgb.g * (0.715 - ca * 0.715 + sa * 0.715)
               + rgb.b * (0.072 + ca * 0.928 + sa * 0.072);
        rgb = clamp(vec3<f32>(r0, g0, b0), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    let op = clamp(u.color_params1.w, 0.0, 1.0);
    return vec4<f32>(rgb, cov * op);
}
"#;

const WGSL_BACKDROP_BLIT_SHADER: &str = r#"
struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    var out: VsOut;
    out.clip_pos = vec4<f32>(x, -y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, y * 0.5 + 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSampleLevel(src_tex, src_sampler, in.uv, 0.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct BackdropBlurUniformData {
    texel_dir: [f32; 2],
    sigma: f32,
    taps: f32,
    uv_min: [f32; 2],
    uv_max: [f32; 2],
}

impl BackdropBlurUniformData {
    fn as_bytes(&self) -> &[u8] {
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
struct BackdropCompositeUniformData {
    viewport_px: [f32; 2],
    _pad0: [f32; 2],
    rect_xywh: [f32; 4],
    radii: [f32; 4],
    color_params0: [f32; 4],
    color_params1: [f32; 4],
}

impl BackdropCompositeUniformData {
    fn as_bytes(&self) -> &[u8] {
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
struct KawaseBlurUniformData {
    halfpixel: [f32; 2],
    offset: f32,
    _pad: f32,
}

impl KawaseBlurUniformData {
    fn as_bytes(&self) -> &[u8] {
        // SAFETY: POD repr(C) struct of 4 f32 fields (16 bytes), zero padding.
        unsafe {
            std::slice::from_raw_parts(
                (self as *const Self) as *const u8,
                std::mem::size_of::<Self>(),
            )
        }
    }
}

struct BackdropGpuTargets {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    src_tex: wgpu::Texture,
    _src_view: wgpu::TextureView,
    _ping_tex: wgpu::Texture,
    ping_view: wgpu::TextureView,
    _pong_tex: wgpu::Texture,
    pong_view: wgpu::TextureView,
    src_blur_bg: wgpu::BindGroup,
    ping_blur_bg: wgpu::BindGroup,
    pong_comp_bg: wgpu::BindGroup,
    src_comp_bg: wgpu::BindGroup,
}

struct SharedBackdropBlurTargets {
    width: u32,
    height: u32,
    half_w: u32,
    half_h: u32,
    quarter_w: u32,
    quarter_h: u32,
    eighth_w: u32,
    eighth_h: u32,
    format: wgpu::TextureFormat,
    src_tex: wgpu::Texture,
    _src_view: wgpu::TextureView,
    _half_tex: wgpu::Texture,
    half_view: wgpu::TextureView,
    _quarter_a_tex: wgpu::Texture,
    quarter_a_view: wgpu::TextureView,
    _eighth_tex: wgpu::Texture,
    eighth_view: wgpu::TextureView,
    _quarter_blur_tex: wgpu::Texture,
    quarter_blur_view: wgpu::TextureView,
    src_down_bg: wgpu::BindGroup,
    half_down_bg: wgpu::BindGroup,
    quarter_down_bg: wgpu::BindGroup,
    eighth_up_bg: wgpu::BindGroup,
    quarter_up_bg: wgpu::BindGroup,
    shared_comp_bg: wgpu::BindGroup,
    src_comp_bg: wgpu::BindGroup,
}

/// Consumes [`Hardware2DFrame`] batches compiled by [`crate::gpu_pipeline::UnifiedGpuCollector`]
/// and renders analytical quads, dashed strokes, vector path caps/joins, Slug glyphs,
/// non-rectangular stencil clip masks, and GPU backdrop-filter blur/vibrancy passes
/// directly into swapchain or offscreen `wgpu::TextureView`s.
pub struct Wgpu2DRenderer {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    color_format: wgpu::TextureFormat,

    stencil_clip_pipeline: GpuStencilClipPipeline,

    quad_shader: wgpu::ShaderModule,
    quad_pipeline: wgpu::RenderPipeline,
    quad_stenciled: [Option<wgpu::RenderPipeline>; MAX_STENCIL_LAYERS],

    gradient_shader: wgpu::ShaderModule,
    gradient_pipeline: wgpu::RenderPipeline,
    gradient_stenciled: [Option<wgpu::RenderPipeline>; MAX_STENCIL_LAYERS],

    path_shader: wgpu::ShaderModule,
    path_pipeline: wgpu::RenderPipeline,
    path_stenciled: [Option<wgpu::RenderPipeline>; MAX_STENCIL_LAYERS],

    slug_shader: wgpu::ShaderModule,
    slug_bgl: wgpu::BindGroupLayout,
    slug_pl: wgpu::PipelineLayout,
    slug_pipeline: wgpu::RenderPipeline,
    slug_stenciled: [Option<wgpu::RenderPipeline>; MAX_STENCIL_LAYERS],
    slug_bind_group: wgpu::BindGroup,

    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,

    backdrop_sampler: wgpu::Sampler,
    backdrop_bgl: wgpu::BindGroupLayout,
    backdrop_blur_pipeline: wgpu::RenderPipeline,
    backdrop_composite_pipeline: wgpu::RenderPipeline,
    backdrop_kawase_down_pipeline: wgpu::RenderPipeline,
    backdrop_kawase_up_pipeline: wgpu::RenderPipeline,
    backdrop_uniform_stride: u32,
    backdrop_blur_ubuf: wgpu::Buffer,
    backdrop_blur_ubuf_slots: u32,
    backdrop_blur_slot_cursor: u32,
    backdrop_kawase_ubuf: wgpu::Buffer,
    backdrop_kawase_ubuf_slots: u32,
    backdrop_kawase_slot_cursor: u32,
    backdrop_composite_ubuf: wgpu::Buffer,
    backdrop_composite_ubuf_slots: u32,
    backdrop_composite_slot_cursor: u32,
    backdrop_blit_bgl: wgpu::BindGroupLayout,
    backdrop_blit_pipeline: wgpu::RenderPipeline,
    backdrop_targets: Option<BackdropGpuTargets>,
    shared_backdrop_targets: Option<SharedBackdropBlurTargets>,
    backdrop_blur_mode: crate::blur::BackdropBlurMode,
    shared_backdrop_cache_key: Option<u64>,
    backdrop_cache_hits: u64,
    backdrop_cache_misses: u64,
    last_frame_submit_count: u32,

    unit_quad_vbuf: wgpu::Buffer,
    signed_quad_vbuf: wgpu::Buffer,
    quad_ibuf: wgpu::Buffer,
    quad_ibuf_cap_bytes: u64,
    gradient_ibuf: wgpu::Buffer,
    gradient_ibuf_cap_bytes: u64,
    path_seg_ibuf: wgpu::Buffer,
    path_seg_ibuf_cap_bytes: u64,
    slug_inst_ibuf: wgpu::Buffer,
    slug_inst_ibuf_cap_bytes: u64,
    slug_curve_sbuf: wgpu::Buffer,
    slug_curve_sbuf_cap_bytes: u64,
    stencil_vbuf: wgpu::Buffer,
    stencil_vbuf_cap_bytes: u64,

    stencil_target: Option<StencilDepthTarget>,
    offscreen: Option<Offscreen2DTarget>,
    last_stencil_ranges: Vec<Vec<(Range<u64>, u32)>>,
    last_prepared_frame_sig: Option<(u64, u32, u32, u32)>,
    vram_reuse_hits: u64,
}

#[inline]
fn create_growable_buffer(
    device: &wgpu::Device,
    label: &str,
    byte_size: u64,
    usage: wgpu::BufferUsages,
) -> (wgpu::Buffer, u64) {
    let cap = byte_size.max(64).next_power_of_two();
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: cap,
        usage,
        mapped_at_creation: false,
    });
    (buf, cap)
}

#[inline]
fn upload_growable(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    usage: wgpu::BufferUsages,
    buf: &mut wgpu::Buffer,
    cap_bytes: &mut u64,
    bytes: &[u8],
) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let needed = bytes.len() as u64;
    let mut reallocated = false;
    if needed > *cap_bytes {
        let (next_buf, next_cap) = create_growable_buffer(device, label, needed, usage);
        *buf = next_buf;
        *cap_bytes = next_cap;
        reallocated = true;
    }
    queue.write_buffer(buf, 0, bytes);
    reallocated
}

#[inline]
fn quad_vertex_bytes(verts: &[GpuVertex; 6]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(verts.as_ptr() as *const u8, std::mem::size_of_val(verts)) }
}

#[inline]
fn make_unit_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<GpuVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 0,
        }],
    }
}

#[inline]
fn make_gradient_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 9] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 0,
            shader_location: 1,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 16,
            shader_location: 2,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 32,
            shader_location: 3,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 48,
            shader_location: 4,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 64,
            shader_location: 5,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 80,
            shader_location: 6,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 96,
            shader_location: 7,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Uint32x4,
            offset: 112,
            shader_location: 8,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Uint32x4,
            offset: 128,
            shader_location: 9,
        },
    ];
    wgpu::VertexBufferLayout {
        array_stride: GpuGradientInstance::BYTE_SIZE as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

#[inline]
fn make_quad_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 6] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 0,
            shader_location: 1,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 16,
            shader_location: 2,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 32,
            shader_location: 3,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 48,
            shader_location: 4,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 64,
            shader_location: 5,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 80,
            shader_location: 6,
        },
    ];
    wgpu::VertexBufferLayout {
        array_stride: GpuQuadInstance::BYTE_SIZE as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

#[inline]
fn make_path_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 7] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 1,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 8,
            shader_location: 2,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 16,
            shader_location: 3,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32,
            offset: 24,
            shader_location: 4,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Uint32,
            offset: 28,
            shader_location: 5,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 32,
            shader_location: 6,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32,
            offset: 48,
            shader_location: 7,
        },
    ];
    wgpu::VertexBufferLayout {
        array_stride: strata_gpu_path::GpuPathSegment::BYTE_SIZE as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

#[inline]
fn make_slug_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 5] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 0,
            shader_location: 1,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 16,
            shader_location: 2,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Uint32x2,
            offset: 32,
            shader_location: 3,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 40,
            shader_location: 4,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 56,
            shader_location: 5,
        },
    ];
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<strata_gpu_path::GpuGlyphInstance>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

#[inline]
fn build_2d_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    buffers: &[wgpu::VertexBufferLayout<'_>],
    color_format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
    stencil_layer_count: Option<usize>,
) -> wgpu::RenderPipeline {
    let stencil = match stencil_layer_count {
        None => wgpu::StencilState {
            front: wgpu::StencilFaceState::IGNORE,
            back: wgpu::StencilFaceState::IGNORE,
            read_mask: 0,
            write_mask: 0,
        },
        Some(n) => {
            let layers = n.clamp(1, MAX_STENCIL_LAYERS);
            let mask_bits = ((1u32 << layers) - 1) & 0xFF;
            let eq_face = wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Equal,
                fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep,
                pass_op: wgpu::StencilOperation::Keep,
            };
            wgpu::StencilState {
                front: eq_face,
                back: eq_face,
                read_mask: mask_bits,
                write_mask: 0,
            }
        }
    };

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers,
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth24PlusStencil8,
            depth_write_enabled: false,
            depth_compare: wgpu::CompareFunction::Always,
            stencil,
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    })
}

fn create_static_vertex_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    bytes: &[u8],
) -> wgpu::Buffer {
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&buf, 0, bytes);
    buf
}

fn compute_scissor_pixels(
    op_scissor: Option<Rect>,
    damage: Option<Rect>,
    target_width: u32,
    target_height: u32,
    logical_w: f32,
    logical_h: f32,
) -> Option<[u32; 4]> {
    let mut r = Rect::new(0.0, 0.0, logical_w.max(1.0), logical_h.max(1.0));
    if let Some(s) = op_scissor {
        r = r.intersect(s)?;
    }
    if let Some(d) = damage {
        r = r.intersect(d)?;
    }
    let sx = target_width as f32 / logical_w.max(1.0);
    let sy = target_height as f32 / logical_h.max(1.0);
    let x0 = (r.x * sx).floor().max(0.0) as u32;
    let y0 = (r.y * sy).floor().max(0.0) as u32;
    let x1 = ((r.x + r.width) * sx).ceil().min(target_width as f32) as u32;
    let y1 = ((r.y + r.height) * sy).ceil().min(target_height as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some([x0, y0, x1 - x0, y1 - y0])
}

impl Wgpu2DRenderer {
    /// Creates a hardware 2D renderer sharing an existing `wgpu::Device` & `wgpu::Queue`.
    pub fn from_device(
        device: Arc<wgpu::Device>,
        queue: Arc<wgpu::Queue>,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let stencil_clip_pipeline = GpuStencilClipPipeline::new(&device, color_format);

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_2d_uniforms"),
            size: GpuUniforms::BYTE_SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_2d_uniform_bg"),
            layout: stencil_clip_pipeline.uniform_bind_group_layout(),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let unit_quad_vbuf = create_static_vertex_buffer(
            &device,
            &queue,
            "strata_2d_unit_quad_vbuf",
            quad_vertex_bytes(&QUAD_VERTICES),
        );
        let signed_quad_vbuf = create_static_vertex_buffer(
            &device,
            &queue,
            "strata_2d_signed_quad_vbuf",
            quad_vertex_bytes(&SIGNED_QUAD_VERTICES),
        );

        let unit_layout = make_unit_vertex_layout();
        let quad_inst_layout = make_quad_instance_layout();
        let path_inst_layout = make_path_instance_layout();
        let slug_inst_layout = make_slug_instance_layout();

        let quad_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_analytical_quad_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL_ANALYTICAL_QUAD_SHADER.into()),
        });
        let quad_pipeline = build_2d_pipeline(
            &device,
            "strata_2d_quad_pipeline",
            stencil_clip_pipeline.uniform_pipeline_layout(),
            &quad_shader,
            &[unit_layout.clone(), quad_inst_layout.clone()],
            color_format,
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            None,
        );
        let quad_l1 = build_2d_pipeline(
            &device,
            "strata_2d_quad_stenciled_pipeline",
            stencil_clip_pipeline.uniform_pipeline_layout(),
            &quad_shader,
            &[unit_layout.clone(), quad_inst_layout],
            color_format,
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            Some(1),
        );
        let quad_stenciled = [Some(quad_l1), None, None, None, None, None, None, None];

        let gradient_inst_layout = make_gradient_instance_layout();
        let gradient_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_gradient_quad_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL_GRADIENT_QUAD_SHADER.into()),
        });
        let gradient_pipeline = build_2d_pipeline(
            &device,
            "strata_2d_gradient_pipeline",
            stencil_clip_pipeline.uniform_pipeline_layout(),
            &gradient_shader,
            &[unit_layout.clone(), gradient_inst_layout.clone()],
            color_format,
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            None,
        );
        let gradient_l1 = build_2d_pipeline(
            &device,
            "strata_2d_gradient_stenciled_pipeline",
            stencil_clip_pipeline.uniform_pipeline_layout(),
            &gradient_shader,
            &[unit_layout.clone(), gradient_inst_layout],
            color_format,
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            Some(1),
        );
        let gradient_stenciled = [Some(gradient_l1), None, None, None, None, None, None, None];

        let path_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_analytical_path_wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                strata_gpu_path::WGSL_ANALYTICAL_PATH_RASTER_SHADER.into(),
            ),
        });
        let path_pipeline = build_2d_pipeline(
            &device,
            "strata_2d_path_pipeline",
            stencil_clip_pipeline.uniform_pipeline_layout(),
            &path_shader,
            &[unit_layout.clone(), path_inst_layout.clone()],
            color_format,
            wgpu::BlendState::ALPHA_BLENDING,
            None,
        );
        let path_l1 = build_2d_pipeline(
            &device,
            "strata_2d_path_stenciled_pipeline",
            stencil_clip_pipeline.uniform_pipeline_layout(),
            &path_shader,
            &[unit_layout.clone(), path_inst_layout],
            color_format,
            wgpu::BlendState::ALPHA_BLENDING,
            Some(1),
        );
        let path_stenciled = [Some(path_l1), None, None, None, None, None, None, None];

        let slug_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strata_2d_slug_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let slug_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_2d_slug_pl"),
            bind_group_layouts: &[&slug_bgl],
            push_constant_ranges: &[],
        });
        let slug_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_slug_wgsl"),
            source: wgpu::ShaderSource::Wgsl(strata_gpu_path::WGSL_SLUG_FONT_SHADER.into()),
        });
        let slug_pipeline = build_2d_pipeline(
            &device,
            "strata_2d_slug_pipeline",
            &slug_pl,
            &slug_shader,
            &[unit_layout.clone(), slug_inst_layout.clone()],
            color_format,
            wgpu::BlendState::ALPHA_BLENDING,
            None,
        );
        let slug_l1 = build_2d_pipeline(
            &device,
            "strata_2d_slug_stenciled_pipeline",
            &slug_pl,
            &slug_shader,
            &[unit_layout, slug_inst_layout],
            color_format,
            wgpu::BlendState::ALPHA_BLENDING,
            Some(1),
        );
        let slug_stenciled = [Some(slug_l1), None, None, None, None, None, None, None];

        let (quad_ibuf, quad_ibuf_cap_bytes) = create_growable_buffer(
            &device,
            "strata_2d_quad_instances",
            4096,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );
        let (gradient_ibuf, gradient_ibuf_cap_bytes) = create_growable_buffer(
            &device,
            "strata_2d_gradient_instances",
            4096,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );
        let (path_seg_ibuf, path_seg_ibuf_cap_bytes) = create_growable_buffer(
            &device,
            "strata_2d_path_segments",
            4096,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );
        let (slug_inst_ibuf, slug_inst_ibuf_cap_bytes) = create_growable_buffer(
            &device,
            "strata_2d_slug_instances",
            4096,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );
        let (slug_curve_sbuf, slug_curve_sbuf_cap_bytes) = create_growable_buffer(
            &device,
            "strata_2d_slug_curves",
            4096,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let (stencil_vbuf, stencil_vbuf_cap_bytes) = create_growable_buffer(
            &device,
            "strata_2d_stencil_vertices",
            4096,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );

        let slug_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_2d_slug_bg"),
            layout: &slug_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: slug_curve_sbuf.as_entire_binding(),
                },
            ],
        });

        let backdrop_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("strata_2d_backdrop_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let backdrop_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strata_2d_backdrop_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let backdrop_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_2d_backdrop_pl"),
            bind_group_layouts: &[&backdrop_bgl],
            push_constant_ranges: &[],
        });
        let backdrop_blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_backdrop_blur_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL_BACKDROP_BLUR_SHADER.into()),
        });
        let backdrop_blur_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_2d_backdrop_blur_pipeline"),
                layout: Some(&backdrop_pl),
                vertex: wgpu::VertexState {
                    module: &backdrop_blur_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &backdrop_blur_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        let backdrop_comp_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_backdrop_composite_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL_BACKDROP_COMPOSITE_SHADER.into()),
        });
        let backdrop_composite_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_2d_backdrop_composite_pipeline"),
                layout: Some(&backdrop_pl),
                vertex: wgpu::VertexState {
                    module: &backdrop_comp_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &backdrop_comp_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        let kawase_down_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_kawase_down_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL_DUAL_KAWASE_DOWNSAMPLE_SHADER.into()),
        });
        let backdrop_kawase_down_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_2d_kawase_down_pipeline"),
                layout: Some(&backdrop_pl),
                vertex: wgpu::VertexState {
                    module: &kawase_down_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &kawase_down_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        let kawase_up_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_kawase_up_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL_DUAL_KAWASE_UPSAMPLE_SHADER.into()),
        });
        let backdrop_kawase_up_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_2d_kawase_up_pipeline"),
                layout: Some(&backdrop_pl),
                vertex: wgpu::VertexState {
                    module: &kawase_up_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &kawase_up_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });

        let backdrop_uniform_stride = device
            .limits()
            .min_uniform_buffer_offset_alignment
            .max(256);
        let backdrop_blur_ubuf_slots = 32u32;
        let backdrop_kawase_ubuf_slots = 16u32;
        let backdrop_composite_ubuf_slots = 32u32;
        let backdrop_blur_ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_2d_backdrop_blur_ubuf"),
            size: (backdrop_uniform_stride as u64) * (backdrop_blur_ubuf_slots as u64),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let backdrop_kawase_ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_2d_backdrop_kawase_ubuf"),
            size: (backdrop_uniform_stride as u64) * (backdrop_kawase_ubuf_slots as u64),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let backdrop_composite_ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_2d_backdrop_composite_ubuf"),
            size: (backdrop_uniform_stride as u64) * (backdrop_composite_ubuf_slots as u64),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let backdrop_blit_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strata_2d_backdrop_blit_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let backdrop_blit_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_2d_backdrop_blit_pl"),
            bind_group_layouts: &[&backdrop_blit_bgl],
            push_constant_ranges: &[],
        });
        let backdrop_blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_backdrop_blit_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL_BACKDROP_BLIT_SHADER.into()),
        });
        let backdrop_blit_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_2d_backdrop_blit_pipeline"),
                layout: Some(&backdrop_blit_pl),
                vertex: wgpu::VertexState {
                    module: &backdrop_blit_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &backdrop_blit_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });

        Self {
            device,
            queue,
            color_format,
            stencil_clip_pipeline,
            quad_shader,
            quad_pipeline,
            quad_stenciled,
            gradient_shader,
            gradient_pipeline,
            gradient_stenciled,
            path_shader,
            path_pipeline,
            path_stenciled,
            slug_shader,
            slug_bgl,
            slug_pl,
            slug_pipeline,
            slug_stenciled,
            slug_bind_group,
            uniform_buffer,
            uniform_bind_group,
            backdrop_sampler,
            backdrop_bgl,
            backdrop_blur_pipeline,
            backdrop_composite_pipeline,
            backdrop_kawase_down_pipeline,
            backdrop_kawase_up_pipeline,
            backdrop_uniform_stride,
            backdrop_blur_ubuf,
            backdrop_blur_ubuf_slots,
            backdrop_blur_slot_cursor: 0,
            backdrop_kawase_ubuf,
            backdrop_kawase_ubuf_slots,
            backdrop_kawase_slot_cursor: 0,
            backdrop_composite_ubuf,
            backdrop_composite_ubuf_slots,
            backdrop_composite_slot_cursor: 0,
            backdrop_blit_bgl,
            backdrop_blit_pipeline,
            backdrop_targets: None,
            shared_backdrop_targets: None,
            backdrop_blur_mode: crate::blur::BackdropBlurMode::ExactPerPanel,
            shared_backdrop_cache_key: None,
            backdrop_cache_hits: 0,
            backdrop_cache_misses: 0,
            last_frame_submit_count: 0,
            unit_quad_vbuf,
            signed_quad_vbuf,
            quad_ibuf,
            quad_ibuf_cap_bytes,
            gradient_ibuf,
            gradient_ibuf_cap_bytes,
            path_seg_ibuf,
            path_seg_ibuf_cap_bytes,
            slug_inst_ibuf,
            slug_inst_ibuf_cap_bytes,
            slug_curve_sbuf,
            slug_curve_sbuf_cap_bytes,
            stencil_vbuf,
            stencil_vbuf_cap_bytes,
            stencil_target: None,
            offscreen: None,
            last_stencil_ranges: Vec::new(),
            last_prepared_frame_sig: None,
            vram_reuse_hits: 0,
        }
    }

    #[inline]
    pub fn device(&self) -> &Arc<wgpu::Device> {
        &self.device
    }

    #[inline]
    pub fn queue(&self) -> &Arc<wgpu::Queue> {
        &self.queue
    }

    #[inline]
    pub fn color_format(&self) -> wgpu::TextureFormat {
        self.color_format
    }

    /// Configures how GPU `backdrop-filter` blur passes are executed (`ExactPerPanel` default vs
    /// `SharedQuarterRes` 1/4-resolution Dual-Kawase cached blur).
    #[inline]
    pub fn set_backdrop_blur_mode(&mut self, mode: crate::blur::BackdropBlurMode) {
        if self.backdrop_blur_mode != mode {
            self.backdrop_blur_mode = mode;
            self.shared_backdrop_cache_key = None;
        }
    }

    /// Returns the active [`crate::blur::BackdropBlurMode`].
    #[inline]
    pub fn backdrop_blur_mode(&self) -> crate::blur::BackdropBlurMode {
        self.backdrop_blur_mode
    }

    /// Explicitly invalidates the cached 1/4-resolution shared backdrop blur texture so the
    /// next frame regenerates the Dual-Kawase pyramid.
    #[inline]
    pub fn invalidate_backdrop_blur_cache(&mut self) {
        self.shared_backdrop_cache_key = None;
    }

    /// Returns `(cache_hits, cache_misses)` for the shared 1/4-res backdrop blur pyramid.
    #[inline]
    pub fn backdrop_blur_cache_stats(&self) -> (u64, u64) {
        (self.backdrop_cache_hits, self.backdrop_cache_misses)
    }

    /// Returns the number of `queue.submit()` calls executed on the most recent frame.
    #[inline]
    pub fn last_frame_submit_count(&self) -> u32 {
        self.last_frame_submit_count
    }

    /// Records the frame submit count when an external presenter orchestrates the single frame encoder.
    #[inline]
    pub fn set_last_frame_submit_count(&mut self, count: u32) {
        self.last_frame_submit_count = count;
    }

    /// Creates a reusable bind group for [`Self::record_blit_texture_to_view`].
    pub fn create_blit_bind_group(&self, src_view: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_2d_backdrop_blit_bg"),
            layout: &self.backdrop_blit_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.backdrop_sampler),
                },
            ],
        })
    }

    /// Returns the underlying hardware stencil clip pipeline bound to [`WGSL_STENCIL_CLIP_SHADER`].
    #[inline]
    pub fn stencil_clip_pipeline(&self) -> &GpuStencilClipPipeline {
        &self.stencil_clip_pipeline
    }

    /// Total GPU buffer & render-target memory allocated by this 2D renderer in bytes.
    pub fn gpu_memory_bytes(&self) -> u64 {
        let mut bytes = self.uniform_buffer.size()
            + self.unit_quad_vbuf.size()
            + self.signed_quad_vbuf.size()
            + self.backdrop_blur_ubuf.size()
            + self.backdrop_kawase_ubuf.size()
            + self.backdrop_composite_ubuf.size()
            + self.quad_ibuf_cap_bytes
            + self.path_seg_ibuf_cap_bytes
            + self.slug_inst_ibuf_cap_bytes
            + self.slug_curve_sbuf_cap_bytes
            + self.stencil_vbuf_cap_bytes;
        if let Some(ref st) = self.stencil_target {
            bytes += (st.width as u64) * (st.height as u64) * 4;
        }
        if let Some(ref off) = self.offscreen {
            bytes += (off.width as u64) * (off.height as u64) * 4
                + (off.padded_bytes_per_row as u64) * (off.height as u64);
        }
        if let Some(ref bt) = self.backdrop_targets {
            bytes += (bt.width as u64) * (bt.height as u64) * 4 * 3;
        }
        if let Some(ref st) = self.shared_backdrop_targets {
            bytes += (st.width as u64) * (st.height as u64) * 4
                + (st.half_w as u64) * (st.half_h as u64) * 4
                + (st.quarter_w as u64) * (st.quarter_h as u64) * 4 * 2
                + (st.eighth_w as u64) * (st.eighth_h as u64) * 4;
        }
        bytes
    }

    fn ensure_stencil_target(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        let valid = self
            .stencil_target
            .as_ref()
            .is_some_and(|t| t.width == w && t.height == h);
        if valid {
            return;
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_2d_depth24_stencil8"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth24PlusStencil8,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.stencil_target = Some(StencilDepthTarget {
            width: w,
            height: h,
            _texture: tex,
            view,
        });
    }

    fn ensure_stenciled_pipelines(&mut self, layer_count: usize) {
        let slot = layer_count.clamp(1, MAX_STENCIL_LAYERS) - 1;
        if self.quad_stenciled[slot].is_none() {
            self.quad_stenciled[slot] = Some(build_2d_pipeline(
                &self.device,
                "strata_2d_quad_stenciled_pipeline",
                self.stencil_clip_pipeline.uniform_pipeline_layout(),
                &self.quad_shader,
                &[make_unit_vertex_layout(), make_quad_instance_layout()],
                self.color_format,
                wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
                Some(slot + 1),
            ));
        }
        if self.gradient_stenciled[slot].is_none() {
            self.gradient_stenciled[slot] = Some(build_2d_pipeline(
                &self.device,
                "strata_2d_gradient_stenciled_pipeline",
                self.stencil_clip_pipeline.uniform_pipeline_layout(),
                &self.gradient_shader,
                &[make_unit_vertex_layout(), make_gradient_instance_layout()],
                self.color_format,
                wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
                Some(slot + 1),
            ));
        }
        if self.path_stenciled[slot].is_none() {
            self.path_stenciled[slot] = Some(build_2d_pipeline(
                &self.device,
                "strata_2d_path_stenciled_pipeline",
                self.stencil_clip_pipeline.uniform_pipeline_layout(),
                &self.path_shader,
                &[make_unit_vertex_layout(), make_path_instance_layout()],
                self.color_format,
                wgpu::BlendState::ALPHA_BLENDING,
                Some(slot + 1),
            ));
        }
        if self.slug_stenciled[slot].is_none() {
            self.slug_stenciled[slot] = Some(build_2d_pipeline(
                &self.device,
                "strata_2d_slug_stenciled_pipeline",
                &self.slug_pl,
                &self.slug_shader,
                &[make_unit_vertex_layout(), make_slug_instance_layout()],
                self.color_format,
                wgpu::BlendState::ALPHA_BLENDING,
                Some(slot + 1),
            ));
        }
    }

    /// Returns how many times [`Self::prepare_frame`] reused already-resident 2D VRAM buffers
    /// (e.g., on 3D-only ticks replaying a cached [`Hardware2DFrame`]).
    #[inline]
    pub fn vram_reuse_hits(&self) -> u64 {
        self.vram_reuse_hits
    }

    /// Uploads frame uniform, quad, path, Slug glyph, and triangulated stencil clip buffers.
    pub fn prepare_frame(
        &mut self,
        frame: &Hardware2DFrame,
        logical_w: f32,
        logical_h: f32,
        dpr: f32,
    ) {
        let lw = logical_w.max(1.0);
        let lh = logical_h.max(1.0);
        let dpr_safe = dpr.max(0.1);
        let sig = (frame.frame_id, lw.to_bits(), lh.to_bits(), dpr_safe.to_bits());
        if frame.frame_id != 0 && self.last_prepared_frame_sig == Some(sig) {
            self.vram_reuse_hits = self.vram_reuse_hits.saturating_add(1);
            return;
        }
        self.last_prepared_frame_sig = if frame.frame_id != 0 { Some(sig) } else { None };

        let uni = Gpu2DUniformData {
            viewport_size: [lw, lh],
            dpr: dpr_safe,
            _pad: 0.0,
        };
        self.queue
            .write_buffer(&self.uniform_buffer, 0, uni.as_bytes());

        upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_quad_instances",
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            &mut self.quad_ibuf,
            &mut self.quad_ibuf_cap_bytes,
            frame.quads.as_bytes(),
        );
        upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_gradient_instances",
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            &mut self.gradient_ibuf,
            &mut self.gradient_ibuf_cap_bytes,
            frame.gradients.as_bytes(),
        );
        upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_path_segments",
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            &mut self.path_seg_ibuf,
            &mut self.path_seg_ibuf_cap_bytes,
            frame.paths.as_bytes(),
        );
        upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_slug_instances",
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            &mut self.slug_inst_ibuf,
            &mut self.slug_inst_ibuf_cap_bytes,
            frame.text.instance_bytes(),
        );
        if upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_slug_curves",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            &mut self.slug_curve_sbuf,
            &mut self.slug_curve_sbuf_cap_bytes,
            frame.text.curve_bytes(),
        ) {
            self.slug_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("strata_2d_slug_bg"),
                layout: &self.slug_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.slug_curve_sbuf.as_entire_binding(),
                    },
                ],
            });
        }

        // Pack all clip masks' triangulated vertex streams into a single vertex buffer.
        self.last_stencil_ranges.clear();
        let total_verts: usize = frame
            .clip_masks
            .iter()
            .map(|m| m.total_stencil_vertices())
            .sum();
        let mut max_layer_count = 1usize;
        if total_verts > 0 {
            let mut packed = Vec::<GpuClipVertex>::with_capacity(total_verts);
            for mask in &frame.clip_masks {
                let mut layer_ranges = Vec::with_capacity(mask.stencil_layers.len());
                let mut non_empty = 0usize;
                for layer in &mask.stencil_layers {
                    if layer.is_empty() {
                        continue;
                    }
                    let start_byte = (packed.len() * GpuClipVertex::BYTE_SIZE) as u64;
                    packed.extend_from_slice(layer);
                    let end_byte = (packed.len() * GpuClipVertex::BYTE_SIZE) as u64;
                    layer_ranges.push((start_byte..end_byte, layer.len() as u32));
                    non_empty += 1;
                }
                max_layer_count = max_layer_count.max(non_empty.min(MAX_STENCIL_LAYERS));
                self.last_stencil_ranges.push(layer_ranges);
            }
            upload_growable(
                &self.device,
                &self.queue,
                "strata_2d_stencil_vertices",
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                &mut self.stencil_vbuf,
                &mut self.stencil_vbuf_cap_bytes,
                GpuClipVertex::slice_to_bytes(&packed),
            );
        }
        for n in 1..=max_layer_count {
            self.ensure_stenciled_pipelines(n);
        }
    }

    /// Renders a contiguous range of `frame.items` (`Batch` items only) into `target_view`,
    /// preserving any `Viewport3D` split boundaries handled by a hybrid compositor caller.
    #[allow(clippy::too_many_arguments)]
    pub fn render_batch_slice_to_view(
        &mut self,
        frame: &Hardware2DFrame,
        item_range: Range<usize>,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        logical_w: f32,
        logical_h: f32,
        clear_color: Option<[f32; 4]>,
        damage: Option<Rect>,
    ) {
        let has_batches = frame.items[item_range.clone()]
            .iter()
            .any(|it| matches!(it, HardwareRenderItem::Batch(_)));
        if !has_batches && clear_color.is_none() {
            return;
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_encoder"),
            });
        self.record_batch_slice_to_view(
            &mut encoder,
            frame,
            item_range,
            target_view,
            target_width,
            target_height,
            logical_w,
            logical_h,
            clear_color,
            damage,
        );
        self.queue.submit(Some(encoder.finish()));
    }

    /// Records a contiguous range of `frame.items` (`Batch` items only) directly into `encoder`
    /// with zero `queue.submit()`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_batch_slice_to_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Hardware2DFrame,
        item_range: Range<usize>,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        logical_w: f32,
        logical_h: f32,
        clear_color: Option<[f32; 4]>,
        damage: Option<Rect>,
    ) {
        let w = target_width.max(1);
        let h = target_height.max(1);
        self.ensure_stencil_target(w, h);
        let stencil_view = self.stencil_target.as_ref().unwrap().view.clone();

        let has_batches = frame.items[item_range.clone()]
            .iter()
            .any(|it| matches!(it, HardwareRenderItem::Batch(_)));
        if !has_batches && clear_color.is_none() {
            return;
        }

        if !has_batches {
            if let Some(c) = clear_color {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_clear_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: c[0] as f64,
                                g: c[1] as f64,
                                b: c[2] as f64,
                                a: c[3] as f64,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
            }
            return;
        }

        // Partition ops into sub-runs that require clearing the hardware stencil buffer
        // whenever switching between distinct non-rectangular clip masks.
        let mut pass_slices: Vec<(usize, usize)> = Vec::new();
        let mut run_start = item_range.start;
        let mut active_stencil_mask: Option<usize> = None;
        for idx in item_range.clone() {
            if let HardwareRenderItem::Batch(op) = frame.items[idx] {
                if let Some(mask_id) = op.clip_mask {
                    if let Some(prev) = active_stencil_mask {
                        if prev != mask_id {
                            pass_slices.push((run_start, idx));
                            run_start = idx;
                            active_stencil_mask = Some(mask_id);
                        }
                    } else {
                        active_stencil_mask = Some(mask_id);
                    }
                }
            }
        }
        pass_slices.push((run_start, item_range.end));

        let quad_bytes = frame.quads.as_bytes();
        let path_bytes = frame.paths.as_bytes();
        let slug_inst_bytes = frame.text.instance_bytes();

        for (pass_idx, (s, e)) in pass_slices.into_iter().enumerate() {
            let color_load = if pass_idx == 0 {
                match clear_color {
                    Some(c) => wgpu::LoadOp::Clear(wgpu::Color {
                        r: c[0] as f64,
                        g: c[1] as f64,
                        b: c[2] as f64,
                        a: c[3] as f64,
                    }),
                    None => wgpu::LoadOp::Load,
                }
            } else {
                wgpu::LoadOp::Load
            };

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_batch_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: color_load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &stencil_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            let mut loaded_mask: Option<(usize, usize)> = None;
            for item in &frame.items[s..e] {
                let HardwareRenderItem::Batch(op) = item else {
                    continue;
                };
                if op.end <= op.start {
                    continue;
                }

                let mut active_layers = 0usize;
                if let Some(mask_id) = op.clip_mask {
                    if let Some((prev_id, prev_layers)) = loaded_mask {
                        if prev_id == mask_id {
                            active_layers = prev_layers;
                        }
                    } else if let Some(layers) = self.last_stencil_ranges.get(mask_id) {
                        if let Some([sx, sy, sw, sh]) =
                            compute_scissor_pixels(None, damage, w, h, logical_w, logical_h)
                        {
                            pass.set_scissor_rect(sx, sy, sw, sh);
                            active_layers = self.stencil_clip_pipeline.record_mask(
                                &mut pass,
                                &self.uniform_bind_group,
                                &self.stencil_vbuf,
                                layers,
                            );
                            loaded_mask = Some((mask_id, active_layers));
                        }
                    }
                }

                let Some([sx, sy, sw, sh]) =
                    compute_scissor_pixels(op.scissor_rect, damage, w, h, logical_w, logical_h)
                else {
                    continue;
                };
                pass.set_scissor_rect(sx, sy, sw, sh);

                let inst_count = (op.end - op.start) as u32;
                let stencil_ref = if active_layers > 0 {
                    ((1u32 << active_layers.min(MAX_STENCIL_LAYERS)) - 1) & 0xFF
                } else {
                    0
                };

                match op.kind {
                    HardwareDrawOpKind::Gradients => {
                        let start_byte = (op.start * GpuGradientInstance::BYTE_SIZE) as u64;
                        let end_byte = (op.end * GpuGradientInstance::BYTE_SIZE) as u64;
                        if end_byte as usize > frame.gradients.as_bytes().len() {
                            continue;
                        }
                        let pipe = if active_layers > 0 {
                            self.gradient_stenciled[active_layers - 1]
                                .as_ref()
                                .unwrap_or(&self.gradient_pipeline)
                        } else {
                            &self.gradient_pipeline
                        };
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                        pass.set_vertex_buffer(0, self.unit_quad_vbuf.slice(..));
                        pass.set_vertex_buffer(1, self.gradient_ibuf.slice(start_byte..end_byte));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(0..6, 0..inst_count);
                    }
                    HardwareDrawOpKind::Quads => {
                        let start_byte = (op.start * GpuQuadInstance::BYTE_SIZE) as u64;
                        let end_byte = (op.end * GpuQuadInstance::BYTE_SIZE) as u64;
                        if end_byte as usize > quad_bytes.len() {
                            continue;
                        }
                        let pipe = if active_layers > 0 {
                            self.quad_stenciled[active_layers - 1]
                                .as_ref()
                                .unwrap_or(&self.quad_pipeline)
                        } else {
                            &self.quad_pipeline
                        };
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                        pass.set_vertex_buffer(0, self.unit_quad_vbuf.slice(..));
                        pass.set_vertex_buffer(1, self.quad_ibuf.slice(start_byte..end_byte));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(0..6, 0..inst_count);
                    }
                    HardwareDrawOpKind::Paths => {
                        let stride = strata_gpu_path::GpuPathSegment::BYTE_SIZE;
                        let start_byte = (op.start * stride) as u64;
                        let end_byte = (op.end * stride) as u64;
                        if end_byte as usize > path_bytes.len() {
                            continue;
                        }
                        let pipe = if active_layers > 0 {
                            self.path_stenciled[active_layers - 1]
                                .as_ref()
                                .unwrap_or(&self.path_pipeline)
                        } else {
                            &self.path_pipeline
                        };
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                        pass.set_vertex_buffer(0, self.signed_quad_vbuf.slice(..));
                        pass.set_vertex_buffer(1, self.path_seg_ibuf.slice(start_byte..end_byte));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(0..6, 0..inst_count);
                    }
                    HardwareDrawOpKind::Text => {
                        let stride = std::mem::size_of::<strata_gpu_path::GpuGlyphInstance>();
                        let start_byte = (op.start * stride) as u64;
                        let end_byte = (op.end * stride) as u64;
                        if end_byte as usize > slug_inst_bytes.len() {
                            continue;
                        }
                        let pipe = if active_layers > 0 {
                            self.slug_stenciled[active_layers - 1]
                                .as_ref()
                                .unwrap_or(&self.slug_pipeline)
                        } else {
                            &self.slug_pipeline
                        };
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(0, &self.slug_bind_group, &[]);
                        pass.set_vertex_buffer(0, self.unit_quad_vbuf.slice(..));
                        pass.set_vertex_buffer(1, self.slug_inst_ibuf.slice(start_byte..end_byte));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(0..6, 0..inst_count);
                    }
                }
            }
        }

    }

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

    fn alloc_blur_uniform_offset(&mut self, data: &BackdropBlurUniformData) -> u32 {
        let slot = self.backdrop_blur_slot_cursor;
        debug_assert!(slot < self.backdrop_blur_ubuf_slots);
        self.backdrop_blur_slot_cursor = slot.saturating_add(1);
        let off = slot * self.backdrop_uniform_stride;
        self.queue
            .write_buffer(&self.backdrop_blur_ubuf, off as u64, data.as_bytes());
        off
    }

    fn alloc_kawase_uniform_offset(&mut self, data: &KawaseBlurUniformData) -> u32 {
        let slot = self.backdrop_kawase_slot_cursor;
        debug_assert!(slot < self.backdrop_kawase_ubuf_slots);
        self.backdrop_kawase_slot_cursor = slot.saturating_add(1);
        let off = slot * self.backdrop_uniform_stride;
        self.queue
            .write_buffer(&self.backdrop_kawase_ubuf, off as u64, data.as_bytes());
        off
    }

    fn alloc_composite_uniform_offset(&mut self, data: &BackdropCompositeUniformData) -> u32 {
        let slot = self.backdrop_composite_slot_cursor;
        debug_assert!(slot < self.backdrop_composite_ubuf_slots);
        self.backdrop_composite_slot_cursor = slot.saturating_add(1);
        let off = slot * self.backdrop_uniform_stride;
        self.queue
            .write_buffer(&self.backdrop_composite_ubuf, off as u64, data.as_bytes());
        off
    }

    fn parse_backdrop_filter_params(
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

    fn ensure_backdrop_targets(&mut self, w: u32, h: u32) {
        let w = w.max(1);
        let h = h.max(1);
        let recreate = self
            .backdrop_targets
            .as_ref()
            .is_none_or(|t| t.width != w || t.height != h || t.format != self.color_format);
        if !recreate {
            return;
        }
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let src_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_2d_backdrop_src"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let src_view = src_tex.create_view(&Default::default());
        let ping_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_2d_backdrop_ping"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let ping_view = ping_tex.create_view(&Default::default());
        let pong_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_2d_backdrop_pong"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let pong_view = pong_tex.create_view(&Default::default());

        let blur_size =
            std::num::NonZeroU64::new(std::mem::size_of::<BackdropBlurUniformData>() as u64);
        let comp_size =
            std::num::NonZeroU64::new(std::mem::size_of::<BackdropCompositeUniformData>() as u64);

        let make_bg = |label: &str,
                       ubuf: &wgpu::Buffer,
                       usize_nz: Option<std::num::NonZeroU64>,
                       view: &wgpu::TextureView| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.backdrop_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: ubuf,
                            offset: 0,
                            size: usize_nz,
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.backdrop_sampler),
                    },
                ],
            })
        };

        let src_blur_bg = make_bg(
            "strata_2d_backdrop_src_blur_bg",
            &self.backdrop_blur_ubuf,
            blur_size,
            &src_view,
        );
        let ping_blur_bg = make_bg(
            "strata_2d_backdrop_ping_blur_bg",
            &self.backdrop_blur_ubuf,
            blur_size,
            &ping_view,
        );
        let pong_comp_bg = make_bg(
            "strata_2d_backdrop_pong_comp_bg",
            &self.backdrop_composite_ubuf,
            comp_size,
            &pong_view,
        );
        let src_comp_bg = make_bg(
            "strata_2d_backdrop_src_comp_bg",
            &self.backdrop_composite_ubuf,
            comp_size,
            &src_view,
        );

        self.backdrop_targets = Some(BackdropGpuTargets {
            width: w,
            height: h,
            format: self.color_format,
            src_tex,
            _src_view: src_view,
            _ping_tex: ping_tex,
            ping_view,
            _pong_tex: pong_tex,
            pong_view,
            src_blur_bg,
            ping_blur_bg,
            pong_comp_bg,
            src_comp_bg,
        });
    }

    fn ensure_shared_backdrop_targets(&mut self, w: u32, h: u32) {
        let w = w.max(1);
        let h = h.max(1);
        let recreate = self
            .shared_backdrop_targets
            .as_ref()
            .is_none_or(|t| t.width != w || t.height != h || t.format != self.color_format);
        if !recreate {
            return;
        }
        self.shared_backdrop_cache_key = None;

        let half_w = (w / 2).max(1);
        let half_h = (h / 2).max(1);
        let quarter_w = (w / 4).max(1);
        let quarter_h = (h / 4).max(1);
        let eighth_w = (w / 8).max(1);
        let eighth_h = (h / 8).max(1);

        let make_tex = |label: &str, tw: u32, th: u32, usage: wgpu::TextureUsages| {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: tw,
                    height: th,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            (tex, view)
        };

        let rt_usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let (src_tex, src_view) = make_tex(
            "strata_2d_shared_backdrop_src",
            w,
            h,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let (half_tex, half_view) =
            make_tex("strata_2d_shared_backdrop_half", half_w, half_h, rt_usage);
        let (quarter_a_tex, quarter_a_view) = make_tex(
            "strata_2d_shared_backdrop_quarter_a",
            quarter_w,
            quarter_h,
            rt_usage,
        );
        let (eighth_tex, eighth_view) = make_tex(
            "strata_2d_shared_backdrop_eighth",
            eighth_w,
            eighth_h,
            rt_usage,
        );
        let (quarter_blur_tex, quarter_blur_view) = make_tex(
            "strata_2d_shared_backdrop_quarter_blur",
            quarter_w,
            quarter_h,
            rt_usage,
        );

        let kawase_size =
            std::num::NonZeroU64::new(std::mem::size_of::<KawaseBlurUniformData>() as u64);
        let comp_size =
            std::num::NonZeroU64::new(std::mem::size_of::<BackdropCompositeUniformData>() as u64);

        let make_bg = |label: &str,
                       ubuf: &wgpu::Buffer,
                       usize_nz: Option<std::num::NonZeroU64>,
                       view: &wgpu::TextureView| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.backdrop_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: ubuf,
                            offset: 0,
                            size: usize_nz,
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.backdrop_sampler),
                    },
                ],
            })
        };

        let src_down_bg = make_bg(
            "strata_2d_shared_src_down_bg",
            &self.backdrop_kawase_ubuf,
            kawase_size,
            &src_view,
        );
        let half_down_bg = make_bg(
            "strata_2d_shared_half_down_bg",
            &self.backdrop_kawase_ubuf,
            kawase_size,
            &half_view,
        );
        let quarter_down_bg = make_bg(
            "strata_2d_shared_quarter_down_bg",
            &self.backdrop_kawase_ubuf,
            kawase_size,
            &quarter_a_view,
        );
        let eighth_up_bg = make_bg(
            "strata_2d_shared_eighth_up_bg",
            &self.backdrop_kawase_ubuf,
            kawase_size,
            &eighth_view,
        );
        let quarter_up_bg = make_bg(
            "strata_2d_shared_quarter_up_bg",
            &self.backdrop_kawase_ubuf,
            kawase_size,
            &quarter_a_view,
        );
        let shared_comp_bg = make_bg(
            "strata_2d_shared_comp_bg",
            &self.backdrop_composite_ubuf,
            comp_size,
            &quarter_blur_view,
        );
        let src_comp_bg = make_bg(
            "strata_2d_shared_src_comp_bg",
            &self.backdrop_composite_ubuf,
            comp_size,
            &src_view,
        );

        self.shared_backdrop_targets = Some(SharedBackdropBlurTargets {
            width: w,
            height: h,
            half_w,
            half_h,
            quarter_w,
            quarter_h,
            eighth_w,
            eighth_h,
            format: self.color_format,
            src_tex,
            _src_view: src_view,
            _half_tex: half_tex,
            half_view,
            _quarter_a_tex: quarter_a_tex,
            quarter_a_view,
            _eighth_tex: eighth_tex,
            eighth_view,
            _quarter_blur_tex: quarter_blur_tex,
            quarter_blur_view,
            src_down_bg,
            half_down_bg,
            quarter_down_bg,
            eighth_up_bg,
            quarter_up_bg,
            shared_comp_bg,
            src_comp_bg,
        });
    }

    /// Executes a standalone GPU backdrop-filter pass (separable Gaussian blur + CSS vibrancy
    /// color filters + per-corner rounded-rectangle SDF clipping) sampling pixels directly from
    /// `source_texture` and compositing onto `target_view` in a single `queue.submit()`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_backdrop_filter_to_target(
        &mut self,
        source_texture: &wgpu::Texture,
        target_view: &wgpu::TextureView,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
        bounds: Rect,
        radius: strata_style::types::BorderRadius,
        filter: &strata_style::effects::BackdropFilter,
        clip_rect: Rect,
    ) {
        if filter.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        self.begin_backdrop_frame(2, 0, 1);
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_backdrop_encoder"),
            });
        self.record_backdrop_filter_to_target(
            &mut enc,
            source_texture,
            target_view,
            target_w,
            target_h,
            logical_w,
            logical_h,
            bounds,
            radius,
            filter,
            clip_rect,
        );
        self.queue.submit(Some(enc.finish()));
    }

    /// Records an exact per-panel GPU backdrop-filter pass (copy + horizontal Gaussian blur +
    /// vertical Gaussian blur + rounded-rect vibrancy composite) into `encoder` with **zero**
    /// `queue.submit()` calls using disjoint dynamic uniform offsets.
    #[allow(clippy::too_many_arguments)]
    pub fn record_backdrop_filter_to_target(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        source_texture: &wgpu::Texture,
        target_view: &wgpu::TextureView,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
        bounds: Rect,
        radius: strata_style::types::BorderRadius,
        filter: &strata_style::effects::BackdropFilter,
        clip_rect: Rect,
    ) {
        if filter.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let w = target_w.max(1);
        let h = target_h.max(1);
        let sx = w as f32 / logical_w.max(1.0);
        let sy = h as f32 / logical_h.max(1.0);
        let avg_scale = ((sx + sy) * 0.5).max(0.01);

        let Some(visible) = bounds.intersect(clip_rect) else {
            return;
        };
        let sc_x0 = (visible.x * sx).floor().clamp(0.0, w as f32) as u32;
        let sc_y0 = (visible.y * sy).floor().clamp(0.0, h as f32) as u32;
        let sc_x1 = (visible.max_x() * sx).ceil().clamp(0.0, w as f32) as u32;
        let sc_y1 = (visible.max_y() * sy).ceil().clamp(0.0, h as f32) as u32;
        if sc_x1 <= sc_x0 || sc_y1 <= sc_y0 {
            return;
        }

        let (
            raw_blur_px,
            saturate,
            brightness,
            contrast,
            grayscale,
            invert,
            sepia,
            hue_rotate_deg,
            opacity,
        ) = Self::parse_backdrop_filter_params(filter, avg_scale);

        let blur_radius_px = raw_blur_px.clamp(0.0, 64.0 * avg_scale);
        let pad_px = (blur_radius_px * 1.5).ceil() as u32;
        let cp_x0 = sc_x0.saturating_sub(pad_px);
        let cp_y0 = sc_y0.saturating_sub(pad_px);
        let cp_x1 = (sc_x1 + pad_px).min(w);
        let cp_y1 = (sc_y1 + pad_px).min(h);
        if cp_x1 <= cp_x0 || cp_y1 <= cp_y0 {
            return;
        }

        self.ensure_backdrop_targets(w, h);

        let uv_min = [
            (cp_x0 as f32 + 0.5) / w as f32,
            (cp_y0 as f32 + 0.5) / h as f32,
        ];
        let uv_max = [
            (cp_x1 as f32 - 0.5).max(cp_x0 as f32 + 0.5) / w as f32,
            (cp_y1 as f32 - 0.5).max(cp_y0 as f32 + 0.5) / h as f32,
        ];

        let comp_uni = BackdropCompositeUniformData {
            viewport_px: [w as f32, h as f32],
            _pad0: [0.0, 0.0],
            rect_xywh: [
                bounds.x * sx,
                bounds.y * sy,
                bounds.width * sx,
                bounds.height * sy,
            ],
            radii: [
                radius.top_left * avg_scale,
                radius.top_right * avg_scale,
                radius.bottom_right * avg_scale,
                radius.bottom_left * avg_scale,
            ],
            color_params0: [saturate, brightness, contrast, grayscale],
            color_params1: [invert, sepia, hue_rotate_deg.to_radians(), opacity],
        };
        let comp_off = self.alloc_composite_uniform_offset(&comp_uni);

        let use_blur = blur_radius_px > 0.05;
        let (h_off, v_off) = if use_blur {
            let footprint = (blur_radius_px * 1.5).max(1.0);
            let taps = footprint.ceil().clamp(1.0, 16.0);
            let stride = (footprint / taps).max(1.0);
            let sigma_in_taps = ((blur_radius_px * 0.5).max(0.5)) / stride;
            let h_uni = BackdropBlurUniformData {
                texel_dir: [stride / w as f32, 0.0],
                sigma: sigma_in_taps,
                taps,
                uv_min,
                uv_max,
            };
            let v_uni = BackdropBlurUniformData {
                texel_dir: [0.0, stride / h as f32],
                sigma: sigma_in_taps,
                taps,
                uv_min,
                uv_max,
            };
            (
                self.alloc_blur_uniform_offset(&h_uni),
                self.alloc_blur_uniform_offset(&v_uni),
            )
        } else {
            (0, 0)
        };

        let targets = self.backdrop_targets.as_ref().unwrap();

        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: source_texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: cp_x0,
                    y: cp_y0,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &targets.src_tex,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: cp_x0,
                    y: cp_y0,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: cp_x1 - cp_x0,
                height: cp_y1 - cp_y0,
                depth_or_array_layers: 1,
            },
        );

        if use_blur {
            // Horizontal Gaussian blur: src_tex -> ping_view (no mid-frame submit!)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_backdrop_hblur"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &targets.ping_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_scissor_rect(cp_x0, cp_y0, cp_x1 - cp_x0, cp_y1 - cp_y0);
                pass.set_pipeline(&self.backdrop_blur_pipeline);
                pass.set_bind_group(0, &targets.src_blur_bg, &[h_off]);
                pass.draw(0..3, 0..1);
            }
            // Vertical Gaussian blur: ping_view -> pong_view
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_backdrop_vblur"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &targets.pong_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_scissor_rect(sc_x0, sc_y0, sc_x1 - sc_x0, sc_y1 - sc_y0);
                pass.set_pipeline(&self.backdrop_blur_pipeline);
                pass.set_bind_group(0, &targets.ping_blur_bg, &[v_off]);
                pass.draw(0..3, 0..1);
            }
            // Rounded-Rect Vibrancy Composite: pong_view -> target_view
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_backdrop_composite"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_scissor_rect(sc_x0, sc_y0, sc_x1 - sc_x0, sc_y1 - sc_y0);
                pass.set_pipeline(&self.backdrop_composite_pipeline);
                pass.set_bind_group(0, &targets.pong_comp_bg, &[comp_off]);
                pass.draw(0..3, 0..1);
            }
        } else {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_backdrop_color_composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_scissor_rect(sc_x0, sc_y0, sc_x1 - sc_x0, sc_y1 - sc_y0);
            pass.set_pipeline(&self.backdrop_composite_pipeline);
            pass.set_bind_group(0, &targets.src_comp_bg, &[comp_off]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Returns `true` if the cached shared quarter-resolution backdrop blur pyramid matches
    /// `key` and the requested output dimensions and color format.
    pub fn has_matching_shared_backdrop_cache(
        &self,
        key: u64,
        target_w: u32,
        target_h: u32,
    ) -> bool {
        let w = target_w.max(1);
        let h = target_h.max(1);
        self.shared_backdrop_cache_key == Some(key)
            && self
                .shared_backdrop_targets
                .as_ref()
                .is_some_and(|t| t.width == w && t.height == h && t.format == self.color_format)
    }

    /// Builds (or reuses from cache) the shared 1/4-resolution Dual-Kawase `quarter_blur_tex`
    /// inside `encoder` with zero `queue.submit()`.
    ///
    /// Returns `true` on a cache hit (0 copies, 0 blur passes), or `false` when the pyramid
    /// was regenerated.
    #[allow(clippy::too_many_arguments)]
    pub fn record_shared_backdrop_blur_pyramid(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        source_texture: &wgpu::Texture,
        target_w: u32,
        target_h: u32,
        effective_blur_px: f32,
        cache_key: Option<u64>,
    ) -> bool {
        let w = target_w.max(1);
        let h = target_h.max(1);
        if let Some(key) = cache_key {
            let valid = self.shared_backdrop_cache_key == Some(key)
                && self.shared_backdrop_targets.as_ref().is_some_and(|t| {
                    t.width == w && t.height == h && t.format == self.color_format
                });
            if valid {
                self.backdrop_cache_hits += 1;
                return true;
            }
        }

        self.backdrop_cache_misses += 1;
        self.ensure_shared_backdrop_targets(w, h);

        let (half_w, half_h, quarter_w, quarter_h, eighth_w, eighth_h) = {
            let st = self.shared_backdrop_targets.as_ref().unwrap();
            (
                st.half_w,
                st.half_h,
                st.quarter_w,
                st.quarter_h,
                st.eighth_w,
                st.eighth_h,
            )
        };

        let use_eighth = effective_blur_px > 8.0 && eighth_w >= 2 && eighth_h >= 2;
        let down0_off = self.alloc_kawase_uniform_offset(&KawaseBlurUniformData {
            halfpixel: [0.5 / w as f32, 0.5 / h as f32],
            offset: 1.0,
            _pad: 0.0,
        });
        let down1_off = self.alloc_kawase_uniform_offset(&KawaseBlurUniformData {
            halfpixel: [0.5 / half_w as f32, 0.5 / half_h as f32],
            offset: (effective_blur_px / 10.0).clamp(0.75, 1.75),
            _pad: 0.0,
        });
        let (down2_off, up_off) = if use_eighth {
            let d2 = self.alloc_kawase_uniform_offset(&KawaseBlurUniformData {
                halfpixel: [0.5 / quarter_w as f32, 0.5 / quarter_h as f32],
                offset: (effective_blur_px / 12.0).clamp(0.75, 2.0),
                _pad: 0.0,
            });
            let u = self.alloc_kawase_uniform_offset(&KawaseBlurUniformData {
                halfpixel: [0.5 / eighth_w as f32, 0.5 / eighth_h as f32],
                offset: (effective_blur_px / 10.0).clamp(0.75, 2.0),
                _pad: 0.0,
            });
            (d2, u)
        } else {
            let u = self.alloc_kawase_uniform_offset(&KawaseBlurUniformData {
                halfpixel: [0.5 / quarter_w as f32, 0.5 / quarter_h as f32],
                offset: (effective_blur_px / 6.0).clamp(0.5, 1.8),
                _pad: 0.0,
            });
            (0, u)
        };

        let st = self.shared_backdrop_targets.as_ref().unwrap();

        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: source_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &st.src_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );

        // Pass 1: Full-res -> 1/2-res downsample
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_kawase_down_half"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &st.half_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.backdrop_kawase_down_pipeline);
            pass.set_bind_group(0, &st.src_down_bg, &[down0_off]);
            pass.draw(0..3, 0..1);
        }

        // Pass 2: 1/2-res -> 1/4-res downsample
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_kawase_down_quarter"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &st.quarter_a_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.backdrop_kawase_down_pipeline);
            pass.set_bind_group(0, &st.half_down_bg, &[down1_off]);
            pass.draw(0..3, 0..1);
        }

        if use_eighth {
            // Pass 3: 1/4-res -> 1/8-res downsample
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_kawase_down_eighth"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &st.eighth_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&self.backdrop_kawase_down_pipeline);
                pass.set_bind_group(0, &st.quarter_down_bg, &[down2_off]);
                pass.draw(0..3, 0..1);
            }
            // Pass 4: 1/8-res -> 1/4-res upsample (Dual-Kawase tent)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_kawase_up_quarter_from_eighth"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &st.quarter_blur_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&self.backdrop_kawase_up_pipeline);
                pass.set_bind_group(0, &st.eighth_up_bg, &[up_off]);
                pass.draw(0..3, 0..1);
            }
        } else {
            // Pass 3: 1/4-res -> 1/4-res Dual-Kawase tent smoothing
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_kawase_up_quarter"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &st.quarter_blur_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.backdrop_kawase_up_pipeline);
            pass.set_bind_group(0, &st.quarter_up_bg, &[up_off]);
            pass.draw(0..3, 0..1);
        }

        self.shared_backdrop_cache_key = cache_key;
        false
    }

    /// Composites a single panel's rounded-rectangle vibrancy backdrop from the shared 1/4-res
    /// cached blur texture (or sharp unblurred pixels for color-only panels with `blur == 0`).
    #[allow(clippy::too_many_arguments)]
    pub fn record_shared_backdrop_composite(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        source_texture: &wgpu::Texture,
        target_view: &wgpu::TextureView,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
        bounds: Rect,
        radius: strata_style::types::BorderRadius,
        filter: &strata_style::effects::BackdropFilter,
        clip_rect: Rect,
    ) {
        if filter.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let w = target_w.max(1);
        let h = target_h.max(1);
        let sx = w as f32 / logical_w.max(1.0);
        let sy = h as f32 / logical_h.max(1.0);
        let avg_scale = ((sx + sy) * 0.5).max(0.01);

        let Some(visible) = bounds.intersect(clip_rect) else {
            return;
        };
        let sc_x0 = (visible.x * sx).floor().clamp(0.0, w as f32) as u32;
        let sc_y0 = (visible.y * sy).floor().clamp(0.0, h as f32) as u32;
        let sc_x1 = (visible.max_x() * sx).ceil().clamp(0.0, w as f32) as u32;
        let sc_y1 = (visible.max_y() * sy).ceil().clamp(0.0, h as f32) as u32;
        if sc_x1 <= sc_x0 || sc_y1 <= sc_y0 {
            return;
        }

        let (
            blur_radius_px,
            saturate,
            brightness,
            contrast,
            grayscale,
            invert,
            sepia,
            hue_rotate_deg,
            opacity,
        ) = Self::parse_backdrop_filter_params(filter, avg_scale);

        self.ensure_shared_backdrop_targets(w, h);
        let comp_uni = BackdropCompositeUniformData {
            viewport_px: [w as f32, h as f32],
            _pad0: [0.0, 0.0],
            rect_xywh: [
                bounds.x * sx,
                bounds.y * sy,
                bounds.width * sx,
                bounds.height * sy,
            ],
            radii: [
                radius.top_left * avg_scale,
                radius.top_right * avg_scale,
                radius.bottom_right * avg_scale,
                radius.bottom_left * avg_scale,
            ],
            color_params0: [saturate, brightness, contrast, grayscale],
            color_params1: [invert, sepia, hue_rotate_deg.to_radians(), opacity],
        };
        let comp_off = self.alloc_composite_uniform_offset(&comp_uni);

        let st = self.shared_backdrop_targets.as_ref().unwrap();
        let bg = if blur_radius_px > 0.05 {
            &st.shared_comp_bg
        } else {
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: source_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: sc_x0,
                        y: sc_y0,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &st.src_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: sc_x0,
                        y: sc_y0,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: sc_x1 - sc_x0,
                    height: sc_y1 - sc_y0,
                    depth_or_array_layers: 1,
                },
            );
            &st.src_comp_bg
        };

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("strata_2d_shared_backdrop_composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_scissor_rect(sc_x0, sc_y0, sc_x1 - sc_x0, sc_y1 - sc_y0);
        pass.set_pipeline(&self.backdrop_composite_pipeline);
        pass.set_bind_group(0, bg, &[comp_off]);
        pass.draw(0..3, 0..1);
    }

    /// Records a fullscreen texture blit into `encoder` using a pre-built bind group from
    /// [`Self::create_blit_bind_group`] with zero `queue.submit()`.
    pub fn record_blit_texture_to_view(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_bg: &wgpu::BindGroup,
        target_view: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("strata_2d_backdrop_blit_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.backdrop_blit_pipeline);
        pass.set_bind_group(0, src_bg, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Records a scissored texture blit into `encoder`, optionally clearing the target first or
    /// preserving previously rendered 2D layers outside `scissor` (used to blit cached 3D
    /// viewports in hybrid single-pass GPU 2D+3D compositing).
    pub fn record_blit_texture_to_view_scissored(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_bg: &wgpu::BindGroup,
        target_view: &wgpu::TextureView,
        clear_color: Option<[f32; 4]>,
        scissor: [u32; 4],
    ) {
        if scissor[2] == 0 || scissor[3] == 0 {
            return;
        }
        let load = match clear_color {
            Some(c) => wgpu::LoadOp::Clear(wgpu::Color {
                r: c[0] as f64,
                g: c[1] as f64,
                b: c[2] as f64,
                a: c[3] as f64,
            }),
            None => wgpu::LoadOp::Load,
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("strata_2d_scissored_blit_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
        pass.set_pipeline(&self.backdrop_blit_pipeline);
        pass.set_bind_group(0, src_bg, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Blits `src_view` directly onto `target_view` using a fullscreen triangle pass.
    pub fn blit_texture_to_view(
        &self,
        src_view: &wgpu::TextureView,
        target_view: &wgpu::TextureView,
    ) {
        let bg = self.create_blit_bind_group(src_view);
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_backdrop_blit_encoder"),
            });
        self.record_blit_texture_to_view(&mut enc, &bg, target_view);
        self.queue.submit(Some(enc.finish()));
    }

    fn ensure_offscreen_target(&mut self, w: u32, h: u32) {
        let w = w.max(1);
        let h = h.max(1);
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = w * 4;
        let padded = unpadded.div_ceil(align) * align;

        let recreate = self
            .offscreen
            .as_ref()
            .is_none_or(|o| o.width != w || o.height != h || o.format != self.color_format);
        if recreate {
            let color = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_2d_offscreen_color"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = color.create_view(&Default::default());
            let blit_bg = self.create_blit_bind_group(&view);
            let rb = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strata_2d_offscreen_readback"),
                size: (padded * h) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.offscreen = Some(Offscreen2DTarget {
                width: w,
                height: h,
                format: self.color_format,
                color,
                view,
                blit_bg,
                readback: rb,
                padded_bytes_per_row: padded,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_frame_items_into_offscreen(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Hardware2DFrame,
        w: u32,
        h: u32,
        logical_w: f32,
        logical_h: f32,
        clear_color: Option<[f32; 4]>,
        damage: Option<Rect>,
    ) {
        self.ensure_offscreen_target(w, h);
        self.prepare_backdrop_frame_for_items(frame);
        let target_view = self.offscreen.as_ref().unwrap().view.clone();
        let target_tex = self.offscreen.as_ref().unwrap().color.clone();

        let shared_mode =
            self.backdrop_blur_mode == crate::blur::BackdropBlurMode::SharedQuarterRes;
        let first_blurred_idx = if shared_mode {
            frame.items.iter().position(|it| {
                matches!(it, HardwareRenderItem::BackdropFilter { filter, .. }
                    if filter.operations.iter().any(|op| matches!(op, strata_style::effects::FilterOp::Blur(r) if r.is_finite() && *r > 0.05)))
            })
        } else {
            None
        };
        let effective_blur_px = if first_blurred_idx.is_some() {
            Self::compute_shared_blur_radius_px(frame, w, h, logical_w, logical_h)
        } else {
            0.0
        };
        let prefix_key = first_blurred_idx.map(|first_idx| {
            Self::hash_2d_items_prefix(
                frame,
                first_idx,
                w,
                h,
                self.color_format,
                logical_w,
                logical_h,
                clear_color,
                damage,
                effective_blur_px,
            )
        });
        let cache_key = if damage.is_none() {
            prefix_key
        } else {
            prefix_key.filter(|&k| self.has_matching_shared_backdrop_cache(k, w, h))
        };
        let mut shared_pyramid_ready = false;

        let mut has_drawn = false;
        let mut idx = 0usize;
        let n = frame.items.len();
        while idx < n {
            match &frame.items[idx] {
                HardwareRenderItem::Batch(_) => {
                    let start = idx;
                    while idx < n && matches!(frame.items[idx], HardwareRenderItem::Batch(_)) {
                        idx += 1;
                    }
                    let clear = if !has_drawn { clear_color } else { None };
                    self.record_batch_slice_to_view(
                        encoder,
                        frame,
                        start..idx,
                        &target_view,
                        w,
                        h,
                        logical_w,
                        logical_h,
                        clear,
                        damage,
                    );
                    has_drawn = true;
                }
                HardwareRenderItem::BackdropFilter {
                    bounds,
                    radius,
                    filter,
                    clip_rect,
                } => {
                    let effective_clip = match damage {
                        Some(d) => match clip_rect.intersect(d) {
                            Some(r) => r,
                            None => {
                                idx += 1;
                                continue;
                            }
                        },
                        None => *clip_rect,
                    };
                    if !has_drawn {
                        self.record_batch_slice_to_view(
                            encoder,
                            frame,
                            0..0,
                            &target_view,
                            w,
                            h,
                            logical_w,
                            logical_h,
                            clear_color,
                            damage,
                        );
                        has_drawn = true;
                    }
                    if shared_mode {
                        let needs_blur = filter.operations.iter().any(|op| {
                            matches!(op, strata_style::effects::FilterOp::Blur(r) if r.is_finite() && *r > 0.05)
                        });
                        if needs_blur && !shared_pyramid_ready {
                            self.record_shared_backdrop_blur_pyramid(
                                encoder,
                                &target_tex,
                                w,
                                h,
                                effective_blur_px,
                                cache_key,
                            );
                            shared_pyramid_ready = true;
                        }
                        self.record_shared_backdrop_composite(
                            encoder,
                            &target_tex,
                            &target_view,
                            w,
                            h,
                            logical_w,
                            logical_h,
                            *bounds,
                            *radius,
                            filter,
                            effective_clip,
                        );
                    } else {
                        self.record_backdrop_filter_to_target(
                            encoder,
                            &target_tex,
                            &target_view,
                            w,
                            h,
                            logical_w,
                            logical_h,
                            *bounds,
                            *radius,
                            filter,
                            effective_clip,
                        );
                    }
                    idx += 1;
                }
                _ => {
                    idx += 1;
                }
            }
        }
        if !has_drawn {
            self.record_batch_slice_to_view(
                encoder,
                frame,
                0..0,
                &target_view,
                w,
                h,
                logical_w,
                logical_h,
                clear_color,
                damage,
            );
        }
    }

    /// Compiles `list` with `collector` and renders all 2D GPU batches (`GpuBatch`, `GpuPathBatch`,
    /// `GpuSlugTextPipeline`, [`GpuStencilClipPipeline`] clip masks, and `BackdropFilter` blur/vibrancy
    /// passes) directly into `target_view` in a single `CommandEncoder` and single `queue.submit()`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_display_list_to_view(
        &mut self,
        collector: &mut crate::gpu_pipeline::UnifiedGpuCollector,
        list: &crate::compositor::DisplayList,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        dpr: f32,
        clear_color: Option<[f32; 4]>,
        damage: Option<Rect>,
    ) -> crate::gpu_pipeline::GpuBatchSummary {
        let frame = collector.collect_hardware_frame(list, damage);
        self.prepare_frame(
            &frame,
            collector.viewport_width,
            collector.viewport_height,
            dpr,
        );
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_frame_encoder"),
            });
        if frame.has_backdrop_filters() {
            let w = target_width.max(1);
            let h = target_height.max(1);
            self.record_frame_items_into_offscreen(
                &mut encoder,
                &frame,
                w,
                h,
                collector.viewport_width,
                collector.viewport_height,
                clear_color,
                damage,
            );
            let blit_bg = &self.offscreen.as_ref().unwrap().blit_bg;
            self.record_blit_texture_to_view(&mut encoder, blit_bg, target_view);
        } else {
            self.record_batch_slice_to_view(
                &mut encoder,
                &frame,
                0..frame.items.len(),
                target_view,
                target_width,
                target_height,
                collector.viewport_width,
                collector.viewport_height,
                clear_color,
                damage,
            );
        }
        self.queue.submit(Some(encoder.finish()));
        self.last_frame_submit_count = 1;
        frame.summary
    }

    /// Renders `list` into a reusable hardware offscreen texture and reads back RGBA/BGRA bytes
    /// (matching [`Self::color_format`]) when `readback` is `true`, using a single `CommandEncoder`
    /// and a single `queue.submit()`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_display_list_offscreen(
        &mut self,
        collector: &mut crate::gpu_pipeline::UnifiedGpuCollector,
        list: &crate::compositor::DisplayList,
        width: u32,
        height: u32,
        dpr: f32,
        clear_color: [f32; 4],
        damage: Option<Rect>,
        readback: bool,
    ) -> Result<(crate::gpu_pipeline::GpuBatchSummary, Vec<u8>), String> {
        let frame = collector.collect_hardware_frame(list, damage);
        self.render_hardware_frame_offscreen(
            &frame,
            collector.viewport_width,
            collector.viewport_height,
            width,
            height,
            dpr,
            clear_color,
            damage,
            readback,
        )
    }

    /// Renders a pre-collected [`Hardware2DFrame`] into a reusable hardware offscreen texture and
    /// optionally reads back RGBA/BGRA pixels in a single `CommandEncoder` and single `queue.submit()`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_hardware_frame_offscreen(
        &mut self,
        frame: &Hardware2DFrame,
        logical_w: f32,
        logical_h: f32,
        width: u32,
        height: u32,
        dpr: f32,
        clear_color: [f32; 4],
        damage: Option<Rect>,
        readback: bool,
    ) -> Result<(crate::gpu_pipeline::GpuBatchSummary, Vec<u8>), String> {
        let w = width.max(1);
        let h = height.max(1);
        self.ensure_offscreen_target(w, h);
        self.prepare_frame(frame, logical_w, logical_h, dpr);

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_offscreen_frame_encoder"),
            });
        self.record_frame_items_into_offscreen(
            &mut enc,
            frame,
            w,
            h,
            logical_w,
            logical_h,
            Some(clear_color),
            damage,
        );
        let summary = frame.summary;

        if readback {
            let off = self.offscreen.as_ref().unwrap();
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &off.color,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &off.readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(off.padded_bytes_per_row),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.queue.submit(Some(enc.finish()));
        self.last_frame_submit_count = 1;

        if !readback {
            self.device.poll(wgpu::Maintain::Wait);
            return Ok((summary, Vec::new()));
        }

        let off = self.offscreen.as_ref().unwrap();
        let slice = off.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| format!("2d readback recv error: {e}"))?
            .map_err(|e| format!("2d readback map error: {e:?}"))?;

        let data = slice.get_mapped_range();
        let mut out = vec![0u8; (w * h * 4) as usize];
        let row_len = w as usize * 4;
        for row in 0..h as usize {
            let src_start = row * off.padded_bytes_per_row as usize;
            let dst_start = row * row_len;
            out[dst_start..dst_start + row_len]
                .copy_from_slice(&data[src_start..src_start + row_len]);
        }
        drop(data);
        off.readback.unmap();
        Ok((summary, out))
    }
}

#[cfg(test)]
mod backdrop_prefix_hash_tests {
    use super::*;
    use crate::compositor::{DisplayList, DrawCommand};
    use strata_style::effects::{BackdropFilter, FilterOp};
    use strata_style::types::{BorderRadius, Color};

    #[test]
    fn prefix_hash_ignores_incremental_damage_rect() {
        let mut dl = DisplayList::new();
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 0.0, 200.0, 150.0),
            color: Color::rgb(20, 60, 140),
        });
        dl.push(DrawCommand::PushBackdropFilter {
            bounds: Rect::new(20.0, 20.0, 80.0, 60.0),
            radius: BorderRadius::all(8.0),
            filter: BackdropFilter::new(vec![FilterOp::Blur(12.0)]),
        });
        dl.push(DrawCommand::PopBackdropFilter);
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(24.0, 24.0, 12.0, 12.0),
            color: Color::rgb(255, 80, 80),
        });

        let mut collector = crate::gpu_pipeline::UnifiedGpuCollector::new(200.0, 150.0);
        let frame = collector.collect_hardware_frame(&dl, None);
        let first_idx = frame
            .items
            .iter()
            .position(|it| matches!(it, HardwareRenderItem::BackdropFilter { .. }))
            .expect("backdrop filter item present");

        let k_none = Wgpu2DRenderer::hash_2d_items_prefix(
            &frame,
            first_idx,
            200,
            150,
            wgpu::TextureFormat::Bgra8UnormSrgb,
            200.0,
            150.0,
            Some([0.0, 0.0, 0.0, 1.0]),
            None,
            12.0,
        );
        let k_damaged = Wgpu2DRenderer::hash_2d_items_prefix(
            &frame,
            first_idx,
            200,
            150,
            wgpu::TextureFormat::Bgra8UnormSrgb,
            200.0,
            150.0,
            Some([0.0, 0.0, 0.0, 1.0]),
            Some(Rect::new(24.0, 24.0, 12.0, 12.0)),
            12.0,
        );
        assert_eq!(k_none, k_damaged);
    }

    #[test]
    fn gpu_linear_and_radial_gradients_render_non_blank_pixels() {
        use strata_style::types::ColorStop;

        let instance = wgpu::Instance::default();
        let Ok((_adapter, device, queue)) = crate::gpu_wgpu::request_working_adapter_and_device(
            &instance,
            None,
            "strata_render_gradient_test_device",
        ) else {
            eprintln!("Skipping GPU gradient test: no wgpu adapter available");
            return;
        };
        let mut renderer = Wgpu2DRenderer::from_device(
            Arc::new(device),
            Arc::new(queue),
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let mut dl = DisplayList::new();
        dl.push(DrawCommand::DrawLinearGradient {
            bounds: Rect::new(0.0, 0.0, 64.0, 32.0),
            angle_deg: 90.0,
            stops: vec![
                ColorStop { color: Color::rgb(255, 0, 0), position: Some(0.0) },
                ColorStop { color: Color::rgb(0, 0, 255), position: Some(1.0) },
            ],
            border_radius: BorderRadius::all(0.0),
        });
        dl.push(DrawCommand::DrawRadialGradient {
            bounds: Rect::new(0.0, 32.0, 64.0, 32.0),
            center: (0.5, 0.5),
            stops: vec![
                ColorStop { color: Color::rgb(0, 255, 0), position: Some(0.0) },
                ColorStop { color: Color::rgb(0, 0, 0), position: Some(1.0) },
            ],
            border_radius: BorderRadius::all(0.0),
        });
        let mut collector = crate::gpu_pipeline::UnifiedGpuCollector::new(64.0, 64.0);
        let (_, px) = renderer
            .render_display_list_offscreen(
                &mut collector,
                &dl,
                64,
                64,
                1.0,
                [0.0, 0.0, 0.0, 1.0],
                None,
                true,
            )
            .expect("gpu gradient offscreen render");
        let lin_l = (16 * 64 + 4) * 4;
        let lin_r = (16 * 64 + 60) * 4;
        let rad_c = (48 * 64 + 32) * 4;
        let rad_e = (48 * 64 + 2) * 4;
        assert!(px[lin_l] > 180 && px[lin_l + 2] < 80, "linear left should be red: {:?}", &px[lin_l..lin_l + 4]);
        assert!(px[lin_r + 2] > 180 && px[lin_r] < 80, "linear right should be blue: {:?}", &px[lin_r..lin_r + 4]);
        assert!(px[rad_c + 1] > 180, "radial center should be green: {:?}", &px[rad_c..rad_c + 4]);
        assert!(px[rad_e + 1] < 60, "radial edge should be dark: {:?}", &px[rad_e..rad_e + 4]);
    }
}
