use super::{CURRENT_CURSOR, CURRENT_IM_CONTEXT};

#[derive(Clone)]
pub(super) struct GtkWindowSlot {
    pub(super) window: gtk::Window,
    pub(super) drawing_area: gtk::DrawingArea,
    pub(super) im_context: Option<gtk::IMMulticontext>,
    pub(super) is_maximized: std::rc::Rc<std::cell::Cell<bool>>,
    pub(super) is_fullscreen: std::rc::Rc<std::cell::Cell<bool>>,
    pub(super) is_docked: bool,
    pub(super) normal_geometry: std::rc::Rc<std::cell::Cell<(i32, i32, i32, i32)>>,
    pub(super) is_closing: std::rc::Rc<std::cell::Cell<bool>>,
    pub(super) notify_dirty: Option<std::rc::Rc<dyn Fn()>>,
}

thread_local! {
    pub(super) static CURRENT_GTK_WINDOW: std::cell::RefCell<Option<gtk::Window>> = const { std::cell::RefCell::new(None) };
    pub(super) static IS_MAXIMIZED_TRACKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static IS_WINDOW_DOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static WINDOW_NORMAL_GEOMETRY: std::cell::Cell<(i32, i32, i32, i32)> = const { std::cell::Cell::new((100, 100, 1280, 800)) };
    pub(super) static WINDOW_REGISTRY: std::cell::RefCell<std::collections::HashMap<crate::window::WindowId, GtkWindowSlot>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    pub(super) static ACTIVE_WINDOW_ID: std::cell::Cell<Option<crate::window::WindowId>> =
        const { std::cell::Cell::new(None) };
    pub(super) static NEXT_WINDOW_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(2) };
}

pub(super) fn alloc_secondary_window_id() -> crate::window::WindowId {
    NEXT_WINDOW_ID.with(|n| {
        let id = n.get().max(2);
        n.set(id.wrapping_add(1).max(2));
        crate::window::WindowId(id)
    })
}

pub(super) fn set_active_gtk_window(id: crate::window::WindowId) {
    if ACTIVE_WINDOW_ID.with(|a| a.get()) == Some(id)
        && WINDOW_REGISTRY.with(|r| r.borrow().contains_key(&id))
    {
        return;
    }
    let slot_opt = WINDOW_REGISTRY.with(|r| r.borrow().get(&id).cloned());
    if let Some(slot) = slot_opt {
        ACTIVE_WINDOW_ID.with(|a| a.set(Some(id)));
        // The cursor shape is tracked per active window; force the next request to apply.
        CURRENT_CURSOR.with(|c| c.set(None));
        CURRENT_GTK_WINDOW.with(|w| *w.borrow_mut() = Some(slot.window.clone()));
        IS_MAXIMIZED_TRACKER.with(|t| t.set(slot.is_maximized.get()));
        IS_WINDOW_DOCKED.with(|d| d.set(slot.is_docked));
        WINDOW_NORMAL_GEOMETRY.with(|g| g.set(slot.normal_geometry.get()));
        if let Some(im) = slot.im_context {
            CURRENT_IM_CONTEXT.with(|c| *c.borrow_mut() = Some(im));
        }
    }
}

pub(super) fn active_or_primary_window_id() -> Option<crate::window::WindowId> {
    if let Some(id) = ACTIVE_WINDOW_ID.with(|a| a.get()) {
        if WINDOW_REGISTRY.with(|r| r.borrow().contains_key(&id)) {
            return Some(id);
        }
    }
    WINDOW_REGISTRY.with(|r| r.borrow().keys().next().copied())
}

/// Returns the number of currently live GTK windows managed by Strata.
pub fn gtk_live_window_count() -> usize {
    WINDOW_REGISTRY.with(|r| r.borrow().len())
}

/// Returns the currently active (focused or last-interacted) GTK [`WindowId`], if any.
pub fn gtk_active_window_id() -> Option<crate::window::WindowId> {
    active_or_primary_window_id()
}

/// Registers the GTK window used by the global window-control helpers.
///
/// `launch_gtk_window` calls this for the window it creates. Embedders that
/// build their own `gtk::Window` can call it so `gtk_toggle_maximize`,
/// `gtk_minimize`, and `gtk_focus_window` operate on that window. It must be
/// called on the GTK main thread.
#[doc(hidden)]
pub fn gtk_register_window(window: gtk::Window) {
    CURRENT_GTK_WINDOW.with(|cell| {
        *cell.borrow_mut() = Some(window);
    });
}

