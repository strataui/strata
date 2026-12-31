use super::super::*;
use super::gtk_draw::{build_gtk_on_draw, build_gtk_on_event};
use super::gtk_events::build_gtk_on_event_inner;
use super::{compute_next_wakeup, primary_refresh_interval};

pub(super) type FrameHookState = std::rc::Rc<
    std::cell::RefCell<
        Option<(
            Option<std::time::Duration>,
            std::time::Instant,
            Option<std::time::Instant>,
            FrameHookFn,
        )>,
    >,
>;

#[cfg(target_os = "linux")]
/// Launches an interactive native GTK3/Cairo desktop window on Linux with high-fidelity system typography.
pub fn launch_gtk<F>(root_fn: F, config: WindowConfig) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
{
    launch_gtk_with_events(root_fn, config, |_, _| false)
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


/// Boxed GTK window callbacks produced by [`build_gtk_window_handlers`].
#[cfg(target_os = "linux")]
pub(super) struct GtkWindowHandlers {
    pub(super) on_draw: Box<dyn FnMut(f32, f32, &strata_platform::cairo::Context)>,
    pub(super) on_event: Box<dyn FnMut(&strata_platform::PlatformEvent) -> bool>,
    pub(super) next_wakeup: Box<dyn FnMut() -> Option<std::time::Duration>>,
}

/// Builds the draw / event / wakeup callbacks (one independent [`AppRuntime`]) for a GTK window.
///
/// `is_primary` windows own the shared GPU swapchain, the MCP bridge and hot reload.
/// Secondary windows render through the Cairo path with their own runtime while sharing the
/// process-wide reactive `Signal` graph, and are woken whenever any window dirties a signal.
#[cfg(target_os = "linux")]
pub(super) fn build_gtk_window_handlers<F, E>(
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
    let on_draw = build_gtk_on_draw(
        runtime.clone(),
        root_fn_rc.clone(),
        #[cfg(feature = "hot-reload")]
        hmr_ctrl.clone(),
        last_presented_dl_gen.clone(),
        is_primary,
        transparent_bg,
    );

    let frame_hook_state: FrameHookState = std::rc::Rc::new(std::cell::RefCell::new(
        on_frame_opt.map(|(explicit_interval, cb)| {
            let now = std::time::Instant::now();
            (explicit_interval, now, None::<std::time::Instant>, cb)
        }),
    ));

    let on_event_inner = build_gtk_on_event_inner(
        runtime.clone(),
        root_fn_rc,
        event_handler_rc,
        frame_hook_state.clone(),
        #[cfg(feature = "hot-reload")]
        hmr_ctrl.clone(),
        is_primary,
        allow_maximize,
    );

    let on_event = build_gtk_on_event(
        on_event_inner,
        runtime.clone(),
        &config,
        last_presented_dl_gen,
        is_primary,
        transparent_bg,
    );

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
