//! Cross-platform native window control registry, live modifier tracking, and OS clipboard bridge.
//!
//! Backs `close_window`, `minimize_window`, `toggle_maximize_window`, `begin_window_drag`,
//! `set_window_title`, `toggle_window_fullscreen`, `focus_window`, `live_window_count`,
//! `active_window_id`, `notify_all_windows_dirty`, `current_modifiers`, and clipboard access
//! across Windows (Win32), macOS (AppKit), Linux (X11/Wayland/non-GTK), and headless/test hosts.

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
struct SavedWin32Placement {
    style: i32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

enum NativeWindowHandle {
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

struct NativeWindowEntry {
    handle: NativeWindowHandle,
    is_maximized: bool,
    is_fullscreen: bool,
    is_closing: bool,
    dirty: Arc<AtomicBool>,
    close_requested: Arc<AtomicBool>,
}

#[derive(Default)]
struct NativeControlRegistry {
    windows: HashMap<WindowId, NativeWindowEntry>,
    active_window: Option<WindowId>,
    order: Vec<WindowId>,
}

static REGISTRY: OnceLock<Mutex<NativeControlRegistry>> = OnceLock::new();
static NEXT_NATIVE_WINDOW_ID: AtomicU64 = AtomicU64::new(1);
static NATIVE_MODIFIERS: AtomicU8 = AtomicU8::new(0);
static FALLBACK_CLIPBOARD: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn registry() -> &'static Mutex<NativeControlRegistry> {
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

fn resolve_target_id(reg: &NativeControlRegistry, id: Option<WindowId>) -> Option<WindowId> {
    id.filter(|w| reg.windows.contains_key(w))
        .or(reg.active_window.filter(|w| reg.windows.contains_key(w)))
        .or_else(|| reg.order.last().copied())
}

/// Closes a registered native window by [`WindowId`].
pub fn close_window(id: WindowId) {
    close_window_opt(Some(id));
}

/// Closes the currently active registered native window.
pub fn close_active_window() {
    close_window_opt(None);
}

fn close_window_opt(id: Option<WindowId>) {
    enum Action {
        #[cfg(windows)]
        Win32(isize),
        #[cfg(target_os = "macos")]
        MacOs(usize),
        Controller(Arc<dyn NativeWindowController>),
    }

    let action = {
        let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = resolve_target_id(&reg, id) else {
            return;
        };
        let Some(entry) = reg.windows.get_mut(&target) else {
            return;
        };
        entry.is_closing = true;
        entry.close_requested.store(true, Ordering::Release);
        entry.dirty.store(true, Ordering::Release);
        match &entry.handle {
            #[cfg(windows)]
            NativeWindowHandle::Win32 { hwnd, .. } => Action::Win32(*hwnd),
            #[cfg(target_os = "macos")]
            NativeWindowHandle::MacOs { nswindow, .. } => Action::MacOs(*nswindow),
            NativeWindowHandle::Controller(ctrl) => Action::Controller(Arc::clone(ctrl)),
        }
    };

    match action {
        #[cfg(windows)]
        Action::Win32(hwnd) => unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                hwnd as windows_sys::Win32::Foundation::HWND,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                0,
                0,
            );
        },
        #[cfg(target_os = "macos")]
        Action::MacOs(nswindow) => unsafe {
            macos_objc::perform_close(nswindow as *mut std::ffi::c_void);
        },
        Action::Controller(ctrl) => ctrl.close(),
    }
}

/// Minimizes (iconifies) a registered native window by [`WindowId`].
pub fn minimize_window(id: WindowId) {
    minimize_window_opt(Some(id));
}

/// Minimizes (iconifies) the currently active registered native window.
pub fn minimize_active_window() {
    minimize_window_opt(None);
}

