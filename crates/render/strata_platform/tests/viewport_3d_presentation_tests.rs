//! Automated 3D Viewport Presentation & Cairo Integration Suite.
//!
//! Validates that `DrawCommand::DrawViewport3D` is rendered via `rasterizer3d` into Cairo
//! graphics contexts and produces non-blank, rasterized geometry in window framebuffers.

#![cfg(target_os = "linux")]
#![allow(clippy::chunks_exact_to_as_chunks)]

use strata_layout::Rect;
use strata_platform::render_to_png_bytes;
use strata_render::compositor::{DisplayList, DrawCommand};
use strata_render::scene3d::{
    Background3D, Camera3D, Geometry3D, Light3D, Material3D, Mesh3D, Scene3D,
};
use strata_style::types::Color;

#[test]
fn test_draw_viewport_3d_cairo_presentation_renders_cube() {
    let mut scene = Scene3D::new().with_background(Background3D::Solid(Color::rgb(15, 23, 42))); // Deep slate blue

    // 1. Camera looking at origin
    scene.camera = Camera3D::Perspective {
        fov_horizontal_deg: 60.0,
        near: 0.1,
        far: 100.0,
        position: [2.0, 2.0, 2.0],
        target: [0.0, 0.0, 0.0],
    };

    // 2. Light illuminating cube
    scene.add_light(Light3D::Directional {
        position: [-1.0, 1.0, 1.0],
        color: Color::WHITE,
        intensity: 1.0,
        cast_shadow: false,
    });

    // 3. Bright Emerald Cube Mesh at origin
    let cube_mesh = Mesh3D::new(
        Geometry3D::Box {
            width: 1.0,
            height: 1.0,
            depth: 1.0,
        },
        Material3D::Basic {
            color: Color::rgb(16, 185, 129), // Emerald green
        },
    );
    scene.add_mesh(cube_mesh);

    // 4. Construct DisplayList with DrawViewport3D
    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawViewport3D {
        bounds: Rect::new(0.0, 0.0, 160.0, 160.0),
        scene: scene.into(),
    });

    // 5. Render directly to Cairo PNG bytes
    let png_bytes = render_to_png_bytes(&dl, 160, 160, None)
        .expect("render_to_png_bytes must successfully render 3D viewport");

    assert!(
        !png_bytes.is_empty(),
        "Rendered PNG bytes must not be empty"
    );
    assert_eq!(
        &png_bytes[0..8],
        &[137, 80, 78, 71, 13, 10, 26, 10],
        "Must produce valid PNG header"
    );

    // 6. Decode PNG image to inspect pixel values directly
    let mut cursor = std::io::Cursor::new(&png_bytes);
    let mut surface =
        cairo::ImageSurface::create_from_png(&mut cursor).expect("Cairo must decode rendered PNG");

    let data = surface
        .data()
        .expect("ImageSurface data must be accessible");
    let mut found_emerald_pixels = false;
    let mut found_background_pixels = false;

    // Check pixels in ARgb32 format (B, G, R, A)
    for pixel in data.chunks_exact(4) {
        let b = pixel[0];
        let g = pixel[1];
        let r = pixel[2];
        let a = pixel[3];

        if a > 0 {
            // Emerald green check: Green channel significantly higher than Red and Blue
            if g > 60 && g > r && g > b {
                found_emerald_pixels = true;
            }
            // Background check: Slate blue (r ~ 15, g ~ 23, b ~ 42)
            if b > r && b > 20 && g < 50 {
                found_background_pixels = true;
            }
        }
    }

    assert!(
        found_emerald_pixels,
        "Rendered 3D scene must contain illuminated emerald cube pixels"
    );
    assert!(
        found_background_pixels,
        "Rendered 3D scene must contain slate blue background pixels"
    );
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_retained_3d_wgpu_cairo_presentation_and_presenter() {
    use strata_platform::wgpu_surface::WgpuWindowPresenter;
    use strata_platform::PresentMode;
    use strata_render::scene3d::{RetainedCameraUniforms, RetainedScene3D};

    // 1. Validate WgpuWindowPresenter offscreen & overlay upload when adapter is present.
    if let Ok(mut presenter) = WgpuWindowPresenter::new_offscreen(PresentMode::Immediate) {
        assert_eq!(presenter.present_mode(), PresentMode::Immediate);
        let overlay_bgra = vec![255u8; 64 * 64 * 4];
        presenter.upload_ui_overlay_bgra(64, 64, &overlay_bgra);

        let mut cam = RetainedCameraUniforms {
            background: Background3D::Solid(Color::rgb(20, 40, 110)),
            ..Default::default()
        };
        let retained = RetainedScene3D::new(cam);
        let scene = Scene3D::new().with_retained_handle(retained.clone());
        let bgra = presenter
            .render_offscreen_bgra(&scene, 64, 64, true)
            .expect("offscreen bgra render");
        assert_eq!(bgra.len(), 64 * 64 * 4);
        assert!(
            bgra[0] > bgra[2],
            "solid blue background must render via wgpu"
        );

        // 2. Validate Cairo DisplayList bridge uses wgpu when retained_handle is attached,
        // and updates output when retained.camera_generation() advances on same Arc<Scene3D>.
        let scene_arc = std::sync::Arc::new(scene);
        let mut dl = DisplayList::new();
        dl.push(DrawCommand::DrawViewport3D {
            bounds: Rect::new(0.0, 0.0, 64.0, 64.0),
            scene: std::sync::Arc::clone(&scene_arc),
        });
        let png1 = render_to_png_bytes(&dl, 64, 64, None).expect("first retained png");
        assert_eq!(&png1[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

        cam.background = Background3D::Solid(Color::rgb(180, 30, 30));
        retained.update_camera(cam);
        let png2 = render_to_png_bytes(&dl, 64, 64, None).expect("second retained png");
        assert_ne!(
            png1, png2,
            "cache key must include RetainedScene3D generations so updates re-render"
        );
    }
}

#[test]
fn test_gtk_gpu_2d_opt_in_default_and_toggle() {
    let initial = strata_platform::gtk_gpu_2d_enabled();
    // Unless STRATA_GPU_2D is explicitly set in process env, Desktop GTK defaults to Cairo + Pango for 2D.
    if std::env::var_os("STRATA_GPU_2D").is_none() {
        assert!(!initial);
    }
    strata_platform::gtk_set_gpu_2d_enabled(true);
    assert!(strata_platform::gtk_gpu_2d_enabled());
    strata_platform::gtk_set_gpu_2d_enabled(false);
    assert!(!strata_platform::gtk_gpu_2d_enabled());
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_wgpu_swapchain_presenter_gpu_2d_stencil_clips_and_hybrid_viewport() {
    use strata_platform::{
        gtk_gpu_2d_enabled, PresentMode, SurfaceConfig, SurfacePresenter, WgpuSwapchainPresenter,
    };
    use strata_render::scene3d::{RetainedCameraUniforms, RetainedScene3D};
    use strata_render::{
        Canvas2DContext, CanvasLineCap, CanvasLineJoin, FrameBuffer, SwapchainFormat,
    };

    let _ = gtk_gpu_2d_enabled();
    let cfg = SurfaceConfig {
        width: 240,
        height: 240,
        scale_factor: 1.0,
        format: SwapchainFormat::Bgra8Unorm,
        present_mode: PresentMode::Immediate,
        ..Default::default()
    };
    let Ok(mut swapchain) = WgpuSwapchainPresenter::new_offscreen(cfg) else {
        return;
    };

    // 1. Construct hybrid DisplayList:
    //    - Background dark slate card behind 3D viewport
    //    - 3D Scene viewport (solid blue) at top-right [120, 10, 110, 110]
    //    - Foreground HUD <Canvas2D> with diagonal ClipPath, dashed StrokeRect, and Round/Bevel stroke
    let cam = RetainedCameraUniforms {
        background: Background3D::Solid(Color::rgb(25, 70, 210)),
        ..Default::default()
    };
    let retained = RetainedScene3D::new(cam);
    let scene = Scene3D::new().with_retained_handle(retained);

    let mut hud = Canvas2DContext::new(240.0, 240.0);
    // Diagonal triangle clip [0,0]->[100,0]->[0,100] + crossing orange FillRect
    hud.save();
    hud.begin_path();
    hud.move_to(0.0, 0.0);
    hud.line_to(100.0, 0.0);
    hud.line_to(0.0, 100.0);
    hud.close_path();
    hud.clip();
    hud.set_fill_style(Color::rgb(255, 130, 0));
    hud.fill_rect(0.0, 0.0, 100.0, 100.0);
    hud.restore();

    // Dashed StrokeRect along bottom [20, 180, 100, 30]
    hud.save();
    hud.set_stroke_style(Color::rgb(240, 50, 120));
    hud.set_line_width(4.0);
    hud.set_line_dash(&[12.0, 12.0]);
    hud.stroke_rect(20.0, 180.0, 100.0, 30.0);
    hud.restore();

    // Capped stroke along [140..210, 170]
    hud.save();
    hud.set_stroke_style(Color::rgb(0, 220, 180));
    hud.set_line_width(8.0);
    hud.set_line_cap(CanvasLineCap::Round);
    hud.set_line_join(CanvasLineJoin::Bevel);
    hud.begin_path();
    hud.move_to(140.0, 170.0);
    hud.line_to(210.0, 170.0);
    hud.stroke();
    hud.restore();

    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(0.0, 0.0, 240.0, 240.0),
        color: Color::rgb(12, 16, 24),
    });
    dl.push(DrawCommand::DrawViewport3D {
        bounds: Rect::new(120.0, 10.0, 110.0, 110.0),
        scene: std::sync::Arc::new(scene),
    });
    dl.push(DrawCommand::DrawCanvas2D {
        bounds: Rect::new(0.0, 0.0, 240.0, 240.0),
        commands: hud.commands().to_vec(),
    });

    let (summary, bgra) = swapchain
        .render_display_list_to_bgra(&dl, None, [0.0, 0.0, 0.0, 1.0])
        .expect("WgpuSwapchainPresenter::render_display_list_to_bgra");
    assert!(summary.quad_instances >= 6);
    assert!(summary.path_segments > 0);
    assert_eq!(swapchain.last_batch_summary(), summary);
    assert_eq!(swapchain.presented_frames, 1);

    let px_bgra = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 240 + x) * 4;
        [bgra[i], bgra[i + 1], bgra[i + 2], bgra[i + 3]]
    };

    // Inside diagonal clip (20,20): orange (B<20, G~130, R=255)
    let in_diag = px_bgra(20, 20);
    assert!(
        in_diag[2] > 200 && in_diag[0] < 30,
        "inside diagonal HUD clip should be orange BGRA: {:?}",
        in_diag
    );
    // Outside diagonal clip in same AABB (75,75): dark background card (12, 16, 24) preserved!
    let out_diag = px_bgra(75, 75);
    assert!(
        out_diag[2] < 40 && out_diag[1] < 40 && out_diag[0] < 50,
        "outside diagonal clip must show background card instead of orange: {:?}",
        out_diag
    );

    // 3D viewport region (175, 65): blue sky/bg (B > R)
    let vp_px = px_bgra(175, 65);
    assert!(
        vp_px[0] > 160 && vp_px[2] < 60,
        "3D viewport interior should render blue Scene3D background: {:?}",
        vp_px
    );

    // Dashed StrokeRect dash on (25, 180) vs gap (38, 180)
    assert!(
        px_bgra(25, 180)[2] > 180,
        "dash on pixel should be rose/red"
    );
    assert!(
        px_bgra(38, 180)[2] < 40,
        "dash gap must stay dark card background"
    );

    // Round cap stroke at (175, 170) & round cap extension (137, 170)
    assert!(px_bgra(175, 170)[1] > 180);
    assert!(px_bgra(137, 170)[1] > 120);

    // 2. Verify SurfacePresenter trait & present_display_list path also advance metrics cleanly
    swapchain
        .present_display_list(&dl, Some(Rect::new(0.0, 0.0, 240.0, 240.0)), [0.0; 4])
        .expect("present_display_list");
    assert_eq!(swapchain.presented_frames, 2);
    assert_eq!(swapchain.damage_clipped_frames, 1);

    let fb = FrameBuffer::new(240, 240);
    swapchain
        .present(&fb, None)
        .expect("SurfacePresenter::present");
    assert_eq!(swapchain.presented_frames, 3);
    assert_eq!(swapchain.surface_size(), (240, 240));
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_scene3d_offscreen_cache_hits_on_2d_overlay_update_and_misses_on_camera_change() {
    use strata_platform::wgpu_surface::WgpuWindowPresenter;
    use strata_platform::PresentMode;
    use strata_render::scene3d::{RetainedCameraUniforms, RetainedScene3D};

    let Ok(mut presenter) = WgpuWindowPresenter::new_offscreen(PresentMode::Immediate) else {
        return;
    };

    let mut cam = RetainedCameraUniforms {
        background: Background3D::Solid(Color::rgb(20, 40, 180)),
        ..Default::default()
    };
    let retained = RetainedScene3D::new(cam);
    let scene = Scene3D::new().with_retained_handle(retained.clone());
    let vp = [0.0, 0.0, 64.0, 64.0];

    // 2D overlay v1: transparent everywhere except top-left pixel green (premultiplied BGRA)
    let mut overlay_v1 = vec![0u8; 64 * 64 * 4];
    overlay_v1[0] = 0;
    overlay_v1[1] = 255;
    overlay_v1[2] = 0;
    overlay_v1[3] = 255;
    presenter.upload_ui_overlay_bgra(64, 64, &overlay_v1);

    // Frame 1: cold 3D cache -> 1 miss, 0 hits
    let px1 = presenter
        .render_viewports_cached_offscreen_bgra(&[(vp, &scene)], 64, 64, true)
        .expect("frame 1 cached 3d");
    assert_eq!(presenter.scene3d_cache_stats(), (0, 1));
    assert!(px1[1] > 200, "top-left pixel should show green 2D overlay");
    let center = (32 * 64 + 32) * 4;
    assert!(
        px1[center] > 140 && px1[center + 2] < 60,
        "center pixel should show blue 3D background"
    );

    // Frame 2: 2D overlay changes (e.g. button hover) while 3D scene & camera are unchanged!
    // Must hit the offscreen Scene3D cache without re-rendering 3D.
    let mut overlay_v2 = vec![0u8; 64 * 64 * 4];
    overlay_v2[0] = 0;
    overlay_v2[1] = 0;
    overlay_v2[2] = 255; // red top-left pixel
    overlay_v2[3] = 255;
    presenter.upload_ui_overlay_bgra(64, 64, &overlay_v2);

    let px2 = presenter
        .render_viewports_cached_offscreen_bgra(&[(vp, &scene)], 64, 64, true)
        .expect("frame 2 cached 3d hit");
    assert_eq!(
        presenter.scene3d_cache_stats(),
        (1, 1),
        "2D overlay update with unchanged 3D scene must hit Scene3D offscreen cache"
    );
    assert!(
        px2[2] > 200 && px2[1] < 40,
        "updated 2D overlay must composite cleanly over cached 3D texture"
    );
    assert!(
        px2[center] > 140 && px2[center + 2] < 60,
        "cached 3D background must stay intact"
    );

    // Frame 3: 3D camera/background changes -> must invalidate Scene3D cache and miss
    cam.background = Background3D::Solid(Color::rgb(200, 180, 20));
    retained.update_camera(cam);
    let px3 = presenter
        .render_viewports_cached_offscreen_bgra(&[(vp, &scene)], 64, 64, true)
        .expect("frame 3 cached 3d miss after camera change");
    assert_eq!(
        presenter.scene3d_cache_stats(),
        (1, 2),
        "3D camera update must invalidate Scene3D offscreen cache"
    );
    assert!(
        px3[center + 2] > 150 && px3[center + 1] > 130,
        "re-rendered 3D background should reflect new golden color"
    );

    // GPU VRAM & telemetry reporting must be populated cleanly
    let telemetry = presenter.gpu_telemetry();
    assert_eq!(telemetry.scene3d_cache_hits, 1);
    assert_eq!(telemetry.scene3d_cache_misses, 2);
    assert!(
        telemetry.gpu_memory_bytes > 0,
        "GPU memory telemetry must report allocated offscreen/overlay textures"
    );
}

