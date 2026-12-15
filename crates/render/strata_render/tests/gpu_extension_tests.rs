#![cfg(feature = "wgpu-backend")]

//! Verifies the low-level [`GpuSceneExtension`] hooks run in order inside the renderer frame,
//! that the opaque-depth snapshot is readable in the water pass, and that extension draws land
//! in the final image. Skips gracefully on machines without a usable wgpu adapter.

use std::sync::{Arc, Mutex};

use strata_render::gpu_wgpu::Wgpu3DRenderer;
use strata_render::scene3d::{RetainedCameraUniforms, RetainedScene3D, Scene3D};
use strata_render::wgpu;
use strata_render::{GpuExtensionFrameCtx, GpuSceneExtension};

const SHADER: &str = r#"
@group(0) @binding(0) var scene_depth: texture_depth_2d;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.5, 1.0);
}

@fragment
fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let d = textureLoad(scene_depth, vec2<i32>(p.xy), 0);
    // Empty scene: opaque depth is the cleared 1.0 -> yellow; anything else -> blue.
    if (d >= 0.999) { return vec4<f32>(1.0, 1.0, 0.0, 1.0); }
    return vec4<f32>(0.0, 0.0, 1.0, 1.0);
}
"#;

struct Probe {
    log: Arc<Mutex<Vec<&'static str>>>,
    pipeline: Option<wgpu::RenderPipeline>,
    layout: Option<wgpu::BindGroupLayout>,
    saw_depth: Arc<Mutex<bool>>,
}

impl GpuSceneExtension for Probe {
    fn label(&self) -> &str {
        "probe"
    }

    fn is_animating(&self) -> bool {
        true
    }

    fn encode_compute(
        &mut self,
        ctx: &GpuExtensionFrameCtx<'_>,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        self.log.lock().unwrap().push("compute");
        if self.pipeline.is_none() {
            let module = ctx
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("probe"),
                    source: wgpu::ShaderSource::Wgsl(SHADER.into()),
                });
            let layout = ctx
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("probe_bgl"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    }],
                });
            let pl = ctx
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("probe_pl"),
                    bind_group_layouts: &[&layout],
                    push_constant_ranges: &[],
                });
            self.pipeline = Some(ctx.device.create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("probe_pipeline"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: ctx.color_format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: ctx.depth_format,
                        depth_write_enabled: false,
                        depth_compare: wgpu::CompareFunction::Always,
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState::default(),
                    multiview: None,
                    cache: None,
                },
            ));
            self.layout = Some(layout);
        }
        let _ = encoder;
    }

    fn render_water(&mut self, ctx: &GpuExtensionFrameCtx<'_>, pass: &mut wgpu::RenderPass<'_>) {
        self.log.lock().unwrap().push("water");
        let (Some(pipeline), Some(layout), Some(depth)) =
            (&self.pipeline, &self.layout, ctx.scene_depth_view)
        else {
            return;
        };
        *self.saw_depth.lock().unwrap() = true;
        let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probe_bg"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(depth),
            }],
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }

    fn render_transparent(
        &mut self,
        _ctx: &GpuExtensionFrameCtx<'_>,
        _pass: &mut wgpu::RenderPass<'_>,
    ) {
        self.log.lock().unwrap().push("transparent");
    }
}

#[test]
fn extension_hooks_run_in_order_and_draw_with_readable_depth() {
    let mut renderer = match Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("skipping GPU extension test (no adapter): {e}");
            return;
        }
    };
    let retained = RetainedScene3D::new(RetainedCameraUniforms::default());
    let log = Arc::new(Mutex::new(Vec::new()));
    let saw_depth = Arc::new(Mutex::new(false));
    retained.attach_gpu_extension(Arc::new(Mutex::new(Probe {
        log: log.clone(),
        pipeline: None,
        layout: None,
        saw_depth: saw_depth.clone(),
    })));
    assert!(retained.has_gpu_extensions());
    assert!(retained.gpu_extensions_animating());

    let scene = Scene3D::new().with_retained_handle(retained.clone());
    // Frame 1 compiles the probe pipeline during compute and has no depth copy yet in ctx for
    // compute, but the water pass already sees the freshly copied snapshot.
    let pixels = renderer
        .render_offscreen(&scene, 32, 32, true, true)
        .expect("offscreen render");
    let order = log.lock().unwrap().clone();
    assert_eq!(order, vec!["compute", "water", "transparent"]);
    assert!(
        *saw_depth.lock().unwrap(),
        "water pass must see scene depth"
    );

    let idx = ((16 * 32 + 16) * 4) as usize;
    let px = &pixels[idx..idx + 4];
    assert!(
        px[1] > 200 && ((px[0] < 50 && px[2] > 200) || (px[0] > 200 && px[2] < 50)),
        "extension output must be yellow (empty opaque depth), got {px:?}"
    );

    retained.clear_gpu_extensions();
    assert!(!retained.has_gpu_extensions());
}

