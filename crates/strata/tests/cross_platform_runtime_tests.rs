//! Cross-platform runtime integration tests:
//! - Live keyboard modifiers on `MouseDown` (Left/Middle/Right) in `dispatch_native_platform_event`
//! - `OrbitControls` state persistence across parent DOM rebuilds when sibling signals update
//! - `launch_headless_with_frame` (`FrameOutcome::Dirty` / `RepaintCanvas3D` / `Unchanged`)
//! - Cross-platform window controls and legacy `gtk_*` compatibility exports

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use strata::prelude::*;
use strata_platform::{
    KeyCode, Modifiers, MouseButton, PlatformEvent, SoftwareSurfacePresenter, SwapchainCompositor,
    SwapchainFormat,
};
use strata_render::orbit_controls::OrbitControls;
use strata_render::scene3d::{Camera3D, Scene3D};

#[test]
fn dispatch_native_platform_event_propagates_live_modifiers_on_mouse_down() {
    type MouseModRecord = (i16, bool, bool, bool, bool);
    let seen_mods: Rc<RefCell<Vec<MouseModRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen_mods);

    let view = rsx! {
        <div
            style="width: 200px; height: 120px;"
            onmousedown={move |ev: Event| {
                seen_cb.borrow_mut().push((
                    ev.button,
                    ev.shift_key,
                    ev.ctrl_key,
                    ev.alt_key,
                    ev.meta_key,
                ));
            }}
        />
    };

    let mut runtime = AppRuntime::new(view, 200.0, 120.0, 1.0);
    let mut compositor = SwapchainCompositor::new(200, 120, 1.0);
    let mut presenter = SoftwareSurfacePresenter::new(200, 120, SwapchainFormat::Bgra8Unorm);
    let mut handler = |_: &PlatformEvent, _: &mut AppRuntime| false;

    // Press Shift+Ctrl via native KeyDown, then Left/Middle/Right MouseDown
    let mods = Modifiers {
        shift: true,
        ctrl: true,
        alt: false,
        meta: true,
    };
    let _ = strata::runtime::dispatch_native_platform_event(
        &PlatformEvent::KeyDown {
            key: KeyCode::KeyA,
            modifiers: mods,
        },
        &mut runtime,
        &mut compositor,
        &mut presenter,
        &mut handler,
    );

    for btn in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
        let _ = strata::runtime::dispatch_native_platform_event(
            &PlatformEvent::MouseDown {
                button: btn,
                x: 50.0,
                y: 50.0,
            },
            &mut runtime,
            &mut compositor,
            &mut presenter,
            &mut handler,
        );
    }

    let recorded = seen_mods.borrow();
    assert_eq!(
        recorded.len(),
        3,
        "Expected all 3 MouseDown buttons recorded"
    );
    for (idx, expected_btn) in [(0, 0i16), (1, 1i16), (2, 2i16)] {
        assert_eq!(
            recorded[idx],
            (expected_btn, true, true, false, true),
            "MouseDown button {expected_btn} must preserve live Shift+Ctrl+Meta modifiers"
        );
    }
    drop(recorded);

    // Focus loss clears cached modifiers so subsequent clicks have no stale modifiers
    let _ = strata::runtime::dispatch_native_platform_event(
        &PlatformEvent::WindowFocused(false),
        &mut runtime,
        &mut compositor,
        &mut presenter,
        &mut handler,
    );
    let _ = strata::runtime::dispatch_native_platform_event(
        &PlatformEvent::MouseDown {
            button: MouseButton::Left,
            x: 50.0,
            y: 50.0,
        },
        &mut runtime,
        &mut compositor,
        &mut presenter,
        &mut handler,
    );
    assert_eq!(
        seen_mods.borrow().last().copied(),
        Some((0, false, false, false, false))
    );
}

