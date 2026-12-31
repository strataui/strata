//! Native windowing backends for X11, Wayland, Win32, and macOS Cocoa.

use super::*;

mod backends;
mod dispatch;
mod event_loop;
mod secondary;

pub use backends::*;
pub use dispatch::*;
pub use event_loop::*;
#[allow(unused_imports)]
pub(crate) use secondary::{
    enqueue_secondary_native_window, spawn_secondary_native_window, NativeWindowRunner,
};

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