const OPAQUE_DEPTH_SHADER: &str = r#"
@vertex
fn vs_opaque(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    // Write a solid opaque triangle at depth z = 0.25 across the entire target.
    return vec4<f32>(uv * 2.0 - 1.0, 0.25, 1.0);
}

@fragment
fn fs_opaque() -> @location(0) vec4<f32> {
    return vec4<f32>(0.2, 0.8, 0.2, 1.0);
}
"#;

struct OpaqueAndShadowProbe {
    log: Arc<Mutex<Vec<&'static str>>>,
    opaque_pipeline: Option<(u32, wgpu::RenderPipeline)>,
    water_pipeline: Option<(u32, wgpu::RenderPipeline)>,
    water_layout: Option<wgpu::BindGroupLayout>,
}

impl GpuSceneExtension for OpaqueAndShadowProbe {
    fn casts_shadows(&self) -> bool {
        true
    }

    fn is_animating(&self) -> bool {
        true
    }

    fn encode_compute(
        &mut self,
        ctx: &GpuExtensionFrameCtx<'_>,
        _encoder: &mut wgpu::CommandEncoder,
    ) {
        self.log.lock().unwrap().push("compute");
        let sc = ctx.sample_count;
        if self.opaque_pipeline.as_ref().map(|(s, _)| *s) != Some(sc) {
            let module = ctx
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("opaque_probe"),
                    source: wgpu::ShaderSource::Wgsl(OPAQUE_DEPTH_SHADER.into()),
                });
            let pl = ctx
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("opaque_probe_pl"),
                    bind_group_layouts: &[],
                    push_constant_ranges: &[],
                });
            let pipeline = ctx
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("opaque_probe_pipeline"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs_opaque"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs_opaque"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: ctx.color_format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: ctx.depth_format,
                        depth_write_enabled: true,
                        depth_compare: wgpu::CompareFunction::LessEqual,
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState {
                        count: sc,
                        mask: !0,
                        alpha_to_coverage_enabled: false,
                    },
                    multiview: None,
                    cache: None,
                });
            self.opaque_pipeline = Some((sc, pipeline));
        }
        if self.water_pipeline.as_ref().map(|(s, _)| *s) != Some(sc) {
            let module = ctx
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("water_probe_msaa"),
                    source: wgpu::ShaderSource::Wgsl(SHADER.into()),
                });
            let layout = ctx
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("water_probe_bgl"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    }],
                });
            let pl = ctx
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("water_probe_pl"),
                    bind_group_layouts: &[&layout],
                    push_constant_ranges: &[],
                });
            let pipeline = ctx
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("water_probe_pipeline"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: ctx.color_format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: ctx.depth_format,
                        depth_write_enabled: false,
                        depth_compare: wgpu::CompareFunction::Always,
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState {
                        count: sc,
                        mask: !0,
                        alpha_to_coverage_enabled: false,
                    },
                    multiview: None,
                    cache: None,
                });
            self.water_pipeline = Some((sc, pipeline));
            self.water_layout = Some(layout);
        }
    }

    fn render_shadow(
        &mut self,
        ctx: &strata_render::GpuExtensionShadowCtx<'_>,
        _pass: &mut wgpu::RenderPass<'_>,
    ) {
        assert!(ctx.shadow_map_size >= 512);
        self.log.lock().unwrap().push("shadow");
    }

    fn render_opaque(&mut self, ctx: &GpuExtensionFrameCtx<'_>, pass: &mut wgpu::RenderPass<'_>) {
        assert!(
            ctx.scene_depth_view.is_none(),
            "opaque pass runs before depth snapshot"
        );
        self.log.lock().unwrap().push("opaque");
        if let Some((_, ref pl)) = self.opaque_pipeline {
            pass.set_pipeline(pl);
            pass.draw(0..3, 0..1);
        }
    }

    fn render_water(&mut self, ctx: &GpuExtensionFrameCtx<'_>, pass: &mut wgpu::RenderPass<'_>) {
        self.log.lock().unwrap().push("water");
        let (Some((_, pl)), Some(layout), Some(depth)) = (
            &self.water_pipeline,
            &self.water_layout,
            ctx.scene_depth_view,
        ) else {
            return;
        };
        let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water_probe_bg"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(depth),
            }],
        });
        pass.set_pipeline(pl);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }

    fn render_transparent(
        &mut self,
        _ctx: &GpuExtensionFrameCtx<'_>,
        _pass: &mut wgpu::RenderPass<'_>,
    ) {
        self.log.lock().unwrap().push("transparent");
    }
}

