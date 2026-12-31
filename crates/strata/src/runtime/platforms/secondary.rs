use super::super::*;
use super::{dispatch_native_platform_event, NativeFramePresenter};

/// Object-safe secondary native window runner pumped alongside the primary window on
/// Windows, macOS, X11, and Wayland until the last open window closes.
pub(crate) trait NativeWindowRunner {
    fn tick(&mut self, external_signal_dirty: bool) -> (bool, bool, Option<std::time::Duration>);
    fn on_close(&mut self);
}

thread_local! {
    static PENDING_SECONDARY_NATIVE_WINDOWS: std::cell::RefCell<Vec<Box<dyn NativeWindowRunner>>> =
        std::cell::RefCell::new(Vec::new());
}

/// Enqueues a newly created secondary native window to be pumped by the active native event loop.
pub(crate) fn enqueue_secondary_native_window(runner: Box<dyn NativeWindowRunner>) {
    PENDING_SECONDARY_NATIVE_WINDOWS.with(|q| q.borrow_mut().push(runner));
    strata_platform::notify_all_windows_dirty();
}

pub(super) fn drain_pending_secondary_native_windows(out: &mut Vec<Box<dyn NativeWindowRunner>>) {
    PENDING_SECONDARY_NATIVE_WINDOWS.with(|q| {
        out.extend(q.borrow_mut().drain(..));
    });
}

struct SecondaryNativeSession<W, F, E>
where
    W: strata_platform::NativeSurfaceWindow,
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool,
{
    window: W,
    root_fn: F,
    runtime: AppRuntime,
    compositor: SwapchainCompositor,
    presenter: NativeFramePresenter,
    event_handler: E,
    frame_schedule: Option<NativeFrameSchedule>,
    last_frame_hook_at: std::time::Instant,
    next_frame_hook_at: std::time::Instant,
    uncapped_present: bool,
    last_applied_cursor: strata_platform::window::CursorIcon,
    on_close: Option<Box<dyn FnOnce()>>,
}

impl<W, F, E> SecondaryNativeSession<W, F, E>
where
    W: strata_platform::NativeSurfaceWindow,
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool,
{
    fn new(
        mut window: W,
        mut root_fn: F,
        config: &WindowConfig,
        event_handler: E,
        frame_schedule: Option<NativeFrameSchedule>,
        on_close: Box<dyn FnOnce()>,
    ) -> Self {
        let view = strata_dom::with_root_component_scope(&mut root_fn);
        let dpr = window.scale_factor().max(1.0);
        let mut runtime = AppRuntime::new(view, config.width as f32, config.height as f32, dpr);
        runtime.apply_window_config(config);
        let mut compositor = SwapchainCompositor::new(config.width, config.height, dpr);
        let mut presenter = NativeFramePresenter::for_window(&window, config);
        presenter.present_frame(&mut window, &mut runtime, &mut compositor, true);
        let now = std::time::Instant::now();
        let interval = frame_schedule
            .as_ref()
            .and_then(|s| s.interval)
            .unwrap_or_else(launch::primary_refresh_interval);
        let uncapped_present = matches!(
            config.present_mode,
            strata_platform::PresentMode::Immediate | strata_platform::PresentMode::Mailbox
        );
        let last_applied_cursor = runtime.current_cursor;
        Self {
            window,
            root_fn,
            runtime,
            compositor,
            presenter,
            event_handler,
            frame_schedule,
            last_frame_hook_at: now,
            next_frame_hook_at: now + interval,
            uncapped_present,
            last_applied_cursor,
            on_close: Some(on_close),
        }
    }
}

