use crate::events::{KeyCode, Modifiers, MouseButton, PlatformEvent};

use super::{WaylandDecoder, WaylandWindow, XDG_SURFACE_ACK_CONFIGURE, XDG_WM_BASE_PONG};

impl WaylandWindow {
    /// Internal event dispatcher handling registry, ping/pong, configure, and input events.
    pub(super) fn handle_event(
        &mut self,
        object_id: u32,
        opcode: u16,
        payload: &[u8],
        sync_done: &mut bool,
        target_callback_id: u32,
    ) {
        // 1. Sync callback done event (opcode 0)
        if object_id == target_callback_id && opcode == 0 {
            *sync_done = true;
            return;
        }

        // 2. Registry global advertisement (registry_id, opcode 0)
        if object_id == self.registry_id && opcode == 0 {
            let mut decoder = WaylandDecoder::new(payload);
            if let (Some(name), Some(interface), _version) = (
                decoder.read_u32(),
                decoder.read_string(),
                decoder.read_u32(),
            ) {
                match interface.as_str() {
                    "wl_compositor" => self.globals.compositor_name = Some(name),
                    "wl_shm" => self.globals.shm_name = Some(name),
                    "xdg_wm_base" => self.globals.xdg_wm_base_name = Some(name),
                    "wl_seat" => self.globals.seat_name = Some(name),
                    _ => {}
                }
            }
            return;
        }

        // 3. xdg_wm_base ping event (opcode 0)
        if object_id == self.xdg_wm_base_id && opcode == 0 {
            let mut decoder = WaylandDecoder::new(payload);
            if let Some(serial) = decoder.read_u32() {
                // Respond immediately with pong
                self.encoder.begin_message();
                self.encoder.push_u32(serial);
                self.encoder
                    .finish_message(self.xdg_wm_base_id, XDG_WM_BASE_PONG);
                let _ = self.send_message(None);
            }
            return;
        }

        // 4. xdg_surface configure event (opcode 0)
        if object_id == self.xdg_surface_id && opcode == 0 {
            let mut decoder = WaylandDecoder::new(payload);
            if let Some(serial) = decoder.read_u32() {
                // Ack configure
                self.encoder.begin_message();
                self.encoder.push_u32(serial);
                self.encoder
                    .finish_message(self.xdg_surface_id, XDG_SURFACE_ACK_CONFIGURE);
                let _ = self.send_message(None);
                self.redraw_requested = true;
            }
            return;
        }

        // 5. xdg_toplevel configure event (opcode 0)
        if object_id == self.xdg_toplevel_id && opcode == 0 {
            let mut decoder = WaylandDecoder::new(payload);
            if let (Some(w), Some(h)) = (decoder.read_i32(), decoder.read_i32()) {
                if w > 0
                    && h > 0
                    && (w as u32 != self.config.width || h as u32 != self.config.height)
                {
                    let (width, height) = (w as u32, h as u32);
                    self.config.width = width;
                    self.config.height = height;
                    let _ = self.recreate_shm_buffer(width, height);
                    self.event_queue
                        .push_back(PlatformEvent::WindowResized { width, height });
                }
            }
            return;
        }

        // 6. xdg_toplevel close event (opcode 1)
        if object_id == self.xdg_toplevel_id && opcode == 1 {
            self.event_queue
                .push_back(PlatformEvent::WindowCloseRequested);
            return;
        }

        // 7. Pointer events
        if object_id == self.pointer_id {
            self.handle_pointer_event(opcode, payload);
            return;
        }

        // 8. Keyboard key event
        if object_id == self.keyboard_id && opcode == 3 {
            self.handle_keyboard_event(payload);
        }
    }

    fn handle_pointer_event(&mut self, opcode: u16, payload: &[u8]) {
        match opcode {
            // enter(serial, surface, surface_x, surface_y)
            0 => {
                let mut decoder = WaylandDecoder::new(payload);
                let _serial = decoder.read_u32();
                let _surface = decoder.read_u32();
                if let (Some(x), Some(y)) = (decoder.read_fixed(), decoder.read_fixed()) {
                    let px = x as f32;
                    let py = y as f32;
                    self.cursor_pos = (px, py);
                    self.event_queue
                        .push_back(PlatformEvent::MouseMove { x: px, y: py });
                }
            }
            // leave(serial, surface)
            1 => {
                self.event_queue.push_back(PlatformEvent::CursorLeft);
            }
            // motion(time, surface_x, surface_y)
            2 => {
                let mut decoder = WaylandDecoder::new(payload);
                let _time = decoder.read_u32();
                if let (Some(x), Some(y)) = (decoder.read_fixed(), decoder.read_fixed()) {
                    let px = x as f32;
                    let py = y as f32;
                    self.cursor_pos = (px, py);
                    self.event_queue
                        .push_back(PlatformEvent::MouseMove { x: px, y: py });
                }
            }
            // button(serial, time, button, state)
            3 => {
                let mut decoder = WaylandDecoder::new(payload);
                let _serial = decoder.read_u32();
                if let Some(s) = _serial {
                    self.last_serial = s;
                }
                let _time = decoder.read_u32();
                if let (Some(btn), Some(state)) = (decoder.read_u32(), decoder.read_u32()) {
                    let button = match btn {
                        0x110 => MouseButton::Left,
                        0x111 => MouseButton::Right,
                        0x112 => MouseButton::Middle,
                        _ => MouseButton::Left,
                    };
                    let (x, y) = self.cursor_pos;
                    if state == 1 {
                        if button == MouseButton::Left {
                            let now = std::time::Instant::now();
                            if let Some((prev_time, px, py)) = self.last_click {
                                if now.duration_since(prev_time).as_millis() < 400
                                    && (px - x).abs() < 6.0
                                    && (py - y).abs() < 6.0
                                {
                                    self.event_queue
                                        .push_back(PlatformEvent::DoubleClick { button, x, y });
                                    self.last_click = None;
                                } else {
                                    self.last_click = Some((now, x, y));
                                }
                            } else {
                                self.last_click = Some((now, x, y));
                            }
                        }
                        self.event_queue
                            .push_back(PlatformEvent::MouseDown { x, y, button });
                    } else {
                        self.event_queue
                            .push_back(PlatformEvent::MouseUp { x, y, button });
                    }
                }
            }
            // axis(time, axis, value)
            4 => {
                let mut decoder = WaylandDecoder::new(payload);
                let _time = decoder.read_u32();
                if let (Some(axis), Some(value)) = (decoder.read_u32(), decoder.read_fixed()) {
                    let (delta_x, delta_y) = if axis == 0 {
                        (0.0, value as f32)
                    } else {
                        (value as f32, 0.0)
                    };
                    self.event_queue.push_back(PlatformEvent::Scroll {
                        delta_x,
                        delta_y,
                        is_momentum: false,
                    });
                }
            }
            _ => {}
        }
    }

