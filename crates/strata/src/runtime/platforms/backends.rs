use super::super::*;
use super::{run_native_surface_window_loop_with_frame, NativeFramePresenter, NativeFrameSchedule};

#[cfg(target_os = "linux")]
pub fn launch_x11<F>(root_fn: F, config: WindowConfig) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
{
    launch_x11_with_events(root_fn, config, |_, _| false)
}

#[cfg(target_os = "linux")]
/// Launches an interactive native X11 desktop window on Linux with a custom event hook.
pub fn launch_x11_with_events<F, E>(
    root_fn: F,
    config: WindowConfig,
    event_handler: E,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    launch_x11_with_frame(root_fn, config, event_handler, None, |_, _| {
        FrameOutcome::Unchanged
    })
}

#[cfg(target_os = "linux")]
/// Launches an interactive native X11 desktop window with hardware `wgpu::Surface` swapchain,
/// custom event hook, and periodic `on_frame` scheduler.
pub fn launch_x11_with_frame<F, E, H>(
    mut root_fn: F,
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
    println!(
        "[+] Launching Strata Native Desktop Window on X11: \"{}\"...",
        config.title
    );
    let x11_window = strata_platform::x11_window::X11Window::new_for_gpu(config.clone())?;
    let view = strata_dom::with_root_component_scope(&mut root_fn);
    let width = config.width as f32;
    let height = config.height as f32;
    let mut runtime = AppRuntime::new(view, width, height, 1.0);
    runtime.apply_window_config(&config);
    let presenter = NativeFramePresenter::for_window(&x11_window, &config);
    let compositor = SwapchainCompositor::new(config.width, config.height, 1.0);

    run_native_surface_window_loop_with_frame(
        x11_window,
        Some(root_fn),
        runtime,
        compositor,
        presenter,
        config.present_mode,
        event_handler,
        Some(NativeFrameSchedule {
            interval,
            on_frame: Box::new(on_frame),
        }),
        None,
    )
}

#[cfg(target_os = "linux")]
/// Launches an interactive native Wayland desktop window on Linux displaying the Strata application.
pub fn launch_wayland<F>(root_fn: F, config: WindowConfig) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
{
    launch_wayland_with_events(root_fn, config, |_, _| false)
}

#[cfg(target_os = "linux")]
/// Launches an interactive native Wayland desktop window on Linux with a custom event hook.
pub fn launch_wayland_with_events<F, E>(
    root_fn: F,
    config: WindowConfig,
    event_handler: E,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    launch_wayland_with_frame(root_fn, config, event_handler, None, |_, _| {
        FrameOutcome::Unchanged
    })
}

#[cfg(target_os = "linux")]
/// Launches an interactive native Wayland desktop window on Linux with custom event hook
/// and periodic `on_frame` scheduler.
pub fn launch_wayland_with_frame<F, E, H>(
    mut root_fn: F,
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
    println!(
        "[+] Launching Strata Native Desktop Window on Wayland: \"{}\"...",
        config.title
    );
    let wayland_window = strata_platform::WaylandWindow::new(config.clone())?;
    let view = strata_dom::with_root_component_scope(&mut root_fn);
    let width = config.width as f32;
    let height = config.height as f32;
    let dpr = wayland_window.scale_factor();
    let mut runtime = AppRuntime::new(view, width, height, dpr);
    runtime.apply_window_config(&config);
    let presenter = NativeFramePresenter::for_window(&wayland_window, &config);
    let compositor = SwapchainCompositor::new(config.width, config.height, dpr);

    run_native_surface_window_loop_with_frame(
        wayland_window,
        Some(root_fn),
        runtime,
        compositor,
        presenter,
        config.present_mode,
        event_handler,
        Some(NativeFrameSchedule {
            interval,
            on_frame: Box::new(on_frame),
        }),
        None,
    )
}

#[cfg(windows)]
/// Launches an interactive native Win32 desktop window on Windows displaying the Strata application.
pub fn launch_win32<F>(root_fn: F, config: WindowConfig) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
{
    launch_win32_with_events(root_fn, config, |_, _| false)
}

#[cfg(windows)]
/// Launches an interactive native Win32 desktop window on Windows with a custom event hook.
pub fn launch_win32_with_events<F, E>(
    root_fn: F,
    config: WindowConfig,
    event_handler: E,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    launch_win32_with_frame(root_fn, config, event_handler, None, |_, _| {
        FrameOutcome::Unchanged
    })
}

#[cfg(windows)]
/// Launches an interactive native Win32 desktop window with hardware `wgpu::Surface` swapchain,
/// custom event hook, and periodic `on_frame` scheduler.
pub fn launch_win32_with_frame<F, E, H>(
    mut root_fn: F,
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
    println!(
        "[+] Launching Strata Native Desktop Window on Windows (Win32): \"{}\"...",
        config.title
    );
    let win32_window = strata_platform::Win32Window::new(config.clone())?;
    let view = strata_dom::with_root_component_scope(&mut root_fn);
    let width = config.width as f32;
    let height = config.height as f32;
    let dpr = win32_window.scale_factor();
    let mut runtime = AppRuntime::new(view, width, height, dpr);
    runtime.apply_window_config(&config);
    let presenter = NativeFramePresenter::for_window(&win32_window, &config);
    let compositor = SwapchainCompositor::new(config.width, config.height, dpr);

    run_native_surface_window_loop_with_frame(
        win32_window,
        Some(root_fn),
        runtime,
        compositor,
        presenter,
        config.present_mode,
        event_handler,
        Some(NativeFrameSchedule {
            interval,
            on_frame: Box::new(on_frame),
        }),
        None,
    )
}

