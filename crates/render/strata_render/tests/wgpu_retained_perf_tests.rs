#![cfg(feature = "wgpu-backend")]

//! Offscreen wgpu 3D renderer correctness & 1,000-frame 1440x900 throughput test.

use std::sync::Arc;
use std::time::Instant;

use strata_render::gpu_wgpu::Wgpu3DRenderer;
use strata_render::scene3d::{
    Background3D, RetainedCameraUniforms, RetainedGeoInstance, RetainedMeshAsset, RetainedScene3D,
    RetainedTerrainFrame, RetainedTileInstance, RetainedTileMesh, RetainedTileTexture,
    RteTileVertex, Scene3D, TileKeyId,
};
use strata_style::Color;

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3(a: [f64; 3]) -> [f64; 3] {
    let len = dot3(a, a).sqrt().max(1e-12);
    [a[0] / len, a[1] / len, a[2] / len]
}

fn mul_mat4_col(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] =
                a[0][r] * b[c][0] + a[1][r] * b[c][1] + a[2][r] * b[c][2] + a[3][r] * b[c][3];
        }
    }
    out
}

fn camera_uniforms(
    eye: [f64; 3],
    aim: [f64; 3],
    width: u32,
    height: u32,
) -> RetainedCameraUniforms {
    let fwd = norm3(sub3(aim, eye));
    let right = norm3(cross3(fwd, [0.0, 1.0, 0.0]));
    let up = norm3(cross3(right, fwd));

    let view_rot = [
        [right[0] as f32, up[0] as f32, -fwd[0] as f32, 0.0],
        [right[1] as f32, up[1] as f32, -fwd[1] as f32, 0.0],
        [right[2] as f32, up[2] as f32, -fwd[2] as f32, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    let aspect = (width as f64) / (height.max(1) as f64);
    let f = 1.0 / (45.0_f64.to_radians() * 0.5).tan();
    let near = 1.0_f64;
    let far = 5_000.0_f64;
    let range_inv = 1.0 / (near - far);
    let proj = [
        [(f / aspect) as f32, 0.0, 0.0, 0.0],
        [0.0, f as f32, 0.0, 0.0],
        [0.0, 0.0, (far * range_inv) as f32, -1.0],
        [0.0, 0.0, (near * far * range_inv) as f32, 0.0],
    ];

    RetainedCameraUniforms {
        proj,
        view_rot,
        view_proj_rte: mul_mat4_col(&proj, &view_rot),
        eye_ecef: eye,
        sun_dir: [0.4, 0.5, 0.77],
        sun_color: [1.0, 0.98, 0.94],
        ambient_color: [0.25, 0.28, 0.32],
        background: Background3D::VerticalGradient {
            top: Color::rgba(16, 28, 48, 255),
            bottom: Color::rgba(92, 136, 184, 255),
        },
        near: near as f32,
        far: far as f32,
        ..Default::default()
    }
}

fn build_retained_grid_frame(width: u32, height: u32) -> RetainedTerrainFrame {
    let grid_res = 9u32;
    let tile_span = 40.0f32;
    let mut meshes = Vec::new();
    let mut textures = Vec::new();
    let mut instances = Vec::new();

    for ty in 0..4u32 {
        for tx in 0..4u32 {
            let id = (ty * 4 + tx + 1) as u64;
            let key = TileKeyId::new(2, tx, ty, 0);
            let cx = ((tx as f64) - 1.5) * (tile_span as f64);
            let cy = ((ty as f64) - 1.5) * (tile_span as f64);
            let center_ecef = [cx, cy, 0.0];

            let mut verts = Vec::with_capacity((grid_res * grid_res) as usize);
            for r in 0..grid_res {
                let v = r as f32 / (grid_res - 1) as f32;
                let y = (v - 0.5) * tile_span;
                for c in 0..grid_res {
                    let u = c as f32 / (grid_res - 1) as f32;
                    let x = (u - 0.5) * tile_span;
                    verts.push(RteTileVertex::new([x, y, 0.0], [0.0, 0.0, 1.0], [u, v]));
                }
            }

            meshes.push(Arc::new(RetainedTileMesh {
                key,
                revision: 1,
                center_ecef,
                grid_res,
                has_skirts: false,
                vertices: Arc::new(verts),
                bounding_radius: tile_span,
            }));

            let green = 110 + ((tx * 25 + ty * 15) as u8);
            textures.push(Arc::new(RetainedTileTexture {
                id,
                revision: 1,
                width: 4,
                height: 4,
                rgba8: Arc::new([45, green, 55, 255].repeat(16)),
            }));

            instances.push(RetainedTileInstance {
                key,
                mesh_revision: 1,
                center_ecef,
                texture_id: Some(id),
                texture_revision: 1,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0, 1.0, 1.0, 1.0],
                unlit: false,
                ..Default::default()
            });
        }
    }

    RetainedTerrainFrame {
        camera: camera_uniforms([0.0, -35.0, 160.0], [0.0, 0.0, 0.0], width, height),
        geometry_revision: 1,
        meshes,
        instances,
        textures,
        ..Default::default()
    }
}

#[test]
fn wgpu_3d_renderer_retained_render_and_1000_frame_1440x900_throughput() {
    let mut renderer = match Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) {
        Ok(r) => r,
        Err(reason) => {
            eprintln!("[skip wgpu_3d_renderer test] {}", reason);
            return;
        }
    };

    let w = 1440u32;
    let h = 900u32;
    let frame = build_retained_grid_frame(w, h);
    let retained = RetainedScene3D::new(frame.camera);
    retained.update_terrain(Arc::new(frame));
    let scene = Scene3D::new().with_retained_handle(retained.clone());

    // 1. Verify first frame with readback contains both sky gradient and green terrain pixels.
    let bgra = renderer
        .render_offscreen(&scene, w, h, true, true)
        .expect("offscreen wgpu render with readback");
    assert_eq!(bgra.len(), (w * h * 4) as usize);

    // Center pixel should hit terrain (green channel noticeably brighter than blue/red),
    // while top-left corner should hit sky gradient (blue > green).
    let top_idx = ((10 * w + 10) * 4) as usize;
    let top_b = bgra[top_idx];
    let top_g = bgra[top_idx + 1];
    assert!(
        top_b > top_g,
        "expected sky background at top corner (BGRA={:?})",
        &bgra[top_idx..top_idx + 4]
    );

    let center_idx = (((h / 2) * w + (w / 2)) * 4) as usize;
    let mid_b = bgra[center_idx];
    let mid_g = bgra[center_idx + 1];
    let mid_r = bgra[center_idx + 2];
    assert!(
        mid_g > mid_b && mid_g > mid_r,
        "expected green terrain pixel at viewport center (BGRA={:?})",
        &bgra[center_idx..center_idx + 4]
    );

    // 2. Warm-up + continuous camera orbit frames at 1440x900 without CPU readback.
    // On software rasterizers (Windows WARP / Linux Lavapipe) or CI runners, use a compact
    // frame count so CI stays fast while still validating zero-readback orbit rendering.
    let fast_ci = renderer.is_software_adapter() || std::env::var_os("CI").is_some();
    let warmup_frames = if fast_ci { 2usize } else { 20usize };
    let n_frames = if fast_ci { 10usize } else { 1_000usize };
    for _ in 0..warmup_frames {
        renderer
            .render_offscreen(&scene, w, h, false, true)
            .expect("warmup frame");
    }

    let mut frame_ms = Vec::with_capacity(n_frames);
    let total_t0 = Instant::now();
    for i in 0..n_frames {
        let angle = (i as f64) * 0.00628;
        let eye = [30.0 * angle.sin(), -35.0 + 20.0 * angle.cos(), 160.0];
        retained.update_camera(camera_uniforms(eye, [0.0, 0.0, 0.0], w, h));
        let ft0 = Instant::now();
        renderer
            .render_offscreen(&scene, w, h, false, true)
            .expect("bench frame");
        frame_ms.push(ft0.elapsed().as_secs_f64() * 1000.0);
    }
    let total_elapsed = total_t0.elapsed();
    let fps = (n_frames as f64) / total_elapsed.as_secs_f64();
    frame_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p50 = frame_ms[n_frames / 2];
    let p99 = frame_ms[(n_frames * 99) / 100];
    let avg = (total_elapsed.as_secs_f64() * 1000.0) / (n_frames as f64);

    eprintln!(
        "[bench wgpu 1440x900] {} frames in {:.2} ms | {:.1} FPS | avg={:.3} ms | P50={:.3} ms | P99={:.3} ms",
        n_frames,
        total_elapsed.as_secs_f64() * 1000.0,
        fps,
        avg,
        p50,
        p99
    );
}

#[test]
fn wgpu_25d_shadowless_daylight_with_below_horizon_sun() {
    let mut renderer = match Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8UnormSrgb) {
        Ok(r) => r,
        Err(reason) => {
            eprintln!("[skip] {}", reason);
            return;
        }
    };
    let w = 320u32;
    let h = 200u32;
    let mut frame = build_retained_grid_frame(w, h);
    frame.camera.sun_dir = [0.0, -0.4, -0.9];
    frame.camera.day_night_strength = 0.0;
    frame.camera.city_lights_intensity = 0.0;
    frame.camera.local_25d_blend = 1.0;

    let retained = RetainedScene3D::new(frame.camera);
    retained.update_terrain(Arc::new(frame));
    let scene = Scene3D::new().with_retained_handle(retained);
    let bgra = renderer
        .render_offscreen(&scene, w, h, true, true)
        .expect("offscreen");
    let center_idx = (((h / 2) * w + (w / 2)) * 4) as usize;
    let b = bgra[center_idx];
    let g = bgra[center_idx + 1];
    let r = bgra[center_idx + 2];
    assert!(
        g > 60 && g > b && g > r,
        "expected shadowless bright green 2.5D terrain even with sun below horizon (got BGRA={:?})",
        &bgra[center_idx..center_idx + 4]
    );

    // Check high texture count (>64 distinct textures) with limited budget renders bright cleanly
    let mut hi_frame = build_retained_grid_frame(w, h);
    let mut extra_textures = Vec::new();
    for tid in 10u64..110u64 {
        extra_textures.push(Arc::new(RetainedTileTexture {
            id: tid,
            revision: 1,
            width: 4,
            height: 4,
            rgba8: Arc::new([40, 210, 60, 255].repeat(16)),
        }));
    }
    hi_frame.textures = extra_textures;
    hi_frame.instances[0].texture_id = Some(109);
    hi_frame.instances[0].texture_revision = 1;
    let hi_ret = RetainedScene3D::new(hi_frame.camera);
    hi_ret.update_terrain(Arc::new(hi_frame));
    let hi_scene = Scene3D::new().with_retained_handle(hi_ret.clone());
    for _ in 0..3 {
        let _ = renderer.render_offscreen(&scene, w, h, false, false);
    }
    let hi_bgra = renderer
        .render_offscreen(&hi_scene, w, h, true, false)
        .expect("hi offscreen");
    assert!(
        hi_bgra[center_idx + 1] > 60,
        "expected high texture count tile to upload cleanly (got BGRA={:?})",
        &hi_bgra[center_idx..center_idx + 4]
    );
}