    fn handle_keyboard_event(&mut self, payload: &[u8]) {
        let mut decoder = WaylandDecoder::new(payload);
        let _serial = decoder.read_u32();
        let _time = decoder.read_u32();
        if let (Some(key), Some(state)) = (decoder.read_u32(), decoder.read_u32()) {
            let (key_code, ch) = map_evdev_key(key);
            if state == 1 {
                self.event_queue.push_back(PlatformEvent::KeyDown {
                    key: key_code,
                    modifiers: Modifiers::default(),
                });
                if let Some(c) = ch {
                    self.event_queue
                        .push_back(PlatformEvent::ReceivedCharacter(c));
                }
            } else {
                self.event_queue.push_back(PlatformEvent::KeyUp {
                    key: key_code,
                    modifiers: Modifiers::default(),
                });
            }
        }
    }
}

fn map_evdev_key(key: u32) -> (KeyCode, Option<char>) {
    match key {
        1 => (KeyCode::Escape, None),
        2 => (KeyCode::Digit1, Some('1')),
        3 => (KeyCode::Digit2, Some('2')),
        4 => (KeyCode::Digit3, Some('3')),
        5 => (KeyCode::Digit4, Some('4')),
        6 => (KeyCode::Digit5, Some('5')),
        7 => (KeyCode::Digit6, Some('6')),
        8 => (KeyCode::Digit7, Some('7')),
        9 => (KeyCode::Digit8, Some('8')),
        10 => (KeyCode::Digit9, Some('9')),
        11 => (KeyCode::Digit0, Some('0')),
        12 => (KeyCode::Minus, Some('-')),
        13 => (KeyCode::Equals, Some('=')),
        14 => (KeyCode::Backspace, None),
        15 => (KeyCode::Tab, Some('\t')),
        16 => (KeyCode::KeyQ, Some('q')),
        17 => (KeyCode::KeyW, Some('w')),
        18 => (KeyCode::KeyE, Some('e')),
        19 => (KeyCode::KeyR, Some('r')),
        20 => (KeyCode::KeyT, Some('t')),
        21 => (KeyCode::KeyY, Some('y')),
        22 => (KeyCode::KeyU, Some('u')),
        23 => (KeyCode::KeyI, Some('i')),
        24 => (KeyCode::KeyO, Some('o')),
        25 => (KeyCode::KeyP, Some('p')),
        26 => (KeyCode::BracketLeft, Some('[')),
        27 => (KeyCode::BracketRight, Some(']')),
        28 => (KeyCode::Enter, Some('\n')),
        30 => (KeyCode::KeyA, Some('a')),
        31 => (KeyCode::KeyS, Some('s')),
        32 => (KeyCode::KeyD, Some('d')),
        33 => (KeyCode::KeyF, Some('f')),
        34 => (KeyCode::KeyG, Some('g')),
        35 => (KeyCode::KeyH, Some('h')),
        36 => (KeyCode::KeyJ, Some('j')),
        37 => (KeyCode::KeyK, Some('k')),
        38 => (KeyCode::KeyL, Some('l')),
        39 => (KeyCode::Semicolon, Some(';')),
        40 => (KeyCode::Quote, Some('\'')),
        41 => (KeyCode::Backquote, Some('`')),
        43 => (KeyCode::Backslash, Some('\\')),
        44 => (KeyCode::KeyZ, Some('z')),
        45 => (KeyCode::KeyX, Some('x')),
        46 => (KeyCode::KeyC, Some('c')),
        47 => (KeyCode::KeyV, Some('v')),
        48 => (KeyCode::KeyB, Some('b')),
        49 => (KeyCode::KeyN, Some('n')),
        50 => (KeyCode::KeyM, Some('m')),
        51 => (KeyCode::Comma, Some(',')),
        52 => (KeyCode::Period, Some('.')),
        53 => (KeyCode::Slash, Some('/')),
        57 => (KeyCode::Space, Some(' ')),
        103 => (KeyCode::ArrowUp, None),
        105 => (KeyCode::ArrowLeft, None),
        106 => (KeyCode::ArrowRight, None),
        108 => (KeyCode::ArrowDown, None),
        111 => (KeyCode::Delete, None),
        _ => (KeyCode::Unknown, None),
    }
}
