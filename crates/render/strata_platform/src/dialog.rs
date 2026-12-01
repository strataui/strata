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

/// File type filter used by file picker dialogs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

impl DialogFilter {
    /// Creates a new filter with a human-readable display name and allowed file extensions.
    pub fn new(name: impl Into<String>, extensions: &[&str]) -> Self {
        Self {
            name: name.into(),
            extensions: extensions
                .iter()
                .map(|ext| ext.trim_start_matches('.').to_string())
                .collect(),
        }
    }
}

/// Configuration options for opening files.
#[derive(Debug, Clone, Default)]
pub struct OpenFileOptions {
    pub title: Option<String>,
    pub starting_directory: Option<PathBuf>,
    pub filters: Vec<DialogFilter>,
    pub multiple: bool,
}

impl OpenFileOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.starting_directory = Some(directory.into());
        self
    }

    pub fn with_filter(mut self, name: impl Into<String>, extensions: &[&str]) -> Self {
        self.filters.push(DialogFilter::new(name, extensions));
        self
    }

    pub fn with_multiple(mut self, multiple: bool) -> Self {
        self.multiple = multiple;
        self
    }
}

/// Configuration options for saving a file.
#[derive(Debug, Clone, Default)]
pub struct SaveFileOptions {
    pub title: Option<String>,
    pub starting_directory: Option<PathBuf>,
    pub default_name: Option<String>,
    pub filters: Vec<DialogFilter>,
}

impl SaveFileOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.starting_directory = Some(directory.into());
        self
    }

    pub fn with_default_name(mut self, default_name: impl Into<String>) -> Self {
        self.default_name = Some(default_name.into());
        self
    }

    pub fn with_filter(mut self, name: impl Into<String>, extensions: &[&str]) -> Self {
        self.filters.push(DialogFilter::new(name, extensions));
        self
    }
}

/// Configuration options for selecting a folder.
#[derive(Debug, Clone, Default)]
pub struct PickFolderOptions {
    pub title: Option<String>,
    pub starting_directory: Option<PathBuf>,
}

impl PickFolderOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.starting_directory = Some(directory.into());
        self
    }
}

/// Semantic type of message box or alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MessageBoxType {
    #[default]
    Info,
    Warning,
    Error,
    Question,
}

/// Set of buttons to present in a message box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MessageBoxButtons {
    #[default]
    Ok,
    OkCancel,
    YesNo,
    YesNoCancel,
}

/// Result returned when a user interacts with a message box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageBoxResult {
    Ok,
    Cancel,
    Yes,
    No,
}

/// Mock response for automated test suites.
#[derive(Debug, Clone)]
pub enum DialogMockResponse {
    OpenFile(Option<PathBuf>),
    OpenFiles(Vec<PathBuf>),
    SaveFile(Option<PathBuf>),
    PickFolder(Option<PathBuf>),
    MessageBox(MessageBoxResult),
}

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

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub(crate) enum DialogAsyncResult {
    Single(Option<PathBuf>),
    Multiple(Vec<PathBuf>),
}

#[allow(dead_code)]
type DialogCompletionFn = Box<dyn FnOnce(DialogAsyncResult)>;

