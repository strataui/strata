use super::layouts::{
    build_2d_pipeline, create_growable_buffer, create_static_vertex_buffer,
    make_gradient_instance_layout, make_image_instance_layout, make_path_instance_layout,
    make_quad_instance_layout, make_slug_instance_layout, make_unit_vertex_layout,
    quad_vertex_bytes,
};
use super::stencil::GpuStencilClipPipeline;
use super::types::Wgpu2DRenderer;
use super::{
    WGSL_BACKDROP_BLIT_SHADER, WGSL_BACKDROP_BLUR_SHADER, WGSL_BACKDROP_COMPOSITE_SHADER,
    WGSL_DUAL_KAWASE_DOWNSAMPLE_SHADER, WGSL_DUAL_KAWASE_UPSAMPLE_SHADER, WGSL_IMAGE_QUAD_SHADER,
};
use crate::gpu_pipeline::{
    GpuUniforms, QUAD_VERTICES, SIGNED_QUAD_VERTICES, WGSL_ANALYTICAL_QUAD_SHADER,
    WGSL_GRADIENT_QUAD_SHADER,
};
use std::sync::Arc;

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

        let image_inst_layout = make_image_instance_layout();
        let image_unit_layout = make_unit_vertex_layout();
        let image_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_2d_image_pl"),
            bind_group_layouts: &[
                stencil_clip_pipeline.uniform_bind_group_layout(),
                &backdrop_blit_bgl,
            ],
            push_constant_ranges: &[],
        });
        let image_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_image_quad_wgsl"),
            source: wgpu::ShaderSource::Wgsl(WGSL_IMAGE_QUAD_SHADER.into()),
        });
        let image_pipeline = build_2d_pipeline(
            &device,
            "strata_2d_image_pipeline",
            &image_pl,
            &image_shader,
            &[image_unit_layout.clone(), image_inst_layout.clone()],
            color_format,
            wgpu::BlendState::ALPHA_BLENDING,
            None,
        );
        let image_l1 = build_2d_pipeline(
            &device,
            "strata_2d_image_stenciled_pipeline",
            &image_pl,
            &image_shader,
            &[image_unit_layout, image_inst_layout],
            color_format,
            wgpu::BlendState::ALPHA_BLENDING,
            Some(1),
        );
        let image_stenciled = [Some(image_l1), None, None, None, None, None, None, None];
        let (image_ibuf, image_ibuf_cap_bytes) = create_growable_buffer(
            &device,
            "strata_2d_image_instances",
            1024,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );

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
            image_shader,
            image_pl,
            image_pipeline,
            image_stenciled,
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
            image_ibuf,
            image_ibuf_cap_bytes,
            image_cache: std::collections::HashMap::new(),
            image_cache_tick: 0,
            last_image_keys: Vec::new(),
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
}