#[test]
fn wgpu_skybox_cubemap_renders_faces_and_fades_in_25d() {
    use strata_render::scene3d::{RetainedCubemapTexture, RetainedEnvironmentAssets};

    let mut renderer = match Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) {
        Ok(r) => r,
        Err(reason) => {
            eprintln!("[skip wgpu_skybox_cubemap test] {}", reason);
            return;
        }
    };
    let (w, h) = (64u32, 64u32);
    let face_colors: [[u8; 4]; 6] = [
        [240, 20, 20, 255],  // +X = red
        [20, 240, 20, 255],  // -X = green
        [20, 20, 240, 255],  // +Y = blue
        [240, 240, 20, 255], // -Y = yellow
        [240, 20, 240, 255], // +Z = magenta
        [20, 240, 240, 255], // -Z = cyan
    ];
    let faces_rgba8: [Arc<Vec<u8>>; 6] = std::array::from_fn(|i| {
        Arc::new(face_colors[i].repeat(16)) // 4x4 face
    });
    let cube = Arc::new(RetainedCubemapTexture {
        id: 77,
        revision: 1,
        face_size: 4,
        faces_rgba8,
    });
    let env = Arc::new(RetainedEnvironmentAssets {
        revision: 1,
        skybox_cubemap: Some(cube),
        ..Default::default()
    });

    let aims: [[f64; 3]; 6] = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    for (idx, aim) in aims.iter().enumerate() {
        let up_ref = if aim[1].abs() > 0.9 {
            [0.0, 0.0, 1.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let fwd = norm3(*aim);
        let right = norm3(cross3(fwd, up_ref));
        let up = norm3(cross3(right, fwd));
        let view_rot = [
            [right[0] as f32, up[0] as f32, -fwd[0] as f32, 0.0],
            [right[1] as f32, up[1] as f32, -fwd[1] as f32, 0.0],
            [right[2] as f32, up[2] as f32, -fwd[2] as f32, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let mut cam = camera_uniforms([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], w, h);
        cam.view_rot = view_rot;
        cam.view_proj_rte = mul_mat4_col(&cam.proj, &view_rot);
        cam.stars_visible = true;
        cam.stars_intensity = 1.0;
        cam.skybox_intensity = 1.0;
        cam.local_25d_blend = 0.0;

        let frame = RetainedTerrainFrame {
            camera: cam,
            geometry_revision: 1,
            environment: Some(Arc::clone(&env)),
            ..Default::default()
        };
        let retained = RetainedScene3D::new(cam);
        retained.update_terrain(Arc::new(frame));
        let scene = Scene3D::new().with_retained_handle(retained);
        let bgra = renderer
            .render_offscreen(&scene, w, h, true, true)
            .expect("offscreen");
        let center_idx = (((h / 2) * w + (w / 2)) * 4) as usize;
        let b = bgra[center_idx];
        let g = bgra[center_idx + 1];
        let r = bgra[center_idx + 2];
        let exp = face_colors[idx];
        // Verify dominant channels match the uploaded cubemap face color.
        assert_eq!(
            r > 150,
            exp[0] > 150,
            "face {idx} R mismatch: got RGB=({r},{g},{b}) exp={exp:?}"
        );
        assert_eq!(
            g > 150,
            exp[1] > 150,
            "face {idx} G mismatch: got RGB=({r},{g},{b}) exp={exp:?}"
        );
        assert_eq!(
            b > 150,
            exp[2] > 150,
            "face {idx} B mismatch: got RGB=({r},{g},{b}) exp={exp:?}"
        );
    }
}

#[test]
fn wgpu_lod_zoom_burst_renders_all_100_new_chunks_without_holes() {
    let Ok(mut renderer) = Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) else {
        return;
    };
    let (w, h) = (256u32, 256u32);

    // Advance past initial unlimited warm-up frames (frame_index <= 2).
    let warmup = build_retained_grid_frame(w, h);
    let retained = RetainedScene3D::new(warmup.camera);
    retained.update_terrain(Arc::new(warmup));
    let scene = Scene3D::new().with_retained_handle(retained.clone());
    for _ in 0..4 {
        let _ = renderer
            .render_offscreen(&scene, w, h, true, false)
            .expect("warmup");
    }

    // Build a sudden 10x10 = 100-tile LOD zoom burst over a pure magenta clear background.
    // Under the old 16-mesh/frame cap, 84 of the 100 chunks were skipped (`continue`), leaving magenta holes.
    let mut cam = camera_uniforms([0.0, 0.0, 120.0], [0.0, 0.0, 0.0], w, h);
    cam.background = Background3D::Solid(Color::rgba(255, 0, 255, 255));
    cam.local_25d_blend = 1.0;

    let grid_res = 5u32;
    let tile_span = 16.0f32;
    let mut meshes = Vec::with_capacity(100);
    let mut textures = Vec::with_capacity(100);
    let mut instances = Vec::with_capacity(100);

    for ty in 0..10u32 {
        for tx in 0..10u32 {
            let id = 10_000 + (ty * 10 + tx) as u64;
            let key = TileKeyId::new(6, tx, ty, 0);
            let cx = ((tx as f64) - 4.5) * (tile_span as f64);
            let cy = ((ty as f64) - 4.5) * (tile_span as f64);
            let mut verts = Vec::with_capacity((grid_res * grid_res) as usize);
            for r in 0..grid_res {
                let v = r as f32 / (grid_res - 1) as f32;
                let y = (v - 0.5) * tile_span;
                for c in 0..grid_res {
                    let u = c as f32 / (grid_res - 1) as f32;
                    let x = (u - 0.5) * tile_span;
                    verts.push(RteTileVertex::new([x, y, 0.0], [0.0, 0.0, 1.0], [u, v]));
                }
            }
            meshes.push(Arc::new(RetainedTileMesh {
                key,
                revision: 1,
                center_ecef: [cx, cy, 0.0],
                grid_res,
                has_skirts: false,
                vertices: Arc::new(verts),
                bounding_radius: tile_span,
            }));
            textures.push(Arc::new(RetainedTileTexture {
                id,
                revision: 1,
                width: 4,
                height: 4,
                rgba8: Arc::new([40, 190, 90, 255].repeat(16)),
            }));
            instances.push(RetainedTileInstance {
                key,
                mesh_revision: 1,
                center_ecef: [cx, cy, 0.0],
                texture_id: Some(id),
                texture_revision: 1,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0, 1.0, 1.0, 1.0],
                unlit: true,
                night_texture_id: None,
                night_texture_revision: 0,
                night_uv_rect: [0.0, 0.0, 1.0, 1.0],
                ..Default::default()
            });
        }
    }

    retained.update_terrain(Arc::new(RetainedTerrainFrame {
        camera: cam,
        geometry_revision: 99,
        meshes,
        instances,
        textures,
        ..Default::default()
    }));

    // Render single flight frame (`unlimited_upload_budget = false`).
    let bgra = renderer
        .render_offscreen(&scene, w, h, true, false)
        .expect("zoom burst frame 1");

    // Every pixel in the central covered region must have both its mesh AND its green texture ([40, 190, 90])
    // uploaded and rendered on frame 1 (zero magenta holes and zero dark-slate [0.14, 0.19, 0.27] untextured tiles).
    let mut bad_pixels = 0usize;
    for py in 32..(h - 32) {
        for px in 32..(w - 32) {
            let idx = ((py * w + px) * 4) as usize;
            let b = bgra[idx];
            let g = bgra[idx + 1];
            let r = bgra[idx + 2];
            if g < 120 || r > 120 || b > 150 {
                bad_pixels += 1;
            }
        }
    }
    assert_eq!(
        bad_pixels, 0,
        "LOD zoom burst left missing or untextured chunks on frame 1 ({bad_pixels} non-green pixels)"
    );
}

#[test]
fn wgpu_instanced_geo_objects_render_at_planetary_rte_coords_with_nonuniform_scale() {
    let Ok(mut renderer) = Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) else {
        return;
    };
    let (w, h) = (128u32, 128u32);

    // Anchor at full WGS84 planetary ECEF magnitude (6,378,137 m) to verify 48-bit split RTE jitter-free rendering.
    let anchor = [6_378_137.0_f64, 125_000.0_f64, 420_000.0_f64];
    let eye = [anchor[0] + 60.0, anchor[1], anchor[2]];
    let mut cam = camera_uniforms(eye, anchor, w, h);
    cam.background = Background3D::Solid(Color::rgba(8, 12, 20, 255));
    cam.sun_dir = [1.0, 0.0, 0.0];
    cam.day_night_strength = 1.0;

    // Unit quad in local YZ plane facing +X (toward camera), uploaded ONCE as a shared RetainedMeshAsset.
    let quad_asset = Arc::new(RetainedMeshAsset {
        id: 7,
        revision: 1,
        vertices: Arc::new(vec![
            RteTileVertex::new([0.0, -1.0, -1.0], [1.0, 0.0, 0.0], [0.0, 0.0]),
            RteTileVertex::new([0.0, 1.0, -1.0], [1.0, 0.0, 0.0], [1.0, 0.0]),
            RteTileVertex::new([0.0, 1.0, 1.0], [1.0, 0.0, 0.0], [1.0, 1.0]),
            RteTileVertex::new([0.0, -1.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0]),
        ]),
        indices: Arc::new(vec![0, 1, 2, 0, 2, 3]),
        vertex_colors: None,
        albedo_texture: None,
    });

    // Two hardware instances sharing mesh_id = 7 (separated along Z, which is camera horizontal axis) with non-uniform 3x3 scale.
    let instances = Arc::new(vec![
        RetainedGeoInstance {
            mesh_id: 7,
            anchor_ecef: [anchor[0], anchor[1], anchor[2] - 14.0],
            model_cols: [[1.0, 0.0, 0.0], [0.0, 12.0, 0.0], [0.0, 0.0, 8.0]],
            base_color: [0.1, 0.85, 0.95, 1.0],
            roughness: 0.35,
            metalness: 0.1,
            unlit: false,
            ..Default::default()
        },
        RetainedGeoInstance {
            mesh_id: 7,
            anchor_ecef: [anchor[0], anchor[1], anchor[2] + 14.0],
            model_cols: [[1.0, 0.0, 0.0], [0.0, 12.0, 0.0], [0.0, 0.0, 8.0]],
            base_color: [0.95, 0.45, 0.1, 1.0],
            roughness: 0.35,
            metalness: 0.1,
            unlit: false,
            ..Default::default()
        },
    ]);

    let retained = RetainedScene3D::new(cam);
    retained.update_geo_objects(Arc::new(vec![quad_asset]), instances);
    let scene = Scene3D::new().with_retained_handle(retained);

    let bgra = renderer
        .render_offscreen(&scene, w, h, true, true)
        .expect("instanced geo render");

    let mut cyan_hits = 0usize;
    let mut orange_hits = 0usize;
    for px in 0..w {
        let idx = (((h / 2) * w + px) * 4) as usize;
        let b = bgra[idx];
        let g = bgra[idx + 1];
        let r = bgra[idx + 2];
        if b > 140 && g > 120 && r < 80 {
            cyan_hits += 1;
        }
        if r > 140 && g > 60 && b < 80 {
            orange_hits += 1;
        }
    }
    assert!(
        cyan_hits >= 5 && orange_hits >= 5,
        "both hardware-instanced RTE geo objects must render cleanly (cyan_hits={cyan_hits}, orange_hits={orange_hits})"
    );
}

#[test]
fn wgpu_particle_volumes_render_procedural_rain_snow_custom_texture_and_clip_above_ceiling() {
    use strata_render::scene3d::{
        RetainedParticleBillboard, RetainedParticleLayer, RetainedParticleSprite,
    };

    let Ok(mut renderer) = Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) else {
        return;
    };
    let (w, h) = (160u32, 160u32);
    let mut cam = camera_uniforms([0.0, 0.0, 0.0], [0.0, 0.0, -10.0], w, h);
    cam.background = Background3D::Solid(Color::rgba(0, 0, 0, 255));
    cam.day_night_strength = 0.0;

    let count_lit_pixels = |bgra: &[u8]| -> usize {
        bgra.as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 18 || px[1] > 18 || px[2] > 18)
            .count()
    };

    // 1. Procedural rain streak volume below cloud ceiling
    let rain_layer = RetainedParticleLayer {
        id: 1,
        particle_count: 1_200,
        sprite: RetainedParticleSprite::ProceduralStreak,
        billboard: RetainedParticleBillboard::VelocityAligned,
        basis_east: [1.0, 0.0, 0.0],
        basis_north: [0.0, 0.0, -1.0],
        basis_up: [0.0, 1.0, 0.0],
        forward_bias_world: [0.0, 0.0, -6.0],
        wrapped_phase: [0.15, 0.25, 0.35],
        altitude_bounds: [200.0, 0.0, 5_500.0, 900.0],
        volume_params: [32.0, 24.0, 0.15, 0.8],
        motion_params: [26.0, 2.0, 0.5, 1.2],
        size_params: [0.06, 1.2, 0.035, 0.0],
        flutter_clamp: [0.0, 0.0, 1.6, 48.0],
        color: [0.75, 0.88, 1.0, 0.85],
        seed: 7,
    };
    let retained = RetainedScene3D::new(cam);
    retained.update_camera_and_particles(cam, Arc::new(vec![rain_layer.clone()]), Arc::default());
    let scene = Scene3D::new().with_retained_handle(retained.clone());
    let bgra_rain = renderer
        .render_offscreen(&scene, w, h, true, true)
        .expect("rain offscreen");
    let rain_lit = count_lit_pixels(&bgra_rain);
    assert!(
        rain_lit >= 60,
        "procedural 2D rain streaks must render visible pixels, got {rain_lit}"
    );

    // 2. Mathematical 6-fold 2D snowflake crystal volume
    let snow_layer = RetainedParticleLayer {
        id: 2,
        particle_count: 900,
        sprite: RetainedParticleSprite::ProceduralSnowflake,
        billboard: RetainedParticleBillboard::CameraFacing,
        size_params: [0.22, 0.22, 0.0, 1.2],
        flutter_clamp: [0.6, 1.2, 3.5, 16.0],
        color: [0.98, 0.99, 1.0, 0.95],
        seed: 19,
        ..rain_layer.clone()
    };
    retained.update_particles(Arc::new(vec![snow_layer.clone()]), Arc::default());
    let bgra_snow = renderer
        .render_offscreen(&scene, w, h, true, true)
        .expect("snow offscreen");
    let snow_lit = count_lit_pixels(&bgra_snow);
    assert!(
        snow_lit >= 100,
        "mathematical 2D snowflakes must render visible pixels, got {snow_lit}"
    );

    // 2b. ProceduralCurtain regional virga veil
    let curtain_layer = RetainedParticleLayer {
        id: 22,
        particle_count: 400,
        sprite: RetainedParticleSprite::ProceduralCurtain,
        billboard: RetainedParticleBillboard::VelocityAligned,
        size_params: [4.5, 12.0, 0.05, 0.0],
        flutter_clamp: [0.0, 0.0, 6.0, 120.0],
        color: [0.76, 0.84, 0.94, 0.40],
        seed: 43,
        ..rain_layer.clone()
    };
    retained.update_particles(Arc::new(vec![curtain_layer]), Arc::default());
    let bgra_curtain = renderer
        .render_offscreen(&scene, w, h, true, true)
        .expect("curtain offscreen");
    let curtain_lit = count_lit_pixels(&bgra_curtain);
    assert!(
        curtain_lit >= 50,
        "procedural regional rain curtain must render visible veil pixels, got {curtain_lit}"
    );

    // 3. Custom 2D RGBA8 sprite texture (bright magenta square)
    let custom_tex = Arc::new(RetainedTileTexture {
        id: 777,
        revision: 1,
        width: 4,
        height: 4,
        rgba8: Arc::new([255u8, 40, 220, 255].repeat(16)),
    });
    let tex_layer = RetainedParticleLayer {
        id: 3,
        sprite: RetainedParticleSprite::Textured(777),
        color: [1.0, 1.0, 1.0, 0.95],
        seed: 31,
        ..snow_layer.clone()
    };
    retained.update_particles(Arc::new(vec![tex_layer]), Arc::new(vec![custom_tex]));
    let bgra_tex = renderer
        .render_offscreen(&scene, w, h, true, true)
        .expect("custom texture particle offscreen");
    let magenta_hits = bgra_tex
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[2] > 120 && px[0] > 100 && px[1] < 80)
        .count();
    assert!(
        magenta_hits >= 50,
        "custom 2D RGBA8 textured particle layer must render magenta sprites, got {magenta_hits}"
    );

    // 4. Camera well above cloud ceiling clips all particles to zero
    let mut above_clouds = snow_layer;
    above_clouds.altitude_bounds = [8_000.0, 0.0, 5_500.0, 900.0];
    retained.update_particles(Arc::new(vec![above_clouds]), Arc::default());
    let bgra_above = renderer
        .render_offscreen(&scene, w, h, true, true)
        .expect("above cloud ceiling offscreen");
    let above_lit = count_lit_pixels(&bgra_above);
    assert_eq!(
        above_lit, 0,
        "particles above cloud ceiling must clip completely to zero, got {above_lit}"
    );
}

#[test]
fn wgpu_physical_25d_sky_night_stars_and_weather_darkening() {
    use strata_render::scene3d::{RetainedEnvironmentAssets, RetainedStar};

    let Ok(mut renderer) = Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) else {
        return;
    };
    let (w, h) = (160u32, 120u32);
    // Look horizontally/upward across the horizon in Y-up test coordinates (local_25d_blend = 1.0).
    let mut cam = camera_uniforms([0.0, 20.0, 0.0], [0.0, 26.0, -30.0], w, h);
    cam.local_25d_blend = 1.0;
    cam.realistic_25d_sky = 1.0;
    cam.night_stars_25d = 1.0;
    cam.sun_visible = true;
    cam.stars_visible = true;
    cam.stars_intensity = 1.5;
    cam.background = Background3D::VerticalGradient {
        top: Color::rgba(40, 100, 200, 255),
        bottom: Color::rgba(160, 210, 245, 255),
    };

    // Place bright catalog stars directly ahead above the horizon (-Z, +Y).
    let mut stars = Vec::new();
    for i in 0..40 {
        let fx = -0.35 + (i % 8) as f32 * 0.10;
        let fy = 0.20 + (i / 8) as f32 * 0.10;
        let fz = -1.0f32;
        let len = (fx * fx + fy * fy + fz * fz).sqrt();
        stars.push(RetainedStar {
            icrf_dir: [fx / len, fy / len, fz / len],
            vmag: -0.5,
            color: [1.0, 0.98, 0.92, 1.0],
        });
    }
    let env = Arc::new(RetainedEnvironmentAssets {
        revision: 1,
        stars: Some(Arc::new(stars)),
        ..Default::default()
    });

    let mean_rgb = |bgra: &[u8]| -> [f32; 3] {
        let mut r = 0.0f64;
        let mut g = 0.0f64;
        let mut b = 0.0f64;
        let n = (bgra.len() / 4).max(1) as f64;
        for px in bgra.as_chunks::<4>().0 {
            b += px[0] as f64;
            g += px[1] as f64;
            r += px[2] as f64;
        }
        [(r / n) as f32, (g / n) as f32, (b / n) as f32]
    };

    // 1. Noon clear sky (sun high at +Y): bright azure blue (B > R)
    cam.sun_dir = [0.0, 0.92, -0.39];
    let frame_noon = Arc::new(RetainedTerrainFrame {
        camera: cam,
        geometry_revision: 1,
        environment: Some(Arc::clone(&env)),
        ..Default::default()
    });
    let retained = RetainedScene3D::new(cam);
    retained.update_terrain(frame_noon);
    let scene = Scene3D::new().with_retained_handle(retained.clone());
    let noon_px = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    let noon_rgb = mean_rgb(&noon_px);
    assert!(
        noon_rgb[2] > noon_rgb[0] + 20.0 && noon_rgb[2] > 90.0,
        "noon 2.5D sky must be crisp azure blue, got rgb={noon_rgb:?}"
    );

    // 2. Golden sunset (sun right above horizon ahead -Z): warm orange/red shift (R > B)
    cam.sun_dir = [0.0, 0.06, -0.998];
    retained.update_camera(cam);
    let sunset_px = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    let sunset_rgb = mean_rgb(&sunset_px);
    assert!(
        sunset_rgb[0] > sunset_rgb[2],
        "golden sunset 2.5D sky looking toward sun must glow warm amber (R > B), got rgb={sunset_rgb:?}"
    );

    // 3. Storm darkening dims daytime sky dramatically toward moody overcast slate
    cam.sun_dir = [0.0, 0.85, -0.52];
    cam.weather_darkness = 0.9;
    cam.weather_cloud_cover = 0.9;
    retained.update_camera(cam);
    let storm_px = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    let storm_rgb = mean_rgb(&storm_px);
    assert!(
        storm_rgb[2] < noon_rgb[2] * 0.72,
        "overcast storm darkening must darken 2.5D sky significantly (noon={noon_rgb:?}, storm={storm_rgb:?})"
    );

    // 4. Clear starry night (sun far below horizon): dark sky + bright visible stars!
    cam.sun_dir = [0.0, -0.65, -0.76];
    cam.weather_darkness = 0.0;
    cam.weather_cloud_cover = 0.0;
    retained.update_camera(cam);
    let night_px = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    let night_rgb = mean_rgb(&night_px);
    let bright_star_pixels = night_px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[2] > 110 && px[1] > 100 && px[0] > 90)
        .count();
    assert!(
        night_rgb[2] < 48.0 && night_rgb[2] < noon_rgb[2] * 0.25 && bright_star_pixels >= 12,
        "clear 2.5D night sky must be dark and render BSC5 stars above horizon (noon={noon_rgb:?}, rgb={night_rgb:?}, star_px={bright_star_pixels})"
    );
}

