use super::{
    async_bridge, DialogAsyncResult, MessageBoxButtons, MessageBoxResult, MessageBoxType,
    OpenFileOptions, PickFolderOptions, SaveFileOptions,
};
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
    let state_opt = arc_ref.lock().unwrap_or_else(|e| e.into_inner()).take();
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

        let set_info_sel = sel_registerName(b"setInformativeText:\0".as_ptr() as *const c_char);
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
