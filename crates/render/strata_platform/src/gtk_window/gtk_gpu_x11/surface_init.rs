use super::{
    c_void, gdk_x11_display_get_type, gdk_x11_display_get_xdisplay, gdk_x11_window_get_xid, xlib,
    FromGlib, GpuSurfaceMapLifecycle, GtkGpuSurfaceState, NonNull, XShapeCombineRectangles,
};
use gtk::prelude::*;

/// Sets the X11 backing window's background pixmap to `None` (`0`) so X11 never auto-clears
/// the widget surface to a solid background color during expose/resize transitions.
pub(in crate::gtk_window) fn disable_x11_window_background(da: &gtk::DrawingArea) {
    let Some(gdk_win) = da.window() else {
        return;
    };
    let display = da.display();
    let x11_disp_type = unsafe { gtk::glib::Type::from_glib(gdk_x11_display_get_type()) };
    if display.type_() != x11_disp_type {
        return;
    }
    unsafe {
        let xdisplay = gdk_x11_display_get_xdisplay(
            gtk::glib::translate::ToGlibPtr::to_glib_none(&display).0,
        );
        let xid =
            gdk_x11_window_get_xid(gtk::glib::translate::ToGlibPtr::to_glib_none(&gdk_win).0);
        if !xdisplay.is_null() && xid != 0 {
            xlib::XSetWindowBackgroundPixmap(xdisplay, xid, 0);
        }
    }
}

pub(super) fn init_state_from_drawing_area(
    da: &gtk::DrawingArea,
    width: u32,
    height: u32,
    present_mode: crate::surface::PresentMode,
    msaa_samples: u32,
    transparent_bg: bool,
) -> Result<GtkGpuSurfaceState, String> {
    let gdk_win = da
        .window()
        .ok_or_else(|| "GTK drawing area not yet realized".to_string())?;
    let display = da.display();
    let x11_disp_type = unsafe { gtk::glib::Type::from_glib(gdk_x11_display_get_type()) };
    if display.type_() != x11_disp_type {
        return Err("active GDK display is not X11".to_string());
    }

    let xdisplay = unsafe {
        gdk_x11_display_get_xdisplay(gtk::glib::translate::ToGlibPtr::to_glib_none(&display).0)
    };
    let parent_xid = unsafe {
        gdk_x11_window_get_xid(gtk::glib::translate::ToGlibPtr::to_glib_none(&gdk_win).0)
    };
    if xdisplay.is_null() || parent_xid == 0 {
        return Err("invalid X11 display or parent window handle".to_string());
    }

    let w = width.max(1);
    let h = height.max(1);
    let (child_xid, screen, visual_id) = unsafe {
        let mut attrs: xlib::XWindowAttributes = std::mem::zeroed();
        xlib::XGetWindowAttributes(xdisplay, parent_xid, &mut attrs);
        let child = xlib::XCreateSimpleWindow(xdisplay, parent_xid, 0, 0, w, h, 0, 0, 0);
        // Set background pixmap to None (0) so XMapWindow/XResizeWindow never auto-clears
        // the child window to black before Vulkan presents the first swapchain frame.
        xlib::XSetWindowBackgroundPixmap(xdisplay, child, 0);
        // Zero event mask and empty input shape let all pointer/cursor events stay cleanly on GTK DrawingArea.
        xlib::XSelectInput(xdisplay, child, 0);
        XShapeCombineRectangles(xdisplay, child, 2, 0, 0, std::ptr::null(), 0, 0, 0);
        // Keep child unmapped until overlay upload + initial 3D render are ready so the
        // parent GTK 2D frame stays intact with zero black/uninitialized flash.
        xlib::XSync(xdisplay, 0);
        let scr = xlib::XDefaultScreen(xdisplay);
        let vid = if !attrs.visual.is_null() {
            (*attrs.visual).visualid
        } else {
            0
        };
        (child, scr, vid)
    };

    let mut win_handle = raw_window_handle::XlibWindowHandle::new(child_xid);
    win_handle.visual_id = visual_id;
    let disp_handle = raw_window_handle::XlibDisplayHandle::new(
        NonNull::new(xdisplay as *mut c_void),
        screen,
    );

    let presenter = unsafe {
        crate::wgpu_surface::WgpuWindowPresenter::from_raw_handles_with_transparency(
            raw_window_handle::RawWindowHandle::Xlib(win_handle),
            raw_window_handle::RawDisplayHandle::Xlib(disp_handle),
            w,
            h,
            present_mode,
            transparent_bg,
        )
    };
    let mut presenter = match presenter {
        Ok(p) => p,
        Err(e) => {
            unsafe {
                xlib::XDestroyWindow(xdisplay, child_xid);
                xlib::XFlush(xdisplay);
            }
            return Err(e);
        }
    };
    let active_msaa = presenter.set_msaa_samples(msaa_samples);
    presenter.set_backdrop_blur_mode(super::super::ACTIVE_BACKDROP_BLUR_MODE.with(|m| m.get()));

    if super::super::gtk_perf_logging_enabled() {
        eprintln!(
            "[perf] wgpu direct X11 swapchain ready ({}x{}, requested={:?}, active={:?}, alpha={:?}, msaa={}x)",
            w,
            h,
            present_mode,
            presenter.active_wgpu_present_mode(),
            presenter.active_wgpu_alpha_mode(),
            active_msaa
        );
    }

    Ok(GtkGpuSurfaceState {
        xdisplay,
        child_xid,
        presenter,
        width: w,
        height: h,
        lifecycle: GpuSurfaceMapLifecycle::default(),
        overlay_uploaded: false,
        last_transparent_bg: transparent_bg,
        last_punch_viewport_hole: false,
        last_overlay_hash: None,
        overlay_surface: None,
        tile_cols: 0,
        tile_rows: 0,
        last_tile_hashes: Vec::new(),
        new_tile_hashes: Vec::new(),
        dirty_tile_bits: Vec::new(),
        dirty_upload_rects: Vec::new(),
        upload_scratch: Vec::new(),
        last_viewports: Vec::new(),
        last_mcp_cursor_rect: None,
    })
}

#[inline]
pub(super) fn rects_approx_eq(a: strata_layout::Rect, b: strata_layout::Rect) -> bool {
    (a.x - b.x).abs() <= 0.5
        && (a.y - b.y).abs() <= 0.5
        && (a.width - b.width).abs() <= 0.5
        && (a.height - b.height).abs() <= 0.5
}

#[inline]
pub(super) fn rect_overlaps_f64(
    ax1: f64,
    ay1: f64,
    ax2: f64,
    ay2: f64,
    bx1: f64,
    by1: f64,
    bx2: f64,
    by2: f64,
) -> bool {
    ax1 < bx2 && ax2 > bx1 && ay1 < by2 && ay2 > by1
}
