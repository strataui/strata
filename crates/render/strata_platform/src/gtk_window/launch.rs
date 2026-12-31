use super::{
    alloc_secondary_window_id, gtk_destroy_gpu_state, gtk_set_gpu_2d_enabled,
    normalize_msaa_samples, setup_gtk_window_instance,
    ACTIVE_BACKDROP_BLUR_MODE, ACTIVE_MSAA_SAMPLES, ACTIVE_PHYSICAL_KEY_CHAR,
    ACTIVE_PHYSICAL_KEY_EVENT_ID, ACTIVE_PRESENT_MODE, ACTIVE_WINDOW_ID, CURRENT_DRAWING_AREA,
    CURRENT_GTK_WINDOW, CURRENT_IM_CONTEXT, CURR_TICK_VSYNC_PRESENTED, DRAG_STATE,
    DRAWING_AREA_HANDLE, EVENT_DISPATCH_CALLBACK, FRAME_CLOCK_EMPIRICAL_SLOW, IS_CLOSING,
    IS_MAXIMIZED_TRACKER, IS_WINDOW_DOCKED, LAST_SCROLL_IS_CONTINUOUS, LAST_SCROLL_POINTER_POS,
    NEXT_WINDOW_ID, PENDING_CAIRO_DAMAGE, PENDING_OVERLAY_DAMAGE, PENDING_SCROLL_BLIT,
    PREV_TICK_VSYNC_PRESENTED, VIEWPORT_3D_CACHE, WINDOW_REGISTRY,
};

/// Returns the native refresh interval of the active window's monitor (or primary monitor) from GDK.
///
/// Queries `gdk::Monitor::refresh_rate()` (reported in millihertz, e.g. `144_000` for 144 Hz,
/// returning `~6.944 ms`). Falls back to `16 ms` (~60 Hz) when GDK is not initialized or the
/// display server does not report a positive refresh rate.
pub fn gtk_primary_refresh_interval() -> std::time::Duration {
    if !gtk::is_initialized() || !gtk::is_initialized_main_thread() {
        return std::time::Duration::from_millis(16);
    }
    use gtk::gdk::prelude::MonitorExt;
    if let Some(display) = gtk::gdk::Display::default() {
        let monitor = CURRENT_GTK_WINDOW
            .with(|w| {
                use gtk::prelude::WidgetExt;
                w.borrow()
                    .as_ref()
                    .and_then(|win| win.window())
                    .and_then(|gdk_win| display.monitor_at_window(&gdk_win))
            })
            .or_else(|| display.primary_monitor())
            .or_else(|| display.monitor(0));
        if let Some(m) = monitor {
            let refresh_mhz = m.refresh_rate();
            if refresh_mhz > 0 {
                let nanos = (1_000_000_000_000u64 / (refresh_mhz as u64)).max(100_000);
                return std::time::Duration::from_nanos(nanos);
            }
        }
    }
    std::time::Duration::from_millis(16)
}

pub(super) fn query_primary_workarea() -> Option<(i32, i32, i32, i32)> {
    use gtk::gdk::prelude::MonitorExt;
    let display = gtk::gdk::Display::default()?;
    let monitor = display.primary_monitor().or_else(|| display.monitor(0))?;
    let workarea = monitor.workarea();
    Some((
        workarea.x(),
        workarea.y(),
        workarea.width(),
        workarea.height(),
    ))
}

pub(super) fn snap_window_to_anchor(
    win: &gtk::Window,
    anchor: crate::window::WindowAnchor,
    fallback_w: i32,
    fallback_h: i32,
) {
    use gtk::prelude::*;
    if let Some((wx, wy, ww, wh)) = query_primary_workarea() {
        let (sw, sh) = win.size();
        let w = if sw > 0 { sw } else { fallback_w };
        let h = if sh > 0 { sh } else { fallback_h };
        let (tx, ty) = anchor.compute_position(wx, wy, ww, wh, w, h);
        if win.position() != (tx, ty) {
            win.move_(tx, ty);
        }
    }
}

pub(super) fn attach_rgba_visual(win: &gtk::Window) {
    use gtk::prelude::*;
    if let Some(screen) = gtk::prelude::WidgetExt::screen(win) {
        if let Some(visual) = screen.rgba_visual() {
            win.set_visual(Some(&visual));
        }
    }
}