/// Updates the OS title bar text for a specific GTK window.
pub fn gtk_set_window_title(id: crate::window::WindowId, title: &str) {
    use gtk::prelude::*;
    if let Some(slot) = WINDOW_REGISTRY.with(|r| r.borrow().get(&id).cloned()) {
        slot.window.set_title(title);
    } else if id == crate::window::WindowId::PRIMARY {
        CURRENT_GTK_WINDOW.with(|w| {
            if let Some(win) = w.borrow().as_ref() {
                win.set_title(title);
            }
        });
    }
}

/// Updates the OS title bar text of the currently active GTK window.
pub fn gtk_set_title(title: &str) {
    if let Some(id) = active_or_primary_window_id() {
        gtk_set_window_title(id, title);
    } else {
        use gtk::prelude::*;
        CURRENT_GTK_WINDOW.with(|w| {
            if let Some(win) = w.borrow().as_ref() {
                win.set_title(title);
            }
        });
    }
}

/// Minimizes a specific native GTK window.
pub fn gtk_minimize_window(id: crate::window::WindowId) {
    use gtk::prelude::*;
    if let Some(slot) = WINDOW_REGISTRY.with(|r| r.borrow().get(&id).cloned()) {
        slot.window.iconify();
    } else if id == crate::window::WindowId::PRIMARY {
        CURRENT_GTK_WINDOW.with(|w| {
            if let Some(win) = w.borrow().as_ref() {
                win.iconify();
            }
        });
    }
}

/// Minimizes the current native GTK desktop window.
pub fn gtk_minimize() {
    if let Some(id) = active_or_primary_window_id() {
        gtk_minimize_window(id);
    } else {
        CURRENT_GTK_WINDOW.with(|w| {
            use gtk::prelude::*;
            if let Some(win) = w.borrow().as_ref() {
                win.iconify();
            }
        });
    }
}

/// Toggles maximize / restore state on a specific native GTK window.
pub fn gtk_toggle_maximize_window(id: crate::window::WindowId) -> bool {
    use gtk::prelude::*;
    if let Some(slot) = WINDOW_REGISTRY.with(|r| r.borrow().get(&id).cloned()) {
        if slot.is_docked {
            return false;
        }
        let win = &slot.window;
        let was_max = win.is_maximized() || slot.is_maximized.get();
        let next_max = !was_max;
        slot.is_maximized.set(next_max);
        if ACTIVE_WINDOW_ID.with(|a| a.get()) == Some(id) {
            IS_MAXIMIZED_TRACKER.with(|t| t.set(next_max));
        }
        if was_max {
            win.unmaximize();
            let (gx, gy, gw, gh) = slot.normal_geometry.get();
            win.resize(gw, gh);
            win.move_(gx, gy);
        } else {
            let (wx, wy) = win.position();
            let (ww, wh) = win.size();
            slot.normal_geometry.set((wx, wy, ww, wh));
            win.maximize();
            if let Some(display) = gtk::gdk::Display::default() {
                if let Some(monitor) = display.primary_monitor() {
                    let geom = monitor.geometry();
                    win.move_(geom.x(), geom.y());
                    win.resize(geom.width(), geom.height());
                }
            }
        }
        return next_max;
    }
    if IS_WINDOW_DOCKED.with(|d| d.get()) {
        return false;
    }
    CURRENT_GTK_WINDOW.with(|w| {
        if let Some(win) = w.borrow().as_ref() {
            let was_max = win.is_maximized() || IS_MAXIMIZED_TRACKER.with(|t| t.get());
            let next_max = !was_max;
            IS_MAXIMIZED_TRACKER.with(|t| t.set(next_max));
            if was_max {
                win.unmaximize();
                let (gx, gy, gw, gh) = WINDOW_NORMAL_GEOMETRY.with(|g| g.get());
                win.resize(gw, gh);
                win.move_(gx, gy);
            } else {
                let (wx, wy) = win.position();
                let (ww, wh) = win.size();
                WINDOW_NORMAL_GEOMETRY.with(|g| g.set((wx, wy, ww, wh)));
                win.maximize();
                if let Some(display) = gtk::gdk::Display::default() {
                    if let Some(monitor) = display.primary_monitor() {
                        let geom = monitor.geometry();
                        win.move_(geom.x(), geom.y());
                        win.resize(geom.width(), geom.height());
                    }
                }
            }
            next_max
        } else {
            false
        }
    })
}

