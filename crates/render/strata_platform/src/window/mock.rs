use crate::events::PlatformEvent;
use crate::surface::{FramePacer, RefreshRate, SurfaceConfig, SurfaceHandle};
use std::collections::VecDeque;

use super::config::{CursorIcon, MonitorInfo, WindowConfig, WindowMode};
use super::{NativeSurfaceWindow, PlatformWindow};

/// Headless mock platform window for deterministic testing, CI automation, and headless rendering.
#[derive(Debug, Clone)]
pub struct MockPlatformWindow {
    pub config: WindowConfig,
    pub scale_factor: f32,
    pub is_focused: bool,
    pub cursor: CursorIcon,
    pub redraw_requested: bool,
    pub event_queue: VecDeque<PlatformEvent>,
    pub last_accessibility_update: Option<String>,
    pub ime_cursor_location: Option<(i32, i32, i32, i32)>,
    pub ime_surrounding: Option<(String, i32)>,
    pub monitors: Vec<MonitorInfo>,
    pub current_monitor_id: Option<u64>,
}

impl MockPlatformWindow {
    /// Creates a new mock window with the specified configuration.
    pub fn new(config: WindowConfig) -> Self {
        Self {
            config,
            scale_factor: 1.0,
            is_focused: true,
            cursor: CursorIcon::Default,
            redraw_requested: false,
            event_queue: VecDeque::new(),
            last_accessibility_update: None,
            ime_cursor_location: None,
            ime_surrounding: None,
            monitors: vec![MonitorInfo::standard_1080p()],
            current_monitor_id: Some(1),
        }
    }

    /// Creates a mock window with default configuration.
    pub fn new_mock() -> Self {
        Self::new(WindowConfig::default())
    }

    /// Injects an event into the window's event queue.
    pub fn inject_event(&mut self, event: PlatformEvent) {
        self.push_event(event);
    }

    /// Consumes and clears the redraw request flag.
    pub fn take_redraw_request(&mut self) -> bool {
        let requested = self.redraw_requested;
        self.redraw_requested = false;
        requested
    }

    /// Adds a monitor to the mock topology.
    pub fn add_monitor(&mut self, monitor: MonitorInfo) {
        self.monitors.push(monitor);
    }

    /// Moves the window to another monitor, automatically updating high-DPI scaling.
    pub fn move_to_monitor(&mut self, monitor_id: u64) {
        if let Some(monitor) = self.monitors.iter().find(|m| m.id == monitor_id).cloned() {
            self.current_monitor_id = Some(monitor_id);
            if (self.scale_factor - monitor.scale_factor).abs() > 0.001 {
                self.set_scale_factor(monitor.scale_factor);
            }
        }
    }
}

impl PlatformWindow for MockPlatformWindow {
    fn title(&self) -> &str {
        &self.config.title
    }

    fn set_title(&mut self, title: &str) {
        self.config.title = title.to_string();
    }

    fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    fn set_size(&mut self, width: u32, height: u32) {
        self.config.width = width;
        self.config.height = height;
        self.push_event(PlatformEvent::WindowResized { width, height });
    }

    fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    fn set_scale_factor(&mut self, scale_factor: f32) {
        self.scale_factor = scale_factor;
        self.push_event(PlatformEvent::ScaleFactorChanged { scale_factor });
    }

    fn mode(&self) -> WindowMode {
        self.config.mode
    }

    fn set_mode(&mut self, mode: WindowMode) {
        let old = self.config.mode;
        self.config.mode = mode;
        if old != mode {
            self.push_event(PlatformEvent::WindowMaximized(
                mode == WindowMode::Maximized,
            ));
        }
    }

    fn is_focused(&self) -> bool {
        self.is_focused
    }

    fn set_focused(&mut self, focused: bool) {
        self.is_focused = focused;
        self.push_event(PlatformEvent::WindowFocused(focused));
    }

    fn cursor(&self) -> CursorIcon {
        self.cursor
    }

    fn set_cursor(&mut self, cursor: CursorIcon) {
        self.cursor = cursor;
    }

    fn request_redraw(&mut self) {
        self.redraw_requested = true;
    }

    fn is_redraw_requested(&self) -> bool {
        self.redraw_requested
    }

    fn poll_events(&mut self) -> Vec<PlatformEvent> {
        self.event_queue.drain(..).collect()
    }

    fn push_event(&mut self, event: PlatformEvent) {
        self.event_queue.push_back(event);
    }

