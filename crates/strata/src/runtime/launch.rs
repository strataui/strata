//! Window launching, headless execution, and Linux GTK platform lifecycle hooks.

use super::*;

/// Standard public entry point launching an interactive Strata desktop window.
/// Automatically detects operating system display server, opens native window,
/// and runs the event pump until the window is closed.
pub fn launch<F>(root: F)
where
    F: FnMut() -> View + 'static,
{
    let config = WindowConfig::default();
    if let Err(e) = launch_with_config(root, config) {
        eprintln!("[Strata] Fatal runtime launch error: {}", e);
    }
}

/// Standard public entry point launching with custom window configuration.
pub fn launch_with_config<F>(root: F, config: WindowConfig) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
{
    launch_with_events(root, config, |_, _| false)
}

/// Launches a Strata window with custom window configuration and low-level platform event hook.
pub fn launch_with_events<F, E>(
    root: F,
    config: WindowConfig,
    event_handler: E,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    launch_auto(root, config, event_handler)
}

/// Auto-detects the host platform display server and launches an interactive desktop window.
pub fn launch_auto<F, E>(root_fn: F, config: WindowConfig, event_handler: E) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    // 1. Explicit or detected headless execution
    if std::env::var("STRATA_HEADLESS").is_ok() {
        return launch_headless_pump(root_fn, config, event_handler);
    }

    let root_rc = std::rc::Rc::new(std::cell::RefCell::new(root_fn));
    let event_rc = std::rc::Rc::new(std::cell::RefCell::new(event_handler));

    #[cfg(target_os = "linux")]
    {
        let backend = std::env::var("STRATA_BACKEND")
            .unwrap_or_default()
            .to_lowercase();
        if backend == "x11" {
            let r = root_rc.clone();
            let ev = event_rc.clone();
            return launch_x11_with_events(
                move || (r.borrow_mut())(),
                config,
                move |event, rt| (ev.borrow_mut())(event, rt),
            );
        } else if backend == "wayland" {
            let r = root_rc.clone();
            let ev = event_rc.clone();
            return launch_wayland_with_events(
                move || (r.borrow_mut())(),
                config,
                move |event, rt| (ev.borrow_mut())(event, rt),
            );
        } else if backend == "gtk" {
            let r = root_rc.clone();
            let ev = event_rc.clone();
            return launch_gtk_with_events(
                move || (r.borrow_mut())(),
                config,
                move |event, rt| (ev.borrow_mut())(event, rt),
            );
        }

        // Automatic Linux detection:
        // If DISPLAY or WAYLAND_DISPLAY is present, attempt GTK first for Cairo/Pango typography.
        if std::env::var("DISPLAY").is_ok() || std::env::var("WAYLAND_DISPLAY").is_ok() {
            let r = root_rc.clone();
            let ev = event_rc.clone();
            let gtk_res = launch_gtk_with_events(
                move || (r.borrow_mut())(),
                config.clone(),
                move |event, rt| (ev.borrow_mut())(event, rt),
            );
            match gtk_res {
                Ok(()) => return Ok(()),
                Err(e) => {
                    eprintln!("[Strata] GTK display launch failed: {}. Falling back to native display servers...", e);
                }
            }

            if std::env::var("WAYLAND_DISPLAY").is_ok() {
                let r = root_rc.clone();
                let ev = event_rc.clone();
                if let Ok(()) = launch_wayland_with_events(
                    move || (r.borrow_mut())(),
                    config.clone(),
                    move |event, rt| (ev.borrow_mut())(event, rt),
                ) {
                    return Ok(());
                }
            }

            if std::env::var("DISPLAY").is_ok() {
                let r = root_rc.clone();
                let ev = event_rc.clone();
                if let Ok(()) = launch_x11_with_events(
                    move || (r.borrow_mut())(),
                    config.clone(),
                    move |event, rt| (ev.borrow_mut())(event, rt),
                ) {
                    return Ok(());
                }
            }
        }

        // Fallback to headless pump if no display servers are connected
        let r = root_rc.clone();
        let ev = event_rc.clone();
        launch_headless_pump(
            move || (r.borrow_mut())(),
            config,
            move |event, rt| (ev.borrow_mut())(event, rt),
        )
    }

    #[cfg(windows)]
    {
        let r = root_rc.clone();
        let ev = event_rc.clone();
        launch_win32_with_events(
            move || (r.borrow_mut())(),
            config,
            move |event, rt| (ev.borrow_mut())(event, rt),
        )
    }

    #[cfg(target_os = "macos")]
    {
        let r = root_rc.clone();
        let ev = event_rc.clone();
        launch_macos_with_events(
            move || (r.borrow_mut())(),
            config,
            move |event, rt| (ev.borrow_mut())(event, rt),
        )
    }

    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let r = root_rc.clone();
        let ev = event_rc.clone();
        launch_headless_pump(
            move || (r.borrow_mut())(),
            config,
            move |event, rt| (ev.borrow_mut())(event, rt),
        )
    }
}

/// Launches a Strata application with an event hook and a periodic `on_frame` callback.
///
/// Across Linux (GTK / X11 / Wayland), Windows (Win32), macOS (AppKit), and headless targets,
/// `on_frame` is driven by the unified window scheduler at `interval` (or primary display refresh
/// when `None`). Returning [`FrameOutcome::Dirty`] re-invokes `root_fn` and repaints; returning
/// [`FrameOutcome::RepaintCanvas3D`] repaints retained `Canvas3D` viewports without rebuilding
/// the DOM; returning [`FrameOutcome::Unchanged`] skips rebuild and paint.
pub fn launch_with_frame<F, E, H>(
    root_fn: F,
    config: WindowConfig,
    event_handler: E,
    interval: Option<std::time::Duration>,
    on_frame: H,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
    H: FnMut(AppFrameInfo, &mut AppRuntime) -> FrameOutcome + 'static,
{
    if std::env::var("STRATA_HEADLESS").is_ok() {
        return launch_headless_with_frame(root_fn, config, event_handler, interval, on_frame);
    }

    #[cfg(target_os = "linux")]
    {
        let root_rc = std::rc::Rc::new(std::cell::RefCell::new(root_fn));
        let event_rc = std::rc::Rc::new(std::cell::RefCell::new(event_handler));
        let frame_rc = std::rc::Rc::new(std::cell::RefCell::new(on_frame));

        let backend = std::env::var("STRATA_BACKEND")
            .unwrap_or_default()
            .to_lowercase();
        if backend == "x11" {
            let (r, ev, fr) = (root_rc.clone(), event_rc.clone(), frame_rc.clone());
            return launch_x11_with_frame(
                move || (r.borrow_mut())(),
                config,
                move |e, rt| (ev.borrow_mut())(e, rt),
                interval,
                move |info, rt| (fr.borrow_mut())(info, rt),
            );
        } else if backend == "wayland" {
            let (r, ev, fr) = (root_rc.clone(), event_rc.clone(), frame_rc.clone());
            return launch_wayland_with_frame(
                move || (r.borrow_mut())(),
                config,
                move |e, rt| (ev.borrow_mut())(e, rt),
                interval,
                move |info, rt| (fr.borrow_mut())(info, rt),
            );
        } else if backend == "gtk" {
            let (r, ev, fr) = (root_rc.clone(), event_rc.clone(), frame_rc.clone());
            return launch_gtk_with_frame(
                move || (r.borrow_mut())(),
                config,
                move |e, rt| (ev.borrow_mut())(e, rt),
                interval,
                move |info, rt| (fr.borrow_mut())(info, rt),
            );
        }

        if std::env::var("DISPLAY").is_ok() || std::env::var("WAYLAND_DISPLAY").is_ok() {
            let (r, ev, fr) = (root_rc.clone(), event_rc.clone(), frame_rc.clone());
            match launch_gtk_with_frame(
                move || (r.borrow_mut())(),
                config.clone(),
                move |e, rt| (ev.borrow_mut())(e, rt),
                interval,
                move |info, rt| (fr.borrow_mut())(info, rt),
            ) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    eprintln!(
                        "[Strata] GTK display launch failed: {}. Falling back to native display servers...",
                        e
                    );
                }
            }

            if std::env::var("WAYLAND_DISPLAY").is_ok() {
                let (r, ev, fr) = (root_rc.clone(), event_rc.clone(), frame_rc.clone());
                if let Ok(()) = launch_wayland_with_frame(
                    move || (r.borrow_mut())(),
                    config.clone(),
                    move |e, rt| (ev.borrow_mut())(e, rt),
                    interval,
                    move |info, rt| (fr.borrow_mut())(info, rt),
                ) {
                    return Ok(());
                }
            }

            if std::env::var("DISPLAY").is_ok() {
                let (r, ev, fr) = (root_rc.clone(), event_rc.clone(), frame_rc.clone());
                if let Ok(()) = launch_x11_with_frame(
                    move || (r.borrow_mut())(),
                    config.clone(),
                    move |e, rt| (ev.borrow_mut())(e, rt),
                    interval,
                    move |info, rt| (fr.borrow_mut())(info, rt),
                ) {
                    return Ok(());
                }
            }
        }

        let (r, ev, fr) = (root_rc, event_rc, frame_rc);
        launch_headless_with_frame(
            move || (r.borrow_mut())(),
            config,
            move |e, rt| (ev.borrow_mut())(e, rt),
            interval,
            move |info, rt| (fr.borrow_mut())(info, rt),
        )
    }

    #[cfg(windows)]
    {
        launch_win32_with_frame(root_fn, config, event_handler, interval, on_frame)
    }

    #[cfg(target_os = "macos")]
    {
        launch_macos_with_frame(root_fn, config, event_handler, interval, on_frame)
    }

    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        launch_headless_with_frame(root_fn, config, event_handler, interval, on_frame)
    }
}

