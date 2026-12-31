use super::frameless_resize_edge;
use crate::window::CursorIcon;

#[test]
fn test_frameless_resize_edge_hit_testing() {
    assert_eq!(
        frameless_resize_edge(2.0, 2.0, 800, 600),
        Some((gtk::gdk::WindowEdge::NorthWest, CursorIcon::ResizeNw))
    );
    assert_eq!(
        frameless_resize_edge(798.0, 2.0, 800, 600),
        Some((gtk::gdk::WindowEdge::NorthEast, CursorIcon::ResizeNe))
    );
    assert_eq!(
        frameless_resize_edge(2.0, 598.0, 800, 600),
        Some((gtk::gdk::WindowEdge::SouthWest, CursorIcon::ResizeSw))
    );
    assert_eq!(
        frameless_resize_edge(798.0, 598.0, 800, 600),
        Some((gtk::gdk::WindowEdge::SouthEast, CursorIcon::ResizeSe))
    );
    assert_eq!(
        frameless_resize_edge(2.0, 300.0, 800, 600),
        Some((gtk::gdk::WindowEdge::West, CursorIcon::ResizeW))
    );
    assert_eq!(
        frameless_resize_edge(798.0, 300.0, 800, 600),
        Some((gtk::gdk::WindowEdge::East, CursorIcon::ResizeE))
    );
    assert_eq!(
        frameless_resize_edge(400.0, 2.0, 800, 600),
        Some((gtk::gdk::WindowEdge::North, CursorIcon::ResizeN))
    );
    assert_eq!(
        frameless_resize_edge(400.0, 598.0, 800, 600),
        Some((gtk::gdk::WindowEdge::South, CursorIcon::ResizeS))
    );
    assert_eq!(frameless_resize_edge(400.0, 300.0, 800, 600), None);
}

#[test]
fn test_client_side_decorations_supports_opaque_frameless_resize() {
    use crate::window::{WindowConfig, WindowDecoration};

    let csd = WindowConfig {
        decoration: WindowDecoration::ClientSideDecorations,
        resizable: true,
        transparent: false,
        ..Default::default()
    };
    assert!(
        csd.supports_frameless_resize(),
        "ClientSideDecorations must enable frameless resize without FramelessTransparent"
    );
    assert!(
        !csd.uses_transparent_surface(),
        "ClientSideDecorations must remain opaque by default"
    );

    let transparent_frameless = WindowConfig {
        decoration: WindowDecoration::FramelessTransparent,
        resizable: true,
        transparent: false,
        ..Default::default()
    };
    assert!(transparent_frameless.supports_frameless_resize());
    assert!(transparent_frameless.uses_transparent_surface());

    let native = WindowConfig {
        decoration: WindowDecoration::NativeOs,
        resizable: true,
        transparent: false,
        ..Default::default()
    };
    assert!(!native.supports_frameless_resize());
    assert!(!native.uses_transparent_surface());

    let non_resizable_csd = WindowConfig {
        decoration: WindowDecoration::ClientSideDecorations,
        resizable: false,
        ..Default::default()
    };
    assert!(!non_resizable_csd.supports_frameless_resize());

    let docked_csd = WindowConfig {
        decoration: WindowDecoration::ClientSideDecorations,
        resizable: true,
        dock_bottom_right: true,
        ..Default::default()
    };
    assert!(!docked_csd.supports_frameless_resize());
}

#[test]
fn test_should_use_gtk_x11_gpu_swapchain_policy() {
    use super::should_use_gtk_x11_gpu_swapchain;

    // Opaque 2D-only views (e.g., ClientSideDecorations / NativeOs) use the VSync GPU
    // swapchain by default so rapid hover redraws and focus events never flicker.
    assert!(should_use_gtk_x11_gpu_swapchain(false, false, false, false));
    // Explicit STRATA_GTK_CAIRO_2D opt-out falls back to GTK Cairo for 2D-only views.
    assert!(!should_use_gtk_x11_gpu_swapchain(false, false, false, true));
    // 3D viewports or GPU-2D always use the swapchain even when force_cairo_2d is set.
    assert!(should_use_gtk_x11_gpu_swapchain(true, false, false, true));
    assert!(should_use_gtk_x11_gpu_swapchain(false, true, false, true));
    // Transparent frameless 2D-only views stay on GTK RGBA Cairo unless 3D/GPU-2D is active.
    assert!(!should_use_gtk_x11_gpu_swapchain(false, false, true, false));
    assert!(should_use_gtk_x11_gpu_swapchain(true, false, true, false));
    assert!(should_use_gtk_x11_gpu_swapchain(false, true, true, false));
}

