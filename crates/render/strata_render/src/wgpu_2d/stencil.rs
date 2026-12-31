use super::MAX_STENCIL_LAYERS;
use crate::gpu_pipeline::{GpuClipVertex, WGSL_STENCIL_CLIP_SHADER};
use std::ops::Range;

/// Uniform layout shared across `WGSL_ANALYTICAL_QUAD_SHADER`, `WGSL_STENCIL_CLIP_SHADER`,
/// `WGSL_ANALYTICAL_PATH_RASTER_SHADER`, and `WGSL_SLUG_FONT_SHADER` (first vec2 is `viewport_size`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(super) struct Gpu2DUniformData {
    pub(super) viewport_size: [f32; 2],
    pub(super) dpr: f32,
    pub(super) _pad: f32,
}

impl Gpu2DUniformData {
    #[inline]
    pub(super) fn as_bytes(&self) -> &[u8] {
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
    pub(super) uniform_bgl: wgpu::BindGroupLayout,
    pub(super) pipeline_layout: wgpu::PipelineLayout,
    pub(super) shader: wgpu::ShaderModule,
    pub(super) color_format: wgpu::TextureFormat,
    pub(super) invert_bit_pipelines: [wgpu::RenderPipeline; MAX_STENCIL_LAYERS],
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
    pub(super) fn record_mask<'pass>(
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

pub(super) struct StencilDepthTarget {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) _texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
}

pub(super) struct Offscreen2DTarget {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) format: wgpu::TextureFormat,
    pub(super) color: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) blit_bg: wgpu::BindGroup,
    pub(super) readback: wgpu::Buffer,
    pub(super) padded_bytes_per_row: u32,
}