#[test]
fn extension_render_shadow_and_render_opaque_populate_depth_snapshot_including_msaa4() {
    let mut renderer = match Wgpu3DRenderer::new_headless_rgba8() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("skipping GPU opaque/shadow extension test (no adapter): {e}");
            return;
        }
    };
    let cam = RetainedCameraUniforms {
        eye_ecef: [0.0, 20.0, 20.0],
        sun_dir: [0.3, 0.9, 0.31622776],
        local_25d_blend: 1.0,
        terrain_25d_shadows: 1.0,
        shadow_map_size: 512,
        ..Default::default()
    };

    let retained = RetainedScene3D::new(cam);
    let log = Arc::new(Mutex::new(Vec::new()));
    retained.attach_gpu_extension(Arc::new(Mutex::new(OpaqueAndShadowProbe {
        log: log.clone(),
        opaque_pipeline: None,
        water_pipeline: None,
        water_layout: None,
    })));
    let scene = Scene3D::new().with_retained_handle(retained.clone());

    // 1. Run with sample_count = 1
    let pixels_1x = renderer
        .render_offscreen(&scene, 32, 32, true, true)
        .expect("1x offscreen render");
    assert_eq!(
        *log.lock().unwrap(),
        vec!["compute", "shadow", "opaque", "water", "transparent"]
    );
    let center = ((16 * 32 + 16) * 4) as usize;
    let px = &pixels_1x[center..center + 4];
    // Because `render_opaque` wrote z = 0.25 into depth BEFORE snapshot, `render_water` reads d < 0.999 -> blue!
    assert!(
        px[2] > 200 && px[0] < 30 && px[1] < 30,
        "1x water pass must observe opaque-pass depth (blue), got {px:?}"
    );

    // 2. Switch to 4x MSAA and verify MSAA depth resolve + extension sample_count parity!
    log.lock().unwrap().clear();
    let effective = renderer.set_sample_count(4);
    let pixels_msaa = renderer
        .render_offscreen(&scene, 32, 32, true, true)
        .expect("msaa offscreen render");
    assert_eq!(
        *log.lock().unwrap(),
        vec!["compute", "shadow", "opaque", "water", "transparent"]
    );
    let px_msaa = &pixels_msaa[center..center + 4];
    assert!(
        px_msaa[2] > 200 && px_msaa[0] < 30 && px_msaa[1] < 30,
        "{effective}x MSAA water pass must observe resolved opaque-pass depth (blue), got {px_msaa:?}"
    );
}