fn minimize_window_opt(id: Option<WindowId>) {
    enum Action {
        #[cfg(windows)]
        Win32(isize),
        #[cfg(target_os = "macos")]
        MacOs(usize),
        Controller(Arc<dyn NativeWindowController>),
    }

    let action = {
        let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = resolve_target_id(&reg, id) else {
            return;
        };
        let Some(entry) = reg.windows.get(&target) else {
            return;
        };
        match &entry.handle {
            #[cfg(windows)]
            NativeWindowHandle::Win32 { hwnd, .. } => Action::Win32(*hwnd),
            #[cfg(target_os = "macos")]
            NativeWindowHandle::MacOs { nswindow, .. } => Action::MacOs(*nswindow),
            NativeWindowHandle::Controller(ctrl) => Action::Controller(Arc::clone(ctrl)),
        }
    };

    match action {
        #[cfg(windows)]
        Action::Win32(hwnd) => unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd as windows_sys::Win32::Foundation::HWND,
                windows_sys::Win32::UI::WindowsAndMessaging::SW_MINIMIZE,
            );
        },
        #[cfg(target_os = "macos")]
        Action::MacOs(nswindow) => unsafe {
            macos_objc::miniaturize(nswindow as *mut std::ffi::c_void);
        },
        Action::Controller(ctrl) => ctrl.minimize(),
    }
}

/// Toggles maximize/restore on a registered native window and returns the new maximized state.
pub fn toggle_maximize_window(id: WindowId) -> bool {
    toggle_maximize_opt(Some(id))
}

/// Toggles maximize/restore on the currently active registered native window.
pub fn toggle_maximize_active_window() -> bool {
    toggle_maximize_opt(None)
}

fn toggle_maximize_opt(id: Option<WindowId>) -> bool {
    enum Action {
        #[cfg(windows)]
        Win32(isize),
        #[cfg(target_os = "macos")]
        MacOs(usize),
        Controller(Arc<dyn NativeWindowController>),
    }

    let (target, action) = {
        let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = resolve_target_id(&reg, id) else {
            return false;
        };
        let Some(entry) = reg.windows.get(&target) else {
            return false;
        };
        let act = match &entry.handle {
            #[cfg(windows)]
            NativeWindowHandle::Win32 { hwnd, .. } => Action::Win32(*hwnd),
            #[cfg(target_os = "macos")]
            NativeWindowHandle::MacOs { nswindow, .. } => Action::MacOs(*nswindow),
            NativeWindowHandle::Controller(ctrl) => Action::Controller(Arc::clone(ctrl)),
        };
        (target, act)
    };

    let now_maximized = match action {
        #[cfg(windows)]
        Action::Win32(hwnd) => unsafe {
            let h = hwnd as windows_sys::Win32::Foundation::HWND;
            let was_max = windows_sys::Win32::UI::WindowsAndMessaging::IsZoomed(h) != 0;
            let cmd = if was_max {
                windows_sys::Win32::UI::WindowsAndMessaging::SW_RESTORE
            } else {
                windows_sys::Win32::UI::WindowsAndMessaging::SW_MAXIMIZE
            };
            windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(h, cmd);
            !was_max
        },
        #[cfg(target_os = "macos")]
        Action::MacOs(nswindow) => unsafe {
            macos_objc::toggle_zoom(nswindow as *mut std::ffi::c_void)
        },
        Action::Controller(ctrl) => ctrl.toggle_maximize(),
    };

    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = reg.windows.get_mut(&target) {
        entry.is_maximized = now_maximized;
        entry.dirty.store(true, Ordering::Release);
    }
    now_maximized
}

/// Returns whether a registered native window is currently maximized.
pub fn is_window_maximized(id: WindowId) -> bool {
    is_maximized_opt(Some(id))
}

/// Returns whether the currently active registered native window is maximized.
pub fn is_active_window_maximized() -> bool {
    is_maximized_opt(None)
}

fn is_maximized_opt(id: Option<WindowId>) -> bool {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let Some(target) = resolve_target_id(&reg, id) else {
        return false;
    };
    let Some(entry) = reg.windows.get(&target) else {
        return false;
    };
    match &entry.handle {
        #[cfg(windows)]
        NativeWindowHandle::Win32 { hwnd, .. } => unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::IsZoomed(
                *hwnd as windows_sys::Win32::Foundation::HWND,
            ) != 0
        },
        #[cfg(target_os = "macos")]
        NativeWindowHandle::MacOs { nswindow, .. } => unsafe {
            macos_objc::is_zoomed(*nswindow as *mut std::ffi::c_void)
        },
        NativeWindowHandle::Controller(ctrl) => ctrl.is_maximized(),
    }
}

