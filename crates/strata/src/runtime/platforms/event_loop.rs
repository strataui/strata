use super::super::*;
use super::secondary::{drain_pending_secondary_native_windows, NativeWindowRunner};
use super::{
    dispatch_native_platform_event, resolved_cursor_at, NativeFramePresenter, NativeFrameSchedule,
};

/// Runs an interactive native window event loop against any NativeSurfaceWindow implementation,
/// pacing frames, evaluating reactive updates, and blitting pixel buffers.
pub fn run_native_surface_window_loop<W, F, E>(
    window: W,
    root_fn: Option<F>,
    runtime: AppRuntime,
    compositor: SwapchainCompositor,
    presenter: SoftwareSurfacePresenter,
    event_handler: E,
    hooks: Option<&mut AppLifecycleHooks>,
) -> Result<(), String>
where
    W: strata_platform::NativeSurfaceWindow,
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool,
{
    run_native_surface_window_loop_with_frame(
        window,
        root_fn,
        runtime,
        compositor,
        NativeFramePresenter::software(presenter),
        strata_platform::PresentMode::Fifo,
        event_handler,
        None,
        hooks,
    )
}

/// Runs an interactive native window event loop with hardware `wgpu::Surface` presentation,
/// periodic `on_frame` callbacks (`FrameOutcome::Dirty | RepaintCanvas3D | Unchanged`),
/// adaptive wakeup pacing (`PresentMode::Mailbox` / `Immediate` / `Fifo`), async dialog polling,
/// and secondary multi-window pumping until the last open window closes.
#[allow(clippy::too_many_arguments)]
pub fn run_native_surface_window_loop_with_frame<W, F, E>(
    window: W,
    mut root_fn: Option<F>,
    mut runtime: AppRuntime,
    mut compositor: SwapchainCompositor,
    mut presenter: NativeFramePresenter,
    present_mode: strata_platform::PresentMode,
    mut event_handler: E,
    mut frame_schedule: Option<NativeFrameSchedule>,
    mut hooks: Option<&mut AppLifecycleHooks>,
) -> Result<(), String>
where
    W: strata_platform::NativeSurfaceWindow,
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool,
{
    let mut primary_window = Some(window);

    // Initial frame presentation
    if let Some(ref mut win) = primary_window {
        presenter.present_frame(win, &mut runtime, &mut compositor, true);
    }

    if let Some(ref mut h) = hooks {
        if let Some(ref mut on_start) = h.on_start {
            on_start(&mut runtime);
        }
        if let Some(ref mut on_frame) = h.on_frame {
            let info = AppFrameInfo {
                frame_index: runtime.frame_count,
                viewport_width: runtime.viewport_width,
                viewport_height: runtime.viewport_height,
                dpr: runtime.dpr,
                command_count: runtime.display_list.commands.len(),
                dt: std::time::Duration::ZERO,
            };
            on_frame(info, &mut runtime);
        }
    }

    let (pw, ph) = presenter.dimensions();
    println!(
        "[OK] Strata Native Window active ({}): {}x{} logical pixels, {} commands presented.",
        if presenter.is_gpu() {
            "wgpu hardware swapchain"
        } else {
            "software surface"
        },
        pw,
        ph,
        runtime.display_list.commands.len()
    );

    let max_headless_frames = if std::env::var("STRATA_HEADLESS").is_ok() {
        Some(
            std::env::var("STRATA_HEADLESS_EXIT_AFTER_FRAMES")
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(1),
        )
    } else {
        None
    };
    let mut frames_presented: u64 = 1;

    #[cfg(feature = "hot-reload")]
    let mut hmr_ctrl = HmrRuntimeController::from_env(|| {});

    let uncapped_present = matches!(
        present_mode,
        strata_platform::PresentMode::Immediate | strata_platform::PresentMode::Mailbox
    );
    let mut last_frame_hook_at = std::time::Instant::now();
    let initial_interval = frame_schedule
        .as_ref()
        .and_then(|s| s.interval)
        .unwrap_or_else(launch::primary_refresh_interval);
    let mut next_frame_hook_at = last_frame_hook_at + initial_interval;

    let mut secondary_windows: Vec<Box<dyn NativeWindowRunner>> = Vec::new();
    let mut last_applied_cursor = runtime.current_cursor;

    loop {
        if let Some(max_f) = max_headless_frames {
            if frames_presented >= max_f {
                break;
            }
        }

        drain_pending_secondary_native_windows(&mut secondary_windows);
        if primary_window.is_none() && secondary_windows.is_empty() {
            break;
        }

        let _ = strata_platform::dialog::poll_pending_dialog_callbacks();

        let mut broadcast_signal_dirty = false;
        let mut next_wakeup: Option<std::time::Duration> = None;
        let mut consider_wakeup = |d: Option<std::time::Duration>| {
            if let Some(dur) = d {
                next_wakeup = Some(match next_wakeup {
                    Some(cur) => cur.min(dur),
                    None => dur,
                });
            }
        };

        let mut primary_should_close = false;
        if let Some(ref mut win) = primary_window {
            let mut needs_rebuild = false;
            let mut needs_redraw = false;
            let mut needs_3d_repaint = false;
            let mut cursor_left_this_tick = false;

            if let Some(wid) = win.window_id() {
                if strata_platform::native_controls::is_native_window_close_requested(wid) {
                    primary_should_close = true;
                }
                if strata_platform::native_controls::take_native_window_dirty(wid) {
                    needs_redraw = true;
                }
            }

            #[cfg(feature = "hot-reload")]
            if let Some(ref mut hmr) = hmr_ctrl {
                if let Some(outcome) = hmr.poll_and_apply(&mut runtime) {
                    if outcome.ok {
                        needs_redraw = true;
                    }
                }
                if hmr.shutdown_requested() {
                    primary_should_close = true;
                }
                if hmr.take_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                }
            }

            let events = if primary_should_close {
                Vec::new()
            } else {
                win.poll_events()
            };

            let loop_events_res = dispatch_primary_window_events(
                events,
                win,
                &mut runtime,
                &mut compositor,
                &mut presenter,
                &mut event_handler,
                &mut hooks,
                &mut needs_rebuild,
                &mut needs_redraw,
                &mut cursor_left_this_tick,
            );
            if loop_events_res {
                primary_should_close = true;
            }

            if !primary_should_close {
                let now = std::time::Instant::now();
                let mut frame_hook_due_in = None;
                if let Some(ref mut sched) = frame_schedule {
                    frame_hook_due_in = Some(tick_primary_frame_hook(
                        sched,
                        now,
                        &mut last_frame_hook_at,
                        &mut next_frame_hook_at,
                        &mut runtime,
                        &mut needs_rebuild,
                        &mut needs_redraw,
                        &mut needs_3d_repaint,
                    ));
                }

                let anim_changed = runtime.poll_animations();
                let scroll_changed = runtime.poll_smooth_scroll();
                let caret_changed = runtime.poll_caret_blink();
                let tooltip_changed = runtime.poll_hover_tooltip();
                let dom_timers_fired = runtime.poll_dom_timers();
                let timers_fired = strata_js::web::tick_timers() > 0;
                let signals_dirty = strata_dom::reactive::has_dirty_signals();
                if signals_dirty {
                    broadcast_signal_dirty = true;
                }
                if timers_fired || dom_timers_fired || signals_dirty {
                    needs_rebuild = true;
                    needs_redraw = true;
                }
                if !needs_rebuild
                    && strata_dom::has_pending_focus_commands()
                    && runtime.flush_pending_focus_commands()
                {
                    needs_redraw = true;
                }
                if anim_changed || scroll_changed || caret_changed || tooltip_changed {
                    needs_redraw = true;
                }
                let needs_2d_canvas_repaint = runtime.poll_canvas2d_dirty();
                if runtime.poll_retained_3d_dirty() {
                    needs_3d_repaint = true;
                }

                if needs_rebuild {
                    if runtime.sync_dynamic_text() {
                        if secondary_windows.is_empty() {
                            let _ = strata_dom::reactive::take_dirty_signals();
                        }
                        runtime.mark_paint_dirty();
                        presenter.present_frame(win, &mut runtime, &mut compositor, false);
                    } else {
                        #[cfg(feature = "hot-reload")]
                        let hot_view = hmr_ctrl.as_ref().and_then(|h| h.render_active_view());
                        #[cfg(not(feature = "hot-reload"))]
                        let hot_view: Option<View> = None;

                        if secondary_windows.is_empty() {
                            let _ = strata_dom::reactive::take_dirty_signals();
                        }
                        if let Some(view) = hot_view {
                            runtime.update_view(view);
                            presenter.present_frame(win, &mut runtime, &mut compositor, true);
                        } else if let Some(ref mut f) = root_fn {
                            runtime.update_root(f);
                            presenter.present_frame(win, &mut runtime, &mut compositor, true);
                        } else {
                            runtime.mark_paint_dirty();
                            presenter.present_frame(win, &mut runtime, &mut compositor, true);
                        }
                    }
                    if !cursor_left_this_tick
                        || strata_dom::hooks::current_cursor()
                            != strata_dom::hooks::CursorIcon::Default
                        || runtime.pointer_capture_target.is_some()
                    {
                        runtime.current_cursor = resolved_cursor_at(
                            &runtime,
                            runtime.last_mouse_pos.0,
                            runtime.last_mouse_pos.1,
                        );
                    }
                } else if needs_redraw || win.is_redraw_requested() {
                    let has_draw_hook = hooks.as_ref().is_some_and(|h| h.on_draw.is_some());
                    if needs_redraw || has_draw_hook {
                        runtime.mark_paint_dirty();
                    }
                    if let Some(ref mut h) = hooks {
                        if let Some(ref mut on_draw) = h.on_draw {
                            on_draw(&mut runtime.display_list);
                        }
                    }
                    presenter.present_frame(win, &mut runtime, &mut compositor, false);
                    if let Some(ref mut h) = hooks {
                        if let Some(ref mut on_frame) = h.on_frame {
                            let info = AppFrameInfo {
                                frame_index: runtime.frame_count,
                                viewport_width: runtime.viewport_width,
                                viewport_height: runtime.viewport_height,
                                dpr: runtime.dpr,
                                command_count: runtime.display_list.commands.len(),
                                dt: std::time::Duration::ZERO,
                            };
                            on_frame(info, &mut runtime);
                        }
                    }
                } else if needs_2d_canvas_repaint || needs_3d_repaint {
                    presenter.present_frame(win, &mut runtime, &mut compositor, false);
                }

                if runtime.current_cursor != last_applied_cursor {
                    win.set_cursor(runtime.current_cursor);
                    last_applied_cursor = runtime.current_cursor;
                }

                consider_wakeup(launch::compute_next_wakeup(
                    &runtime,
                    frame_hook_due_in,
                    uncapped_present,
                ));
            }
        }

        if primary_should_close {
            primary_window = None;
        }

        // Pump secondary windows spawned via `open_window`.
        drain_pending_secondary_native_windows(&mut secondary_windows);
        let mut idx = 0usize;
        while idx < secondary_windows.len() {
            let (alive, sec_dirty, sec_due) = secondary_windows[idx].tick(broadcast_signal_dirty);
            if sec_dirty {
                broadcast_signal_dirty = true;
            }
            if alive {
                consider_wakeup(sec_due);
                idx += 1;
            } else {
                let mut closed = secondary_windows.remove(idx);
                closed.on_close();
            }
        }
        if !secondary_windows.is_empty() && broadcast_signal_dirty {
            let _ = strata_dom::reactive::take_dirty_signals();
        }

        if primary_window.is_none() && secondary_windows.is_empty() {
            break;
        }

        frames_presented += 1;
        if max_headless_frames.is_none() {
            match next_wakeup {
                Some(d) if d.is_zero() => {
                    // Active animation / uncapped PresentMode::Immediate or Mailbox: yield without
                    // imposing an artificial 16 ms sleep cap.
                    std::thread::yield_now();
                }
                Some(d) => {
                    // Cap single sleep quantum at 16 ms so OS input events remain responsive.
                    std::thread::sleep(d.min(std::time::Duration::from_millis(16)));
                }
                None => {
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
            }
        }
    }

    if let Some(ref mut h) = hooks {
        if let Some(ref mut on_exit) = h.on_exit {
            on_exit(&mut runtime);
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn dispatch_primary_window_events<W, E>(
    events: Vec<strata_platform::PlatformEvent>,
    win: &mut W,
    runtime: &mut AppRuntime,
    compositor: &mut SwapchainCompositor,
    presenter: &mut NativeFramePresenter,
    event_handler: &mut E,
    hooks: &mut Option<&mut AppLifecycleHooks>,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
    cursor_left_this_tick: &mut bool,
) -> bool
where
    W: strata_platform::NativeSurfaceWindow,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool,
{
    for event in events {
        if let Some(ref mut h) = hooks {
            if let Some(ref mut on_ev) = h.on_event {
                let mut control = strata_platform::EventLoopControl::Poll;
                on_ev(&event, &mut control, runtime);
                if control == strata_platform::EventLoopControl::Exit {
                    return true;
                }
            }
        }

        if let strata_platform::PlatformEvent::WindowResized { width, height } = event {
            presenter.resize(width, height, win.scale_factor());
        }

        if let strata_platform::PlatformEvent::DoubleClick { button, x, y } = event {
            if button == strata_platform::MouseButton::Left {
                let region = AppRuntime::hit_test_property(
                    &runtime.root_blueprint,
                    &runtime.layout_root,
                    x,
                    y,
                    "data-app-region",
                );
                let is_drag = region.as_deref() == Some("drag")
                    || runtime.csd_controller.hit_test(
                        runtime.viewport_width,
                        runtime.viewport_height,
                        x,
                        y,
                    ) == strata_platform::CsdHitZone::Titlebar;
                if is_drag {
                    runtime.cancel_pending_click();
                    let is_max = win.toggle_maximize();
                    win.push_event(strata_platform::PlatformEvent::WindowMaximized(is_max));
                    *needs_rebuild = true;
                }
            }
        }

        match event {
            strata_platform::PlatformEvent::CursorLeft => *cursor_left_this_tick = true,
            strata_platform::PlatformEvent::MouseMove { .. }
            | strata_platform::PlatformEvent::MouseDown { .. }
            | strata_platform::PlatformEvent::MouseUp { .. } => *cursor_left_this_tick = false,
            _ => {}
        }

        if let strata_platform::PlatformEvent::MouseMove { x, y } = event {
            if runtime.poll_window_drag(x, y) {
                win.begin_window_drag(x, y);
            }
        }

        let (reb, red, exit) = dispatch_native_platform_event(
            &event,
            runtime,
            compositor,
            presenter.software_mut(),
            event_handler,
        );
        if reb {
            *needs_rebuild = true;
        }
        if red {
            *needs_redraw = true;
        }
        if exit {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn tick_primary_frame_hook(
    sched: &mut NativeFrameSchedule,
    now: std::time::Instant,
    last_frame_hook_at: &mut std::time::Instant,
    next_frame_hook_at: &mut std::time::Instant,
    runtime: &mut AppRuntime,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
    needs_3d_repaint: &mut bool,
) -> std::time::Duration {
    let interval = sched
        .interval
        .unwrap_or_else(launch::primary_refresh_interval);
    if now >= *next_frame_hook_at {
        let dt = now.saturating_duration_since(*last_frame_hook_at);
        *last_frame_hook_at = now;
        let info = AppFrameInfo {
            frame_index: runtime.frame_count,
            viewport_width: runtime.viewport_width,
            viewport_height: runtime.viewport_height,
            dpr: runtime.dpr,
            command_count: runtime.display_list.commands.len(),
            dt,
        };
        match (sched.on_frame)(info, runtime) {
            FrameOutcome::Dirty => {
                *needs_rebuild = true;
                *needs_redraw = true;
            }
            FrameOutcome::RepaintCanvas3D => {
                runtime.mark_viewport_3d_dirty();
                *needs_3d_repaint = true;
            }
            FrameOutcome::RepaintCanvas2D => {
                runtime.mark_canvas2d_dirty();
            }
            FrameOutcome::RepaintCanvases => {
                runtime.mark_canvas2d_dirty();
                runtime.mark_viewport_3d_dirty();
                *needs_3d_repaint = true;
            }
            FrameOutcome::Unchanged => {}
        }
        *next_frame_hook_at = now + interval;
    }
    next_frame_hook_at.saturating_duration_since(now)
}
