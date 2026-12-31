//! Pure-Rust Linux X11 Windowing, Event Loop, and MIT-SHM Shared Memory Presentation.
//!
//! Provides zero-dependency native X11 wire protocol communication over `/tmp/.X11-unix/X0`,
//! hardware event decoding, POSIX/SysV shared memory surface presentation (`MIT-SHM`),
//! and legacy xlib compatibility fallback.

#![cfg(target_os = "linux")]

mod client;
mod keymap;
mod pure_window;
mod wire;
#[cfg(feature = "xlib")]
mod xlib_window;

pub use client::PureX11Client;
#[cfg(feature = "xlib")]
pub use keymap::map_x11_keysym;
pub use keymap::map_x11_pure_keycode;
pub use pure_window::PureX11Window;
pub use wire::{
    default_x11_socket_path, X11ServerInfo, X11ShmSegment, X11WireDecoder, X11WireEncoder,
    X11_OPCODE_CHANGE_PROPERTY, X11_OPCODE_CHANGE_WINDOW_ATTRIBUTES, X11_OPCODE_CREATE_GC,
    X11_OPCODE_CREATE_WINDOW, X11_OPCODE_INTERN_ATOM, X11_OPCODE_MAP_WINDOW,
    X11_OPCODE_PUT_IMAGE, X11_OPCODE_QUERY_EXTENSION, X11_OPCODE_SEND_EVENT,
    X11_SHM_OPCODE_ATTACH, X11_SHM_OPCODE_PUT_IMAGE, XA_STRING, XA_WM_NAME,
};
#[cfg(feature = "xlib")]
pub use xlib_window::XlibWindowInner;

use std::time::Duration;

#[cfg(feature = "xlib")]
use std::ffi::CString;
#[cfg(feature = "xlib")]
use x11::xlib;

use crate::events::PlatformEvent;
use crate::surface::PresentError;
use crate::window::{
    CursorIcon, EventLoop, EventLoopControl, NativeSurfaceWindow, PlatformWindow, WindowConfig,
    WindowMode,
};

/// Unified Linux X11 desktop window instance.
/// Transparently uses `PureX11Window` by default, falling back to legacy `xlib` if requested and available.
pub enum X11Window {
    Pure(PureX11Window),
    #[cfg(feature = "xlib")]
    Xlib(XlibWindowInner),
}

impl X11Window {
    /// Instantiates an X11 window according to the provided configuration.
    pub fn new(config: WindowConfig) -> Result<Self, String> {
        // 1. Try pure-Rust X11 client first
        match PureX11Window::new(config.clone()) {
            Ok(pure) => Ok(Self::Pure(pure)),
            Err(pure_err) => {
                #[cfg(feature = "xlib")]
                {
                    match XlibWindowInner::new(config) {
                        Ok(xlib_win) => Ok(Self::Xlib(xlib_win)),
                        Err(xlib_err) => Err(format!(
                            "X11 pure client error: {}; xlib fallback error: {}",
                            pure_err, xlib_err
                        )),
                    }
                }
                #[cfg(not(feature = "xlib"))]
                {
                    Err(format!("Pure X11 client error: {}", pure_err))
                }
            }
        }
    }

    /// Instantiates an X11 window preferring `xlib` when available so raw `Display*`/`Window`
    /// handles can bind directly to a hardware `wgpu::Surface` swapchain, falling back to
    /// pure-Rust X11 otherwise.
    pub fn new_for_gpu(config: WindowConfig) -> Result<Self, String> {
        #[cfg(feature = "xlib")]
        {
            if std::env::var("STRATA_X11_PURE").is_err() {
                if let Ok(xlib_win) = XlibWindowInner::new(config.clone()) {
                    return Ok(Self::Xlib(xlib_win));
                }
            }
        }
        Self::new(config)
    }

    /// Returns true if the window is driven by pure-Rust wire protocols without C xlib.
    pub fn is_pure(&self) -> bool {
        matches!(self, Self::Pure(_))
    }

    /// Presents a BGRA8 pixel slice directly to the X11 surface.
    pub fn present_bgra(
        &mut self,
        buffer: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), PresentError> {
        match self {
            Self::Pure(w) => w.present_bgra(buffer, width, height),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => w.present_bgra(buffer, width, height),
        }
    }

    /// Polls pending platform events without blocking.
    pub fn poll_native_events(&mut self) -> Vec<PlatformEvent> {
        match self {
            Self::Pure(w) => w.poll_native_events(),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => {
                let mut events = w.poll_native_events();
                while let Some(ev) = w.event_queue.pop_front() {
                    events.push(ev);
                }
                events
            }
        }
    }
}

impl PlatformWindow for X11Window {
    fn title(&self) -> &str {
        match self {
            Self::Pure(w) => w.title(),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => &w.config.title,
        }
    }

    fn set_title(&mut self, title: &str) {
        match self {
            Self::Pure(w) => w.set_title(title),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => {
                w.config.title = title.to_string();
                if !w.display.is_null() && w.window != 0 {
                    if let Ok(c_title) = CString::new(title) {
                        unsafe {
                            xlib::XStoreName(w.display, w.window, c_title.as_ptr());
                            xlib::XFlush(w.display);
                        }
                    }
                }
            }
        }
    }

    fn size(&self) -> (u32, u32) {
        match self {
            Self::Pure(w) => w.size(),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => (w.config.width, w.config.height),
        }
    }

