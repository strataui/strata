//! Win32 System Tray implementation backed by `Shell_NotifyIconW`.
use super::handle::SharedTrayState;
use super::{TrayIcon, TrayMenu, TrayMenuItem};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, PeekMessageW,
    PostMessageW, RegisterClassExW, SetForegroundWindow, TrackPopupMenuEx, HICON, HMENU,
    ICONINFO, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    PM_REMOVE, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP,
    WM_CONTEXTMENU, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
};

enum TrayCommand {
    SetTooltip(String),
    SetMenu(Option<TrayMenu>),
    SetVisible(bool),
    SetBadge(Option<String>),
    Destroy,
}

pub struct LiveTrayIcon {
    command_tx: Sender<TrayCommand>,
    hwnd: HWND,
    thread_handle: Option<JoinHandle<()>>,
}

impl LiveTrayIcon {
    pub fn new(icon: &TrayIcon, shared: Arc<SharedTrayState>) -> Option<Self> {
        let (tx, rx) = channel();
        let (init_tx, init_rx) = channel();
        let initial_tooltip = icon.tooltip.clone();
        let initial_visible = icon.visible;
        let icon_rgba = icon.icon_rgba.clone();
        let icon_width = icon.icon_width;
        let icon_height = icon.icon_height;

        let thread_handle = std::thread::spawn(move || {
            unsafe {
                let instance = GetModuleHandleW(std::ptr::null());
                let class_name: Vec<u16> = "StrataTrayWindowClass\0".encode_utf16().collect();
                let wnd_class = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: 0,
                    lpfnWndProc: Some(DefWindowProcW),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: instance,
                    hIcon: 0,
                    hCursor: 0,
                    hbrBackground: 0,
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                    hIconSm: 0,
                };
                RegisterClassExW(&wnd_class);

                let window_title: Vec<u16> = "StrataTray\0".encode_utf16().collect();
                // -3 is HWND_MESSAGE in Win32
                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    window_title.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    -3,
                    0,
                    instance,
                    std::ptr::null(),
                );

                if hwnd == 0 {
                    let _ = init_tx.send(Err(()));
                    return;
                }

                let hicon = create_native_hicon(&icon_rgba, icon_width, icon_height);

                let mut nid = std::mem::zeroed::<NOTIFYICONDATAW>();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = 1;
                nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                nid.uCallbackMessage = WM_APP + 1;
                nid.hIcon = hicon;
                copy_to_wide_buf(&initial_tooltip, &mut nid.szTip);

                if initial_visible {
                    Shell_NotifyIconW(NIM_ADD, &nid);
                }

                let _ = init_tx.send(Ok(hwnd));

                let mut msg: MSG = std::mem::zeroed();
                'tray_loop: loop {
                    while let Ok(cmd) = rx.try_recv() {
                        match cmd {
                            TrayCommand::SetTooltip(tip) => {
                                copy_to_wide_buf(&tip, &mut nid.szTip);
                                nid.uFlags = NIF_TIP;
                                Shell_NotifyIconW(NIM_MODIFY, &nid);
                            }
                            TrayCommand::SetMenu(menu) => {
                                shared.set_menu(menu);
                            }
                            TrayCommand::SetVisible(visible) => {
                                if visible {
                                    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                                    Shell_NotifyIconW(NIM_ADD, &nid);
                                } else {
                                    Shell_NotifyIconW(NIM_DELETE, &nid);
                                }
                            }
                            TrayCommand::SetBadge(badge) => {
                                if let Some(b) = badge {
                                    nid.uFlags = NIF_INFO;
                                    copy_to_wide_buf(&b, &mut nid.szInfo);
                                    copy_to_wide_buf(&initial_tooltip, &mut nid.szInfoTitle);
                                    Shell_NotifyIconW(NIM_MODIFY, &nid);
                                }
                            }
                            TrayCommand::Destroy => {
                                break 'tray_loop;
                            }
                        }
                    }

                    while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
                        if msg.message == WM_APP + 1 {
                            let event = (msg.lParam as u32) & 0xFFFF;
                            match event {
                                WM_LBUTTONUP => {
                                    shared.dispatch_click();
                                }
                                WM_RBUTTONUP | WM_CONTEXTMENU => {
                                    SetForegroundWindow(hwnd);
                                    let hmenu = CreatePopupMenu();
                                    if hmenu != 0 {
                                        if let Ok(guard) = shared.menu.lock() {
                                            if let Some(menu) = guard.as_ref() {
                                                populate_win32_menu(hmenu, &menu.items);
                                            }
                                        }
                                        let mut pt = POINT { x: 0, y: 0 };
                                        GetCursorPos(&mut pt);
                                        let cmd = TrackPopupMenuEx(
                                            hmenu,
                                            TPM_RIGHTBUTTON
                                                | TPM_BOTTOMALIGN
                                                | TPM_NONOTIFY
                                                | TPM_RETURNCMD,
                                            pt.x,
                                            pt.y,
                                            hwnd,
                                            std::ptr::null(),
                                        );
                                        if cmd > 0 {
                                            shared.dispatch_menu_action(cmd as u64);
                                        }
                                        DestroyMenu(hmenu);
                                        PostMessageW(hwnd, WM_NULL, 0, 0);
                                    }
                                }
                                _ => {}
                            }
                        }
                        DispatchMessageW(&msg);
                    }

                    std::thread::sleep(std::time::Duration::from_millis(16));
                }