/// Toggles maximize / restore state on the current native GTK desktop window.
/// Returns true if the window is now maximized, false otherwise.
pub fn gtk_toggle_maximize() -> bool {
    if let Some(id) = active_or_primary_window_id() {
        gtk_toggle_maximize_window(id)
    } else {
        gtk_toggle_maximize_window(crate::window::WindowId::PRIMARY)
    }
}

/// Returns true while a specific native GTK window is maximized.
pub fn gtk_is_window_maximized(id: crate::window::WindowId) -> bool {
    use gtk::prelude::*;
    if let Some(slot) = WINDOW_REGISTRY.with(|r| r.borrow().get(&id).cloned()) {
        return slot.window.is_maximized() || slot.is_maximized.get();
    }
    false
}

/// Returns true while the native GTK window is maximized.
pub fn gtk_is_maximized() -> bool {
    if let Some(id) = active_or_primary_window_id() {
        return gtk_is_window_maximized(id);
    }
    CURRENT_GTK_WINDOW.with(|w| {
        use gtk::prelude::*;
        w.borrow()
            .as_ref()
            .map(|win| win.is_maximized() || IS_MAXIMIZED_TRACKER.with(|t| t.get()))
            .unwrap_or(false)
    })
}

/// Toggles native OS fullscreen mode on a specific GTK window, returning the new fullscreen state.
pub fn gtk_toggle_window_fullscreen(id: crate::window::WindowId) -> bool {
    use gtk::prelude::*;
    if let Some(slot) = WINDOW_REGISTRY.with(|r| r.borrow().get(&id).cloned()) {
        if slot.is_docked {
            return false;
        }
        let next = !slot.is_fullscreen.get();
        slot.is_fullscreen.set(next);
        if next {
            slot.window.fullscreen();
        } else {
            slot.window.unfullscreen();
        }
        return next;
    }
    false
}

/// Toggles native OS fullscreen mode on the active GTK window.
pub fn gtk_toggle_fullscreen() -> bool {
    if let Some(id) = active_or_primary_window_id() {
        gtk_toggle_window_fullscreen(id)
    } else {
        false
    }
}

/// Returns true if a specific native GTK window is currently fullscreen.
pub fn gtk_is_window_fullscreen(id: crate::window::WindowId) -> bool {
    WINDOW_REGISTRY.with(|r| r.borrow().get(&id).is_some_and(|s| s.is_fullscreen.get()))
}

/// Returns true if the active native GTK window is currently fullscreen.
pub fn gtk_is_fullscreen() -> bool {
    active_or_primary_window_id().is_some_and(gtk_is_window_fullscreen)
}

/// Brings a specific native GTK window to the foreground, deiconifying if needed.
pub fn gtk_focus_window_by_id(id: crate::window::WindowId) -> bool {
    use gtk::prelude::*;
    if let Some(slot) = WINDOW_REGISTRY.with(|r| r.borrow().get(&id).cloned()) {
        slot.window.deiconify();
        slot.window.present();
        slot.drawing_area.grab_focus();
        set_active_gtk_window(id);
        true
    } else {
        false
    }
}

/// Brings the native GTK desktop window to the foreground, un-minimizing / deiconifying if needed.
pub fn gtk_focus_window() {
    if let Some(id) = active_or_primary_window_id() {
        let _ = gtk_focus_window_by_id(id);
    } else {
        CURRENT_GTK_WINDOW.with(|w| {
            use gtk::prelude::*;
            if let Some(win) = w.borrow().as_ref() {
                win.deiconify();
                win.present();
            }
        });
    }
}

/// Requests a clean asynchronous rebuild/redraw across all open GTK windows (used when shared
/// reactive `Signal`s are modified from one window, e.g. a separate Preferences window).
pub fn gtk_notify_all_windows_dirty() {
    let notifiers: Vec<std::rc::Rc<dyn Fn()>> = WINDOW_REGISTRY.with(|r| {
        r.borrow()
            .values()
            .filter(|slot| !slot.is_closing.get())
            .filter_map(|slot| slot.notify_dirty.clone())
            .collect()
    });
    if notifiers.is_empty() {
        return;
    }
    let _ = gtk::glib::idle_add_local_once(move || {
        for notify in notifiers {
            notify();
        }
    });
}