#[cfg(any(windows, target_os = "macos", test))]
mod async_bridge {
    use super::*;
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};

    static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
    static COMPLETED: OnceLock<Mutex<VecDeque<(u64, DialogAsyncResult)>>> = OnceLock::new();

    thread_local! {
        static PENDING: RefCell<HashMap<u64, DialogCompletionFn>> = RefCell::new(HashMap::new());
    }

    fn completed_queue() -> &'static Mutex<VecDeque<(u64, DialogAsyncResult)>> {
        COMPLETED.get_or_init(|| Mutex::new(VecDeque::new()))
    }

    pub fn register_callback(cb: DialogCompletionFn) -> u64 {
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        PENDING.with(|map| {
            map.borrow_mut().insert(token, cb);
        });
        token
    }

    pub fn deliver_result(token: u64, result: DialogAsyncResult) {
        completed_queue()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back((token, result));
        crate::native_controls::notify_all_windows_dirty();
    }

    pub fn invoke_on_current_thread(token: u64, result: DialogAsyncResult) -> bool {
        let cb = PENDING.with(|map| map.borrow_mut().remove(&token));
        if let Some(f) = cb {
            f(result);
            true
        } else {
            false
        }
    }

    pub fn poll_current_thread() -> usize {
        let mut ready: Vec<(u64, DialogAsyncResult)> = Vec::new();
        let mut remaining: VecDeque<(u64, DialogAsyncResult)> = VecDeque::new();
        {
            let mut q = completed_queue().lock().unwrap_or_else(|e| e.into_inner());
            while let Some((token, res)) = q.pop_front() {
                let is_mine = PENDING.with(|map| map.borrow().contains_key(&token));
                if is_mine {
                    ready.push((token, res));
                } else {
                    remaining.push_back((token, res));
                }
            }
            *q = remaining;
        }
        let mut count = 0usize;
        for (token, res) in ready {
            if invoke_on_current_thread(token, res) {
                count += 1;
            }
        }
        count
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

#[cfg(all(target_os = "linux", feature = "gtk-compat"))]
mod linux_backend {
    use super::*;
    use gtk::prelude::*;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    fn active_parent_window() -> Option<gtk::Window> {
        let windows: Vec<gtk::Window> = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Window>().ok())
            .collect();
        windows
            .iter()
            .find(|w| w.is_visible() && w.is_active())
            .cloned()
            .or_else(|| windows.into_iter().find(|w| w.is_visible()))
    }

    fn create_file_chooser(
        title: &str,
        action: gtk::FileChooserAction,
        accept_label: &str,
        filters: &[DialogFilter],
        starting_directory: Option<&PathBuf>,
    ) -> gtk::FileChooserNative {
        let parent = active_parent_window();
        let dialog = gtk::FileChooserNative::new(
            Some(title),
            parent.as_ref(),
            action,
            Some(accept_label),
            Some("Cancel"),
        );
        apply_filters(&dialog, filters);
        if let Some(dir) = starting_directory {
            dialog.set_current_folder(dir);
        }
        dialog
    }

    fn build_open_dialog(options: &OpenFileOptions, multiple: bool) -> gtk::FileChooserNative {
        let default_title = if multiple { "Open Files" } else { "Open File" };
        let dialog = create_file_chooser(
            options.title.as_deref().unwrap_or(default_title),
            gtk::FileChooserAction::Open,
            "Open",
            &options.filters,
            options.starting_directory.as_ref(),
        );
        if multiple {
            dialog.set_select_multiple(true);
        }
        dialog
    }

    fn build_save_dialog(options: &SaveFileOptions) -> gtk::FileChooserNative {
        let dialog = create_file_chooser(
            options.title.as_deref().unwrap_or("Save File"),
            gtk::FileChooserAction::Save,
            "Save",
            &options.filters,
            options.starting_directory.as_ref(),
        );
        dialog.set_do_overwrite_confirmation(true);
        if let Some(name) = &options.default_name {
            dialog.set_current_name(name);
        }
        dialog
    }

    fn build_folder_dialog(options: &PickFolderOptions) -> gtk::FileChooserNative {
        create_file_chooser(
            options.title.as_deref().unwrap_or("Select Folder"),
            gtk::FileChooserAction::SelectFolder,
            "Select",
            &[],
            options.starting_directory.as_ref(),
        )
    }

    fn run_native_dialog_async<T: 'static>(
        dialog: gtk::FileChooserNative,
        on_accept: impl FnOnce(&gtk::FileChooserNative) -> T + 'static,
        empty: impl FnOnce() -> T + 'static,
        callback: impl FnOnce(T) + 'static,
    ) {
        if !gtk::is_initialized() {
            callback(empty());
            return;
        }
        // Keep a strong handle to the native dialog until the user picks or cancels,
        // and use non-blocking show() + connect_response so we never enter a nested
        // gtk::dialog::run() loop while AppRuntime event borrows are active.
        let keep_dlg = Rc::new(RefCell::new(Some(dialog.clone())));
        let accept_cell = Rc::new(RefCell::new(Some(on_accept)));
        let empty_cell = Rc::new(RefCell::new(Some(empty)));
        let cb_cell = Rc::new(RefCell::new(Some(callback)));

        let keep_dlg_cb = keep_dlg.clone();
        dialog.connect_response(move |dlg, response| {
            let value = if response == gtk::ResponseType::Accept {
                accept_cell.borrow_mut().take().map(|f| f(dlg))
            } else {
                empty_cell.borrow_mut().take().map(|f| f())
            };
            dlg.hide();
            dlg.destroy();
            let _ = keep_dlg_cb.borrow_mut().take();
            if let (Some(v), Some(cb)) = (value, cb_cell.borrow_mut().take()) {
                cb(v);
                crate::gtk_window::post_platform_event(crate::events::PlatformEvent::AnimationTick);
            }
        });
        dialog.show();
    }

    pub fn open_file(options: &OpenFileOptions) -> Option<PathBuf> {
        if !gtk::is_initialized() {
            return None;
        }
        let dialog = build_open_dialog(options, false);
        let response = dialog.run();
        if response == gtk::ResponseType::Accept {
            dialog.filename()
        } else {
            None
        }
    }

    pub fn open_multiple_files(options: &OpenFileOptions) -> Vec<PathBuf> {
        if !gtk::is_initialized() {
            return Vec::new();
        }
        let dialog = build_open_dialog(options, true);
        let response = dialog.run();
        if response == gtk::ResponseType::Accept {
            dialog.filenames()
        } else {
            Vec::new()
        }
    }

    pub fn save_file(options: &SaveFileOptions) -> Option<PathBuf> {
        if !gtk::is_initialized() {
            return None;
        }
        let dialog = build_save_dialog(options);
        let response = dialog.run();
        if response == gtk::ResponseType::Accept {
            dialog.filename()
        } else {
            None
        }
    }

    pub fn pick_folder(options: &PickFolderOptions) -> Option<PathBuf> {
        if !gtk::is_initialized() {
            return None;
        }
        let dialog = build_folder_dialog(options);
        let response = dialog.run();
        if response == gtk::ResponseType::Accept {
            dialog.filename()
        } else {
            None
        }
    }

    pub fn open_file_async<F: FnOnce(Option<PathBuf>) + 'static>(
        options: &OpenFileOptions,
        callback: F,
    ) {
        if !gtk::is_initialized() {
            callback(None);
            return;
        }
        run_native_dialog_async(
            build_open_dialog(options, false),
            |dlg| dlg.filename(),
            || None,
            callback,
        );
    }

    pub fn open_multiple_files_async<F: FnOnce(Vec<PathBuf>) + 'static>(
        options: &OpenFileOptions,
        callback: F,
    ) {
        if !gtk::is_initialized() {
            callback(Vec::new());
            return;
        }
        run_native_dialog_async(
            build_open_dialog(options, true),
            |dlg| dlg.filenames(),
            Vec::new,
            callback,
        );
    }

    pub fn save_file_async<F: FnOnce(Option<PathBuf>) + 'static>(
        options: &SaveFileOptions,
        callback: F,
    ) {
        if !gtk::is_initialized() {
            callback(None);
            return;
        }
        run_native_dialog_async(
            build_save_dialog(options),
            |dlg| dlg.filename(),
            || None,
            callback,
        );
    }

    pub fn pick_folder_async<F: FnOnce(Option<PathBuf>) + 'static>(
        options: &PickFolderOptions,
        callback: F,
    ) {
        if !gtk::is_initialized() {
            callback(None);
            return;
        }
        run_native_dialog_async(
            build_folder_dialog(options),
            |dlg| dlg.filename(),
            || None,
            callback,
        );
    }

    pub fn show_message_box(
        title: &str,
        message: &str,
        box_type: MessageBoxType,
        buttons: MessageBoxButtons,
    ) -> MessageBoxResult {
        if !gtk::is_initialized() {
            return MessageBoxResult::Ok;
        }
        let message_type = match box_type {
            MessageBoxType::Info => gtk::MessageType::Info,
            MessageBoxType::Warning => gtk::MessageType::Warning,
            MessageBoxType::Error => gtk::MessageType::Error,
            MessageBoxType::Question => gtk::MessageType::Question,
        };
        let buttons_type = match buttons {
            MessageBoxButtons::Ok => gtk::ButtonsType::Ok,
            MessageBoxButtons::OkCancel => gtk::ButtonsType::OkCancel,
            MessageBoxButtons::YesNo => gtk::ButtonsType::YesNo,
            MessageBoxButtons::YesNoCancel => gtk::ButtonsType::None,
        };
        let dialog = gtk::MessageDialog::new(
            active_parent_window().as_ref(),
            gtk::DialogFlags::MODAL,
            message_type,
            buttons_type,
            message,
        );
        dialog.set_title(title);
        if buttons == MessageBoxButtons::YesNoCancel {
            dialog.add_button("Yes", gtk::ResponseType::Yes);
            dialog.add_button("No", gtk::ResponseType::No);
            dialog.add_button("Cancel", gtk::ResponseType::Cancel);
        }
        let response = dialog.run();
        dialog.close();
        match response {
            gtk::ResponseType::Ok | gtk::ResponseType::Accept => MessageBoxResult::Ok,
            gtk::ResponseType::Yes => MessageBoxResult::Yes,
            gtk::ResponseType::No => MessageBoxResult::No,
            _ => MessageBoxResult::Cancel,
        }
    }

    fn apply_filters(dialog: &gtk::FileChooserNative, filters: &[DialogFilter]) {
        for f in filters {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some(&f.name));
            for ext in &f.extensions {
                filter.add_pattern(&format!("*.{}", ext));
                filter.add_pattern(&format!("*.{}", ext.to_uppercase()));
            }
            dialog.add_filter(filter);
        }
    }
}

