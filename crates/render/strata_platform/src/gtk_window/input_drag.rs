use super::{
    active_or_primary_window_id, gtk_destroy_gpu_state, set_active_gtk_window, CURRENT_GTK_WINDOW,
    DRAWING_AREA_HANDLE, IS_MAXIMIZED_TRACKER, IS_WINDOW_DOCKED, WINDOW_NORMAL_GEOMETRY,
    WINDOW_REGISTRY,
};

#[derive(Clone, Copy, Debug)]
pub(super) struct WindowDragState {
    pub(super) start_root_x: f64,
    pub(super) start_root_y: f64,
    pub(super) start_win_x: i32,
    pub(super) start_win_y: i32,
    pub(super) active: bool,
}

thread_local! {
    /// Root-relative position, button and timestamp of the latest button press, as required by
    /// `gtk_window_begin_move_drag`.
    pub(super) static LAST_PRESS: std::cell::Cell<(f64, f64, u32, u32)> = const { std::cell::Cell::new((0.0, 0.0, 1, 0)) };

    /// Fallback window drag state for environments where the native window manager does not capture pointer grabs.
    pub(super) static DRAG_STATE: std::cell::Cell<Option<WindowDragState>> = const { std::cell::Cell::new(None) };

    /// Active keyboard modifiers tracked from input events.
    pub(super) static CURRENT_MODIFIERS: std::cell::Cell<crate::events::Modifiers> = const {
        std::cell::Cell::new(crate::events::Modifiers {
            shift: false,
            ctrl: false,
            alt: false,
            meta: false,
        })
    };
}

/// Returns the currently active keyboard modifier flags.
pub fn gtk_current_modifiers() -> crate::events::Modifiers {
    CURRENT_MODIFIERS.with(|m| m.get())
}

/// Starts a window-manager move for a specific window. When maximized, the window is first
/// restored and repositioned so the pointer keeps its proportional place on the title strip.
pub fn gtk_begin_window_drag_by_id(id: crate::window::WindowId, fraction_x: f32, local_y: f32) {
    let (rx, ry, button, time) = LAST_PRESS.with(|p| p.get());
    if let Some(slot) = WINDOW_REGISTRY.with(|r| r.borrow().get(&id).cloned()) {
        if slot.is_docked {
            return;
        }
        use gtk::prelude::*;
        set_active_gtk_window(id);
        let win = &slot.window;
        let is_max = win.is_maximized() || slot.is_maximized.get();
        if is_max {
            let (normal_w, normal_h) = {
                let (_, _, gw, gh) = slot.normal_geometry.get();
                let (dw, dh) = win.default_size();
                (if dw > 0 { dw } else { gw }, if dh > 0 { dh } else { gh })
            };
            win.unmaximize();
            slot.is_maximized.set(false);
            IS_MAXIMIZED_TRACKER.with(|t| t.set(false));
            win.resize(normal_w, normal_h);
            let new_x = (rx - fraction_x as f64 * normal_w as f64) as i32;
            let new_y = (ry - local_y as f64) as i32;
            win.move_(new_x, new_y.max(0));
        }
        win.begin_move_drag(button as i32, rx as i32, ry as i32, time);
        let (wx, wy) = win.position();
        DRAG_STATE.with(|d| {
            d.set(Some(WindowDragState {
                start_root_x: rx,
                start_root_y: ry,
                start_win_x: wx,
                start_win_y: wy,
                active: true,
            }));
        });
        return;
    }
    if IS_WINDOW_DOCKED.with(|d| d.get()) {
        return;
    }
    CURRENT_GTK_WINDOW.with(|w| {
        use gtk::prelude::*;
        if let Some(win) = w.borrow().as_ref() {
            let is_max = win.is_maximized() || IS_MAXIMIZED_TRACKER.with(|t| t.get());
            if is_max {
                let (normal_w, normal_h) = {
                    let (_, _, gw, gh) = WINDOW_NORMAL_GEOMETRY.with(|g| g.get());
                    let (dw, dh) = win.default_size();
                    (if dw > 0 { dw } else { gw }, if dh > 0 { dh } else { gh })
                };
                win.unmaximize();
                IS_MAXIMIZED_TRACKER.with(|t| t.set(false));
                win.resize(normal_w, normal_h);
                let new_x = (rx - fraction_x as f64 * normal_w as f64) as i32;
                let new_y = (ry - local_y as f64) as i32;
                win.move_(new_x, new_y.max(0));
            }
            win.begin_move_drag(button as i32, rx as i32, ry as i32, time);
            let (wx, wy) = win.position();
            DRAG_STATE.with(|d| {
                d.set(Some(WindowDragState {
                    start_root_x: rx,
                    start_root_y: ry,
                    start_win_x: wx,
                    start_win_y: wy,
                    active: true,
                }));
            });
        }
    });
}

