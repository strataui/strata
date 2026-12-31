#[cfg(all(target_os = "linux", feature = "gtk-compat"))]
mod imp {
    use super::super::{
        DialogFilter, MessageBoxButtons, MessageBoxResult, MessageBoxType, OpenFileOptions,
        PickFolderOptions, SaveFileOptions,
    };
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
#[cfg(all(target_os = "linux", feature = "gtk-compat"))]
pub(super) use imp::*;

#[cfg(all(target_os = "linux", not(feature = "gtk-compat")))]
mod imp {
    use super::super::{
        MessageBoxButtons, MessageBoxResult, MessageBoxType, OpenFileOptions, PickFolderOptions,
        SaveFileOptions,
    };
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
#[cfg(all(target_os = "linux", not(feature = "gtk-compat")))]
pub(super) use imp::*;