#[inline]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn primary_refresh_interval() -> std::time::Duration {
    #[cfg(target_os = "linux")]
    {
        strata_platform::gtk_primary_refresh_interval()
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::time::Duration::from_millis(16)
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn compute_next_wakeup(
    rt: &AppRuntime,
    frame_hook_due_in: Option<std::time::Duration>,
    uncapped_present: bool,
) -> Option<std::time::Duration> {
    let mut best = strata_js::web::time_until_next_timer();
    let mut consider = |d: std::time::Duration| {
        best = Some(match best {
            Some(cur) => cur.min(d),
            None => d,
        });
    };
    let uncapped = uncapped_present || rt.has_uncapped_canvas3d();
    let refresh_interval = primary_refresh_interval();
    if let Some(d) = frame_hook_due_in {
        consider(d);
    }
    let armed_on_vsync = frame_hook_due_in.is_some_and(|d| d <= refresh_interval);
    if !armed_on_vsync
        && (rt.poll_retained_3d_dirty()
            || rt.poll_canvas2d_dirty()
            || rt.has_pending_deferred_commit())
    {
        consider(std::time::Duration::ZERO);
    }
    if let Some(d) = rt.next_hover_tooltip_due_in() {
        consider(d);
    }
    if let Some(d) = rt.next_dom_timer_due_in() {
        consider(d);
    }
    if (strata_dom::reactive::has_dirty_signals() || strata_dom::has_pending_focus_commands())
        && !(rt.has_pending_deferred_commit() && armed_on_vsync)
    {
        consider(std::time::Duration::ZERO);
    }
    if rt.has_pending_scroll_frame() && !armed_on_vsync {
        // When an on_frame callback is already armed within one refresh period, ride that exact
        // VSync tick instead of waking off-phase; when idle (or on a slow timer), wake on the next
        // GLib idle pass so burst HID scroll packets coalesce and paint Frame 1 immediately.
        consider(std::time::Duration::ZERO);
    }
    #[cfg(feature = "mcp")]
    let mcp_cursor_active = rt.mcp_cursor.is_some();
    #[cfg(not(feature = "mcp"))]
    let mcp_cursor_active = false;
    if rt.has_active_animations()
        || rt.active_smooth_scroll.is_some()
        || rt.pending_direct_scroll.is_some()
        || rt.scrollbar_drag.is_some()
        || rt.pending_window_drag.is_some()
        || rt.drag_selection_active
        || mcp_cursor_active
    {
        let anim_interval = if uncapped {
            std::time::Duration::ZERO
        } else {
            refresh_interval
        };
        consider(anim_interval);
    } else if rt.active_focus.is_some() {
        consider(std::time::Duration::from_millis(250));
    }
    best
}

/// Runs a deterministic headless event pump for testing, CI automation, and non-display environments.
pub fn launch_headless_pump<F, E>(
    mut root_fn: F,
    config: WindowConfig,
    mut event_handler: E,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    println!(
        "[+] Launching Strata Headless Engine: \"{}\"...",
        config.title
    );
    let mut window = strata_platform::MockPlatformWindow::new(config.clone());
    let width = config.width as f32;
    let height = config.height as f32;
    let mut runtime = AppRuntime::from_root(&mut root_fn, width, height, 1.0);
    runtime.apply_window_config(&config);
    let mut presenter =
        SoftwareSurfacePresenter::new(config.width, config.height, SwapchainFormat::Bgra8Unorm);
    let mut compositor = SwapchainCompositor::new(config.width, config.height, 1.0);

    #[cfg(feature = "hot-reload")]
    let mut hmr_ctrl = HmrRuntimeController::from_env(|| {});

    let max_frames = std::env::var("STRATA_HEADLESS_EXIT_AFTER_FRAMES")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1);

    let mut frames_rendered = 0u64;

    while frames_rendered < max_frames {
        #[cfg(feature = "hot-reload")]
        if let Some(ref mut hmr) = hmr_ctrl {
            let _ = hmr.poll_and_apply(&mut runtime);
            if hmr.shutdown_requested() {
                break;
            }
        }

        let _ = runtime.render_frame(&mut compositor, &mut presenter, frames_rendered == 0);
        let _ =
            window.present_surface(&presenter.backing_buffer, presenter.width, presenter.height);
        frames_rendered += 1;

        let events = window.poll_events();
        let mut should_exit = false;
        for ev in events {
            let (reb, _, exit) = platforms::dispatch_native_platform_event(
                &ev,
                &mut runtime,
                &mut compositor,
                &mut presenter,
                &mut event_handler,
            );
            if reb {
                #[cfg(feature = "hot-reload")]
                let hot_view = hmr_ctrl.as_ref().and_then(|h| h.render_active_view());
                #[cfg(not(feature = "hot-reload"))]
                let hot_view: Option<View> = None;
                match hot_view {
                    Some(v) => runtime.update_view(v),
                    None => runtime.update_root(&mut root_fn),
                }
            }
            if exit {
                should_exit = true;
                break;
            }
        }
        if should_exit {
            break;
        }
    }

    println!(
        "[OK] Strata Headless execution complete: {} physical frames presented.",
        frames_rendered
    );
    Ok(())
}

/// Runs a deterministic headless event pump driving `on_frame` (`FrameOutcome::Dirty`,
/// `RepaintCanvas3D`, `Unchanged`) for CI and non-display environments.
pub fn launch_headless_with_frame<F, E, H>(
    mut root_fn: F,
    config: WindowConfig,
    mut event_handler: E,
    interval: Option<std::time::Duration>,
    mut on_frame: H,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
    H: FnMut(AppFrameInfo, &mut AppRuntime) -> FrameOutcome + 'static,
{
    let mut window = strata_platform::MockPlatformWindow::new(config.clone());
    let width = config.width as f32;
    let height = config.height as f32;
    let mut runtime = AppRuntime::from_root(&mut root_fn, width, height, 1.0);
    runtime.apply_window_config(&config);
    let mut presenter =
        SoftwareSurfacePresenter::new(config.width, config.height, SwapchainFormat::Bgra8Unorm);
    let mut compositor = SwapchainCompositor::new(config.width, config.height, 1.0);

    let max_frames = std::env::var("STRATA_HEADLESS_EXIT_AFTER_FRAMES")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1);
    let dt = interval.unwrap_or_else(primary_refresh_interval);

    let mut frames_rendered = 0u64;
    while frames_rendered < max_frames {
        let info = AppFrameInfo {
            frame_index: runtime.frame_count,
            viewport_width: runtime.viewport_width,
            viewport_height: runtime.viewport_height,
            dpr: runtime.dpr,
            command_count: runtime.display_list.commands.len(),
            dt,
        };
        let mut force_rebuild = false;
        let mut repaint_3d = false;
        match on_frame(info, &mut runtime) {
            FrameOutcome::Dirty => force_rebuild = true,
            FrameOutcome::RepaintCanvas3D => {
                runtime.mark_viewport_3d_dirty();
                repaint_3d = true;
            }
            FrameOutcome::RepaintCanvas2D => {
                runtime.mark_canvas2d_dirty();
            }
            FrameOutcome::RepaintCanvases => {
                runtime.mark_canvas2d_dirty();
                runtime.mark_viewport_3d_dirty();
                repaint_3d = true;
            }
            FrameOutcome::Unchanged => {}
        }
        if force_rebuild || strata_dom::reactive::has_dirty_signals() {
            let _ = strata_dom::reactive::take_dirty_signals();
            runtime.update_root(&mut root_fn);
        } else if strata_dom::has_pending_focus_commands() {
            let _ = runtime.flush_pending_focus_commands();
        }
        let _ = runtime.render_frame(
            &mut compositor,
            &mut presenter,
            frames_rendered == 0 || force_rebuild || repaint_3d,
        );
        let _ =
            window.present_surface(&presenter.backing_buffer, presenter.width, presenter.height);
        frames_rendered += 1;

        let events = window.poll_events();
        let mut should_exit = false;
        for ev in events {
            let (reb, _, exit) = platforms::dispatch_native_platform_event(
                &ev,
                &mut runtime,
                &mut compositor,
                &mut presenter,
                &mut event_handler,
            );
            if reb {
                runtime.update_root(&mut root_fn);
            }
            if exit {
                should_exit = true;
                break;
            }
        }
        if should_exit {
            break;
        }
    }

    Ok(())
}

/// Headless runner returning the initialized `AppRuntime` for testing and layout inspection.
pub fn launch_headless<F>(root: F, width: f32, height: f32) -> AppRuntime
where
    F: FnOnce() -> View + 'static,
{
    AppRuntime::from_root(root, width, height, 1.0)
}

/// Launches a live interactive Strata window with surface presentation and frame pacing.
pub fn launch_window<F>(
    root: F,
    config: WindowConfig,
) -> (AppRuntime, LivePlatformWindow, SoftwareSurfacePresenter)
where
    F: FnOnce() -> View + 'static,
{
    println!(
        "[+] Launching Strata Live Native Window: \"{}\"...",
        config.title
    );
    let width = config.width as f32;
    let height = config.height as f32;
    let mut runtime = AppRuntime::from_root(root, width, height, 1.0);
    runtime.apply_window_config(&config);

    let mut window = LivePlatformWindow::new(config.clone());
    let mut presenter =
        SoftwareSurfacePresenter::new(config.width, config.height, SwapchainFormat::Bgra8Unorm);
    let mut compositor = SwapchainCompositor::new(config.width, config.height, 1.0);

    let _ = runtime.render_frame(&mut compositor, &mut presenter, true);
    let _ = window.present_surface(&presenter.backing_buffer, presenter.width, presenter.height);

    println!(
        "[OK] Strata Live Window active: {}x{} physical pixels, {} commands presented.",
        presenter.width,
        presenter.height,
        runtime.display_list.commands.len()
    );

    (runtime, window, presenter)
}

#[cfg(target_os = "linux")]
/// Launches an interactive native GTK3/Cairo desktop window on Linux with high-fidelity system typography.
pub fn launch_gtk<F>(root_fn: F, config: WindowConfig) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
{
    launch_gtk_with_events(root_fn, config, |_, _| false)
}

/// Invokes the application's platform event hook and returns its redraw/rebuild decision.
/// This is the single dispatch seam used by the native window event pumps, so tray,
/// single-instance, and window events all flow through the same user callback.
pub fn invoke_user_event_hook<E>(
    event: &strata_platform::PlatformEvent,
    runtime: &mut AppRuntime,
    hook: &mut E,
) -> bool
where
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool,
{
    hook(event, runtime)
}

#[cfg(target_os = "linux")]
type FrameHookFn = Box<dyn FnMut(AppFrameInfo, &mut AppRuntime) -> FrameOutcome>;

#[cfg(target_os = "linux")]
/// Launches an interactive native GTK3/Cairo desktop window on Linux with a custom event hook.
pub fn launch_gtk_with_events<F, E>(
    root_fn: F,
    config: WindowConfig,
    event_handler: E,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    launch_gtk_with_frame_inner(root_fn, config, event_handler, None)
}

