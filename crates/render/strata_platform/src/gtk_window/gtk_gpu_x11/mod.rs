mod hash;
mod overlay_upload;
mod present;
mod scroll_blit;
mod surface_init;

#[cfg(test)]
#[path = "tests.rs"]
mod tile_cache_tests;

use super::{GpuSurfaceMapLifecycle, GpuSurfaceTransitionAction};
use gtk::glib::translate::FromGlib;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;
use strata_render::compositor::{DisplayList, DrawCommand};
use strata_render::scene3d::Scene3D;
use x11::xlib;

#[cfg(test)]
pub(super) use hash::hash_single_draw_command;
pub(super) use hash::compute_overlay_tile_hashes;
pub(super) use surface_init::{disable_x11_window_background};
pub(super) use scroll_blit::{validate_scroll_blit_in_display_list, apply_cairo_scroll_blit, mark_damage_rects_in_tile_grid, expand_dirty_tiles_for_backdrop_filters};
pub(super) use present::{try_present_display_list_timed, has_pending_unmap, schedule_post_paint_unmap, present_active_now_timed, try_capture_from_cached_overlay, is_active, active_present_mode_is_vsync, set_present_mode, active_msaa_samples, resize_active, destroy_active};
use surface_init::{init_state_from_drawing_area, rects_approx_eq, rect_overlaps_f64};
use overlay_upload::{rasterize_and_upload_overlay};

#[link(name = "gdk-3")]
extern "C" {
    fn gdk_x11_display_get_type() -> gtk::glib::ffi::GType;
    fn gdk_x11_window_get_xid(window: *mut gtk::gdk::ffi::GdkWindow) -> libc::c_ulong;
    fn gdk_x11_display_get_xdisplay(
        display: *mut gtk::gdk::ffi::GdkDisplay,
    ) -> *mut xlib::Display;
}

#[link(name = "Xext")]
extern "C" {
    fn XShapeCombineRectangles(
        display: *mut xlib::Display,
        dest: xlib::Window,
        dest_kind: libc::c_int,
        x_off: libc::c_int,
        y_off: libc::c_int,
        rectangles: *const c_void,
        n_rects: libc::c_int,
        op: libc::c_int,
        ordering: libc::c_int,
    );
}

pub(super) const OVERLAY_TILE_PX: usize = 64;

pub(super) struct GtkGpuSurfaceState {
    pub(super) xdisplay: *mut xlib::Display,
    pub(super) child_xid: xlib::Window,
    pub(super) presenter: crate::wgpu_surface::WgpuWindowPresenter,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) lifecycle: GpuSurfaceMapLifecycle,
    pub(super) overlay_uploaded: bool,
    pub(super) last_transparent_bg: bool,
    pub(super) last_punch_viewport_hole: bool,
    pub(super) last_overlay_hash: Option<u64>,
    pub(super) overlay_surface: Option<(u32, u32, cairo::ImageSurface)>,
    pub(super) tile_cols: usize,
    pub(super) tile_rows: usize,
    pub(super) last_tile_hashes: Vec<u64>,
    pub(super) new_tile_hashes: Vec<u64>,
    pub(super) dirty_tile_bits: Vec<u64>,
    pub(super) dirty_upload_rects: Vec<(u32, u32, u32, u32)>,
    pub(super) upload_scratch: Vec<u8>,
    pub(super) last_viewports: Vec<([f32; 4], Arc<Scene3D>)>,
    pub(super) last_mcp_cursor_rect: Option<strata_layout::Rect>,
}

impl GtkGpuSurfaceState {
    pub(super) fn set_mapped(&mut self, want_mapped: bool) {
        if self.lifecycle.mapped == want_mapped {
            return;
        }
        unsafe {
            if want_mapped {
                xlib::XMapWindow(self.xdisplay, self.child_xid);
                // Sync so the X server completes child map before Vulkan swapchain present.
                xlib::XSync(self.xdisplay, 0);
            } else {
                // Sync so pending parent DrawingArea Cairo blits land on the X server first.
                xlib::XSync(self.xdisplay, 0);
                xlib::XUnmapWindow(self.xdisplay, self.child_xid);
                xlib::XFlush(self.xdisplay);
            }
        }
        self.lifecycle.mapped = want_mapped;
        if !want_mapped {
            self.lifecycle.pending_unmap_after_cairo_draw = false;
            self.lifecycle.transition_overlay_presented = false;
        }
    }

    pub(super) fn resize(&mut self, w: u32, h: u32) {
        let w = w.max(1);
        let h = h.max(1);
        if self.width == w && self.height == h {
            return;
        }
        unsafe {
            xlib::XResizeWindow(self.xdisplay, self.child_xid, w, h);
            xlib::XSync(self.xdisplay, 0);
        }
        self.width = w;
        self.height = h;
        self.presenter.resize(w, h);
        self.overlay_uploaded = false;
        self.last_overlay_hash = None;
        self.overlay_surface = None;
        self.tile_cols = 0;
        self.tile_rows = 0;
        self.last_tile_hashes.clear();
        self.last_viewports.clear();
        self.last_mcp_cursor_rect = None;
    }

    pub(super) fn destroy(self) {
        let xdisplay = self.xdisplay;
        let child_xid = self.child_xid;
        // Drop wgpu::Surface before destroying the underlying X11 child window.
        drop(self.presenter);
        unsafe {
            xlib::XDestroyWindow(xdisplay, child_xid);
            xlib::XFlush(xdisplay);
        }
    }
}

thread_local! {
    pub(super) static GPU_SURFACE_STATE: std::cell::RefCell<Option<GtkGpuSurfaceState>> =
        const { std::cell::RefCell::new(None) };
    pub(super) static GPU_SURFACE_INIT_FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static POST_PAINT_UNMAP_SCHEDULED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