#[test]
fn wgpu_directional_mountain_shadows_and_gpu_ocean_coastal_surf() {
    use strata_render::scene3d::{RetainedOceanSurface, RetainedOceanWaveTrain};

    let Ok(mut renderer) = Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) else {
        return;
    };
    let (w, h) = (160u32, 160u32);
    // Camera elevated looking down at a 16x16 terrain patch with a tall mountain wall on +X casting a shadow onto the -X valley.
    let mut cam = camera_uniforms([0.0, 85.0, 95.0], [0.0, 0.0, 0.0], w, h);
    cam.local_25d_blend = 1.0;
    cam.realistic_25d_sky = 1.0;
    cam.terrain_25d_lighting = 1.0;
    cam.terrain_25d_shadows = 0.9;
    cam.shadow_map_size = 512;
    // Low sun from +X casts a crisp shadow from the +X ridge onto the valley floor at X <= 0.
    cam.sun_dir = [0.92, 0.39, 0.0];
    cam.background = Background3D::Solid(Color::rgba(10, 15, 24, 255));

    let grid = 17u32;
    let mut verts = Vec::with_capacity((grid * grid) as usize);
    for r in 0..grid {
        let vz = 40.0 - (r as f32 / (grid - 1) as f32) * 80.0;
        let v = r as f32 / (grid - 1) as f32;
        for c in 0..grid {
            let vx = -40.0 + (c as f32 / (grid - 1) as f32) * 80.0;
            let u = c as f32 / (grid - 1) as f32;
            // Tall ridge on X in [12..28], flat valley floor on X < 10.
            let ridge_t = (1.0 - ((vx - 20.0).abs() / 10.0)).clamp(0.0, 1.0);
            let vy = ridge_t * 34.0;
            verts.push(RteTileVertex::new([vx, vy, vz], [0.0, 1.0, 0.0], [u, v]));
        }
    }
    let mesh = Arc::new(RetainedTileMesh {
        key: TileKeyId::quadtree(12, 0, 0),
        revision: 1,
        center_ecef: [0.0, 0.0, 0.0],
        grid_res: grid,
        has_skirts: false,
        vertices: Arc::new(verts),
        bounding_radius: 75.0,
    });
    let tex = Arc::new(RetainedTileTexture {
        id: 100,
        revision: 1,
        width: 4,
        height: 4,
        rgba8: Arc::new([190u8, 190, 190, 255].repeat(16)),
    });
    let inst = RetainedTileInstance {
        key: TileKeyId::quadtree(12, 0, 0),
        mesh_revision: 1,
        center_ecef: [0.0, 0.0, 0.0],
        texture_id: Some(100),
        texture_revision: 1,
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        tint: [1.0, 1.0, 1.0, 1.0],
        unlit: false,
        ..Default::default()
    };

    let sample_valley_luma = |bgra: &[u8]| -> f32 {
        // Center-left valley pixels directly behind the +X ridge.
        let mut sum = 0.0f64;
        let mut cnt = 0.0f64;
        for py in 72..96u32 {
            for px in 52..76u32 {
                let idx = ((py * w + px) * 4) as usize;
                sum += (bgra[idx] as f64 + bgra[idx + 1] as f64 + bgra[idx + 2] as f64) / 3.0;
                cnt += 1.0;
            }
        }
        (sum / cnt.max(1.0)) as f32
    };

    // 1. Render WITH directional mountain shadows enabled
    let frame_sh = Arc::new(RetainedTerrainFrame {
        camera: cam,
        geometry_revision: 1,
        meshes: vec![Arc::clone(&mesh)],
        instances: vec![inst.clone()],
        textures: vec![Arc::clone(&tex)],
        ..Default::default()
    });
    let retained = RetainedScene3D::new(cam);
    retained.update_terrain(frame_sh);
    let scene = Scene3D::new().with_retained_handle(retained.clone());
    let px_shadowed = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    let valley_shadowed = sample_valley_luma(&px_shadowed);

    // 2. Render WITHOUT shadows (terrain_25d_shadows = 0.0) -> valley must be noticeably brighter!
    cam.terrain_25d_shadows = 0.0;
    retained.update_camera(cam);
    let px_unshadowed = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    let valley_unshadowed = sample_valley_luma(&px_unshadowed);
    assert!(
        valley_shadowed + 10.0 < valley_unshadowed,
        "mountain ridge must cast a real shadow darkening the valley (shadowed={valley_shadowed:.1}, unshadowed={valley_unshadowed:.1})"
    );

    // 3. Attaching RetainedOceanSurface metadata at low altitude must render cleanly without
    //    injecting legacy TERRAIN_PULL_WGSL Gerstner waves (low-altitude ocean is now rendered
    //    by external GpuSceneExtension compute-FFT passes on top of the terrain seabed).
    let sdf_tex = Arc::new(RetainedTileTexture {
        id: 505,
        revision: 1,
        width: 16,
        height: 16,
        rgba8: Arc::new([255u8, 60, 255, 128].repeat(256)),
    });
    let ocean = Arc::new(RetainedOceanSurface {
        enabled: true,
        origin_ecef: [0.0, 0.0, 0.0],
        basis_east: [1.0, 0.0, 0.0],
        basis_north: [0.0, 0.0, -1.0],
        basis_up: [0.0, 1.0, 0.0],
        train_a: RetainedOceanWaveTrain {
            dir_en: [0.85, 0.52],
            wind_speed_mps: 12.0,
            phase_time_s: 3.4,
            weight: 0.7,
        },
        train_b: RetainedOceanWaveTrain {
            dir_en: [-0.3, 0.95],
            wind_speed_mps: 16.0,
            phase_time_s: 1.2,
            weight: 0.3,
        },
        wave_strength: 1.2,
        wave_scale: 1.0,
        glint_intensity: 1.2,
        opacity: 0.9,
        alt_fade: 1.0,
        coastal_shoaling: true,
        shoaling_range_m: 120.0,
        sdf_half_span_m: 60.0,
        sdf_center_en_m: [0.0, 0.0],
        coastal_sdf: Some(sdf_tex),
        ..Default::default()
    });
    retained.update_camera_and_ocean(cam, Some(ocean));
    let px_ocean = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    assert_eq!(
        px_ocean, px_unshadowed,
        "low-altitude terrain pass must stay free of legacy Gerstner ocean shading (handled by GpuSceneExtension)"
    );
}

#[test]
fn wgpu_geo_textures_vertex_colors_back_to_front_alpha_vram_eviction_and_multi_viewport() {
    let Ok(mut renderer) = Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) else {
        return;
    };
    let (w, h) = (128u32, 128u32);
    let anchor = [6_378_137.0_f64, 0.0_f64, 0.0_f64];
    let eye = [anchor[0] + 50.0, anchor[1], anchor[2]];
    let mut cam = camera_uniforms(eye, anchor, w, h);
    cam.background = Background3D::Solid(Color::rgba(0, 0, 0, 255));

    // 1. Stale background worker geo_revision guard on RetainedScene3D
    let quad_verts = Arc::new(vec![
        RteTileVertex::new([0.0, -10.0, -10.0], [1.0, 0.0, 0.0], [0.0, 0.0]),
        RteTileVertex::new([0.0, 10.0, -10.0], [1.0, 0.0, 0.0], [1.0, 0.0]),
        RteTileVertex::new([0.0, 10.0, 10.0], [1.0, 0.0, 0.0], [1.0, 1.0]),
        RteTileVertex::new([0.0, -10.0, 10.0], [1.0, 0.0, 0.0], [0.0, 1.0]),
    ]);
    let quad_inds = Arc::new(vec![0, 1, 2, 0, 2, 3]);
    let base_mesh = Arc::new(RetainedMeshAsset {
        id: 1001,
        revision: 1,
        vertices: Arc::clone(&quad_verts),
        indices: Arc::clone(&quad_inds),
        vertex_colors: None,
        albedo_texture: None,
    });
    let live_inst = RetainedGeoInstance {
        mesh_id: 1001,
        anchor_ecef: anchor,
        base_color: [0.0, 1.0, 0.0, 1.0],
        unlit: true,
        ..Default::default()
    };
    let retained = RetainedScene3D::new(cam);
    retained.update_geo_objects(
        Arc::new(vec![Arc::clone(&base_mesh)]),
        Arc::new(vec![live_inst.clone()]),
    );
    let rev_after_main = retained.geo_revision();
    assert!(rev_after_main >= 1);

    // Worker publishes an older snapshot (geo_revision = 0 < rev_after_main): must NOT overwrite live_inst!
    let stale_worker_frame = Arc::new(RetainedTerrainFrame {
        camera: cam,
        geometry_revision: 2,
        geo_revision: 0,
        geo_mesh_assets: Arc::default(),
        geo_instances: Arc::default(),
        ..Default::default()
    });
    retained.update_terrain_preserving_camera(stale_worker_frame);
    let snap = retained.snapshot_terrain().unwrap();
    assert_eq!(
        snap.geo_instances.len(),
        1,
        "stale worker frame must not overwrite newer main-thread geo_instances"
    );

    // 2. Albedo texture + per-vertex color rendering
    let tex_green = Arc::new(RetainedTileTexture {
        id: 9001,
        revision: 1,
        width: 2,
        height: 2,
        rgba8: Arc::new([0u8, 255, 0, 255].repeat(4)),
    });
    let colored_mesh = Arc::new(RetainedMeshAsset {
        id: 1002,
        revision: 1,
        vertices: Arc::clone(&quad_verts),
        indices: Arc::clone(&quad_inds),
        vertex_colors: Some(Arc::new(vec![[1.0, 1.0, 1.0, 1.0]; 4])),
        albedo_texture: None,
    });
    let textured_inst = RetainedGeoInstance {
        mesh_id: 1002,
        anchor_ecef: anchor,
        base_color: [1.0, 1.0, 1.0, 1.0],
        unlit: true,
        albedo_texture: Some(Arc::clone(&tex_green)),
        ..Default::default()
    };
    retained.update_geo_objects(
        Arc::new(vec![Arc::clone(&colored_mesh)]),
        Arc::new(vec![textured_inst]),
    );
    let scene = Scene3D::new().with_retained_handle(retained.clone());
    let bgra_tex = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    let center_idx = (((h / 2) * w + (w / 2)) * 4) as usize;
    assert!(
        bgra_tex[center_idx + 1] > 200 && bgra_tex[center_idx + 2] < 30,
        "albedo texture must tint geo object pure green at center pixel, got bgra={:?}",
        &bgra_tex[center_idx..center_idx + 4]
    );
    assert_eq!(renderer.cached_geo_mesh_count(), 1);
    assert_eq!(renderer.cached_geo_texture_count(), 1);

    // 3. Back-to-front depth sorting of overlapping transparent objects:
    // Near red quad (x = +10 from anchor, alpha = 0.5) and Far blue quad (x = -10 from anchor, alpha = 0.5).
    // Regardless of whether near or far is listed first in geo_instances, back-to-front sorting
    // must draw far blue FIRST and near red SECOND (producing R > B at the center pixel).
    let near_red = RetainedGeoInstance {
        mesh_id: 1001,
        anchor_ecef: [anchor[0] + 10.0, anchor[1], anchor[2]],
        base_color: [1.0, 0.0, 0.0, 0.5],
        unlit: true,
        ..Default::default()
    };
    let far_blue = RetainedGeoInstance {
        mesh_id: 1001,
        anchor_ecef: [anchor[0] - 10.0, anchor[1], anchor[2]],
        base_color: [0.0, 0.0, 1.0, 0.5],
        unlit: true,
        ..Default::default()
    };
    retained.update_geo_objects(
        Arc::new(vec![Arc::clone(&base_mesh)]),
        Arc::new(vec![near_red.clone(), far_blue.clone()]),
    );
    let px_near_first = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    retained.update_geo_objects(
        Arc::new(vec![Arc::clone(&base_mesh)]),
        Arc::new(vec![far_blue, near_red]),
    );
    let px_far_first = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    let c_nf = &px_near_first[center_idx..center_idx + 4];
    let c_ff = &px_far_first[center_idx..center_idx + 4];
    assert_eq!(
        c_nf, c_ff,
        "transparent geo objects must render identically regardless of spawn order"
    );
    assert!(
        c_nf[2] > c_nf[0] + 35,
        "near red quad (0.5 alpha) over far blue quad (0.5 alpha) must composite red-dominant (R={}, B={})",
        c_nf[2],
        c_nf[0]
    );

    // 4. VRAM eviction: clearing geo objects and rendering >32 frames evicts unused geo_meshes & geo_textures.
    retained.update_geo_objects(Arc::default(), Arc::default());
    for _ in 0..36 {
        let _ = renderer
            .render_offscreen(&scene, w, h, false, true)
            .unwrap();
    }
    assert_eq!(
        renderer.cached_geo_mesh_count(),
        0,
        "unreferenced geo_meshes must be evicted from GPU VRAM after grace window"
    );
    assert_eq!(
        renderer.cached_geo_texture_count(),
        0,
        "unreferenced geo_textures must be evicted from GPU VRAM after grace window"
    );
}

#[test]
fn wgpu_2d_unlit_imagery_preserves_exact_brightness_across_srgb_and_non_srgb_swapchains() {
    let w = 64u32;
    let h = 64u32;
    let tile_rgb = [180u8, 140, 100];
    let tile_px = [tile_rgb[0], tile_rgb[1], tile_rgb[2], 255].repeat(256 * 256);
    let tex = Arc::new(RetainedTileTexture {
        id: 777,
        revision: 1,
        width: 256,
        height: 256,
        rgba8: Arc::new(tile_px),
    });

    // Horizontal XZ tile at Y = 0.0 (grid_res=2 winding matching Wgpu3DRenderer terrain index buffer)
    let tile_id = TileKeyId::new(10, 0, 0, 0);
    let mesh = Arc::new(RetainedTileMesh {
        key: tile_id,
        revision: 1,
        center_ecef: [0.0, 0.0, 0.0],
        grid_res: 2,
        has_skirts: false,
        vertices: Arc::new(vec![
            RteTileVertex::new([-5000.0, 0.0, 5000.0], [0.0, 1.0, 0.0], [0.0, 1.0]),
            RteTileVertex::new([5000.0, 0.0, 5000.0], [0.0, 1.0, 0.0], [1.0, 1.0]),
            RteTileVertex::new([-5000.0, 0.0, -5000.0], [0.0, 1.0, 0.0], [0.0, 0.0]),
            RteTileVertex::new([5000.0, 0.0, -5000.0], [0.0, 1.0, 0.0], [1.0, 0.0]),
        ]),
        bounding_radius: 7500.0,
    });

    // Camera ~4,240m away (> 3,500m aerial haze onset and within camera_uniforms far=5,000m) with zeroed sky_bottom in 2D mode
    let mut cam = camera_uniforms([0.0, 4_200.0, 600.0], [0.0, 0.0, 0.0], w, h);
    cam.background = Background3D::Solid(Color::rgba(0, 0, 0, 255));
    cam.day_night_strength = 0.0;
    cam.local_25d_blend = 0.0;
    cam.map_2d_morph = 1.0;

    for (fmt, unlit) in [
        (wgpu::TextureFormat::Bgra8Unorm, true),
        (wgpu::TextureFormat::Bgra8Unorm, false),
        (wgpu::TextureFormat::Bgra8UnormSrgb, true),
        (wgpu::TextureFormat::Bgra8UnormSrgb, false),
    ] {
        let Ok(mut renderer) = Wgpu3DRenderer::new_headless(fmt) else {
            return;
        };
        let frame = Arc::new(RetainedTerrainFrame {
            camera: cam,
            geometry_revision: 1,
            meshes: vec![Arc::clone(&mesh)],
            textures: vec![Arc::clone(&tex)],
            instances: vec![RetainedTileInstance {
                key: tile_id,
                mesh_revision: 1,
                center_ecef: [0.0, 0.0, 0.0],
                texture_id: Some(777),
                texture_revision: 1,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0, 1.0, 1.0, 1.0],
                unlit,
                night_texture_id: None,
                night_texture_revision: 0,
                night_uv_rect: [0.0, 0.0, 1.0, 1.0],
                ..Default::default()
            }],
            ..Default::default()
        });
        let retained = RetainedScene3D::new(cam);
        retained.update_terrain(frame);
        let scene = Scene3D::new().with_retained_handle(retained);
        let bgra = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
        let c = ((h / 2) * w + (w / 2)) as usize * 4;
        let (r, g, b) = (bgra[c + 2], bgra[c + 1], bgra[c]);
        assert!(
            (r as i32 - tile_rgb[0] as i32).abs() <= 2
                && (g as i32 - tile_rgb[1] as i32).abs() <= 2
                && (b as i32 - tile_rgb[2] as i32).abs() <= 2,
            "2D tile on {fmt:?} (unlit={unlit}) must preserve exact imagery RGB {tile_rgb:?} without gamma/haze darkening, got ({r}, {g}, {b})"
        );
    }
}

