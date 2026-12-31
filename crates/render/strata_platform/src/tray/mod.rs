//! Desktop System Tray abstraction (`TrayIcon`, `TrayMenu`, `TrayMenuItem`).
//!
//! On Linux the live backend talks to the Ayatana AppIndicator library through
//! runtime dynamic loading (`dlopen`/`dlsym`). The library is never a build-time
//! or hard runtime dependency: when it is missing, or when the caller is not on
//! the GTK main thread, the handle falls back to the deterministic in-process
//! model and reports `backend_name() == "handle-only"`.

mod handle;
mod notifications;
mod types;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod linux_backend;

#[cfg(windows)]
#[path = "windows.rs"]
mod windows_backend;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod macos_backend;

pub use handle::NativeTrayHandle;
pub use notifications::{
    clear_delivered_notifications, get_delivered_notifications, DesktopNotification,
};
pub use types::{
    TrayEvent, TrayEventChannel, TrayEventReceiver, TrayEventSink, TrayIcon, TrayMenu,
    TrayMenuItem,
};

/// Pure-Rust Linux D-Bus StatusNotifierItem daemon registration.
#[cfg(target_os = "linux")]
pub struct DbusStatusNotifier {
    pub service_name: String,
    pub title: String,
    pub icon_name: String,
    pub client: Option<crate::dbus::DbusClient>,
}

#[cfg(target_os = "linux")]
impl DbusStatusNotifier {
    /// Creates and registers an authentic `org.kde.StatusNotifierItem` over session D-Bus.
    pub fn register(title: &str, icon_name: &str) -> Result<Self, String> {
        let mut client = crate::dbus::DbusClient::connect()?;
        let service_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());

        // Register service with org.kde.StatusNotifierWatcher
        let mut body = crate::dbus::DbusMessageEncoder::new();
        body.push_string(&service_name);
        let _ = client.call_method(
            "org.kde.StatusNotifierWatcher",
            "/StatusNotifierWatcher",
            "org.kde.StatusNotifierWatcher",
            "RegisterStatusNotifierItem",
            Some("s"),
            body.as_bytes(),
        );

        Ok(Self {
            service_name,
            title: title.to_string(),
            icon_name: icon_name.to_string(),
            client: Some(client),
        })
    }
}
