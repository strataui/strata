#[cfg(all(target_os = "linux", feature = "gtk-compat"))]
mod imp {
    //! Ayatana AppIndicator backend loaded at runtime.
    //!
    //! Lifecycle and threading contract:
    //! - `NativeTrayHandle::new` must be called on the GTK main thread after
    //!   `gtk::init()`; otherwise no indicator is created and the handle reports
    //!   `backend_name() == "handle-only"`.
    //! - Ayatana AppIndicator owns the `GtkMenu` lifecycle. The Rust side keeps a
    //!   strong reference to the same menu so the widget cannot be collected
    //!   before the indicator releases it.
    //! - The library handle is loaded once per process and intentionally kept for
    //!   the process lifetime because GObject type registration cannot be safely
    //!   unloaded while the type system still references the library.
    //! - AppIndicator reports activation by exporting its menu over DBus to the
    //!   panel; this version of the library does not deliver a primary-click
    //!   callback itself. The backend connects the root `GtkMenu` `show` signal
    //!   to `TrayIconClicked` once per open as the closest available mapping.
    //!   On desktops that render the exported DBusMenu without showing the
    //!   `GtkMenu`, the signal may not fire and clicks then arrive only through
    //!   the in-process `trigger_click` controller.

    use super::super::handle::SharedTrayState;
    use super::super::{TrayIcon, TrayMenu, TrayMenuItem};
    use gtk::glib::translate::ToGlibPtr;
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, OnceLock};

    type Indicator = c_void;

    const RTLD_NOW: c_int = 2;
    const APP_INDICATOR_CATEGORY_APPLICATION_STATUS: c_int = 0;
    const APP_INDICATOR_STATUS_PASSIVE: c_int = 0;
    const APP_INDICATOR_STATUS_ACTIVE: c_int = 1;

    type NewFn = unsafe extern "C" fn(*const c_char, *const c_char, c_int) -> *mut Indicator;
    type SetStatusFn = unsafe extern "C" fn(*mut Indicator, c_int);
    type SetIconFullFn = unsafe extern "C" fn(*mut Indicator, *const c_char, *const c_char);
    type SetMenuFn = unsafe extern "C" fn(*mut Indicator, *mut c_void);
    type SetTitleFn = unsafe extern "C" fn(*mut Indicator, *const c_char);
    type SetLabelFn = unsafe extern "C" fn(*mut Indicator, *const c_char, *const c_char);

    extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    struct Api {
        new: NewFn,
        set_status: SetStatusFn,
        set_icon_full: SetIconFullFn,
        set_menu: SetMenuFn,
        set_title: SetTitleFn,
        set_label: SetLabelFn,
    }

    static API: OnceLock<Option<Api>> = OnceLock::new();

    fn api() -> Option<&'static Api> {
        API.get_or_init(Api::load).as_ref()
    }

    impl Api {
        fn load() -> Option<Self> {
            const CANDIDATES: [&[u8]; 2] = [
                b"libayatana-appindicator3.so.1\0",
                b"libappindicator3.so.1\0",
            ];
            for candidate in CANDIDATES {
                let handle = unsafe { dlopen(candidate.as_ptr() as *const c_char, RTLD_NOW) };
                if handle.is_null() {
                    continue;
                }
                unsafe {
                    let new: NewFn = match resolve(handle, b"app_indicator_new\0") {
                        Some(symbol) => symbol,
                        None => continue,
                    };
                    let set_status: SetStatusFn =
                        match resolve(handle, b"app_indicator_set_status\0") {
                            Some(symbol) => symbol,
                            None => continue,
                        };
                    let set_icon_full: SetIconFullFn =
                        match resolve(handle, b"app_indicator_set_icon_full\0") {
                            Some(symbol) => symbol,
                            None => continue,
                        };
                    let set_menu: SetMenuFn = match resolve(handle, b"app_indicator_set_menu\0") {
                        Some(symbol) => symbol,
                        None => continue,
                    };
                    let set_title: SetTitleFn = match resolve(handle, b"app_indicator_set_title\0")
                    {
                        Some(symbol) => symbol,
                        None => continue,
                    };
                    let set_label: SetLabelFn = match resolve(handle, b"app_indicator_set_label\0")
                    {
                        Some(symbol) => symbol,
                        None => continue,
                    };
                    return Some(Self {
                        new,
                        set_status,
                        set_icon_full,
                        set_menu,
                        set_title,
                        set_label,
                    });
                }
            }
            None
        }
    }

    unsafe fn resolve<T: Copy>(handle: *mut c_void, name: &[u8]) -> Option<T> {
        let symbol = dlsym(handle, name.as_ptr() as *const c_char);
        if symbol.is_null() {
            None
        } else {
            Some(std::mem::transmute_copy(&symbol))
        }
    }

    static ICON_COUNTER: AtomicU64 = AtomicU64::new(0);

    pub struct LiveIndicator {
        api: &'static Api,
        indicator: *mut Indicator,
        menu: Option<gtk::Menu>,
        icon_path: Option<PathBuf>,
        shared: Arc<SharedTrayState>,
        tooltip: String,
        visible: bool,
        badge: Option<String>,
    }

    impl LiveIndicator {
        pub fn new(icon: &TrayIcon, shared: Arc<SharedTrayState>) -> Option<Self> {
            if !gtk::is_initialized() || !gtk::is_initialized_main_thread() {
                return None;
            }
            let api = api()?;
            let icon_path = write_icon_png(icon);
            let id = CString::new(indicator_id()).ok()?;
            let icon_name = match &icon_path {
                Some(path) => CString::new(path.to_string_lossy().as_bytes()).ok()?,
                None => CString::new("application-x-executable").ok()?,
            };
            let indicator = unsafe {
                (api.new)(
                    id.as_ptr(),
                    icon_name.as_ptr(),
                    APP_INDICATOR_CATEGORY_APPLICATION_STATUS,
                )
            };
            if indicator.is_null() {
                remove_icon_file(icon_path.as_ref());
                return None;
            }

            let mut live = Self {
                api,
                indicator,
                menu: None,
                icon_path,
                shared,
                tooltip: icon.tooltip.clone(),
                visible: icon.visible,
                badge: icon.badge.clone(),
            };
            live.apply_tooltip();
            live.apply_status();
            live.apply_badge();
            if let Some(menu) = &icon.menu {
                live.set_menu(Some(menu));
            }
            Some(live)
        }

        pub fn set_tooltip(&mut self, tooltip: String) {
            self.tooltip = tooltip;
            self.apply_tooltip();
        }

        pub fn set_visible(&mut self, visible: bool) {
            self.visible = visible;
            self.apply_status();
        }

        pub fn set_badge(&mut self, badge: Option<String>) {
            self.badge = badge;
            self.apply_badge();
        }

        pub fn set_menu(&mut self, menu: Option<&TrayMenu>) {
            // AppIndicator asserts that the menu pointer is a valid GtkMenu, so
            // clearing a menu is represented by an empty menu rather than null.
            let (gtk_menu, model) = match menu {
                Some(model) => (build_menu(model, &self.shared), Some(model.clone())),
                None => (
                    build_menu(&TrayMenu::new(), &self.shared),
                    Some(TrayMenu::new()),
                ),
            };
            let menu_ptr: *mut gtk::ffi::GtkMenu = gtk_menu.to_glib_none().0;
            self.shared.set_menu(model);
            unsafe {
                (self.api.set_menu)(self.indicator, menu_ptr as *mut c_void);
            }
            self.menu = Some(gtk_menu);
        }

        fn apply_tooltip(&self) {
            let Ok(title) = CString::new(self.tooltip.as_str()) else {
                return;
            };
            let icon_name = match &self.icon_path {
                Some(path) => CString::new(path.to_string_lossy().as_bytes()),
                None => CString::new("application-x-executable"),
            };
            let Ok(icon_name) = icon_name else {
                return;
            };
            unsafe {
                (self.api.set_title)(self.indicator, title.as_ptr());
                (self.api.set_icon_full)(self.indicator, icon_name.as_ptr(), title.as_ptr());
            }
        }

        fn apply_status(&self) {
            let status = if self.visible {
                APP_INDICATOR_STATUS_ACTIVE
            } else {
                APP_INDICATOR_STATUS_PASSIVE
            };
            unsafe {
                (self.api.set_status)(self.indicator, status);
            }
        }

        fn apply_badge(&self) {
            match &self.badge {
                Some(badge) => {
                    const GUIDE: &[u8] = b"1\0";
                    let Ok(label) = CString::new(badge.as_str()) else {
                        return;
                    };
                    unsafe {
                        (self.api.set_label)(
                            self.indicator,
                            label.as_ptr(),
                            GUIDE.as_ptr() as *const c_char,
                        );
                    }
                }
                None => unsafe {
                    (self.api.set_label)(self.indicator, std::ptr::null(), std::ptr::null());
                },
            }
        }
    }

    impl Drop for LiveIndicator {
        fn drop(&mut self) {
            unsafe {
                gtk::glib::gobject_ffi::g_object_unref(
                    self.indicator as *mut gtk::glib::gobject_ffi::GObject,
                );
            }
            self.menu = None;
            remove_icon_file(self.icon_path.as_ref());
        }
    }

    fn build_menu(model: &TrayMenu, shared: &Arc<SharedTrayState>) -> gtk::Menu {
        use gtk::prelude::*;

        let menu = gtk::Menu::new();
        append_items(&menu, &model.items, shared);

        let sink = shared.clone();
        menu.connect_show(move |_| sink.dispatch_click());

        menu.show_all();
        menu
    }

    fn append_items(parent: &gtk::Menu, items: &[TrayMenuItem], shared: &Arc<SharedTrayState>) {
        use gtk::prelude::*;

        for item in items {
            if item.is_separator {
                let separator = gtk::SeparatorMenuItem::new();
                parent.append(&separator);
                separator.show();
                continue;
            }

            if item.children.is_empty() {
                if item.checked {
                    let menu_item = gtk::CheckMenuItem::with_label(&item.label);
                    menu_item.set_active(true);
                    menu_item.set_sensitive(item.enabled);
                    let sink = shared.clone();
                    let id = item.id;
                    menu_item.connect_activate(move |_| {
                        sink.dispatch_menu_action(id);
                    });
                    parent.append(&menu_item);
                    menu_item.show();
                } else {
                    let menu_item = gtk::MenuItem::with_label(&item.label);
                    menu_item.set_sensitive(item.enabled);
                    let sink = shared.clone();
                    let id = item.id;
                    menu_item.connect_activate(move |_| {
                        sink.dispatch_menu_action(id);
                    });
                    parent.append(&menu_item);
                    menu_item.show();
                }
            } else {
                let menu_item = gtk::MenuItem::with_label(&item.label);
                menu_item.set_sensitive(item.enabled);
                let submenu = gtk::Menu::new();
                append_items(&submenu, &item.children, shared);
                submenu.show_all();
                menu_item.set_submenu(Some(&submenu));
                parent.append(&menu_item);
                menu_item.show();
            }
        }
    }

    fn indicator_id() -> String {
        format!("strata-tray-{}", std::process::id())
    }

    fn write_icon_png(icon: &TrayIcon) -> Option<PathBuf> {
        let width = icon.icon_width;
        let height = icon.icon_height;
        let pixel_count = (width as usize).checked_mul(height as usize)?;
        if width == 0 || height == 0 || icon.icon_rgba.len() < pixel_count * 4 {
            return None;
        }

        // Cairo ARGB32 stores premultiplied BGRA on little-endian hosts.
        let mut bgra = Vec::with_capacity(pixel_count * 4);
        for pixel in icon.icon_rgba.as_chunks::<4>().0.iter().take(pixel_count) {
            bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }

        let surface = cairo::ImageSurface::create_for_data(
            bgra,
            cairo::Format::ARgb32,
            width as i32,
            height as i32,
            (width * 4) as i32,
        )
        .ok()?;

        let directory = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_dir())
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let sequence = ICON_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!(
            "strata-tray-{}-{}.png",
            std::process::id(),
            sequence
        ));
        let mut file = std::fs::File::create(&path).ok()?;
        surface.write_to_png(&mut file).ok()?;
        Some(path)
    }

    fn remove_icon_file(path: Option<&PathBuf>) {
        if let Some(path) = path {
            let _ = std::fs::remove_file(path);
        }
    }
}
#[cfg(all(target_os = "linux", feature = "gtk-compat"))]
pub(super) use imp::LiveIndicator;

#[cfg(all(target_os = "linux", not(feature = "gtk-compat")))]
mod imp {
    use super::super::handle::SharedTrayState;
    use super::super::{TrayIcon, TrayMenu};

    pub struct LiveIndicator;

    impl LiveIndicator {
        pub fn new(_icon: &TrayIcon, _shared: std::sync::Arc<SharedTrayState>) -> Option<Self> {
            None
        }
        pub fn set_tooltip(&mut self, _tooltip: String) {}
        pub fn set_menu(&mut self, _menu: Option<&TrayMenu>) {}
        pub fn set_visible(&mut self, _visible: bool) {}
        pub fn set_badge(&mut self, _badge: Option<String>) {}
    }
}
#[cfg(all(target_os = "linux", not(feature = "gtk-compat")))]
pub(super) use imp::LiveIndicator;
