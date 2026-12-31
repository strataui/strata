use super::{
    async_bridge, DialogAsyncResult, DialogFilter, MessageBoxButtons, MessageBoxResult,
    MessageBoxType, OpenFileOptions, PickFolderOptions, SaveFileOptions,
};
use std::path::PathBuf;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST,
    OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDCANCEL, IDNO, IDOK, IDYES, MB_ICONERROR, MB_ICONINFORMATION,
    MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_OKCANCEL, MB_YESNO, MB_YESNOCANCEL,
};

struct StaComGuard(bool);

impl StaComGuard {
    unsafe fn enter() -> Self {
        let hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        // S_OK (0) or S_FALSE (1) means we must balance with CoUninitialize.
        Self(hr == 0 || hr == 1)
    }
}

impl Drop for StaComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn spawn_sta_dialog<W, F>(work: W, callback: F)
where
    W: FnOnce() -> DialogAsyncResult + Send + 'static,
    F: FnOnce(DialogAsyncResult) + 'static,
{
    if crate::native_controls::live_native_window_count() > 0 {
        let token = async_bridge::register_callback(Box::new(callback));
        let _ = std::thread::Builder::new()
            .name("strata-win32-dialog-sta".to_string())
            .spawn(move || {
                let _com = unsafe { StaComGuard::enter() };
                let res = work();
                async_bridge::deliver_result(token, res);
            });
    } else {
        let handle = std::thread::Builder::new()
            .name("strata-win32-dialog-sta".to_string())
            .spawn(move || {
                let _com = unsafe { StaComGuard::enter() };
                work()
            });
        let res = match handle {
            Ok(h) => h.join().unwrap_or(DialogAsyncResult::Single(None)),
            Err(_) => DialogAsyncResult::Single(None),
        };
        callback(res);
    }
}

pub fn open_file_async<F>(options: OpenFileOptions, callback: F)
where
    F: FnOnce(Option<PathBuf>) + 'static,
{
    spawn_sta_dialog(
        move || DialogAsyncResult::Single(open_file(&options)),
        move |res| match res {
            DialogAsyncResult::Single(p) => callback(p),
            DialogAsyncResult::Multiple(mut v) => callback(v.pop()),
        },
    );
}

pub fn open_multiple_files_async<F>(options: OpenFileOptions, callback: F)
where
    F: FnOnce(Vec<PathBuf>) + 'static,
{
    spawn_sta_dialog(
        move || DialogAsyncResult::Multiple(open_multiple_files(&options)),
        move |res| match res {
            DialogAsyncResult::Multiple(v) => callback(v),
            DialogAsyncResult::Single(p) => callback(p.into_iter().collect()),
        },
    );
}

pub fn save_file_async<F>(options: SaveFileOptions, callback: F)
where
    F: FnOnce(Option<PathBuf>) + 'static,
{
    spawn_sta_dialog(
        move || DialogAsyncResult::Single(save_file(&options)),
        move |res| match res {
            DialogAsyncResult::Single(p) => callback(p),
            DialogAsyncResult::Multiple(mut v) => callback(v.pop()),
        },
    );
}

pub fn pick_folder_async<F>(options: PickFolderOptions, callback: F)
where
    F: FnOnce(Option<PathBuf>) + 'static,
{
    spawn_sta_dialog(
        move || DialogAsyncResult::Single(pick_folder(&options)),
        move |res| match res {
            DialogAsyncResult::Single(p) => callback(p),
            DialogAsyncResult::Multiple(mut v) => callback(v.pop()),
        },
    );
}

pub fn open_file(options: &OpenFileOptions) -> Option<PathBuf> {
    let mut paths = run_open_dialog(options, false);
    paths.pop()
}

pub fn open_multiple_files(options: &OpenFileOptions) -> Vec<PathBuf> {
    run_open_dialog(options, true)
}

fn run_open_dialog(options: &OpenFileOptions, multiple: bool) -> Vec<PathBuf> {
    unsafe {
        let mut buf = vec![0u16; 65536];
        let filter = build_filter_string(&options.filters);
        let title = options.title.as_ref().map(|t| {
            t.encode_utf16()
                .chain(std::iter::once(0))
                .collect::<Vec<u16>>()
        });
        let dir = options
            .starting_directory
            .as_ref()
            .and_then(|d| d.to_str())
            .map(|s| {
                s.encode_utf16()
                    .chain(std::iter::once(0))
                    .collect::<Vec<u16>>()
            });

        let mut flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
        if multiple {
            flags |= OFN_ALLOWMULTISELECT;
        }

        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = crate::native_controls::active_win32_hwnd() as HWND;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrInitialDir = dir.as_ref().map(|d| d.as_ptr()).unwrap_or(std::ptr::null());
        ofn.lpstrTitle = title
            .as_ref()
            .map(|t| t.as_ptr())
            .unwrap_or(std::ptr::null());
        ofn.Flags = flags;

        if GetOpenFileNameW(&mut ofn) == 0 {
            return Vec::new();
        }

        parse_open_file_buffer(&buf)
    }
}