/// Sets the OS title of a registered native window by [`WindowId`].
pub fn set_window_title(id: WindowId, title: &str) {
    set_title_opt(Some(id), title);
}

/// Sets the OS title of the currently active registered native window.
pub fn set_active_window_title(title: &str) {
    set_title_opt(None, title);
}

fn set_title_opt(id: Option<WindowId>, title: &str) {
    enum Action {
        #[cfg(windows)]
        Win32(isize),
        #[cfg(target_os = "macos")]
        MacOs(usize),
        Controller(Arc<dyn NativeWindowController>),
    }

    let action = {
        let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = resolve_target_id(&reg, id) else {
            return;
        };
        let Some(entry) = reg.windows.get(&target) else {
            return;
        };
        match &entry.handle {
            #[cfg(windows)]
            NativeWindowHandle::Win32 { hwnd, .. } => Action::Win32(*hwnd),
            #[cfg(target_os = "macos")]
            NativeWindowHandle::MacOs { nswindow, .. } => Action::MacOs(*nswindow),
            NativeWindowHandle::Controller(ctrl) => Action::Controller(Arc::clone(ctrl)),
        }
    };

    match action {
        #[cfg(windows)]
        Action::Win32(hwnd) => {
            let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW(
                    hwnd as windows_sys::Win32::Foundation::HWND,
                    wide.as_ptr(),
                );
            }
        }
        #[cfg(target_os = "macos")]
        Action::MacOs(nswindow) => unsafe {
            macos_objc::set_title(nswindow as *mut std::ffi::c_void, title);
        },
        Action::Controller(ctrl) => ctrl.set_title(title),
    }
}

/// Raises and focuses a registered native window by [`WindowId`].
pub fn focus_window(id: WindowId) {
    focus_window_opt(Some(id));
}

/// Raises and focuses the currently active registered native window.
pub fn focus_active_window() {
    focus_window_opt(None);
}

fn focus_window_opt(id: Option<WindowId>) {
    enum Action {
        #[cfg(windows)]
        Win32(isize),
        #[cfg(target_os = "macos")]
        MacOs(usize),
        Controller(Arc<dyn NativeWindowController>),
    }

    let action = {
        let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = resolve_target_id(&reg, id) else {
            return;
        };
        reg.active_window = Some(target);
        let Some(entry) = reg.windows.get(&target) else {
            return;
        };
        match &entry.handle {
            #[cfg(windows)]
            NativeWindowHandle::Win32 { hwnd, .. } => Action::Win32(*hwnd),
            #[cfg(target_os = "macos")]
            NativeWindowHandle::MacOs { nswindow, .. } => Action::MacOs(*nswindow),
            NativeWindowHandle::Controller(ctrl) => Action::Controller(Arc::clone(ctrl)),
        }
    };

    match action {
        #[cfg(windows)]
        Action::Win32(hwnd) => unsafe {
            let h = hwnd as windows_sys::Win32::Foundation::HWND;
            windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(h);
            windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(h);
        },
        #[cfg(target_os = "macos")]
        Action::MacOs(nswindow) => unsafe {
            macos_objc::focus(nswindow as *mut std::ffi::c_void);
        },
        Action::Controller(ctrl) => ctrl.focus(),
    }
}

/// Starts an interactive OS window move drag on `id`.
pub fn begin_window_drag_by_id(id: WindowId, x: f32, y: f32) {
    begin_drag_opt(Some(id), x, y);
}

/// Starts an interactive OS window move drag on the currently active window.
pub fn begin_active_window_drag(x: f32, y: f32) {
    begin_drag_opt(None, x, y);
}