                Shell_NotifyIconW(NIM_DELETE, &nid);
                if hicon != 0 {
                    DestroyIcon(hicon);
                }
                DestroyWindow(hwnd);
            }
        });

        match init_rx.recv().ok()? {
            Ok(hwnd) => Some(Self {
                command_tx: tx,
                hwnd,
                thread_handle: Some(thread_handle),
            }),
            Err(_) => None,
        }
    }

    pub fn set_tooltip(&mut self, tooltip: String) {
        let _ = self.command_tx.send(TrayCommand::SetTooltip(tooltip));
        unsafe {
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
        }
    }

    pub fn set_menu(&mut self, menu: Option<&TrayMenu>) {
        let _ = self.command_tx.send(TrayCommand::SetMenu(menu.cloned()));
        unsafe {
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        let _ = self.command_tx.send(TrayCommand::SetVisible(visible));
        unsafe {
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
        }
    }

    pub fn set_badge(&mut self, badge: Option<String>) {
        let _ = self.command_tx.send(TrayCommand::SetBadge(badge));
        unsafe {
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
        }
    }
}

impl Drop for LiveTrayIcon {
    fn drop(&mut self) {
        let _ = self.command_tx.send(TrayCommand::Destroy);
        unsafe {
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
        }
        if let Some(handle) = self.thread_handle.take() {
            let _ = handle.join();
        }
    }
}

unsafe fn populate_win32_menu(parent: HMENU, items: &[TrayMenuItem]) {
    for item in items {
        if item.is_separator {
            AppendMenuW(parent, MF_SEPARATOR, 0, std::ptr::null());
        } else if !item.children.is_empty() {
            let sub = CreatePopupMenu();
            populate_win32_menu(sub, &item.children);
            let wide: Vec<u16> = item
                .label
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            AppendMenuW(parent, MF_POPUP, sub as usize, wide.as_ptr());
        } else {
            let mut flags = MF_STRING;
            if !item.enabled {
                flags |= MF_GRAYED;
            }
            if item.checked {
                flags |= MF_CHECKED;
            } else {
                flags |= MF_UNCHECKED;
            }
            let wide: Vec<u16> = item
                .label
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            AppendMenuW(parent, flags, item.id as usize, wide.as_ptr());
        }
    }
}

fn copy_to_wide_buf(src: &str, dest: &mut [u16]) {
    let wide: Vec<u16> = src.encode_utf16().collect();
    let len = wide.len().min(dest.len().saturating_sub(1));
    dest[..len].copy_from_slice(&wide[..len]);
    dest[len] = 0;
}

unsafe fn create_native_hicon(rgba: &[u8], width: u32, height: u32) -> HICON {
    if width == 0 || height == 0 || rgba.len() < (width * height * 4) as usize {
        return windows_sys::Win32::UI::WindowsAndMessaging::LoadIconW(
            0,
            windows_sys::Win32::UI::WindowsAndMessaging::IDI_APPLICATION,
        );
    }
    let mask = CreateBitmap(width as i32, height as i32, 1, 1, std::ptr::null());
    let color = CreateBitmap(
        width as i32,
        height as i32,
        1,
        32,
        rgba.as_ptr() as *const _,
    );
    let icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let hicon = CreateIconIndirect(&icon_info);
    DeleteObject(mask);
    DeleteObject(color);
    if hicon != 0 {
        hicon
    } else {
        windows_sys::Win32::UI::WindowsAndMessaging::LoadIconW(
            0,
            windows_sys::Win32::UI::WindowsAndMessaging::IDI_APPLICATION,
        )
    }
}