pub fn save_file(options: &SaveFileOptions) -> Option<PathBuf> {
    unsafe {
        let mut buf = vec![0u16; 4096];
        if let Some(default_name) = &options.default_name {
            let name_wide: Vec<u16> = default_name.encode_utf16().collect();
            let len = name_wide.len().min(buf.len().saturating_sub(1));
            buf[..len].copy_from_slice(&name_wide[..len]);
        }

        let filter = build_filter_string(&options.filters);
        let title = options.title.as_ref().map(|t| {
            t.encode_utf16()
                .chain(std::iter::once(0))
                .collect::<Vec<u16>>()
        });
        let dir = options
            .starting_directory
            .as_ref()
            .and_then(|d| d.to_str())
            .map(|s| {
                s.encode_utf16()
                    .chain(std::iter::once(0))
                    .collect::<Vec<u16>>()
            });

        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = crate::native_controls::active_win32_hwnd() as HWND;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrInitialDir = dir.as_ref().map(|d| d.as_ptr()).unwrap_or(std::ptr::null());
        ofn.lpstrTitle = title
            .as_ref()
            .map(|t| t.as_ptr())
            .unwrap_or(std::ptr::null());
        ofn.Flags = OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT;

        if GetSaveFileNameW(&mut ofn) == 0 {
            return None;
        }

        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let path_str = String::from_utf16_lossy(&buf[..end]);
        if path_str.is_empty() {
            None
        } else {
            Some(PathBuf::from(path_str))
        }
    }
}

pub fn pick_folder(options: &PickFolderOptions) -> Option<PathBuf> {
    // Fallback folder picker via Windows standard directory selection
    let mut open_opt = OpenFileOptions::new();
    open_opt.title = options.title.clone();
    open_opt.starting_directory = options.starting_directory.clone();
    open_file(&open_opt).and_then(|p| {
        if p.is_dir() {
            Some(p)
        } else {
            p.parent().map(|d| d.to_path_buf())
        }
    })
}

pub fn show_message_box(
    title: &str,
    message: &str,
    box_type: MessageBoxType,
    buttons: MessageBoxButtons,
) -> MessageBoxResult {
    unsafe {
        let wide_msg: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
        let wide_title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();

        let mut flags = match box_type {
            MessageBoxType::Info => MB_ICONINFORMATION,
            MessageBoxType::Warning => MB_ICONWARNING,
            MessageBoxType::Error => MB_ICONERROR,
            MessageBoxType::Question => MB_ICONQUESTION,
        };

        flags |= match buttons {
            MessageBoxButtons::Ok => MB_OK,
            MessageBoxButtons::OkCancel => MB_OKCANCEL,
            MessageBoxButtons::YesNo => MB_YESNO,
            MessageBoxButtons::YesNoCancel => MB_YESNOCANCEL,
        };

        let owner = crate::native_controls::active_win32_hwnd() as HWND;
        let res = MessageBoxW(owner, wide_msg.as_ptr(), wide_title.as_ptr(), flags);
        match res {
            IDOK => MessageBoxResult::Ok,
            IDCANCEL => MessageBoxResult::Cancel,
            IDYES => MessageBoxResult::Yes,
            IDNO => MessageBoxResult::No,
            _ => MessageBoxResult::Ok,
        }
    }
}

fn build_filter_string(filters: &[DialogFilter]) -> Vec<u16> {
    let mut out = Vec::new();
    for f in filters {
        out.extend(f.name.encode_utf16());
        out.push(0);
        let exts: Vec<String> = f.extensions.iter().map(|e| format!("*.{}", e)).collect();
        let ext_str = exts.join(";");
        out.extend(ext_str.encode_utf16());
        out.push(0);
    }
    if filters.is_empty() {
        out.extend("All Files (*.*)".encode_utf16());
        out.push(0);
        out.extend("*.*".encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

fn parse_open_file_buffer(buf: &[u16]) -> Vec<PathBuf> {
    let mut chunks = Vec::new();
    let mut start = 0;
    for i in 0..buf.len() {
        if buf[i] == 0 {
            if start == i {
                break;
            }
            chunks.push(String::from_utf16_lossy(&buf[start..i]));
            start = i + 1;
        }
    }
    if chunks.is_empty() {
        return Vec::new();
    }
    if chunks.len() == 1 {
        return vec![PathBuf::from(&chunks[0])];
    }
    let base_dir = PathBuf::from(&chunks[0]);
    chunks[1..]
        .iter()
        .map(|filename| base_dir.join(filename))
        .collect()
}