#[test]
fn test_gpu_surface_map_lifecycle_synchronizes_3d_2d_transitions() {
    use super::{GpuSurfaceMapLifecycle, GpuSurfaceTransitionAction};

    let mut lc = GpuSurfaceMapLifecycle::default();
    assert!(!lc.mapped);

    // 1. Staying in 2D while unmapped is a clean no-op.
    assert_eq!(
        lc.plan_frame(false, false),
        GpuSurfaceTransitionAction::NoOpUnmapped
    );
    assert!(!lc.commit_after_paint_unmap());

    // 2. 2D -> 3D: must prepare overlay & 3D cache BEFORE mapping, then map.
    assert_eq!(
        lc.plan_frame(true, true),
        GpuSurfaceTransitionAction::PrepareAndPresent3D {
            needs_map_before_present: true
        }
    );
    lc.mapped = true;

    // 3. Steady-state 3D frame: already mapped, no map/unmap churn.
    assert_eq!(
        lc.plan_frame(true, false),
        GpuSurfaceTransitionAction::PrepareAndPresent3D {
            needs_map_before_present: false
        }
    );

    // 4. 3D -> 2D triggered inside `on_event` (outside `connect_draw`): must NOT unmap
    // immediately — presents an opaque 2D transition frame and defers unmap until after-paint.
    assert_eq!(
        lc.plan_frame(false, false),
        GpuSurfaceTransitionAction::Present2DTransitionAndDeferUnmap
    );
    assert!(lc.mapped);
    assert!(lc.pending_unmap_after_cairo_draw);

    // 5. GTK `connect_draw` paints the 2D Cairo frame while child stays mapped, deferring unmap.
    assert_eq!(
        lc.plan_frame(false, true),
        GpuSurfaceTransitionAction::DeferUnmapUntilAfterPaint
    );
    assert!(lc.mapped);
    assert!(lc.pending_unmap_after_cairo_draw);

    // 6. `after-paint` fires after `gdk_window_end_paint`: commits XUnmapWindow cleanly.
    assert!(lc.commit_after_paint_unmap());
    assert!(!lc.mapped);
    assert!(!lc.pending_unmap_after_cairo_draw);

    // 7. Subsequent 2D -> 3D remap requests map-before-present again.
    assert_eq!(
        lc.plan_frame(true, false),
        GpuSurfaceTransitionAction::PrepareAndPresent3D {
            needs_map_before_present: true
        }
    );
    lc.mapped = true;

    // 8. Rapid 3D -> 2D -> 3D flip before `after-paint` fires cancels pending unmap cleanly.
    assert_eq!(
        lc.plan_frame(false, false),
        GpuSurfaceTransitionAction::Present2DTransitionAndDeferUnmap
    );
    assert!(lc.pending_unmap_after_cairo_draw);
    assert_eq!(
        lc.plan_frame(true, false),
        GpuSurfaceTransitionAction::PrepareAndPresent3D {
            needs_map_before_present: false
        }
    );
    assert!(!lc.pending_unmap_after_cairo_draw);
    assert!(!lc.commit_after_paint_unmap());
    assert!(lc.mapped);
}

#[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
#[test]
fn test_localized_portal_damage_marks_only_intersecting_64px_tiles() {
    let w = 1280u32;
    let h = 720u32;
    let cols = (w as usize).div_ceil(64); // 20
    let rows = (h as usize).div_ceil(64); // 12 -> 240 total tiles
    let mut bits = Vec::new();
    let mut rects = Vec::new();

    // Two disjoint hovered modal buttons on opposite sides of a centered dialog.
    let cancel_btn = strata_layout::Rect::new(420.0, 410.0, 96.0, 32.0);
    let confirm_btn = strata_layout::Rect::new(720.0, 410.0, 96.0, 32.0);
    let dirty = super::gtk_gpu_x11::mark_damage_rects_in_tile_grid(
        &[cancel_btn, confirm_btn],
        w,
        h,
        cols,
        rows,
        &mut bits,
        &mut rects,
    );
    assert!(
        dirty > 0 && dirty <= 6,
        "disjoint modal buttons should dirty at most 6 tiles out of 240, got {dirty}"
    );
    assert_eq!(
        rects.len(),
        2,
        "disjoint buttons must stay two separate tight upload rects instead of merging across the dialog"
    );
}

#[test]
fn test_viewport_3d_resize_and_interactive_half_res_fallback() {
    let scene = std::sync::Arc::new(strata_render::scene3d::Scene3D::new());
    // 1. Cold render at 200x200 produces full-res surface.
    let first = super::viewport_3d_surface_with_fallback(&scene, 200, 200, true).unwrap();
    assert_eq!((first.src_width, first.src_height), (200, 200));
    assert!(!first.needs_debounced_full_res);

    // 2. Immediate resize of the same Arc<Scene3D> to 210x200 reuses cached 200x200 surface.
    let resized = super::viewport_3d_surface_with_fallback(&scene, 210, 200, true).unwrap();
    assert_eq!((resized.src_width, resized.src_height), (200, 200));
    assert!(resized.needs_debounced_full_res);

    // 3. Rapid camera pan (new Arc<Scene3D>) within interactive window uses half-res.
    let scene_moved = std::sync::Arc::new(strata_render::scene3d::Scene3D::new());
    let panned =
        super::viewport_3d_surface_with_fallback(&scene_moved, 210, 200, true).unwrap();
    assert_eq!((panned.src_width, panned.src_height), (105, 100));
    assert!(panned.needs_debounced_full_res);
}

#[test]
fn test_window_drag_clears_when_button1_released_after_wm_grab() {
    super::DRAG_STATE.with(|d| {
        d.set(Some(super::WindowDragState {
            start_root_x: 100.0,
            start_root_y: 50.0,
            start_win_x: 200,
            start_win_y: 120,
            active: true,
        }));
    });

    // While left mouse button is still held, motion updates window coordinates.
    assert_eq!(
        super::step_window_drag_motion(true, false, 145.0, 80.0),
        Some((245, 150))
    );
    assert!(super::DRAG_STATE.with(|d| d.get().is_some()));

    // When WM consumed button release, next motion arrives without BUTTON1_MASK:
    // must clear DRAG_STATE and stop moving the window.
    assert_eq!(
        super::step_window_drag_motion(false, false, 300.0, 200.0),
        None
    );
    assert!(super::DRAG_STATE.with(|d| d.get().is_none()));
}