/// Starts a window-manager move for the current press. When the window is maximized it is first
/// restored and repositioned so the pointer keeps its proportional place on the title strip.
pub fn gtk_begin_window_drag(fraction_x: f32, local_y: f32) {
    let id = active_or_primary_window_id().unwrap_or(crate::window::WindowId::PRIMARY);
    gtk_begin_window_drag_by_id(id, fraction_x, local_y);
}

/// Computes the next manual window drag position when active and left-button is held,
/// clearing stale `DRAG_STATE` when a WM move grab consumed the release event.
pub(super) fn step_window_drag_motion(
    button1_held: bool,
    is_docked: bool,
    root_x: f64,
    root_y: f64,
) -> Option<(i32, i32)> {
    DRAG_STATE.with(|d| {
        let ds = d.get()?;
        if !button1_held || is_docked {
            d.set(None);
            return None;
        }
        if ds.active {
            let dx = (root_x - ds.start_root_x) as i32;
            let dy = (root_y - ds.start_root_y) as i32;
            Some((ds.start_win_x + dx, (ds.start_win_y + dy).max(0)))
        } else {
            None
        }
    })
}

thread_local! {
    pub(super) static IS_CLOSING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static LAST_SCROLL_POINTER_POS: std::cell::Cell<Option<(f32, f32)>> =
        const { std::cell::Cell::new(None) };
    /// Set to `true` when the active GTK scroll event originates from a continuous/high-res
    /// input source (touchpad, touchscreen, trackpoint, or fractional high-res wheel).
    pub(super) static LAST_SCROLL_IS_CONTINUOUS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Optional pixel-exact scroll blit hint for the upcoming Cairo overlay upload.
    pub(super) static PENDING_SCROLL_BLIT: std::cell::Cell<Option<strata_render::compositor::ScrollBlitHint>> =
        const { std::cell::Cell::new(None) };
    /// Set to `true` whenever `gtk_gpu_x11` presents a hardware VSync (`Fifo` / `FifoRelaxed`)
    /// frame during the current event/tick. Cleared immediately before the next `AnimationTick`.
    pub(super) static CURR_TICK_VSYNC_PRESENTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Snapshot of whether the immediately preceding tick presented a hardware VSync frame.
    pub(super) static PREV_TICK_VSYNC_PRESENTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Latched when `gdk::FrameClock` empirically ticks significantly slower than the monitor's
    /// native refresh interval (e.g., X11 `GdkFrameClockIdle` falling back to 60 Hz on 144 Hz).
    pub(super) static FRAME_CLOCK_EMPIRICAL_SLOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Returns `true` when the immediately preceding tick presented a hardware VSync (`Fifo` /
/// `FifoRelaxed`) swapchain frame, allowing VSync-paced animation loops to stay locked to
/// hardware VBlank without 60 Hz `GdkFrameClockIdle` throttling or 1 ms timer rounding jitter.
pub fn gtk_prev_tick_vsync_presented() -> bool {
    PREV_TICK_VSYNC_PRESENTED.with(|v| v.get())
}

/// Returns `true` only when `gdk::FrameClock`'s reported refresh interval matches the monitor's
/// native refresh interval (within 15% tolerance).
///
/// Rejects `GdkFrameClockIdle`'s hardcoded 60 Hz (`16667 us`) fallback on high-refresh X11
/// displays (e.g., 144 Hz = `6944 us`), preventing `da.add_tick_callback` from capping smooth
/// animations and 3D camera glides to 60 FPS.
#[inline]
pub(super) fn gdk_frame_clock_matches_monitor_refresh(
    clock_refresh_us: i64,
    primary_refresh: std::time::Duration,
) -> bool {
    if clock_refresh_us <= 0 {
        return false;
    }
    let primary_us = primary_refresh.as_micros() as f64;
    if primary_us <= 0.0 {
        return false;
    }
    (clock_refresh_us as f64) <= primary_us * 1.15
}

/// Returns `true` when continuous hardware VSync (`Fifo` / `FifoRelaxed`) presentation should
/// self-pace the next animation tick via `idle_add_local_full` so Vulkan VBlank drives exact
/// native refresh cadence with zero idle spin once frames become `Unchanged`.
#[inline]
pub(super) fn should_use_vsync_idle_pacing(
    delay: std::time::Duration,
    primary_refresh: std::time::Duration,
    last_tick_vsync_presented: bool,
    active_vsync: bool,
) -> bool {
    last_tick_vsync_presented
        && active_vsync
        && delay <= primary_refresh.saturating_add(std::time::Duration::from_millis(1))
}

/// Returns and clears the pointer `(x, y)` recorded directly from the active GTK scroll event,
/// enabling `PlatformEvent::Scroll` consumers to update `last_mouse_pos` without dispatching a
/// synthetic `PlatformEvent::MouseMove`.
pub fn gtk_take_scroll_pointer_pos() -> Option<(f32, f32)> {
    LAST_SCROLL_POINTER_POS.with(|p| p.take())
}

/// Returns and clears whether the active GTK scroll event originated from a continuous or
/// high-resolution input device (touchpad, touchscreen, trackpoint, or fractional high-res wheel)
/// that should track 1:1 on VSync rather than routing through the discrete wheel spring.
pub fn gtk_take_scroll_is_continuous() -> bool {
    LAST_SCROLL_IS_CONTINUOUS.with(|c| c.replace(false))
}

/// Supplies an optional pixel-exact scroll blit hint for the upcoming GTK/Cairo overlay upload.
pub fn gtk_set_pending_scroll_blit(hint: Option<strata_render::compositor::ScrollBlitHint>) {
    PENDING_SCROLL_BLIT.with(|b| b.set(hint));
}

/// Returns true if the native GTK window is in the process of closing.
pub fn gtk_is_closing() -> bool {
    IS_CLOSING.with(|c| c.get())
}

/// Closes a specific native GTK desktop window cleanly.
///
/// If other Strata windows are still open, only this window is closed and the application
/// event loop keeps running; if this was the last live window, `gtk::main_quit()` is invoked.
pub fn gtk_close_window(id: crate::window::WindowId) {
    let slot_opt = WINDOW_REGISTRY.with(|r| r.borrow().get(&id).cloned());
    if let Some(slot) = slot_opt {
        use gtk::prelude::*;
        slot.is_closing.set(true);
        // The session-wide closing flag gates rebuild/present work in the runtime; raise it
        // immediately only when this is the last live window so teardown races are avoided.
        if WINDOW_REGISTRY.with(|r| r.borrow().len()) <= 1 {
            IS_CLOSING.with(|c| c.set(true));
        }
        if id == crate::window::WindowId::PRIMARY {
            gtk_destroy_gpu_state();
        }
        // Defer `win.close()` to idle when called inside a GTK event handler so we never
        // drop a `RefCell` closure while it is currently executing on the stack.
        let win = slot.window.clone();
        let _ = gtk::glib::idle_add_local_once(move || {
            win.close();
        });
        return;
    }
    IS_CLOSING.with(|c| c.set(true));
    gtk_destroy_gpu_state();
    let win = CURRENT_GTK_WINDOW.with(|w| w.borrow().clone());
    if let Some(win) = win {
        use gtk::prelude::*;
        win.close();
    }
    gtk::main_quit();
}

/// Closes the current active native GTK desktop window.
pub fn gtk_close() {
    if let Some(id) = active_or_primary_window_id() {
        gtk_close_window(id);
    } else {
        IS_CLOSING.with(|c| c.set(true));
        gtk_destroy_gpu_state();
        let win = CURRENT_GTK_WINDOW.with(|w| w.borrow().clone());
        if let Some(win) = win {
            use gtk::prelude::*;
            win.close();
        }
        gtk::main_quit();
    }
}

/// Reads current system clipboard text content via GTK.
///
/// Returns `None` when GTK has not been initialized (headless tests, worker
/// threads, or non-GUI processes); GTK's clipboard API panics in that state.
pub fn gtk_get_clipboard_text() -> Option<String> {
    if !gtk::is_initialized() || !gtk::is_initialized_main_thread() {
        return None;
    }
    let clip = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
    clip.wait_for_text().map(|s| s.to_string())
}

/// Sets current system clipboard text content via GTK.
///
/// No-op when GTK has not been initialized (headless tests, worker threads, or
/// non-GUI processes); GTK's clipboard API panics in that state.
pub fn gtk_set_clipboard_text(text: &str) {
    if !gtk::is_initialized() || !gtk::is_initialized_main_thread() {
        return;
    }
    let clip = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
    clip.set_text(text);
}

thread_local! {
    pub(super) static CURRENT_CURSOR: std::cell::Cell<Option<crate::window::CursorIcon>> = const { std::cell::Cell::new(None) };
    pub(super) static PENDING_CURSOR_WARP: std::cell::Cell<Option<(f64, f64)>> = const { std::cell::Cell::new(None) };
}

/// Warps the OS pointer to window-local coordinates `(x, y)` on the active GTK window
/// and marks the target position so the resulting synthetic motion event is filtered.
pub fn gtk_warp_cursor(x: f64, y: f64) {
    PENDING_CURSOR_WARP.with(|w| w.set(Some((x, y))));
    if !gtk::is_initialized() || !gtk::is_initialized_main_thread() {
        return;
    }
    CURRENT_GTK_WINDOW.with(|w| {
        use gtk::prelude::*;
        if let Some(win) = w.borrow().as_ref() {
            if let Some(gdk_win) = win.window() {
                let display = gdk_win.display();
                if let Some(seat) = display.default_seat() {
                    if let Some(pointer) = seat.pointer() {
                        let screen = gdk_win.screen();
                        let (_, origin_x, origin_y) = gdk_win.origin();
                        let target_root_x = origin_x + x.round() as i32;
                        let target_root_y = origin_y + y.round() as i32;
                        pointer.warp(&screen, target_root_x, target_root_y);
                    }
                }
            }
        }
    });
}

/// Alias for [`gtk_warp_cursor`].
pub fn set_cursor_position(x: f64, y: f64) {
    gtk_warp_cursor(x, y);
}

/// Alias for [`gtk_warp_cursor`].
pub fn warp_cursor(x: f64, y: f64) {
    gtk_warp_cursor(x, y);
}

/// Sets the current mouse cursor icon on the active native GTK window.
pub fn gtk_set_cursor(cursor_icon: crate::window::CursorIcon) {
    if CURRENT_CURSOR.with(|c| c.get()) == Some(cursor_icon) {
        return;
    }

    CURRENT_GTK_WINDOW.with(|w| {
        use gtk::prelude::*;
        if let Some(win) = w.borrow().as_ref() {
            if let Some(gdk_win) = win.window() {
                let display = win.display();
                let cursor = match cursor_icon {
                    crate::window::CursorIcon::Pointer => {
                        gtk::gdk::Cursor::from_name(&display, "pointer").or_else(|| {
                            gtk::gdk::Cursor::for_display(&display, gtk::gdk::CursorType::Hand2)
                        })
                    }
                    crate::window::CursorIcon::Text => {
                        gtk::gdk::Cursor::from_name(&display, "text").or_else(|| {
                            gtk::gdk::Cursor::for_display(&display, gtk::gdk::CursorType::Xterm)
                        })
                    }
                    crate::window::CursorIcon::Crosshair => {
                        gtk::gdk::Cursor::from_name(&display, "crosshair").or_else(|| {
                            gtk::gdk::Cursor::for_display(&display, gtk::gdk::CursorType::Crosshair)
                        })
                    }
                    crate::window::CursorIcon::Move => {
                        gtk::gdk::Cursor::from_name(&display, "move").or_else(|| {
                            gtk::gdk::Cursor::for_display(&display, gtk::gdk::CursorType::Fleur)
                        })
                    }
                    crate::window::CursorIcon::NotAllowed => {
                        gtk::gdk::Cursor::from_name(&display, "not-allowed").or_else(|| {
                            gtk::gdk::Cursor::for_display(&display, gtk::gdk::CursorType::Circle)
                        })
                    }
                    crate::window::CursorIcon::Wait => {
                        gtk::gdk::Cursor::from_name(&display, "wait").or_else(|| {
                            gtk::gdk::Cursor::for_display(&display, gtk::gdk::CursorType::Watch)
                        })
                    }
                    crate::window::CursorIcon::Grab => {
                        gtk::gdk::Cursor::from_name(&display, "grab").or_else(|| {
                            gtk::gdk::Cursor::for_display(&display, gtk::gdk::CursorType::Hand1)
                        })
                    }
                    crate::window::CursorIcon::Grabbing => {
                        gtk::gdk::Cursor::from_name(&display, "grabbing").or_else(|| {
                            gtk::gdk::Cursor::for_display(&display, gtk::gdk::CursorType::Hand1)
                        })
                    }
                    crate::window::CursorIcon::ColResize => {
                        gtk::gdk::Cursor::from_name(&display, "col-resize").or_else(|| {
                            gtk::gdk::Cursor::for_display(
                                &display,
                                gtk::gdk::CursorType::SbHDoubleArrow,
                            )
                        })
                    }
                    crate::window::CursorIcon::RowResize => {
                        gtk::gdk::Cursor::from_name(&display, "row-resize").or_else(|| {
                            gtk::gdk::Cursor::for_display(
                                &display,
                                gtk::gdk::CursorType::SbVDoubleArrow,
                            )
                        })
                    }
                    crate::window::CursorIcon::ResizeN | crate::window::CursorIcon::ResizeS => {
                        gtk::gdk::Cursor::from_name(&display, "ns-resize").or_else(|| {
                            gtk::gdk::Cursor::for_display(
                                &display,
                                gtk::gdk::CursorType::SbVDoubleArrow,
                            )
                        })
                    }
                    crate::window::CursorIcon::ResizeE | crate::window::CursorIcon::ResizeW => {
                        gtk::gdk::Cursor::from_name(&display, "ew-resize").or_else(|| {
                            gtk::gdk::Cursor::for_display(
                                &display,
                                gtk::gdk::CursorType::SbHDoubleArrow,
                            )
                        })
                    }
                    crate::window::CursorIcon::ResizeNw | crate::window::CursorIcon::ResizeSe => {
                        gtk::gdk::Cursor::from_name(&display, "nwse-resize").or_else(|| {
                            gtk::gdk::Cursor::for_display(
                                &display,
                                gtk::gdk::CursorType::TopLeftCorner,
                            )
                        })
                    }
                    crate::window::CursorIcon::ResizeNe | crate::window::CursorIcon::ResizeSw => {
                        gtk::gdk::Cursor::from_name(&display, "nesw-resize").or_else(|| {
                            gtk::gdk::Cursor::for_display(
                                &display,
                                gtk::gdk::CursorType::TopRightCorner,
                            )
                        })
                    }
                    crate::window::CursorIcon::Help => {
                        gtk::gdk::Cursor::from_name(&display, "help").or_else(|| {
                            gtk::gdk::Cursor::for_display(
                                &display,
                                gtk::gdk::CursorType::QuestionArrow,
                            )
                        })
                    }
                    crate::window::CursorIcon::None => {
                        gtk::gdk::Cursor::from_name(&display, "none").or_else(|| {
                            gtk::gdk::Cursor::for_display(
                                &display,
                                gtk::gdk::CursorType::BlankCursor,
                            )
                        })
                    }
                    crate::window::CursorIcon::Default => {
                        gtk::gdk::Cursor::from_name(&display, "default").or_else(|| {
                            gtk::gdk::Cursor::for_display(&display, gtk::gdk::CursorType::LeftPtr)
                        })
                    }
                };
                gdk_win.set_cursor(cursor.as_ref());
                let active_area = active_or_primary_window_id().and_then(|id| {
                    WINDOW_REGISTRY.with(|r| r.borrow().get(&id).map(|s| s.drawing_area.clone()))
                });
                if let Some(area) = active_area {
                    if let Some(da_win) = area.window() {
                        da_win.set_cursor(cursor.as_ref());
                    }
                } else {
                    DRAWING_AREA_HANDLE.with(|da| {
                        if let Some(area) = da.borrow().as_ref() {
                            if let Some(da_win) = area.window() {
                                da_win.set_cursor(cursor.as_ref());
                            }
                        }
                    });
                }
                display.flush();
                CURRENT_CURSOR.with(|c| c.set(Some(cursor_icon)));
            }
        }
    });
}

thread_local! {
    pub(super) static CURRENT_IM_CONTEXT: std::cell::RefCell<Option<gtk::IMMulticontext>> = const { std::cell::RefCell::new(None) };
    pub(super) static IME_SURROUNDING_TEXT: std::cell::RefCell<(String, i32)> = const { std::cell::RefCell::new((String::new(), 0)) };
}

/// Sets the candidate window positioning following the active text caret coordinate.
pub fn gtk_set_ime_cursor_location(x: i32, y: i32, width: i32, height: i32) {
    CURRENT_IM_CONTEXT.with(|im| {
        use gtk::prelude::*;
        if let Some(ctx) = im.borrow().as_ref() {
            let rect = gtk::gdk::Rectangle::new(x, y, width, height);
            ctx.set_cursor_location(&rect);
        }
    });
}

/// Updates the surrounding text buffer and cursor index for context-aware IME prediction.
pub fn gtk_set_ime_surrounding_text(text: &str, cursor_index: i32) {
    IME_SURROUNDING_TEXT.with(|st| {
        *st.borrow_mut() = (text.to_string(), cursor_index);
    });
    CURRENT_IM_CONTEXT.with(|im| {
        use gtk::prelude::*;
        if let Some(ctx) = im.borrow().as_ref() {
            ctx.set_surrounding(text, cursor_index);
        }
    });
}

/// Resets or cancels any active IME composition session.
pub fn gtk_reset_ime() {
    CURRENT_IM_CONTEXT.with(|im| {
        use gtk::prelude::*;
        if let Some(ctx) = im.borrow().as_ref() {
            ctx.reset();
        }
    });
}

/// Maps a GDK keyval name to an internal KeyCode.

/// Hit-tests a 6px resize border/corner zone around a frameless window, returning the
/// corresponding `gdk::WindowEdge` and directional resize `CursorIcon`.
pub fn frameless_resize_edge(
    x: f64,
    y: f64,
    width: i32,
    height: i32,
) -> Option<(gtk::gdk::WindowEdge, crate::window::CursorIcon)> {
    const BORDER: f64 = 6.0;
    if width <= 0 || height <= 0 {
        return None;
    }
    let w = width as f64;
    let h = height as f64;
    let left = x < BORDER;
    let right = x >= w - BORDER;
    let top = y < BORDER;
    let bottom = y >= h - BORDER;

    match (left, right, top, bottom) {
        (true, _, true, _) => Some((
            gtk::gdk::WindowEdge::NorthWest,
            crate::window::CursorIcon::ResizeNw,
        )),
        (_, true, true, _) => Some((
            gtk::gdk::WindowEdge::NorthEast,
            crate::window::CursorIcon::ResizeNe,
        )),
        (true, _, _, true) => Some((
            gtk::gdk::WindowEdge::SouthWest,
            crate::window::CursorIcon::ResizeSw,
        )),
        (_, true, _, true) => Some((
            gtk::gdk::WindowEdge::SouthEast,
            crate::window::CursorIcon::ResizeSe,
        )),
        (true, _, _, _) => Some((
            gtk::gdk::WindowEdge::West,
            crate::window::CursorIcon::ResizeW,
        )),
        (_, true, _, _) => Some((
            gtk::gdk::WindowEdge::East,
            crate::window::CursorIcon::ResizeE,
        )),
        (_, _, true, _) => Some((
            gtk::gdk::WindowEdge::North,
            crate::window::CursorIcon::ResizeN,
        )),
        (_, _, _, true) => Some((
            gtk::gdk::WindowEdge::South,
            crate::window::CursorIcon::ResizeS,
        )),
        _ => None,
    }
}