#[test]
fn test_window_config_backdrop_blur_mode_builder() {
    let default_cfg = strata_platform::WindowConfig::default();
    assert_eq!(
        default_cfg.backdrop_blur_mode,
        strata_platform::BackdropBlurMode::SharedQuarterRes
    );
    let exact_cfg =
        default_cfg.with_backdrop_blur_mode(strata_platform::BackdropBlurMode::ExactPerPanel);
    assert_eq!(
        exact_cfg.backdrop_blur_mode,
        strata_platform::BackdropBlurMode::ExactPerPanel
    );
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_hybrid_shared_quarter_res_backdrop_blur_over_3d_scene_and_cache_invalidation() {
    use strata_layout::Rect;
    use strata_platform::wgpu_surface::WgpuWindowPresenter;
    use strata_render::compositor::{DisplayList, DrawCommand};
    use strata_render::scene3d::{Background3D, RetainedCameraUniforms, RetainedScene3D, Scene3D};
    use strata_render::BackdropBlurMode;
    use strata_style::effects::{BackdropFilter, FilterOp};
    use strata_style::types::{BorderRadius, Color};

    let Ok(mut presenter) =
        WgpuWindowPresenter::new_offscreen(strata_platform::surface::PresentMode::Fifo)
    else {
        eprintln!("Skipping hybrid shared backdrop blur test: no wgpu adapter available");
        return;
    };
    presenter.set_backdrop_blur_mode(BackdropBlurMode::SharedQuarterRes);
    assert_eq!(
        presenter.backdrop_blur_mode(),
        BackdropBlurMode::SharedQuarterRes
    );

    let mut cam = RetainedCameraUniforms {
        background: Background3D::Solid(Color::rgb(20, 90, 210)),
        ..RetainedCameraUniforms::default()
    };
    let retained = RetainedScene3D::new(cam);
    let scene = std::sync::Arc::new(Scene3D::new().with_retained_handle(retained.clone()));

    let build_dl = |accent: Color| -> DisplayList {
        let mut dl = DisplayList::new();
        dl.push(DrawCommand::DrawViewport3D {
            bounds: Rect::new(0.0, 0.0, 160.0, 120.0),
            scene: scene.clone(),
        });
        let panels = [
            Rect::new(8.0, 8.0, 68.0, 48.0),
            Rect::new(84.0, 8.0, 68.0, 48.0),
            Rect::new(8.0, 64.0, 68.0, 48.0),
            Rect::new(84.0, 64.0, 68.0, 48.0),
        ];
        for bounds in panels {
            dl.push(DrawCommand::PushBackdropFilter {
                bounds,
                radius: BorderRadius::all(10.0),
                filter: BackdropFilter::new(vec![
                    FilterOp::Blur(12.0),
                    FilterOp::Saturate(1.4),
                    FilterOp::Brightness(1.05),
                ]),
            });
            dl.push(DrawCommand::PopBackdropFilter);
            dl.push(DrawCommand::DrawRect {
                bounds: Rect::new(bounds.x + 4.0, bounds.y + 4.0, 8.0, 8.0),
                color: accent,
            });
        }
        dl
    };

    // Frame 1: cold cache -> miss (0, 1), single submit
    let dl1 = build_dl(Color::rgb(240, 80, 80));
    let (_, px1) = presenter
        .render_display_list_offscreen_bgra(&dl1, 160, 120, 1.0, None, [0.0, 0.0, 0.0, 1.0], true)
        .expect("frame 1 hybrid shared backdrop blur");
    assert_eq!(presenter.last_frame_submit_count(), 1);
    assert_eq!(presenter.backdrop_blur_cache_stats(), (0, 1));
    let sample_idx = (32 * 160 + 40) * 4;
    // BGRA: blue channel (idx + 0) dominates over red channel (idx + 2)
    assert!(
        px1[sample_idx] > 140 && px1[sample_idx] > px1[sample_idx + 2] + 60,
        "Frame 1 blurred panel over blue 3D scene should be blue-dominant BGRA, got {:?}",
        &px1[sample_idx..sample_idx + 4]
    );

    // Frame 2: panel foreground chrome changes, 3D scene unchanged -> cache HIT (1, 1), single submit
    let dl2 = build_dl(Color::rgb(80, 240, 120));
    let _ = presenter
        .render_display_list_offscreen_bgra(&dl2, 160, 120, 1.0, None, [0.0, 0.0, 0.0, 1.0], true)
        .expect("frame 2 hybrid shared backdrop blur hit");
    assert_eq!(presenter.last_frame_submit_count(), 1);
    assert_eq!(presenter.backdrop_blur_cache_stats(), (1, 1));

    // Frame 2b: incremental damage strictly in a foreground panel overlay -> cache HIT (2, 1)
    let dl2b = build_dl(Color::rgb(240, 220, 60));
    let _ = presenter
        .render_display_list_offscreen_bgra(
            &dl2b,
            160,
            120,
            1.0,
            Some(Rect::new(12.0, 12.0, 8.0, 8.0)),
            [0.0, 0.0, 0.0, 1.0],
            true,
        )
        .expect("frame 2b hybrid shared backdrop blur hit with incremental damage");
    assert_eq!(presenter.last_frame_submit_count(), 1);
    assert_eq!(presenter.backdrop_blur_cache_stats(), (2, 1));

    // Frame 3: 3D scene background changes -> cache MISS (2, 2), single submit, blurred pixels update
    cam.background = Background3D::Solid(Color::rgb(220, 150, 20));
    retained.update_camera(cam);
    let (_, px3) = presenter
        .render_display_list_offscreen_bgra(&dl2, 160, 120, 1.0, None, [0.0, 0.0, 0.0, 1.0], true)
        .expect("frame 3 hybrid shared backdrop blur invalidation");
    assert_eq!(presenter.last_frame_submit_count(), 1);
    assert_eq!(presenter.backdrop_blur_cache_stats(), (2, 2));
    // BGRA: red channel (idx + 2) now dominates over blue channel (idx + 0)
    assert!(
        px3[sample_idx + 2] > 160 && px3[sample_idx + 2] > px3[sample_idx] + 80,
        "Frame 3 blurred panel after 3D update must reflect golden-orange BGRA, got {:?}",
        &px3[sample_idx..sample_idx + 4]
    );
}

