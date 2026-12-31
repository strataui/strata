//! Pure-Rust X11 native window implementation with MIT-SHM presentation and event decoding.

use super::client::PureX11Client;
use super::keymap::map_x11_pure_keycode;
use super::wire::{default_x11_socket_path, X11ShmSegment};
use crate::events::{Modifiers, MouseButton, PlatformEvent};
use crate::surface::PresentError;
use crate::window::{
    CursorIcon, NativeSurfaceWindow, PlatformWindow, WindowConfig, WindowMode,
};
use std::collections::VecDeque;
use std::io::Read;

/// Pure-Rust X11 native desktop window instance with MIT-SHM support.
pub struct PureX11Window {
    pub client: PureX11Client,
    pub window_id: u32,
    pub gc_id: u32,
    pub config: WindowConfig,
    pub scale_factor: f32,
    pub is_focused: bool,
    pub cursor: CursorIcon,
    pub redraw_requested: bool,
    pub shm: Option<X11ShmSegment>,
    pub event_queue: VecDeque<PlatformEvent>,
    pub last_click: Option<(std::time::Instant, f32, f32)>,
    pub moveresize_atom: Option<u32>,
}

impl PureX11Window {
    /// Creates a native pure-Rust X11 window over the default local display socket.
    pub fn new(config: WindowConfig) -> Result<Self, String> {
        let socket_path = default_x11_socket_path();
        Self::connect_to_socket(&socket_path, config)
    }

    /// Connects to a specific socket path and initializes the window and graphics context.
    pub fn connect_to_socket(socket_path: &str, config: WindowConfig) -> Result<Self, String> {
        let mut client = PureX11Client::connect(socket_path)?;

        let window_id = client.allocate_id();
        let gc_id = client.allocate_id();

        let w = config.width.max(100) as u16;
        let h = config.height.max(100) as u16;

        client.create_window(window_id, client.info.root_window, w, h)?;
        client.set_wm_name(window_id, &config.title)?;
        client.create_gc(gc_id, window_id)?;
        client.map_window(window_id)?;

        let mut window = Self {
            client,
            window_id,
            gc_id,
            config,
            scale_factor: 1.0,
            is_focused: true,
            cursor: CursorIcon::Default,
            redraw_requested: true,
            shm: None,
            event_queue: VecDeque::new(),
            last_click: None,
            moveresize_atom: None,
        };

        window.init_shm_buffer(w as u32, h as u32)?;
        Ok(window)
    }

    /// Dispatches an EWMH `_NET_WM_MOVERESIZE` client message delegating window drag or resize.
    pub fn send_moveresize(
        &mut self,
        x: f32,
        y: f32,
        direction: u32,
        button: u32,
    ) -> Result<(), String> {
        let atom = if let Some(a) = self.moveresize_atom {
            a
        } else {
            let a = self.client.intern_atom("_NET_WM_MOVERESIZE", false)?;
            self.moveresize_atom = Some(a);
            a
        };
        let root = self.client.info.root_window;
        let data = [
            x as u32, y as u32, direction, button, 1, // source indication: normal application
        ];
        self.client
            .send_client_message(root, 0x0018_0000, self.window_id, atom, data)
    }

    /// Dispatches an EWMH `_NET_WM_STATE` client message for window maximize or restore.
    pub fn set_wm_state_maximized(&mut self, maximized: bool) -> Result<(), String> {
        let wm_state = self.client.intern_atom("_NET_WM_STATE", false)?;
        let max_vert = self
            .client
            .intern_atom("_NET_WM_STATE_MAXIMIZED_VERT", false)?;
        let max_horz = self
            .client
            .intern_atom("_NET_WM_STATE_MAXIMIZED_HORZ", false)?;
        let root = self.client.info.root_window;
        let action = if maximized { 1u32 } else { 0u32 };
        let data = [action, max_vert, max_horz, 1, 0];
        self.client
            .send_client_message(root, 0x0018_0000, self.window_id, wm_state, data)
    }

    /// Allocates or resizes the shared memory segment if MIT-SHM is supported.
    fn init_shm_buffer(&mut self, width: u32, height: u32) -> Result<(), String> {
        if let Some(shm_opcode) = self.client.mit_shm_opcode {
            let shmseg_id = self.client.allocate_id();
            let size = (width * height * 4) as usize;
            let shm = X11ShmSegment::new(shmseg_id, size)?;
            self.client.shm_attach(shm_opcode, shmseg_id, shm.shmid)?;
            self.shm = Some(shm);
        }
        Ok(())
    }

