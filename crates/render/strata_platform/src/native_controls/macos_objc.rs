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
    let msg_set: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void) -> i8 =
        std::mem::transmute(objc_msgSend as *const ());
    let _ = msg_set(pb, set_sel, ns_text, ptype);
}