#[test]
fn retained_line_batch_material_shader_and_scene_overlay_render_in_wgpu() {
    use strata_render::camera64::DVec3;
    use strata_render::overlay3d::{MarkerKind, Overlay3D, OverlayPrimitive};
    use strata_render::scene3d::{
        Background3D, Camera3D, Geometry3D, Material3D, Mesh3D, RetainedLineBatch,
        RetainedLineVertex, ShaderSource,
    };
    use strata_style::Color;

    let mut renderer = match Wgpu3DRenderer::new_headless_rgba8() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("skipping GPU line/shader/overlay test (no adapter): {e}");
            return;
        }
    };

    // 1. RetainedLineBatch horizontal bright-green line across the center of the viewport
    let cam = RetainedCameraUniforms {
        eye_ecef: [0.0, 0.0, 5.0],
        view_proj_rte: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, -0.1, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        background: Background3D::Solid(Color::rgba(0, 0, 0, 255)),
        ..Default::default()
    };
    let retained = RetainedScene3D::new(cam);
    retained.update_line_batches(Arc::new(vec![RetainedLineBatch {
        id: 1,
        revision: 1,
        anchor_ecef: [0.0, 0.0, 0.0],
        vertices: Arc::new(vec![
            RetainedLineVertex::new([-0.9, 0.0, 0.0], [0.0, 1.0, 0.0, 1.0]),
            RetainedLineVertex::new([0.9, 0.0, 0.0], [0.0, 1.0, 0.0, 1.0]),
        ]),
        depth_test: false,
        opaque: false,
    }]));
    let line_scene = Scene3D::new().with_retained_handle(retained);
    let line_px = renderer
        .render_offscreen(&line_scene, 64, 64, true, true)
        .expect("line batch offscreen render");
    let green_hits = line_px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[1] > 200 && p[0] < 40 && p[2] < 40)
        .count();
    assert!(
        green_hits >= 20,
        "RetainedLineBatch must rasterize bright green line pixels, got {green_hits}"
    );

    // 2. Material3D::Shader custom WGSL fragment output + Scene3D::overlay
    let mut uniforms = std::collections::BTreeMap::new();
    uniforms.insert("r_channel".to_string(), 0.95);
    let custom_mat = Material3D::Shader {
        vertex_shader: None,
        fragment_shader: Some(ShaderSource::Wgsl(
            r#"
            @fragment
            fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
                return vec4<f32>(u_shader.custom_f32[0].x, 0.05, 0.85, 1.0);
            }
            "#
            .to_string(),
        )),
        glsl_fragment: None,
        uniforms,
    };
    let mut overlay = Overlay3D::new();
    overlay.push(OverlayPrimitive::Marker {
        anchor: DVec3::new(0.0, 0.0, 0.0),
        kind: MarkerKind::Square,
        color: Color::rgba(0, 255, 255, 255),
        size: 10.0,
    });
    let mut shader_scene = Scene3D::new()
        .with_background(Background3D::Solid(Color::rgba(0, 0, 0, 255)))
        .with_msaa_samples(4)
        .with_overlay(overlay);
    shader_scene.camera = Camera3D::Perspective {
        fov_horizontal_deg: 60.0,
        near: 0.1,
        far: 100.0,
        position: [0.0, 0.0, 3.0],
        target: [0.0, 0.0, 0.0],
    };
    shader_scene.add_mesh(Mesh3D::new(
        Geometry3D::Box {
            width: 2.5,
            height: 2.5,
            depth: 0.5,
        },
        custom_mat,
    ));

    let out_px = renderer
        .render_offscreen(&shader_scene, 64, 64, true, true)
        .expect("custom shader + overlay + MSAA4 offscreen render");
    // Center pixel must show the cyan Overlay3D square marker drawn on top of the 3D geometry!
    let c_idx = ((32 * 64 + 32) * 4) as usize;
    let c_px = &out_px[c_idx..c_idx + 4];
    assert!(
        c_px[1] > 200 && c_px[2] > 200 && c_px[0] < 50,
        "Scene3D::overlay cyan marker must composite at center, got {c_px:?}"
    );
    // Off-center plane pixel (e.g. (20, 20)) must show the custom WGSL magenta output (R ~ 242, G ~ 13, B ~ 217)!
    let s_idx = ((20 * 64 + 20) * 4) as usize;
    let s_px = &out_px[s_idx..s_idx + 4];
    assert!(
        s_px[0] > 200 && s_px[1] < 40 && s_px[2] > 180,
        "Material3D::Shader custom WGSL output must appear on plane, got {s_px:?}"
    );

    // 3. Invalid WGSL must NOT crash and must fall back cleanly to PBR
    let mut broken_scene =
        Scene3D::new().with_background(Background3D::Solid(Color::rgba(0, 0, 0, 255)));
    broken_scene.camera = shader_scene.camera.clone();
    broken_scene.add_mesh(Mesh3D::new(
        Geometry3D::Box {
            width: 1.5,
            height: 1.5,
            depth: 1.5,
        },
        Material3D::Shader {
            vertex_shader: None,
            fragment_shader: Some(ShaderSource::Wgsl("not valid wgsl @@@".to_string())),
            glsl_fragment: None,
            uniforms: Default::default(),
        },
    ));
    let fallback_px = renderer
        .render_offscreen(&broken_scene, 32, 32, true, true)
        .expect("invalid WGSL must gracefully fall back to PBR");
    let fb_c = ((16 * 32 + 16) * 4) as usize;
    assert!(
        fallback_px[fb_c] > 30 || fallback_px[fb_c + 1] > 30 || fallback_px[fb_c + 2] > 30,
        "invalid WGSL must fall back to PBR box render, got {:?}",
        &fallback_px[fb_c..fb_c + 4]
    );
}

