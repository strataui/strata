//! Pure-Rust Wayland Client Protocol Backend and Hardware Event Loop.
//!
//! Provides zero-dependency native Wayland windowing over UNIX domain sockets
//! (`$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY` or `wayland-0`), wire protocol encoding/decoding,
//! POSIX shared memory surface presentation (`wl_shm`), XDG Shell window lifecycle
//! (`xdg_wm_base`, `xdg_surface`, `xdg_toplevel`), and input event translation (`wl_seat`).

#![cfg(target_os = "linux")]

mod events;
mod wire;

pub use wire::{ShmBuffer, WaylandDecoder, WaylandEncoder};

use crate::events::PlatformEvent;
use crate::raw_abi::wayland::WaylandHeader;
use crate::window::{
    CursorIcon, EventLoop, EventLoopControl, PlatformWindow, WindowConfig, WindowMode,
};
use std::collections::VecDeque;
use std::io::Read;
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use wire::sendmsg_with_fd;

// Standard Wayland wire format constants
pub const WL_DISPLAY_ID: u32 = 1;

// wl_display opcodes
pub const WL_DISPLAY_SYNC: u16 = 0;
pub const WL_DISPLAY_GET_REGISTRY: u16 = 1;

// wl_registry opcodes
pub const WL_REGISTRY_BIND: u16 = 0;

// wl_compositor opcodes
pub const WL_COMPOSITOR_CREATE_SURFACE: u16 = 0;

// wl_shm opcodes & formats
pub const WL_SHM_CREATE_POOL: u16 = 0;
pub const WL_SHM_FORMAT_ARGB8888: u32 = 0;
pub const WL_SHM_FORMAT_XRGB8888: u32 = 1;

// wl_shm_pool opcodes
pub const WL_SHM_POOL_CREATE_BUFFER: u16 = 0;
pub const WL_SHM_POOL_DESTROY: u16 = 1;
pub const WL_SHM_POOL_RESIZE: u16 = 2;

// wl_surface opcodes
pub const WL_SURFACE_DESTROY: u16 = 0;
pub const WL_SURFACE_ATTACH: u16 = 1;
pub const WL_SURFACE_DAMAGE: u16 = 2;
pub const WL_SURFACE_COMMIT: u16 = 6;

// xdg_wm_base opcodes
pub const XDG_WM_BASE_DESTROY: u16 = 0;
pub const XDG_WM_BASE_GET_XDG_SURFACE: u16 = 2;
pub const XDG_WM_BASE_PONG: u16 = 3;

// xdg_surface opcodes
pub const XDG_SURFACE_DESTROY: u16 = 0;
pub const XDG_SURFACE_GET_TOPLEVEL: u16 = 1;
pub const XDG_SURFACE_ACK_CONFIGURE: u16 = 4;

// xdg_toplevel opcodes
pub const XDG_TOPLEVEL_DESTROY: u16 = 0;
pub const XDG_TOPLEVEL_SET_TITLE: u16 = 2;
pub const XDG_TOPLEVEL_SET_APP_ID: u16 = 3;
pub const XDG_TOPLEVEL_MOVE: u16 = 5;
pub const XDG_TOPLEVEL_RESIZE: u16 = 6;
pub const XDG_TOPLEVEL_SET_MAXIMIZED: u16 = 9;
pub const XDG_TOPLEVEL_UNSET_MAXIMIZED: u16 = 10;
pub const XDG_TOPLEVEL_SET_MINIMIZED: u16 = 13;

// wl_seat opcodes
pub const WL_SEAT_GET_POINTER: u16 = 0;
pub const WL_SEAT_GET_KEYBOARD: u16 = 1;

/// Discovered global Wayland objects in compositor registry.
#[derive(Debug, Default, Clone)]
pub struct WaylandGlobals {
    pub compositor_name: Option<u32>,
    pub shm_name: Option<u32>,
    pub xdg_wm_base_name: Option<u32>,
    pub seat_name: Option<u32>,
}

