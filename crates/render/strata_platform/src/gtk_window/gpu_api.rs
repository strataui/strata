use super::{
    ACTIVE_PHYSICAL_KEY_CHAR, ACTIVE_PHYSICAL_KEY_EVENT_ID, ACTIVE_PRESENT_MODE,
    DRAWING_AREA_HANDLE, EVENT_DISPATCH_CALLBACK, GPU_2D_ENABLED, DisplayList,
};
#[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
use super::gtk_gpu_x11;

/// Pure, unit-testable state machine synchronizing X11 GPU child-window `XMapWindow` /
/// `XUnmapWindow` transitions with compositor frame commits during 3D <-> 2D perspective switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct GpuSurfaceMapLifecycle {
    pub mapped: bool,
    pub pending_unmap_after_cairo_draw: bool,
    pub transition_overlay_presented: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GpuSurfaceTransitionAction {
    /// Already unmapped and no 3D viewports are present — Cairo draws 2D normally.
    NoOpUnmapped,
    /// Transitioning 3D -> 2D outside `connect_draw` (e.g., inside `on_event`): present an
    /// opaque 2D transition frame on the still-mapped swapchain, mark unmap pending, and let
    /// GTK paint the parent `DrawingArea` before unmapping in `after-paint`.
    Present2DTransitionAndDeferUnmap,
    /// Transitioning 3D -> 2D inside `connect_draw`: keep child mapped until `gdk_window_end_paint`
    /// commits the freshly painted Cairo 2D frame to the parent X11 window, then unmap in `after-paint`.
    DeferUnmapUntilAfterPaint,
    /// Rendering 3D (or GPU 2D): cancel any pending unmap, prepare overlay + 3D cache BEFORE
    /// calling `XMapWindow` if currently unmapped, then map + present atomically.
    PrepareAndPresent3D { needs_map_before_present: bool },
}

impl GpuSurfaceMapLifecycle {
    pub(crate) fn plan_frame(
        &mut self,
        want_gpu_surface: bool,
        in_live_gtk_draw: bool,
    ) -> GpuSurfaceTransitionAction {
        if !want_gpu_surface {
            if !self.mapped {
                self.pending_unmap_after_cairo_draw = false;
                self.transition_overlay_presented = false;
                return GpuSurfaceTransitionAction::NoOpUnmapped;
            }
            self.pending_unmap_after_cairo_draw = true;
            if in_live_gtk_draw {
                GpuSurfaceTransitionAction::DeferUnmapUntilAfterPaint
            } else {
                self.transition_overlay_presented = true;
                GpuSurfaceTransitionAction::Present2DTransitionAndDeferUnmap
            }
        } else {
            self.pending_unmap_after_cairo_draw = false;
            self.transition_overlay_presented = false;
            GpuSurfaceTransitionAction::PrepareAndPresent3D {
                needs_map_before_present: !self.mapped,
            }
        }
    }

    /// Commits a deferred `XUnmapWindow` after GTK's `after-paint` signal confirms the parent
    /// `DrawingArea` now holds the painted 2D Cairo frame. Returns `true` when the caller should
    /// execute `XUnmapWindow`.
    pub(crate) fn commit_after_paint_unmap(&mut self) -> bool {
        if self.pending_unmap_after_cairo_draw && self.mapped {
            self.mapped = false;
            self.pending_unmap_after_cairo_draw = false;
            self.transition_overlay_presented = false;
            true
        } else {
            false
        }
    }
}

/// Attempts direct zero-readback GPU swapchain presentation for `list` on the live GTK window,
/// returning structured wall-clock sub-timings (`raster_2d`, `wgpu_3d_submit`, `swapchain_present`).
pub fn try_present_display_list_gpu_timed(
    list: &DisplayList,
    width: f32,
    height: f32,
    overlay_dirty: bool,
    transparent_bg: bool,
    cursor_overlay: crate::CursorOverlay<'_>,
) -> crate::GpuPresentTimings {
    #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
    {
        gtk_gpu_x11::try_present_display_list_timed(
            list,
            width,
            height,
            overlay_dirty,
            transparent_bg,
            cursor_overlay,
        )
    }
    #[cfg(not(all(feature = "wgpu-backend", feature = "xlib")))]
    {
        let _ = (
            list,
            width,
            height,
            overlay_dirty,
            transparent_bg,
            cursor_overlay,
        );
        crate::GpuPresentTimings::default()
    }
}