    fn set_size(&mut self, width: u32, height: u32) {
        match self {
            Self::Pure(w) => w.set_size(width, height),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => {
                w.config.width = width;
                w.config.height = height;
                if !w.display.is_null() && w.window != 0 {
                    unsafe {
                        xlib::XResizeWindow(w.display, w.window, width, height);
                        xlib::XFlush(w.display);
                    }
                }
                w.redraw_requested = true;
            }
        }
    }

    fn scale_factor(&self) -> f32 {
        match self {
            Self::Pure(w) => w.scale_factor(),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => w.scale_factor,
        }
    }

    fn set_scale_factor(&mut self, scale_factor: f32) {
        match self {
            Self::Pure(w) => w.set_scale_factor(scale_factor),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => {
                w.scale_factor = scale_factor;
                w.redraw_requested = true;
            }
        }
    }

    fn mode(&self) -> WindowMode {
        match self {
            Self::Pure(w) => w.mode(),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => w.config.mode,
        }
    }

    fn set_mode(&mut self, mode: WindowMode) {
        match self {
            Self::Pure(w) => w.set_mode(mode),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => {
                let prev = w.config.mode;
                w.config.mode = mode;
                w.redraw_requested = true;
                if mode == WindowMode::Maximized && prev != WindowMode::Maximized {
                    w.event_queue
                        .push_back(PlatformEvent::WindowMaximized(true));
                } else if mode != WindowMode::Maximized && prev == WindowMode::Maximized {
                    w.event_queue
                        .push_back(PlatformEvent::WindowMaximized(false));
                }
            }
        }
    }

    fn is_focused(&self) -> bool {
        match self {
            Self::Pure(w) => w.is_focused(),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => w.is_focused,
        }
    }

    fn set_focused(&mut self, focused: bool) {
        match self {
            Self::Pure(w) => w.set_focused(focused),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => w.is_focused = focused,
        }
    }

    fn cursor(&self) -> CursorIcon {
        match self {
            Self::Pure(w) => w.cursor(),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => w.cursor,
        }
    }

    fn set_cursor(&mut self, cursor: CursorIcon) {
        match self {
            Self::Pure(w) => w.set_cursor(cursor),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => w.cursor = cursor,
        }
    }

    fn request_redraw(&mut self) {
        match self {
            Self::Pure(w) => w.request_redraw(),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => w.redraw_requested = true,
        }
    }

    fn is_redraw_requested(&self) -> bool {
        match self {
            Self::Pure(w) => w.is_redraw_requested(),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => w.redraw_requested,
        }
    }

    fn poll_events(&mut self) -> Vec<PlatformEvent> {
        self.poll_native_events()
    }

    fn push_event(&mut self, event: PlatformEvent) {
        match self {
            Self::Pure(w) => w.push_event(event),
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => w.event_queue.push_back(event),
        }
    }

    fn begin_window_drag(&mut self, x: f32, y: f32) {
        match self {
            Self::Pure(w) => w.begin_window_drag(x, y),
            #[cfg(feature = "xlib")]
            Self::Xlib(_) => {}
        }
    }

    fn begin_window_resize(&mut self, edge: crate::csd::CsdHitZone, x: f32, y: f32) {
        match self {
            Self::Pure(w) => w.begin_window_resize(edge, x, y),
            #[cfg(feature = "xlib")]
            Self::Xlib(_) => {}
        }
    }
}

impl NativeSurfaceWindow for X11Window {
    fn present_surface(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), PresentError> {
        self.present_bgra(pixels, width, height)
    }

    #[cfg(feature = "wgpu-backend")]
    fn raw_wgpu_handles(
        &self,
    ) -> Option<(
        raw_window_handle::RawWindowHandle,
        raw_window_handle::RawDisplayHandle,
    )> {
        match self {
            Self::Pure(_) => None,
            #[cfg(feature = "xlib")]
            Self::Xlib(w) => {
                if w.display.is_null() || w.window == 0 {
                    return None;
                }
                let display_ptr = std::ptr::NonNull::new(w.display as *mut std::ffi::c_void)?;
                let screen = unsafe { xlib::XDefaultScreen(w.display) };
                let win_handle = raw_window_handle::XlibWindowHandle::new(w.window);
                let disp_handle =
                    raw_window_handle::XlibDisplayHandle::new(Some(display_ptr), screen);
                Some((
                    raw_window_handle::RawWindowHandle::Xlib(win_handle),
                    raw_window_handle::RawDisplayHandle::Xlib(disp_handle),
                ))
            }
        }
    }
}

/// Linux X11 Event Loop driving message dispatch and frame pacing.
pub struct X11EventLoop {
    pub window: X11Window,
}

impl X11EventLoop {
    pub fn new(window: X11Window) -> Self {
        Self { window }
    }
}

impl EventLoop for X11EventLoop {
    fn run<F>(&mut self, mut handler: F)
    where
        F: FnMut(PlatformEvent, &mut EventLoopControl),
    {
        let mut control = EventLoopControl::Poll;

        while control != EventLoopControl::Exit {
            let events = self.window.poll_events();
            for event in events {
                handler(event, &mut control);
                if control == EventLoopControl::Exit {
                    return;
                }
            }

            match control {
                EventLoopControl::Poll => std::thread::yield_now(),
                EventLoopControl::Wait => std::thread::sleep(Duration::from_millis(150)),
                EventLoopControl::WaitUntil(instant) => {
                    let now = std::time::Instant::now();
                    if let Some(dur) = instant.checked_duration_since(now) {
                        std::thread::sleep(dur.min(Duration::from_millis(150)));
                    }
                }
                EventLoopControl::Exit => break,
            }
        }
    }
}