#[test]
fn wgpu_3d_ocean_vertex_wave_displacement_and_close_ground_micro_detail() {
    use strata_render::scene3d::{RetainedOceanSurface, RetainedOceanWaveTrain};

    let Ok(mut renderer) = Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) else {
        return;
    };
    let w = 96u32;
    let h = 96u32;

    // Flat uniform grey-brown swatch for close-ground (<50m) procedural micro-detail test.
    let swatch_rgba = [140u8, 132, 118, 255].repeat(64 * 64);
    let land_tex = Arc::new(RetainedTileTexture {
        id: 888,
        revision: 1,
        width: 64,
        height: 64,
        rgba8: Arc::new(swatch_rgba),
    });
    // Deep ocean blue swatch for ocean wave displacement & shading test.
    let ocean_rgba = [24u8, 62, 115, 255].repeat(64 * 64);
    let ocean_tex = Arc::new(RetainedTileTexture {
        id: 889,
        revision: 1,
        width: 64,
        height: 64,
        rgba8: Arc::new(ocean_rgba),
    });

    // Subdivided sea-level / flat land tile grid on XZ plane (Y = 0.0, normal +Y)
    let grid = 17u32;
    let span = 200.0f32;
    let mut verts = Vec::with_capacity((grid * grid) as usize);
    for r in 0..grid {
        let v = r as f32 / (grid - 1) as f32;
        let vz = (0.5 - v) * span;
        for c in 0..grid {
            let u = c as f32 / (grid - 1) as f32;
            let vx = (u - 0.5) * span;
            verts.push(RteTileVertex::new([vx, 0.0, vz], [0.0, 1.0, 0.0], [u, v]));
        }
    }
    let key = TileKeyId::new(15, 0, 0, 0);
    let mesh = Arc::new(RetainedTileMesh {
        key,
        revision: 1,
        center_ecef: [0.0, 0.0, 0.0],
        grid_res: grid,
        has_skirts: false,
        vertices: Arc::new(verts),
        bounding_radius: 150.0,
    });

    // 1. Ocean wave test: oblique view over ocean tile at t=0.0 vs t=3.0 (plus 2D bypass check)
    let mut base_ocean_cam = camera_uniforms([0.0, 26.0, 70.0], [0.0, 0.0, -10.0], w, h);
    base_ocean_cam.sun_dir = [0.35, 0.58, 0.72];
    base_ocean_cam.sun_color = [1.0, 0.96, 0.90];
    base_ocean_cam.ambient_color = [0.25, 0.30, 0.38];
    base_ocean_cam.day_night_strength = 1.0;
    base_ocean_cam.local_25d_blend = 1.0;
    base_ocean_cam.realistic_25d_sky = 1.0;
    base_ocean_cam.terrain_25d_lighting = 1.0;

    let render_ocean_at = |renderer: &mut Wgpu3DRenderer, t: f32, map_2d: f32| {
        let mut cam = base_ocean_cam;
        cam.time_s = t;
        cam.map_2d_morph = map_2d;
        let frame = Arc::new(RetainedTerrainFrame {
            camera: cam,
            geometry_revision: 1,
            meshes: vec![Arc::clone(&mesh)],
            textures: vec![Arc::clone(&ocean_tex)],
            instances: vec![RetainedTileInstance {
                key,
                mesh_revision: 1,
                center_ecef: [0.0, 0.0, 0.0],
                texture_id: Some(889),
                texture_revision: 1,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0, 1.0, 1.0, 1.0],
                unlit: false,
                night_texture_id: None,
                night_texture_revision: 0,
                night_uv_rect: [0.0, 0.0, 1.0, 1.0],
                ..Default::default()
            }],
            ocean: Some(Arc::new(RetainedOceanSurface {
                enabled: true,
                alt_fade: 1.0,
                wave_strength: 2.4,
                wave_scale: 1.0,
                glint_intensity: 1.6,
                origin_ecef: [0.0, 0.0, 0.0],
                basis_east: [1.0, 0.0, 0.0],
                basis_north: [0.0, 0.0, -1.0],
                basis_up: [0.0, 1.0, 0.0],
                train_a: RetainedOceanWaveTrain {
                    dir_en: [0.8, 0.6],
                    wind_speed_mps: 20.0,
                    phase_time_s: t,
                    weight: 1.0,
                },
                opacity: 1.0,
                ..Default::default()
            })),
            ..Default::default()
        });
        let retained = RetainedScene3D::new(cam);
        retained.update_terrain(frame);
        let scene = Scene3D::new().with_retained_handle(retained);
        renderer.render_offscreen(&scene, w, h, true, true).unwrap()
    };

    let px_t0 = render_ocean_at(&mut renderer, 0.0, 0.0);
    let px_t3 = render_ocean_at(&mut renderer, 3.0, 0.0);
    assert_eq!(
        px_t0, px_t3,
        "low-altitude TERRAIN_PULL_WGSL must not inject legacy Gerstner vertex waves (FFT ocean renders via GpuSceneExtension)"
    );

    // 2D mode must completely suppress ocean animation & lighting on the exact same scene
    let px_2d_0 = render_ocean_at(&mut renderer, 0.0, 1.0);
    let px_2d_3 = render_ocean_at(&mut renderer, 3.0, 1.0);
    assert_eq!(
        px_2d_0, px_2d_3,
        "Mode2D (map_2d_morph = 1.0) must bypass ocean wave shading completely"
    );

    // 2. Close-ground (<50m) procedural micro-detail test without ocean overlay
    let mut close_cam = camera_uniforms([0.0, 18.0, 8.0], [0.0, 0.0, 0.0], w, h);
    close_cam.sun_dir = [0.6, 0.68, 0.4];
    close_cam.day_night_strength = 1.0;
    close_cam.local_25d_blend = 1.0;
    close_cam.terrain_25d_lighting = 1.0;

    let close_frame = Arc::new(RetainedTerrainFrame {
        camera: close_cam,
        geometry_revision: 1,
        meshes: vec![mesh],
        textures: vec![land_tex],
        instances: vec![RetainedTileInstance {
            key,
            mesh_revision: 1,
            center_ecef: [0.0, 0.0, 0.0],
            texture_id: Some(888),
            texture_revision: 1,
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0, 1.0, 1.0, 1.0],
            unlit: false,
            night_texture_id: None,
            night_texture_revision: 0,
            night_uv_rect: [0.0, 0.0, 1.0, 1.0],
            ..Default::default()
        }],
        ..Default::default()
    });
    let close_retained = RetainedScene3D::new(close_cam);
    close_retained.update_terrain(close_frame);
    let close_scene = Scene3D::new().with_retained_handle(close_retained);
    let close_px = renderer
        .render_offscreen(&close_scene, w, h, true, true)
        .unwrap();
    let mut min_l = 255i32;
    let mut max_l = 0i32;
    for y in 24..72 {
        for x in 24..72 {
            let idx = (y * w + x) as usize * 4;
            let l = (close_px[idx + 2] as i32 * 3
                + close_px[idx + 1] as i32 * 6
                + close_px[idx] as i32)
                / 10;
            min_l = min_l.min(l);
            max_l = max_l.max(l);
        }
    }
    assert!(
        max_l - min_l >= 8,
        "close-ground (<50m) shader must synthesize crisp surface micro-detail over flat swatch (spread {}..{})",
        min_l,
        max_l
    );
}

#[test]
fn wgpu_mixed_close_ground_grid_topologies_render_all_tiles_cleanly() {
    let Ok(mut renderer) = Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) else {
        return;
    };
    let (w, h) = (128u32, 128u32);

    let make_grid_mesh =
        |key: TileKeyId, grid: u32, min_x: f32, max_x: f32, min_z: f32, max_z: f32| {
            let n = grid as usize;
            let mut verts = Vec::with_capacity(n * n + 4 * n);
            for row in 0..n {
                let v = row as f32 / (n - 1) as f32;
                // Notice z decreases northward so triangles face +Y up under CCW winding.
                let pz = max_z + (min_z - max_z) * v;
                for col in 0..n {
                    let u = col as f32 / (n - 1) as f32;
                    let px = min_x + (max_x - min_x) * u;
                    verts.push(RteTileVertex::new(
                        [px, 0.0, pz],
                        [0.0, 1.0, 0.0],
                        [u, 1.0 - v],
                    ));
                }
            }
            // Append 4*n skirt vertices matching build_terrain_grid_indices(grid, true).
            for col in 0..n {
                let mut v = verts[col];
                v.pos_u[1] -= 20.0;
                verts.push(v);
            }
            for row in 0..n {
                let mut v = verts[row * n + (n - 1)];
                v.pos_u[1] -= 20.0;
                verts.push(v);
            }
            for col in 0..n {
                let mut v = verts[(n - 1) * n + col];
                v.pos_u[1] -= 20.0;
                verts.push(v);
            }
            for row in 0..n {
                let mut v = verts[row * n];
                v.pos_u[1] -= 20.0;
                verts.push(v);
            }
            Arc::new(RetainedTileMesh {
                key,
                revision: 1,
                center_ecef: [0.0, 0.0, 0.0],
                grid_res: grid,
                has_skirts: true,
                vertices: Arc::new(verts),
                bounding_radius: 150.0,
            })
        };

    // Mix 17x17, 25x25, and 33x33 close-ground tiles in the exact same frame!
    let k_nw = TileKeyId::new(17, 10, 10, 0);
    let k_ne = TileKeyId::new(17, 11, 10, 0);
    let k_sw = TileKeyId::new(17, 10, 11, 0);
    let k_se = TileKeyId::new(17, 11, 11, 0);
    let meshes = vec![
        make_grid_mesh(k_nw, 17, -100.0, 0.0, -100.0, 0.0),
        make_grid_mesh(k_ne, 25, 0.0, 100.0, -100.0, 0.0),
        make_grid_mesh(k_sw, 33, -100.0, 0.0, 0.0, 100.0),
        make_grid_mesh(k_se, 17, 0.0, 100.0, 0.0, 100.0),
    ];
    let warm_tint = [0.90, 0.42, 0.20, 1.0];
    let instances = vec![k_nw, k_ne, k_sw, k_se]
        .into_iter()
        .map(|key| RetainedTileInstance {
            key,
            mesh_revision: 1,
            center_ecef: [0.0, 0.0, 0.0],
            texture_id: None,
            texture_revision: 0,
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            tint: warm_tint,
            unlit: true,
            night_texture_id: None,
            night_texture_revision: 0,
            night_uv_rect: [0.0, 0.0, 1.0, 1.0],
            ..Default::default()
        })
        .collect();

    let mut cam = camera_uniforms([0.0, 90.0, 1.0], [0.0, 0.0, 0.0], w, h);
    cam.background = Background3D::Solid(strata_style::Color::rgb(20, 110, 255));
    let frame = Arc::new(RetainedTerrainFrame {
        camera: cam,
        geometry_revision: 1,
        meshes,
        instances,
        ..Default::default()
    });
    let retained = RetainedScene3D::new(cam);
    retained.update_terrain(frame);
    let scene = Scene3D::new().with_retained_handle(retained);
    let px = renderer.render_offscreen(&scene, w, h, true, true).unwrap();

    // Every pixel in the central 80x80 covering all 4 quadrants must be warm terracotta (R > B),
    // never ripped into sawtooth voids exposing the blue background sky.
    let mut hole_count = 0usize;
    for y in 24..104 {
        for x in 24..104 {
            let idx = (y * w + x) as usize * 4;
            let b = px[idx];
            let r = px[idx + 2];
            if b >= r {
                hole_count += 1;
            }
        }
    }
    assert_eq!(
        hole_count, 0,
        "mixed close-ground tile grids (17x17, 25x25, 33x33) must all render solidly with zero index-stride holes"
    );
}

#[test]
fn wgpu_orbital_ocean_glint_renders_at_space_altitude_and_stays_clean_at_low_altitude() {
    use strata_render::scene3d::RetainedOceanSurface;

    let Ok(mut renderer) = Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) else {
        return;
    };
    let (w, h) = (128u32, 128u32);
    let r_earth = 6_378_137.0_f64;

    // Deep blue water tile so the orbital water heuristic identifies ocean pixels cleanly.
    let ocean_rgba = [14u8, 42, 108, 255].repeat(64 * 64);
    let ocean_tex = Arc::new(RetainedTileTexture {
        id: 890,
        revision: 1,
        width: 64,
        height: 64,
        rgba8: Arc::new(ocean_rgba),
    });

    // Large ocean tile at ECEF +X surface normal for orbital camera view (~320 km altitude).
    let anchor = [r_earth, 0.0, 0.0];
    let grid = 9u32;
    let span = 220_000.0_f32;
    let mut verts = Vec::with_capacity((grid * grid) as usize);
    for row in 0..grid {
        let v = row as f32 / (grid - 1) as f32;
        let py = (0.5 - v) * span;
        for col in 0..grid {
            let u = col as f32 / (grid - 1) as f32;
            let pz = (u - 0.5) * span;
            verts.push(RteTileVertex::new([0.0, py, pz], [1.0, 0.0, 0.0], [u, v]));
        }
    }
    let key = TileKeyId::new(6, 0, 0, 0);
    let mesh = Arc::new(RetainedTileMesh {
        key,
        revision: 1,
        center_ecef: anchor,
        grid_res: grid,
        has_skirts: false,
        vertices: Arc::new(verts),
        bounding_radius: span,
    });

    // Camera at 320 km altitude looking toward specular reflection of the sun across the ocean.
    let eye = [r_earth + 320_000.0, -140_000.0, 0.0];
    let mut cam = camera_uniforms(eye, anchor, w, h);
    let aspect = (w as f64) / (h as f64);
    let f = 1.0 / (45.0_f64.to_radians() * 0.5).tan();
    let near = 1_000.0_f64;
    let far = 2_000_000.0_f64;
    let range_inv = 1.0 / (near - far);
    cam.proj = [
        [(f / aspect) as f32, 0.0, 0.0, 0.0],
        [0.0, f as f32, 0.0, 0.0],
        [0.0, 0.0, (far * range_inv) as f32, -1.0],
        [0.0, 0.0, (near * far * range_inv) as f32, 0.0],
    ];
    cam.view_proj_rte = mul_mat4_col(&cam.proj, &cam.view_rot);
    cam.near = near as f32;
    cam.far = far as f32;
    cam.sun_dir = [0.916, 0.400, 0.0];
    cam.sun_color = [1.0, 0.96, 0.90];
    cam.day_night_strength = 1.0;

    let ocean_mask_tex = Arc::new(RetainedTileTexture {
        id: 891,
        revision: 1,
        width: 2,
        height: 2,
        rgba8: Arc::new([0u8, 0, 0, 255].repeat(4)), // R=0 => open ocean
    });

    let render_case = |renderer: &mut Wgpu3DRenderer,
                       land_mask: Option<Arc<RetainedTileTexture>>,
                       ocean: Option<Arc<RetainedOceanSurface>>| {
        let environment = land_mask.map(|lm| {
            Arc::new(strata_render::scene3d::RetainedEnvironmentAssets {
                revision: 1,
                land_mask: Some(lm),
                cloud_map: None,
                moon_texture: None,
                stars: None,
                skybox_cubemap: None,
            })
        });
        let frame = Arc::new(RetainedTerrainFrame {
            camera: cam,
            geometry_revision: 1,
            meshes: vec![Arc::clone(&mesh)],
            textures: vec![Arc::clone(&ocean_tex)],
            instances: vec![RetainedTileInstance {
                key,
                mesh_revision: 1,
                center_ecef: anchor,
                texture_id: Some(890),
                texture_revision: 1,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0, 1.0, 1.0, 1.0],
                unlit: false,
                ..Default::default()
            }],
            environment,
            ocean,
            ..Default::default()
        });
        let retained = RetainedScene3D::new(cam);
        retained.update_terrain(frame);
        let scene = Scene3D::new().with_retained_handle(retained);
        renderer.render_offscreen(&scene, w, h, true, true).unwrap()
    };

    let px_land_masked = render_case(&mut renderer, None, None);
    let px_orbital_ocean = render_case(
        &mut renderer,
        Some(ocean_mask_tex),
        Some(Arc::new(RetainedOceanSurface {
            enabled: true,
            glint_intensity: 2.0,
            opacity: 1.0,
            ..Default::default()
        })),
    );
    assert_ne!(
        px_land_masked, px_orbital_ocean,
        "space-altitude (>185 km) orbital specular ocean glint fallback must brighten ocean pixels"
    );
}