#[test]
fn test_tick_rearm_preserves_pending_unless_strictly_earlier() {
    use std::time::{Duration, Instant};
    let t0 = Instant::now();
    let d16 = Duration::from_millis(16);
    let d4 = Duration::from_millis(4);

    // No tick pending -> arms at t0 + 16ms.
    assert_eq!(
        super::compute_tick_rearm_decision(None, t0, Some(d16)),
        super::TickRearmDecision::ArmAt(t0 + d16, d16)
    );

    // MouseMove 5ms later requesting another 16ms wakeup (t0 + 21ms >= t0 + 16ms)
    // must keep existing pending tick instead of cancelling/postponing it.
    let armed = Some(t0 + d16);
    let t_move = t0 + Duration::from_millis(5);
    assert_eq!(
        super::compute_tick_rearm_decision(armed, t_move, Some(d16)),
        super::TickRearmDecision::KeepPending
    );

    // Immediate wakeup (0ms) or strictly earlier wakeup (t_move + 4ms < t0 + 16ms) re-arms earlier.
    assert_eq!(
        super::compute_tick_rearm_decision(armed, t_move, Some(d4)),
        super::TickRearmDecision::ArmAt(t_move + d4, d4)
    );
    assert_eq!(
        super::compute_tick_rearm_decision(armed, t_move, Some(Duration::ZERO)),
        super::TickRearmDecision::ArmAt(t_move, Duration::ZERO)
    );

    // No future wakeup needed -> cancels armed tick cleanly.
    assert_eq!(
        super::compute_tick_rearm_decision(armed, t_move, None),
        super::TickRearmDecision::CancelPending
    );
    assert_eq!(
        super::compute_tick_rearm_decision(None, t_move, None),
        super::TickRearmDecision::KeepPending
    );
}

#[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
#[test]
fn test_overlay_64x64_tile_damage_isolates_moving_labels_from_static_hud() {
    use strata_layout::Rect;
    use strata_primitives::Rgba;
    use strata_render::compositor::{DisplayList, DrawCommand};

    let make_frame = |label_x: f32| -> DisplayList {
        let mut dl = DisplayList::new();
        // Full-screen root + 3D viewport hole
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            color: Rgba::rgba(9, 9, 11, 255),
        });
        // Static top-right HUD panel (around x=1500..1900, y=12..140)
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(1500.0, 12.0, 400.0, 128.0),
            color: Rgba::rgba(20, 20, 24, 220),
        });
        // Moving map label pill around (label_x, 540)
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(label_x, 540.0, 72.0, 20.0),
            color: Rgba::rgba(0, 0, 0, 180),
        });
        dl
    };

    let cols = 1920usize.div_ceil(64);
    let rows = 1080usize.div_ceil(64);
    let mut h1 = Vec::new();
    let mut h2 = Vec::new();
    super::gtk_gpu_x11::compute_overlay_tile_hashes(
        &make_frame(420.0),
        1920,
        1080,
        true,
        None,
        cols,
        rows,
        &mut h1,
    );
    super::gtk_gpu_x11::compute_overlay_tile_hashes(
        &make_frame(423.5),
        1920,
        1080,
        true,
        None,
        cols,
        rows,
        &mut h2,
    );

    let mut dirty_bits = vec![0u64; (cols * rows).div_ceil(64)];
    let mut dirty_count = 0usize;
    for (i, (&a, &b)) in h1.iter().zip(h2.iter()).enumerate() {
        if a != b {
            dirty_bits[i >> 6] |= 1u64 << (i & 63);
            dirty_count += 1;
        }
    }
    assert!(
        dirty_count > 0 && dirty_count <= 8,
        "moving 1 label should dirty only 2..8 64x64 tiles out of 510, got {dirty_count}"
    );
    // Static top-right HUD (1500..1900, 12..140) must NOT overlap any dirty tile!
    assert!(
        !super::rect_overlaps_dirty_tiles(1488.0, 0.0, 1912.0, 152.0, &dirty_bits, cols, rows),
        "static top-right HUD panel must be completely culled on label-only frames"
    );
    // Moved label region (420..495, 540..560) MUST overlap dirty tiles!
    assert!(super::rect_overlaps_dirty_tiles(
        420.0,
        540.0,
        495.0,
        560.0,
        &dirty_bits,
        cols,
        rows
    ));
}

#[test]
fn test_resolve_gtk_keycode_printable_and_evdev_fallback() {
    use crate::events::KeyCode;
    assert_eq!(super::resolve_gtk_keycode("k", 45), KeyCode::KeyK);
    assert_eq!(super::resolve_gtk_keycode("K", 45), KeyCode::KeyK);
    assert_eq!(super::resolve_gtk_keycode("l", 46), KeyCode::KeyL);
    assert_eq!(super::resolve_gtk_keycode("L", 46), KeyCode::KeyL);
    // Non-Latin layout or shifted symbol falls back to evdev+8 hardware keycode:
    assert_eq!(super::resolve_gtk_keycode("Cyrillic_el", 45), KeyCode::KeyK);
    assert_eq!(super::resolve_gtk_keycode("Cyrillic_de", 46), KeyCode::KeyL);
    assert_eq!(super::resolve_gtk_keycode("exclam", 10), KeyCode::Digit1);
    assert_eq!(super::resolve_gtk_keycode("idotless", 31), KeyCode::KeyI);
    // Punctuation keys (both GDK keyval names and evdev+8 fallback):
    assert_eq!(super::resolve_gtk_keycode("slash", 61), KeyCode::Slash);
    assert_eq!(super::resolve_gtk_keycode("question", 61), KeyCode::Slash);
    assert_eq!(super::resolve_gtk_keycode("comma", 59), KeyCode::Comma);
    assert_eq!(super::resolve_gtk_keycode("period", 60), KeyCode::Period);
    assert_eq!(super::resolve_gtk_keycode("minus", 20), KeyCode::Minus);
    assert_eq!(super::resolve_gtk_keycode("equal", 21), KeyCode::Equals);
    assert_eq!(super::resolve_gtk_keycode("plus", 21), KeyCode::Equals);
    assert_eq!(
        super::resolve_gtk_keycode("bracketleft", 34),
        KeyCode::BracketLeft
    );
    assert_eq!(
        super::resolve_gtk_keycode("bracketright", 35),
        KeyCode::BracketRight
    );
    assert_eq!(
        super::resolve_gtk_keycode("semicolon", 47),
        KeyCode::Semicolon
    );
    assert_eq!(super::resolve_gtk_keycode("apostrophe", 48), KeyCode::Quote);
    assert_eq!(super::resolve_gtk_keycode("quotedbl", 48), KeyCode::Quote);
    assert_eq!(
        super::resolve_gtk_keycode("backslash", 51),
        KeyCode::Backslash
    );
    assert_eq!(super::resolve_gtk_keycode("bar", 51), KeyCode::Backslash);
    assert_eq!(super::resolve_gtk_keycode("grave", 49), KeyCode::Backquote);
    assert_eq!(
        super::resolve_gtk_keycode("unknown_sym", 48),
        KeyCode::Quote
    );
    assert_eq!(
        super::resolve_gtk_keycode("unknown_sym", 51),
        KeyCode::Backslash
    );
    assert_eq!(
        super::resolve_gtk_keycode("unknown_sym", 61),
        KeyCode::Slash
    );
    assert_eq!(
        super::resolve_gtk_keycode("unknown_sym", 59),
        KeyCode::Comma
    );
    assert_eq!(
        super::resolve_gtk_keycode("unknown_sym", 20),
        KeyCode::Minus
    );
    assert_eq!(
        super::resolve_gtk_keycode("unknown_sym", 21),
        KeyCode::Equals
    );
}

