use super::super::*;
use super::primary_refresh_interval;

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