#[test]
fn multi_device_extension_receives_distinct_keys_and_prunes_dropped_renderers() {
    use std::collections::HashMap;
    use strata_render::GpuDeviceKey;

    let mut renderer_a = match Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("skipping multi-device GPU extension test (no adapter): {e}");
            return;
        }
    };
    let mut renderer_b = match Wgpu3DRenderer::new_headless_rgba8() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("skipping multi-device GPU extension test (no second adapter): {e}");
            return;
        }
    };
    assert_ne!(renderer_a.device_key(), renderer_b.device_key());
    assert!(renderer_a.device_key().is_alive());
    assert!(renderer_b.device_key().is_alive());

    struct PerDeviceState {
        key: GpuDeviceKey,
        pipeline: wgpu::RenderPipeline,
        layout: wgpu::BindGroupLayout,
        draws: usize,
    }
    struct MultiDeviceProbe {
        devices: HashMap<u64, PerDeviceState>,
    }
    impl GpuSceneExtension for MultiDeviceProbe {
        fn is_animating(&self) -> bool {
            true
        }

        fn encode_compute(
            &mut self,
            ctx: &GpuExtensionFrameCtx<'_>,
            _encoder: &mut wgpu::CommandEncoder,
        ) {
            self.devices.retain(|_, s| s.key.is_alive());
            let dev_id = ctx.device_id();
            self.devices.entry(dev_id).or_insert_with(|| {
                let module = ctx
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("multi_dev_probe"),
                        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
                    });
                let layout =
                    ctx.device
                        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                            label: Some("multi_dev_probe_bgl"),
                            entries: &[wgpu::BindGroupLayoutEntry {
                                binding: 0,
                                visibility: wgpu::ShaderStages::FRAGMENT,
                                ty: wgpu::BindingType::Texture {
                                    sample_type: wgpu::TextureSampleType::Depth,
                                    view_dimension: wgpu::TextureViewDimension::D2,
                                    multisampled: false,
                                },
                                count: None,
                            }],
                        });
                let pl = ctx
                    .device
                    .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("multi_dev_probe_pl"),
                        bind_group_layouts: &[&layout],
                        push_constant_ranges: &[],
                    });
                let pipeline = ctx
                    .device
                    .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("multi_dev_probe_pipeline"),
                        layout: Some(&pl),
                        vertex: wgpu::VertexState {
                            module: &module,
                            entry_point: Some("vs"),
                            compilation_options: Default::default(),
                            buffers: &[],
                        },
                        fragment: Some(wgpu::FragmentState {
                            module: &module,
                            entry_point: Some("fs"),
                            compilation_options: Default::default(),
                            targets: &[Some(wgpu::ColorTargetState {
                                format: ctx.color_format,
                                blend: None,
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
                        }),
                        primitive: wgpu::PrimitiveState::default(),
                        depth_stencil: Some(wgpu::DepthStencilState {
                            format: ctx.depth_format,
                            depth_write_enabled: false,
                            depth_compare: wgpu::CompareFunction::Always,
                            stencil: Default::default(),
                            bias: Default::default(),
                        }),
                        multisample: wgpu::MultisampleState {
                            count: ctx.sample_count.max(1),
                            ..Default::default()
                        },
                        multiview: None,
                        cache: None,
                    });
                PerDeviceState {
                    key: ctx.device_key.clone(),
                    pipeline,
                    layout,
                    draws: 0,
                }
            });
        }

        fn render_water(
            &mut self,
            ctx: &GpuExtensionFrameCtx<'_>,
            pass: &mut wgpu::RenderPass<'_>,
        ) {
            let Some(dev) = self.devices.get_mut(&ctx.device_id()) else {
                return;
            };
            let Some(depth) = ctx.scene_depth_view else {
                return;
            };
            let bg = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("multi_dev_probe_bg"),
                layout: &dev.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(depth),
                }],
            });
            pass.set_pipeline(&dev.pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
            dev.draws += 1;
        }
    }

    let retained = RetainedScene3D::new(RetainedCameraUniforms::default());
    let probe = Arc::new(Mutex::new(MultiDeviceProbe {
        devices: HashMap::new(),
    }));
    retained.attach_gpu_extension(probe.clone());
    let scene = Scene3D::new().with_retained_handle(retained);

    let key_a = renderer_a.device_key();
    let key_b = renderer_b.device_key();

    // Frame 1 on Device A
    let px_a1 = renderer_a
        .render_offscreen(&scene, 24, 24, true, true)
        .expect("Device A frame 1");
    assert_eq!(px_a1.len(), 24 * 24 * 4);
    assert_eq!(probe.lock().unwrap().devices.len(), 1);

    // Frame 1 on Device B (simulating offscreen screenshot / PDF / second window)
    let px_b1 = renderer_b
        .render_offscreen(&scene, 24, 24, true, true)
        .expect("Device B frame 1");
    assert_eq!(px_b1.len(), 24 * 24 * 4);
    assert_eq!(probe.lock().unwrap().devices.len(), 2);

    // Drop Device B; its liveness sentinel flips immediately and Device A's next frame prunes it.
    drop(renderer_b);
    assert!(!key_b.is_alive());
    assert!(key_a.is_alive());

    let px_a2 = renderer_a
        .render_offscreen(&scene, 24, 24, true, true)
        .expect("Device A frame 2 after Device B drop");
    assert_eq!(px_a2.len(), 24 * 24 * 4);
    let guard = probe.lock().unwrap();
    assert_eq!(
        guard.devices.len(),
        1,
        "dropped secondary device must be pruned automatically"
    );
    assert_eq!(
        guard.devices.get(&key_a.id()).map(|s| s.draws),
        Some(2),
        "primary device cache must survive untouched without thrashing"
    );
}