#[test]
fn wgpu_shadow_pass_caching_preserves_shadows_and_invalidates_on_sun_change() {
    let Ok(mut renderer) = Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm) else {
        return;
    };
    let (w, h) = (128u32, 128u32);
    let mut cam = camera_uniforms([0.0, 85.0, 95.0], [0.0, 0.0, 0.0], w, h);
    cam.local_25d_blend = 1.0;
    cam.realistic_25d_sky = 1.0;
    cam.terrain_25d_lighting = 1.0;
    cam.terrain_25d_shadows = 0.9;
    cam.shadow_map_size = 512;
    cam.sun_dir = [0.92, 0.39, 0.0];

    let grid = 17u32;
    let mut verts = Vec::with_capacity((grid * grid) as usize);
    for r in 0..grid {
        let vz = 40.0 - (r as f32 / (grid - 1) as f32) * 80.0;
        let v = r as f32 / (grid - 1) as f32;
        for c in 0..grid {
            let vx = -40.0 + (c as f32 / (grid - 1) as f32) * 80.0;
            let u = c as f32 / (grid - 1) as f32;
            let ridge_t = (1.0 - ((vx - 20.0).abs() / 10.0)).clamp(0.0, 1.0);
            verts.push(RteTileVertex::new(
                [vx, ridge_t * 34.0, vz],
                [0.0, 1.0, 0.0],
                [u, v],
            ));
        }
    }
    let mesh = Arc::new(RetainedTileMesh {
        key: TileKeyId::quadtree(12, 0, 0),
        revision: 1,
        center_ecef: [0.0, 0.0, 0.0],
        grid_res: grid,
        has_skirts: false,
        vertices: Arc::new(verts),
        bounding_radius: 75.0,
    });
    let tex = Arc::new(RetainedTileTexture {
        id: 101,
        revision: 1,
        width: 4,
        height: 4,
        rgba8: Arc::new([190u8, 190, 190, 255].repeat(16)),
    });
    let frame = Arc::new(RetainedTerrainFrame {
        camera: cam,
        geometry_revision: 1,
        meshes: vec![mesh],
        instances: vec![RetainedTileInstance {
            key: TileKeyId::quadtree(12, 0, 0),
            mesh_revision: 1,
            center_ecef: [0.0, 0.0, 0.0],
            texture_id: Some(101),
            texture_revision: 1,
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0, 1.0, 1.0, 1.0],
            unlit: false,
            ..Default::default()
        }],
        textures: vec![tex],
        ..Default::default()
    });
    let retained = RetainedScene3D::new(cam);
    retained.update_terrain(frame);
    let scene = Scene3D::new().with_retained_handle(retained.clone());

    // Frame 1 renders shadow map; Frame 2 hits shadow-pass cache and must match bit-for-bit.
    let px1 = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    let px2 = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    assert_eq!(
        px1, px2,
        "cached shadow pass must match initial shadow pass bit-for-bit"
    );

    // Flipping sun direction must invalidate the shadow-pass cache and shift the cast shadow.
    cam.sun_dir = [-0.92, 0.39, 0.0];
    retained.update_camera(cam);
    let px3 = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    assert_ne!(px1, px3, "moving sun_dir must invalidate cached shadow map");
}

#[test]
fn wgpu_2d_transition_has_no_pale_blue_flash_and_pole_seam_is_clean() {
    let mut renderer = match Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8UnormSrgb) {
        Ok(r) => r,
        Err(reason) => {
            eprintln!("[skip wgpu_2d_transition test] {}", reason);
            return;
        }
    };

    let (w, h) = (160u32, 120u32);
    let mut tex_px = vec![0u8; 4 * 4 * 4];
    for p in tex_px.as_chunks_mut::<4>().0 {
        *p = [72, 92, 64, 255];
    }
    let tile_tex = Arc::new(RetainedTileTexture {
        id: 991,
        revision: 1,
        width: 4,
        height: 4,
        rgba8: Arc::new(tex_px),
    });

    // Build a North Pole cap patch centered at (0, 0, R) so center vertex has dv = (0, 0, 1).
    let r_pole = 6_356_752.314_2f64;
    let grid = 5u32;
    let mut verts = Vec::with_capacity((grid * grid) as usize);
    for row in 0..grid {
        let fy = (row as f32 / (grid - 1) as f32) - 0.5;
        for col in 0..grid {
            let fx = (col as f32 / (grid - 1) as f32) - 0.5;
            verts.push(RteTileVertex::new(
                [fx * 900.0, fy * 900.0, 0.0],
                [0.0, 0.0, 1.0],
                [
                    col as f32 / (grid - 1) as f32,
                    row as f32 / (grid - 1) as f32,
                ],
            ));
        }
    }
    let key = TileKeyId::quadtree(12, 0, 0);
    let mesh = Arc::new(RetainedTileMesh {
        key,
        revision: 1,
        center_ecef: [0.0, 0.0, r_pole],
        grid_res: grid,
        has_skirts: false,
        vertices: Arc::new(verts),
        bounding_radius: 750.0,
    });

    // Regime A: Orbital 3D -> 2D must NEVER flash classic pale-blue sky at any intermediate morph!
    let orbital_cam = |morph: f32| {
        let mut cam = camera_uniforms(
            [0.0, -5_000_000.0, r_pole + 9_000_000.0],
            [0.0, 0.0, r_pole],
            w,
            h,
        );
        let k = (1.0 - morph).clamp(0.0, 1.0);
        cam.background = Background3D::VerticalGradient {
            top: Color::rgba((18.0 * k) as u8, (64.0 * k) as u8, (140.0 * k) as u8, 255),
            bottom: Color::rgba((135.0 * k) as u8, (206.0 * k) as u8, (250.0 * k) as u8, 255),
        };
        cam.map_2d_morph = morph;
        cam.local_25d_blend = 0.0;
        cam.stars_visible = morph < 0.85;
        cam.realistic_25d_sky = 1.0 - morph;
        cam.terrain_25d_lighting = 1.0 - morph;
        cam.day_night_strength = 1.0 - morph;
        cam.sun_dir = [0.3, 0.4, 0.86];
        cam.sun_color = [1.0, 0.96, 0.90];
        cam
    };
    let init_cam = orbital_cam(0.0);
    let frame = Arc::new(RetainedTerrainFrame {
        camera: init_cam,
        geometry_revision: 1,
        meshes: vec![mesh],
        textures: vec![tile_tex],
        instances: vec![RetainedTileInstance {
            key,
            mesh_revision: 1,
            center_ecef: [0.0, 0.0, r_pole],
            texture_id: Some(991),
            texture_revision: 1,
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0, 1.0, 1.0, 1.0],
            unlit: false,
            ..Default::default()
        }],
        ..Default::default()
    });
    let retained = RetainedScene3D::new(init_cam);
    retained.update_terrain(frame);
    let scene = Scene3D::new().with_retained_handle(retained.clone());

    for morph in [0.06f32, 0.15, 0.40, 0.70, 0.95] {
        retained.update_camera(orbital_cam(morph));
        let bgra = renderer
            .render_offscreen(&scene, w, h, true, true)
            .expect("wgpu orbital intermediate 2D morph frame");
        let corner = ((4 * w + 4) * 4) as usize;
        let corner_b = bgra[corner];
        let corner_r = bgra[corner + 2];
        assert!(
            corner_b <= 48 && corner_b.saturating_sub(corner_r) <= 24,
            "unexpected pale-blue flash in orbital sky at map_2d_morph={morph}: BGRA={:?}",
            &bgra[corner..corner + 4]
        );
    }

    // Regime B: Local 2.5D -> 2D must monotonically fade daytime sky/haze down to dark without spiking bluer mid-morph.
    let local_cam = |morph: f32| {
        let mut cam = camera_uniforms([0.0, -800.0, r_pole + 1_200.0], [0.0, 0.0, r_pole], w, h);
        let k = (1.0 - morph).clamp(0.0, 1.0);
        cam.background = Background3D::VerticalGradient {
            top: Color::rgba((18.0 * k) as u8, (64.0 * k) as u8, (140.0 * k) as u8, 255),
            bottom: Color::rgba((135.0 * k) as u8, (206.0 * k) as u8, (250.0 * k) as u8, 255),
        };
        cam.map_2d_morph = morph;
        cam.local_25d_blend = 1.0 - morph;
        cam.stars_visible = morph < 0.85;
        cam.realistic_25d_sky = 1.0 - morph;
        cam.terrain_25d_lighting = 1.0 - morph;
        cam.day_night_strength = 0.0;
        cam.sun_dir = [0.3, 0.4, 0.86];
        cam.sun_color = [1.0, 0.96, 0.90];
        cam
    };
    let mut prev_sky_b = 255u8;
    for morph in [0.0f32, 0.25, 0.50, 0.75, 0.95, 1.0] {
        retained.update_camera(local_cam(morph));
        let bgra = renderer
            .render_offscreen(&scene, w, h, true, true)
            .expect("wgpu local 2.5D intermediate 2D morph frame");
        let corner = ((4 * w + 4) * 4) as usize;
        let corner_b = bgra[corner];
        assert!(
            corner_b <= prev_sky_b.saturating_add(4),
            "2.5D sky blue channel must decrease monotonically during 2D transition: prev={prev_sky_b}, cur={corner_b} at morph={morph}"
        );
        if (morph - 0.95).abs() < 1e-3 {
            assert!(
                corner_b <= 75,
                "at morph=0.95 sRGB 5% background should already be dim, got corner_b={corner_b}"
            );
        }
        prev_sky_b = corner_b;
        let center = (((h / 2) * w + (w / 2)) * 4) as usize;
        let c_b = bgra[center];
        let c_g = bgra[center + 1];
        assert!(
            c_g >= c_b,
            "North Pole center terrain must keep natural green tint without blue wash at morph={morph}: BGRA={:?}",
            &bgra[center..center + 4]
        );
    }
    assert_eq!(
        prev_sky_b, 0,
        "2D sky must reach exact black by morph=1.0, got corner_b={prev_sky_b}"
    );
}

#[test]
fn wgpu_preferred_limits_raises_storage_binding_within_adapter_caps() {
    let instance = wgpu::Instance::default();
    let Some(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
            }))
        })
    else {
        eprintln!("[skip preferred_wgpu_limits test] no wgpu adapter available");
        return;
    };

    let adapter_limits = adapter.limits();
    let limits = strata_render::gpu_wgpu::preferred_wgpu_limits(&adapter);

    assert!(
        limits.max_storage_buffer_binding_size <= adapter_limits.max_storage_buffer_binding_size,
        "preferred max_storage_buffer_binding_size must never exceed adapter limits"
    );
    assert!(
        limits.max_buffer_size <= adapter_limits.max_buffer_size,
        "preferred max_buffer_size must never exceed adapter limits"
    );
    let expected_storage = adapter_limits
        .max_storage_buffer_binding_size
        .min(512 * 1024 * 1024);
    assert_eq!(
        limits.max_storage_buffer_binding_size, expected_storage,
        "preferred_wgpu_limits should raise max_storage_buffer_binding_size up to min(adapter, 512 MiB)"
    );
    let expected_buf = adapter_limits.max_buffer_size.min(512 * 1024 * 1024);
    assert_eq!(
        limits.max_buffer_size, expected_buf,
        "preferred_wgpu_limits should raise max_buffer_size up to min(adapter, 512 MiB)"
    );
}

#[test]
fn wgpu_steep_angle_ocean_zoom_preserves_luminance_without_darkening() {
    let mut renderer = match Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8UnormSrgb) {
        Ok(r) => r,
        Err(reason) => {
            eprintln!("[skip wgpu_steep_angle_ocean_zoom test] {}", reason);
            return;
        }
    };

    let (w, h) = (128u32, 128u32);
    // Sunlit open-ocean satellite swatch (mid-bright pelagic blue in sRGB).
    let ocean_rgba = [36u8, 92, 152, 255].repeat(64 * 64);
    let ocean_tex = Arc::new(RetainedTileTexture {
        id: 1120,
        revision: 1,
        width: 64,
        height: 64,
        rgba8: Arc::new(ocean_rgba),
    });

    let grid = 17u32;
    let span = 200.0f32;
    let mut verts = Vec::with_capacity((grid * grid) as usize);
    for r in 0..grid {
        let v = r as f32 / (grid - 1) as f32;
        for c in 0..grid {
            let u = c as f32 / (grid - 1) as f32;
            verts.push(RteTileVertex::new(
                [(u - 0.5) * span, 0.0, (v - 0.5) * span],
                [0.0, 1.0, 0.0],
                [u, v],
            ));
        }
    }
    let key = TileKeyId::new(10, 512, 384, 0);
    let mesh = Arc::new(RetainedTileMesh {
        key,
        revision: 1,
        center_ecef: [0.0, 0.0, 0.0],
        bounding_radius: span,
        grid_res: grid,
        has_skirts: false,
        vertices: Arc::new(verts),
    });

    // Steep near-nadir view (ndotv ~ 0.96), sunlit overhead, representing top-down zoom below 520 km.
    let mut cam = camera_uniforms([0.0, 140.0, 40.0], [0.0, 0.0, 0.0], w, h);
    cam.sun_dir = [0.22, 0.88, 0.42];
    cam.sun_color = [1.0, 0.98, 0.95];
    cam.ambient_color = [0.25, 0.30, 0.38];
    cam.day_night_strength = 0.0;
    cam.local_25d_blend = 0.0;

    let render_with_ocean_fade = |renderer: &mut Wgpu3DRenderer, alt_fade: f32| -> (f32, f32) {
        use strata_render::scene3d::{RetainedOceanSurface, RetainedOceanWaveTrain};
        let ocean = Arc::new(RetainedOceanSurface {
            enabled: alt_fade > 0.0,
            origin_ecef: [0.0, 0.0, 0.0],
            basis_east: [1.0, 0.0, 0.0],
            basis_north: [0.0, 0.0, -1.0],
            basis_up: [0.0, 1.0, 0.0],
            train_a: RetainedOceanWaveTrain {
                dir_en: [0.8, 0.6],
                wind_speed_mps: 6.0,
                phase_time_s: 1.5,
                weight: 1.0,
            },
            wave_strength: 0.8,
            wave_scale: 1.0,
            glint_intensity: 0.6,
            opacity: 1.0,
            alt_fade,
            ..Default::default()
        });
        let frame = Arc::new(RetainedTerrainFrame {
            camera: cam,
            geometry_revision: 1,
            meshes: vec![Arc::clone(&mesh)],
            textures: vec![Arc::clone(&ocean_tex)],
            instances: vec![RetainedTileInstance {
                key,
                mesh_revision: 1,
                center_ecef: [0.0, 0.0, 0.0],
                texture_id: Some(1120),
                texture_revision: 1,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0, 1.0, 1.0, 1.0],
                unlit: false,
                ..Default::default()
            }],
            ocean: Some(ocean),
            ..Default::default()
        });
        let retained = RetainedScene3D::new(cam);
        retained.update_terrain(frame);
        let scene = Scene3D::new().with_retained_handle(retained);
        let bgra = renderer.render_offscreen(&scene, w, h, true, true).unwrap();

        let mut sum_luma = 0.0f32;
        let mut sum_blue = 0.0f32;
        let mut count = 0.0f32;
        for y in (h / 3)..(2 * h / 3) {
            for x in (w / 3)..(2 * w / 3) {
                let idx = ((y * w + x) * 4) as usize;
                let b = bgra[idx] as f32;
                let g = bgra[idx + 1] as f32;
                let r = bgra[idx + 2] as f32;
                sum_luma += 0.2126 * r + 0.7152 * g + 0.0722 * b;
                sum_blue += b;
                count += 1.0;
            }
        }
        (sum_luma / count, sum_blue / count)
    };

    let (luma_orbital, blue_orbital) = render_with_ocean_fade(&mut renderer, 0.0);
    let (luma_zoomed, blue_zoomed) = render_with_ocean_fade(&mut renderer, 1.0);

    assert!(
        luma_zoomed >= luma_orbital * 0.94,
        "steep top-down ocean zoom must not visibly darken ocean luminance (orbital={luma_orbital:.2}, zoomed={luma_zoomed:.2})"
    );
    assert!(
        blue_zoomed >= blue_orbital * 0.94,
        "steep top-down ocean zoom must preserve ocean blue tone (orbital_b={blue_orbital:.2}, zoomed_b={blue_zoomed:.2})"
    );
}

