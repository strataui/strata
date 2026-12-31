//! Window configuration, platform window traits, and mock implementations.

mod config;
mod mock;

pub use config::{
    CursorIcon, HoverTooltipStyle, MonitorInfo, ThemeMode, WindowAnchor, WindowConfig,
    WindowDecoration, WindowMode,
};
pub use mock::{LivePlatformWindow, MockPlatformWindow};

use crate::events::PlatformEvent;
use std::collections::VecDeque;
use std::time::Instant;

pub use crate::window_manager::WindowId;

/// Abstract platform window trait defining common cross-platform window operations.
pub trait PlatformWindow {
    fn title(&self) -> &str;
    fn set_title(&mut self, title: &str);
    fn size(&self) -> (u32, u32);
    fn set_size(&mut self, width: u32, height: u32);
    fn scale_factor(&self) -> f32;
    fn set_scale_factor(&mut self, scale_factor: f32);
    fn mode(&self) -> WindowMode;
    fn set_mode(&mut self, mode: WindowMode);
    fn is_focused(&self) -> bool;
    fn set_focused(&mut self, focused: bool);
    fn cursor(&self) -> CursorIcon;
    fn set_cursor(&mut self, cursor: CursorIcon);
    fn request_redraw(&mut self);
    fn is_redraw_requested(&self) -> bool;
    fn poll_events(&mut self) -> Vec<PlatformEvent>;
    fn push_event(&mut self, event: PlatformEvent);
    /// Returns the monitor containing the center of this window, if known.
    fn current_monitor(&self) -> Option<MonitorInfo> {
        None
    }
    /// Returns the list of currently connected physical display monitors.
    fn available_monitors(&self) -> Vec<MonitorInfo> {
        Vec::new()
    }
    /// Returns the primary system monitor.
    fn primary_monitor(&self) -> Option<MonitorInfo> {
        None
    }
    /// Transmits an incremental AccessKit/OS accessibility tree update to native screen readers.
    fn on_accessibility_update(&mut self, _json_payload: &str) {}
    /// Sets candidate window positioning following active text caret coordinate.
    fn set_ime_cursor_location(&mut self, _x: i32, _y: i32, _width: i32, _height: i32) {}
    /// Updates surrounding text buffer for context-aware IME prediction.
    fn set_ime_surrounding_text(&mut self, _text: &str, _cursor_index: i32) {}
    /// Resets active IME composition session.
    fn reset_ime(&mut self) {}
    /// Initiates an interactive window drag operation with the native window manager.
    fn begin_window_drag(&mut self, _x: f32, _y: f32) {}
    /// Initiates an interactive window resize operation with the native window manager.
    fn begin_window_resize(&mut self, _edge: crate::csd::CsdHitZone, _x: f32, _y: f32) {}
    /// Returns the registered cross-platform [`WindowId`] for this window, if registered.
    fn window_id(&self) -> Option<WindowId> {
        None
    }
    /// Toggles the window maximized state and returns true if the window is now maximized.
    fn toggle_maximize(&mut self) -> bool {
        let current = self.mode();
        let new_mode = if current == WindowMode::Maximized {
            WindowMode::Windowed
        } else {
            WindowMode::Maximized
        };
        self.set_mode(new_mode);
        new_mode == WindowMode::Maximized
    }
}

/// Contract for platform windows supporting direct software/swapchain pixel blitting.
pub trait NativeSurfaceWindow: PlatformWindow {
    /// Blits a 32-bit BGRA uncompressed buffer to the window client area.
    fn present_surface(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), crate::surface::PresentError>;

    /// Returns raw window/display handles for constructing a hardware [`crate::WgpuWindowPresenter`]
    /// directly onto this native OS surface, when supported by the backend.
    #[cfg(feature = "wgpu-backend")]
    fn raw_wgpu_handles(
        &self,
    ) -> Option<(
        raw_window_handle::RawWindowHandle,
        raw_window_handle::RawDisplayHandle,
    )> {
        None
    }
}

/// Control flow returned by event loop handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EventLoopControl {
    #[default]
    Poll,
    Wait,
    WaitUntil(Instant),
    Exit,
}

/// Abstract platform event loop trait.
pub trait EventLoop {
    fn run<F>(&mut self, handler: F)
    where
        F: FnMut(PlatformEvent, &mut EventLoopControl);
}

/// Headless mock event loop for simulated frame dispatching and testing.
#[derive(Debug, Default)]
pub struct MockEventLoop {
    pending_events: VecDeque<PlatformEvent>,
    control: EventLoopControl,
}

impl MockEventLoop {
    pub fn new() -> Self {
        Self {
            pending_events: VecDeque::new(),
            control: EventLoopControl::Poll,
        }
    }

    pub fn queue_event(&mut self, event: PlatformEvent) {
        self.pending_events.push_back(event);
    }

    pub fn step<F>(&mut self, mut handler: F) -> EventLoopControl
    where
        F: FnMut(PlatformEvent, &mut EventLoopControl),
    {
        while let Some(event) = self.pending_events.pop_front() {
            handler(event, &mut self.control);
            if self.control == EventLoopControl::Exit {
                return EventLoopControl::Exit;
            }
        }
        self.control
    }
}

impl EventLoop for MockEventLoop {
    fn run<F>(&mut self, mut handler: F)
    where
        F: FnMut(PlatformEvent, &mut EventLoopControl),
    {
        while self.control != EventLoopControl::Exit {
            if self.pending_events.is_empty() {
                break;
            }
            if self.step(&mut handler) == EventLoopControl::Exit {
                break;
            }
        }
    }
}