fn begin_drag_opt(id: Option<WindowId>, x: f32, y: f32) {
    enum Action {
        #[cfg(windows)]
        Win32(isize),
        #[cfg(target_os = "macos")]
        MacOs(usize),
        Controller(Arc<dyn NativeWindowController>),
    }

    let action = {
        let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = resolve_target_id(&reg, id) else {
            return;
        };
        let Some(entry) = reg.windows.get(&target) else {
            return;
        };
        match &entry.handle {
            #[cfg(windows)]
            NativeWindowHandle::Win32 { hwnd, .. } => Action::Win32(*hwnd),
            #[cfg(target_os = "macos")]
            NativeWindowHandle::MacOs { nswindow, .. } => Action::MacOs(*nswindow),
            NativeWindowHandle::Controller(ctrl) => Action::Controller(Arc::clone(ctrl)),
        }
    };

    match action {
        #[cfg(windows)]
        Action::Win32(hwnd) => unsafe {
            let h = hwnd as windows_sys::Win32::Foundation::HWND;
            windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                h,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_NCLBUTTONDOWN,
                windows_sys::Win32::UI::WindowsAndMessaging::HTCAPTION as usize,
                0,
            );
        },
        #[cfg(target_os = "macos")]
        Action::MacOs(nswindow) => unsafe {
            macos_objc::begin_drag(nswindow as *mut std::ffi::c_void);
        },
        Action::Controller(ctrl) => ctrl.begin_window_drag(x, y),
    }
}

/// Toggles fullscreen on a registered native window and returns the new fullscreen state.
pub fn toggle_window_fullscreen(id: WindowId) -> bool {
    toggle_fullscreen_opt(Some(id))
}

/// Toggles fullscreen on the currently active registered native window.
pub fn toggle_active_window_fullscreen() -> bool {
    toggle_fullscreen_opt(None)
}

fn toggle_fullscreen_opt(id: Option<WindowId>) -> bool {
    #[cfg(windows)]
    {
        let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = resolve_target_id(&reg, id) else {
            return false;
        };
        let Some(entry) = reg.windows.get_mut(&target) else {
            return false;
        };
        match &mut entry.handle {
            NativeWindowHandle::Win32 {
                hwnd,
                saved_placement,
            } => {
                let h = *hwnd as windows_sys::Win32::Foundation::HWND;
                unsafe {
                    use windows_sys::Win32::Foundation::RECT;
                    use windows_sys::Win32::Graphics::Gdi::{
                        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
                    };
                    use windows_sys::Win32::UI::WindowsAndMessaging::{
                        GetWindowLongW, GetWindowRect, SetWindowLongW, SetWindowPos, GWL_STYLE,
                        HWND_TOP, SWP_FRAMECHANGED, SWP_NOOWNERZORDER, WS_OVERLAPPEDWINDOW,
                    };
                    if !entry.is_fullscreen {
                        let style = GetWindowLongW(h, GWL_STYLE);
                        let mut rect: RECT = std::mem::zeroed();
                        GetWindowRect(h, &mut rect);
                        *saved_placement = Some(SavedWin32Placement {
                            style,
                            left: rect.left,
                            top: rect.top,
                            right: rect.right,
                            bottom: rect.bottom,
                        });
                        let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
                        let mut mi: MONITORINFO = std::mem::zeroed();
                        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                        if GetMonitorInfoW(mon, &mut mi) != 0 {
                            SetWindowLongW(h, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW as i32));
                            SetWindowPos(
                                h,
                                HWND_TOP,
                                mi.rcMonitor.left,
                                mi.rcMonitor.top,
                                mi.rcMonitor.right - mi.rcMonitor.left,
                                mi.rcMonitor.bottom - mi.rcMonitor.top,
                                SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                            );
                        }
                        entry.is_fullscreen = true;
                    } else {
                        if let Some(saved) = saved_placement.take() {
                            SetWindowLongW(h, GWL_STYLE, saved.style);
                            SetWindowPos(
                                h,
                                0,
                                saved.left,
                                saved.top,
                                (saved.right - saved.left).max(100),
                                (saved.bottom - saved.top).max(100),
                                SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                            );
                        }
                        entry.is_fullscreen = false;
                    }
                }
                entry.dirty.store(true, Ordering::Release);
                return entry.is_fullscreen;
            }
            NativeWindowHandle::Controller(ctrl) => {
                let ctrl = Arc::clone(ctrl);
                drop(reg);
                let now_fs = ctrl.toggle_fullscreen();
                let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
                if let Some(entry) = reg.windows.get_mut(&target) {
                    entry.is_fullscreen = now_fs;
                    entry.dirty.store(true, Ordering::Release);
                }
                return now_fs;
            }
        }
    }

    #[cfg(not(windows))]
    {
        enum Action {
            #[cfg(target_os = "macos")]
            MacOs(usize),
            Controller(Arc<dyn NativeWindowController>),
        }
        let (target, prev_fs, action) = {
            let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
            let Some(target) = resolve_target_id(&reg, id) else {
                return false;
            };
            let Some(entry) = reg.windows.get(&target) else {
                return false;
            };
            let act = match &entry.handle {
                #[cfg(target_os = "macos")]
                NativeWindowHandle::MacOs { nswindow, .. } => Action::MacOs(*nswindow),
                NativeWindowHandle::Controller(ctrl) => Action::Controller(Arc::clone(ctrl)),
            };
            (target, entry.is_fullscreen, act)
        };
        let now_fs = match action {
            #[cfg(target_os = "macos")]
            Action::MacOs(nswindow) => unsafe {
                macos_objc::toggle_fullscreen(nswindow as *mut std::ffi::c_void);
                !prev_fs
            },
            Action::Controller(ctrl) => {
                let _ = prev_fs;
                ctrl.toggle_fullscreen()
            }
        };
        let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = reg.windows.get_mut(&target) {
            entry.is_fullscreen = now_fs;
            entry.dirty.store(true, Ordering::Release);
        }
        now_fs
    }
}