#[test]
fn test_compute_gtk_scroll_deltas_calibrates_wheel_touchpad_and_stop_events() {
    use gtk::gdk::ScrollDirection;

    // Finger-lift stop events and zero deltas must not emit synthetic scroll/move traffic.
    assert_eq!(
        super::compute_gtk_scroll_deltas(Some((0.0, 0.0)), ScrollDirection::Smooth, true, true),
        None
    );
    assert_eq!(
        super::compute_gtk_scroll_deltas(
            Some((0.0, 1.0)),
            ScrollDirection::Smooth,
            true,
            false
        ),
        None
    );
    assert_eq!(
        super::compute_gtk_scroll_deltas(
            Some((0.0, 0.0)),
            ScrollDirection::Smooth,
            false,
            true
        ),
        None
    );

    // Discrete wheel clicks (legacy direction and XI2 smooth mouse unit) use tuned 64px step.
    assert_eq!(
        super::compute_gtk_scroll_deltas(None, ScrollDirection::Down, false, false),
        Some((0.0, super::GTK_DISCRETE_WHEEL_STEP_PX))
    );
    assert_eq!(
        super::compute_gtk_scroll_deltas(None, ScrollDirection::Up, false, false),
        Some((0.0, -super::GTK_DISCRETE_WHEEL_STEP_PX))
    );
    assert_eq!(
        super::compute_gtk_scroll_deltas(None, ScrollDirection::Left, false, false),
        Some((-super::GTK_DISCRETE_WHEEL_STEP_PX, 0.0))
    );
    assert_eq!(
        super::compute_gtk_scroll_deltas(
            Some((0.0, 1.0)),
            ScrollDirection::Smooth,
            false,
            false
        ),
        Some((0.0, super::GTK_DISCRETE_WHEEL_STEP_PX))
    );

    // High-res mouse wheel sub-detents scale linearly with discrete wheel step.
    assert_eq!(
        super::compute_gtk_scroll_deltas(
            Some((0.0, 0.25)),
            ScrollDirection::Smooth,
            false,
            false
        ),
        Some((0.0, super::GTK_DISCRETE_WHEEL_STEP_PX * 0.25))
    );

    // Touchpad/trackpoint streams use calmer scale without over-amplification.
    let (tx, ty) = super::compute_gtk_scroll_deltas(
        Some((0.25, -0.5)),
        ScrollDirection::Smooth,
        false,
        true,
    )
    .unwrap();
    assert!((tx - 10.0).abs() < 1e-4);
    assert!((ty + 20.0).abs() < 1e-4);
}

#[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
#[test]
fn test_overlay_tile_hashes_track_push_transform_incrementally() {
    use strata_layout::Rect;
    use strata_primitives::geom::Matrix4x4;
    use strata_primitives::Rgba;
    use strata_render::compositor::{DisplayList, DrawCommand};

    let build_list = |box_y: f32| {
        let mut dl = DisplayList::new();
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 0.0, 1280.0, 720.0),
            color: Rgba::rgba(10, 10, 12, 255),
        });
        dl.push(DrawCommand::PushTransform {
            matrix: Matrix4x4::translation(400.0, box_y, 0.0),
        });
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 0.0, 48.0, 48.0),
            color: Rgba::rgba(255, 255, 255, 255),
        });
        dl.push(DrawCommand::PopTransform);
        dl
    };

    let cols = 1280usize.div_ceil(64);
    let rows = 720usize.div_ceil(64);
    let mut h1 = Vec::new();
    let mut h2 = Vec::new();
    super::gtk_gpu_x11::compute_overlay_tile_hashes(
        &build_list(100.0),
        1280,
        720,
        true,
        None,
        cols,
        rows,
        &mut h1,
    );
    super::gtk_gpu_x11::compute_overlay_tile_hashes(
        &build_list(112.0),
        1280,
        720,
        true,
        None,
        cols,
        rows,
        &mut h2,
    );

    let mut dirty_bits = vec![0u64; (cols * rows).div_ceil(64)];
    let mut dirty_count = 0usize;
    for (i, (&a, &b)) in h1.iter().zip(h2.iter()).enumerate() {
        if a != b {
            dirty_bits[i >> 6] |= 1u64 << (i & 63);
            dirty_count += 1;
        }
    }
    assert!(
        dirty_count > 0 && dirty_count <= 4,
        "transformed box translation should only dirty local tiles, got {dirty_count}"
    );
    // Original origin (0..64, 0..64) must remain completely clean!
    assert!(!super::rect_overlaps_dirty_tiles(
        0.0,
        0.0,
        64.0,
        64.0,
        &dirty_bits,
        cols,
        rows
    ));
    // Translated rect around (400..448, 100..160) must be dirty!
    assert!(super::rect_overlaps_dirty_tiles(
        400.0,
        100.0,
        448.0,
        160.0,
        &dirty_bits,
        cols,
        rows
    ));
}