/// Launches a live native GTK3 desktop window with Cairo graphics presentation.
pub fn launch_gtk_window<F, E>(
    title: &str,
    width: u32,
    height: u32,
    decorated: bool,
    on_draw: F,
    on_event: E,
) -> Result<(), String>
where
    F: FnMut(f32, f32, &cairo::Context) + 'static,
    E: FnMut(&crate::events::PlatformEvent) -> bool + 'static,
{
    let config = crate::window::WindowConfig {
        title: title.to_string(),
        width,
        height,
        decoration: if decorated {
            crate::window::WindowDecoration::NativeOs
        } else {
            crate::window::WindowDecoration::ClientSideDecorations
        },
        ..Default::default()
    };
    launch_gtk_window_with_config(&config, on_draw, on_event)
}

/// Launches a live native GTK3 desktop window honoring the full [`crate::window::WindowConfig`]
/// (resizability, always-on-top, RGBA visual transparency, window mode, and monitor workarea docking).
pub fn launch_gtk_window_with_config<F, E>(
    config: &crate::window::WindowConfig,
    on_draw: F,
    on_event: E,
) -> Result<(), String>
where
    F: FnMut(f32, f32, &cairo::Context) + 'static,
    E: FnMut(&crate::events::PlatformEvent) -> bool + 'static,
{
    launch_gtk_window_with_scheduler(config, on_draw, on_event, || None)
}

/// Spawns a secondary live native GTK3 window inside the already-running `gtk::main()` loop.
///
/// The secondary window runs its own independent `on_draw`, `on_event`, and `next_wakeup`
/// scheduler on the GTK main thread, allowing live shared reactive `Signal`s with zero IPC.
pub fn gtk_spawn_secondary_window<F, E, S, C>(
    config: &crate::window::WindowConfig,
    on_draw: F,
    on_event: E,
    next_wakeup: S,
    on_close: C,
) -> Result<crate::window::WindowId, String>
where
    F: FnMut(f32, f32, &cairo::Context) + 'static,
    E: FnMut(&crate::events::PlatformEvent) -> bool + 'static,
    S: FnMut() -> Option<std::time::Duration> + 'static,
    C: FnOnce() + 'static,
{
    if !gtk::is_initialized() || !gtk::is_initialized_main_thread() {
        return Err(
            "GTK main loop must be running on the main thread to spawn a secondary window"
                .to_string(),
        );
    }
    let id = alloc_secondary_window_id();
    setup_gtk_window_instance(
        id,
        false,
        config,
        on_draw,
        on_event,
        next_wakeup,
        Some(Box::new(on_close)),
    )?;
    Ok(id)
}

/// Launches a live native GTK3 desktop window with a unified wakeup scheduler.
///
/// `next_wakeup` is queried after every input event and every tick to determine
/// when the next [`crate::events::PlatformEvent::AnimationTick`] should fire.
/// Returning `None` suspends the tick timer completely so an idle window wakes
/// zero times per second.
pub fn launch_gtk_window_with_scheduler<F, E, S>(
    config: &crate::window::WindowConfig,
    on_draw: F,
    on_event: E,
    next_wakeup: S,
) -> Result<(), String>
where
    F: FnMut(f32, f32, &cairo::Context) + 'static,
    E: FnMut(&crate::events::PlatformEvent) -> bool + 'static,
    S: FnMut() -> Option<std::time::Duration> + 'static,
{
    if gtk::init().is_err() {
        return Err("Failed to initialize GTK on current DISPLAY".to_string());
    }

    IS_CLOSING.with(|c| c.set(false));
    ACTIVE_PRESENT_MODE.with(|m| m.set(config.present_mode));
    ACTIVE_MSAA_SAMPLES.with(|m| m.set(normalize_msaa_samples(config.msaa_samples)));
    let resolved_blur_mode = match std::env::var("STRATA_SHARED_BACKDROP_BLUR") {
        Ok(val) if matches!(val.trim(), "1" | "true" | "TRUE" | "yes" | "YES") => {
            strata_render::BackdropBlurMode::SharedQuarterRes
        }
        Ok(val) if matches!(val.trim(), "0" | "false" | "FALSE" | "no" | "NO") => {
            strata_render::BackdropBlurMode::ExactPerPanel
        }
        _ => config.backdrop_blur_mode,
    };
    ACTIVE_BACKDROP_BLUR_MODE.with(|m| m.set(resolved_blur_mode));
    if let Some(gpu_2d_cfg) = config.gpu_2d {
        gtk_set_gpu_2d_enabled(gpu_2d_cfg);
    }
    WINDOW_REGISTRY.with(|r| r.borrow_mut().clear());
    ACTIVE_WINDOW_ID.with(|a| a.set(None));
    NEXT_WINDOW_ID.with(|n| n.set(2));

    struct SessionCleanupGuard;
    impl Drop for SessionCleanupGuard {
        fn drop(&mut self) {
            clear_gtk_session_tls();
        }
    }

    setup_gtk_window_instance(
        crate::window::WindowId::PRIMARY,
        true,
        config,
        on_draw,
        on_event,
        next_wakeup,
        None,
    )?;

    let _session_cleanup_guard = SessionCleanupGuard;
    gtk::main();
    drop(_session_cleanup_guard);

    Ok(())
}