#[test]
fn msaa4_hybrid_preserving_color_never_clobbers_2d_outside_viewport_single_and_ext_pass() {
    use strata_layout::Rect;
    use strata_render::scene3d::Background3D;
    use strata_render::{DisplayList, DrawCommand, UnifiedGpuCollector, Wgpu2DRenderer};
    use strata_style::Color;

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let Some(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
    else {
        return;
    };
    let format = wgpu::TextureFormat::Rgba8Unorm;
    if !Wgpu3DRenderer::adapter_supports_msaa_4x(&adapter, format) {
        return;
    }
    let Ok((device_raw, queue_raw)) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
    else {
        return;
    };
    let device = Arc::new(device_raw);
    let queue = Arc::new(queue_raw);
    let mut renderer_3d = Wgpu3DRenderer::from_device(Arc::clone(&device), Arc::clone(&queue), format);
    renderer_3d.set_supports_msaa_4x(true);
    assert_eq!(renderer_3d.set_sample_count(4), 4);
    let mut renderer_2d = Wgpu2DRenderer::from_device(Arc::clone(&device), Arc::clone(&queue), format);

    let (w, h) = (200u32, 120u32);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hybrid_msaa4_test_target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target.create_view(&Default::default());

    let padded_bpr = (w * 4).div_ceil(256) * 256;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("hybrid_msaa4_test_readback"),
        size: (padded_bpr * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    // Build a 2D DisplayList painting a bright magenta UI frame across the full 200x120 target.
    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(0.0, 0.0, w as f32, h as f32),
        color: Color::rgb(220, 40, 180),
    });
    let mut collector = UnifiedGpuCollector::new(w as f32, h as f32);
    let hw_frame = collector.collect_hardware_frame(&dl, None);
    assert_ne!(hw_frame.frame_id, 0);

    // Helper: run hybrid 2D + 4x MSAA 3D sub-viewport [50, 20, 100, 80] and read back RGBA.
    let mut run_hybrid = |scene: &Scene3D| -> (Vec<u8>, u64) {
        renderer_2d.prepare_frame(&hw_frame, w as f32, h as f32, 1.0);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("hybrid_msaa4_test_enc"),
        });
        renderer_2d.record_batch_slice_to_view(
            &mut encoder,
            &hw_frame,
            0..hw_frame.items.len(),
            &target_view,
            w,
            h,
            w as f32,
            h as f32,
            Some([0.0, 0.0, 0.0, 1.0]),
            None,
        );
        let ts = renderer_3d.record_scene_preserving_color_to_view(
            &mut encoder,
            scene,
            &target_view,
            w,
            h,
            Some([50.0, 20.0, 100.0, 80.0]),
            false,
        );
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));
        renderer_3d.finish_timestamp_slot(ts);

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();
        let mapped = slice.get_mapped_range();
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            let src_row = &mapped[y * padded_bpr as usize..y * padded_bpr as usize + (w * 4) as usize];
            out[y * (w * 4) as usize..(y + 1) * (w * 4) as usize].copy_from_slice(src_row);
        }
        drop(mapped);
        readback.unmap();
        (out, renderer_2d.vram_reuse_hits())
    };

    let check_pixels = |rgba: &[u8], label: &str| {
        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * w as usize + x) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        };
        // Inside 3D viewport [50..150, 20..100]: must show teal 3D background (~20, 180, 170)
        let inside = px(100, 60);
        assert!(
            inside[0] < 40 && inside[1] > 150 && inside[2] > 140,
            "{label}: center of 3D viewport must show teal 3D scene, got {inside:?}"
        );
        // Outside 3D viewport on all 4 sides: must preserve 2D magenta (220, 40, 180)!
        for &(x, y, side) in &[
            (10, 60, "left"),
            (190, 60, "right"),
            (100, 5, "top"),
            (100, 115, "bottom"),
        ] {
            let p = px(x, y);
            assert!(
                p[0] > 200 && p[1] < 60 && p[2] > 160,
                "{label}: 2D UI pixel on {side} border ({x},{y}) was clobbered by 4x MSAA resolve, got {p:?}"
            );
        }
    };

    // Case A: Standard single-pass 4x MSAA scene (no extensions)
    let scene_single = Scene3D::new()
        .with_background(Background3D::Solid(Color::rgba(20, 180, 170, 255)))
        .with_msaa_samples(4);
    let (rgba_single, hits_a) = run_hybrid(&scene_single);
    check_pixels(&rgba_single, "MSAA4 single-pass");
    assert_eq!(hits_a, 0);

    // Case B: ext_active multi-pass 4x MSAA scene (opaque -> MSAA depth resolve -> water/transparent)
    struct NoopExt;
    impl GpuSceneExtension for NoopExt {}
    let retained = RetainedScene3D::new(RetainedCameraUniforms {
        background: Background3D::Solid(Color::rgba(20, 180, 170, 255)),
        ..Default::default()
    });
    retained.attach_gpu_extension(Arc::new(Mutex::new(NoopExt)));
    let scene_ext = Scene3D::new()
        .with_retained_handle(retained)
        .with_msaa_samples(4);

    let (rgba_ext, hits_b) = run_hybrid(&scene_ext);
    check_pixels(&rgba_ext, "MSAA4 ext_active multi-pass");
    // Replaying the same Hardware2DFrame on the second pass must hit Wgpu2DRenderer's VRAM reuse cache!
    assert_eq!(
        hits_b,
        1,
        "Replaying cached Hardware2DFrame must skip 2D VRAM re-uploads"
    );
}

