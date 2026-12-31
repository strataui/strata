//! Cross-platform native window control registry, live modifier tracking, and OS clipboard bridge.
//!
//! Backs `close_window`, `minimize_window`, `toggle_maximize_window`, `begin_window_drag`,
//! `set_window_title`, `toggle_window_fullscreen`, `focus_window`, `live_window_count`,
//! `active_window_id`, `notify_all_windows_dirty`, `current_modifiers`, and clipboard access
//! across Windows (Win32), macOS (AppKit), Linux (X11/Wayland/non-GTK), and headless/test hosts.

mod actions;
mod clipboard;
#[cfg(target_os = "macos")]
mod macos_objc;
#[cfg(test)]
mod tests;

pub use actions::{
    begin_active_window_drag, begin_window_drag_by_id, close_active_window, close_window,
    focus_active_window, focus_window, is_active_window_fullscreen, is_active_window_maximized,
    is_window_fullscreen, is_window_maximized, minimize_active_window, minimize_window,
    notify_all_windows_dirty, set_active_window_title, set_window_title,
    toggle_active_window_fullscreen, toggle_maximize_active_window, toggle_maximize_window,
    toggle_window_fullscreen,
};
pub use clipboard::{get_native_clipboard_text, set_native_clipboard_text};

use crate::events::Modifiers;
use crate::window_manager::WindowId;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Trait implemented by non-Win32/non-AppKit native windows (e.g. X11, Wayland, test mocks)
/// to receive imperative cross-platform window control calls by [`WindowId`].
pub trait NativeWindowController: Send + Sync {
    fn close(&self);
    fn minimize(&self);
    fn toggle_maximize(&self) -> bool;
    fn is_maximized(&self) -> bool {
        false
    }
    fn set_title(&self, title: &str);
    fn focus(&self);
    fn begin_window_drag(&self, x: f32, y: f32);
    fn toggle_fullscreen(&self) -> bool {
        false
    }
    fn is_fullscreen(&self) -> bool {
        false
    }
    fn mark_dirty(&self) {}
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SavedWin32Placement {
    pub(super) style: i32,
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) right: i32,
    pub(super) bottom: i32,
}

pub(super) enum NativeWindowHandle {
    #[cfg(windows)]
    Win32 {
        hwnd: isize,
        saved_placement: Option<SavedWin32Placement>,
    },
    #[cfg(target_os = "macos")]
    MacOs {
        nswindow: usize,
        nsview: usize,
    },
    Controller(Arc<dyn NativeWindowController>),
}

pub(super) struct NativeWindowEntry {
    pub(super) handle: NativeWindowHandle,
    pub(super) is_maximized: bool,
    pub(super) is_fullscreen: bool,
    pub(super) is_closing: bool,
    pub(super) dirty: Arc<AtomicBool>,
    pub(super) close_requested: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct NativeControlRegistry {
    pub(super) windows: HashMap<WindowId, NativeWindowEntry>,
    pub(super) active_window: Option<WindowId>,
    pub(super) order: Vec<WindowId>,
}

static REGISTRY: OnceLock<Mutex<NativeControlRegistry>> = OnceLock::new();
static NEXT_NATIVE_WINDOW_ID: AtomicU64 = AtomicU64::new(1);
static NATIVE_MODIFIERS: AtomicU8 = AtomicU8::new(0);

pub(super) fn registry() -> &'static Mutex<NativeControlRegistry> {
    REGISTRY.get_or_init(|| Mutex::new(NativeControlRegistry::default()))
}

fn alloc_window_id() -> WindowId {
    WindowId(NEXT_NATIVE_WINDOW_ID.fetch_add(1, Ordering::Relaxed))
}

fn pack_modifiers(m: Modifiers) -> u8 {
    (if m.shift { 1 } else { 0 })
        | (if m.ctrl { 2 } else { 0 })
        | (if m.alt { 4 } else { 0 })
        | (if m.meta { 8 } else { 0 })
}

fn unpack_modifiers(bits: u8) -> Modifiers {
    Modifiers {
        shift: (bits & 1) != 0,
        ctrl: (bits & 2) != 0,
        alt: (bits & 4) != 0,
        meta: (bits & 8) != 0,
    }
}

/// Updates the process-wide cached modifier state tracked from native key events.
pub fn set_native_modifiers(mods: Modifiers) {
    NATIVE_MODIFIERS.store(pack_modifiers(mods), Ordering::Relaxed);
}

/// Returns the cached modifier state recorded from native keyboard events.
pub fn cached_native_modifiers() -> Modifiers {
    unpack_modifiers(NATIVE_MODIFIERS.load(Ordering::Relaxed))
}