/// Pure-Rust Wayland window implementation backed by UNIX domain socket IPC.
pub struct WaylandWindow {
    stream: Option<UnixStream>,
    pub(super) config: WindowConfig,
    scale_factor: f32,
    is_focused: bool,
    cursor: CursorIcon,
    pub redraw_requested: bool,
    pub(super) event_queue: VecDeque<PlatformEvent>,
    pub(super) encoder: WaylandEncoder,
    next_id: u32,
    pub globals: WaylandGlobals,
    // Bound object IDs
    pub registry_id: u32,
    pub compositor_id: u32,
    pub shm_id: u32,
    pub xdg_wm_base_id: u32,
    pub seat_id: u32,
    pub surface_id: u32,
    pub xdg_surface_id: u32,
    pub xdg_toplevel_id: u32,
    pub pointer_id: u32,
    pub keyboard_id: u32,
    pub last_serial: u32,
    // Swapchain Shm Buffer
    pub shm_buffer: Option<ShmBuffer>,
    read_buffer: Vec<u8>,
    pub cursor_pos: (f32, f32),
    pub last_click: Option<(std::time::Instant, f32, f32)>,
}

impl WaylandWindow {
    /// Attempts to connect to the active Wayland compositor and instantiate a native window.
    pub fn new(config: WindowConfig) -> Result<Self, String> {
        let socket_path = crate::raw_abi::wayland::default_socket_path();
        let stream = UnixStream::connect(&socket_path).map_err(|e| {
            format!(
                "Cannot connect to Wayland socket \"{}\": {}",
                socket_path, e
            )
        })?;
        stream
            .set_nonblocking(true)
            .map_err(|e| format!("Failed to set nonblocking stream: {}", e))?;

        let mut window = Self {
            stream: Some(stream),
            config,
            scale_factor: 1.0,
            is_focused: true,
            cursor: CursorIcon::Default,
            redraw_requested: true,
            event_queue: VecDeque::new(),
            encoder: WaylandEncoder::new(),
            next_id: 2,
            globals: WaylandGlobals::default(),
            registry_id: 2,
            compositor_id: 3,
            shm_id: 4,
            xdg_wm_base_id: 5,
            seat_id: 6,
            surface_id: 7,
            xdg_surface_id: 8,
            xdg_toplevel_id: 9,
            pointer_id: 10,
            keyboard_id: 11,
            last_serial: 0,
            shm_buffer: None,
            read_buffer: Vec::with_capacity(4096),
            cursor_pos: (0.0, 0.0),
            last_click: None,
        };

        window.init_wayland_connection()?;
        Ok(window)
    }

    /// Allocates an internal object ID.
    fn allocate_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Sends encoded message down the UNIX socket.
    pub(super) fn send_message(&mut self, fd_to_send: Option<RawFd>) -> Result<(), String> {
        if let Some(ref mut stream) = self.stream {
            let bytes = self.encoder.as_bytes();
            sendmsg_with_fd(stream.as_raw_fd(), bytes, fd_to_send)
                .map_err(|e| format!("Wayland sendmsg error: {}", e))?;
            self.encoder.clear();
            Ok(())
        } else {
            Ok(())
        }
    }