#[cfg(target_os = "linux")]
/// Launches an interactive native GTK3/Cairo desktop window on Linux with a custom
/// event hook and a periodic `on_frame` callback.
pub fn launch_gtk_with_frame<F, E, H>(
    root_fn: F,
    config: WindowConfig,
    event_handler: E,
    interval: Option<std::time::Duration>,
    on_frame: H,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
    H: FnMut(AppFrameInfo, &mut AppRuntime) -> FrameOutcome + 'static,
{
    launch_gtk_with_frame_inner(
        root_fn,
        config,
        event_handler,
        Some((interval, Box::new(on_frame))),
    )
}

#[cfg(target_os = "linux")]
fn launch_gtk_with_frame_inner<F, E>(
    root_fn: F,
    config: WindowConfig,
    event_handler: E,
    on_frame_opt: Option<(Option<std::time::Duration>, FrameHookFn)>,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    let _single_instance_lock = if let Some(ref app_id) = config.single_instance_id {
        let args: Vec<String> = std::env::args().collect();
        match strata_platform::SingleInstanceLock::acquire(app_id, &args, |forwarded_args| {
            #[cfg(target_os = "linux")]
            {
                strata_platform::gtk_focus_window();
                strata_platform::post_platform_event(
                    strata_platform::PlatformEvent::SingleInstanceTriggered(forwarded_args),
                );
            }
        }) {
            Ok(strata_platform::SingleInstanceStatus::Primary(lock)) => Some(lock),
            Ok(strata_platform::SingleInstanceStatus::SecondaryExited) => {
                return Ok(());
            }
            Err(e) => {
                eprintln!("[Strata] SingleInstanceLock warning: {}", e);
                None
            }
        }
    } else {
        None
    };

    let handlers = build_gtk_window_handlers(root_fn, &config, event_handler, on_frame_opt, true);
    #[cfg(feature = "mcp")]
    let _ = crate::mcp_bridge::start_mcp_dev_listener(None);
    strata_platform::launch_gtk_window_with_scheduler(
        &config,
        handlers.on_draw,
        handlers.on_event,
        handlers.next_wakeup,
    )
}

/// Opens an additional native window inside the running application (multi-window).
///
/// Must be called on the UI thread while the application's main loop is running (for example
/// from an event handler, `on_frame` hook, or reactive callback). The new window owns an
/// independent [`AppRuntime`] with its own `root_fn`, event hook, and optional `on_frame`
/// scheduler, but shares the process-wide reactive `Signal` graph with every other window:
/// writing a `Signal` from any window re-renders all windows that read it.
///
/// The application stays alive until the **last** window closes. `on_close` runs exactly once
/// when this window is destroyed.
pub fn open_window<F, E, H, C>(
    config: WindowConfig,
    root_fn: F,
    event_handler: E,
    interval: Option<std::time::Duration>,
    on_frame: H,
    on_close: C,
) -> Result<strata_platform::WindowId, String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
    H: FnMut(AppFrameInfo, &mut AppRuntime) -> FrameOutcome + 'static,
    C: FnOnce() + 'static,
{
    #[cfg(target_os = "linux")]
    {
        if strata_platform::gtk_live_window_count() > 0 {
            let handlers = build_gtk_window_handlers(
                root_fn,
                &config,
                event_handler,
                Some((interval, Box::new(on_frame))),
                false,
            );
            return strata_platform::gtk_spawn_secondary_window(
                &config,
                handlers.on_draw,
                handlers.on_event,
                handlers.next_wakeup,
                on_close,
            );
        }
        let backend = std::env::var("STRATA_BACKEND")
            .unwrap_or_default()
            .to_lowercase();
        if backend == "wayland" {
            let win = strata_platform::WaylandWindow::new(config.clone())?;
            return platforms::spawn_secondary_native_window(
                win,
                root_fn,
                &config,
                event_handler,
                interval,
                Box::new(on_frame),
                on_close,
            );
        }
        let win = strata_platform::x11_window::X11Window::new_for_gpu(config.clone())?;
        platforms::spawn_secondary_native_window(
            win,
            root_fn,
            &config,
            event_handler,
            interval,
            Box::new(on_frame),
            on_close,
        )
    }

    #[cfg(windows)]
    {
        let win = strata_platform::Win32Window::new(config.clone())?;
        platforms::spawn_secondary_native_window(
            win,
            root_fn,
            &config,
            event_handler,
            interval,
            Box::new(on_frame),
            on_close,
        )
    }

    #[cfg(target_os = "macos")]
    {
        let win = strata_platform::MacOsWindow::new(config.clone())?;
        platforms::spawn_secondary_native_window(
            win,
            root_fn,
            &config,
            event_handler,
            interval,
            Box::new(on_frame),
            on_close,
        )
    }

    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = (config, root_fn, event_handler, interval, on_frame, on_close);
        Err("multi-window is not supported on this target platform".to_string())
    }
}

/// Closes a window by id. The application exits when the last window closes.
pub fn close_window(id: strata_platform::WindowId) {
    strata_platform::close_window(id);
}

/// Raises and focuses a window by id.
pub fn focus_window(id: strata_platform::WindowId) {
    strata_platform::focus_window(id);
}

/// Sets the OS title of a window by id.
pub fn set_window_title(id: strata_platform::WindowId, title: &str) {
    strata_platform::set_window_title(id, title);
}

/// Toggles fullscreen on a window and returns the new state.
pub fn toggle_window_fullscreen(id: strata_platform::WindowId) -> bool {
    strata_platform::toggle_window_fullscreen(id)
}

/// Minimizes (iconifies) a window.
pub fn minimize_window(id: strata_platform::WindowId) {
    strata_platform::minimize_window(id);
}

/// Toggles maximize/restore on a window.
pub fn toggle_maximize_window(id: strata_platform::WindowId) {
    let _ = strata_platform::toggle_maximize_window(id);
}

/// Starts an interactive OS window move from window-local pointer coordinates.
pub fn begin_window_drag(id: strata_platform::WindowId, x: f32, y: f32) {
    strata_platform::begin_window_drag(id, x, y);
}

/// Number of live native windows across Linux, Windows, and macOS.
pub fn live_window_count() -> usize {
    strata_platform::live_window_count()
}

/// The currently active (focused / last interacted) window id.
pub fn active_window_id() -> Option<strata_platform::WindowId> {
    strata_platform::active_window_id()
}

/// Forces every live window to re-render. Normally unnecessary: any window that drains dirty
/// reactive signals automatically wakes all other windows.
pub fn notify_all_windows_dirty() {
    strata_platform::notify_all_windows_dirty();
}

/// Boxed GTK window callbacks produced by [`build_gtk_window_handlers`].
#[cfg(target_os = "linux")]
struct GtkWindowHandlers {
    on_draw: Box<dyn FnMut(f32, f32, &strata_platform::cairo::Context)>,
    on_event: Box<dyn FnMut(&strata_platform::PlatformEvent) -> bool>,
    next_wakeup: Box<dyn FnMut() -> Option<std::time::Duration>>,
}