#[cfg(target_os = "macos")]
/// Launches an interactive native macOS Cocoa desktop window displaying the Strata application.
pub fn launch_macos<F>(root_fn: F, config: WindowConfig) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
{
    launch_macos_with_events(root_fn, config, |_, _| false)
}

#[cfg(target_os = "macos")]
/// Launches an interactive native macOS Cocoa desktop window with a custom event hook.
pub fn launch_macos_with_events<F, E>(
    root_fn: F,
    config: WindowConfig,
    event_handler: E,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    launch_macos_with_frame(root_fn, config, event_handler, None, |_, _| {
        FrameOutcome::Unchanged
    })
}

#[cfg(target_os = "macos")]
/// Launches an interactive native macOS Cocoa desktop window with hardware Metal/`wgpu::Surface`
/// swapchain, custom event hook, and periodic `on_frame` scheduler.
pub fn launch_macos_with_frame<F, E, H>(
    mut root_fn: F,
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
    println!(
        "[+] Launching Strata Native Desktop Window on macOS (Cocoa): \"{}\"...",
        config.title
    );
    let macos_window = strata_platform::MacOsWindow::new(config.clone())?;
    let view = strata_dom::with_root_component_scope(&mut root_fn);
    let width = config.width as f32;
    let height = config.height as f32;
    let dpr = macos_window.scale_factor();
    let mut runtime = AppRuntime::new(view, width, height, dpr);
    runtime.apply_window_config(&config);
    let presenter = NativeFramePresenter::for_window(&macos_window, &config);
    let compositor = SwapchainCompositor::new(config.width, config.height, dpr);

    run_native_surface_window_loop_with_frame(
        macos_window,
        Some(root_fn),
        runtime,
        compositor,
        presenter,
        config.present_mode,
        event_handler,
        Some(NativeFrameSchedule {
            interval,
            on_frame: Box::new(on_frame),
        }),
        None,
    )
}

#[cfg(target_os = "android")]
/// Launches an interactive native Android application window via Android NDK NativeActivity.
pub fn launch_android<F>(
    native_window: *mut std::ffi::c_void,
    root_fn: F,
    config: WindowConfig,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
{
    launch_android_with_events(native_window, root_fn, config, |_, _| false)
}

#[cfg(target_os = "android")]
/// Launches an interactive native Android application window with a custom event hook.
pub fn launch_android_with_events<F, E>(
    native_window: *mut std::ffi::c_void,
    mut root_fn: F,
    config: WindowConfig,
    event_handler: E,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    let android_window = strata_platform::AndroidWindow::new(native_window, config.clone())?;
    let view = strata_dom::with_root_component_scope(|| root_fn());
    let width = config.width as f32;
    let height = config.height as f32;
    let dpr = android_window.scale_factor();
    let mut runtime = AppRuntime::new(view, width, height, dpr);
    runtime.apply_window_config(&config);
    let presenter =
        SoftwareSurfacePresenter::new(config.width, config.height, SwapchainFormat::Bgra8Unorm);
    let compositor = SwapchainCompositor::new(config.width, config.height, dpr);

    run_native_surface_window_loop(
        android_window,
        Some(root_fn),
        runtime,
        compositor,
        presenter,
        event_handler,
        None,
    )
}

#[cfg(target_os = "ios")]
/// Launches an interactive native iOS application window via UIKit and CAMetalLayer.
pub fn launch_ios<F>(root_fn: F, config: WindowConfig) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
{
    launch_ios_with_events(root_fn, config, |_, _| false)
}

#[cfg(target_os = "ios")]
/// Launches an interactive native iOS application window with a custom event hook.
pub fn launch_ios_with_events<F, E>(
    mut root_fn: F,
    config: WindowConfig,
    event_handler: E,
) -> Result<(), String>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    let ios_window = strata_platform::IosWindow::new(config.clone())?;
    let view = strata_dom::with_root_component_scope(|| root_fn());
    let width = config.width as f32;
    let height = config.height as f32;
    let dpr = ios_window.scale_factor();
    let mut runtime = AppRuntime::new(view, width, height, dpr);
    runtime.apply_window_config(&config);
    let presenter =
        SoftwareSurfacePresenter::new(config.width, config.height, SwapchainFormat::Bgra8Unorm);
    let compositor = SwapchainCompositor::new(config.width, config.height, dpr);

    run_native_surface_window_loop(
        ios_window,
        Some(root_fn),
        runtime,
        compositor,
        presenter,
        event_handler,
        None,
    )
}
