//! Window launching, headless execution, and Linux GTK platform lifecycle hooks.

use super::*;

#[cfg(target_os = "linux")]
mod gtk;
#[cfg(target_os = "linux")]
mod gtk_draw;
#[cfg(target_os = "linux")]
mod gtk_events;
#[cfg(target_os = "linux")]
mod gtk_input;
mod headless;
#[cfg(test)]
mod tests;
mod window_api;

#[cfg(all(target_os = "linux", test))]
use gtk::build_gtk_window_handlers;
#[cfg(target_os = "linux")]
pub use gtk::{launch_gtk, launch_gtk_with_events, launch_gtk_with_frame};
pub use headless::{
    launch_headless, launch_headless_pump, launch_headless_with_frame, launch_window,
};
pub use window_api::{
    active_window_id, begin_window_drag, close_window, focus_window, invoke_user_event_hook,
    live_window_count, minimize_window, notify_all_windows_dirty, open_window, set_window_title,
    toggle_maximize_window, toggle_window_fullscreen,
};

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