    /// Performs the initial Wayland connection handshake: binds registry, waits for globals,
    /// creates surface and toplevel window.
    fn init_wayland_connection(&mut self) -> Result<(), String> {
        // 1. Get registry (object 1, opcode 1 -> registry_id 2)
        self.registry_id = self.allocate_id();
        self.encoder.begin_message();
        self.encoder.push_u32(self.registry_id);
        self.encoder
            .finish_message(WL_DISPLAY_ID, WL_DISPLAY_GET_REGISTRY);
        self.send_message(None)?;

        // 2. Sync to receive initial registry globals
        let sync_cb = self.allocate_id();
        self.encoder.begin_message();
        self.encoder.push_u32(sync_cb);
        self.encoder.finish_message(WL_DISPLAY_ID, WL_DISPLAY_SYNC);
        self.send_message(None)?;

        // Read until sync callback completes
        self.roundtrip(sync_cb)?;

        // 3. Bind required global interfaces
        if let Some(comp_name) = self.globals.compositor_name {
            self.compositor_id = self.allocate_id();
            self.encoder.begin_message();
            self.encoder.push_u32(comp_name);
            self.encoder.push_string("wl_compositor");
            self.encoder.push_u32(4); // version 4
            self.encoder.push_u32(self.compositor_id);
            self.encoder
                .finish_message(self.registry_id, WL_REGISTRY_BIND);
            self.send_message(None)?;
        } else {
            return Err("Wayland compositor does not export wl_compositor".to_string());
        }

        if let Some(shm_name) = self.globals.shm_name {
            self.shm_id = self.allocate_id();
            self.encoder.begin_message();
            self.encoder.push_u32(shm_name);
            self.encoder.push_string("wl_shm");
            self.encoder.push_u32(1); // version 1
            self.encoder.push_u32(self.shm_id);
            self.encoder
                .finish_message(self.registry_id, WL_REGISTRY_BIND);
            self.send_message(None)?;
        } else {
            return Err("Wayland compositor does not export wl_shm".to_string());
        }

        if let Some(wm_name) = self.globals.xdg_wm_base_name {
            self.xdg_wm_base_id = self.allocate_id();
            self.encoder.begin_message();
            self.encoder.push_u32(wm_name);
            self.encoder.push_string("xdg_wm_base");
            self.encoder.push_u32(1); // version 1
            self.encoder.push_u32(self.xdg_wm_base_id);
            self.encoder
                .finish_message(self.registry_id, WL_REGISTRY_BIND);
            self.send_message(None)?;
        } else {
            return Err("Wayland compositor does not export xdg_wm_base".to_string());
        }

        if let Some(seat_name) = self.globals.seat_name {
            self.seat_id = self.allocate_id();
            self.encoder.begin_message();
            self.encoder.push_u32(seat_name);
            self.encoder.push_string("wl_seat");
            self.encoder.push_u32(5); // version 5
            self.encoder.push_u32(self.seat_id);
            self.encoder
                .finish_message(self.registry_id, WL_REGISTRY_BIND);
            self.send_message(None)?;

            // Bind pointer and keyboard
            self.pointer_id = self.allocate_id();
            self.encoder.begin_message();
            self.encoder.push_u32(self.pointer_id);
            self.encoder
                .finish_message(self.seat_id, WL_SEAT_GET_POINTER);
            self.send_message(None)?;

            self.keyboard_id = self.allocate_id();
            self.encoder.begin_message();
            self.encoder.push_u32(self.keyboard_id);
            self.encoder
                .finish_message(self.seat_id, WL_SEAT_GET_KEYBOARD);
            self.send_message(None)?;
        }

        // 4. Create surface
        self.surface_id = self.allocate_id();
        self.encoder.begin_message();
        self.encoder.push_u32(self.surface_id);
        self.encoder
            .finish_message(self.compositor_id, WL_COMPOSITOR_CREATE_SURFACE);
        self.send_message(None)?;

        // 5. Create xdg_surface
        self.xdg_surface_id = self.allocate_id();
        self.encoder.begin_message();
        self.encoder.push_u32(self.xdg_surface_id);
        self.encoder.push_u32(self.surface_id);
        self.encoder
            .finish_message(self.xdg_wm_base_id, XDG_WM_BASE_GET_XDG_SURFACE);
        self.send_message(None)?;

        // 6. Create xdg_toplevel
        self.xdg_toplevel_id = self.allocate_id();
        self.encoder.begin_message();
        self.encoder.push_u32(self.xdg_toplevel_id);
        self.encoder
            .finish_message(self.xdg_surface_id, XDG_SURFACE_GET_TOPLEVEL);
        self.send_message(None)?;

        // Set title and app_id
        self.encoder.begin_message();
        self.encoder.push_string(&self.config.title);
        self.encoder
            .finish_message(self.xdg_toplevel_id, XDG_TOPLEVEL_SET_TITLE);
        self.send_message(None)?;

        self.encoder.begin_message();
        self.encoder.push_string("strata");
        self.encoder
            .finish_message(self.xdg_toplevel_id, XDG_TOPLEVEL_SET_APP_ID);
        self.send_message(None)?;

        // Initial commit to request configure event
        self.encoder.begin_message();
        self.encoder
            .finish_message(self.surface_id, WL_SURFACE_COMMIT);
        self.send_message(None)?;

        // Allocate initial SHM buffer
        self.recreate_shm_buffer(self.config.width, self.config.height)?;

        Ok(())
    }

