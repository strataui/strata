//! Integration tests for S-BUG-3 (retained `<Canvas3D>` identity & state persistence across
//! conditional ancestor wrapping/unwrapping) and S-FEAT-2 (lightweight Canvas2D dirty repaint
//! without DOM/layout rebuild + `Canvas2DContext::measure_text` metrics parity).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use strata::prelude::*;
use strata::runtime::{launch_headless_with_frame, AppFrameInfo, FrameOutcome};
use strata::AppRuntime;
use strata_platform::{MouseButton, PlatformEvent};
use strata_render::canvas2d::Canvas2DPaintCallback;
use strata_render::orbit_controls::OrbitControls;
use strata_render::scene3d::{Canvas3D, RetainedCameraUniforms, RetainedScene3D};
use strata_render::{SoftwareSurfacePresenter, SwapchainCompositor, SwapchainFormat};

#[component]
fn SplitWrapper(children: Vec<NodeBlueprint>) -> View {
    rsx! {
        <div class="w-full h-full flex flex-row">
            <div class="w-[160px] h-full bg-[#1e293b]">"Sidebar"</div>
            <div class="flex-1 h-full flex flex-col">
                <div class="flex-1 w-full h-full">
                    {children}
                </div>
            </div>
        </div>
    }
}

#[test]
fn retained_canvas3d_preserves_orbit_controls_capture_and_identity_across_ancestor_wrapping() {
    strata_dom::reset_component_hooks();

    let retained = RetainedScene3D::new(RetainedCameraUniforms::default());
    let initial_id = retained.identity_id();
    let thetas: Rc<RefCell<Vec<f32>>> = Rc::new(RefCell::new(Vec::new()));
    let resize_count = Rc::new(Cell::new(0usize));

    let ret_ref = retained.clone();
    let thetas_ref = Rc::clone(&thetas);
    let resize_ref = Rc::clone(&resize_count);
    let build_view = move |wrapped: bool| {
        let ret = ret_ref.clone();
        let th = Rc::clone(&thetas_ref);
        let rsz = Rc::clone(&resize_ref);
        let make_canvas = move || {
            let th_inner = Rc::clone(&th);
            let rsz_inner = Rc::clone(&rsz);
            Canvas3D::builder()
                .id("main-viewport")
                .key("main-viewport-key")
                .width(400.0)
                .height(300.0)
                .class("w-[400px] h-[300px]")
                .retained(ret)
                .on_camera_change(move |ctrl: &OrbitControls| {
                    th_inner.borrow_mut().push(ctrl.theta);
                })
                .onresize(move |_| {
                    rsz_inner.set(rsz_inner.get() + 1);
                })
                .build()
                .root
        };
        if wrapped {
            rsx! {
                <div class="w-[800px] h-[600px] flex">
                    <SplitWrapper>
                        {make_canvas()}
                    </SplitWrapper>
                </div>
            }
        } else {
            rsx! {
                <div class="w-[800px] h-[600px] flex">
                    {make_canvas()}
                </div>
            }
        }
    };

    let mut runtime = AppRuntime::from_root(|| build_view(false), 800.0, 600.0, 1.0);
    let resize_after_mount = resize_count.get();

    // 1. Orbit the camera while unwrapped.
    let vp_rect_unwrapped = runtime
        .query_element_rect("main-viewport")
        .expect("unwrapped canvas rect");
    let cx = vp_rect_unwrapped.x + 120.0;
    let cy = vp_rect_unwrapped.y + 120.0;
    runtime.step_event(&PlatformEvent::MouseDown {
        button: MouseButton::Left,
        x: cx,
        y: cy,
    });
    runtime.step_event(&PlatformEvent::MouseMove {
        x: cx + 70.0,
        y: cy,
    });
    let theta_before_wrap = *thetas
        .borrow()
        .last()
        .expect("initial drag must update OrbitControls theta");
    assert!(theta_before_wrap.abs() > 0.05);
    assert!(
        runtime.pointer_capture_target.is_some(),
        "active drag must hold pointer capture on Canvas3D"
    );

    // 2. Wrap `<Canvas3D>` inside `<SplitWrapper>` MID-DRAG (different DOM path & ComponentPath!).
    runtime.update_root(|| build_view(true));

    assert_eq!(
        retained.identity_id(),
        initial_id,
        "RetainedScene3D identity must remain stable"
    );
    assert_eq!(
        resize_count.get(),
        resize_after_mount,
        "reparenting a fixed-size Canvas3D into a SplitWrapper must NOT fire a spurious onresize"
    );
    assert!(
        runtime.pointer_capture_target.is_some(),
        "pointer capture must stay attached to keyed/id Canvas3D across ancestor wrapping"
    );

    // 3. Continue dragging after wrapping -> camera must advance monotonically from `theta_before_wrap`
    //    instead of snapping back to initial default OrbitControls state!
    let count_before_continued_drag = thetas.borrow().len();
    runtime.step_event(&PlatformEvent::MouseMove {
        x: cx + 130.0,
        y: cy,
    });
    runtime.step_event(&PlatformEvent::MouseUp {
        button: MouseButton::Left,
        x: cx + 130.0,
        y: cy,
    });
    assert!(
        thetas.borrow().len() > count_before_continued_drag,
        "continued drag after ancestor wrapping must still reach OrbitControls"
    );
    let theta_after_wrap = *thetas.borrow().last().unwrap();
    assert!(
        theta_after_wrap.abs() > theta_before_wrap.abs() + 0.05,
        "continued drag in the same direction after wrapping must accumulate monotonically (before={theta_before_wrap}, after={theta_after_wrap})"
    );

    // 4. Unwrap back again and verify no spurious onresize fires.
    runtime.update_root(|| build_view(false));
    assert_eq!(
        resize_count.get(),
        resize_after_mount,
        "unwrapping back must not trigger spurious onresize"
    );

    strata_dom::reset_component_hooks();
}

