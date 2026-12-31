//! Cross-platform native OS dialogs (file pickers, folder selectors, and message boxes).
//!
//! Provides native system dialogs across Linux (GTK / XDG Desktop Portal),
//! Windows (`comdlg32` / Win32 `GetOpenFileNameW` / `MessageBoxW`), and
//! macOS (AppKit `NSOpenPanel`, `NSSavePanel`, `NSAlert`).
//!
//! Includes a thread-safe mock override system (`set_dialog_mock_response`)
//! allowing automated CI and headless tests to verify dialog logic deterministically.

use std::path::PathBuf;
#[cfg(any(test, feature = "test-internals"))]
use std::sync::Mutex;

mod types;

#[cfg(any(windows, target_os = "macos", test))]
#[allow(dead_code)]
pub(crate) use types::DialogAsyncResult;
pub use types::{
    DialogFilter, DialogMockResponse, MessageBoxButtons, MessageBoxResult, MessageBoxType,
    OpenFileOptions, PickFolderOptions, SaveFileOptions,
};

#[cfg(any(windows, target_os = "macos", test))]
mod async_bridge;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod linux_backend;

#[cfg(windows)]
#[path = "windows.rs"]
mod windows_backend;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod macos_backend;

#[cfg(test)]
#[path = "tests.rs"]
mod async_bridge_tests;

#[cfg(any(test, feature = "test-internals"))]
static DIALOG_MOCK: Mutex<Option<DialogMockResponse>> = Mutex::new(None);

/// Sets an explicit mock response for testing.
///
/// NOTE: This hook is strictly feature-gated to `test-internals` and unit tests to prevent
/// unauthorized backdoor overrides in production release builds.
#[cfg(any(test, feature = "test-internals"))]
pub fn set_dialog_mock_response(response: Option<DialogMockResponse>) {
    let mut lock = DIALOG_MOCK.lock().unwrap();
    *lock = response;
}

#[cfg(any(test, feature = "test-internals"))]
fn check_mock_response() -> Option<DialogMockResponse> {
    DIALOG_MOCK.lock().unwrap().clone()
}

#[cfg(not(any(test, feature = "test-internals")))]
#[inline(always)]
fn check_mock_response() -> Option<DialogMockResponse> {
    None
}

/// Prompts user to select a single file to open.
pub fn open_file(options: OpenFileOptions) -> Option<PathBuf> {
    if let Some(DialogMockResponse::OpenFile(path)) = check_mock_response() {
        return path;
    }

    #[cfg(target_os = "linux")]
    {
        linux_backend::open_file(&options)
    }
    #[cfg(windows)]
    {
        windows_backend::open_file(&options)
    }
    #[cfg(target_os = "macos")]
    {
        macos_backend::open_file(&options)
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = options;
        None
    }
}

/// Prompts user to select multiple files to open.
pub fn open_multiple_files(options: OpenFileOptions) -> Vec<PathBuf> {
    if let Some(DialogMockResponse::OpenFiles(paths)) = check_mock_response() {
        return paths;
    }

    #[cfg(target_os = "linux")]
    {
        linux_backend::open_multiple_files(&options)
    }
    #[cfg(windows)]
    {
        windows_backend::open_multiple_files(&options)
    }
    #[cfg(target_os = "macos")]
    {
        macos_backend::open_multiple_files(&options)
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = options;
        Vec::new()
    }
}

/// Prompts user to choose a destination path for saving a file.
pub fn save_file(options: SaveFileOptions) -> Option<PathBuf> {
    if let Some(DialogMockResponse::SaveFile(path)) = check_mock_response() {
        return path;
    }

    #[cfg(target_os = "linux")]
    {
        linux_backend::save_file(&options)
    }
    #[cfg(windows)]
    {
        windows_backend::save_file(&options)
    }
    #[cfg(target_os = "macos")]
    {
        macos_backend::save_file(&options)
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = options;
        None
    }
}

/// Prompts user to choose a directory / folder.
pub fn pick_folder(options: PickFolderOptions) -> Option<PathBuf> {
    if let Some(DialogMockResponse::PickFolder(path)) = check_mock_response() {
        return path;
    }

    #[cfg(target_os = "linux")]
    {
        linux_backend::pick_folder(&options)
    }
    #[cfg(windows)]
    {
        windows_backend::pick_folder(&options)
    }
    #[cfg(target_os = "macos")]
    {
        macos_backend::pick_folder(&options)
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = options;
        None
    }
}