#[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
#[test]
fn test_overlay_tile_cache_scopes_push_filter_and_isolation() {
    use strata_layout::geometry::Rect;
    use strata_render::{DisplayList, DrawCommand};
    use strata_style::effects::{BackdropFilter, FilterOp};
    use strata_style::types::Color as Rgba;

    let build_list = |tooltip_alpha: u8| {
        let mut dl = DisplayList::new();
        // Background panel across the left sidebar (unrelated tiles)
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 0.0, 320.0, 720.0),
            color: Rgba::rgba(15, 20, 28, 240),
        });
        // Isolated + blur(12px) tooltip near (900..1020, 400..460)
        dl.push(DrawCommand::PushIsolation { isolate: true });
        dl.push(DrawCommand::PushFilter {
            filter: BackdropFilter {
                operations: vec![FilterOp::Blur(12.0)],
            },
            bounds: Rect::new(900.0, 400.0, 120.0, 60.0),
        });
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(900.0, 400.0, 120.0, 60.0),
            color: Rgba::rgba(40, 120, 220, tooltip_alpha),
        });
        dl.push(DrawCommand::PopFilter);
        dl.push(DrawCommand::PopIsolation);
        dl
    };

    let cols = 1920usize.div_ceil(64);
    let rows = 1080usize.div_ceil(64);
    let mut h1 = Vec::new();
    let mut h2 = Vec::new();
    super::gtk_gpu_x11::compute_overlay_tile_hashes(
        &build_list(200),
        1920,
        1080,
        true,
        None,
        cols,
        rows,
        &mut h1,
    );
    super::gtk_gpu_x11::compute_overlay_tile_hashes(
        &build_list(245),
        1920,
        1080,
        true,
        None,
        cols,
        rows,
        &mut h2,
    );

    let mut dirty_bits = vec![0u64; (cols * rows).div_ceil(64)];
    let mut dirty_count = 0usize;
    for (i, (&a, &b)) in h1.iter().zip(h2.iter()).enumerate() {
        if a != b {
            dirty_bits[i >> 6] |= 1u64 << (i & 63);
            dirty_count += 1;
        }
    }
    let total_tiles = cols * rows; // 30 * 17 = 510 tiles
    assert!(
        dirty_count > 0 && dirty_count <= 20,
        "PushFilter(blur 12px) + PushIsolation must only dirty padded local tiles, got {dirty_count}/{total_tiles}"
    );
    // Far-away left sidebar tile (0..64, 0..64) must remain completely cached/clean!
    assert!(!super::rect_overlaps_dirty_tiles(
        0.0,
        0.0,
        64.0,
        64.0,
        &dirty_bits,
        cols,
        rows
    ));
    // Padded halo (900 - 36 = 864, 400 - 36 = 364) must be marked dirty!
    assert!(super::rect_overlaps_dirty_tiles(
        866.0,
        366.0,
        880.0,
        380.0,
        &dirty_bits,
        cols,
        rows
    ));
}

#[test]
fn test_gtk_scroll_dedup_suppresses_paired_discrete_event_at_same_timestamp() {
    let mut last_smooth = None;
    // Standalone discrete event passes through.
    assert!(!super::should_dedup_discrete_scroll_event(
        &mut last_smooth,
        false,
        1000
    ));
    // Smooth event records its timestamp and passes through.
    assert!(!super::should_dedup_discrete_scroll_event(
        &mut last_smooth,
        true,
        2000
    ));
    // Paired colliding discrete event with the exact same X11/XI2 timestamp is deduplicated.
    assert!(super::should_dedup_discrete_scroll_event(
        &mut last_smooth,
        false,
        2000
    ));
    // Subsequent discrete event at a new timestamp passes through.
    assert!(!super::should_dedup_discrete_scroll_event(
        &mut last_smooth,
        false,
        2016
    ));
    // Zero timestamp (synthetic/uncalibrated) never falsely deduplicates.
    assert!(!super::should_dedup_discrete_scroll_event(
        &mut last_smooth,
        true,
        0
    ));
    assert!(!super::should_dedup_discrete_scroll_event(
        &mut last_smooth,
        false,
        0
    ));
}

#[test]
fn test_gtk_take_scroll_pointer_pos_consumes_once() {
    super::LAST_SCROLL_POINTER_POS.with(|p| p.set(Some((142.5, 288.0))));
    assert_eq!(super::gtk_take_scroll_pointer_pos(), Some((142.5, 288.0)));
    assert_eq!(super::gtk_take_scroll_pointer_pos(), None);
}

#[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
#[test]
fn test_gtk_gpu_destroy_active_is_idempotent() {
    super::gtk_gpu_x11::destroy_active();
    super::gtk_gpu_x11::destroy_active();
    assert!(!super::gtk_gpu_x11::is_active());
}

#[test]
fn test_gdk_frame_clock_rejects_60hz_fallback_on_144hz_monitor() {
    let refresh_144hz = std::time::Duration::from_nanos(1_000_000_000_000 / 144_003); // ~6944 us
    let refresh_60hz = std::time::Duration::from_micros(16_667);

    // X11 GdkFrameClockIdle hardcoded 60 Hz (16667 us) must be rejected on a 144 Hz monitor.
    assert!(!super::gdk_frame_clock_matches_monitor_refresh(
        16_667,
        refresh_144hz
    ));
    // Unknown/zero clock refresh interval must be rejected.
    assert!(!super::gdk_frame_clock_matches_monitor_refresh(
        0,
        refresh_144hz
    ));
    // True native 144 Hz frame clock (~6944 us) is accepted.
    assert!(super::gdk_frame_clock_matches_monitor_refresh(
        6_944,
        refresh_144hz
    ));
    // True native 60 Hz frame clock (~16667 us) on a 60 Hz monitor is accepted.
    assert!(super::gdk_frame_clock_matches_monitor_refresh(
        16_667,
        refresh_60hz
    ));
}

