#[cfg(target_os = "linux")]
use super::linux_backend;
#[cfg(target_os = "macos")]
use super::macos_backend;
#[cfg(windows)]
use super::windows_backend;
use super::{TrayEventSink, TrayIcon, TrayMenu};

/// Shared menu and event state used by the handle and by native menu callbacks.
pub(super) struct SharedTrayState {
    event_sink: TrayEventSink,
    pub(super) menu: std::sync::Mutex<Option<TrayMenu>>,
}

impl SharedTrayState {
    fn new(event_sink: TrayEventSink, menu: Option<TrayMenu>) -> Self {
        Self {
            event_sink,
            menu: std::sync::Mutex::new(menu),
        }
    }

    pub(super) fn set_menu(&self, menu: Option<TrayMenu>) {
        let mut slot = match self.menu.lock() {
            Ok(slot) => slot,
            Err(poisoned) => poisoned.into_inner(),
        };
        *slot = menu;
    }

    pub(super) fn dispatch_click(&self) {
        (self.event_sink)(crate::events::PlatformEvent::TrayIconClicked);
    }

    pub(super) fn dispatch_menu_action(&self, id: u64) -> bool {
        let enabled = {
            let slot = match self.menu.lock() {
                Ok(slot) => slot,
                Err(poisoned) => poisoned.into_inner(),
            };
            slot.as_ref()
                .and_then(|menu| menu.find_item(id))
                .map(|item| item.enabled)
                .unwrap_or(false)
        };
        if !enabled {
            return false;
        }
        (self.event_sink)(crate::events::PlatformEvent::TrayMenuItemClicked(id));
        true
    }
}

/// Operating-system native desktop system tray controller.
pub struct NativeTrayHandle {
    icon: TrayIcon,
    shared: std::sync::Arc<SharedTrayState>,
    #[cfg(target_os = "linux")]
    live: Option<linux_backend::LiveIndicator>,
    #[cfg(windows)]
    live: Option<windows_backend::LiveTrayIcon>,
    #[cfg(target_os = "macos")]
    live: Option<macos_backend::LiveStatusItem>,
}

impl NativeTrayHandle {
    /// Creates and registers an OS-native system tray icon.
    ///
    /// See [`TrayIcon::spawn_native`] for the Linux main-thread contract.
    pub fn new(icon: TrayIcon, event_sink: TrayEventSink) -> Self {
        let shared = std::sync::Arc::new(SharedTrayState::new(event_sink, icon.menu.clone()));
        #[cfg(target_os = "linux")]
        let live = linux_backend::LiveIndicator::new(&icon, shared.clone());
        #[cfg(windows)]
        let live = windows_backend::LiveTrayIcon::new(&icon, shared.clone());
        #[cfg(target_os = "macos")]
        let live = macos_backend::LiveStatusItem::new(&icon, shared.clone());
        Self {
            icon,
            shared,
            #[cfg(target_os = "linux")]
            live,
            #[cfg(windows)]
            live,
            #[cfg(target_os = "macos")]
            live,
        }
    }

    /// Creates a deterministic handle-only tray controller without attempting OS registration.
    pub fn new_handle_only(icon: TrayIcon, event_sink: TrayEventSink) -> Self {
        let shared = std::sync::Arc::new(SharedTrayState::new(event_sink, icon.menu.clone()));
        Self {
            icon,
            shared,
            #[cfg(target_os = "linux")]
            live: None,
            #[cfg(windows)]
            live: None,
            #[cfg(target_os = "macos")]
            live: None,
        }
    }

    /// Returns the active native backend identifier.
    ///
    /// - `"ayatana-appindicator"`: Registered via Linux Ayatana AppIndicator
    /// - `"win32-tray"`: Registered via Windows Shell_NotifyIconW
    /// - `"cocoa-nsstatusbar"`: Registered via macOS NSStatusBar
    /// - `"handle-only"`: Fallback in-process controller
    pub fn backend_name(&self) -> &'static str {
        #[cfg(target_os = "linux")]
        {
            if self.live.is_some() {
                "ayatana-appindicator"
            } else {
                "handle-only"
            }
        }
        #[cfg(windows)]
        {
            if self.live.is_some() {
                "win32-tray"
            } else {
                "handle-only"
            }
        }
        #[cfg(target_os = "macos")]
        {
            if self.live.is_some() {
                "cocoa-nsstatusbar"
            } else {
                "handle-only"
            }
        }
        #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
        {
            "handle-only"
        }
    }

    /// Updates tooltip text on the system tray icon.
    pub fn set_tooltip(&mut self, tooltip: impl Into<String>) {
        self.icon.set_tooltip(tooltip);
        #[cfg(target_os = "linux")]
        {
            let tooltip = self.icon.tooltip.clone();
            if let Some(live) = &mut self.live {
                live.set_tooltip(tooltip);
            }
        }
        #[cfg(windows)]
        {
            let tooltip = self.icon.tooltip.clone();
            if let Some(live) = &mut self.live {
                live.set_tooltip(tooltip);
            }
        }
        #[cfg(target_os = "macos")]
        {
            let tooltip = self.icon.tooltip.clone();
            if let Some(live) = &mut self.live {
                live.set_tooltip(tooltip);
            }
        }
    }

    /// Sets or updates the tray context menu.
    pub fn set_menu(&mut self, menu: Option<TrayMenu>) {
        self.icon.set_menu(menu.clone());
        self.shared.set_menu(menu.clone());
        #[cfg(target_os = "linux")]
        if let Some(live) = &mut self.live {
            live.set_menu(menu.as_ref());
        }
        #[cfg(windows)]
        if let Some(live) = &mut self.live {
            live.set_menu(menu.as_ref());
        }
        #[cfg(target_os = "macos")]
        if let Some(live) = &mut self.live {
            live.set_menu(menu.as_ref());
        }
    }

    /// Sets visibility of the system tray icon.
    pub fn set_visible(&mut self, visible: bool) {
        self.icon.set_visible(visible);
        #[cfg(target_os = "linux")]
        if let Some(live) = &mut self.live {
            live.set_visible(visible);
        }
        #[cfg(windows)]
        if let Some(live) = &mut self.live {
            live.set_visible(visible);
        }
        #[cfg(target_os = "macos")]
        if let Some(live) = &mut self.live {
            live.set_visible(visible);
        }
    }

    /// Sets or clears the notification badge on the tray icon.
    pub fn set_badge(&mut self, badge: Option<String>) {
        self.icon.set_badge(badge.clone());
        #[cfg(target_os = "linux")]
        if let Some(live) = &mut self.live {
            live.set_badge(badge);
        }
        #[cfg(windows)]
        if let Some(live) = &mut self.live {
            live.set_badge(badge);
        }
        #[cfg(target_os = "macos")]
        if let Some(live) = &mut self.live {
            live.set_badge(badge);
        }
    }

    /// Dispatches a simulated or native tray icon click event.
    pub fn trigger_click(&mut self) {
        self.icon.trigger_click();
        self.shared.dispatch_click();
    }

    /// Dispatches a simulated or native menu action event.
    pub fn trigger_menu_action(&mut self, id: u64) -> bool {
        self.shared.set_menu(self.icon.menu.clone());
        if self.shared.dispatch_menu_action(id) {
            self.icon.last_action_id = Some(id);
            true
        } else {
            false
        }
    }

    /// Returns a reference to the underlying `TrayIcon` state.
    pub fn icon(&self) -> &TrayIcon {
        &self.icon
    }

    /// Returns a mutable reference to the underlying `TrayIcon` state.
    pub fn icon_mut(&mut self) -> &mut TrayIcon {
        &mut self.icon
    }
}
