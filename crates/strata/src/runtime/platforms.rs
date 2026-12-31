//! Native windowing backends for X11, Wayland, Win32, and macOS Cocoa.

use super::*;

pub(crate) fn resolved_cursor_at(
    runtime: &AppRuntime,
    x: f32,
    y: f32,
) -> strata_platform::window::CursorIcon {
    runtime.resolved_cursor_at(x, y)
}

pub(crate) fn resolved_cursor_at_with_hit(
    runtime: &AppRuntime,
    x: f32,
    y: f32,
    shared_hit: Option<&[usize]>,
) -> strata_platform::window::CursorIcon {
    runtime.resolved_cursor_at_with_hit(x, y, shared_hit)
}

#[inline]
fn try_retained_canvas3d_redraw_only(
    runtime: &mut AppRuntime,
    x: f32,
    y: f32,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) {
    if runtime.target_is_retained_canvas3d(x, y) && !strata_dom::reactive::has_dirty_signals() {
        runtime.mark_viewport_3d_dirty();
        *needs_redraw = true;
    } else {
        *needs_rebuild = true;
    }
}

/// Dispatches a native platform event into the AppRuntime, updating geometry, focus, input, and styling.
/// Returns `(needs_rebuild, needs_redraw, should_exit)`.
pub fn dispatch_native_platform_event<E>(
    event: &strata_platform::PlatformEvent,
    runtime: &mut AppRuntime,
    compositor: &mut SwapchainCompositor,
    presenter: &mut SoftwareSurfacePresenter,
    event_handler: &mut E,
) -> (bool, bool, bool)
where
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool,
{
    let mut needs_rebuild = false;
    let mut needs_redraw = false;
    let mut should_exit = false;

    runtime.sync_modifiers_from_event(event);

    if event_handler(event, runtime) {
        needs_rebuild = true;
    }

    match event {
        strata_platform::PlatformEvent::WindowCloseRequested => {
            should_exit = true;
        }
        strata_platform::PlatformEvent::WindowResized {
            width: w,
            height: h,
        } => {
            let wf = (*w).max(1) as f32;
            let hf = (*h).max(1) as f32;
            compositor.resize(*w, *h, runtime.dpr);
            let _ = presenter.resize(*w, *h);
            let size_changed = (runtime.viewport_width - wf).abs() > 0.01
                || (runtime.viewport_height - hf).abs() > 0.01;
            runtime.viewport_width = wf;
            runtime.viewport_height = hf;
            if size_changed {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                runtime.unapply_scroll_offsets();
                runtime.layout_root.compute_layout(wf, hf);
                AppRuntime::sync_layout_to_ir(&runtime.layout_root, &mut runtime.ir_graph);
                runtime.apply_viewport_clamps();
                runtime.apply_scroll_offsets();
                runtime
                    .spatial_index
                    .rebuild(&runtime.root_blueprint, &runtime.layout_root);
                let resize_fired = runtime.dispatch_resize_observers();
                if resize_fired || (!signals_before && strata_dom::reactive::has_dirty_signals()) {
                    needs_rebuild = true;
                }
                runtime.mark_paint_dirty();
            }
            needs_redraw = true;
        }
        strata_platform::PlatformEvent::ScaleFactorChanged { scale_factor } => {
            compositor.resize(
                runtime.viewport_width as u32,
                runtime.viewport_height as u32,
                *scale_factor,
            );
            runtime.dpr = *scale_factor;
            needs_redraw = true;
        }
        strata_platform::PlatformEvent::Scroll {
            delta_x,
            delta_y,
            is_momentum,
        } => {
            let (px, py) = runtime.last_mouse_pos;
            let (wheel_handled, scroll_changed) = runtime.dispatch_scroll_input(
                px,
                py,
                *delta_x,
                *delta_y,
                *is_momentum,
                false,
                std::time::Duration::from_millis(16),
            );
            if wheel_handled {
                try_retained_canvas3d_redraw_only(
                    runtime,
                    px,
                    py,
                    &mut needs_rebuild,
                    &mut needs_redraw,
                );
            }
            if runtime.dismiss_hover_tooltip_and_repaint() {
                needs_redraw = true;
            }
            if scroll_changed {
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::AnimationTick => {
            let scroll_changed = runtime.poll_smooth_scroll();
            let anim_changed = runtime.poll_animations();
            let caret_changed = runtime.poll_caret_blink();
            let tooltip_changed = runtime.poll_hover_tooltip();
            let dom_timers_fired = runtime.poll_dom_timers();
            #[cfg(feature = "mcp")]
            let mcp_changed = if let Some(ref mut c) = runtime.mcp_cursor {
                c.poll_tick()
            } else {
                false
            };
            #[cfg(not(feature = "mcp"))]
            let mcp_changed = false;
            if scroll_changed || anim_changed || caret_changed || tooltip_changed || mcp_changed {
                needs_redraw = true;
            }
            if dom_timers_fired || strata_dom::reactive::has_dirty_signals() {
                needs_rebuild = true;
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::DoubleClick { button, x, y } => {
            let _btn_idx = button.to_button_index();
            if *button == strata_platform::MouseButton::Left {
                let region = AppRuntime::hit_test_property(
                    &runtime.root_blueprint,
                    &runtime.layout_root,
                    *x,
                    *y,
                    "data-app-region",
                );
                if region.as_deref() == Some("drag") {
                    runtime.cancel_pending_click();
                    needs_rebuild = true;
                }
            }
            if runtime.dispatch_dblclick(*x, *y) {
                runtime.cancel_pending_click();
                needs_rebuild = true;
            }
        }
        strata_platform::PlatformEvent::MouseDown { button, x, y } => {
            runtime.last_mouse_pos = (*x, *y);
            if runtime.dismiss_hover_tooltip_and_repaint() {
                needs_redraw = true;
            }
            let btn_idx = button.to_button_index();
            let mods = runtime.live_modifiers();
            if *button == strata_platform::MouseButton::Left {
                runtime.is_mouse_down = true;
                if runtime.check_scrollbar_thumb_press(*x, *y) {
                    runtime.cancel_pending_click();
                    needs_redraw = true;
                } else {
                    runtime.record_pending_click(btn_idx, *x, *y);
                    runtime.begin_window_drag_candidate(*x, *y);
                    let action = runtime.dispatch_pointer_down_action_with_button_and_modifiers(
                        *x, *y, btn_idx, mods,
                    );
                    if action.needs_rebuild() {
                        try_retained_canvas3d_redraw_only(
                            runtime,
                            *x,
                            *y,
                            &mut needs_rebuild,
                            &mut needs_redraw,
                        );
                    } else if action.needs_redraw() {
                        needs_redraw = true;
                    }
                    if runtime.drain_edit_commands() {
                        needs_rebuild = true;
                    }
                    if !needs_rebuild && runtime.restyle_for_active_change() {
                        needs_redraw = true;
                    }
                }
            } else if *button == strata_platform::MouseButton::Middle {
                runtime.record_pending_click(btn_idx, *x, *y);
                let action = runtime
                    .dispatch_pointer_down_action_with_button_and_modifiers(*x, *y, btn_idx, mods);
                if action.needs_rebuild() {
                    try_retained_canvas3d_redraw_only(
                        runtime,
                        *x,
                        *y,
                        &mut needs_rebuild,
                        &mut needs_redraw,
                    );
                } else if action.needs_redraw() {
                    needs_redraw = true;
                }
            } else if *button == strata_platform::MouseButton::Right {
                let action = runtime
                    .dispatch_pointer_down_action_with_button_and_modifiers(*x, *y, btn_idx, mods);
                if action.needs_rebuild() {
                    try_retained_canvas3d_redraw_only(
                        runtime,
                        *x,
                        *y,
                        &mut needs_rebuild,
                        &mut needs_redraw,
                    );
                } else if action.needs_redraw() {
                    needs_redraw = true;
                }
                if runtime.dispatch_context_menu(*x, *y) {
                    needs_rebuild = true;
                }
                if runtime.drain_edit_commands() {
                    needs_rebuild = true;
                }
            }
            runtime.current_cursor = resolved_cursor_at(runtime, *x, *y);
        }
        strata_platform::PlatformEvent::MouseUp { button, x, y } => {
            runtime.last_mouse_pos = (*x, *y);
            let btn_idx = button.to_button_index();
            let was_mouse_down = runtime.is_mouse_down;
            if *button == strata_platform::MouseButton::Left {
                runtime.is_mouse_down = false;
            }
            let suppressed_by_drag = runtime.is_pointer_drag_suppressing_click();
            if runtime.scrollbar_drag.is_some() {
                runtime.scrollbar_drag = None;
                needs_redraw = true;
            }
            runtime.pending_window_drag = None;
            let was_retained_canvas = runtime.target_is_retained_canvas3d(*x, *y);
            let action = runtime.dispatch_pointer_up_action_with_button(*x, *y, btn_idx);
            if action.needs_rebuild() {
                if was_retained_canvas && !strata_dom::reactive::has_dirty_signals() {
                    runtime.mark_viewport_3d_dirty();
                    needs_redraw = true;
                } else {
                    needs_rebuild = true;
                }
            } else if action.needs_redraw() {
                needs_redraw = true;
            }
            if *button != strata_platform::MouseButton::Right
                && runtime.dispatch_click_on_mouse_up(btn_idx, *x, *y, suppressed_by_drag)
            {
                needs_rebuild = true;
            }
            if runtime.drain_edit_commands() {
                needs_rebuild = true;
            }
            if was_mouse_down && !needs_rebuild && runtime.restyle_for_active_change() {
                needs_redraw = true;
            }
            runtime.current_cursor = resolved_cursor_at(runtime, *x, *y);
        }
        strata_platform::PlatformEvent::MouseMove { x, y } => {
            runtime.last_mouse_pos = (*x, *y);
            runtime.mark_pending_click_dragged_if_moved(*x, *y);
            if runtime.scrollbar_drag.is_some() {
                if runtime.poll_scrollbar_drag(*x, *y) {
                    needs_redraw = true;
                }
            } else {
                if runtime.poll_window_drag(*x, *y) {
                    needs_rebuild = true;
                }
                let hit_start = std::time::Instant::now();
                let shared_hit = runtime.hit_test_visual_path(*x, *y);
                runtime.record_hit_test_time(hit_start.elapsed());
                let is_retained_canvas =
                    runtime.target_is_retained_canvas3d_with_hit(shared_hit.as_deref());
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let focus_before = strata_dom::has_pending_focus_commands();
                let dom_start = std::time::Instant::now();
                let action =
                    runtime.dispatch_pointer_move_action_with_hit(*x, *y, shared_hit.as_deref());
                runtime.record_dom_listener_time(dom_start.elapsed());
                let signals_changed = !signals_before && strata_dom::reactive::has_dirty_signals();
                let focus_changed = !focus_before && strata_dom::has_pending_focus_commands();
                let dynamic_changed = runtime.sync_dynamic_text();
                let is_dom_invoked = action == PointerMoveAction::DomListenerInvoked;
                if is_dom_invoked {
                    if !signals_changed && is_retained_canvas {
                        runtime.mark_viewport_3d_dirty();
                        needs_redraw = true;
                    } else if !signals_changed && strata_dom::has_canvas2d_dirty() {
                        runtime.mark_canvas2d_dirty();
                        needs_redraw = true;
                    } else if signals_changed || focus_changed || dynamic_changed {
                        needs_rebuild = true;
                    } else if runtime.poll_retained_3d_dirty() {
                        runtime.mark_viewport_3d_dirty();
                        needs_redraw = true;
                    }
                } else if action.needs_rebuild() {
                    needs_rebuild = true;
                } else if action.needs_redraw() {
                    needs_redraw = true;
                }
                if runtime.update_hover_with_hit(*x, *y, shared_hit.clone()) {
                    if strata_dom::reactive::has_dirty_signals() {
                        needs_rebuild = true;
                        needs_redraw = true;
                    } else if runtime.hover_is_paint_only() {
                        needs_redraw = true;
                    } else {
                        needs_rebuild = true;
                    }
                }
                runtime.current_cursor =
                    resolved_cursor_at_with_hit(runtime, *x, *y, shared_hit.as_deref());
            }
        }
        strata_platform::PlatformEvent::CursorLeft => {
            if !runtime.has_active_pointer_capture_or_drag() {
                runtime.is_mouse_down = false;
            }
            runtime.cancel_pending_click();
            let dom_override = strata_dom::hooks::current_cursor();
            runtime.current_cursor = if dom_override != strata_dom::hooks::CursorIcon::Default
                || runtime.pointer_capture_target.is_some()
            {
                resolved_cursor_at(runtime, runtime.last_mouse_pos.0, runtime.last_mouse_pos.1)
            } else {
                strata_platform::window::CursorIcon::Default
            };
            if runtime.clear_hover() {
                if runtime.hover_is_paint_only() {
                    needs_redraw = true;
                } else {
                    needs_rebuild = true;
                }
            }
        }
        strata_platform::PlatformEvent::WindowFocused(false) => {
            let signals_before = strata_dom::reactive::has_dirty_signals();
            let cancelled = runtime.cancel_active_pointer_gesture("window_blur");
            runtime.current_cursor =
                resolved_cursor_at(runtime, runtime.last_mouse_pos.0, runtime.last_mouse_pos.1);
            if !signals_before && strata_dom::reactive::has_dirty_signals() {
                needs_rebuild = true;
                needs_redraw = true;
            } else if cancelled {
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::PointerCancel => {
            let signals_before = strata_dom::reactive::has_dirty_signals();
            let cancelled = runtime.cancel_active_pointer_gesture("grab_broken");
            runtime.current_cursor =
                resolved_cursor_at(runtime, runtime.last_mouse_pos.0, runtime.last_mouse_pos.1);
            if !signals_before && strata_dom::reactive::has_dirty_signals() {
                needs_rebuild = true;
                needs_redraw = true;
            } else if cancelled {
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::Touch {
            touch_id,
            phase: strata_platform::TouchPhase::Cancelled,
            x,
            y,
        } => {
            let signals_before = strata_dom::reactive::has_dirty_signals();
            let cancelled = runtime.dispatch_pointer_cancel_with_meta(
                *x,
                *y,
                *touch_id as i32,
                "touch",
                0,
                "touch_cancelled",
            );
            runtime.current_cursor = resolved_cursor_at(runtime, *x, *y);
            if !signals_before && strata_dom::reactive::has_dirty_signals() {
                needs_rebuild = true;
                needs_redraw = true;
            } else if cancelled {
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::KeyDown { .. }
        | strata_platform::PlatformEvent::KeyUp { .. }
        | strata_platform::PlatformEvent::ReceivedCharacter(_)
        | strata_platform::PlatformEvent::ImePreedit { .. }
        | strata_platform::PlatformEvent::ImeCommit(_) => {
            if matches!(event, strata_platform::PlatformEvent::KeyDown { .. })
                && runtime.dismiss_hover_tooltip_and_repaint()
            {
                needs_redraw = true;
            }
            let res = runtime.dispatch_key_event(event);
            if res.needs_rebuild() {
                needs_rebuild = true;
            } else if res.needs_redraw() {
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::WindowMaximized(_) => {
            needs_rebuild = true;
            needs_redraw = true;
        }
        strata_platform::PlatformEvent::FileDragOver { x, y } => {
            if runtime.dispatch_file_drag_over(*x, *y) {
                needs_rebuild = true;
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::FileDragLeave => {
            if runtime.dispatch_file_drag_leave() {
                needs_rebuild = true;
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::FileDrop(paths) => {
            if runtime.dismiss_hover_tooltip_and_repaint() {
                needs_redraw = true;
            }
            if runtime.dispatch_file_drop(paths.clone()) {
                needs_rebuild = true;
                needs_redraw = true;
            }
        }
        _ => {}
    }

    (needs_rebuild, needs_redraw, should_exit)
}

impl AppRuntime {
    /// Dynamically computes the appropriate thread sleep duration based on runtime activity state.
    /// Returns:
    /// - 16ms if animations, smooth scrolling, scrollbar dragging, window dragging, active interactions, or dirty signals are active.
    /// - 50ms if a text input currently has active focus (to service responsive caret blinking).
    /// - 200ms if the runtime is completely idle (dropping CPU consumption to ~0%).
    pub fn compute_idle_sleep(&self, was_active: bool) -> std::time::Duration {
        let mut base = if was_active
            || self.has_active_animations()
            || self.active_smooth_scroll.is_some()
            || self.scrollbar_drag.is_some()
            || self.pending_window_drag.is_some()
            || self.drag_selection_active
            || strata_dom::reactive::has_dirty_signals()
        {
            std::time::Duration::from_millis(16)
        } else if self.active_focus.is_some() {
            std::time::Duration::from_millis(50)
        } else {
            std::time::Duration::from_millis(200)
        };
        if let Some(due) = self.next_hover_tooltip_due_in() {
            base = base.min(due.max(std::time::Duration::from_millis(1)));
        }
        if let Some(due) = self.next_dom_timer_due_in() {
            base = base.min(due.max(std::time::Duration::from_millis(1)));
        }
        if let Some(next_timer) = strata_js::web::time_until_next_timer() {
            base.min(next_timer.max(std::time::Duration::from_millis(1)))
        } else {
            base
        }
    }
}

/// Unified native desktop frame presenter supporting hardware `wgpu::Surface` swapchains
/// (`PresentMode::Mailbox` / `Immediate` / `Fifo` + configurable MSAA) with automatic fallback
/// to CPU [`SoftwareSurfacePresenter`] when headless or surface creation fails.
pub enum NativeFramePresenter {
    Gpu {
        wgpu: Box<strata_platform::WgpuWindowPresenter>,
        software: SoftwareSurfacePresenter,
        transparent: bool,
    },
    Software(SoftwareSurfacePresenter),
}

impl NativeFramePresenter {
    /// Creates a software-only presenter.
    pub fn software(presenter: SoftwareSurfacePresenter) -> Self {
        Self::Software(presenter)
    }

    /// Attempts to bind a hardware [`strata_platform::WgpuWindowPresenter`] directly to `window`'s
    /// raw OS surface handles (`HWND`, `NSView`, Xlib `Display`/`Window`), honoring
    /// `config.present_mode` and `config.msaa_samples`, falling back cleanly to software rasterization.
    pub fn for_window<W: strata_platform::NativeSurfaceWindow>(
        window: &W,
        config: &WindowConfig,
    ) -> Self {
        let software = SoftwareSurfacePresenter::new(
            config.width.max(1),
            config.height.max(1),
            SwapchainFormat::Bgra8Unorm,
        );
        let force_software = std::env::var("STRATA_HEADLESS").is_ok()
            || std::env::var("STRATA_FORCE_SOFTWARE").is_ok();
        if !force_software {
            if let Some((wh, dh)) = window.raw_wgpu_handles() {
                let (lw, lh) = window.size();
                let dpr = window.scale_factor().max(1.0);
                let phys_w = ((lw.max(1) as f32) * dpr).round().max(1.0) as u32;
                let phys_h = ((lh.max(1) as f32) * dpr).round().max(1.0) as u32;
                let transparent = config.uses_transparent_surface();
                match unsafe {
                    strata_platform::WgpuWindowPresenter::from_raw_handles_with_transparency(
                        wh,
                        dh,
                        phys_w,
                        phys_h,
                        config.present_mode,
                        transparent,
                    )
                } {
                    Ok(mut wgpu) => {
                        wgpu.set_msaa_samples(config.msaa_samples);
                        wgpu.set_backdrop_blur_mode(config.backdrop_blur_mode);
                        return Self::Gpu {
                            wgpu: Box::new(wgpu),
                            software,
                            transparent,
                        };
                    }
                    Err(err) => {
                        eprintln!(
                            "[Strata] Native wgpu swapchain init failed ({err}); falling back to SoftwareSurfacePresenter."
                        );
                    }
                }
            }
        }
        Self::Software(software)
    }

    /// Returns `true` when presenting through a hardware `wgpu::Surface` swapchain.
    pub fn is_gpu(&self) -> bool {
        matches!(self, Self::Gpu { .. })
    }

    /// Returns mutable access to the backing [`SoftwareSurfacePresenter`] (used by event dispatch).
    pub fn software_mut(&mut self) -> &mut SoftwareSurfacePresenter {
        match self {
            Self::Gpu { software, .. } => software,
            Self::Software(software) => software,
        }
    }

    /// Returns current logical presenter `(width, height)`.
    pub fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Gpu { software, .. } => (software.width, software.height),
            Self::Software(software) => (software.width, software.height),
        }
    }

    /// Resizes the presenter backing surface (and hardware wgpu swapchain when active).
    pub fn resize(&mut self, width: u32, height: u32, dpr: f32) {
        let lw = width.max(1);
        let lh = height.max(1);
        match self {
            Self::Gpu { wgpu, software, .. } => {
                let _ = software.resize(lw, lh);
                let pw = ((lw as f32) * dpr.max(1.0)).round().max(1.0) as u32;
                let ph = ((lh as f32) * dpr.max(1.0)).round().max(1.0) as u32;
                wgpu.resize(pw, ph);
            }
            Self::Software(software) => {
                let _ = software.resize(lw, lh);
            }
        }
    }

    /// Presents `runtime`'s current frame onto `window` (hardware GPU swapchain or software blit).
    pub fn present_frame<W: strata_platform::NativeSurfaceWindow>(
        &mut self,
        window: &mut W,
        runtime: &mut AppRuntime,
        compositor: &mut SwapchainCompositor,
        force_full_redraw: bool,
    ) {
        match self {
            Self::Gpu {
                wgpu,
                software,
                transparent,
            } => {
                if force_full_redraw {
                    runtime.mark_paint_dirty();
                }
                let _ = runtime.compile_display_list_if_dirty();
                if runtime.poll_canvas2d_dirty() {
                    let _ = runtime.repaint_canvas2d_in_place();
                }
                let clear = if *transparent {
                    [0.0, 0.0, 0.0, 0.0]
                } else {
                    [0.04, 0.04, 0.05, 1.0]
                };
                let (w, h) = window.size();
                let dpr = window.scale_factor().max(1.0);
                let pw = ((w.max(1) as f32) * dpr).round().max(1.0) as u32;
                let ph = ((h.max(1) as f32) * dpr).round().max(1.0) as u32;
                if wgpu.surface_size() != (pw, ph) {
                    wgpu.resize(pw, ph);
                }
                match wgpu.present_display_list_to_surface(
                    &runtime.display_list,
                    runtime.viewport_width.max(1.0),
                    runtime.viewport_height.max(1.0),
                    runtime.dpr.max(1.0),
                    None,
                    clear,
                ) {
                    Ok(_) => {
                        runtime.frame_count += 1;
                        runtime.viewport_3d_dirty = false;
                        return;
                    }
                    Err(_) => {
                        // Graceful software fallback if swapchain surface was temporarily lost.
                    }
                }
                let _ = runtime.render_frame(compositor, software, force_full_redraw);
                let _ = window.present_surface(
                    &software.backing_buffer,
                    software.width,
                    software.height,
                );
            }
            Self::Software(software) => {
                let _ = runtime.render_frame(compositor, software, force_full_redraw);
                let _ = window.present_surface(
                    &software.backing_buffer,
                    software.width,
                    software.height,
                );
            }
        }
    }
}

/// Optional periodic `on_frame` scheduler specification passed to native window loops.
pub struct NativeFrameSchedule {
    pub interval: Option<std::time::Duration>,
    pub on_frame: Box<dyn FnMut(AppFrameInfo, &mut AppRuntime) -> FrameOutcome>,
}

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

fn drain_pending_secondary_native_windows(out: &mut Vec<Box<dyn NativeWindowRunner>>) {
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

            for event in events {
                if let Some(ref mut h) = hooks {
                    if let Some(ref mut on_ev) = h.on_event {
                        let mut control = strata_platform::EventLoopControl::Poll;
                        on_ev(&event, &mut control, &mut runtime);
                        if control == strata_platform::EventLoopControl::Exit {
                            primary_should_close = true;
                            break;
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
                            needs_rebuild = true;
                        }
                    }
                }

                match event {
                    strata_platform::PlatformEvent::CursorLeft => cursor_left_this_tick = true,
                    strata_platform::PlatformEvent::MouseMove { .. }
                    | strata_platform::PlatformEvent::MouseDown { .. }
                    | strata_platform::PlatformEvent::MouseUp { .. } => {
                        cursor_left_this_tick = false
                    }
                    _ => {}
                }

                if let strata_platform::PlatformEvent::MouseMove { x, y } = event {
                    if runtime.poll_window_drag(x, y) {
                        win.begin_window_drag(x, y);
                    }
                }

                let (reb, red, exit) = dispatch_native_platform_event(
                    &event,
                    &mut runtime,
                    &mut compositor,
                    presenter.software_mut(),
                    &mut event_handler,
                );
                if reb {
                    needs_rebuild = true;
                }
                if red {
                    needs_redraw = true;
                }
                if exit {
                    primary_should_close = true;
                    break;
                }
            }

            if !primary_should_close {
                let now = std::time::Instant::now();
                let mut frame_hook_due_in = None;
                if let Some(ref mut sched) = frame_schedule {
                    let interval = sched
                        .interval
                        .unwrap_or_else(launch::primary_refresh_interval);
                    if now >= next_frame_hook_at {
                        let dt = now.saturating_duration_since(last_frame_hook_at);
                        last_frame_hook_at = now;
                        let info = AppFrameInfo {
                            frame_index: runtime.frame_count,
                            viewport_width: runtime.viewport_width,
                            viewport_height: runtime.viewport_height,
                            dpr: runtime.dpr,
                            command_count: runtime.display_list.commands.len(),
                            dt,
                        };
                        match (sched.on_frame)(info, &mut runtime) {
                            FrameOutcome::Dirty => {
                                needs_rebuild = true;
                                needs_redraw = true;
                            }
                            FrameOutcome::RepaintCanvas3D => {
                                runtime.mark_viewport_3d_dirty();
                                needs_3d_repaint = true;
                            }
                            FrameOutcome::RepaintCanvas2D => {
                                runtime.mark_canvas2d_dirty();
                            }
                            FrameOutcome::RepaintCanvases => {
                                runtime.mark_canvas2d_dirty();
                                runtime.mark_viewport_3d_dirty();
                                needs_3d_repaint = true;
                            }
                            FrameOutcome::Unchanged => {}
                        }
                        next_frame_hook_at = now + interval;
                    }
                    frame_hook_due_in = Some(next_frame_hook_at.saturating_duration_since(now));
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
