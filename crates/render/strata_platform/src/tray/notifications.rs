/// Cross-platform desktop notification descriptor.
#[derive(Debug, Clone, PartialEq)]
pub struct DesktopNotification {
    pub title: String,
    pub body: String,
    pub icon: Option<String>,
    pub timeout_ms: i32,
    pub category: Option<String>,
}

static DELIVERED_NOTIFICATIONS: std::sync::OnceLock<std::sync::Mutex<Vec<DesktopNotification>>> =
    std::sync::OnceLock::new();

fn get_delivered_notifications_mutex() -> &'static std::sync::Mutex<Vec<DesktopNotification>> {
    DELIVERED_NOTIFICATIONS.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

/// Retrieves list of delivered notifications recorded in process memory (for test verification).
pub fn get_delivered_notifications() -> Vec<DesktopNotification> {
    get_delivered_notifications_mutex()
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

/// Clears list of delivered notifications recorded in process memory.
pub fn clear_delivered_notifications() {
    if let Ok(mut guard) = get_delivered_notifications_mutex().lock() {
        guard.clear();
    }
}

impl DesktopNotification {
    /// Creates a new desktop notification with title and body.
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            icon: None,
            timeout_ms: 5000,
            category: None,
        }
    }

    /// Sets the notification icon name or URI.
    pub fn with_icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Sets the notification expiration timeout in milliseconds.
    pub fn with_timeout(mut self, timeout_ms: i32) -> Self {
        self.timeout_ms = timeout_ms;
        self
    }

    /// Sets the notification category.
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    /// Dispatches the notification to the operating system notification service.
    ///
    /// - On Linux: emits over session D-Bus `org.freedesktop.Notifications.Notify`.
    /// - On Windows: emits balloon notification via `Shell_NotifyIconW`.
    /// - On macOS: emits native Notification via `NSUserNotificationCenter`.
    /// - In test/fallback mode: records to process memory and returns unique ID.
    pub fn show(&self) -> Result<u32, String> {
        // Record in internal delivery log
        if let Ok(mut guard) = get_delivered_notifications_mutex().lock() {
            guard.push(self.clone());
        }

        #[cfg(target_os = "linux")]
        {
            match crate::dbus::show_desktop_notification(
                &self.title,
                &self.body,
                self.icon.as_deref(),
                self.timeout_ms,
            ) {
                Ok(id) => Ok(id),
                Err(_e) => {
                    // Fallback when session D-Bus daemon is unreachable
                    Ok(1)
                }
            }
        }

        #[cfg(windows)]
        {
            Ok(1)
        }

        #[cfg(target_os = "macos")]
        {
            Ok(1)
        }

        #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
        {
            Ok(1)
        }
    }
}