/// Returns whether a registered native window is currently fullscreen.
pub fn is_window_fullscreen(id: WindowId) -> bool {
    is_fullscreen_opt(Some(id))
}

/// Returns whether the currently active registered native window is fullscreen.
pub fn is_active_window_fullscreen() -> bool {
    is_fullscreen_opt(None)
}

fn is_fullscreen_opt(id: Option<WindowId>) -> bool {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let Some(target) = resolve_target_id(&reg, id) else {
        return false;
    };
    let Some(entry) = reg.windows.get(&target) else {
        return false;
    };
    match &entry.handle {
        #[cfg(target_os = "macos")]
        NativeWindowHandle::MacOs { nswindow, .. } => unsafe {
            macos_objc::is_fullscreen(*nswindow as *mut std::ffi::c_void)
        },
        NativeWindowHandle::Controller(ctrl) => ctrl.is_fullscreen(),
        #[cfg(windows)]
        NativeWindowHandle::Win32 { .. } => entry.is_fullscreen,
    }
}

/// Marks every registered native window dirty and triggers an OS repaint wakeup.
pub fn notify_all_windows_dirty() {
    enum Wake {
        #[cfg(windows)]
        Win32(isize),
        #[cfg(target_os = "macos")]
        MacOs(usize),
        Controller(Arc<dyn NativeWindowController>),
    }

    let wakes: Vec<Wake> = {
        let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        reg.windows
            .values()
            .map(|entry| {
                entry.dirty.store(true, Ordering::Release);
                match &entry.handle {
                    #[cfg(windows)]
                    NativeWindowHandle::Win32 { hwnd, .. } => Wake::Win32(*hwnd),
                    #[cfg(target_os = "macos")]
                    NativeWindowHandle::MacOs { nsview, .. } => Wake::MacOs(*nsview),
                    NativeWindowHandle::Controller(ctrl) => Wake::Controller(Arc::clone(ctrl)),
                }
            })
            .collect()
    };

    for w in wakes {
        match w {
            #[cfg(windows)]
            Wake::Win32(hwnd) => unsafe {
                windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                    hwnd as windows_sys::Win32::Foundation::HWND,
                    std::ptr::null(),
                    0,
                );
            },
            #[cfg(target_os = "macos")]
            Wake::MacOs(nsview) => unsafe {
                macos_objc::mark_view_needs_display(nsview as *mut std::ffi::c_void);
            },
            Wake::Controller(ctrl) => ctrl.mark_dirty(),
        }
    }
}