/// Returns the live keyboard modifier state by querying the OS when available and merging
/// with tracked native key events.
pub fn live_native_modifiers() -> Modifiers {
    let tracked = cached_native_modifiers();
    #[cfg(windows)]
    let os = unsafe { crate::win32_window::query_live_modifiers() };
    #[cfg(target_os = "macos")]
    let os = unsafe { crate::macos_window::query_live_modifiers() };
    #[cfg(not(any(windows, target_os = "macos")))]
    let os = Modifiers::default();

    Modifiers {
        shift: tracked.shift || os.shift,
        ctrl: tracked.ctrl || os.ctrl,
        alt: tracked.alt || os.alt,
        meta: tracked.meta || os.meta,
    }
}

/// Registers a live Win32 `HWND` in the cross-platform window control registry.
#[cfg(windows)]
pub fn register_win32_window(hwnd: isize) -> WindowId {
    let id = alloc_window_id();
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.windows.insert(
        id,
        NativeWindowEntry {
            handle: NativeWindowHandle::Win32 {
                hwnd,
                saved_placement: None,
            },
            is_maximized: false,
            is_fullscreen: false,
            is_closing: false,
            dirty: Arc::new(AtomicBool::new(false)),
            close_requested: Arc::new(AtomicBool::new(false)),
        },
    );
    reg.order.push(id);
    reg.active_window = Some(id);
    id
}

/// Registers a live macOS `NSWindow`/`NSView` pair in the cross-platform window control registry.
#[cfg(target_os = "macos")]
pub fn register_macos_window(nswindow: usize, nsview: usize) -> WindowId {
    let id = alloc_window_id();
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.windows.insert(
        id,
        NativeWindowEntry {
            handle: NativeWindowHandle::MacOs { nswindow, nsview },
            is_maximized: false,
            is_fullscreen: false,
            is_closing: false,
            dirty: Arc::new(AtomicBool::new(false)),
            close_requested: Arc::new(AtomicBool::new(false)),
        },
    );
    reg.order.push(id);
    reg.active_window = Some(id);
    id
}

/// Registers a custom [`NativeWindowController`] (X11, Wayland, or test harness) and returns its [`WindowId`].
pub fn register_native_window_controller(controller: Arc<dyn NativeWindowController>) -> WindowId {
    let id = alloc_window_id();
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let is_max = controller.is_maximized();
    let is_fs = controller.is_fullscreen();
    reg.windows.insert(
        id,
        NativeWindowEntry {
            handle: NativeWindowHandle::Controller(controller),
            is_maximized: is_max,
            is_fullscreen: is_fs,
            is_closing: false,
            dirty: Arc::new(AtomicBool::new(false)),
            close_requested: Arc::new(AtomicBool::new(false)),
        },
    );
    reg.order.push(id);
    reg.active_window = Some(id);
    id
}

/// Removes a window from the cross-platform window control registry (called on window `Drop`).
pub fn unregister_native_window(id: WindowId) {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.windows.remove(&id);
    reg.order.retain(|&w| w != id);
    if reg.active_window == Some(id) {
        reg.active_window = reg.order.last().copied();
    }
}

/// Marks `id` as the currently active (focused) native window if it is registered.
pub fn set_active_native_window(id: WindowId) {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    if reg.windows.contains_key(&id) {
        reg.active_window = Some(id);
    }
}

/// Returns the active registered native window id, if any.
pub fn active_native_window_id() -> Option<WindowId> {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.active_window.or_else(|| reg.order.last().copied())
}

/// Returns the count of live registered native windows.
pub fn live_native_window_count() -> usize {
    registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .windows
        .len()
}

/// Returns `true` if the active native window (or all windows) is currently closing.
pub fn is_active_native_window_closing() -> bool {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(id) = reg.active_window.or_else(|| reg.order.last().copied()) {
        reg.windows.get(&id).is_some_and(|e| e.is_closing)
    } else {
        false
    }
}

/// Atomically takes and clears the dirty flag for `id`.
pub fn take_native_window_dirty(id: WindowId) -> bool {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.windows
        .get(&id)
        .is_some_and(|e| e.dirty.swap(false, Ordering::AcqRel))
}

/// Returns `true` if an imperative close was requested for `id`.
pub fn is_native_window_close_requested(id: WindowId) -> bool {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.windows
        .get(&id)
        .is_some_and(|e| e.close_requested.load(Ordering::Acquire))
}

/// Returns the active Win32 `HWND` as `isize` (`0` if none is registered).
#[cfg(windows)]
pub fn active_win32_hwnd() -> isize {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let target = reg.active_window.or_else(|| reg.order.last().copied());
    if let Some(id) = target {
        if let Some(entry) = reg.windows.get(&id) {
            if let NativeWindowHandle::Win32 { hwnd, .. } = entry.handle {
                return hwnd;
            }
        }
    }
    0
}

pub(super) fn resolve_target_id(
    reg: &NativeControlRegistry,
    id: Option<WindowId>,
) -> Option<WindowId> {
    id.filter(|w| reg.windows.contains_key(w))
        .or(reg.active_window.filter(|w| reg.windows.contains_key(w)))
        .or_else(|| reg.order.last().copied())
}