#[test]
fn test_vsync_idle_pacing_gates_on_active_present_and_refresh_window() {
    let refresh_144hz = std::time::Duration::from_micros(6_944);
    // Active Fifo VSync frame that just presented with next wakeup within 1 refresh period
    // self-paces via idle_add_local_full so Vulkan VBlank drives exact 144 Hz cadence.
    assert!(super::should_use_vsync_idle_pacing(
        std::time::Duration::from_micros(6_100),
        refresh_144hz,
        true,
        true
    ));
    // Once on_frame returns Unchanged (no present happened), idle pacing MUST stop (zero spin).
    assert!(!super::should_use_vsync_idle_pacing(
        std::time::Duration::from_micros(6_100),
        refresh_144hz,
        false,
        true
    ));
    // Explicit slower timer (e.g. 16 ms or 250 ms caret blink) must NOT accelerate to 144 Hz.
    assert!(!super::should_use_vsync_idle_pacing(
        std::time::Duration::from_millis(16),
        refresh_144hz,
        true,
        true
    ));
    // Uncapped / Immediate surface must not treat present as blocking VBlank pacing.
    assert!(!super::should_use_vsync_idle_pacing(
        std::time::Duration::from_micros(6_100),
        refresh_144hz,
        true,
        false
    ));
}

#[test]
fn test_classify_gtk_scroll_event_separates_discrete_wheel_from_touchpad_and_hires_mouse() {
    use gtk::gdk::ScrollDirection;

    // Standard discrete notched mouse wheel (±1.0 detent) -> NOT continuous (uses smooth spring).
    let (dx, dy, is_cont, is_hires) = super::classify_gtk_scroll_event(
        Some((0.0, 1.0)),
        ScrollDirection::Smooth,
        false,
        false,
        false,
    )
    .expect("discrete mouse detent must emit");
    assert_eq!((dx, dy), (0.0, super::GTK_DISCRETE_WHEEL_STEP_PX));
    assert!(!is_cont);
    assert!(!is_hires);

    // Legacy discrete Direction::Down -> NOT continuous.
    let (_, dy_leg, is_cont_leg, _) =
        super::classify_gtk_scroll_event(None, ScrollDirection::Down, false, false, false)
            .expect("legacy discrete scroll must emit");
    assert_eq!(dy_leg, super::GTK_DISCRETE_WHEEL_STEP_PX);
    assert!(!is_cont_leg);

    // Touchpad smooth delta -> continuous 1:1 tracking (even if delta happens to be 1.0).
    let (_, dy_tp, is_cont_tp, _) = super::classify_gtk_scroll_event(
        Some((0.0, 0.35)),
        ScrollDirection::Smooth,
        false,
        true,
        false,
    )
    .expect("touchpad scroll must emit");
    assert!((dy_tp - 14.0).abs() < 1e-3);
    assert!(is_cont_tp);

    // High-resolution mouse wheel (fractional detent e.g. 1/12 or 0.25) -> continuous 1:1 tracking!
    let (_, dy_hr, is_cont_hr, is_hires_hr) = super::classify_gtk_scroll_event(
        Some((0.0, 0.25)),
        ScrollDirection::Smooth,
        false,
        false,
        false,
    )
    .expect("high-res mouse wheel must emit");
    assert!((dy_hr - 16.0).abs() < 1e-3);
    assert!(is_cont_hr);
    assert!(is_hires_hr);

    // Occasional 1.0 packet during an active high-res mouse spin stays continuous via hysteresis.
    let (_, _, is_cont_hyst, _) = super::classify_gtk_scroll_event(
        Some((0.0, 1.0)),
        ScrollDirection::Smooth,
        false,
        false,
        true,
    )
    .expect("hysteresis packet must emit");
    assert!(is_cont_hyst);
}