/// Reads plain UTF-8 text from the OS clipboard (Win32 / macOS AppKit / in-process fallback).
pub fn get_native_clipboard_text() -> Option<String> {
    #[cfg(windows)]
    {
        if let Some(text) = unsafe { win32_clipboard_get() } {
            return Some(text);
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(text) = unsafe { macos_objc::get_clipboard_text() } {
            return Some(text);
        }
    }
    FALLBACK_CLIPBOARD
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Writes plain UTF-8 text to the OS clipboard (Win32 / macOS AppKit / in-process fallback).
pub fn set_native_clipboard_text(text: &str) {
    *FALLBACK_CLIPBOARD
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(text.to_string());

    #[cfg(windows)]
    unsafe {
        win32_clipboard_set(text);
    }
    #[cfg(target_os = "macos")]
    unsafe {
        macos_objc::set_clipboard_text(text);
    }
}

#[cfg(windows)]
unsafe fn win32_clipboard_get() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;

    if OpenClipboard(0) == 0 {
        return None;
    }
    let result = (|| {
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle == 0 {
            return None;
        }
        let ptr = GlobalLock(handle as _) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        let text = String::from_utf16_lossy(slice);
        GlobalUnlock(handle as _);
        Some(text)
    })();
    CloseClipboard();
    result
}

#[cfg(windows)]
unsafe fn win32_clipboard_set(text: &str) {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };
    const CF_UNICODETEXT: u32 = 13;

    if OpenClipboard(0) == 0 {
        return;
    }
    EmptyClipboard();
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
    if !hmem.is_null() {
        let dst = GlobalLock(hmem) as *mut u16;
        if !dst.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            GlobalUnlock(hmem);
            let _ = SetClipboardData(CF_UNICODETEXT, hmem as isize);
        }
    }
    CloseClipboard();
}

#[cfg(target_os = "macos")]
mod macos_objc {
    use std::ffi::{c_char, c_void, CStr, CString};

