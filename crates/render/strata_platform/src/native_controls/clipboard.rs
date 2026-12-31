use std::sync::{Mutex, OnceLock};

#[cfg(target_os = "macos")]
use super::macos_objc;

static FALLBACK_CLIPBOARD: OnceLock<Mutex<Option<String>>> = OnceLock::new();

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
