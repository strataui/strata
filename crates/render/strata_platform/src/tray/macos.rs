//! macOS Cocoa System Tray implementation backed by `NSStatusBar` & `NSMenu`.
use super::handle::SharedTrayState;
use super::{TrayIcon, TrayMenu, TrayMenuItem};
use std::ffi::{c_char, c_void, CString};
use std::sync::Arc;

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

unsafe fn is_appkit_main_thread_ready() -> bool {
    if NSApp.is_null() {
        return false;
    }
    let thread_cls = objc_getClass(b"NSThread\0".as_ptr() as *const c_char);
    if thread_cls.is_null() {
        return false;
    }
    let is_main_sel = sel_registerName(b"isMainThread\0".as_ptr() as *const c_char);
    let msg_bool: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i8 =
        std::mem::transmute(objc_msgSend as *const ());
    msg_bool(thread_cls, is_main_sel) != 0
}

pub struct LiveStatusItem {
    status_item: *mut c_void,
    shared: Arc<SharedTrayState>,
}

impl LiveStatusItem {
    pub fn new(icon: &TrayIcon, shared: Arc<SharedTrayState>) -> Option<Self> {
        unsafe {
            if !is_appkit_main_thread_ready() {
                return None;
            }
            let status_bar_cls = objc_getClass(b"NSStatusBar\0".as_ptr() as *const c_char);
            if status_bar_cls.is_null() {
                return None;
            }
            let system_sb_sel =
                sel_registerName(b"systemStatusBar\0".as_ptr() as *const c_char);
            let msg_sb: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let status_bar = msg_sb(status_bar_cls, system_sb_sel);
            if status_bar.is_null() {
                return None;
            }

            // -1.0 represents NSVariableStatusItemLength in AppKit
            let item_sel =
                sel_registerName(b"statusItemWithLength:\0".as_ptr() as *const c_char);
            let msg_item: unsafe extern "C" fn(*mut c_void, *mut c_void, f64) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let status_item = msg_item(status_bar, item_sel, -1.0);
            if status_item.is_null() {
                return None;
            }

            let retain_sel = sel_registerName(b"retain\0".as_ptr() as *const c_char);
            let msg_retain: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            msg_retain(status_item, retain_sel);

            let mut this = Self {
                status_item,
                shared,
            };
            this.set_tooltip(icon.tooltip.clone());
            this.set_menu(icon.menu.as_ref());
            this.set_badge(icon.badge.clone());
            this.set_visible(icon.visible);
            Some(this)
        }
    }

    pub fn set_tooltip(&mut self, tooltip: String) {
        unsafe {
            let btn_sel = sel_registerName(b"button\0".as_ptr() as *const c_char);
            let msg_btn: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let button = msg_btn(self.status_item, btn_sel);
            if !button.is_null() {
                let tip_sel = sel_registerName(b"setToolTip:\0".as_ptr() as *const c_char);
                let ns_str = create_ns_string(&tooltip);
                let msg_tip: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                    std::mem::transmute(objc_msgSend as *const ());
                msg_tip(button, tip_sel, ns_str);
            }
        }
    }

    pub fn set_menu(&mut self, menu: Option<&TrayMenu>) {
        self.shared.set_menu(menu.cloned());
        unsafe {
            if let Some(menu) = menu {
                let ns_menu = build_ns_menu(&menu.items, self.shared.clone());
                let set_menu_sel = sel_registerName(b"setMenu:\0".as_ptr() as *const c_char);
                let msg_set_menu: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                    std::mem::transmute(objc_msgSend as *const ());
                msg_set_menu(self.status_item, set_menu_sel, ns_menu);
            } else {
                let set_menu_sel = sel_registerName(b"setMenu:\0".as_ptr() as *const c_char);
                let msg_set_menu: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                    std::mem::transmute(objc_msgSend as *const ());
                msg_set_menu(self.status_item, set_menu_sel, std::ptr::null_mut());
            }
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        unsafe {
            let vis_sel = sel_registerName(b"setVisible:\0".as_ptr() as *const c_char);
            let msg_vis: unsafe extern "C" fn(*mut c_void, *mut c_void, bool) =
                std::mem::transmute(objc_msgSend as *const ());
            msg_vis(self.status_item, vis_sel, visible);
        }
    }

    pub fn set_badge(&mut self, badge: Option<String>) {
        unsafe {
            let btn_sel = sel_registerName(b"button\0".as_ptr() as *const c_char);
            let msg_btn: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let button = msg_btn(self.status_item, btn_sel);
            if !button.is_null() {
                let title_sel = sel_registerName(b"setTitle:\0".as_ptr() as *const c_char);
                let ns_str = create_ns_string(badge.as_deref().unwrap_or(""));
                let msg_title: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                    std::mem::transmute(objc_msgSend as *const ());
                msg_title(button, title_sel, ns_str);
            }
        }
    }
}

impl Drop for LiveStatusItem {
    fn drop(&mut self) {
        unsafe {
            let status_bar_cls = objc_getClass(b"NSStatusBar\0".as_ptr() as *const c_char);
            if !status_bar_cls.is_null() {
                let system_sb_sel =
                    sel_registerName(b"systemStatusBar\0".as_ptr() as *const c_char);
                let msg_sb: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                    std::mem::transmute(objc_msgSend as *const ());
                let status_bar = msg_sb(status_bar_cls, system_sb_sel);
                if !status_bar.is_null() {
                    let rm_sel =
                        sel_registerName(b"removeStatusItem:\0".as_ptr() as *const c_char);
                    let msg_rm: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                        std::mem::transmute(objc_msgSend as *const ());
                    msg_rm(status_bar, rm_sel, self.status_item);
                }
            }
            let release_sel = sel_registerName(b"release\0".as_ptr() as *const c_char);
            let msg_rel: unsafe extern "C" fn(*mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());
            msg_rel(self.status_item, release_sel);
        }
    }
}

unsafe fn create_ns_string(s: &str) -> *mut c_void {
    let cls = objc_getClass(b"NSString\0".as_ptr() as *const c_char);
    let sel = sel_registerName(b"stringWithUTF8String:\0".as_ptr() as *const c_char);
    let cstr = CString::new(s).unwrap_or_default();
    let msg: unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_char) -> *mut c_void =
        std::mem::transmute(objc_msgSend as *const ());
    msg(cls, sel, cstr.as_ptr())
}