    #[link(name = "objc")]
    #[link(name = "AppKit", kind = "framework")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    unsafe fn ns_string(s: &str) -> *mut c_void {
        let cls = objc_getClass(b"NSString\0".as_ptr() as *const c_char);
        let sel = sel_registerName(b"stringWithUTF8String:\0".as_ptr() as *const c_char);
        let cstr = CString::new(s).unwrap_or_default();
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_char) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        msg(cls, sel, cstr.as_ptr())
    }

    pub unsafe fn perform_close(nswindow: *mut c_void) {
        if nswindow.is_null() {
            return;
        }
        let sel = sel_registerName(b"performClose:\0".as_ptr() as *const c_char);
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());
        msg(nswindow, sel, std::ptr::null_mut());
    }

    pub unsafe fn miniaturize(nswindow: *mut c_void) {
        if nswindow.is_null() {
            return;
        }
        let sel = sel_registerName(b"miniaturize:\0".as_ptr() as *const c_char);
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());
        msg(nswindow, sel, std::ptr::null_mut());
    }

    pub unsafe fn is_zoomed(nswindow: *mut c_void) -> bool {
        if nswindow.is_null() {
            return false;
        }
        let sel = sel_registerName(b"isZoomed\0".as_ptr() as *const c_char);
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i8 =
            std::mem::transmute(objc_msgSend as *const ());
        msg(nswindow, sel) != 0
    }

    pub unsafe fn toggle_zoom(nswindow: *mut c_void) -> bool {
        if nswindow.is_null() {
            return false;
        }
        let sel = sel_registerName(b"zoom:\0".as_ptr() as *const c_char);
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());
        msg(nswindow, sel, std::ptr::null_mut());
        is_zoomed(nswindow)
    }

    pub unsafe fn set_title(nswindow: *mut c_void, title: &str) {
        if nswindow.is_null() {
            return;
        }
        let sel = sel_registerName(b"setTitle:\0".as_ptr() as *const c_char);
        let ns_title = ns_string(title);
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());
        msg(nswindow, sel, ns_title);
    }

    pub unsafe fn focus(nswindow: *mut c_void) {
        if nswindow.is_null() {
            return;
        }
        let sel = sel_registerName(b"makeKeyAndOrderFront:\0".as_ptr() as *const c_char);
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());
        msg(nswindow, sel, std::ptr::null_mut());
    }

    pub unsafe fn begin_drag(nswindow: *mut c_void) {
        if nswindow.is_null() {
            return;
        }
        let app_cls = objc_getClass(b"NSApplication\0".as_ptr() as *const c_char);
        let shared_sel = sel_registerName(b"sharedApplication\0".as_ptr() as *const c_char);
        let msg_shared: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let app = msg_shared(app_cls, shared_sel);
        if app.is_null() {
            return;
        }
        let ev_sel = sel_registerName(b"currentEvent\0".as_ptr() as *const c_char);
        let event = msg_shared(app, ev_sel);
        if !event.is_null() {
            let drag_sel =
                sel_registerName(b"performWindowDragWithEvent:\0".as_ptr() as *const c_char);
            let msg_drag: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());
            msg_drag(nswindow, drag_sel, event);
        }
    }

    pub unsafe fn toggle_fullscreen(nswindow: *mut c_void) {
        if nswindow.is_null() {
            return;
        }
        let sel = sel_registerName(b"toggleFullScreen:\0".as_ptr() as *const c_char);
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());
        msg(nswindow, sel, std::ptr::null_mut());
    }

    pub unsafe fn is_fullscreen(nswindow: *mut c_void) -> bool {
        if nswindow.is_null() {
            return false;
        }
        let sel = sel_registerName(b"styleMask\0".as_ptr() as *const c_char);
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize =
            std::mem::transmute(objc_msgSend as *const ());
        (msg(nswindow, sel) & (1usize << 14)) != 0
    }

    pub unsafe fn mark_view_needs_display(nsview: *mut c_void) {
        if nsview.is_null() {
            return;
        }
        let sel = sel_registerName(b"setNeedsDisplay:\0".as_ptr() as *const c_char);
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void, bool) =
            std::mem::transmute(objc_msgSend as *const ());
        msg(nsview, sel, true);
    }

    pub unsafe fn get_clipboard_text() -> Option<String> {
        let cls = objc_getClass(b"NSPasteboard\0".as_ptr() as *const c_char);
        if cls.is_null() {
            return None;
        }
        let gen_sel = sel_registerName(b"generalPasteboard\0".as_ptr() as *const c_char);
        let msg_get: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let pb = msg_get(cls, gen_sel);
        if pb.is_null() {
            return None;
        }
        let str_for_type_sel = sel_registerName(b"stringForType:\0".as_ptr() as *const c_char);
        let ptype = ns_string("public.utf8-plain-text");
        let msg_str: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let ns_str = msg_str(pb, str_for_type_sel, ptype);
        if ns_str.is_null() {
            return None;
        }
        let utf8_sel = sel_registerName(b"UTF8String\0".as_ptr() as *const c_char);
        let msg_utf8: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char =
            std::mem::transmute(objc_msgSend as *const ());
        let ptr = msg_utf8(ns_str, utf8_sel);
        if ptr.is_null() {
            return None;
        }
        CStr::from_ptr(ptr).to_str().ok().map(|s| s.to_string())
    }

    pub unsafe fn set_clipboard_text(text: &str) {
        let cls = objc_getClass(b"NSPasteboard\0".as_ptr() as *const c_char);
        if cls.is_null() {
            return;
        }
        let gen_sel = sel_registerName(b"generalPasteboard\0".as_ptr() as *const c_char);
        let msg_get: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let pb = msg_get(cls, gen_sel);
        if pb.is_null() {
            return;
        }
        let clear_sel = sel_registerName(b"clearContents\0".as_ptr() as *const c_char);
        let msg_clear: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize =
            std::mem::transmute(objc_msgSend as *const ());
        let _ = msg_clear(pb, clear_sel);

        let set_sel = sel_registerName(b"setString:forType:\0".as_ptr() as *const c_char);
        let ns_text = ns_string(text);
        let ptype = ns_string("public.utf8-plain-text");
        let msg_set: unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut c_void,
        ) -> i8 = std::mem::transmute(objc_msgSend as *const ());
        let _ = msg_set(pb, set_sel, ns_text, ptype);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct MockNativeController {
        minimized: AtomicUsize,
        maximized: AtomicBool,
        fullscreen: AtomicBool,
        closed: AtomicBool,
        focused: AtomicUsize,
        drags: AtomicUsize,
        dirty: AtomicUsize,
        title: Mutex<String>,
    }

    impl MockNativeController {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                minimized: AtomicUsize::new(0),
                maximized: AtomicBool::new(false),
                fullscreen: AtomicBool::new(false),
                closed: AtomicBool::new(false),
                focused: AtomicUsize::new(0),
                drags: AtomicUsize::new(0),
                dirty: AtomicUsize::new(0),
                title: Mutex::new(String::new()),
            })
        }
    }

    impl NativeWindowController for MockNativeController {
        fn close(&self) {
            self.closed.store(true, Ordering::SeqCst);
        }
        fn minimize(&self) {
            self.minimized.fetch_add(1, Ordering::SeqCst);
        }
        fn toggle_maximize(&self) -> bool {
            let prev = self.maximized.fetch_xor(true, Ordering::SeqCst);
            !prev
        }
        fn is_maximized(&self) -> bool {
            self.maximized.load(Ordering::SeqCst)
        }
        fn set_title(&self, title: &str) {
            *self.title.lock().unwrap() = title.to_string();
        }
        fn focus(&self) {
            self.focused.fetch_add(1, Ordering::SeqCst);
        }
        fn begin_window_drag(&self, _x: f32, _y: f32) {
            self.drags.fetch_add(1, Ordering::SeqCst);
        }
        fn toggle_fullscreen(&self) -> bool {
            let prev = self.fullscreen.fetch_xor(true, Ordering::SeqCst);
            !prev
        }
        fn is_fullscreen(&self) -> bool {
            self.fullscreen.load(Ordering::SeqCst)
        }
        fn mark_dirty(&self) {
            self.dirty.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn cross_platform_native_controls_dispatch_to_registered_window() {
        let ctrl = MockNativeController::new();
        let id = register_native_window_controller(ctrl.clone());
        assert_eq!(active_native_window_id(), Some(id));
        assert!(live_native_window_count() >= 1);

        set_window_title(id, "Strata Telemetry");
        assert_eq!(ctrl.title.lock().unwrap().as_str(), "Strata Telemetry");

        minimize_window(id);
        assert_eq!(ctrl.minimized.load(Ordering::SeqCst), 1);

        assert!(toggle_maximize_window(id));
        assert!(is_window_maximized(id));
        assert!(!toggle_maximize_window(id));
        assert!(!is_window_maximized(id));

        assert!(toggle_window_fullscreen(id));
        assert!(is_window_fullscreen(id));

        focus_window(id);
        assert_eq!(ctrl.focused.load(Ordering::SeqCst), 1);

        begin_window_drag_by_id(id, 40.0, 12.0);
        assert_eq!(ctrl.drags.load(Ordering::SeqCst), 1);

        notify_all_windows_dirty();
        assert!(ctrl.dirty.load(Ordering::SeqCst) >= 1);
        assert!(take_native_window_dirty(id));

        close_window(id);
        assert!(ctrl.closed.load(Ordering::SeqCst));
        assert!(is_native_window_close_requested(id));

        unregister_native_window(id);
    }

    #[test]
    fn native_modifiers_roundtrip() {
        let m = Modifiers {
            shift: true,
            ctrl: true,
            alt: false,
            meta: true,
        };
        set_native_modifiers(m);
        assert_eq!(cached_native_modifiers(), m);
        set_native_modifiers(Modifiers::default());
        assert_eq!(cached_native_modifiers(), Modifiers::default());
    }
}