/// Builds the draw / event / wakeup callbacks (one independent [`AppRuntime`]) for a GTK window.
///
/// `is_primary` windows own the shared GPU swapchain, the MCP bridge and hot reload.
/// Secondary windows render through the Cairo path with their own runtime while sharing the
/// process-wide reactive `Signal` graph, and are woken whenever any window dirties a signal.
#[cfg(target_os = "linux")]
fn build_gtk_window_handlers<F, E>(
    root_fn: F,
    config: &WindowConfig,
    event_handler: E,
    on_frame_opt: Option<(Option<std::time::Duration>, FrameHookFn)>,
    is_primary: bool,
) -> GtkWindowHandlers
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    let config = config.clone();
    let root_fn_rc = std::rc::Rc::new(std::cell::RefCell::new(root_fn));
    let event_handler_rc = std::rc::Rc::new(std::cell::RefCell::new(event_handler));

    if is_primary {
        let _ = strata_dom::reactive::take_dirty_signals();
    }
    let mut initial_runtime = AppRuntime::from_root(
        || (root_fn_rc.borrow_mut())(),
        config.width as f32,
        config.height as f32,
        1.0,
    );
    if is_primary && strata_dom::reactive::has_dirty_signals() {
        let _ = strata_dom::reactive::take_dirty_signals();
        initial_runtime.update_root(|| (root_fn_rc.borrow_mut())());
    }
    initial_runtime.apply_window_config(&config);
    initial_runtime.set_gpu_2d_paths_enabled(is_primary && strata_platform::gtk_gpu_2d_enabled());
    let runtime = std::rc::Rc::new(std::cell::RefCell::new(initial_runtime));

    #[cfg(feature = "hot-reload")]
    let hmr_ctrl = std::rc::Rc::new(std::cell::RefCell::new(if is_primary {
        HmrRuntimeController::from_env(|| {
            strata_platform::post_platform_event(strata_platform::PlatformEvent::RedrawRequested);
        })
    } else {
        None
    }));

    let transparent_bg = config.uses_transparent_surface();
    let allow_maximize = config.resizable && !config.is_docked();

    let last_presented_dl_gen = std::rc::Rc::new(std::cell::Cell::new(0u64));
    let last_presented_dl_gen_draw = last_presented_dl_gen.clone();
    let runtime_draw = runtime.clone();
    let root_fn_draw = root_fn_rc.clone();
    #[cfg(feature = "hot-reload")]
    let hmr_draw = hmr_ctrl.clone();
    let on_draw = move |width: f32, height: f32, cr: &strata_platform::cairo::Context| {
        let mut resize_fired = false;
        {
            let mut rt = runtime_draw.borrow_mut();
            let size_changed = (rt.viewport_width - width).abs() > 0.01
                || (rt.viewport_height - height).abs() > 0.01;
            rt.viewport_width = width;
            rt.viewport_height = height;
            if size_changed {
                #[cfg(feature = "devtools")]
                if let Some(ref mut dt) = rt.devtools {
                    dt.hud.update_bounds(width, height);
                }
                {
                    let rt = &mut *rt;
                    rt.unapply_scroll_offsets();
                    let layout_start = std::time::Instant::now();
                    rt.layout_root.compute_layout(width, height);
                    rt.frame_profile.layout += layout_start.elapsed();
                    rt.layout_computations += 1;
                    AppRuntime::sync_layout_to_ir(&rt.layout_root, &mut rt.ir_graph);
                    rt.apply_viewport_clamps();
                    rt.apply_scroll_offsets();
                    rt.spatial_index
                        .rebuild(&rt.root_blueprint, &rt.layout_root);
                }
                resize_fired = rt.dispatch_resize_observers();
                rt.mark_paint_dirty();
            }
        }
        if resize_fired {
            let sig_start = std::time::Instant::now();
            let _ = strata_dom::reactive::take_dirty_signals();
            let sig_dur = sig_start.elapsed();
            let mut rt = runtime_draw.borrow_mut();
            rt.record_signal_drain_time(sig_dur);
            #[cfg(feature = "hot-reload")]
            let hot_view = hmr_draw
                .borrow()
                .as_ref()
                .and_then(|h| h.render_active_view());
            #[cfg(not(feature = "hot-reload"))]
            let hot_view: Option<View> = None;
            match hot_view {
                Some(v) => rt.update_view(v),
                None => rt.update_root(|| (root_fn_draw.borrow_mut())()),
            }
        }
        let mut rt = runtime_draw.borrow_mut();
        // Repaints with no state change (expose, focus) reuse the compiled list.
        let dl_recompiled = rt.compile_display_list_if_dirty();
        #[cfg(feature = "devtools")]
        {
            let rt_mut = &mut *rt;
            if let Some(ref dt) = rt_mut.devtools {
                if dt.hud.state.is_visible {
                    dt.render_hud_overlay(&mut rt_mut.display_list);
                }
            }
        }
        let dl_gen = rt.display_list_generation();
        let dl_changed = dl_recompiled || dl_gen != last_presented_dl_gen_draw.get();
        #[cfg(feature = "mcp")]
        let mcp_overlay_active = rt
            .mcp_cursor
            .as_ref()
            .is_some_and(|c| c.fade_opacity > 0.001);
        #[cfg(not(feature = "mcp"))]
        let mcp_overlay_active = false;
        let overlay_dirty = dl_changed || resize_fired || mcp_overlay_active;
        let overlay_damage = if overlay_dirty {
            rt.take_pending_overlay_damage_rects()
        } else {
            None
        };
        let retained_3d_changed = rt.poll_retained_3d_dirty();
        let overlay_only_reuse_3d = overlay_dirty
            && !resize_fired
            && !retained_3d_changed
            && (rt.last_repaint_was_2d_paint_only()
                || rt.last_repaint_was_portal_only()
                || (!dl_changed && mcp_overlay_active));
        rt.set_last_overlay_only_reuse_3d(overlay_only_reuse_3d);

        #[cfg(feature = "mcp")]
        let (cursor_tuple, theme_ref) = {
            let cursor_tuple = rt
                .mcp_cursor
                .as_ref()
                .map(|c| c as *const strata_platform::McpCursorState);
            let theme_ref = if cursor_tuple.is_some() {
                Some(rt.cursor_theme() as *const strata_platform::CursorTheme)
            } else {
                None
            };
            (cursor_tuple, theme_ref)
        };
        let gpu_timings = if is_primary {
            #[cfg(feature = "mcp")]
            let cursor_pair = match (cursor_tuple, theme_ref) {
                // SAFETY: Both pointers borrow disjoint fields of `rt` for the duration of the call.
                (Some(c), Some(t)) => Some(unsafe { (&*c, &*t) }),
                _ => None,
            };
            #[cfg(not(feature = "mcp"))]
            let cursor_pair: strata_platform::CursorOverlay<'_> = None;
            strata_platform::gtk_set_pending_overlay_damage(
                overlay_damage,
                overlay_only_reuse_3d,
            );
            let timings = strata_platform::try_present_display_list_gpu_timed(
                &rt.display_list,
                width,
                height,
                overlay_dirty,
                transparent_bg,
                cursor_pair,
            );
            strata_platform::gtk_set_pending_overlay_damage(None, false);
            timings
        } else {
            strata_platform::GpuPresentTimings::default()
        };

        if gpu_timings.presented {
            last_presented_dl_gen_draw.set(dl_gen);
            rt.record_raster_time(gpu_timings.raster_2d);
            rt.record_wgpu_3d_submit_time(gpu_timings.wgpu_3d_submit);
            rt.record_present_time(gpu_timings.swapchain_present);
            rt.frame_count += 1;
            rt.acknowledge_retained_3d_presented();
            let outcome = if overlay_dirty {
                "Dirty"
            } else {
                "RepaintCanvas3D"
            };
            rt.finalize_frame_telemetry(outcome);
            return;
        }

        let raster_start = std::time::Instant::now();
        // Clear or fill window background
        if transparent_bg {
            cr.set_operator(strata_platform::cairo::Operator::Source);
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
            let _ = cr.paint();
            cr.set_operator(strata_platform::cairo::Operator::Over);
        } else {
            cr.set_source_rgb(0.035, 0.035, 0.043);
            let _ = cr.paint();
        }

        strata_platform::render_display_list_to_cairo(cr, &rt.display_list);
        rt.acknowledge_retained_3d_presented();

        // Render MCP emulated cursor overlay if active and visible
        #[cfg(feature = "mcp")]
        if let Some(ref mcp_cursor) = rt.mcp_cursor {
            if mcp_cursor.fade_opacity > 0.001 {
                rt.cursor_theme().render_cairo(
                    cr,
                    mcp_cursor.cursor_icon,
                    mcp_cursor.current_x,
                    mcp_cursor.current_y,
                    mcp_cursor.fade_opacity,
                    mcp_cursor.is_down,
                );
            }
        }
        rt.record_raster_time(raster_start.elapsed());
        rt.frame_count += 1;
        let outcome = if overlay_dirty { "Dirty" } else { "Clean" };
        rt.finalize_frame_telemetry(outcome);
    };

    let frame_hook_state = std::rc::Rc::new(std::cell::RefCell::new(on_frame_opt.map(
        |(explicit_interval, cb)| {
            let now = std::time::Instant::now();
            (explicit_interval, now, None::<std::time::Instant>, cb)
        },
    )));
    let frame_hook_tick = frame_hook_state.clone();

    let runtime_event = runtime.clone();
    let root_fn_event = root_fn_rc.clone();
    let event_handler_event = event_handler_rc.clone();
    let runtime_dirty = runtime.clone();
    #[cfg(feature = "hot-reload")]
    let hmr_event = hmr_ctrl.clone();
    let on_event_inner = move |event: &strata_platform::PlatformEvent| -> (bool, bool) {
        let mut needs_rebuild = false;
        let mut needs_redraw = false;
        // Drain pending HMR commands before input dispatch so hot-swaps take effect immediately.
        #[cfg(feature = "hot-reload")]
        {
            if let Some(ref mut hmr) = *hmr_event.borrow_mut() {
                let mut rt = runtime_event.borrow_mut();
                if let Some(outcome) = hmr.poll_and_apply(&mut rt) {
                    if outcome.ok {
                        needs_redraw = true;
                    }
                }
                if hmr.shutdown_requested() {
                    strata_platform::gtk_close();
                    return (false, false);
                }
                if hmr.take_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                }
            }
        }
        // Drain pending MCP requests BEFORE starting `input_dispatch_us` timing so MCP
        // bridge/IPC overhead never pollutes frame input dispatch telemetry, while still
        // routing every synthetic MCP input event through the host application's event hook.
        #[cfg(feature = "mcp")]
        if is_primary {
            let mut rt = runtime_event.borrow_mut();
            let mcp_outcome = crate::mcp_bridge::drain_and_execute_mcp_requests_with_hook(
                &mut rt,
                |mcp_ev, rt_ref| {
                    invoke_user_event_hook(mcp_ev, rt_ref, &mut *event_handler_event.borrow_mut())
                },
            );
            if mcp_outcome.needs_rebuild {
                needs_rebuild = true;
            }
            if mcp_outcome.needs_redraw {
                needs_redraw = true;
            }
        }
        let input_start = std::time::Instant::now();
        {
            let mut rt = runtime_event.borrow_mut();
            #[cfg(feature = "devtools")]
            if let Some(ref mut dt) = rt.devtools {
                if strata_devtools::DevToolsEventInterceptor::intercept(&mut dt.hud, event) {
                    rt.record_input_dispatch_time(input_start.elapsed());
                    rt.mark_paint_dirty();
                    return (true, true);
                }
            }
            let hook_signals_before = strata_dom::reactive::has_dirty_signals();
            if invoke_user_event_hook(event, &mut rt, &mut *event_handler_event.borrow_mut())
                || (!hook_signals_before && strata_dom::reactive::has_dirty_signals())
            {
                needs_rebuild = true;
                needs_redraw = true;
            }
            if matches!(event, strata_platform::PlatformEvent::RedrawRequested)
                && strata_dom::reactive::has_dirty_signals()
            {
                // Another window (or a posted redraw) dirtied shared reactive signals.
                needs_rebuild = true;
                needs_redraw = true;
            }
            if let strata_platform::PlatformEvent::WindowResized { width, height } = event {
                let wf = (*width).max(1) as f32;
                let hf = (*height).max(1) as f32;
                let size_changed =
                    (rt.viewport_width - wf).abs() > 0.01 || (rt.viewport_height - hf).abs() > 0.01;
                rt.viewport_width = wf;
                rt.viewport_height = hf;
                if size_changed {
                    let signals_before = strata_dom::reactive::has_dirty_signals();
                    {
                        let rt = &mut *rt;
                        rt.unapply_scroll_offsets();
                        rt.layout_root.compute_layout(wf, hf);
                        AppRuntime::sync_layout_to_ir(&rt.layout_root, &mut rt.ir_graph);
                        rt.apply_viewport_clamps();
                        rt.apply_scroll_offsets();
                        rt.spatial_index
                            .rebuild(&rt.root_blueprint, &rt.layout_root);
                    }
                    let resize_fired = rt.dispatch_resize_observers();
                    if resize_fired
                        || (!signals_before && strata_dom::reactive::has_dirty_signals())
                    {
                        needs_rebuild = true;
                    }
                    rt.mark_paint_dirty();
                }
                needs_redraw = true;
            }
            if let strata_platform::PlatformEvent::Scroll {
                delta_x,
                delta_y,
                is_momentum,
            } = event
            {
                if let Some(pos) = strata_platform::gtk_take_scroll_pointer_pos() {
                    rt.last_mouse_pos = pos;
                }
                let is_continuous =
                    *is_momentum || strata_platform::gtk_take_scroll_is_continuous();
                let (px, py) = rt.last_mouse_pos;
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let (wheel_handled, scroll_changed) = rt.dispatch_scroll_input(
                    px,
                    py,
                    *delta_x,
                    *delta_y,
                    is_continuous,
                    true,
                    primary_refresh_interval(),
                );
                if wheel_handled {
                    let no_signals = !signals_before && !strata_dom::reactive::has_dirty_signals();
                    let retained_3d = no_signals && rt.target_is_retained_canvas3d(px, py);
                    let retained_2d = no_signals && strata_dom::has_canvas2d_dirty();
                    if retained_3d || retained_2d {
                        if retained_3d {
                            rt.mark_viewport_3d_dirty();
                        }
                        if retained_2d {
                            rt.mark_canvas2d_dirty();
                        }
                    } else {
                        needs_rebuild = true;
                    }
                }
                let tooltip_dismissed = rt.dismiss_hover_tooltip_and_repaint();
                // Do not synchronously present off-VSync inside PlatformEvent::Scroll when a
                // VSync-aligned scroll frame is queued; ride the upcoming AnimationTick instead.
                if !rt.has_pending_scroll_frame() && (scroll_changed || tooltip_dismissed) {
                    needs_redraw = true;
                }
            }
            if let strata_platform::PlatformEvent::AnimationTick = event {
                let scroll_changed = rt.poll_smooth_scroll();
                let anim_changed = rt.poll_animations();
                let caret_changed = rt.poll_caret_blink();
                let tooltip_changed = rt.poll_hover_tooltip();
                let dom_timers_fired = rt.poll_dom_timers();
                #[cfg(feature = "mcp")]
                let mcp_changed = if let Some(ref mut c) = rt.mcp_cursor {
                    c.poll_tick()
                } else {
                    false
                };
                #[cfg(not(feature = "mcp"))]
                let mcp_changed = false;
                if anim_changed || caret_changed || tooltip_changed {
                    rt.clear_pending_scroll_blit();
                    rt.mark_paint_dirty();
                } else if mcp_changed {
                    rt.mark_paint_dirty();
                }
                if scroll_changed || anim_changed || caret_changed || tooltip_changed || mcp_changed
                {
                    needs_redraw = true;
                }
                if strata_js::web::tick_timers() > 0
                    || dom_timers_fired
                    || strata_dom::reactive::has_dirty_signals()
                {
                    needs_rebuild = true;
                    needs_redraw = true;
                }
                if let Some((
                    explicit_interval,
                    ref mut last_called,
                    ref mut next_deadline_opt,
                    ref mut cb,
                )) = *frame_hook_tick.borrow_mut()
                {
                    let interval = explicit_interval.unwrap_or_else(primary_refresh_interval);
                    let now = std::time::Instant::now();
                    let deadline =
                        *next_deadline_opt.get_or_insert_with(|| *last_called + interval);
                    let vsync_driven = explicit_interval.is_none()
                        && strata_platform::gtk_prev_tick_vsync_presented();
                    let tolerance = if explicit_interval.is_none() {
                        std::time::Duration::from_micros(1_500).min(interval / 3)
                    } else {
                        std::time::Duration::from_micros(600).min(interval / 3)
                    };
                    if vsync_driven || now + tolerance >= deadline {
                        let elapsed = now.saturating_duration_since(*last_called);
                        *last_called = now;
                        let mut next_dl = if vsync_driven {
                            now + interval
                        } else {
                            let mut candidate = deadline + interval;
                            if candidate < now + (interval / 2) {
                                candidate = now + interval;
                            }
                            candidate
                        };
                        if next_dl < now {
                            next_dl = now + interval;
                        }
                        *next_deadline_opt = Some(next_dl);
                        let info = AppFrameInfo {
                            frame_index: rt.frame_count,
                            viewport_width: rt.viewport_width,
                            viewport_height: rt.viewport_height,
                            dpr: rt.dpr,
                            command_count: rt.display_list.commands.len(),
                            dt: elapsed,
                        };
                        match cb(info, &mut rt) {
                            FrameOutcome::Dirty => {
                                needs_rebuild = true;
                                needs_redraw = true;
                            }
                            FrameOutcome::RepaintCanvas3D => {
                                rt.mark_viewport_3d_dirty();
                            }
                            FrameOutcome::RepaintCanvas2D => {
                                rt.mark_canvas2d_dirty();
                            }
                            FrameOutcome::RepaintCanvases => {
                                rt.mark_canvas2d_dirty();
                                rt.mark_viewport_3d_dirty();
                            }
                            FrameOutcome::Unchanged => {}
                        }
                    }
                }
                if strata_dom::reactive::has_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                }
            }
            if let strata_platform::PlatformEvent::DoubleClick { button, x, y } = event {
                let _btn_idx = button.to_button_index();
                if *button == strata_platform::MouseButton::Left && allow_maximize {
                    let region = AppRuntime::hit_test_property(
                        &rt.root_blueprint,
                        &rt.layout_root,
                        *x,
                        *y,
                        "data-app-region",
                    );
                    if region.as_deref() == Some("drag") {
                        rt.cancel_pending_click();
                        #[cfg(target_os = "linux")]
                        {
                            let new_max = strata_platform::gtk_toggle_maximize();
                            let _ = invoke_user_event_hook(
                                &strata_platform::PlatformEvent::WindowMaximized(new_max),
                                &mut rt,
                                &mut *event_handler_event.borrow_mut(),
                            );
                        }
                        needs_rebuild = true;
                    }
                }
                if rt.dispatch_dblclick(*x, *y) {
                    rt.cancel_pending_click();
                    needs_rebuild = true;
                }
            }
            if let strata_platform::PlatformEvent::MouseDown { x, y, button } = event {
                rt.last_mouse_pos = (*x, *y);
                if rt.dismiss_hover_tooltip_and_repaint() {
                    needs_redraw = true;
                }
                let btn_idx = button.to_button_index();
                let signals_before = strata_dom::reactive::has_dirty_signals();
                if *button == strata_platform::MouseButton::Left {
                    rt.is_mouse_down = true;
                    if rt.check_scrollbar_thumb_press(*x, *y) {
                        rt.cancel_pending_click();
                        needs_redraw = true;
                    } else {
                        rt.record_pending_click(btn_idx, *x, *y);
                        rt.begin_window_drag_candidate(*x, *y);
                        let action = rt.dispatch_pointer_down_action_with_button_and_modifiers(
                            *x,
                            *y,
                            btn_idx,
                            strata_platform::gtk_current_modifiers(),
                        );
                        let retained_only = action == PointerDownAction::DomListenerInvoked
                            && !signals_before
                            && !strata_dom::reactive::has_dirty_signals()
                            && rt.target_is_retained_canvas3d(*x, *y);
                        if retained_only {
                            rt.mark_viewport_3d_dirty();
                        } else if action.needs_rebuild() {
                            needs_rebuild = true;
                        } else if action.needs_redraw() {
                            needs_redraw = true;
                        }
                        if rt.drain_edit_commands() {
                            needs_rebuild = true;
                        }
                        if !needs_rebuild && rt.restyle_for_active_change() {
                            needs_redraw = true;
                        }
                    }
                } else if *button == strata_platform::MouseButton::Middle {
                    rt.record_pending_click(btn_idx, *x, *y);
                    let action = rt.dispatch_pointer_down_action_with_button_and_modifiers(
                        *x,
                        *y,
                        btn_idx,
                        strata_platform::gtk_current_modifiers(),
                    );
                    let retained_only = action == PointerDownAction::DomListenerInvoked
                        && !signals_before
                        && !strata_dom::reactive::has_dirty_signals()
                        && rt.target_is_retained_canvas3d(*x, *y);
                    if retained_only {
                        rt.mark_viewport_3d_dirty();
                    } else if action.needs_rebuild() {
                        needs_rebuild = true;
                    } else if action.needs_redraw() {
                        needs_redraw = true;
                    }
                } else if *button == strata_platform::MouseButton::Right {
                    let action = rt.dispatch_pointer_down_action_with_button_and_modifiers(
                        *x,
                        *y,
                        btn_idx,
                        strata_platform::gtk_current_modifiers(),
                    );
                    let retained_only = action == PointerDownAction::DomListenerInvoked
                        && !signals_before
                        && !strata_dom::reactive::has_dirty_signals()
                        && rt.target_is_retained_canvas3d(*x, *y);
                    if retained_only {
                        rt.mark_viewport_3d_dirty();
                    } else if action.needs_rebuild() {
                        needs_rebuild = true;
                    } else if action.needs_redraw() {
                        needs_redraw = true;
                    }
                    if rt.dispatch_context_menu(*x, *y) {
                        needs_rebuild = true;
                    }
                    if rt.drain_edit_commands() {
                        needs_rebuild = true;
                    }
                }
            }
            if let strata_platform::PlatformEvent::MouseUp { x, y, button } = event {
                rt.last_mouse_pos = (*x, *y);
                let btn_idx = button.to_button_index();
                let was_mouse_down = rt.is_mouse_down;
                if *button == strata_platform::MouseButton::Left {
                    rt.is_mouse_down = false;
                }
                let suppressed_by_drag = rt.is_pointer_drag_suppressing_click();
                if rt.scrollbar_drag.is_some() {
                    rt.scrollbar_drag = None;
                    needs_redraw = true;
                }
                rt.pending_window_drag = None;
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let was_retained_canvas = rt.target_is_retained_canvas3d(*x, *y);
                let action = rt.dispatch_pointer_up_action_with_button(*x, *y, btn_idx);
                let retained_only = action == PointerUpAction::DomListenerInvoked
                    && !signals_before
                    && !strata_dom::reactive::has_dirty_signals()
                    && was_retained_canvas;
                if retained_only {
                    rt.mark_viewport_3d_dirty();
                } else if action.needs_rebuild() {
                    needs_rebuild = true;
                } else if action.needs_redraw() {
                    needs_redraw = true;
                }
                if *button != strata_platform::MouseButton::Right
                    && rt.dispatch_click_on_mouse_up(btn_idx, *x, *y, suppressed_by_drag)
                {
                    needs_rebuild = true;
                }
                if rt.drain_edit_commands() {
                    needs_rebuild = true;
                }
                if was_mouse_down && !needs_rebuild && rt.restyle_for_active_change() {
                    needs_redraw = true;
                }
            }
            if let strata_platform::PlatformEvent::MouseMove { x, y } = event {
                rt.last_mouse_pos = (*x, *y);
                rt.mark_pending_click_dragged_if_moved(*x, *y);
                if rt.scrollbar_drag.is_some() {
                    if rt.poll_scrollbar_drag(*x, *y) {
                        needs_redraw = true;
                    }
                } else {
                    if rt.poll_window_drag(*x, *y) {
                        #[cfg(target_os = "linux")]
                        {
                            let is_max = strata_platform::gtk_is_maximized();
                            let _ = invoke_user_event_hook(
                                &strata_platform::PlatformEvent::WindowMaximized(is_max),
                                &mut rt,
                                &mut *event_handler_event.borrow_mut(),
                            );
                        }
                        needs_rebuild = true;
                    }
                    // R2: Perform a single shared visual hit-test per MouseMove and share it
                    // across retained-3D checks, PointerMove/MouseMove listeners, hover updates,
                    // and cursor resolution.
                    let hit_start = std::time::Instant::now();
                    let shared_hit = rt.hit_test_visual_path(*x, *y);
                    rt.record_hit_test_time(hit_start.elapsed());

                    let signals_before = strata_dom::reactive::has_dirty_signals();
                    let focus_before = strata_dom::has_pending_focus_commands();
                    let is_retained_canvas =
                        rt.target_is_retained_canvas3d_with_hit(shared_hit.as_deref());
                    let dom_start = std::time::Instant::now();
                    let action =
                        rt.dispatch_pointer_move_action_with_hit(*x, *y, shared_hit.as_deref());
                    rt.record_dom_listener_time(dom_start.elapsed());
                    let signals_changed =
                        !signals_before && strata_dom::reactive::has_dirty_signals();
                    let focus_changed =
                        !focus_before && strata_dom::has_pending_focus_commands();
                    let dynamic_changed = rt.sync_dynamic_text();
                    let no_signals =
                        !signals_before && !strata_dom::reactive::has_dirty_signals();
                    let is_dom_invoked = action == PointerMoveAction::DomListenerInvoked;
                    let retained_3d = is_dom_invoked && no_signals && is_retained_canvas;
                    let retained_2d =
                        is_dom_invoked && no_signals && strata_dom::has_canvas2d_dirty();
                    if retained_3d || retained_2d {
                        if retained_3d {
                            rt.mark_viewport_3d_dirty();
                        }
                        if retained_2d {
                            rt.mark_canvas2d_dirty();
                        }
                    } else if is_dom_invoked {
                        // R1: Only rebuild when reactive signals, focus/caret, or dynamic text
                        // actually mutated inside the listener — never merely because a no-op
                        // onmousemove/onpointermove handler existed and returned.
                        if signals_changed || focus_changed || dynamic_changed {
                            needs_rebuild = true;
                        } else if rt.poll_retained_3d_dirty() {
                            rt.mark_viewport_3d_dirty();
                        }
                    } else if action.needs_rebuild() {
                        needs_rebuild = true;
                    } else if action.needs_redraw() {
                        needs_redraw = true;
                    }
                    let hover_changed = rt.update_hover_with_hit(*x, *y, shared_hit.clone());
                    if strata_dom::reactive::has_dirty_signals() {
                        needs_rebuild = true;
                        needs_redraw = true;
                    } else if hover_changed {
                        if rt.hover_is_paint_only() {
                            needs_redraw = true;
                        } else {
                            needs_rebuild = true;
                        }
                    }
                    let cur = super::platforms::resolved_cursor_at_with_hit(
                        &rt,
                        *x,
                        *y,
                        shared_hit.as_deref(),
                    );
                    rt.current_cursor = cur;
                    strata_platform::gtk_set_cursor(cur);
                }
            }
            if matches!(event, strata_platform::PlatformEvent::CursorLeft) {
                if !rt.has_active_pointer_capture_or_drag() {
                    rt.is_mouse_down = false;
                }
                rt.cancel_pending_click();
                let dom_override = strata_dom::hooks::current_cursor();
                let left_cur = if dom_override != strata_dom::hooks::CursorIcon::Default
                    || rt.pointer_capture_target.is_some()
                {
                    super::platforms::resolved_cursor_at(
                        &rt,
                        rt.last_mouse_pos.0,
                        rt.last_mouse_pos.1,
                    )
                } else {
                    strata_platform::window::CursorIcon::Default
                };
                rt.current_cursor = left_cur;
                strata_platform::gtk_set_cursor(left_cur);
                let hover_cleared = rt.clear_hover();
                if strata_dom::reactive::has_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                } else if hover_cleared {
                    if rt.hover_is_paint_only() {
                        needs_redraw = true;
                    } else {
                        needs_rebuild = true;
                    }
                }
            }
            if matches!(event, strata_platform::PlatformEvent::WindowFocused(false)) {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let cancelled = rt.cancel_active_pointer_gesture("window_blur");
                if !signals_before && strata_dom::reactive::has_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                } else if cancelled {
                    needs_redraw = true;
                }
            }
            if matches!(event, strata_platform::PlatformEvent::PointerCancel) {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let cancelled = rt.cancel_active_pointer_gesture("grab_broken");
                if !signals_before && strata_dom::reactive::has_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                } else if cancelled {
                    needs_redraw = true;
                }
            }
            if let strata_platform::PlatformEvent::Touch {
                touch_id,
                phase: strata_platform::TouchPhase::Cancelled,
                x,
                y,
            } = event
            {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let cancelled = rt.dispatch_pointer_cancel_with_meta(
                    *x,
                    *y,
                    *touch_id as i32,
                    "touch",
                    0,
                    "touch_cancelled",
                );
                if !signals_before && strata_dom::reactive::has_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                } else if cancelled {
                    needs_redraw = true;
                }
            }
            if matches!(
                event,
                strata_platform::PlatformEvent::KeyDown { .. }
                    | strata_platform::PlatformEvent::KeyUp { .. }
                    | strata_platform::PlatformEvent::ReceivedCharacter(_)
                    | strata_platform::PlatformEvent::ImePreedit { .. }
                    | strata_platform::PlatformEvent::ImeCommit(_)
            ) {
                if matches!(event, strata_platform::PlatformEvent::KeyDown { .. })
                    && rt.dismiss_hover_tooltip_and_repaint()
                {
                    needs_redraw = true;
                }
                let res = rt.dispatch_key_event(event);
                if res.needs_rebuild() {
                    needs_rebuild = true;
                } else if res.needs_redraw() {
                    needs_redraw = true;
                }
            }
            if let strata_platform::PlatformEvent::FileDragOver { x, y } = event {
                if rt.dispatch_file_drag_over(*x, *y) {
                    needs_rebuild = true;
                }
            }
            if matches!(event, strata_platform::PlatformEvent::FileDragLeave)
                && rt.dispatch_file_drag_leave()
            {
                needs_rebuild = true;
            }
            if let strata_platform::PlatformEvent::FileDrop(paths) = event {
                if rt.dismiss_hover_tooltip_and_repaint() {
                    needs_redraw = true;
                }
                if rt.dispatch_file_drop(paths.clone()) {
                    needs_rebuild = true;
                }
            }
        }

        if !needs_rebuild
            && strata_dom::has_pending_focus_commands()
            && runtime_event.borrow_mut().flush_pending_focus_commands()
        {
            needs_redraw = true;
        }

        if perf_logging_enabled() && needs_rebuild {
            eprintln!("[perf] rebuild_trigger: {:?}", event);
        }

        // React / browser-style automatic batching for high-frequency pointer/wheel input:
        // Raw MouseMove and Scroll bursts (500–1000 Hz) update state/dirty flags immediately
        // but defer DOM reconciliation, Canvas2D/3D repaints, and GTK queue_draw() to the next
        // VSync AnimationTick (or discrete event) so high-polling-rate mice never starve the
        // frame clock with synchronous off-VSync presents.
        let is_high_freq_pointer_event = matches!(
            event,
            strata_platform::PlatformEvent::MouseMove { .. }
                | strata_platform::PlatformEvent::Scroll { .. }
        );
        if is_high_freq_pointer_event {
            let mut rt = runtime_event.borrow_mut();
            if needs_rebuild {
                rt.mark_deferred_rebuild();
            }
            if needs_redraw {
                rt.mark_deferred_redraw();
            }
            rt.record_input_dispatch_time(input_start.elapsed());
            return (false, false);
        }

        {
            let (deferred_rebuild, deferred_redraw) =
                runtime_event.borrow_mut().take_deferred_commit();
            needs_rebuild |= deferred_rebuild;
            needs_redraw |= deferred_redraw;
        }

        let retained_3d_dirty =
            !needs_rebuild && !needs_redraw && runtime_event.borrow().poll_retained_3d_dirty();
        let canvas_2d_dirty =
            !needs_rebuild && !needs_redraw && runtime_event.borrow().poll_canvas2d_dirty();

        let refresh_pointer_cursor = |rt: &mut AppRuntime| {
            let (px, py) = rt.last_mouse_pos;
            let cur = super::platforms::resolved_cursor_at(rt, px, py);
            rt.current_cursor = cur;
            strata_platform::gtk_set_cursor(cur);
        };

        {
            runtime_event
                .borrow_mut()
                .record_input_dispatch_time(input_start.elapsed());
        }

        if needs_rebuild {
            #[cfg(target_os = "linux")]
            if strata_platform::gtk_is_closing() {
                return (false, false);
            }
            let sig_start = std::time::Instant::now();
            let dirty_sig_names = strata_dom::reactive::peek_dirty_signal_names();
            if !dirty_sig_names.is_empty() && strata_platform::gtk_live_window_count() > 1 {
                // The reactive dirty set is process-wide and drained by the window that
                // rebuilds first; wake every other window so it re-renders its own view too.
                strata_platform::gtk_notify_all_windows_dirty();
            }
            let reason = if !dirty_sig_names.is_empty() {
                RebuildReason::SignalWrite(dirty_sig_names.join(", "))
            } else {
                RebuildReason::PlatformEvent(format!("{:?}", event))
            };
            if runtime_event.borrow_mut().sync_dynamic_text() {
                let _ = strata_dom::reactive::take_dirty_signals();
                let sig_dur = sig_start.elapsed();
                {
                    let mut rt = runtime_event.borrow_mut();
                    rt.record_signal_drain_time(sig_dur);
                    rt.set_rebuild_reason(reason);
                }
                if !matches!(event, strata_platform::PlatformEvent::CursorLeft) {
                    refresh_pointer_cursor(&mut runtime_event.borrow_mut());
                }
                (true, true)
            } else {
                let _ = strata_dom::reactive::take_dirty_signals();
                let sig_dur = sig_start.elapsed();
                let view_start = std::time::Instant::now();
                #[cfg(feature = "hot-reload")]
                let hot_view = hmr_event
                    .borrow()
                    .as_ref()
                    .and_then(|h| h.render_active_view());
                #[cfg(not(feature = "hot-reload"))]
                let hot_view: Option<View> = None;
                let new_view = match hot_view {
                    Some(v) => v,
                    None => {
                        strata_dom::with_root_component_scope(|| (root_fn_event.borrow_mut())())
                    }
                };
                let view_dur = view_start.elapsed();
                {
                    let mut rt = runtime_event.borrow_mut();
                    rt.record_signal_drain_time(sig_dur);
                    rt.record_view_render_time(view_dur);
                    rt.set_rebuild_reason(reason);
                    rt.update_view(new_view);
                }
                if strata_dom::reactive::has_dirty_signals() {
                    let _ = strata_dom::reactive::take_dirty_signals();
                    #[cfg(feature = "hot-reload")]
                    let follow_hot = hmr_event
                        .borrow()
                        .as_ref()
                        .and_then(|h| h.render_active_view());
                    #[cfg(not(feature = "hot-reload"))]
                    let follow_hot: Option<View> = None;
                    let follow_view = match follow_hot {
                        Some(v) => v,
                        None => {
                            strata_dom::with_root_component_scope(|| (root_fn_event.borrow_mut())())
                        }
                    };
                    runtime_event.borrow_mut().update_view(follow_view);
                }
                let mut rt = runtime_event.borrow_mut();
                if !matches!(event, strata_platform::PlatformEvent::CursorLeft) {
                    refresh_pointer_cursor(&mut rt);
                }
                (true, true)
            }
        } else if needs_redraw {
            #[cfg(target_os = "linux")]
            if strata_platform::gtk_is_closing() {
                return (false, false);
            }
            if matches!(
                event,
                strata_platform::PlatformEvent::MouseDown { .. }
                    | strata_platform::PlatformEvent::MouseUp { .. }
                    | strata_platform::PlatformEvent::WindowFocused(false)
                    | strata_platform::PlatformEvent::PointerCancel
                    | strata_platform::PlatformEvent::Touch {
                        phase: strata_platform::TouchPhase::Cancelled,
                        ..
                    }
            ) {
                refresh_pointer_cursor(&mut runtime_event.borrow_mut());
            }
            (true, true)
        } else if canvas_2d_dirty || retained_3d_dirty {
            #[cfg(target_os = "linux")]
            if strata_platform::gtk_is_closing() {
                return (false, false);
            }
            {
                let mut rt = runtime_event.borrow_mut();
                if canvas_2d_dirty {
                    let _ = rt.repaint_canvas2d_in_place();
                }
                let reason = match (canvas_2d_dirty, retained_3d_dirty) {
                    (true, true) => RebuildReason::RepaintCanvases,
                    (true, false) => RebuildReason::RepaintCanvas2D,
                    (false, true) => RebuildReason::RepaintCanvas3D,
                    (false, false) => unreachable!(),
                };
                rt.set_rebuild_reason(reason);
            }
            if matches!(
                event,
                strata_platform::PlatformEvent::MouseDown { .. }
                    | strata_platform::PlatformEvent::MouseUp { .. }
                    | strata_platform::PlatformEvent::WindowFocused(false)
                    | strata_platform::PlatformEvent::PointerCancel
                    | strata_platform::PlatformEvent::Touch {
                        phase: strata_platform::TouchPhase::Cancelled,
                        ..
                    }
            ) {
                refresh_pointer_cursor(&mut runtime_event.borrow_mut());
            }
            (true, false)
        } else {
            if matches!(
                event,
                strata_platform::PlatformEvent::MouseDown { .. }
                    | strata_platform::PlatformEvent::MouseUp { .. }
                    | strata_platform::PlatformEvent::WindowFocused(false)
                    | strata_platform::PlatformEvent::PointerCancel
                    | strata_platform::PlatformEvent::Touch {
                        phase: strata_platform::TouchPhase::Cancelled,
                        ..
                    }
            ) {
                refresh_pointer_cursor(&mut runtime_event.borrow_mut());
            }
            (false, false)
        }
    };

    let perf_launch = perf_logging_enabled();
    let base_present_mode = config.present_mode;
    let text_input_present_mode = config.text_input_present_mode;
    let last_text_input_focused = std::rc::Rc::new(std::cell::Cell::new(false));
    let configured_vsync_blocking = matches!(
        config.present_mode,
        strata_platform::PresentMode::Fifo | strata_platform::PresentMode::FifoRelaxed
    );
    let mut last_present_instant = std::time::Instant::now();
    let last_presented_dl_gen_ev = last_presented_dl_gen.clone();
    // Only 2D/UI updates invalidate the compiled display list; 3D-only retained updates keep it cached.
    let on_event = move |event: &strata_platform::PlatformEvent| -> bool {
        let t_ev_start = if perf_launch {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let (redraw, paint_dirty) = on_event_inner(event);
        if let Some(low_latency_mode) = text_input_present_mode {
            let focused = runtime_dirty.borrow().is_text_input_focused();
            if focused != last_text_input_focused.get() {
                last_text_input_focused.set(focused);
                strata_platform::gtk_set_present_mode(if focused {
                    low_latency_mode
                } else {
                    base_present_mode
                });
            }
        }
        let t_after_inner = t_ev_start.map(|_| std::time::Instant::now());
        let dl_gen_advanced = {
            let rt = runtime_dirty.borrow();
            rt.display_list_generation() != last_presented_dl_gen_ev.get()
        };
        if paint_dirty || (redraw && dl_gen_advanced) {
            let mut rt = runtime_dirty.borrow_mut();
            let rebuild_done = (matches!(event, strata_platform::PlatformEvent::AnimationTick)
                || dl_gen_advanced)
                && !rt.is_paint_dirty();
            if paint_dirty && !rebuild_done {
                rt.mark_paint_dirty();
            }
            if redraw && is_primary && strata_platform::gtk_gpu_surface_is_active() {
                let dl_recompiled = rt.compile_display_list_if_dirty();
                #[cfg(feature = "devtools")]
                {
                    let rt_mut = &mut *rt;
                    if let Some(ref dt) = rt_mut.devtools {
                        if dt.hud.state.is_visible {
                            dt.render_hud_overlay(&mut rt_mut.display_list);
                        }
                    }
                }
                let dl_gen = rt.display_list_generation();
                let dl_changed = dl_recompiled || dl_gen != last_presented_dl_gen_ev.get();
                #[cfg(feature = "mcp")]
                let mcp_active = rt
                    .mcp_cursor
                    .as_ref()
                    .is_some_and(|c| c.fade_opacity > 0.001);
                #[cfg(not(feature = "mcp"))]
                let mcp_active = false;
                let overlay_dirty = dl_changed || rebuild_done || mcp_active;
                let overlay_damage = if overlay_dirty {
                    rt.take_pending_overlay_damage_rects()
                } else {
                    None
                };
                // R3: Reuse cached offscreen 3D scene textures for ALL pure 2D paint-only updates
                // (portals, Explorer/Inspector/Toolbar hover, CSS color transitions, 2D scrolls,
                // Canvas2D in-place updates, and MCP cursor overlay motion) whenever no 3D
                // viewport's retained generation or camera mutated.
                let retained_3d_changed = rt.poll_retained_3d_dirty();
                let overlay_only_reuse_3d = overlay_dirty
                    && !rebuild_done
                    && !retained_3d_changed
                    && (rt.last_repaint_was_2d_paint_only()
                        || rt.last_repaint_was_portal_only()
                        || (!dl_changed && mcp_active));
                rt.set_last_overlay_only_reuse_3d(overlay_only_reuse_3d);
                let (w, h) = (rt.viewport_width, rt.viewport_height);
                #[cfg(feature = "mcp")]
                let cursor_pair = {
                    let cursor_tuple = rt
                        .mcp_cursor
                        .as_ref()
                        .map(|c| c as *const strata_platform::McpCursorState);
                    let theme_ref = cursor_tuple
                        .map(|_| rt.cursor_theme() as *const strata_platform::CursorTheme);
                    match (cursor_tuple, theme_ref) {
                        (Some(c), Some(t)) => Some(unsafe { (&*c, &*t) }),
                        _ => None,
                    }
                };
                #[cfg(not(feature = "mcp"))]
                let cursor_pair: strata_platform::CursorOverlay<'_> = None;
                strata_platform::gtk_set_pending_scroll_blit(if overlay_dirty {
                    rt.take_pending_scroll_blit()
                } else {
                    None
                });
                strata_platform::gtk_set_pending_overlay_damage(
                    overlay_damage.clone(),
                    overlay_only_reuse_3d,
                );
                let gpu_timings = strata_platform::try_present_display_list_gpu_timed(
                    &rt.display_list,
                    w,
                    h,
                    overlay_dirty,
                    transparent_bg,
                    cursor_pair,
                );
                strata_platform::gtk_set_pending_scroll_blit(None);
                strata_platform::gtk_set_pending_overlay_damage(None, false);
                if gpu_timings.presented {
                    strata_platform::gtk_set_pending_cairo_damage(None);
                    last_presented_dl_gen_ev.set(dl_gen);
                    rt.record_raster_time(gpu_timings.raster_2d);
                    rt.record_wgpu_3d_submit_time(gpu_timings.wgpu_3d_submit);
                    rt.record_present_time(gpu_timings.swapchain_present);
                    rt.frame_count += 1;
                    rt.acknowledge_retained_3d_presented();
                    rt.finalize_frame_telemetry(if overlay_dirty {
                        "Dirty"
                    } else {
                        "RepaintCanvas3D"
                    });
                    if let (Some(t0), Some(t1)) = (t_ev_start, t_after_inner) {
                        let now = std::time::Instant::now();
                        let gap_ms =
                            now.duration_since(last_present_instant).as_secs_f64() * 1000.0;
                        last_present_instant = now;
                        let inner_ms = t1.duration_since(t0).as_secs_f64() * 1000.0;
                        let pres_ms = now.duration_since(t1).as_secs_f64() * 1000.0;
                        let target_frame_ms = primary_refresh_interval().as_secs_f64() * 1000.0;
                        let vsync_blocking = strata_platform::gtk_active_present_mode_is_vsync()
                            .unwrap_or(configured_vsync_blocking);
                        if should_log_slow_frame(
                            gap_ms,
                            inner_ms,
                            pres_ms,
                            target_frame_ms,
                            vsync_blocking,
                        ) {
                            eprintln!(
                                "[perf] slow_frame({:?}, ov={}) gap={:.2}ms inner={:.2}ms gpu_ov_pres={:.2}ms",
                                event, overlay_dirty, gap_ms, inner_ms, pres_ms
                            );
                        }
                    }
                    return false;
                }
                strata_platform::gtk_set_pending_cairo_damage(overlay_damage);
            } else if redraw {
                let cairo_damage = rt.take_pending_overlay_damage_rects();
                strata_platform::gtk_set_pending_cairo_damage(cairo_damage);
            }
            return redraw;
        }
        if redraw && is_primary && !runtime_dirty.borrow().is_paint_dirty() {
            let mut gpu_timings = strata_platform::gtk_present_active_gpu_surface_now_timed();
            if !gpu_timings.presented
                && strata_platform::gtk_gpu_2d_enabled()
                && strata_platform::gtk_gpu_surface_is_active()
            {
                let rt = runtime_dirty.borrow();
                let (w, h) = (rt.viewport_width, rt.viewport_height);
                #[cfg(feature = "mcp")]
                let cursor_pair = {
                    let cursor_tuple = rt
                        .mcp_cursor
                        .as_ref()
                        .map(|c| c as *const strata_platform::McpCursorState);
                    let theme_ref = cursor_tuple
                        .map(|_| rt.cursor_theme() as *const strata_platform::CursorTheme);
                    match (cursor_tuple, theme_ref) {
                        (Some(c), Some(t)) => Some(unsafe { (&*c, &*t) }),
                        _ => None,
                    }
                };
                #[cfg(not(feature = "mcp"))]
                let cursor_pair: strata_platform::CursorOverlay<'_> = None;
                gpu_timings = strata_platform::try_present_display_list_gpu_timed(
                    &rt.display_list,
                    w,
                    h,
                    false,
                    transparent_bg,
                    cursor_pair,
                );
                if gpu_timings.presented {
                    last_presented_dl_gen_ev.set(rt.display_list_generation());
                }
            }
            if gpu_timings.presented {
                let mut rt = runtime_dirty.borrow_mut();
                rt.record_raster_time(gpu_timings.raster_2d);
                rt.record_wgpu_3d_submit_time(gpu_timings.wgpu_3d_submit);
                rt.record_present_time(gpu_timings.swapchain_present);
                rt.frame_count += 1;
                rt.acknowledge_retained_3d_presented();
                rt.finalize_frame_telemetry("RepaintCanvas3D");
                if let (Some(t0), Some(t1)) = (t_ev_start, t_after_inner) {
                    let now = std::time::Instant::now();
                    let gap_ms = now.duration_since(last_present_instant).as_secs_f64() * 1000.0;
                    last_present_instant = now;
                    let inner_ms = t1.duration_since(t0).as_secs_f64() * 1000.0;
                    let pres_ms = now.duration_since(t1).as_secs_f64() * 1000.0;
                    let target_frame_ms = primary_refresh_interval().as_secs_f64() * 1000.0;
                    let vsync_blocking = strata_platform::gtk_active_present_mode_is_vsync()
                        .unwrap_or(configured_vsync_blocking);
                    if should_log_slow_frame(
                        gap_ms,
                        inner_ms,
                        pres_ms,
                        target_frame_ms,
                        vsync_blocking,
                    ) {
                        eprintln!(
                            "[perf] slow_frame({:?}, active_3d) gap={:.2}ms inner={:.2}ms pres={:.2}ms",
                            event, gap_ms, inner_ms, pres_ms
                        );
                    }
                }
                return false;
            }
        }
        redraw
    };

    let uncapped_present = matches!(
        config.present_mode,
        strata_platform::PresentMode::Immediate | strata_platform::PresentMode::Mailbox
    );
    let runtime_wakeup = runtime.clone();
    let frame_hook_wakeup = frame_hook_state;
    #[cfg(feature = "hot-reload")]
    let hmr_wakeup = hmr_ctrl;
    let next_wakeup = move || -> Option<std::time::Duration> {
        #[cfg(feature = "hot-reload")]
        if hmr_wakeup
            .borrow()
            .as_ref()
            .is_some_and(|h| h.has_dirty_signals())
        {
            return Some(std::time::Duration::ZERO);
        }
        let hook_due = frame_hook_wakeup.borrow_mut().as_mut().map(
            |(explicit_interval, last_called, next_deadline_opt, _)| {
                let interval = explicit_interval.unwrap_or_else(primary_refresh_interval);
                let now = std::time::Instant::now();
                let deadline = *next_deadline_opt.get_or_insert_with(|| *last_called + interval);
                deadline.saturating_duration_since(now)
            },
        );
        compute_next_wakeup(&runtime_wakeup.borrow(), hook_due, uncapped_present)
    };

    GtkWindowHandlers {
        on_draw: Box::new(on_draw),
        on_event: Box::new(on_event),
        next_wakeup: Box::new(next_wakeup),
    }
}