thread_local! {
    pub(super) static EVENT_DISPATCH_CALLBACK: std::cell::RefCell<Option<Box<dyn Fn(crate::events::PlatformEvent) -> bool>>> = const { std::cell::RefCell::new(None) };
    pub(super) static DRAWING_AREA_HANDLE: std::cell::RefCell<Option<gtk::DrawingArea>> = const { std::cell::RefCell::new(None) };
    pub(super) static ACTIVE_PRESENT_MODE: std::cell::Cell<crate::surface::PresentMode> = const { std::cell::Cell::new(crate::surface::PresentMode::Fifo) };
    pub(super) static ACTIVE_PHYSICAL_KEY_EVENT_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    pub(super) static ACTIVE_PHYSICAL_KEY_CHAR: std::cell::Cell<Option<char>> = const { std::cell::Cell::new(None) };
    pub(super) static NEXT_PHYSICAL_KEY_EVENT_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    pub(super) static ACTIVE_MSAA_SAMPLES: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
    pub(super) static ACTIVE_BACKDROP_BLUR_MODE: std::cell::Cell<strata_render::BackdropBlurMode> =
        const { std::cell::Cell::new(strata_render::BackdropBlurMode::SharedQuarterRes) };
    pub(super) static GPU_2D_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static PENDING_OVERLAY_DAMAGE: std::cell::RefCell<Option<(Vec<strata_layout::Rect>, bool)>> =
        const { std::cell::RefCell::new(None) };
    pub(super) static PENDING_CAIRO_DAMAGE: std::cell::RefCell<Option<Vec<strata_layout::Rect>>> =
        const { std::cell::RefCell::new(None) };
}

/// Queues localized overlay dirty rectangles and a portal-only hint for the next GPU swapchain
/// overlay update so hover changes inside top-layer `<Portal>` modals avoid full-surface scans
/// and underlying 3D viewport re-renders.
pub fn gtk_set_pending_overlay_damage(rects: Option<Vec<strata_layout::Rect>>, portal_only: bool) {
    PENDING_OVERLAY_DAMAGE.with(|slot| {
        *slot.borrow_mut() = match rects {
            Some(r) if !r.is_empty() => Some((r, portal_only)),
            _ if portal_only => Some((Vec::new(), true)),
            _ => None,
        };
    });
}

/// Queues localized Cairo dirty rectangles so GTK invalidates only the affected regions via
/// `queue_draw_area` instead of triggering a full-window redraw on portal hover changes.
pub fn gtk_set_pending_cairo_damage(rects: Option<Vec<strata_layout::Rect>>) {
    PENDING_CAIRO_DAMAGE.with(|slot| {
        *slot.borrow_mut() = rects.filter(|r| !r.is_empty());
    });
}

pub(super) fn queue_draw_with_pending_damage(widget: &gtk::DrawingArea) {
    use gtk::prelude::WidgetExt;
    let rects = PENDING_CAIRO_DAMAGE.with(|slot| slot.borrow_mut().take());
    if let Some(rects) = rects {
        let alloc = widget.allocation();
        let max_w = alloc.width();
        let max_h = alloc.height();
        if max_w > 0 && max_h > 0 {
            let mut queued_any = false;
            for r in rects {
                let x1 = (r.x.floor() as i32).clamp(0, max_w);
                let y1 = (r.y.floor() as i32).clamp(0, max_h);
                let x2 = ((r.x + r.width).ceil() as i32).clamp(0, max_w);
                let y2 = ((r.y + r.height).ceil() as i32).clamp(0, max_h);
                if x2 > x1 && y2 > y1 {
                    widget.queue_draw_area(x1, y1, x2 - x1, y2 - y1);
                    queued_any = true;
                }
            }
            if queued_any {
                return;
            }
        }
    }
    widget.queue_draw();
}

#[inline]
pub(super) fn normalize_msaa_samples(samples: u32) -> u32 {
    if samples >= 4 {
        4
    } else {
        1
    }
}