#[test]
fn canvas2d_lightweight_dirty_repaint_skips_layout_and_updates_pixels_in_place() {
    let _ = strata_dom::take_canvas2d_dirty();

    let fill_mode = Rc::new(Cell::new(0u8)); // 0 = Red, 1 = Green
    let paint_calls = Rc::new(Cell::new(0usize));

    let fill_cb = Rc::clone(&fill_mode);
    let calls_cb = Rc::clone(&paint_calls);
    let paint_handle =
        Canvas2DPaintCallback::new(Rc::new(move |ctx: &mut Canvas2DContext, w, h| {
            calls_cb.set(calls_cb.get() + 1);
            let color = if fill_cb.get() == 0 {
                strata_style::types::Color::rgba(220, 30, 30, 255)
            } else {
                strata_style::types::Color::rgba(30, 210, 60, 255)
            };
            ctx.set_fill_style(color);
            ctx.fill_rect(0.0, 0.0, w, h);
        }));

    let canvas_payload: Arc<dyn std::any::Any + Send + Sync> = paint_handle;
    let canvas_node = NodeBlueprint::element(
        Tag::Canvas,
        vec!["w-[120px] h-[80px]".to_string()],
        vec![
            Attribute::property("id", "hud-gizmo"),
            Attribute::scene_payload_arc(canvas_payload),
        ],
        Vec::new(),
    );
    let root = NodeBlueprint::element(
        Tag::Div,
        vec!["w-[320px] h-[200px] flex p-[20px] bg-[#101018]".to_string()],
        Vec::new(),
        vec![canvas_node],
    );

    let mut runtime = AppRuntime::new(View::new(root), 320.0, 200.0, 1.0);
    let mut compositor = SwapchainCompositor::new(320, 200, 1.0);
    let mut presenter = SoftwareSurfacePresenter::new(320, 200, SwapchainFormat::Bgra8Unorm);

    // Frame 1: full initial paint.
    runtime
        .render_frame(&mut compositor, &mut presenter, true)
        .expect("initial render");
    let layout_after_initial = runtime.layout_computations();
    let gen_after_initial = runtime.display_list_generation();
    let calls_after_initial = paint_calls.get();

    // Sample pixel inside the canvas at (50, 50) (BGRA layout).
    let sample_px = |buf: &[u8], x: usize, y: usize| -> (u8, u8, u8, u8) {
        let idx = (y * 320 + x) * 4;
        (buf[idx + 2], buf[idx + 1], buf[idx], buf[idx + 3]) // (R, G, B, A)
    };
    let (r1, g1, b1, a1) = sample_px(&presenter.backing_buffer, 50, 50);
    assert!(
        r1 > 180 && g1 < 60 && b1 < 60 && a1 == 255,
        "Frame 1 canvas pixel must be red, got ({r1}, {g1}, {b1}, {a1})"
    );

    // Mutate canvas backing data and mark ONLY Canvas2D dirty (no DOM signal, no update_view).
    fill_mode.set(1);
    mark_canvas2d_dirty();
    assert!(runtime.poll_canvas2d_dirty());
    assert!(!runtime.is_paint_dirty());

    // Frame 2: lightweight in-place repaint.
    runtime
        .render_frame(&mut compositor, &mut presenter, false)
        .expect("canvas2d dirty render");

    assert_eq!(
        runtime.layout_computations(),
        layout_after_initial,
        "lightweight Canvas2D dirty repaint must NOT trigger flex layout recomputation"
    );
    assert_eq!(
        runtime.display_list_generation(),
        gen_after_initial + 1,
        "patching DrawCanvas2D in place must advance display_list_generation"
    );
    assert_eq!(
        paint_calls.get(),
        calls_after_initial + 1,
        "paint callback must be re-invoked exactly once"
    );
    assert!(!runtime.poll_canvas2d_dirty());

    let (r2, g2, b2, a2) = sample_px(&presenter.backing_buffer, 50, 50);
    assert!(
        g2 > 180 && r2 < 60 && b2 < 80 && a2 == 255,
        "Frame 2 canvas pixel must update to green via dirty-rect rasterization, got ({r2}, {g2}, {b2}, {a2})"
    );
}