/// Attempts direct zero-readback GPU swapchain presentation for `list` on the live GTK window.
///
/// Returns `true` when the active native GPU swapchain rendered and presented the 3D viewport plus
/// cached 2D HUD overlay (`ui_overlay_texture`), allowing the caller to skip Cairo window painting.
pub fn try_present_display_list_gpu(
    list: &DisplayList,
    width: f32,
    height: f32,
    overlay_dirty: bool,
    transparent_bg: bool,
    cursor_overlay: crate::CursorOverlay<'_>,
) -> bool {
    try_present_display_list_gpu_timed(
        list,
        width,
        height,
        overlay_dirty,
        transparent_bg,
        cursor_overlay,
    )
    .presented
}

/// Immediately re-presents the currently mapped 3D scene and cached 2D overlay on the live GPU
/// swapchain, returning structured wall-clock sub-timings.
pub fn gtk_present_active_gpu_surface_now_timed() -> crate::GpuPresentTimings {
    #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
    {
        gtk_gpu_x11::present_active_now_timed()
    }
    #[cfg(not(all(feature = "wgpu-backend", feature = "xlib")))]
    {
        crate::GpuPresentTimings::default()
    }
}

/// Immediately re-presents the currently mapped 3D scene and cached 2D overlay on the live GPU
/// swapchain without invoking GTK's Cairo draw pass or waiting for GDK's VSync frame clock.
pub fn gtk_present_active_gpu_surface_now() -> bool {
    gtk_present_active_gpu_surface_now_timed().presented
}

/// Returns `true` when the live GTK window currently has a mapped zero-readback GPU swapchain.
pub fn gtk_gpu_surface_is_active() -> bool {
    #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
    {
        gtk_gpu_x11::is_active()
    }
    #[cfg(not(all(feature = "wgpu-backend", feature = "xlib")))]
    {
        false
    }
}

/// Returns the non-zero physical GTK key event sequence ID while inside a `key_press_event`
/// handler, or `0` outside physical key event dispatch.
pub fn gtk_current_physical_key_event_id() -> u64 {
    ACTIVE_PHYSICAL_KEY_EVENT_ID.with(|c| c.get())
}

/// Returns the OS keyboard-layout-resolved printable Unicode character for the active GTK
/// `key_press_event` (e.g. `Some(';')` when `Shift+,` produces `;` on a Turkish/European layout),
/// or `None` for non-printable keys or outside `key_press_event` dispatch.
pub fn gtk_current_physical_key_char() -> Option<char> {
    ACTIVE_PHYSICAL_KEY_CHAR.with(|c| c.get())
}

/// Dynamically updates the active GTK window swapchain presentation mode (for example, switching
/// to `PresentMode::Mailbox` while a text input or code editor is focused).
pub fn gtk_set_present_mode(mode: crate::surface::PresentMode) {
    ACTIVE_PRESENT_MODE.with(|m| m.set(mode));
    #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
    {
        let _ = gtk_gpu_x11::set_present_mode(mode);
    }
}

/// Returns `Some(true)` if the active GTK GPU swapchain is running in a VSync-blocking present
/// mode (`Fifo` / `FifoRelaxed`), `Some(false)` if running uncapped (`Immediate` / `Mailbox` /
/// `AutoNoVsync`), or `None` if no live swapchain is active.
pub fn gtk_active_present_mode_is_vsync() -> Option<bool> {
    #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
    {
        gtk_gpu_x11::active_present_mode_is_vsync()
    }
    #[cfg(not(all(feature = "wgpu-backend", feature = "xlib")))]
    {
        None
    }
}

/// Returns the active 3D MSAA sample count (`1` or `4`) on the live GTK GPU swapchain,
/// or `None` if no live swapchain is active.
pub fn gtk_active_msaa_samples() -> Option<u32> {
    #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
    {
        gtk_gpu_x11::active_msaa_samples()
    }
    #[cfg(not(all(feature = "wgpu-backend", feature = "xlib")))]
    {
        None
    }
}

/// Explicitly destroys all thread-local GTK GPU swapchain and offscreen `wgpu` renderer state.
///
/// Idempotent and safe to call before `gtk::main_quit()` or process exit to prevent `wgpu`
/// resources from being dropped during process TLS teardown (`__call_tls_dtors`).
pub fn gtk_destroy_gpu_state() {
    #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
    gtk_gpu_x11::destroy_active();
    #[cfg(feature = "wgpu-backend")]
    crate::wgpu_surface::clear_thread_wgpu_renderer();
}

/// Enables or disables direct GPU 2D swapchain presentation (`UnifiedGpuCollector` +
/// `GpuStencilClipPipeline` + `Wgpu2DRenderer`) on the GTK live window surface.
///
/// Defaults to `false` (unless `STRATA_GPU_2D=1`/`true`) so desktop GTK keeps Cairo + Pango
/// for 2D/UI while allowing full GPU 2D swapchain presentation to be opted in cleanly.
pub fn gtk_set_gpu_2d_enabled(enabled: bool) {
    GPU_2D_ENABLED.with(|f| f.set(enabled));
}