#[test]
fn wgpu_headless_rgba8_constructor_and_texture_format_reexport() {
    // Verify callers can name WgpuTextureFormat directly from strata_render without a wgpu dep.
    let fmt: strata_render::WgpuTextureFormat = strata_render::WgpuTextureFormat::Rgba8Unorm;
    assert_eq!(fmt, strata_render::gpu_wgpu::TextureFormat::Rgba8Unorm);

    let Ok(mut renderer) = strata_render::Wgpu3DRenderer::new_headless_rgba8() else {
        return;
    };
    let scene = Scene3D::new().with_background(Background3D::Solid(Color::rgba(32, 96, 192, 255)));
    let px = renderer
        .render_offscreen(&scene, 32, 32, true, true)
        .expect("headless rgba8 render");
    assert_eq!(px.len(), 32 * 32 * 4);
    // new_headless_rgba8() renders directly to Rgba8Unorm ([R, G, B, A]).
    let center = ((16 * 32 + 16) * 4) as usize;
    assert_eq!(
        &px[center..center + 4],
        &[32, 96, 192, 255],
        "expected exact RGBA8 solid blue background pixel"
    );
}

#[test]
fn declarative_scene3d_cache_fingerprint_tracks_all_material_fields() {
    use strata_render::scene3d::{Geometry3D, Material3D, Mesh3D, TexturedMaterial3D, UvTransform};
    use strata_render::texture3d::TextureId;

    let make_scene = |mat: Material3D| {
        let mut s = Scene3D::new();
        s.meshes.push(Mesh3D::new(
            Geometry3D::Sphere {
                radius: 1.0,
                width_segments: 12,
                height_segments: 12,
            },
            mat,
        ));
        s
    };

    let base = make_scene(Material3D::Standard {
        color: Color::rgba(180, 120, 80, 255),
        roughness: 0.4,
        metalness: 0.2,
        emissive: None,
    });
    let fp_base = base.cache_fingerprint();

    let diff_color = make_scene(Material3D::Standard {
        color: Color::rgba(80, 120, 180, 255),
        roughness: 0.4,
        metalness: 0.2,
        emissive: None,
    });
    let diff_roughness = make_scene(Material3D::Standard {
        color: Color::rgba(180, 120, 80, 255),
        roughness: 0.9,
        metalness: 0.2,
        emissive: None,
    });
    let diff_metalness = make_scene(Material3D::Standard {
        color: Color::rgba(180, 120, 80, 255),
        roughness: 0.4,
        metalness: 0.95,
        emissive: None,
    });
    let diff_emissive = make_scene(Material3D::Standard {
        color: Color::rgba(180, 120, 80, 255),
        roughness: 0.4,
        metalness: 0.2,
        emissive: Some(Color::rgba(255, 64, 0, 255)),
    });
    let phys_a = make_scene(
        Material3D::physical(Color::rgba(180, 120, 80, 255))
            .with_roughness(0.4)
            .with_metalness(0.2)
            .with_clearcoat(0.0),
    );
    let phys_b = make_scene(
        Material3D::physical(Color::rgba(180, 120, 80, 255))
            .with_roughness(0.4)
            .with_metalness(0.2)
            .with_clearcoat(1.0),
    );
    let tex_a = make_scene(Material3D::Textured(TexturedMaterial3D::new(TextureId(1))));
    let tex_b = make_scene(Material3D::Textured(
        TexturedMaterial3D::new(TextureId(1))
            .with_tint(Color::rgba(255, 100, 100, 255))
            .with_uv_transform(UvTransform::IDENTITY),
    ));

    assert_ne!(
        fp_base,
        diff_color.cache_fingerprint(),
        "color must affect fingerprint"
    );
    assert_ne!(
        fp_base,
        diff_roughness.cache_fingerprint(),
        "roughness must affect fingerprint"
    );
    assert_ne!(
        fp_base,
        diff_metalness.cache_fingerprint(),
        "metalness must affect fingerprint"
    );
    assert_ne!(
        fp_base,
        diff_emissive.cache_fingerprint(),
        "emissive must affect fingerprint"
    );
    assert_ne!(
        phys_a.cache_fingerprint(),
        phys_b.cache_fingerprint(),
        "clearcoat must affect fingerprint"
    );
    assert_ne!(
        tex_a.cache_fingerprint(),
        tex_b.cache_fingerprint(),
        "textured tint must affect fingerprint"
    );
}

#[test]
fn declarative_scene3d_meshes_render_pbr_materials_and_euler_rotations_in_wgpu() {
    use strata_render::scene3d::{Camera3D, Geometry3D, Light3D, Material3D, Mesh3D, Transform3D};

    let Ok(mut renderer) = Wgpu3DRenderer::new_headless_rgba8() else {
        return;
    };
    let (w, h) = (128u32, 128u32);

    let make_scene = |mat: Material3D, rotation: [f32; 3]| {
        let mut scene =
            Scene3D::new().with_background(Background3D::Solid(Color::rgba(0, 0, 0, 255)));
        scene.camera = Camera3D::Perspective {
            fov_horizontal_deg: 45.0,
            near: 0.1,
            far: 100.0,
            position: [0.0, 0.0, 6.0],
            target: [0.0, 0.0, 0.0],
        };
        scene.lights.push(Light3D::Directional {
            position: [0.6, 0.7, 0.4],
            color: Color::rgba(255, 250, 240, 255),
            intensity: 1.5,
            cast_shadow: false,
        });
        scene.lights.push(Light3D::Ambient {
            color: Color::rgba(50, 55, 65, 255),
            intensity: 0.5,
        });
        let mesh = Mesh3D::new(
            Geometry3D::Box {
                width: 3.0,
                height: 0.7,
                depth: 0.7,
            },
            mat,
        )
        .with_transform(Transform3D {
            position: [0.0, 0.0, 0.0],
            rotation,
            scale: [1.0, 1.0, 1.0],
        });
        scene.meshes.push(mesh);
        scene
    };

    // 1. Horizontal bar (rot=0) vs 90-degree Z-rotated vertical bar: top pixel only hit when rotated!
    let mat_standard = Material3D::Standard {
        color: Color::rgba(220, 200, 180, 255),
        roughness: 0.85,
        metalness: 0.0,
        emissive: None,
    };
    let horizontal = make_scene(mat_standard.clone(), [0.0, 0.0, 0.0]);
    let vertical = make_scene(
        mat_standard.clone(),
        [0.0, 0.0, std::f32::consts::FRAC_PI_2],
    );
    let px_h = renderer
        .render_offscreen(&horizontal, w, h, true, true)
        .unwrap();
    let px_v = renderer
        .render_offscreen(&vertical, w, h, true, true)
        .unwrap();

    let is_lit = |buf: &[u8], x: u32, y: u32| -> bool {
        let i = ((y * w + x) * 4) as usize;
        buf[i] > 10 || buf[i + 1] > 10 || buf[i + 2] > 10
    };
    // Probe (w/2, h/4) — above the horizontal bar, squarely inside the 90°-rotated vertical bar.
    assert!(
        !is_lit(&px_h, w / 2, h / 4),
        "unrotated horizontal bar should not cover upper-middle pixel"
    );
    assert!(
        is_lit(&px_v, w / 2, h / 4),
        "90-degree Z-rotated declarative Mesh3D must cover upper-middle pixel"
    );

    // 2. Emissive PBR update on the SAME Scene3D (mutated in place) must invalidate fallback cache
    //    and visibly glow bright green even in shadow.
    let mut emissive_scene = make_scene(mat_standard, [0.0, 0.0, 0.0]);
    let px_matte = renderer
        .render_offscreen(&emissive_scene, w, h, true, true)
        .unwrap();
    emissive_scene.meshes[0].material = Material3D::Standard {
        color: Color::rgba(40, 40, 40, 255),
        roughness: 0.2,
        metalness: 0.9,
        emissive: Some(Color::rgba(0, 255, 80, 255)),
    };
    let px_emissive = renderer
        .render_offscreen(&emissive_scene, w, h, true, true)
        .unwrap();
    let center = (((h / 2) * w + (w / 2)) * 4) as usize;
    assert_ne!(
        px_matte, px_emissive,
        "mutating Material3D on declarative Scene3D must invalidate fallback cache and change pixels"
    );
    assert!(
        px_emissive[center + 1] > 180 && px_emissive[center + 1] > px_emissive[center + 2] + 40,
        "emissive green Material3D must glow green at center pixel, got bgra={:?}",
        &px_emissive[center..center + 4]
    );
}