#[cfg(all(target_os = "linux", not(feature = "gtk-compat")))]
mod linux_backend {
    use super::*;
    use std::path::PathBuf;

    pub fn open_file(_options: &OpenFileOptions) -> Option<PathBuf> {
        None
    }

    pub fn open_multiple_files(_options: &OpenFileOptions) -> Vec<PathBuf> {
        Vec::new()
    }

    pub fn save_file(_options: &SaveFileOptions) -> Option<PathBuf> {
        None
    }

    pub fn pick_folder(_options: &PickFolderOptions) -> Option<PathBuf> {
        None
    }

    pub fn show_message_box(
        _title: &str,
        _message: &str,
        _box_type: MessageBoxType,
        _buttons: MessageBoxButtons,
    ) -> MessageBoxResult {
        MessageBoxResult::Ok
    }
}

#[cfg(windows)]
mod windows_backend {
    use super::*;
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
}

#[cfg(target_os = "macos")]
mod macos_backend {
    use super::*;
    use std::ffi::{c_char, c_void, CString};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {
        static NSApp: *mut c_void;
    }

    #[link(name = "System")]
    extern "C" {
        static _NSConcreteStackBlock: *const c_void;
        static _dispatch_main_q: u8;
        fn dispatch_async_f(
            queue: *mut c_void,
            context: *mut c_void,
            work: unsafe extern "C" fn(*mut c_void),
        );
        fn dispatch_sync_f(
            queue: *mut c_void,
            context: *mut c_void,
            work: unsafe extern "C" fn(*mut c_void),
        );
    }