impl<W, F, E> NativeWindowRunner for SecondaryNativeSession<W, F, E>
where
    W: strata_platform::NativeSurfaceWindow,
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool,
{
    fn tick(&mut self, external_signal_dirty: bool) -> (bool, bool, Option<std::time::Duration>) {
        if let Some(wid) = self.window.window_id() {
            if strata_platform::native_controls::is_native_window_close_requested(wid) {
                return (false, false, None);
            }
        }
        let mut needs_rebuild = external_signal_dirty;
        let mut needs_redraw = external_signal_dirty;
        let mut needs_3d_repaint = false;
        if let Some(wid) = self.window.window_id() {
            if strata_platform::native_controls::take_native_window_dirty(wid) {
                needs_redraw = true;
            }
        }

        let events = self.window.poll_events();
        for event in events {
            if let strata_platform::PlatformEvent::WindowResized { width, height } = event {
                self.presenter
                    .resize(width, height, self.window.scale_factor());
            }
            if let strata_platform::PlatformEvent::MouseMove { x, y } = event {
                if self.runtime.poll_window_drag(x, y) {
                    self.window.begin_window_drag(x, y);
                }
            }
            let (reb, red, exit) = dispatch_native_platform_event(
                &event,
                &mut self.runtime,
                &mut self.compositor,
                self.presenter.software_mut(),
                &mut self.event_handler,
            );
            if reb {
                needs_rebuild = true;
            }
            if red {
                needs_redraw = true;
            }
            if exit {
                return (false, false, None);
            }
        }

        let now = std::time::Instant::now();
        let mut frame_hook_due_in = None;
        if let Some(ref mut sched) = self.frame_schedule {
            let interval = sched
                .interval
                .unwrap_or_else(launch::primary_refresh_interval);
            if now >= self.next_frame_hook_at {
                let dt = now.saturating_duration_since(self.last_frame_hook_at);
                self.last_frame_hook_at = now;
                let info = AppFrameInfo {
                    frame_index: self.runtime.frame_count,
                    viewport_width: self.runtime.viewport_width,
                    viewport_height: self.runtime.viewport_height,
                    dpr: self.runtime.dpr,
                    command_count: self.runtime.display_list.commands.len(),
                    dt,
                };
                match (sched.on_frame)(info, &mut self.runtime) {
                    FrameOutcome::Dirty => {
                        needs_rebuild = true;
                        needs_redraw = true;
                    }
                    FrameOutcome::RepaintCanvas3D => {
                        self.runtime.mark_viewport_3d_dirty();
                        needs_3d_repaint = true;
                    }
                    FrameOutcome::RepaintCanvas2D => {
                        self.runtime.mark_canvas2d_dirty();
                    }
                    FrameOutcome::RepaintCanvases => {
                        self.runtime.mark_canvas2d_dirty();
                        self.runtime.mark_viewport_3d_dirty();
                        needs_3d_repaint = true;
                    }
                    FrameOutcome::Unchanged => {}
                }
                self.next_frame_hook_at = now + interval;
            }
            frame_hook_due_in = Some(self.next_frame_hook_at.saturating_duration_since(now));
        }

        let anim_changed = self.runtime.poll_animations();
        let scroll_changed = self.runtime.poll_smooth_scroll();
        let caret_changed = self.runtime.poll_caret_blink();
        let tooltip_changed = self.runtime.poll_hover_tooltip();
        let dom_timers_fired = self.runtime.poll_dom_timers();
        let dirty_signals = strata_dom::reactive::has_dirty_signals();
        if dom_timers_fired || dirty_signals {
            needs_rebuild = true;
            needs_redraw = true;
        }
        if !needs_rebuild
            && strata_dom::has_pending_focus_commands()
            && self.runtime.flush_pending_focus_commands()
        {
            needs_redraw = true;
        }
        if anim_changed || scroll_changed || caret_changed || tooltip_changed {
            needs_redraw = true;
        }
        let needs_2d_canvas_repaint = self.runtime.poll_canvas2d_dirty();
        if self.runtime.poll_retained_3d_dirty() {
            needs_3d_repaint = true;
        }

        if needs_rebuild {
            if self.runtime.sync_dynamic_text() {
                self.runtime.mark_paint_dirty();
                self.presenter.present_frame(
                    &mut self.window,
                    &mut self.runtime,
                    &mut self.compositor,
                    false,
                );
            } else {
                self.runtime.update_root(&mut self.root_fn);
                self.presenter.present_frame(
                    &mut self.window,
                    &mut self.runtime,
                    &mut self.compositor,
                    true,
                );
            }
        } else if needs_redraw || self.window.is_redraw_requested() {
            self.runtime.mark_paint_dirty();
            self.presenter.present_frame(
                &mut self.window,
                &mut self.runtime,
                &mut self.compositor,
                false,
            );
        } else if needs_2d_canvas_repaint || needs_3d_repaint {
            self.presenter.present_frame(
                &mut self.window,
                &mut self.runtime,
                &mut self.compositor,
                false,
            );
        }

        if self.runtime.current_cursor != self.last_applied_cursor {
            self.window.set_cursor(self.runtime.current_cursor);
            self.last_applied_cursor = self.runtime.current_cursor;
        }

        let due =
            launch::compute_next_wakeup(&self.runtime, frame_hook_due_in, self.uncapped_present);
        (true, dirty_signals, due)
    }

    fn on_close(&mut self) {
        if let Some(cb) = self.on_close.take() {
            cb();
        }
    }
}

/// Spawns a secondary native window into the active non-GTK desktop event loop.
pub(crate) fn spawn_secondary_native_window<W, F, E, C>(
    window: W,
    root_fn: F,
    config: &WindowConfig,
    event_handler: E,
    interval: Option<std::time::Duration>,
    on_frame: Box<dyn FnMut(AppFrameInfo, &mut AppRuntime) -> FrameOutcome>,
    on_close: C,
) -> Result<strata_platform::WindowId, String>
where
    W: strata_platform::NativeSurfaceWindow + 'static,
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
    C: FnOnce() + 'static,
{
    let wid = window
        .window_id()
        .unwrap_or(strata_platform::WindowId::PRIMARY);
    let session = SecondaryNativeSession::new(
        window,
        root_fn,
        config,
        event_handler,
        Some(NativeFrameSchedule { interval, on_frame }),
        Box::new(on_close),
    );
    enqueue_secondary_native_window(Box::new(session));
    Ok(wid)
}