#[test]
fn orbit_controls_persist_across_parent_dom_rebuild() {
    let sibling_counter = Signal::new(0u32);
    let observed_thetas: Rc<RefCell<Vec<f32>>> = Rc::new(RefCell::new(Vec::new()));
    let observed_cb = Rc::clone(&observed_thetas);

    let make_scene = || {
        let mut s = Scene3D::new();
        s.camera = Camera3D::Perspective {
            fov_horizontal_deg: 60.0,
            near: 0.1,
            far: 1000.0,
            position: [0.0, 0.0, 20.0],
            target: [0.0, 0.0, 0.0],
        };
        s
    };

    let counter_for_view = sibling_counter.clone();
    let mut root_fn = move || {
        let count = counter_for_view.get();
        let scene = make_scene();
        let obs = Rc::clone(&observed_cb);
        let canvas = Canvas3D::builder()
            .scene(scene)
            .width(400.0)
            .height(300.0)
            .on_camera_change(move |ctrl: &OrbitControls| {
                obs.borrow_mut().push(ctrl.theta);
            })
            .build();
        rsx! {
            <div style="width: 400px; height: 340px;">
                <div>{format!("tick: {count}")}</div>
                {canvas}
            </div>
        }
    };

    let mut rt = AppRuntime::from_root(&mut root_fn, 400.0, 340.0, 1.0);
    rt.tick_frame();

    // Begin dragging the 3D viewport
    rt.dispatch_pointer_down(200.0, 180.0);
    rt.dispatch_pointer_move(260.0, 180.0);
    let theta_before_rebuild = *observed_thetas
        .borrow()
        .last()
        .expect("drag must emit initial camera theta");
    assert!(theta_before_rebuild.abs() > 0.05);

    // Trigger a parent DOM rebuild while the drag is STILL ACTIVE!
    sibling_counter.set(1);
    rt.update_root(&mut root_fn);

    // Continuing the drag after parent DOM rebuild must keep dragging from the preserved
    // OrbitControls state rather than dropping active drag / resetting theta to 0.
    rt.dispatch_pointer_move(320.0, 180.0);
    rt.dispatch_pointer_up(320.0, 180.0);

    let theta_after_rebuild = *observed_thetas.borrow().last().unwrap();
    assert!(
        (theta_after_rebuild - theta_before_rebuild).abs() > 0.05,
        "OrbitControls must retain active drag state across parent DOM rebuild (before={theta_before_rebuild}, after={theta_after_rebuild})"
    );
    assert!(
        theta_after_rebuild.abs() > theta_before_rebuild.abs(),
        "Continued drag in the same direction must accumulate monotonically"
    );
}

#[test]
fn launch_headless_with_frame_executes_on_frame_and_handles_repaint_canvas3d() {
    let frame_calls = Arc::new(AtomicUsize::new(0));
    let frame_calls_cb = Arc::clone(&frame_calls);
    let saw_repaint_dirty = Arc::new(AtomicBool::new(false));
    let saw_repaint_cb = Arc::clone(&saw_repaint_dirty);

    let config = WindowConfig {
        title: "Frame Scheduler Test".to_string(),
        width: 320,
        height: 200,
        ..WindowConfig::default()
    };

    launch_headless_with_frame(
        || rsx! { <div style="width: 320px; height: 200px;">"Frame Test"</div> },
        config,
        |_, _| false,
        Some(std::time::Duration::from_millis(8)),
        move |info, _rt| {
            assert_eq!(info.dt, std::time::Duration::from_millis(8));
            frame_calls_cb.fetch_add(1, Ordering::SeqCst);
            saw_repaint_cb.store(true, Ordering::SeqCst);
            FrameOutcome::RepaintCanvas3D
        },
    )
    .expect("launch_headless_with_frame must succeed");

    assert!(frame_calls.load(Ordering::SeqCst) >= 1);
    assert!(saw_repaint_dirty.load(Ordering::SeqCst));
}

#[test]
fn cross_platform_titlebar_legacy_window_controls_compile_and_are_safe_when_headless() {
    // Verifies legacy gtk_* compatibility exports exist unconditionally on all platforms
    // and safely delegate to native_controls when no window is registered.
    let _ = strata::gtk_is_maximized();
    let _ = strata::gtk_is_closing();
    let _ = strata::gtk_current_modifiers();
    let _ = strata::current_modifiers();
    let _ = strata::live_window_count();
    let _ = strata::active_window_id();
    strata::notify_all_windows_dirty();
    strata::set_clipboard_text("strata-clipboard-check");
    assert_eq!(
        strata::get_clipboard_text().as_deref(),
        Some("strata-clipboard-check")
    );
}