/// Returns `true` when full GPU 2D swapchain presentation is enabled for GTK live windows.
pub fn gtk_gpu_2d_enabled() -> bool {
    if GPU_2D_ENABLED.with(|f| f.get()) {
        return true;
    }
    static ENV_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENV_ENABLED.get_or_init(|| {
        matches!(
            std::env::var("STRATA_GPU_2D").ok().as_deref(),
            Some("1" | "true" | "TRUE" | "yes" | "on")
        )
    })
}

/// Returns `true` when `STRATA_GTK_CAIRO_2D=1`/`true` forces legacy direct Xlib Cairo
/// presentation for opaque 2D-only GTK views instead of the VSync Vulkan/wgpu swapchain.
#[allow(dead_code)]
pub(super) fn gtk_force_cairo_2d_enabled() -> bool {
    static ENV_DISABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENV_DISABLED.get_or_init(|| {
        matches!(
            std::env::var("STRATA_GTK_CAIRO_2D").ok().as_deref(),
            Some("1" | "true" | "TRUE" | "yes" | "on")
        )
    })
}

/// Determines whether the live primary GTK X11 window should present through the VSync
/// `wgpu`/Vulkan swapchain child window.
///
/// Opaque 2D-only views (`!transparent_bg`) also use the swapchain (rasterized via Cairo+Pango
/// with 64x64 incremental dirty-tile caching) so rapid hover redraws and `Alt+Tab` focus
/// transitions never flicker via un-VSynced Xlib `XCopyArea` repaints, while transparent
/// frameless 2D windows retain native GTK RGBA compositing unless 3D/GPU-2D is active.
#[allow(dead_code)]
pub(crate) fn should_use_gtk_x11_gpu_swapchain(
    has_3d_viewports: bool,
    gpu_2d_enabled: bool,
    transparent_bg: bool,
    force_cairo_2d: bool,
) -> bool {
    has_3d_viewports || gpu_2d_enabled || (!transparent_bg && !force_cairo_2d)
}

thread_local! {
    static LAST_TILE_CACHE_STATS: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
    static LAST_GPU_TELEMETRY: std::cell::Cell<crate::PlatformGpuTelemetry> = const {
        std::cell::Cell::new(crate::PlatformGpuTelemetry {
            gpu_timestamps_supported: false,
            gpu_shadow_pass_us: 0,
            gpu_3d_pass_us: 0,
            gpu_2d_overlay_pass_us: 0,
            scene3d_cache_hits: 0,
            scene3d_cache_misses: 0,
            gpu_memory_bytes: 0,
        })
    };
}

#[allow(dead_code)]
pub(crate) fn record_tile_cache_stats(dirty_tiles: u32, total_tiles: u32) {
    LAST_TILE_CACHE_STATS.with(|cell| cell.set((dirty_tiles, total_tiles)));
}

#[allow(dead_code)]
pub(crate) fn record_gpu_telemetry(telemetry: crate::PlatformGpuTelemetry) {
    LAST_GPU_TELEMETRY.with(|cell| cell.set(telemetry));
}

/// Returns `(tiles_dirty, tiles_total)` from the most recent GTK 64x64 overlay tile pass.
pub fn gtk_last_tile_cache_stats() -> (u32, u32) {
    LAST_TILE_CACHE_STATS.with(|cell| cell.get())
}

/// Returns the most recent GPU pass timing, Scene3D cache, and VRAM telemetry from the live GTK GPU surface.
pub fn gtk_last_gpu_telemetry() -> crate::PlatformGpuTelemetry {
    LAST_GPU_TELEMETRY.with(|cell| cell.get())
}

/// Posts a platform event to the running GTK application event loop from any background thread.
pub fn post_platform_event(event: crate::events::PlatformEvent) {
    let mut opt = Some(event);
    gtk::glib::idle_add(move || {
        use gtk::prelude::*;
        if let Some(ev) = opt.take() {
            let redraw = EVENT_DISPATCH_CALLBACK.with(|cb| {
                if let Some(ref f) = *cb.borrow() {
                    f(ev)
                } else {
                    false
                }
            });
            if redraw {
                DRAWING_AREA_HANDLE.with(|da| {
                    if let Some(ref d) = *da.borrow() {
                        d.queue_draw();
                    }
                });
            }
        }
        gtk::glib::ControlFlow::Break
    });
}
