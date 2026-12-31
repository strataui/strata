use crate::window_manager::WindowId;
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[cfg(target_os = "macos")]
use super::macos_objc;
#[cfg(windows)]
use super::SavedWin32Placement;
use super::{registry, resolve_target_id, NativeWindowController, NativeWindowHandle};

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
