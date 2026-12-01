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
    assert!(*saw_depth.lock().unwrap(), "water pass must see scene depth");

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
        let (Some((_, pl)), Some(layout), Some(depth)) =
            (&self.water_pipeline, &self.water_layout, ctx.scene_depth_view)
        else {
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
    let mut broken_scene = Scene3D::new().with_background(Background3D::Solid(Color::rgba(0, 0, 0, 255)));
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