    fn current_monitor(&self) -> Option<MonitorInfo> {
        self.current_monitor_id
            .and_then(|id| self.monitors.iter().find(|m| m.id == id).cloned())
    }

    fn available_monitors(&self) -> Vec<MonitorInfo> {
        self.monitors.clone()
    }

    fn primary_monitor(&self) -> Option<MonitorInfo> {
        self.monitors.iter().find(|m| m.is_primary).cloned()
    }

    fn on_accessibility_update(&mut self, json_payload: &str) {
        self.last_accessibility_update = Some(json_payload.to_string());
    }

    fn set_ime_cursor_location(&mut self, x: i32, y: i32, width: i32, height: i32) {
        self.ime_cursor_location = Some((x, y, width, height));
    }

    fn set_ime_surrounding_text(&mut self, text: &str, cursor_index: i32) {
        self.ime_surrounding = Some((text.to_string(), cursor_index));
    }

    fn reset_ime(&mut self) {
        self.ime_cursor_location = None;
        self.ime_surrounding = None;
    }
}

impl NativeSurfaceWindow for MockPlatformWindow {
    fn present_surface(
        &mut self,
        _pixels: &[u8],
        _width: u32,
        _height: u32,
    ) -> Result<(), crate::surface::PresentError> {
        self.redraw_requested = false;
        Ok(())
    }
}

/// Live interactive platform window with surface configuration, frame pacing, and event queuing.
#[derive(Debug, Clone)]
pub struct LivePlatformWindow {
    pub config: WindowConfig,
    pub surface_config: SurfaceConfig,
    pub surface_handle: SurfaceHandle,
    pub frame_pacer: FramePacer,
    pub scale_factor: f32,
    pub is_focused: bool,
    pub cursor: CursorIcon,
    pub redraw_requested: bool,
    pub event_queue: VecDeque<PlatformEvent>,
    pub monitors: Vec<MonitorInfo>,
    pub current_monitor_id: Option<u64>,
    pub display_buffer: Vec<u8>,
    pub is_native_presented: bool,
}

impl LivePlatformWindow {
    /// Creates a live platform window initialized with the given configuration.
    pub fn new(config: WindowConfig) -> Self {
        let scale_factor = 1.0;
        let surface_config = SurfaceConfig {
            width: config.width,
            height: config.height,
            scale_factor,
            ..Default::default()
        };
        let surface_handle = {
            #[cfg(target_os = "linux")]
            {
                if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                    SurfaceHandle {
                        window_id: 1001,
                        raw_window_ptr: 0x574C4E44,  // "WLND"
                        raw_display_ptr: 0x574C4453, // "WLDS"
                        width: config.width,
                        height: config.height,
                        scale_factor_snapped: (scale_factor * 64.0) as u32,
                    }
                } else if std::env::var_os("DISPLAY").is_some() {
                    SurfaceHandle {
                        window_id: 1002,
                        raw_window_ptr: 0x58313157,  // "X11W"
                        raw_display_ptr: 0x58313144, // "X11D"
                        width: config.width,
                        height: config.height,
                        scale_factor_snapped: (scale_factor * 64.0) as u32,
                    }
                } else {
                    SurfaceHandle::new_headless(config.width, config.height, scale_factor)
                }
            }
            #[cfg(target_os = "windows")]
            {
                SurfaceHandle {
                    window_id: 2001,
                    raw_window_ptr: 0x57494E32,  // "WIN2"
                    raw_display_ptr: 0x47444931, // "GDI1"
                    width: config.width,
                    height: config.height,
                    scale_factor_snapped: (scale_factor * 64.0) as u32,
                }
            }
            #[cfg(target_os = "macos")]
            {
                SurfaceHandle {
                    window_id: 3001,
                    raw_window_ptr: 0x434F4341,  // "COCA"
                    raw_display_ptr: 0x4150504C, // "APPL"
                    width: config.width,
                    height: config.height,
                    scale_factor_snapped: (scale_factor * 64.0) as u32,
                }
            }
            #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
            {
                SurfaceHandle::new_headless(config.width, config.height, scale_factor)
            }
        };
        let frame_pacer = FramePacer::new(RefreshRate::Hz60);
        Self {
            config,
            surface_config,
            surface_handle,
            frame_pacer,
            scale_factor,
            is_focused: true,
            cursor: CursorIcon::Default,
            redraw_requested: true,
            event_queue: VecDeque::new(),
            monitors: vec![MonitorInfo::standard_1080p()],
            current_monitor_id: Some(1),
            display_buffer: Vec::new(),
            is_native_presented: false,
        }
    }

    /// Access surface configuration descriptor.
    pub fn surface_config(&self) -> &SurfaceConfig {
        &self.surface_config
    }

    /// Mutable access to frame pacer.
    pub fn frame_pacer_mut(&mut self) -> &mut FramePacer {
        &mut self.frame_pacer
    }

    /// Returns abstract surface handle.
    pub fn surface_handle(&self) -> SurfaceHandle {
        self.surface_handle
    }

    /// Consumes and clears redraw request flag.
    pub fn take_redraw_request(&mut self) -> bool {
        let requested = self.redraw_requested;
        self.redraw_requested = false;
        requested
    }
}