#[test]
fn wgpu_retained_geo_extended_pbr_maps_culling_wireframe_and_shadows() {
    let Ok(mut renderer) = Wgpu3DRenderer::new_headless_rgba8() else {
        return;
    };
    let (w, h) = (128u32, 128u32);
    let anchor = [0.0_f64, 0.0_f64, 0.0_f64];
    let eye = [0.0_f64, 0.0_f64, 30.0_f64];
    let mut cam = camera_uniforms(eye, anchor, w, h);
    cam.background = Background3D::Solid(Color::rgba(0, 0, 0, 255));
    cam.sun_dir = [0.0, 0.0, 1.0];
    cam.sun_color = [1.0, 1.0, 1.0];
    cam.ambient_color = [0.35, 0.35, 0.35];
    cam.day_night_strength = 0.0;

    // Front-facing quad (CCW from +Z: normal = +Z).
    let front_quad = Arc::new(RetainedMeshAsset {
        id: 8001,
        revision: 1,
        vertices: Arc::new(vec![
            RteTileVertex::new([-8.0, -8.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
            RteTileVertex::new([8.0, -8.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
            RteTileVertex::new([8.0, 8.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0]),
            RteTileVertex::new([-8.0, 8.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
        ]),
        indices: Arc::new(vec![0, 1, 2, 0, 2, 3]),
        vertex_colors: None,
        albedo_texture: None,
    });
    // Back-facing quad (CW from +Z: culled when double_sided == false).
    let back_quad = Arc::new(RetainedMeshAsset {
        id: 8002,
        revision: 1,
        vertices: Arc::clone(&front_quad.vertices),
        indices: Arc::new(vec![0, 2, 1, 0, 3, 2]),
        vertex_colors: None,
        albedo_texture: None,
    });

    let mk_tex = |id: u64, rgba: [u8; 4]| {
        Arc::new(RetainedTileTexture {
            id,
            revision: 1,
            width: 2,
            height: 2,
            rgba8: Arc::new(rgba.repeat(4)),
        })
    };

    let center = (((h / 2) * w + (w / 2)) * 4) as usize;
    let retained = RetainedScene3D::new(cam);
    let scene = Scene3D::new().with_retained_handle(retained.clone());

    // 1. Backface culling: double_sided = true renders back_quad; double_sided = false culls it.
    let back_double = RetainedGeoInstance {
        mesh_id: 8002,
        anchor_ecef: anchor,
        base_color: [0.8, 0.8, 0.8, 1.0],
        double_sided: true,
        ..Default::default()
    };
    retained.update_geo_objects(
        Arc::new(vec![Arc::clone(&front_quad), Arc::clone(&back_quad)]),
        Arc::new(vec![back_double.clone()]),
    );
    let px_ds = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    assert!(
        px_ds[center + 2] > 40,
        "double_sided=true must draw back-facing quad, got {:?}",
        &px_ds[center..center + 4]
    );

    let back_culled = back_double.with_double_sided(false);
    retained.update_geo_objects(
        Arc::new(vec![Arc::clone(&front_quad), Arc::clone(&back_quad)]),
        Arc::new(vec![back_culled]),
    );
    let px_culled = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    assert_eq!(
        &px_culled[center..center + 3],
        &[0, 0, 0],
        "double_sided=false must cull CW back-facing quad"
    );

    // 2. AO texture darkens ambient lighting, emissive texture adds bright glow, and
    //    normal/metallic-roughness/clearcoat/wireframe/shadow flags all bind & draw cleanly.
    let base_lit = RetainedGeoInstance {
        mesh_id: 8001,
        anchor_ecef: anchor,
        base_color: [0.6, 0.6, 0.6, 1.0],
        roughness: 0.5,
        metalness: 0.1,
        ..Default::default()
    };
    retained.update_geo_objects(
        Arc::new(vec![Arc::clone(&front_quad)]),
        Arc::new(vec![base_lit.clone()]),
    );
    let px_base = renderer.render_offscreen(&scene, w, h, true, true).unwrap();

    let ao_dark = base_lit
        .clone()
        .with_ao_texture(mk_tex(9101, [10, 10, 10, 255]));
    retained.update_geo_objects(
        Arc::new(vec![Arc::clone(&front_quad)]),
        Arc::new(vec![ao_dark]),
    );
    let px_ao = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    assert!(
        px_ao[center + 2] < px_base[center + 2],
        "dark ao_texture must darken shaded surface (base_r={}, ao_r={})",
        px_base[center + 2],
        px_ao[center + 2]
    );

    let full_pbr = base_lit
        .clone()
        .with_normal_texture(mk_tex(9102, [128, 128, 255, 255]))
        .with_metallic_roughness_texture(mk_tex(9103, [0, 80, 220, 255]))
        .with_ao_texture(mk_tex(9104, [255, 255, 255, 255]))
        .with_emissive_texture(mk_tex(9105, [255, 30, 180, 255]))
        .with_clearcoat(0.85)
        .with_cast_shadows(false)
        .with_receive_shadows(false);
    retained.update_geo_objects(
        Arc::new(vec![Arc::clone(&front_quad)]),
        Arc::new(vec![full_pbr.clone()]),
    );
    let px_emissive = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    assert!(
        px_emissive[center + 2] > 200 && px_emissive[center] > 140,
        "emissive_texture must brighten magenta channels at center, got {:?}",
        &px_emissive[center..center + 4]
    );

    // 3. Wireframe flag must render cleanly whether or not adapter supports POLYGON_MODE_LINE.
    let wire = full_pbr.with_wireframe(true);
    retained.update_geo_objects(
        Arc::new(vec![Arc::clone(&front_quad)]),
        Arc::new(vec![wire]),
    );
    let px_wire = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
    assert_eq!(px_wire.len(), (w * h * 4) as usize);
}

#[test]
fn gpu_tile_crossfade_blends_parent_and_child_textures_smoothly() {
    let Ok(mut renderer) = strata_render::Wgpu3DRenderer::new_headless_rgba8() else {
        return;
    };
    let (w, h) = (64u32, 64u32);
    let key = TileKeyId::quadtree(6, 10, 12);
    let verts = vec![
        RteTileVertex::new([-20.0, -20.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
        RteTileVertex::new([20.0, -20.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
        RteTileVertex::new([-20.0, 20.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
        RteTileVertex::new([20.0, 20.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0]),
    ];
    let mesh = Arc::new(RetainedTileMesh {
        key,
        revision: 1,
        center_ecef: [0.0, 0.0, 0.0],
        bounding_radius: 40.0,
        grid_res: 2,
        has_skirts: false,
        vertices: Arc::new(verts),
    });
    let parent_tex = Arc::new(RetainedTileTexture {
        id: 77001,
        revision: 1,
        width: 4,
        height: 4,
        rgba8: Arc::new([220u8, 20, 20, 255].repeat(16)), // pure red parent
    });
    let child_tex = Arc::new(RetainedTileTexture {
        id: 77002,
        revision: 1,
        width: 4,
        height: 4,
        rgba8: Arc::new([20u8, 20, 220, 255].repeat(16)), // pure blue child
    });
    let cam = camera_uniforms([0.0, 0.0, 20.0], [0.0, 0.0, 0.0], w, h);

    let render_alpha = |renderer: &mut strata_render::Wgpu3DRenderer, alpha: f32| -> [u8; 4] {
        let frame = Arc::new(RetainedTerrainFrame {
            camera: cam,
            geometry_revision: 1,
            meshes: vec![Arc::clone(&mesh)],
            textures: vec![Arc::clone(&parent_tex), Arc::clone(&child_tex)],
            instances: vec![RetainedTileInstance {
                key,
                mesh_revision: 1,
                center_ecef: [0.0, 0.0, 0.0],
                texture_id: Some(child_tex.id),
                texture_revision: 1,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0, 1.0, 1.0, 1.0],
                unlit: true,
                blend_texture_id: Some(parent_tex.id),
                blend_texture_revision: 1,
                blend_uv_rect: [0.0, 0.0, 0.5, 0.5],
                blend_alpha: alpha,
                ..Default::default()
            }],
            ..Default::default()
        });
        let retained = RetainedScene3D::new(cam);
        retained.update_terrain(frame);
        let scene = Scene3D::new().with_retained_handle(retained);
        let rgba = renderer.render_offscreen(&scene, w, h, true, true).unwrap();
        let c = (((h / 2) * w + (w / 2)) * 4) as usize;
        [rgba[c], rgba[c + 1], rgba[c + 2], rgba[c + 3]]
    };

    let px_0 = render_alpha(&mut renderer, 0.0);
    let px_mid = render_alpha(&mut renderer, 0.5);
    let px_1 = render_alpha(&mut renderer, 1.0);

    assert!(
        px_0[0] > 180 && px_0[2] < 45,
        "alpha=0.0 must render 100% parent red texture, got {px_0:?}"
    );
    assert!(
        px_mid[0] > 90 && px_mid[0] < 160 && px_mid[2] > 90 && px_mid[2] < 160,
        "alpha=0.5 must smoothly blend parent red and child blue, got {px_mid:?}"
    );
    assert!(
        px_1[2] > 180 && px_1[0] < 45,
        "alpha=1.0 must render 100% child blue texture, got {px_1:?}"
    );
}

#[test]
fn retained_scene_render_to_rgba8_transparent_background_supersampling_and_non_mutation() {
    use strata_render::scene3d::{RetainedGeoInstance, RetainedMeshAsset};
    use strata_render::{OffscreenRenderOptions, OffscreenRgbaImage};

    let mut cam = camera_uniforms([0.0, 0.0, 6.0], [0.0, 0.0, 0.0], 96, 96);
    cam.background = Background3D::Solid(Color::rgba(30, 60, 180, 255));
    cam.stars_visible = true;
    cam.stars_intensity = 1.0;
    cam.realistic_25d_sky = 0.8;
    cam.sun_dir = [0.2, 0.3, 0.93];
    cam.sun_color = [1.0, 1.0, 1.0];
    cam.ambient_color = [0.45, 0.45, 0.45];

    // Build a bright red quad rotated ~35 deg so diagonal edges produce anti-aliased silhouettes.
    let c = 0.819f32; // cos(35 deg)
    let s = 0.574f32; // sin(35 deg)
    let rot = |x: f32, y: f32| [x * c - y * s, x * s + y * c, 0.0];
    let p0 = rot(-1.2, -1.2);
    let p1 = rot(1.2, -1.2);
    let p2 = rot(1.2, 1.2);
    let p3 = rot(-1.2, 1.2);
    let quad_asset = Arc::new(RetainedMeshAsset {
        id: 88001,
        revision: 1,
        vertices: Arc::new(vec![
            RteTileVertex::new(p0, [0.0, 0.0, 1.0], [0.0, 0.0]),
            RteTileVertex::new(p1, [0.0, 0.0, 1.0], [1.0, 0.0]),
            RteTileVertex::new(p2, [0.0, 0.0, 1.0], [1.0, 1.0]),
            RteTileVertex::new(p3, [0.0, 0.0, 1.0], [0.0, 1.0]),
        ]),
        indices: Arc::new(vec![0, 1, 2, 0, 2, 3]),
        vertex_colors: None,
        albedo_texture: None,
    });
    let inst = RetainedGeoInstance {
        mesh_id: 88001,
        anchor_ecef: [0.0, 0.0, 0.0],
        model_cols: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        base_color: [0.95, 0.12, 0.08, 1.0],
        emissive_rgb: [0.65, 0.05, 0.02],
        double_sided: true,
        ..Default::default()
    };

    let retained = RetainedScene3D::new(cam);
    retained.update_geo_objects(Arc::new(vec![quad_asset]), Arc::new(vec![inst]));

    // 1. Capture with 2x2 supersampling + transparent background directly on RetainedScene3D.
    let opts_transparent = OffscreenRenderOptions::new(96, 96)
        .with_supersample(2)
        .with_msaa_samples(4)
        .with_transparent_background(true);
    let img = match retained.render_to_rgba8(&opts_transparent) {
        Ok(img) => img,
        Err(_) => return, // headless environment without any GPU adapter
    };
    assert_eq!(img.width, 96);
    assert_eq!(img.height, 96);
    assert_eq!(img.effective_supersample, 2);
    assert_eq!(img.rgba8.len(), 96 * 96 * 4);

    // Corners must be exact transparent [0, 0, 0, 0] (sky, stars, 2.5D atmosphere suppressed).
    let corner = [img.rgba8[0], img.rgba8[1], img.rgba8[2], img.rgba8[3]];
    assert_eq!(
        corner,
        [0, 0, 0, 0],
        "transparent_background capture must clear untouched corners to [0,0,0,0]"
    );

    // Center must be opaque bright red.
    let mid = ((48 * 96 + 48) * 4) as usize;
    let center = [
        img.rgba8[mid],
        img.rgba8[mid + 1],
        img.rgba8[mid + 2],
        img.rgba8[mid + 3],
    ];
    assert!(
        center[0] > 180 && center[2] < 80 && center[3] == 255,
        "center CAD surface must be opaque crimson, got {center:?}"
    );

    // Anti-aliased diagonal silhouette edge pixels must have partial alpha AND straight-alpha
    // unpremultiplied red color (zero dark fringe halo).
    let edge_pixels: Vec<[u8; 4]> = (0..img.rgba8.len())
        .step_by(4)
        .filter(|&i| img.rgba8[i + 3] > 20 && img.rgba8[i + 3] < 235)
        .map(|i| {
            [
                img.rgba8[i],
                img.rgba8[i + 1],
                img.rgba8[i + 2],
                img.rgba8[i + 3],
            ]
        })
        .collect();
    assert!(
        !edge_pixels.is_empty(),
        "2x2 supersampled rotated silhouette must produce anti-aliased edge pixels"
    );
    let halo_free = edge_pixels
        .iter()
        .all(|px| px[0] > 140 && px[0] > px[2] + 80);
    assert!(
        halo_free,
        "transparent supersample resolve must output halo-free straight RGBA (sample edges: {:?})",
        &edge_pixels[..edge_pixels.len().min(6)]
    );

    // Live RetainedScene3D camera must remain 100% untouched.
    let live_cam = retained.camera();
    assert_eq!(live_cam.background, cam.background);
    assert!(live_cam.stars_visible);
    assert!((live_cam.realistic_25d_sky - 0.8).abs() < 1e-6);

    // 2. Opaque capture (transparent_background = false) preserves the active opaque skybox pass,
    // and one-shot camera_override + background_override renders solid blue without mutating live camera.
    let opts_opaque = OffscreenRenderOptions::new(96, 96)
        .with_supersample(1)
        .with_transparent_background(false);
    let img_opaque = retained.render_to_rgba8(&opts_opaque).unwrap();
    assert_eq!(
        img_opaque.rgba8[3], 255,
        "opaque backdrop corner must have alpha 255"
    );

    let mut clean_cam = cam;
    clean_cam.stars_visible = false;
    clean_cam.realistic_25d_sky = 0.0;
    let opts_solid_blue = OffscreenRenderOptions::new(96, 96)
        .with_supersample(1)
        .with_camera(clean_cam)
        .with_background(Background3D::Solid(Color::rgba(30, 60, 180, 255)));
    let img_blue = retained.render_to_rgba8(&opts_solid_blue).unwrap();
    assert!(
        img_blue.rgba8[2] > 160 && img_blue.rgba8[0] < 50 && img_blue.rgba8[3] == 255,
        "background_override solid blue must fill corners with opaque blue, got {:?}",
        &img_blue.rgba8[..4]
    );
    assert!(
        retained.camera().stars_visible,
        "camera_override must never mutate the live RetainedScene3D"
    );

    // 3. Pluggable OffscreenRasterizerHook intercepts render_to_rgba8 cleanly.
    let hook_called = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hook_called_cb = Arc::clone(&hook_called);
    assert!(!retained.has_offscreen_rasterizer_hook());
    retained.set_offscreen_rasterizer_hook(Some(Arc::new(move |_scene, opts| {
        hook_called_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(OffscreenRgbaImage {
            width: opts.width,
            height: opts.height,
            effective_supersample: opts.supersample,
            effective_msaa_samples: 1,
            rgba8: [12, 34, 56, 78].repeat((opts.width * opts.height) as usize),
        })
    })));
    assert!(retained.has_offscreen_rasterizer_hook());
    let hooked = retained
        .render_to_rgba8(&OffscreenRenderOptions::new(8, 8).with_supersample(2))
        .unwrap();
    assert_eq!(hook_called.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(&hooked.rgba8[..4], &[12, 34, 56, 78]);
    retained.set_offscreen_rasterizer_hook(None);
    assert!(!retained.has_offscreen_rasterizer_hook());

    RetainedScene3D::release_shared_offscreen_renderer();
}

#[test]
fn retained_scene_render_to_texture_bgra_swizzle_and_fallback_scene_snapshot() {
    use strata_render::scene3d::{
        Camera3D, Geometry3D, Material3D, Mesh3D, RetainedGeoInstance, RetainedMeshAsset,
    };
    use strata_render::OffscreenRenderOptions;

    let Ok(mut renderer) =
        strata_render::Wgpu3DRenderer::new_headless(wgpu::TextureFormat::Bgra8Unorm)
    else {
        return;
    };
    renderer.set_sample_count(1);
    assert_eq!(renderer.sample_count(), 1);

    // 1. BGRA8 swapchain renderer -> RenderToTexture at 4x supersample + BGRA->RGBA readback.
    let mut cam = camera_uniforms([0.0, 0.0, 5.0], [0.0, 0.0, 0.0], 64, 64);
    cam.background = Background3D::Solid(Color::rgba(10, 200, 10, 255));
    let asset = Arc::new(RetainedMeshAsset {
        id: 88002,
        revision: 1,
        vertices: Arc::new(vec![
            RteTileVertex::new([-1.5, -1.5, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
            RteTileVertex::new([1.5, -1.5, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
            RteTileVertex::new([1.5, 1.5, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0]),
            RteTileVertex::new([-1.5, 1.5, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
        ]),
        indices: Arc::new(vec![0, 1, 2, 0, 2, 3]),
        vertex_colors: None,
        albedo_texture: None,
    });
    let inst = RetainedGeoInstance {
        mesh_id: 88002,
        anchor_ecef: [0.0, 0.0, 0.0],
        model_cols: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        base_color: [0.95, 0.1, 0.05, 1.0],
        emissive_rgb: [0.85, 0.0, 0.0],
        double_sided: true,
        ..Default::default()
    };
    let retained = RetainedScene3D::new(cam);
    retained.update_geo_objects(Arc::new(vec![asset]), Arc::new(vec![inst]));

    let opts = OffscreenRenderOptions::new(64, 64)
        .with_supersample(4)
        .with_msaa_samples(4)
        .with_transparent_background(true);
    let gpu_tex = retained
        .render_to_texture_with_renderer(&mut renderer, &opts)
        .unwrap();
    assert_eq!(gpu_tex.width, 64);
    assert_eq!(gpu_tex.height, 64);
    assert_eq!(gpu_tex.format, wgpu::TextureFormat::Bgra8Unorm);
    assert_eq!(gpu_tex.effective_supersample, 4);
    // Renderer's pre-existing sample_count must be restored cleanly after offscreen capture.
    assert_eq!(renderer.sample_count(), 1);

    let img = renderer.readback_texture_rgba8(&gpu_tex).unwrap();
    assert_eq!(&img.rgba8[..4], &[0, 0, 0, 0]);
    let c = ((32 * 64 + 32) * 4) as usize;
    assert!(
        img.rgba8[c] > 180 && img.rgba8[c + 2] < 60 && img.rgba8[c + 3] == 255,
        "BGRA8 readback must swizzle to strict RGBA8 (bright red center), got {:?}",
        &img.rgba8[c..c + 4]
    );

    // 2. RetainedScene3D backed by declarative fallback_scene (CAD Scene3D meshes) also works.
    let mut fb = Scene3D::new().with_background(Background3D::Solid(Color::rgba(15, 25, 45, 255)));
    fb.camera = Camera3D::Perspective {
        fov_horizontal_deg: 45.0,
        near: 0.1,
        far: 100.0,
        position: [0.0, 0.0, 4.0],
        target: [0.0, 0.0, 0.0],
    };
    fb.meshes.push(Mesh3D::new(
        Geometry3D::Box {
            width: 1.5,
            height: 1.5,
            depth: 1.5,
        },
        Material3D::Standard {
            color: Color::rgba(40, 220, 90, 255),
            roughness: 0.6,
            metalness: 0.0,
            emissive: Some(Color::rgba(20, 140, 40, 255)),
        },
    ));
    let retained_fb = RetainedScene3D::new(RetainedCameraUniforms::default());
    retained_fb.set_fallback_scene(Arc::new(fb));

    let fb_img = retained_fb
        .render_to_rgba8_with_renderer(
            &mut renderer,
            &OffscreenRenderOptions::new(64, 64)
                .with_supersample(2)
                .with_transparent_background(true),
        )
        .unwrap();
    assert_eq!(&fb_img.rgba8[..4], &[0, 0, 0, 0]);
    assert!(
        fb_img.rgba8[c + 1] > 140 && fb_img.rgba8[c + 3] == 255,
        "fallback_scene CAD box must render opaque green with transparent corners, got {:?}",
        &fb_img.rgba8[c..c + 4]
    );
}

#[test]
fn wgpu_physical_pbr_lobes_aces_alpha_mask_uv_parallax_and_instancing_parity() {
    use strata_render::scene3d::{
        AlphaMode3D, Camera3D, Geometry3D, Light3D, Material3D, Mesh3D, OffscreenRenderOptions,
        RetainedGeoInstance, RetainedMeshAsset,
    };

    let Ok(mut renderer) = Wgpu3DRenderer::new_headless_rgba8() else {
        return;
    };
    let (w, h) = (96u32, 96u32);
    let opts = OffscreenRenderOptions::new(w, h);
    let anchor = [0.0_f64, 0.0_f64, 0.0_f64];
    let eye = [0.0_f64, 0.0_f64, 24.0_f64];
    let mut cam = camera_uniforms(eye, anchor, w, h);
    cam.background = Background3D::Solid(Color::rgba(16, 20, 28, 255));
    cam.sun_dir = [0.35, 0.45, 0.82];
    cam.sun_color = [1.0, 1.0, 1.0];
    cam.ambient_color = [0.25, 0.25, 0.25];
    cam.day_night_strength = 0.0;

    let quad = Arc::new(RetainedMeshAsset {
        id: 9501,
        revision: 1,
        vertices: Arc::new(vec![
            RteTileVertex::new([-6.0, -6.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
            RteTileVertex::new([6.0, -6.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
            RteTileVertex::new([6.0, 6.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0]),
            RteTileVertex::new([-6.0, 6.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
        ]),
        indices: Arc::new(vec![0, 1, 2, 0, 2, 3]),
        vertex_colors: None,
        albedo_texture: None,
    });

    // Build a smooth unit sphere (radius = 6) for curved grazing/terminator/iridescence/sheen tests.
    let (sphere_v, sphere_i) = {
        let rings = 20u32;
        let segs = 32u32;
        let r = 6.0_f32;
        let mut verts = Vec::new();
        let mut inds = Vec::new();
        for ring in 0..=rings {
            let v = ring as f32 / rings as f32;
            let phi = v * std::f32::consts::PI;
            let sp = phi.sin();
            let cp = phi.cos();
            for seg in 0..=segs {
                let u = seg as f32 / segs as f32;
                let theta = u * std::f32::consts::TAU;
                let nx = sp * theta.cos();
                let ny = cp;
                let nz = sp * theta.sin();
                verts.push(RteTileVertex::new([nx * r, ny * r, nz * r], [nx, ny, nz], [u, v]));
            }
        }
        let stride = segs + 1;
        for ring in 0..rings {
            for seg in 0..segs {
                let a = ring * stride + seg;
                let b = a + stride;
                inds.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        (verts, inds)
    };
    let sphere = Arc::new(RetainedMeshAsset {
        id: 9502,
        revision: 1,
        vertices: Arc::new(sphere_v),
        indices: Arc::new(sphere_i),
        vertex_colors: None,
        albedo_texture: None,
    });

    let retained = RetainedScene3D::new(cam);
    let render_inst = |renderer: &mut Wgpu3DRenderer,
                       mesh: &Arc<RetainedMeshAsset>,
                       inst: RetainedGeoInstance|
     -> Vec<u8> {
        retained.update_geo_objects(Arc::new(vec![Arc::clone(mesh)]), Arc::new(vec![inst]));
        retained
            .render_to_rgba8_with_renderer(renderer, &opts)
            .unwrap()
            .rgba8
    };
    let px_at = |rgba: &[u8], x: u32, y: u32| -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    };
    let sum_rgb = |rgba: &[u8]| -> u64 {
        rgba.chunks_exact(4)
            .map(|p| p[0] as u64 + p[1] as u64 + p[2] as u64)
            .sum()
    };

    let base_sphere = RetainedGeoInstance {
        mesh_id: 9502,
        anchor_ecef: anchor,
        base_color: [0.18, 0.22, 0.28, 1.0],
        roughness: 0.22,
        metalness: 0.0,
        ..Default::default()
    };

    // 1. Dielectric IOR & specular_factor/specular_color visibly govern GGX specular reflectance.
    let img_ior_low = render_inst(&mut renderer, &sphere, base_sphere.clone().with_ior(1.0));
    let img_ior_high = render_inst(&mut renderer, &sphere, base_sphere.clone().with_ior(2.4));
    assert!(
        sum_rgb(&img_ior_high) > sum_rgb(&img_ior_low) + 4_000,
        "higher dielectric IOR (2.4 vs 1.0) must noticeably increase GGX specular energy"
    );
    let img_spec_zero = render_inst(
        &mut renderer,
        &sphere,
        base_sphere.clone().with_ior(2.4).with_specular(0.0, [1.0, 1.0, 1.0]),
    );
    assert!(
        sum_rgb(&img_spec_zero) < sum_rgb(&img_ior_high) - 4_000,
        "specular_factor=0.0 must suppress dielectric specular reflectance"
    );

    // 2. HDR emission + ACES Filmic tone mapping rolls off smoothly (intensity 1.0 vs 15.0).
    let img_em1 = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            base_color: [0.05, 0.05, 0.05, 1.0],
            ..Default::default()
        }
        .with_emissive_hdr([1.0, 0.30, 0.04], 1.0),
    );
    let img_em15 = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            base_color: [0.05, 0.05, 0.05, 1.0],
            ..Default::default()
        }
        .with_emissive_hdr([1.0, 0.30, 0.04], 15.0),
    );
    let c_em1 = px_at(&img_em1, w / 2, h / 2);
    let c_em15 = px_at(&img_em15, w / 2, h / 2);
    assert!(
        c_em15[1] > c_em1[1] + 25 && c_em15[0] >= c_em1[0],
        "HDR emissive (15x) must brighten smoothly under ACES Filmic (1x={c_em1:?}, 15x={c_em15:?})"
    );

    // 3. Clearcoat adds crisp specular peak over matte base and clearcoat_texture masks it.
    let matte_sphere = RetainedGeoInstance {
        mesh_id: 9502,
        anchor_ecef: anchor,
        base_color: [0.10, 0.14, 0.22, 1.0],
        roughness: 0.92,
        metalness: 0.0,
        ..Default::default()
    };
    let img_matte = render_inst(&mut renderer, &sphere, matte_sphere.clone());
    let img_cc = render_inst(
        &mut renderer,
        &sphere,
        matte_sphere
            .clone()
            .with_clearcoat(1.0)
            .with_clearcoat_roughness(0.06),
    );
    assert!(
        sum_rgb(&img_cc) > sum_rgb(&img_matte) + 2_000,
        "clearcoat=1.0 over matte base must add crisp specular reflection"
    );
    let zero_mask = Arc::new(RetainedTileTexture {
        id: 9601,
        revision: 1,
        width: 2,
        height: 2,
        rgba8: Arc::new([0, 0, 0, 255].repeat(4)),
    });
    let img_cc_masked = render_inst(
        &mut renderer,
        &sphere,
        matte_sphere
            .clone()
            .with_clearcoat(1.0)
            .with_clearcoat_roughness(0.06)
            .with_clearcoat_texture(Arc::clone(&zero_mask)),
    );
    assert!(
        (sum_rgb(&img_cc_masked) as i64 - sum_rgb(&img_matte) as i64).abs() < 400,
        "black clearcoat_texture must mask clearcoat back down to matte base"
    );

    // 4. Anisotropic GGX rotation alters stretched metallic reflection lobe.
    let metal_sphere = RetainedGeoInstance {
        mesh_id: 9502,
        anchor_ecef: anchor,
        base_color: [0.85, 0.85, 0.88, 1.0],
        roughness: 0.35,
        metalness: 1.0,
        ..Default::default()
    };
    let img_aniso_0 = render_inst(
        &mut renderer,
        &sphere,
        metal_sphere.clone().with_anisotropy(0.92, 0.0),
    );
    let img_aniso_90 = render_inst(
        &mut renderer,
        &sphere,
        metal_sphere
            .clone()
            .with_anisotropy(0.92, std::f32::consts::FRAC_PI_2),
    );
    assert_ne!(
        img_aniso_0, img_aniso_90,
        "rotating anisotropic GGX tangent frame by 90 deg must visibly alter reflection lobe"
    );

    // 5. Charlie Sheen adds grazing magenta retro-reflection on matte cloth/composite sphere.
    let img_sheen = render_inst(
        &mut renderer,
        &sphere,
        matte_sphere.clone().with_sheen([0.95, 0.15, 0.90], 0.35),
    );
    let sheen_r: u64 = img_sheen.chunks_exact(4).map(|p| p[0] as u64).sum();
    let matte_r: u64 = img_matte.chunks_exact(4).map(|p| p[0] as u64).sum();
    assert!(
        sheen_r > matte_r + 3_000,
        "magenta Charlie sheen must noticeably lift red/magenta energy (matte_r={matte_r}, sheen_r={sheen_r})"
    );

    // 6. Transmission blends over background with Beer-Lambert tint & crisp reflections.
    let mut cam_red_bg = cam;
    cam_red_bg.background = Background3D::Solid(Color::rgba(220, 30, 30, 255));
    retained.update_camera(cam_red_bg);
    let img_opaque_glass = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            base_color: [0.10, 0.20, 0.95, 1.0],
            roughness: 0.08,
            metalness: 0.0,
            ..Default::default()
        },
    );
    let img_trans_glass = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            base_color: [0.95, 0.98, 1.0, 1.0],
            roughness: 0.08,
            metalness: 0.0,
            ..Default::default()
        }
        .with_transmission(0.92, 1.5, [0.4, 0.95, 0.85], 2.0),
    );
    let c_op = px_at(&img_opaque_glass, w / 2, h / 2);
    let c_tr = px_at(&img_trans_glass, w / 2, h / 2);
    assert!(
        c_tr[0] > c_op[0] + 60,
        "transmissive glass over bright red background must transmit red background (opaque={c_op:?}, glass={c_tr:?})"
    );
    retained.update_camera(cam);

    // 7. Subsurface scattering warms & lifts shadow terminator on a side-lit sphere.
    let mut cam_side = cam;
    cam_side.sun_dir = [-0.85, 0.15, -0.50]; // backlit grazing terminator
    retained.update_camera(cam_side);
    let img_no_sss = render_inst(&mut renderer, &sphere, matte_sphere.clone());
    let img_sss = render_inst(
        &mut renderer,
        &sphere,
        matte_sphere
            .clone()
            .with_subsurface(0.95, [1.0, 0.25, 0.10], 1.2),
    );
    let no_sss_r: u64 = img_no_sss.chunks_exact(4).map(|p| p[0] as u64).sum();
    let sss_r: u64 = img_sss.chunks_exact(4).map(|p| p[0] as u64).sum();
    assert!(
        sss_r > no_sss_r + 1_500,
        "subsurface scattering must warm & brighten backlit sphere (no_sss_r={no_sss_r}, sss_r={sss_r})"
    );
    retained.update_camera(cam);

    // 8. Thin-film iridescence shifts RGB spectral interference across film thickness (280nm vs 520nm).
    let img_irid_a = render_inst(
        &mut renderer,
        &sphere,
        metal_sphere.clone().with_iridescence(1.0, 1.5, 280.0),
    );
    let img_irid_b = render_inst(
        &mut renderer,
        &sphere,
        metal_sphere.clone().with_iridescence(1.0, 1.5, 520.0),
    );
    assert_ne!(
        img_irid_a, img_irid_b,
        "different thin-film thicknesses (280nm vs 520nm) must produce distinct Airy interference spectra"
    );

    // 9. AlphaMode3D::Mask discards pixels below alpha_cutoff while keeping solid cutout pixels.
    // 2x1 texture: left texel alpha=20 (discarded), right texel alpha=240 (kept green).
    let mask_tex = Arc::new(RetainedTileTexture {
        id: 9602,
        revision: 1,
        width: 2,
        height: 1,
        rgba8: Arc::new(vec![
            0, 255, 0, 20, // left: below 0.5 cutoff -> discard
            0, 255, 0, 240, // right: above 0.5 cutoff -> keep
        ]),
    });
    let img_mask = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            base_color: [1.0, 1.0, 1.0, 1.0],
            unlit: true,
            ..Default::default()
        }
        .with_albedo_texture(mask_tex)
        .with_alpha_mode(AlphaMode3D::Mask, 0.5),
    );
    let left_px = px_at(&img_mask, w / 2 - 12, h / 2);
    let right_px = px_at(&img_mask, w / 2 + 12, h / 2);
    assert_eq!(
        &left_px[..3],
        &[16, 20, 28],
        "AlphaMode3D::Mask must discard pixels below cutoff, exposing background, got {left_px:?}"
    );
    assert!(
        right_px[1] > 200,
        "AlphaMode3D::Mask must keep pixels above cutoff opaque green, got {right_px:?}"
    );

    // 10. UV affine offset, AO strength, normal_scale, and parallax height_texture all take effect.
    // 2x1 half-red / half-blue albedo texture.
    let split_tex = Arc::new(RetainedTileTexture {
        id: 9603,
        revision: 1,
        width: 2,
        height: 1,
        rgba8: Arc::new(vec![240, 20, 20, 255, 20, 20, 240, 255]),
    });
    let img_uv0 = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            unlit: true,
            ..Default::default()
        }
        .with_albedo_texture(Arc::clone(&split_tex)),
    );
    let img_uv_shift = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            unlit: true,
            ..Default::default()
        }
        .with_albedo_texture(Arc::clone(&split_tex))
        .with_uv_transform([0.5, 0.0], [1.0, 1.0], 0.0),
    );
    let p_uv0 = px_at(&img_uv0, w / 2 - 12, h / 2);
    let p_uvs = px_at(&img_uv_shift, w / 2 - 12, h / 2);
    assert!(
        p_uv0[0] > 180 && p_uvs[2] > 180,
        "uv_offset=[0.5, 0.0] must shift sampled red half to blue half (uv0={p_uv0:?}, shifted={p_uvs:?})"
    );

    // AO strength = 0.0 neutralizes dark AO map; AO strength = 1.0 darkens it.
    let dark_ao = Arc::new(RetainedTileTexture {
        id: 9604,
        revision: 1,
        width: 2,
        height: 2,
        rgba8: Arc::new([12, 12, 12, 255].repeat(4)),
    });
    let img_ao0 = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            base_color: [0.7, 0.7, 0.7, 1.0],
            roughness: 0.7,
            metalness: 0.0,
            ..Default::default()
        }
        .with_ao_texture(Arc::clone(&dark_ao))
        .with_ao_strength(0.0),
    );
    let img_ao1 = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            base_color: [0.7, 0.7, 0.7, 1.0],
            roughness: 0.7,
            metalness: 0.0,
            ..Default::default()
        }
        .with_ao_texture(dark_ao)
        .with_ao_strength(1.0),
    );
    assert!(
        px_at(&img_ao0, w / 2, h / 2)[0] > px_at(&img_ao1, w / 2, h / 2)[0] + 15,
        "ao_strength=1.0 must darken more than ao_strength=0.0"
    );

    // Parallax height_texture shifts UVs under angled view, and normal_scale amplifies tangent normal tilt.
    let tilted_normal = Arc::new(RetainedTileTexture {
        id: 9605,
        revision: 1,
        width: 2,
        height: 2,
        rgba8: Arc::new([250, 128, 160, 255].repeat(4)),
    });
    let height_map = Arc::new(RetainedTileTexture {
        id: 9606,
        revision: 1,
        width: 2,
        height: 2,
        rgba8: Arc::new([20, 20, 20, 255].repeat(4)),
    });
    let img_n0 = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            base_color: [0.7, 0.7, 0.7, 1.0],
            roughness: 0.6,
            metalness: 0.0,
            ..Default::default()
        }
        .with_normal_texture(Arc::clone(&tilted_normal))
        .with_normal_scale(0.0),
    );
    let img_n2 = render_inst(
        &mut renderer,
        &quad,
        RetainedGeoInstance {
            mesh_id: 9501,
            anchor_ecef: anchor,
            base_color: [0.7, 0.7, 0.7, 1.0],
            roughness: 0.6,
            metalness: 0.0,
            ..Default::default()
        }
        .with_normal_texture(tilted_normal)
        .with_normal_scale(2.5)
        .with_height_texture(height_map, 0.12),
    );
    assert_ne!(
        img_n0, img_n2,
        "normal_scale & parallax height_texture must alter surface shading cleanly"
    );

    // 11. Material3D::Physical studio preview parity & cache fingerprint sensitivity.
    let mk_studio = |mat: Material3D| {
        let mut s =
            Scene3D::new().with_background(Background3D::Solid(Color::rgba(16, 20, 28, 255)));
        s.camera = Camera3D::Perspective {
            fov_horizontal_deg: 45.0,
            near: 0.1,
            far: 100.0,
            position: [0.0, 0.0, 4.5],
            target: [0.0, 0.0, 0.0],
        };
        s.lights.push(Light3D::Directional {
            position: [0.5, 0.6, 0.8],
            color: Color::rgba(255, 255, 255, 255),
            intensity: 1.4,
            cast_shadow: false,
        });
        s.meshes.push(Mesh3D::new(
            Geometry3D::Sphere {
                radius: 1.3,
                width_segments: 24,
                height_segments: 16,
            },
            mat,
        ));
        s
    };
    let s_base = mk_studio(Material3D::physical(Color::rgba(200, 200, 210, 255)));
    let s_ext = mk_studio(
        Material3D::physical(Color::rgba(200, 200, 210, 255))
            .with_ior(2.1)
            .with_clearcoat(0.9)
            .with_clearcoat_roughness(0.08)
            .with_anisotropy(0.7, 0.4)
            .with_sheen([0.8, 0.3, 0.9], 0.4)
            .with_iridescence(0.85, 1.4, 480.0)
            .with_subsurface(0.3, [1.0, 0.4, 0.2], 0.6)
            .with_emissive_hdr([0.2, 0.6, 1.0], 2.5),
    );
    assert_ne!(
        s_base.cache_fingerprint(),
        s_ext.cache_fingerprint(),
        "extended Material3D::Physical fields must contribute to Scene3D::cache_fingerprint"
    );
    let fb_px_base = renderer.render_offscreen(&s_base, w, h, true, true).unwrap();
    let fb_px_ext = renderer.render_offscreen(&s_ext, w, h, true, true).unwrap();
    assert_ne!(
        fb_px_base, fb_px_ext,
        "Scene3D Material3D::Physical preview must forward extended PBR fields to the GPU shader"
    );

    // 12. Batched instancing: 32 instances with distinct PBR scalars share 1 mesh with 0 extra textures.
    let batch_insts: Vec<RetainedGeoInstance> = (0..32)
        .map(|i| {
            let t = i as f32 / 31.0;
            RetainedGeoInstance {
                mesh_id: 9502,
                anchor_ecef: [((i % 8) as f64 - 3.5) * 2.2, ((i / 8) as f64 - 1.5) * 2.2, 0.0],
                model_cols: [[0.14, 0.0, 0.0], [0.0, 0.14, 0.0], [0.0, 0.0, 0.14]],
                base_color: [0.2 + 0.7 * t, 0.4, 0.9 - 0.6 * t, 1.0],
                roughness: 0.08 + 0.85 * t,
                metalness: t,
                ..Default::default()
            }
            .with_ior(1.1 + 1.3 * t)
            .with_clearcoat(t)
            .with_clearcoat_roughness(0.05 + 0.4 * t)
            .with_anisotropy(-0.8 + 1.6 * t, t * 1.5)
            .with_sheen([t, 0.2, 1.0 - t], 0.3 + 0.5 * t)
            .with_iridescence(t, 1.3 + 0.5 * t, 200.0 + 700.0 * t)
        })
        .collect();
    retained.update_geo_objects(Arc::new(vec![Arc::clone(&sphere)]), Arc::new(batch_insts));
    let batch_img = retained
        .render_to_rgba8_with_renderer(&mut renderer, &opts)
        .unwrap();
    assert_eq!(batch_img.rgba8.len(), (w * h * 4) as usize);
}