/// Determines whether a frame should emit a `[perf] slow_frame` diagnostic line.
///
/// When blocking VSync (`Fifo` / `FifoRelaxed`) is active, `pres_ms` includes the normal
/// VBlank wait (~`target_frame_ms`), so only genuine CPU spikes (`inner_ms > 3.5`) or missed
/// refresh intervals (`gap_ms > 1.5 * target_frame_ms`) are flagged.
#[allow(dead_code)]
#[inline]
pub(crate) fn should_log_slow_frame(
    gap_ms: f64,
    inner_ms: f64,
    pres_ms: f64,
    target_frame_ms: f64,
    vsync_blocking: bool,
) -> bool {
    let target = target_frame_ms.max(1.0);
    if vsync_blocking {
        inner_ms > 3.5 || gap_ms > target * 1.5
    } else {
        gap_ms > (target * 1.5).max(10.5) || inner_ms > 3.5 || pres_ms > 5.0
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_next_wakeup, should_log_slow_frame};
    use std::time::Duration;
    use strata_dom::{mark_dirty, reactive::take_dirty_signals, reset_component_hooks, Signal};
    use strata_macro::rsx;

    #[test]
    fn compute_next_wakeup_wakes_immediately_on_dirty_signals_and_mark_dirty() {
        reset_component_hooks();
        let _ = take_dirty_signals();

        let sig = Signal::new(0i32);
        let rt = crate::AppRuntime::from_root(
            || {
                let v = sig.get();
                rsx! { <div>{format!("{v}")}</div> }
            },
            200.0,
            100.0,
            1.0,
        );

        let _ = take_dirty_signals();
        assert_eq!(
            compute_next_wakeup(&rt, None, false),
            None,
            "idle runtime without dirty signals or timers should not schedule wakeup"
        );

        // Programmatic signal mutation must request an immediate wakeup even with a future frame deadline.
        sig.set(42);
        assert_eq!(
            compute_next_wakeup(&rt, Some(Duration::from_secs(5)), false),
            Some(Duration::ZERO),
            "Signal::set must override future idle/frame deadlines with Duration::ZERO"
        );

        assert!(take_dirty_signals());
        assert_eq!(compute_next_wakeup(&rt, None, false), None);

        // Explicit mark_dirty() must also request immediate wakeup.
        mark_dirty();
        assert_eq!(compute_next_wakeup(&rt, None, false), Some(Duration::ZERO));
        let _ = take_dirty_signals();
    }

    #[test]
    fn slow_frame_gate_ignores_healthy_vsync_vblank_wait_and_flags_real_spikes() {
        let target_144hz = 1000.0 / 144.0; // ~6.944 ms
                                           // Healthy 144 Hz Fifo VSync frame: present blocks ~6.7 ms waiting for VBlank.
        assert!(
            !should_log_slow_frame(6.94, 0.22, 6.72, target_144hz, true),
            "Healthy 144 Hz Fifo frame must not emit slow_frame warning"
        );
        // Healthy 60 Hz Fifo VSync frame: present blocks ~16.2 ms waiting for VBlank.
        let target_60hz = 1000.0 / 60.0;
        assert!(
            !should_log_slow_frame(16.67, 0.40, 16.27, target_60hz, true),
            "Healthy 60 Hz Fifo frame must not emit slow_frame warning"
        );
        // Genuine CPU spike on VSync frame must still be flagged.
        assert!(
            should_log_slow_frame(6.94, 4.10, 2.84, target_144hz, true),
            "Slow inner CPU frame must still be flagged under VSync"
        );
        // Dropped VSync frame (> 1.5x refresh period) must still be flagged.
        assert!(
            should_log_slow_frame(13.9, 0.25, 6.8, target_144hz, true),
            "Dropped VSync frame (>1.5x target) must be flagged"
        );
        // Non-blocking Immediate/Mailbox present stall (> 5 ms) must still be flagged.
        assert!(
            should_log_slow_frame(6.94, 0.25, 6.2, target_144hz, false),
            "Blocking present stall under uncapped mode must be flagged"
        );
    }

    #[test]
    fn compute_next_wakeup_scroll_rides_armed_vsync_and_wakes_immediately_when_idle() {
        reset_component_hooks();
        let _ = take_dirty_signals();

        let mut rt = crate::AppRuntime::new(
            rsx! {
                <div id="sc" class="flex flex-col w-[300px] h-[200px] overflow-y-auto">
                    <div class="h-[1000px] w-full shrink-0" />
                </div>
            },
            300.0,
            200.0,
            1.0,
        );
        let _ = take_dirty_signals();
        assert_eq!(compute_next_wakeup(&rt, None, false), None);

        let refresh = super::primary_refresh_interval();
        let (_, queued) = rt.dispatch_scroll_input(50.0, 50.0, 0.0, 64.0, false, true, refresh);
        assert!(queued);
        assert!(rt.has_pending_scroll_frame());

        // When window is idle (no armed on_frame), request immediate next-idle Frame 1.
        assert_eq!(
            compute_next_wakeup(&rt, None, false),
            Some(Duration::ZERO),
            "Idle window must wake immediately on next idle pass to coalesce and paint Frame 1"
        );

        // When a slow timer (500 ms) is armed, scroll must still wake immediately.
        assert_eq!(
            compute_next_wakeup(&rt, Some(Duration::from_millis(500)), false),
            Some(Duration::ZERO),
            "Slow background frame hook must not delay scroll Frame 1"
        );

        // When a VSync-paced on_frame tick is ALREADY armed within 1 refresh period (e.g. 2 ms away),
        // ride that exact VSync tick instead of waking off-phase at Duration::ZERO!
        let armed_in = Duration::from_millis(2).min(refresh);
        assert_eq!(
            compute_next_wakeup(&rt, Some(armed_in), false),
            Some(armed_in),
            "Active VSync-paced on_frame tick must be ridden without off-phase Duration::ZERO collision"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn high_freq_mouse_move_burst_coalesces_canvas2d_dirty_to_single_animation_tick() {
        use std::cell::Cell;
        use std::rc::Rc;

        reset_component_hooks();
        let _ = take_dirty_signals();
        let _ = strata_dom::take_canvas2d_dirty();

        let render_count = Rc::new(Cell::new(0usize));
        let paint_count = Rc::new(Cell::new(0usize));
        let move_count = Rc::new(Cell::new(0usize));

        let render_count_view = render_count.clone();
        let paint_count_view = paint_count.clone();
        let move_count_view = move_count.clone();

        let config = super::WindowConfig {
            width: 400,
            height: 300,
            ..Default::default()
        };

        let mut handlers = super::build_gtk_window_handlers(
            move || {
                render_count_view.set(render_count_view.get() + 1);
                let paint_cb = paint_count_view.clone();
                let move_cb = move_count_view.clone();
                let paint_handle = strata_render::canvas2d::Canvas2DPaintCallback::new(Rc::new(
                    move |ctx: &mut strata_render::Canvas2DContext, w, h| {
                        paint_cb.set(paint_cb.get() + 1);
                        ctx.fill_rect(0.0, 0.0, w, h);
                    },
                ));
                let canvas_payload: std::sync::Arc<dyn std::any::Any + Send + Sync> = paint_handle;
                let canvas_node = strata_dom::NodeBlueprint::element(
                    strata_dom::Tag::Canvas,
                    vec!["w-[400px] h-[300px]".to_string()],
                    vec![
                        strata_dom::Attribute::scene_payload_arc(canvas_payload),
                        strata_dom::Attribute::EventListener {
                            event: strata_dom::EventType::MouseMove,
                            handler: Rc::new(move |_| {
                                move_cb.set(move_cb.get() + 1);
                                strata_dom::mark_canvas2d_dirty();
                            }),
                        },
                    ],
                    Vec::new(),
                );
                let root = strata_dom::NodeBlueprint::element(
                    strata_dom::Tag::Div,
                    vec!["w-[400px] h-[300px]".to_string()],
                    Vec::new(),
                    vec![canvas_node],
                );
                strata_dom::View::new(root)
            },
            &config,
            |_ev, _rt| false,
            None,
            false,
        );

        assert_eq!(render_count.get(), 1, "Initial mount must render once");
        let initial_paints = paint_count.get();

        // Burst 250 high-polling-rate MouseMove events between two AnimationTicks.
        let mut sync_redraws = 0usize;
        for i in 0..250 {
            let ev = strata_platform::PlatformEvent::MouseMove {
                x: 20.0 + (i % 300) as f32,
                y: 20.0 + (i % 200) as f32,
            };
            if (handlers.on_event)(&ev) {
                sync_redraws += 1;
            }
        }

        assert_eq!(move_count.get(), 250, "All 250 MouseMove handlers must execute");
        assert_eq!(
            sync_redraws, 0,
            "MouseMove burst must produce 0 synchronous off-VSync repaints"
        );
        assert_eq!(
            render_count.get(),
            1,
            "Canvas2D MouseMove burst must not trigger DOM rebuilds"
        );
        assert_eq!(
            paint_count.get(),
            initial_paints,
            "Canvas2D paint callback must not run off-VSync during MouseMove burst"
        );
        assert_eq!(
            (handlers.next_wakeup)(),
            Some(Duration::ZERO),
            "Idle window must schedule next AnimationTick to drain coalesced Canvas2D dirty state"
        );

        // Next AnimationTick must drain the burst in exactly 1 coalesced RepaintCanvas2D.
        let tick_redraw = (handlers.on_event)(&strata_platform::PlatformEvent::AnimationTick);
        assert!(tick_redraw, "AnimationTick must present the coalesced Canvas2D frame");
        assert_eq!(
            render_count.get(),
            1,
            "Coalesced Canvas2D AnimationTick must still avoid full DOM rebuild"
        );
        assert_eq!(
            paint_count.get(),
            initial_paints + 1,
            "AnimationTick must invoke Canvas2D paint callback exactly once for the 250-event burst"
        );
        assert_eq!(
            (handlers.next_wakeup)(),
            None,
            "Window must return to idle after draining coalesced Canvas2D tick"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn high_freq_mouse_move_signal_write_batches_rebuild_to_single_animation_tick() {
        use std::cell::Cell;
        use std::rc::Rc;

        reset_component_hooks();
        let _ = take_dirty_signals();
        let _ = strata_dom::take_canvas2d_dirty();

        let render_count = Rc::new(Cell::new(0usize));
        let last_seen = Rc::new(Cell::new(0i32));
        let counter = Signal::new(0i32);

        let render_count_view = render_count.clone();
        let last_seen_view = last_seen.clone();

        let config = super::WindowConfig {
            width: 300,
            height: 200,
            ..Default::default()
        };

        let mut handlers = super::build_gtk_window_handlers(
            move || {
                let v = counter.get();
                render_count_view.set(render_count_view.get() + 1);
                last_seen_view.set(v);
                let counter_cb = counter.clone();
                rsx! {
                    <div
                        class="w-[300px] h-[200px]"
                        onmousemove={move |_| {
                            counter_cb.set(counter_cb.get() + 1);
                        }}
                    >
                        <span>{format!("moves={v}")}</span>
                    </div>
                }
            },
            &config,
            |_ev, _rt| false,
            None,
            false,
        );

        assert_eq!(render_count.get(), 1);
        assert_eq!(last_seen.get(), 0);

        // Burst 250 MouseMove events that each mutate a Signal.
        let mut sync_redraws = 0usize;
        for i in 0..250 {
            let ev = strata_platform::PlatformEvent::MouseMove {
                x: 10.0 + (i % 200) as f32,
                y: 10.0 + (i % 100) as f32,
            };
            if (handlers.on_event)(&ev) {
                sync_redraws += 1;
            }
        }

        assert_eq!(sync_redraws, 0, "Signal writes inside MouseMove must not redraw off-VSync");
        assert_eq!(
            render_count.get(),
            1,
            "Signal writes inside MouseMove must defer DOM rebuild until AnimationTick"
        );
        assert_eq!(
            (handlers.next_wakeup)(),
            Some(Duration::ZERO),
            "Deferred MouseMove rebuild must arm an AnimationTick"
        );

        // Next AnimationTick commits all 250 signal updates in a single coalesced rebuild.
        let tick_redraw = (handlers.on_event)(&strata_platform::PlatformEvent::AnimationTick);
        assert!(tick_redraw, "AnimationTick must commit the batched rebuild");
        assert_eq!(
            render_count.get(),
            2,
            "250 MouseMove signal writes must batch into exactly 1 DOM rebuild on AnimationTick"
        );
        assert_eq!(
            last_seen.get(),
            250,
            "Batched rebuild must observe the latest signal state (250)"
        );
    }
}