    /// Presents a BGRA8 pixel buffer directly via MIT-SHM (or streaming PutImage fallback).
    pub fn present_bgra(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), PresentError> {
        if let Some(ref mut shm) = self.shm {
            if shm.size < (width * height * 4) as usize {
                let _ = self.init_shm_buffer(width, height);
            }
        }

        if let (Some(shm_opcode), Some(ref mut shm)) =
            (self.client.mit_shm_opcode, self.shm.as_mut())
        {
            shm.write_pixels(pixels);
            self.client
                .shm_put_image(
                    shm_opcode,
                    self.window_id,
                    self.gc_id,
                    shm.shmseg_id,
                    width as u16,
                    height as u16,
                )
                .map_err(PresentError::Custom)?;
        } else {
            self.client
                .put_image(
                    self.window_id,
                    self.gc_id,
                    width as u16,
                    height as u16,
                    pixels,
                )
                .map_err(PresentError::Custom)?;
        }

        self.redraw_requested = false;
        Ok(())
    }

    /// Reads pending 32-byte event packets from the socket and translates them into PlatformEvents.
    pub fn poll_native_events(&mut self) -> Vec<PlatformEvent> {
        let mut chunk = [0u8; 4096];
        loop {
            match self.client.stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    self.client.read_buffer.extend_from_slice(&chunk[..n]);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }

        // Process 32-byte event packets
        while self.client.read_buffer.len() >= 32 {
            let event_bytes = self.client.read_buffer.drain(..32).collect::<Vec<u8>>();
            self.handle_32_byte_event(&event_bytes);
        }

        let mut events = Vec::new();
        while let Some(ev) = self.event_queue.pop_front() {
            events.push(ev);
        }
        events
    }