#[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
#[test]
fn test_cairo_scroll_blit_matches_full_rasterization_byte_for_byte() {
    use strata_layout::Rect;
    use strata_render::compositor::{DisplayList, DrawCommand, ScrollBlitHint};
    use strata_style::types::{BorderRadius, Color, EdgeInsets};

    let w = 240u32;
    let h = 220u32;
    let clip_rect = Rect::new(10.0, 20.0, 200.0, 180.0);
    let clip_radius = BorderRadius::all(6.0);

    let build_list = |scroll_y: f32, thumb_y: f32, with_top_overlay: bool| -> DisplayList {
        let mut list = DisplayList::new();
        // Window solid backdrop
        list.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 0.0, w as f32, h as f32),
            color: Color::rgba(15, 23, 42, 255),
        });
        // Scroller container background
        list.push(DrawCommand::DrawRoundedRect {
            bounds: clip_rect,
            color: Color::rgba(30, 41, 59, 255),
            border_radius: clip_radius,
            border_width: EdgeInsets::all(0.0),
            border_color: None,
        });
        // Scroller clipped interior
        list.push(DrawCommand::PushClip {
            bounds: clip_rect,
            radius: clip_radius,
        });
        for i in 0..14 {
            let row_y = clip_rect.y + 8.0 + (i as f32) * 24.0 - scroll_y;
            list.push(DrawCommand::DrawRoundedRect {
                bounds: Rect::new(clip_rect.x + 8.0, row_y, 170.0, 20.0),
                color: if i % 2 == 0 {
                    Color::rgba(51, 65, 85, 255)
                } else {
                    Color::rgba(39, 52, 73, 255)
                },
                border_radius: BorderRadius::all(3.0),
                border_width: EdgeInsets::all(0.0),
                border_color: None,
            });
            list.push(DrawCommand::DrawText {
                text: format!("Channel Row {i:02}"),
                origin: (clip_rect.x + 14.0, row_y + 14.0),
                font_size: 12.0,
                font_weight: strata_style::types::FontWeight::Normal,
                font_family: strata_primitives::AtomId(0),
                color: Color::rgba(226, 232, 240, 255),
                bounds_width: Some(150.0),
                bounds_height: Some(20.0),
                line_height: 16.0,
                text_align: strata_style::types::TextAlign::Left,
                is_monospace: false,
            });
        }
        list.push(DrawCommand::PopClip);
        // Hoisted scrollbar thumb clipped to the same clip_rect
        list.push(DrawCommand::PushClip {
            bounds: clip_rect,
            radius: clip_radius,
        });
        list.push(DrawCommand::DrawRoundedRect {
            bounds: Rect::new(clip_rect.x + clip_rect.width - 8.0, thumb_y, 5.0, 44.0),
            color: Color::rgba(255, 255, 255, 110),
            border_radius: BorderRadius::all(2.5),
            border_width: EdgeInsets::all(0.0),
            border_color: None,
        });
        list.push(DrawCommand::PopClip);

        if with_top_overlay {
            list.push(DrawCommand::DrawRect {
                bounds: Rect::new(40.0, 60.0, 80.0, 30.0),
                color: Color::rgba(239, 68, 68, 220),
            });
        }
        list
    };

    let render_full = |list: &DisplayList| -> cairo::ImageSurface {
        let surf = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32)
            .expect("create surface");
        {
            let cr = cairo::Context::new(&surf).expect("create context");
            cr.set_font_options(&super::parity_font_options());
            cr.set_operator(cairo::Operator::Source);
            cr.set_source_rgb(0.035, 0.035, 0.043);
            let _ = cr.paint();
            cr.set_operator(cairo::Operator::Over);
            super::render_display_list_to_cairo_impl(&cr, list, true);
        }
        surf.flush();
        surf
    };

    let list_0 = build_list(0.0, 24.0, false);
    let list_down = build_list(7.0, 27.0, false);
    let list_up = build_list(2.0, 25.0, false);
    let list_overlay = build_list(7.0, 27.0, true);

    let hint_down = ScrollBlitHint {
        clip_bounds: clip_rect,
        clip_radius,
        dx_px: 0,
        dy_px: -7,
        old_thumb_bounds: Some(Rect::new(
            clip_rect.x + clip_rect.width - 8.0,
            24.0,
            5.0,
            44.0,
        )),
        new_thumb_bounds: Some(Rect::new(
            clip_rect.x + clip_rect.width - 8.0,
            27.0,
            5.0,
            44.0,
        )),
        opaque_background: true,
    };
    assert!(
        super::gtk_gpu_x11::validate_scroll_blit_in_display_list(
            &list_down, &hint_down, w, h, None
        ),
        "clean scroll container must validate for Cairo scroll-blit"
    );
    assert!(
        !super::gtk_gpu_x11::validate_scroll_blit_in_display_list(
            &list_overlay,
            &hint_down,
            w,
            h,
            None
        ),
        "higher-z overlay sitting on top of scroll container must reject scroll-blit"
    );

    let mut surf_blit = render_full(&list_0);
    let upload_rects = super::gtk_gpu_x11::apply_cairo_scroll_blit(
        &mut surf_blit,
        w,
        h,
        false,
        &list_down,
        &hint_down,
        &[],
        None,
    )
    .expect("scroll-down blit must succeed");
    assert!(!upload_rects.is_empty());
    surf_blit.flush();

    let mut surf_ref_down = render_full(&list_down);
    {
        let blit_bytes = surf_blit.data().expect("blit data");
        let ref_bytes = surf_ref_down.data().expect("ref data");
        assert_eq!(
            &*blit_bytes, &*ref_bytes,
            "Scroll-down Cairo scroll-blit must match fresh full rasterization byte-for-byte"
        );
    }

    // Now scroll UP (+5 px, content shifts down by +5) and verify byte-for-byte parity again!
    let hint_up = ScrollBlitHint {
        clip_bounds: clip_rect,
        clip_radius,
        dx_px: 0,
        dy_px: 5,
        old_thumb_bounds: Some(Rect::new(
            clip_rect.x + clip_rect.width - 8.0,
            27.0,
            5.0,
            44.0,
        )),
        new_thumb_bounds: Some(Rect::new(
            clip_rect.x + clip_rect.width - 8.0,
            25.0,
            5.0,
            44.0,
        )),
        opaque_background: true,
    };
    super::gtk_gpu_x11::apply_cairo_scroll_blit(
        &mut surf_blit,
        w,
        h,
        false,
        &list_up,
        &hint_up,
        &[],
        None,
    )
    .expect("scroll-up blit must succeed");
    surf_blit.flush();
    let mut surf_ref_up = render_full(&list_up);
    {
        let blit_bytes = surf_blit.data().expect("blit data up");
        let ref_bytes = surf_ref_up.data().expect("ref data up");
        assert_eq!(
            &*blit_bytes, &*ref_bytes,
            "Scroll-up Cairo scroll-blit must match fresh full rasterization byte-for-byte"
        );
    }
}

#[test]
fn test_gtk_msaa_samples_normalization_and_session_reset() {
    assert_eq!(super::normalize_msaa_samples(0), 1);
    assert_eq!(super::normalize_msaa_samples(1), 1);
    assert_eq!(super::normalize_msaa_samples(2), 1);
    assert_eq!(super::normalize_msaa_samples(4), 4);
    assert_eq!(super::normalize_msaa_samples(8), 4);

    let cfg = crate::window::WindowConfig::default().with_msaa_samples(4);
    assert_eq!(cfg.msaa_samples, 4);

    super::ACTIVE_MSAA_SAMPLES.with(|m| m.set(super::normalize_msaa_samples(cfg.msaa_samples)));
    assert_eq!(super::ACTIVE_MSAA_SAMPLES.with(|m| m.get()), 4);
    assert_eq!(super::gtk_active_msaa_samples(), None);

    #[cfg(feature = "wgpu-backend")]
    {
        let scene = strata_render::scene3d::Scene3D::new();
        if let Some(bgra) =
            crate::wgpu_surface::render_scene_3d_wgpu_bgra_msaa(&scene, 16, 16, 4)
        {
            assert_eq!(bgra.len(), 16 * 16 * 4);
        }
    }

    super::clear_gtk_session_tls();
    assert_eq!(super::ACTIVE_MSAA_SAMPLES.with(|m| m.get()), 1);
}