/// Shows a native operating system message alert / confirmation box.
pub fn show_message_box(
    title: &str,
    message: &str,
    box_type: MessageBoxType,
    buttons: MessageBoxButtons,
) -> MessageBoxResult {
    if let Some(DialogMockResponse::MessageBox(result)) = check_mock_response() {
        return result;
    }

    #[cfg(target_os = "linux")]
    {
        linux_backend::show_message_box(title, message, box_type, buttons)
    }
    #[cfg(windows)]
    {
        windows_backend::show_message_box(title, message, box_type, buttons)
    }
    #[cfg(target_os = "macos")]
    {
        macos_backend::show_message_box(title, message, box_type, buttons)
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = (title, message, box_type, buttons);
        MessageBoxResult::Ok
    }
}

/// Drains and invokes any completed asynchronous native dialog callbacks belonging to the
/// current UI thread (used by native Windows STA worker and macOS AppKit event loops).
pub fn poll_pending_dialog_callbacks() -> usize {
    #[cfg(any(windows, target_os = "macos", test))]
    {
        async_bridge::poll_current_thread()
    }
    #[cfg(not(any(windows, target_os = "macos", test)))]
    {
        0
    }
}

/// Non-blocking single-file open dialog safe to call inside UI event handlers without nesting `dialog.run()`.
pub fn open_file_async<F>(options: OpenFileOptions, callback: F)
where
    F: FnOnce(Option<PathBuf>) + 'static,
{
    if let Some(DialogMockResponse::OpenFile(path)) = check_mock_response() {
        callback(path);
        return;
    }

    #[cfg(all(target_os = "linux", feature = "gtk-compat"))]
    {
        linux_backend::open_file_async(&options, callback);
    }
    #[cfg(windows)]
    {
        windows_backend::open_file_async(options, callback);
    }
    #[cfg(target_os = "macos")]
    {
        macos_backend::open_file_async(options, callback);
    }
    #[cfg(not(any(
        all(target_os = "linux", feature = "gtk-compat"),
        windows,
        target_os = "macos"
    )))]
    {
        callback(open_file(options));
    }
}

/// Non-blocking multi-file open dialog safe to call inside UI event handlers without nesting `dialog.run()`.
pub fn open_multiple_files_async<F>(options: OpenFileOptions, callback: F)
where
    F: FnOnce(Vec<PathBuf>) + 'static,
{
    if let Some(DialogMockResponse::OpenFiles(paths)) = check_mock_response() {
        callback(paths);
        return;
    }

    #[cfg(all(target_os = "linux", feature = "gtk-compat"))]
    {
        linux_backend::open_multiple_files_async(&options, callback);
    }
    #[cfg(windows)]
    {
        windows_backend::open_multiple_files_async(options, callback);
    }
    #[cfg(target_os = "macos")]
    {
        macos_backend::open_multiple_files_async(options, callback);
    }
    #[cfg(not(any(
        all(target_os = "linux", feature = "gtk-compat"),
        windows,
        target_os = "macos"
    )))]
    {
        callback(open_multiple_files(options));
    }
}

/// Non-blocking file save dialog safe to call inside UI event handlers without nesting `dialog.run()`.
pub fn save_file_async<F>(options: SaveFileOptions, callback: F)
where
    F: FnOnce(Option<PathBuf>) + 'static,
{
    if let Some(DialogMockResponse::SaveFile(path)) = check_mock_response() {
        callback(path);
        return;
    }

    #[cfg(all(target_os = "linux", feature = "gtk-compat"))]
    {
        linux_backend::save_file_async(&options, callback);
    }
    #[cfg(windows)]
    {
        windows_backend::save_file_async(options, callback);
    }
    #[cfg(target_os = "macos")]
    {
        macos_backend::save_file_async(options, callback);
    }
    #[cfg(not(any(
        all(target_os = "linux", feature = "gtk-compat"),
        windows,
        target_os = "macos"
    )))]
    {
        callback(save_file(options));
    }
}

/// Non-blocking folder selection dialog safe to call inside UI event handlers without nesting `dialog.run()`.
pub fn pick_folder_async<F>(options: PickFolderOptions, callback: F)
where
    F: FnOnce(Option<PathBuf>) + 'static,
{
    if let Some(DialogMockResponse::PickFolder(path)) = check_mock_response() {
        callback(path);
        return;
    }

    #[cfg(all(target_os = "linux", feature = "gtk-compat"))]
    {
        linux_backend::pick_folder_async(&options, callback);
    }
    #[cfg(windows)]
    {
        windows_backend::pick_folder_async(options, callback);
    }
    #[cfg(target_os = "macos")]
    {
        macos_backend::pick_folder_async(options, callback);
    }
    #[cfg(not(any(
        all(target_os = "linux", feature = "gtk-compat"),
        windows,
        target_os = "macos"
    )))]
    {
        callback(pick_folder(options));
    }
}