    #[inline]
    unsafe fn main_dispatch_queue() -> *mut c_void {
        (&_dispatch_main_q as *const u8) as *mut c_void
    }

    unsafe fn is_main_thread() -> bool {
        let thread_cls = objc_getClass(b"NSThread\0".as_ptr() as *const c_char);
        if thread_cls.is_null() {
            return false;
        }
        let is_main_sel = sel_registerName(b"isMainThread\0".as_ptr() as *const c_char);
        let msg_bool: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i8 =
            std::mem::transmute(objc_msgSend as *const ());
        msg_bool(thread_cls, is_main_sel) != 0
    }

    unsafe fn is_appkit_initialized() -> bool {
        !NSApp.is_null()
    }

    /// Runs `f` synchronously on the AppKit main thread, dispatching via GCD `dispatch_sync_f`
    /// when invoked from a background worker thread instead of silently returning `None`.
    fn run_on_main_sync<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
        unsafe {
            if !is_appkit_initialized() {
                return None;
            }
            if is_main_thread() {
                return Some(f());
            }

            struct SyncWork<R> {
                work: Option<Box<dyn FnOnce() -> R + Send>>,
                result: Option<R>,
            }
            unsafe extern "C" fn trampoline<R>(ctx: *mut c_void) {
                let state = &mut *(ctx as *mut SyncWork<R>);
                if let Some(work) = state.work.take() {
                    state.result = Some(work());
                }
            }

            let mut state = SyncWork {
                work: Some(Box::new(f)),
                result: None,
            };
            dispatch_sync_f(
                main_dispatch_queue(),
                (&mut state as *mut SyncWork<R>) as *mut c_void,
                trampoline::<R>,
            );
            state.result
        }
    }

    fn dispatch_main_async(f: impl FnOnce() + Send + 'static) {
        unsafe {
            struct AsyncWork {
                work: Box<dyn FnOnce() + Send>,
            }
            unsafe extern "C" fn trampoline(ctx: *mut c_void) {
                let boxed = Box::from_raw(ctx as *mut AsyncWork);
                (boxed.work)();
            }
            let ctx = Box::into_raw(Box::new(AsyncWork { work: Box::new(f) })) as *mut c_void;
            dispatch_async_f(main_dispatch_queue(), ctx, trampoline);
        }
    }

    #[derive(Clone, Copy)]
    enum PanelKind {
        OpenSingle,
        OpenMultiple,
        Save,
        PickFolder,
    }

    enum PanelDelivery {
        MainThreadToken(u64),
        Channel(std::sync::mpsc::Sender<DialogAsyncResult>),
    }

    struct PanelCompletionState {
        panel: usize, // Retained NSPanel* as usize for Send
        kind: PanelKind,
        delivery: Option<PanelDelivery>,
    }

    impl Drop for PanelCompletionState {
        fn drop(&mut self) {
            if let Some(delivery) = self.delivery.take() {
                let empty = match self.kind {
                    PanelKind::OpenMultiple => DialogAsyncResult::Multiple(Vec::new()),
                    _ => DialogAsyncResult::Single(None),
                };
                deliver_panel_result(delivery, empty);
            }
            if self.panel != 0 {
                unsafe {
                    objc_release(self.panel as *mut c_void);
                }
                self.panel = 0;
            }
        }
    }

    fn deliver_panel_result(delivery: PanelDelivery, result: DialogAsyncResult) {
        match delivery {
            PanelDelivery::MainThreadToken(token) => {
                if !async_bridge::invoke_on_current_thread(token, result.clone()) {
                    async_bridge::deliver_result(token, result);
                }
            }
            PanelDelivery::Channel(tx) => {
                let _ = tx.send(result);
            }
        }
    }

    #[repr(C)]
    struct BlockDescriptor {
        reserved: usize,
        size: usize,
        copy_helper: unsafe extern "C" fn(*mut c_void, *const c_void),
        dispose_helper: unsafe extern "C" fn(*mut c_void),
    }

    #[repr(C)]
    struct PanelCompletionBlock {
        isa: *const c_void,
        flags: i32,
        reserved: i32,
        invoke: unsafe extern "C" fn(*mut PanelCompletionBlock, isize),
        descriptor: *const BlockDescriptor,
        payload: *const Mutex<Option<PanelCompletionState>>,
    }

    unsafe extern "C" fn panel_block_copy(_dst: *mut c_void, src: *const c_void) {
        let src_blk = &*(src as *const PanelCompletionBlock);
        if !src_blk.payload.is_null() {
            Arc::increment_strong_count(src_blk.payload);
        }
    }

    unsafe extern "C" fn panel_block_dispose(blk: *mut c_void) {
        let blk = &*(blk as *const PanelCompletionBlock);
        if !blk.payload.is_null() {
            let _ = Arc::from_raw(blk.payload);
        }
    }

    unsafe extern "C" fn panel_block_invoke(blk: *mut PanelCompletionBlock, response: isize) {
        if blk.is_null() || (*blk).payload.is_null() {
            return;
        }
        let arc_ref = &*(*blk).payload;
        let state_opt = arc_ref
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(mut state) = state_opt {
            let panel = state.panel as *mut c_void;
            let result = if response == 1 && !panel.is_null() {
                match state.kind {
                    PanelKind::OpenSingle => {
                        let urls = panel_selected_urls(panel);
                        DialogAsyncResult::Single(urls.into_iter().next())
                    }
                    PanelKind::OpenMultiple => {
                        DialogAsyncResult::Multiple(panel_selected_urls(panel))
                    }
                    PanelKind::Save | PanelKind::PickFolder => {
                        DialogAsyncResult::Single(panel_selected_url(panel))
                    }
                }
            } else {
                match state.kind {
                    PanelKind::OpenMultiple => DialogAsyncResult::Multiple(Vec::new()),
                    _ => DialogAsyncResult::Single(None),
                }
            };
            if let Some(delivery) = state.delivery.take() {
                deliver_panel_result(delivery, result);
            }
            // Dropping `state` here releases the retained `panel`.
        }
    }

    static PANEL_BLOCK_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
        reserved: 0,
        size: std::mem::size_of::<PanelCompletionBlock>(),
        copy_helper: panel_block_copy,
        dispose_helper: panel_block_dispose,
    };

    unsafe fn objc_retain(obj: *mut c_void) {
        if !obj.is_null() {
            let sel = sel_registerName(b"retain\0".as_ptr() as *const c_char);
            let msg: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let _ = msg(obj, sel);
        }
    }

    unsafe fn objc_release(obj: *mut c_void) {
        if !obj.is_null() {
            let sel = sel_registerName(b"release\0".as_ptr() as *const c_char);
            let msg: unsafe extern "C" fn(*mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());
            msg(obj, sel);
        }
    }

    unsafe fn set_panel_directory(panel: *mut c_void, dir: Option<&PathBuf>) {
        let Some(dir_path) = dir else {
            return;
        };
        let Some(dir_str) = dir_path.to_str() else {
            return;
        };
        let url_cls = objc_getClass(b"NSURL\0".as_ptr() as *const c_char);
        if url_cls.is_null() {
            return;
        }
        let file_url_sel =
            sel_registerName(b"fileURLWithPath:isDirectory:\0".as_ptr() as *const c_char);
        let msg_url: unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            *mut c_void,
            bool,
        ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());
        let ns_dir = ns_string(dir_str);
        let url = msg_url(url_cls, file_url_sel, ns_dir, true);
        if !url.is_null() {
            let set_dir_sel = sel_registerName(b"setDirectoryURL:\0".as_ptr() as *const c_char);
            let msg_set: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());
            msg_set(panel, set_dir_sel, url);
        }
    }

    unsafe fn build_open_panel(
        options: &OpenFileOptions,
        can_files: bool,
        can_dirs: bool,
        multiple: bool,
    ) -> *mut c_void {
        let panel_cls = objc_getClass(b"NSOpenPanel\0".as_ptr() as *const c_char);
        if panel_cls.is_null() {
            return std::ptr::null_mut();
        }
        let open_sel = sel_registerName(b"openPanel\0".as_ptr() as *const c_char);
        let msg_open: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let panel = msg_open(panel_cls, open_sel);
        if panel.is_null() {
            return std::ptr::null_mut();
        }

        let msg_set_bool: unsafe extern "C" fn(*mut c_void, *mut c_void, bool) =
            std::mem::transmute(objc_msgSend as *const ());
        msg_set_bool(
            panel,
            sel_registerName(b"setCanChooseFiles:\0".as_ptr() as *const c_char),
            can_files,
        );
        msg_set_bool(
            panel,
            sel_registerName(b"setCanChooseDirectories:\0".as_ptr() as *const c_char),
            can_dirs,
        );
        msg_set_bool(
            panel,
            sel_registerName(b"setAllowsMultipleSelection:\0".as_ptr() as *const c_char),
            multiple,
        );

        if let Some(title) = &options.title {
            let set_title_sel = sel_registerName(b"setTitle:\0".as_ptr() as *const c_char);
            let ns_title = ns_string(title);
            let msg_set_title: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());
            msg_set_title(panel, set_title_sel, ns_title);
        }
        set_panel_directory(panel, options.starting_directory.as_ref());
        panel
    }

    unsafe fn build_save_panel(options: &SaveFileOptions) -> *mut c_void {
        let panel_cls = objc_getClass(b"NSSavePanel\0".as_ptr() as *const c_char);
        if panel_cls.is_null() {
            return std::ptr::null_mut();
        }
        let save_sel = sel_registerName(b"savePanel\0".as_ptr() as *const c_char);
        let msg_save: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let panel = msg_save(panel_cls, save_sel);
        if panel.is_null() {
            return std::ptr::null_mut();
        }

        let msg_set_str: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());
        if let Some(title) = &options.title {
            let set_title_sel = sel_registerName(b"setTitle:\0".as_ptr() as *const c_char);
            msg_set_str(panel, set_title_sel, ns_string(title));
        }
        if let Some(name) = &options.default_name {
            let set_name_sel =
                sel_registerName(b"setNameFieldStringValue:\0".as_ptr() as *const c_char);
            msg_set_str(panel, set_name_sel, ns_string(name));
        }
        set_panel_directory(panel, options.starting_directory.as_ref());
        panel
    }

    unsafe fn begin_panel_with_completion(
        panel: *mut c_void,
        kind: PanelKind,
        delivery: PanelDelivery,
    ) {
        if panel.is_null() {
            let empty = match kind {
                PanelKind::OpenMultiple => DialogAsyncResult::Multiple(Vec::new()),
                _ => DialogAsyncResult::Single(None),
            };
            deliver_panel_result(delivery, empty);
            return;
        }
        objc_retain(panel);
        let payload_arc = Arc::new(Mutex::new(Some(PanelCompletionState {
            panel: panel as usize,
            kind,
            delivery: Some(delivery),
        })));
        let payload_raw = Arc::into_raw(payload_arc);

        // BLOCK_HAS_COPY_DISPOSE = 1 << 25
        let mut block = PanelCompletionBlock {
            isa: (&_NSConcreteStackBlock as *const *const c_void) as *const c_void,
            flags: 1 << 25,
            reserved: 0,
            invoke: panel_block_invoke,
            descriptor: &PANEL_BLOCK_DESCRIPTOR,
            payload: payload_raw,
        };

        let begin_sel =
            sel_registerName(b"beginWithCompletionHandler:\0".as_ptr() as *const c_char);
        let msg_begin: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());
        msg_begin(
            panel,
            begin_sel,
            (&mut block as *mut PanelCompletionBlock) as *mut c_void,
        );

        // Release our stack-owned strong reference; AppKit's Block_copy owns its own refcount.
        let _ = Arc::from_raw(payload_raw);
    }

    fn run_panel_async_request<B, F>(kind: PanelKind, build_panel: B, callback: F)
    where
        B: FnOnce() -> *mut c_void + Send + 'static,
        F: FnOnce(DialogAsyncResult) + 'static,
    {
        unsafe {
            if !is_appkit_initialized() {
                let empty = match kind {
                    PanelKind::OpenMultiple => DialogAsyncResult::Multiple(Vec::new()),
                    _ => DialogAsyncResult::Single(None),
                };
                callback(empty);
                return;
            }
            if is_main_thread() {
                let token = async_bridge::register_callback(Box::new(callback));
                let panel = build_panel();
                begin_panel_with_completion(panel, kind, PanelDelivery::MainThreadToken(token));
            } else {
                // Off-thread caller: present non-blockingly on AppKit main queue via GCD +
                // beginWithCompletionHandler: and deliver back to the calling worker thread.
                let (tx, rx) = std::sync::mpsc::channel();
                dispatch_main_async(move || {
                    let panel = build_panel();
                    begin_panel_with_completion(panel, kind, PanelDelivery::Channel(tx));
                });
                let empty = match kind {
                    PanelKind::OpenMultiple => DialogAsyncResult::Multiple(Vec::new()),
                    _ => DialogAsyncResult::Single(None),
                };
                let result = rx.recv().unwrap_or(empty);
                callback(result);
            }
        }
    }

    pub fn open_file_async<F>(options: OpenFileOptions, callback: F)
    where
        F: FnOnce(Option<PathBuf>) + 'static,
    {
        run_panel_async_request(
            PanelKind::OpenSingle,
            move || unsafe { build_open_panel(&options, true, false, false) },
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
        run_panel_async_request(
            PanelKind::OpenMultiple,
            move || unsafe { build_open_panel(&options, true, false, true) },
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
        run_panel_async_request(
            PanelKind::Save,
            move || unsafe { build_save_panel(&options) },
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
        let open_opts = OpenFileOptions {
            title: options.title,
            starting_directory: options.starting_directory,
            filters: Vec::new(),
            multiple: false,
        };
        run_panel_async_request(
            PanelKind::PickFolder,
            move || unsafe { build_open_panel(&open_opts, false, true, false) },
            move |res| match res {
                DialogAsyncResult::Single(p) => callback(p),
                DialogAsyncResult::Multiple(mut v) => callback(v.pop()),
            },
        );
    }

    unsafe fn panel_selected_urls(panel: *mut c_void) -> Vec<PathBuf> {
        let urls_sel = sel_registerName(b"URLs\0".as_ptr() as *const c_char);
        let msg_urls: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let urls_array = msg_urls(panel, urls_sel);
        parse_ns_array_urls(urls_array)
    }

    unsafe fn panel_selected_url(panel: *mut c_void) -> Option<PathBuf> {
        let url_sel = sel_registerName(b"URL\0".as_ptr() as *const c_char);
        let msg_url: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let url = msg_url(panel, url_sel);
        path_from_ns_url(url)
    }

    pub fn open_file(options: &OpenFileOptions) -> Option<PathBuf> {
        let mut files = run_open_panel(options, false);
        files.pop()
    }

    pub fn open_multiple_files(options: &OpenFileOptions) -> Vec<PathBuf> {
        run_open_panel(options, true)
    }

    fn run_open_panel(options: &OpenFileOptions, multiple: bool) -> Vec<PathBuf> {
        let opts = options.clone();
        run_on_main_sync(move || unsafe {
            let panel = build_open_panel(&opts, true, false, multiple);
            if panel.is_null() {
                return Vec::new();
            }
            let run_modal_sel = sel_registerName(b"runModal\0".as_ptr() as *const c_char);
            let msg_run: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize =
                std::mem::transmute(objc_msgSend as *const ());
            let response = msg_run(panel, run_modal_sel);
            if response != 1 {
                return Vec::new();
            }
            panel_selected_urls(panel)
        })
        .unwrap_or_default()
    }

    pub fn save_file(options: &SaveFileOptions) -> Option<PathBuf> {
        let opts = options.clone();
        run_on_main_sync(move || unsafe {
            let panel = build_save_panel(&opts);
            if panel.is_null() {
                return None;
            }
            let run_modal_sel = sel_registerName(b"runModal\0".as_ptr() as *const c_char);
            let msg_run: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize =
                std::mem::transmute(objc_msgSend as *const ());
            let response = msg_run(panel, run_modal_sel);
            if response != 1 {
                return None;
            }
            panel_selected_url(panel)
        })
        .flatten()
    }

    pub fn pick_folder(options: &PickFolderOptions) -> Option<PathBuf> {
        let open_opts = OpenFileOptions {
            title: options.title.clone(),
            starting_directory: options.starting_directory.clone(),
            filters: Vec::new(),
            multiple: false,
        };
        run_on_main_sync(move || unsafe {
            let panel = build_open_panel(&open_opts, false, true, false);
            if panel.is_null() {
                return None;
            }
            let run_modal_sel = sel_registerName(b"runModal\0".as_ptr() as *const c_char);
            let msg_run: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize =
                std::mem::transmute(objc_msgSend as *const ());
            let response = msg_run(panel, run_modal_sel);
            if response != 1 {
                return None;
            }
            panel_selected_url(panel)
        })
        .flatten()
    }

    pub fn show_message_box(
        title: &str,
        message: &str,
        _box_type: MessageBoxType,
        buttons: MessageBoxButtons,
    ) -> MessageBoxResult {
        let title_owned = title.to_string();
        let message_owned = message.to_string();
        run_on_main_sync(move || unsafe {
            let alert_cls = objc_getClass(b"NSAlert\0".as_ptr() as *const c_char);
            if alert_cls.is_null() {
                return MessageBoxResult::Ok;
            }
            let alloc_sel = sel_registerName(b"alloc\0".as_ptr() as *const c_char);
            let init_sel = sel_registerName(b"init\0".as_ptr() as *const c_char);
            let msg_alloc: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let alert_inst = msg_alloc(alert_cls, alloc_sel);
            let alert = msg_alloc(alert_inst, init_sel);

            let set_msg_sel = sel_registerName(b"setMessageText:\0".as_ptr() as *const c_char);
            let ns_title = ns_string(&title_owned);
            let msg_set_str: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());
            msg_set_str(alert, set_msg_sel, ns_title);

            let set_info_sel =
                sel_registerName(b"setInformativeText:\0".as_ptr() as *const c_char);
            let ns_msg = ns_string(&message_owned);
            msg_set_str(alert, set_info_sel, ns_msg);

            let add_btn_sel = sel_registerName(b"addButtonWithTitle:\0".as_ptr() as *const c_char);
            match buttons {
                MessageBoxButtons::Ok => {
                    msg_set_str(alert, add_btn_sel, ns_string("OK"));
                }
                MessageBoxButtons::OkCancel => {
                    msg_set_str(alert, add_btn_sel, ns_string("OK"));
                    msg_set_str(alert, add_btn_sel, ns_string("Cancel"));
                }
                MessageBoxButtons::YesNo => {
                    msg_set_str(alert, add_btn_sel, ns_string("Yes"));
                    msg_set_str(alert, add_btn_sel, ns_string("No"));
                }
                MessageBoxButtons::YesNoCancel => {
                    msg_set_str(alert, add_btn_sel, ns_string("Yes"));
                    msg_set_str(alert, add_btn_sel, ns_string("No"));
                    msg_set_str(alert, add_btn_sel, ns_string("Cancel"));
                }
            }

            let run_modal_sel = sel_registerName(b"runModal\0".as_ptr() as *const c_char);
            let msg_run: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize =
                std::mem::transmute(objc_msgSend as *const ());
            let response = msg_run(alert, run_modal_sel);

            // First button added returns 1000, second 1001, third 1002
            match buttons {
                MessageBoxButtons::Ok => MessageBoxResult::Ok,
                MessageBoxButtons::OkCancel => {
                    if response == 1000 {
                        MessageBoxResult::Ok
                    } else {
                        MessageBoxResult::Cancel
                    }
                }
                MessageBoxButtons::YesNo => {
                    if response == 1000 {
                        MessageBoxResult::Yes
                    } else {
                        MessageBoxResult::No
                    }
                }
                MessageBoxButtons::YesNoCancel => {
                    if response == 1000 {
                        MessageBoxResult::Yes
                    } else if response == 1001 {
                        MessageBoxResult::No
                    } else {
                        MessageBoxResult::Cancel
                    }
                }
            }
        })
        .unwrap_or(MessageBoxResult::Ok)
    }

    unsafe fn ns_string(s: &str) -> *mut c_void {
        let cls = objc_getClass(b"NSString\0".as_ptr() as *const c_char);
        let sel = sel_registerName(b"stringWithUTF8String:\0".as_ptr() as *const c_char);
        let cstr = CString::new(s).unwrap_or_default();
        let msg: unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_char) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        msg(cls, sel, cstr.as_ptr())
    }

    unsafe fn path_from_ns_url(url: *mut c_void) -> Option<PathBuf> {
        if url.is_null() {
            return None;
        }
        let path_sel = sel_registerName(b"path\0".as_ptr() as *const c_char);
        let msg_path: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let path_str = msg_path(url, path_sel);
        if path_str.is_null() {
            return None;
        }
        let utf8_sel = sel_registerName(b"UTF8String\0".as_ptr() as *const c_char);
        let msg_utf8: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char =
            std::mem::transmute(objc_msgSend as *const ());
        let c_str = msg_utf8(path_str, utf8_sel);
        if c_str.is_null() {
            return None;
        }
        let slice = std::ffi::CStr::from_ptr(c_str).to_str().ok()?;
        Some(PathBuf::from(slice))
    }

    unsafe fn parse_ns_array_urls(array: *mut c_void) -> Vec<PathBuf> {
        if array.is_null() {
            return Vec::new();
        }
        let count_sel = sel_registerName(b"count\0".as_ptr() as *const c_char);
        let msg_count: unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize =
            std::mem::transmute(objc_msgSend as *const ());
        let count = msg_count(array, count_sel);
        let obj_at_sel = sel_registerName(b"objectAtIndex:\0".as_ptr() as *const c_char);
        let msg_obj: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());

        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let url = msg_obj(array, obj_at_sel, i);
            if let Some(path) = path_from_ns_url(url) {
                out.push(path);
            }
        }
        out
    }
}

#[cfg(test)]
mod async_bridge_tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn async_dialog_bridge_delivers_worker_result_to_ui_thread_callback() {
        let received: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
        let received_cb = Rc::clone(&received);
        let token = async_bridge::register_callback(Box::new(move |res| {
            if let DialogAsyncResult::Single(p) = res {
                *received_cb.borrow_mut() = p;
            }
        }));

        let worker = std::thread::spawn(move || {
            async_bridge::deliver_result(
                token,
                DialogAsyncResult::Single(Some(PathBuf::from("/tmp/example_scene.glb"))),
            );
        });
        worker.join().unwrap();

        assert!(received.borrow().is_none());
        let drained = poll_pending_dialog_callbacks();
        assert_eq!(drained, 1);
        assert_eq!(
            received.borrow().as_deref(),
            Some(std::path::Path::new("/tmp/example_scene.glb"))
        );
    }
}