impl PlatformWindow for LivePlatformWindow {
    fn title(&self) -> &str {
        &self.config.title
    }

    fn set_title(&mut self, title: &str) {
        self.config.title = title.to_string();
    }

    fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    fn set_size(&mut self, width: u32, height: u32) {
        self.config.width = width;
        self.config.height = height;
        self.surface_config.width = width;
        self.surface_config.height = height;
        self.surface_handle.width = width;
        self.surface_handle.height = height;
        self.request_redraw();
        self.push_event(PlatformEvent::WindowResized { width, height });
    }

    fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    fn set_scale_factor(&mut self, scale_factor: f32) {
        self.scale_factor = scale_factor;
        self.surface_config.scale_factor = scale_factor;
        self.surface_handle.scale_factor_snapped = (scale_factor * 64.0) as u32;
        self.request_redraw();
        self.push_event(PlatformEvent::ScaleFactorChanged { scale_factor });
    }

    fn mode(&self) -> WindowMode {
        self.config.mode
    }

    fn set_mode(&mut self, mode: WindowMode) {
        self.config.mode = mode;
    }

    fn is_focused(&self) -> bool {
        self.is_focused
    }

    fn set_focused(&mut self, focused: bool) {
        self.is_focused = focused;
        self.push_event(PlatformEvent::WindowFocused(focused));
    }

    fn cursor(&self) -> CursorIcon {
        self.cursor
    }

    fn set_cursor(&mut self, cursor: CursorIcon) {
        self.cursor = cursor;
    }

    fn request_redraw(&mut self) {
        self.redraw_requested = true;
    }

    fn is_redraw_requested(&self) -> bool {
        self.redraw_requested
    }

    fn poll_events(&mut self) -> Vec<PlatformEvent> {
        self.event_queue.drain(..).collect()
    }

    fn push_event(&mut self, event: PlatformEvent) {
        self.event_queue.push_back(event);
    }

    fn current_monitor(&self) -> Option<MonitorInfo> {
        self.current_monitor_id
            .and_then(|id| self.monitors.iter().find(|m| m.id == id).cloned())
    }

    fn available_monitors(&self) -> Vec<MonitorInfo> {
        self.monitors.clone()
    }

    fn primary_monitor(&self) -> Option<MonitorInfo> {
        self.monitors.iter().find(|m| m.is_primary).cloned()
    }

    fn set_ime_cursor_location(&mut self, x: i32, y: i32, width: i32, height: i32) {
        #[cfg(all(target_os = "linux", feature = "gtk-compat"))]
        crate::gtk_window::gtk_set_ime_cursor_location(x, y, width, height);
        #[cfg(not(all(target_os = "linux", feature = "gtk-compat")))]
        let _ = (x, y, width, height);
    }

    fn set_ime_surrounding_text(&mut self, text: &str, cursor_index: i32) {
        #[cfg(all(target_os = "linux", feature = "gtk-compat"))]
        crate::gtk_window::gtk_set_ime_surrounding_text(text, cursor_index);
        #[cfg(not(all(target_os = "linux", feature = "gtk-compat")))]
        let _ = (text, cursor_index);
    }

    fn reset_ime(&mut self) {
        #[cfg(all(target_os = "linux", feature = "gtk-compat"))]
        crate::gtk_window::gtk_reset_ime();
    }
}

impl NativeSurfaceWindow for LivePlatformWindow {
    fn present_surface(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), crate::surface::PresentError> {
        self.redraw_requested = false;
        let expected_bytes = (width as usize) * (height as usize) * 4;
        if pixels.len() < expected_bytes {
            return Err(crate::surface::PresentError::BufferTooSmall);
        }
        self.display_buffer.resize(expected_bytes, 0);
        self.display_buffer
            .copy_from_slice(&pixels[..expected_bytes]);
        self.is_native_presented = true;
        Ok(())
    }
}