#[test]
fn test_hash_single_draw_command_distinguishes_svg_gradients() {
    use strata_layout::Rect;
    use strata_render::{
        DrawCommand, FillRule, StrokeLineCap, StrokeLineJoin, SvgGradientStop,
        SvgGradientUnits, SvgLinearGradient, SvgSpreadMethod,
    };
    use strata_style::types::Color;

    let make_cmd = |end_color: Color| DrawCommand::DrawSvgPath {
        bounds: Rect::new(0.0, 0.0, 32.0, 32.0),
        path_data: "M 0 0 h 32 v 32 h -32 Z".to_string(),
        stroke_color: None,
        fill_color: None,
        fill_gradient: Some(SvgLinearGradient {
            x1: 0.0,
            y1: 0.0,
            x2: 1.0,
            y2: 0.0,
            units: SvgGradientUnits::ObjectBoundingBox,
            spread: SvgSpreadMethod::Pad,
            stops: vec![
                SvgGradientStop {
                    offset: 0.0,
                    color: Color::rgb(255, 0, 0),
                },
                SvgGradientStop {
                    offset: 1.0,
                    color: end_color,
                },
            ],
        }),
        stroke_gradient: None,
        stroke_width: 0.0,
        stroke_linecap: StrokeLineCap::Butt,
        stroke_linejoin: StrokeLineJoin::Miter,
        stroke_dasharray: Vec::new(),
        fill_rule: FillRule::NonZero,
        view_box: (32.0, 32.0),
    };

    let h1 = super::gtk_gpu_x11::hash_single_draw_command(&make_cmd(Color::rgb(0, 0, 255)), 0);
    let h2 = super::gtk_gpu_x11::hash_single_draw_command(&make_cmd(Color::rgb(0, 255, 0)), 0);
    assert_ne!(
        h1, h2,
        "64x64 overlay tile cache hash must distinguish SVG linearGradient stop colors"
    );
}

#[test]
fn test_r6_hash_and_backdrop_filter_dirty_tile_expansion() {
    use strata_layout::Rect;
    use strata_render::{DisplayList, DrawCommand};
    use strata_style::effects::{FilterList, FilterOp};
    use strata_style::types::BorderRadius;

    // 1. hash_single_draw_command must distinguish PushBackdropFilter bounds and blur radii.
    let mut fl12 = FilterList::default();
    fl12.operations.push(FilterOp::Blur(12.0));
    let mut fl24 = FilterList::default();
    fl24.operations.push(FilterOp::Blur(24.0));

    let cmd_a = DrawCommand::PushBackdropFilter {
        bounds: Rect::new(320.0, 200.0, 128.0, 128.0),
        filter: fl12.clone(),
        radius: BorderRadius::all(8.0),
    };
    let cmd_b = DrawCommand::PushBackdropFilter {
        bounds: Rect::new(320.0, 200.0, 128.0, 128.0),
        filter: fl24,
        radius: BorderRadius::all(8.0),
    };
    let cmd_c = DrawCommand::PushBackdropFilter {
        bounds: Rect::new(340.0, 200.0, 128.0, 128.0),
        filter: fl12.clone(),
        radius: BorderRadius::all(8.0),
    };
    let ha = super::gtk_gpu_x11::hash_single_draw_command(&cmd_a, 0);
    let hb = super::gtk_gpu_x11::hash_single_draw_command(&cmd_b, 0);
    let hc = super::gtk_gpu_x11::hash_single_draw_command(&cmd_c, 0);
    assert_ne!(ha, hb, "PushBackdropFilter hash must reflect blur radius changes");
    assert_ne!(ha, hc, "PushBackdropFilter hash must reflect bounds changes");

    // 2. expand_dirty_tiles_for_backdrop_filters:
    // Viewport 640x480 => 10x8 grid of 64x64 tiles. Backdrop panel at (320, 200, 128, 128)
    // with blur=12 (3*r = 36px halo -> [284..484] x [164..364]).
    let mut dl = DisplayList::new();
    dl.push(cmd_a);
    dl.push(DrawCommand::PopBackdropFilter);
    let cols = 10usize;
    let rows = 8usize;
    let total = cols * rows;

    // Case A: Dirtied tile at (0, 0) far from blurred panel -> MUST stay 1 dirty tile!
    let mut bits = vec![0u64; (total + 63) / 64];
    bits[0] |= 1u64 << 0;
    let mut rects = vec![(0u32, 0u32, 64u32, 64u32)];
    let count = super::gtk_gpu_x11::expand_dirty_tiles_for_backdrop_filters(
        &dl, false, 640, 480, cols, rows, &mut bits, &mut rects, 1,
    );
    assert_eq!(
        count, 1,
        "R6: off-panel hover tile must NOT expand across unrelated backdrop-filter panel"
    );

    // Case B: Dirtied tile overlapping the blurred panel (col=5, row=3 -> [320..384] x [192..256])
    // -> MUST expand by 3*blur_radius around the panel without dirtying the entire viewport!
    let mut bits2 = vec![0u64; (total + 63) / 64];
    let tile_idx = 3 * cols + 5;
    bits2[tile_idx / 64] |= 1u64 << (tile_idx % 64);
    let mut rects2 = vec![(320u32, 192u32, 64u32, 64u32)];
    let count2 = super::gtk_gpu_x11::expand_dirty_tiles_for_backdrop_filters(
        &dl, false, 640, 480, cols, rows, &mut bits2, &mut rects2, 1,
    );
    assert!(
        count2 > 1 && count2 < total,
        "R6: dirty tile inside backdrop-filter must expand to panel+halo ({count2}) without dirtying all {total} tiles"
    );
    // Verify far corner tile (0, 0) stays clean.
    assert_eq!(bits2[0] & 1, 0, "unrelated corner tile must remain clean");
}