#[test]
fn headless_frame_pump_supports_repaint_canvas2d_and_repaint_canvases_without_root_rebuild() {
    let root_builds = Rc::new(Cell::new(0usize));
    let canvas_paints = Rc::new(Cell::new(0usize));

    let rb = Rc::clone(&root_builds);
    let cp = Rc::clone(&canvas_paints);
    let paint_handle =
        Canvas2DPaintCallback::new(Rc::new(move |ctx: &mut Canvas2DContext, w, h| {
            cp.set(cp.get() + 1);
            ctx.set_fill_style(strata_style::types::Color::rgba(40, 120, 220, 255));
            ctx.fill_rect(0.0, 0.0, w, h);
        }));
    let payload: Arc<dyn std::any::Any + Send + Sync> = paint_handle;

    let frame_idx = Rc::new(Cell::new(0usize));
    let fi = Rc::clone(&frame_idx);

    let config = WindowConfig {
        title: "Canvas2D Pump Test".to_string(),
        width: 240,
        height: 160,
        ..WindowConfig::default()
    };

    std::env::set_var("STRATA_HEADLESS_EXIT_AFTER_FRAMES", "3");
    launch_headless_with_frame(
        move || {
            rb.set(rb.get() + 1);
            let canvas_node = NodeBlueprint::element(
                Tag::Canvas,
                vec!["w-[100px] h-[60px]".to_string()],
                vec![Attribute::scene_payload_arc(Arc::clone(&payload))],
                Vec::new(),
            );
            View::new(NodeBlueprint::element(
                Tag::Div,
                vec!["w-[240px] h-[160px] flex".to_string()],
                Vec::new(),
                vec![canvas_node],
            ))
        },
        config,
        |_ev, _rt| false,
        Some(std::time::Duration::from_millis(8)),
        move |_info: AppFrameInfo, _rt: &mut AppRuntime| {
            let n = fi.get();
            fi.set(n + 1);
            match n {
                0 => FrameOutcome::Unchanged,
                1 => FrameOutcome::RepaintCanvas2D,
                _ => FrameOutcome::RepaintCanvases,
            }
        },
    )
    .expect("launch_headless_with_frame must succeed");
    std::env::remove_var("STRATA_HEADLESS_EXIT_AFTER_FRAMES");

    assert_eq!(frame_idx.get(), 3);
    assert_eq!(
        root_builds.get(),
        1,
        "RepaintCanvas2D / RepaintCanvases must NEVER re-invoke root view closure"
    );
    assert!(
        canvas_paints.get() >= 3,
        "Canvas2D paint callback must execute for initial mount + RepaintCanvas2D + RepaintCanvases (got {})",
        canvas_paints.get()
    );
}

#[test]
fn canvas2d_measure_text_metrics_and_size_helpers_are_consistent() {
    let mut ctx = Canvas2DContext::new(400.0, 200.0);
    ctx.set_font("14px sans-serif");

    let m_short = ctx.measure_text("Hi");
    let m_long = ctx.measure_text("Hello, Strata Canvas2D!");
    assert!(m_short.width > 0.0 && m_short.height > 0.0);
    assert!(
        m_long.width > m_short.width,
        "longer text ({}) must measure wider than shorter text ({})",
        m_long.width,
        m_short.width
    );
    assert_eq!(
        ctx.measure_text_size("Hello, Strata Canvas2D!"),
        m_long.size()
    );

    let (w24, h24) = ctx.measure_text_at_size("Axis +Z", 24.0);
    ctx.set_font("24px sans-serif");
    let m24 = ctx.measure_text("Axis +Z");
    assert!(
        (w24 - m24.width).abs() < 1e-3 && (h24 - m24.height).abs() < 1e-3,
        "measure_text_at_size(text, 24.0) must match set_font(24px) + measure_text"
    );
    assert!(w24 > m_short.width && h24 > m_short.height);

    // Empty string must still report zero width and positive font line height.
    let m_empty = ctx.measure_text("");
    assert_eq!(m_empty.width, 0.0);
    assert!(m_empty.height > 0.0);
}