    /// Decodes a single 32-byte X11 event packet into platform events.
    pub fn handle_32_byte_event(&mut self, pkt: &[u8]) {
        let code = pkt[0] & 0x7F;
        match code {
            // Expose (12)
            12 => {
                self.redraw_requested = true;
            }
            // ConfigureNotify (22)
            22 => {
                if pkt.len() >= 24 {
                    let w = u16::from_ne_bytes(pkt[20..22].try_into().unwrap()) as u32;
                    let h = u16::from_ne_bytes(pkt[22..24].try_into().unwrap()) as u32;
                    if w != self.config.width || h != self.config.height {
                        self.config.width = w;
                        self.config.height = h;
                        self.redraw_requested = true;
                        self.event_queue.push_back(PlatformEvent::WindowResized {
                            width: w,
                            height: h,
                        });
                    }
                }
            }
            // ButtonPress (4)
            4 => {
                let button_num = pkt[1];
                let x = i16::from_ne_bytes(pkt[24..26].try_into().unwrap()) as f32;
                let y = i16::from_ne_bytes(pkt[26..28].try_into().unwrap()) as f32;
                match button_num {
                    1 => {
                        let now = std::time::Instant::now();
                        if let Some((prev_time, px, py)) = self.last_click {
                            if now.duration_since(prev_time).as_millis() < 400
                                && (px - x).abs() < 6.0
                                && (py - y).abs() < 6.0
                            {
                                self.event_queue.push_back(PlatformEvent::DoubleClick {
                                    button: MouseButton::Left,
                                    x,
                                    y,
                                });
                                self.last_click = None;
                            } else {
                                self.last_click = Some((now, x, y));
                            }
                        } else {
                            self.last_click = Some((now, x, y));
                        }
                        self.event_queue.push_back(PlatformEvent::MouseDown {
                            button: MouseButton::Left,
                            x,
                            y,
                        });
                    }
                    2 => self.event_queue.push_back(PlatformEvent::MouseDown {
                        button: MouseButton::Middle,
                        x,
                        y,
                    }),
                    3 => self.event_queue.push_back(PlatformEvent::MouseDown {
                        button: MouseButton::Right,
                        x,
                        y,
                    }),
                    4 => self.event_queue.push_back(PlatformEvent::Scroll {
                        delta_x: 0.0,
                        delta_y: -64.0,
                        is_momentum: false,
                    }),
                    5 => self.event_queue.push_back(PlatformEvent::Scroll {
                        delta_x: 0.0,
                        delta_y: 64.0,
                        is_momentum: false,
                    }),
                    6 => self.event_queue.push_back(PlatformEvent::Scroll {
                        delta_x: -64.0,
                        delta_y: 0.0,
                        is_momentum: false,
                    }),
                    7 => self.event_queue.push_back(PlatformEvent::Scroll {
                        delta_x: 64.0,
                        delta_y: 0.0,
                        is_momentum: false,
                    }),
                    b => self.event_queue.push_back(PlatformEvent::MouseDown {
                        button: MouseButton::Other(b as u16),
                        x,
                        y,
                    }),
                }
            }
            // ButtonRelease (5)
            5 => {
                let button_num = pkt[1];
                let x = i16::from_ne_bytes(pkt[24..26].try_into().unwrap()) as f32;
                let y = i16::from_ne_bytes(pkt[26..28].try_into().unwrap()) as f32;
                let button = match button_num {
                    1 => MouseButton::Left,
                    2 => MouseButton::Middle,
                    3 => MouseButton::Right,
                    b => MouseButton::Other(b as u16),
                };
                self.event_queue
                    .push_back(PlatformEvent::MouseUp { button, x, y });
            }
            // MotionNotify (6)
            6 => {
                let x = i16::from_ne_bytes(pkt[24..26].try_into().unwrap()) as f32;
                let y = i16::from_ne_bytes(pkt[26..28].try_into().unwrap()) as f32;
                self.event_queue
                    .push_back(PlatformEvent::MouseMove { x, y });
            }
            // EnterNotify (7)
            7 => {
                self.is_focused = true;
                self.event_queue
                    .push_back(PlatformEvent::WindowFocused(true));
            }
            // LeaveNotify (8)
            8 => {
                self.is_focused = false;
                self.event_queue.push_back(PlatformEvent::CursorLeft);
                self.event_queue
                    .push_back(PlatformEvent::WindowFocused(false));
            }
            // KeyPress (2)
            2 => {
                let keycode = pkt[1];
                let (key, ch) = map_x11_pure_keycode(keycode);
                self.event_queue.push_back(PlatformEvent::KeyDown {
                    key,
                    modifiers: Modifiers::default(),
                });
                if let Some(c) = ch {
                    self.event_queue
                        .push_back(PlatformEvent::ReceivedCharacter(c));
                }
            }
            // KeyRelease (3)
            3 => {
                let keycode = pkt[1];
                let (key, _) = map_x11_pure_keycode(keycode);
                self.event_queue.push_back(PlatformEvent::KeyUp {
                    key,
                    modifiers: Modifiers::default(),
                });
            }
            // ClientMessage (33)
            33 => {
                self.event_queue
                    .push_back(PlatformEvent::WindowCloseRequested);
            }
            _ => {}
        }
    }
}

impl PlatformWindow for PureX11Window {
    fn title(&self) -> &str {
        &self.config.title
    }

    fn set_title(&mut self, title: &str) {
        self.config.title = title.to_string();
        let _ = self.client.set_wm_name(self.window_id, title);
    }

    fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    fn set_size(&mut self, width: u32, height: u32) {
        self.config.width = width;
        self.config.height = height;
        let _ = self.init_shm_buffer(width, height);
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
        if prev != mode {
            self.redraw_requested = true;
            let _ = self.set_wm_state_maximized(mode == WindowMode::Maximized);
            if mode == WindowMode::Maximized {
                self.push_event(PlatformEvent::WindowMaximized(true));
            } else if prev == WindowMode::Maximized {
                self.push_event(PlatformEvent::WindowMaximized(false));
            }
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

    fn begin_window_drag(&mut self, x: f32, y: f32) {
        let _ = self.send_moveresize(x, y, 8, 1);
    }

    fn begin_window_resize(&mut self, edge: crate::csd::CsdHitZone, x: f32, y: f32) {
        if let Some(dir) = edge.to_x11_moveresize_direction() {
            let _ = self.send_moveresize(x, y, dir, 1);
        }
    }
}

impl NativeSurfaceWindow for PureX11Window {
    fn present_surface(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), PresentError> {
        self.present_bgra(pixels, width, height)
    }
}