pub(super) fn clear_gtk_session_tls() {
    let _ = IS_CLOSING.try_with(|c| c.set(true));
    let _ = ACTIVE_PHYSICAL_KEY_EVENT_ID.try_with(|c| c.set(0));
    let _ = ACTIVE_PHYSICAL_KEY_CHAR.try_with(|c| c.set(None));
    // Destroy all thread-local GPU swapchain & offscreen wgpu renderer state while the
    // main thread and GTK/X11 connection are still alive, never during `__call_tls_dtors`.
    gtk_destroy_gpu_state();
    let _ = ACTIVE_MSAA_SAMPLES.try_with(|m| m.set(1));
    let _ = ACTIVE_BACKDROP_BLUR_MODE
        .try_with(|m| m.set(strata_render::BackdropBlurMode::SharedQuarterRes));
    let _ = WINDOW_REGISTRY.try_with(|r| {
        if let Ok(mut map) = r.try_borrow_mut() {
            for slot in map.values() {
                slot.is_closing.set(true);
            }
            map.clear();
        }
    });
    let _ = ACTIVE_WINDOW_ID.try_with(|a| a.set(None));
    let _ = IS_MAXIMIZED_TRACKER.try_with(|t| t.set(false));
    let _ = IS_WINDOW_DOCKED.try_with(|d| d.set(false));
    let _ = DRAG_STATE.try_with(|d| d.set(None));
    let _ = LAST_SCROLL_POINTER_POS.try_with(|p| p.set(None));
    let _ = LAST_SCROLL_IS_CONTINUOUS.try_with(|c| c.set(false));
    let _ = PENDING_SCROLL_BLIT.try_with(|b| b.set(None));
    let _ = PENDING_OVERLAY_DAMAGE.try_with(|d| {
        if let Ok(mut g) = d.try_borrow_mut() {
            *g = None;
        }
    });
    let _ = PENDING_CAIRO_DAMAGE.try_with(|d| {
        if let Ok(mut g) = d.try_borrow_mut() {
            *g = None;
        }
    });
    let _ = CURR_TICK_VSYNC_PRESENTED.try_with(|v| v.set(false));
    let _ = PREV_TICK_VSYNC_PRESENTED.try_with(|v| v.set(false));
    let _ = FRAME_CLOCK_EMPIRICAL_SLOW.try_with(|s| s.set(false));
    let _old_win =
        CURRENT_GTK_WINDOW.try_with(|w| w.try_borrow_mut().ok().and_then(|mut g| g.take()));
    let _old_cb =
        EVENT_DISPATCH_CALLBACK.try_with(|cb| cb.try_borrow_mut().ok().and_then(|mut g| g.take()));
    let _old_da =
        DRAWING_AREA_HANDLE.try_with(|da| da.try_borrow_mut().ok().and_then(|mut g| g.take()));
    let _old_cur_da =
        CURRENT_DRAWING_AREA.try_with(|da| da.try_borrow_mut().ok().and_then(|mut g| g.take()));
    let _old_im =
        CURRENT_IM_CONTEXT.try_with(|im| im.try_borrow_mut().ok().and_then(|mut g| g.take()));
    let _old_vp3d = VIEWPORT_3D_CACHE
        .try_with(|c| c.try_borrow_mut().ok().map(|mut g| std::mem::take(&mut *g)));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TickRearmDecision {
    KeepPending,
    CancelPending,
    ArmAt(std::time::Instant, std::time::Duration),
}

pub(super) fn compute_tick_rearm_decision(
    armed_deadline: Option<std::time::Instant>,
    now: std::time::Instant,
    next_delay: Option<std::time::Duration>,
) -> TickRearmDecision {
    let Some(delay) = next_delay else {
        return if armed_deadline.is_some() {
            TickRearmDecision::CancelPending
        } else {
            TickRearmDecision::KeepPending
        };
    };
    let target = now.checked_add(delay).unwrap_or(now);
    if let Some(existing) = armed_deadline {
        if target >= existing {
            return TickRearmDecision::KeepPending;
        }
    }
    TickRearmDecision::ArmAt(target, delay)
}
