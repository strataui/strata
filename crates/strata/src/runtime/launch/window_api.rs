use super::super::*;
#[cfg(target_os = "linux")]
use super::gtk::build_gtk_window_handlers;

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