unsafe fn build_ns_menu(items: &[TrayMenuItem], shared: Arc<SharedTrayState>) -> *mut c_void {
    let menu_cls = objc_getClass(b"NSMenu\0".as_ptr() as *const c_char);
    let alloc_sel = sel_registerName(b"alloc\0".as_ptr() as *const c_char);
    let init_sel = sel_registerName(b"initWithTitle:\0".as_ptr() as *const c_char);
    let msg_alloc: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
        std::mem::transmute(objc_msgSend as *const ());
    let msg_init: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void =
        std::mem::transmute(objc_msgSend as *const ());
    let menu_inst = msg_alloc(menu_cls, alloc_sel);
    let title_str = create_ns_string("StrataTrayMenu");
    let ns_menu = msg_init(menu_inst, init_sel, title_str);

    let add_item_sel = sel_registerName(b"addItem:\0".as_ptr() as *const c_char);
    let msg_add_item: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
        std::mem::transmute(objc_msgSend as *const ());

    for item in items {
        if item.is_separator {
            let item_cls = objc_getClass(b"NSMenuItem\0".as_ptr() as *const c_char);
            let sep_sel = sel_registerName(b"separatorItem\0".as_ptr() as *const c_char);
            let msg_sep: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let sep = msg_sep(item_cls, sep_sel);
            msg_add_item(ns_menu, add_item_sel, sep);
            continue;
        }

        let item_cls = objc_getClass(b"NSMenuItem\0".as_ptr() as *const c_char);
        let item_alloc = msg_alloc(item_cls, alloc_sel);
        let item_init_sel = sel_registerName(
            b"initWithTitle:action:keyEquivalent:\0".as_ptr() as *const c_char
        );
        let msg_item_init: unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut c_void,
        ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());
        let label_str = create_ns_string(&item.label);
        let empty_str = create_ns_string("");
        let ns_item = msg_item_init(
            item_alloc,
            item_init_sel,
            label_str,
            std::ptr::null_mut(),
            empty_str,
        );

        let set_tag_sel = sel_registerName(b"setTag:\0".as_ptr() as *const c_char);
        let msg_tag: unsafe extern "C" fn(*mut c_void, *mut c_void, isize) =
            std::mem::transmute(objc_msgSend as *const ());
        msg_tag(ns_item, set_tag_sel, item.id as isize);

        let set_enabled_sel = sel_registerName(b"setEnabled:\0".as_ptr() as *const c_char);
        let msg_enabled: unsafe extern "C" fn(*mut c_void, *mut c_void, bool) =
            std::mem::transmute(objc_msgSend as *const ());
        msg_enabled(ns_item, set_enabled_sel, item.enabled);

        let set_state_sel = sel_registerName(b"setState:\0".as_ptr() as *const c_char);
        let msg_state: unsafe extern "C" fn(*mut c_void, *mut c_void, isize) =
            std::mem::transmute(objc_msgSend as *const ());
        msg_state(ns_item, set_state_sel, if item.checked { 1 } else { 0 });

        if !item.children.is_empty() {
            let sub_menu = build_ns_menu(&item.children, shared.clone());
            let set_sub_sel = sel_registerName(b"setSubmenu:\0".as_ptr() as *const c_char);
            let msg_sub: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());
            msg_sub(ns_item, set_sub_sel, sub_menu);
        }

        msg_add_item(ns_menu, add_item_sel, ns_item);
    }

    ns_menu
}