    /// Re-allocates the shared memory buffer and registers it with the compositor.
    pub(super) fn recreate_shm_buffer(&mut self, width: u32, height: u32) -> Result<(), String> {
        let pool_id = self.allocate_id();
        let buffer_id = self.allocate_id();
        let buffer = ShmBuffer::new(pool_id, buffer_id, width, height)?;

        // Send wl_shm.create_pool with buffer fd
        self.encoder.begin_message();
        self.encoder.push_u32(pool_id);
        self.encoder.push_i32(buffer.size as i32);
        self.encoder.finish_message(self.shm_id, WL_SHM_CREATE_POOL);
        self.send_message(Some(buffer.fd))?;

        // Send wl_shm_pool.create_buffer
        self.encoder.begin_message();
        self.encoder.push_u32(buffer_id);
        self.encoder.push_i32(0); // offset
        self.encoder.push_i32(width as i32);
        self.encoder.push_i32(height as i32);
        self.encoder.push_i32((width * 4) as i32); // stride
        self.encoder.push_u32(WL_SHM_FORMAT_ARGB8888);
        self.encoder
            .finish_message(pool_id, WL_SHM_POOL_CREATE_BUFFER);
        self.send_message(None)?;

        self.shm_buffer = Some(buffer);
        Ok(())
    }

    /// Blocks until a specific `wl_callback` fires `done`.
    fn roundtrip(&mut self, target_callback_id: u32) -> Result<(), String> {
        let mut done = false;
        let start = std::time::Instant::now();
        while !done {
            if start.elapsed() > std::time::Duration::from_secs(5) {
                return Err("Wayland roundtrip timed out".to_string());
            }
            self.read_and_dispatch(&mut done, target_callback_id)?;
            if !done {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        Ok(())
    }

    /// Reads available bytes from socket and dispatches Wayland events.
    fn read_and_dispatch(
        &mut self,
        sync_done: &mut bool,
        target_callback_id: u32,
    ) -> Result<(), String> {
        if let Some(ref mut stream) = self.stream {
            let mut chunk = [0u8; 4096];
            let mut peer_closed = false;
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => {
                        peer_closed = true;
                        break;
                    }
                    Ok(n) => {
                        self.read_buffer.extend_from_slice(&chunk[..n]);
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) => return Err(format!("Wayland socket read error: {}", e)),
                }
            }

            // Parse complete messages from buffer
            while self.read_buffer.len() >= 8 {
                let header = WaylandHeader::from_bytes(&self.read_buffer[..8]).unwrap();
                let msg_len = header.size as usize;
                if msg_len < 8 || self.read_buffer.len() < msg_len {
                    break;
                }

                let payload = self.read_buffer[8..msg_len].to_vec();
                self.read_buffer.drain(..msg_len);
                self.handle_event(
                    header.object_id,
                    header.opcode,
                    &payload,
                    sync_done,
                    target_callback_id,
                );
            }

            if peer_closed && !*sync_done {
                return Err("Wayland server closed connection".to_string());
            }
        }
        Ok(())
    }

    /// Presents a 32-bit BGRA buffer directly to the Wayland surface via `wl_shm`.
    pub fn present_bgra(&mut self, pixels: &[u8], width: u32, height: u32) -> Result<(), String> {
        if let Some(ref mut shm) = self.shm_buffer {
            if shm.width != width || shm.height != height {
                self.recreate_shm_buffer(width, height)?;
            }
        } else {
            self.recreate_shm_buffer(width, height)?;
        }

        if let Some(ref mut shm) = self.shm_buffer {
            shm.write_pixels(pixels);

            // Attach buffer
            self.encoder.begin_message();
            self.encoder.push_u32(shm.buffer_id);
            self.encoder.push_i32(0); // x
            self.encoder.push_i32(0); // y
            self.encoder
                .finish_message(self.surface_id, WL_SURFACE_ATTACH);
            self.send_message(None)?;

            // Damage surface
            self.encoder.begin_message();
            self.encoder.push_i32(0);
            self.encoder.push_i32(0);
            self.encoder.push_i32(width as i32);
            self.encoder.push_i32(height as i32);
            self.encoder
                .finish_message(self.surface_id, WL_SURFACE_DAMAGE);
            self.send_message(None)?;

            // Commit surface
            self.encoder.begin_message();
            self.encoder
                .finish_message(self.surface_id, WL_SURFACE_COMMIT);
            self.send_message(None)?;
        }

        Ok(())
    }

    /// Pumps incoming Wayland socket events and returns translated platform events.
    pub fn poll_native_events(&mut self) -> Vec<PlatformEvent> {
        let mut dummy = false;
        let _ = self.read_and_dispatch(&mut dummy, 0);
        self.event_queue.drain(..).collect()
    }
}

impl PlatformWindow for WaylandWindow {
    fn title(&self) -> &str {
        &self.config.title
    }

    fn set_title(&mut self, title: &str) {
        self.config.title = title.to_string();
        self.encoder.begin_message();
        self.encoder.push_string(title);
        self.encoder
            .finish_message(self.xdg_toplevel_id, XDG_TOPLEVEL_SET_TITLE);
        let _ = self.send_message(None);
    }

    fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    fn set_size(&mut self, width: u32, height: u32) {
        self.config.width = width;
        self.config.height = height;
        let _ = self.recreate_shm_buffer(width, height);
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
        let prev = self.config.mode;
        self.config.mode = mode;
        match mode {
            WindowMode::Maximized => {
                self.encoder.begin_message();
                self.encoder
                    .finish_message(self.xdg_toplevel_id, XDG_TOPLEVEL_SET_MAXIMIZED);
                let _ = self.send_message(None);
                if prev != WindowMode::Maximized {
                    self.push_event(PlatformEvent::WindowMaximized(true));
                }
            }
            WindowMode::Minimized => {
                self.encoder.begin_message();
                self.encoder
                    .finish_message(self.xdg_toplevel_id, XDG_TOPLEVEL_SET_MINIMIZED);
                let _ = self.send_message(None);
            }
            WindowMode::Windowed => {
                self.encoder.begin_message();
                self.encoder
                    .finish_message(self.xdg_toplevel_id, XDG_TOPLEVEL_UNSET_MAXIMIZED);
                let _ = self.send_message(None);
                if prev == WindowMode::Maximized {
                    self.push_event(PlatformEvent::WindowMaximized(false));
                }
            }
            _ => {}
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
        self.poll_native_events()
    }

    fn push_event(&mut self, event: PlatformEvent) {
        self.event_queue.push_back(event);
    }

    fn begin_window_drag(&mut self, _x: f32, _y: f32) {
        if self.seat_id != 0 {
            self.encoder.begin_message();
            self.encoder.push_u32(self.seat_id);
            self.encoder.push_u32(self.last_serial);
            self.encoder
                .finish_message(self.xdg_toplevel_id, XDG_TOPLEVEL_MOVE);
            let _ = self.send_message(None);
        }
    }

    fn begin_window_resize(&mut self, edge: crate::csd::CsdHitZone, _x: f32, _y: f32) {
        if self.seat_id != 0 {
            if let Some(wayland_edge) = edge.to_wayland_resize_edge() {
                self.encoder.begin_message();
                self.encoder.push_u32(self.seat_id);
                self.encoder.push_u32(self.last_serial);
                self.encoder.push_u32(wayland_edge);
                self.encoder
                    .finish_message(self.xdg_toplevel_id, XDG_TOPLEVEL_RESIZE);
                let _ = self.send_message(None);
            }
        }
    }
}

impl crate::window::NativeSurfaceWindow for WaylandWindow {
    fn present_surface(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), crate::surface::PresentError> {
        self.present_bgra(pixels, width, height)
            .map_err(crate::surface::PresentError::Custom)
    }
}

/// Pure-Rust Wayland native event loop driving event dispatch and frame pacing.
pub struct WaylandEventLoop {
    pub window: WaylandWindow,
    pub control: EventLoopControl,
}

impl WaylandEventLoop {
    /// Creates a new event loop driving the given Wayland window.
    pub fn new(window: WaylandWindow) -> Self {
        Self {
            window,
            control: EventLoopControl::Poll,
        }
    }
}

impl EventLoop for WaylandEventLoop {
    fn run<F>(&mut self, mut handler: F)
    where
        F: FnMut(PlatformEvent, &mut EventLoopControl),
    {
        while self.control != EventLoopControl::Exit {
            let events = self.window.poll_native_events();
            for event in events {
                handler(event, &mut self.control);
                if self.control == EventLoopControl::Exit {
                    break;
                }
            }

            if self.window.is_redraw_requested() {
                self.window.redraw_requested = false;
                handler(PlatformEvent::RedrawRequested, &mut self.control);
            }

            match self.control {
                EventLoopControl::Poll => std::thread::yield_now(),
                EventLoopControl::Wait => std::thread::sleep(std::time::Duration::from_millis(150)),
                EventLoopControl::WaitUntil(instant) => {
                    let now = std::time::Instant::now();
                    if let Some(dur) = instant.checked_duration_since(now) {
                        std::thread::sleep(dur.min(std::time::Duration::from_millis(150)));
                    }
                }
                EventLoopControl::Exit => break,
            }
        }
    }
}
