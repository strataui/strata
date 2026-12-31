//! Legacy `xlib`-backed X11 window implementation for compatibility and raw `wgpu` handles.

use super::keymap::map_x11_keysym;
use crate::events::{Modifiers, MouseButton, PlatformEvent};
use crate::surface::PresentError;
use crate::window::{CursorIcon, WindowConfig};
use std::collections::VecDeque;
use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_ulong};
use x11::xlib;

/// Inner xlib-backed window managing legacy XOpenDisplay handle when active.
pub struct XlibWindowInner {
    pub display: *mut xlib::Display,
    pub window: xlib::Window,
    pub gc: xlib::GC,
    pub wm_delete_window: xlib::Atom,
    pub config: WindowConfig,
    pub scale_factor: f32,
    pub is_focused: bool,
    pub cursor: CursorIcon,
    pub redraw_requested: bool,
    pub event_queue: VecDeque<PlatformEvent>,
    pub last_click: Option<(std::time::Instant, f32, f32)>,
}

impl XlibWindowInner {
    pub fn new(config: WindowConfig) -> Result<Self, String> {
        unsafe {
            let display = xlib::XOpenDisplay(std::ptr::null());
            if display.is_null() {
                return Err("Failed to open X11 display via xlib".to_string());
            }

            let screen = xlib::XDefaultScreen(display);
            let root = xlib::XRootWindow(display, screen);
            let black_pixel = xlib::XBlackPixel(display, screen);

            let width = config.width.max(100);
            let height = config.height.max(100);

            let window = xlib::XCreateSimpleWindow(
                display,
                root,
                80,
                80,
                width,
                height,
                0,
                black_pixel,
                black_pixel,
            );

            if window == 0 {
                xlib::XCloseDisplay(display);
                return Err("Failed to create X11 window via xlib".to_string());
            }

            let c_title = CString::new(config.title.as_str())
                .unwrap_or_else(|_| CString::new("Strata Application").unwrap());
            xlib::XStoreName(display, window, c_title.as_ptr());

            let wm_delete_str = CString::new("WM_DELETE_WINDOW").unwrap();
            let wm_delete_window = xlib::XInternAtom(display, wm_delete_str.as_ptr(), 0);
            let mut protocols = [wm_delete_window];
            xlib::XSetWMProtocols(display, window, protocols.as_mut_ptr(), 1);

            let event_mask = xlib::ExposureMask
                | xlib::KeyPressMask
                | xlib::KeyReleaseMask
                | xlib::ButtonPressMask
                | xlib::ButtonReleaseMask
                | xlib::PointerMotionMask
                | xlib::StructureNotifyMask
                | xlib::FocusChangeMask;
            xlib::XSelectInput(display, window, event_mask);

            let gc = xlib::XCreateGC(display, window, 0, std::ptr::null_mut());
            xlib::XMapWindow(display, window);
            xlib::XFlush(display);

            Ok(Self {
                display,
                window,
                gc,
                wm_delete_window,
                config,
                scale_factor: 1.0,
                is_focused: true,
                cursor: CursorIcon::Default,
                redraw_requested: true,
                event_queue: VecDeque::new(),
                last_click: None,
            })
        }
    }

    pub fn present_bgra(
        &mut self,
        buffer: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), PresentError> {
        if self.display.is_null() || self.window == 0 {
            return Err(PresentError::SurfaceLost);
        }

        unsafe {
            let screen = xlib::XDefaultScreen(self.display);
            let visual = xlib::XDefaultVisual(self.display, screen);
            let depth = xlib::XDefaultDepth(self.display, screen);
            let data_ptr = buffer.as_ptr() as *mut c_char;

            let image = xlib::XCreateImage(
                self.display,
                visual,
                depth as u32,
                xlib::ZPixmap,
                0,
                data_ptr,
                width,
                height,
                32,
                (width * 4) as i32,
            );

            if image.is_null() {
                return Err(PresentError::Custom("XCreateImage failed".to_string()));
            }

            xlib::XPutImage(
                self.display,
                self.window,
                self.gc,
                image,
                0,
                0,
                0,
                0,
                width,
                height,
            );

            xlib::XFlush(self.display);
            (*image).data = std::ptr::null_mut();
            xlib::XDestroyImage(image);
        }

        self.redraw_requested = false;
        Ok(())
    }

    pub fn poll_native_events(&mut self) -> Vec<PlatformEvent> {
        let mut events = Vec::new();
        if self.display.is_null() {
            return events;
        }

        unsafe {
            while xlib::XPending(self.display) > 0 {
                let mut xevent: xlib::XEvent = std::mem::zeroed();
                xlib::XNextEvent(self.display, &mut xevent);

                match xevent.get_type() {
                    xlib::Expose => {
                        self.redraw_requested = true;
                    }
                    xlib::ConfigureNotify => {
                        let conf = xevent.configure;
                        let w = conf.width as u32;
                        let h = conf.height as u32;
                        if w != self.config.width || h != self.config.height {
                            self.config.width = w;
                            self.config.height = h;
                            self.redraw_requested = true;
                            events.push(PlatformEvent::WindowResized {
                                width: w,
                                height: h,
                            });
                        }
                    }
                    xlib::ButtonPress => {
                        let bp = xevent.button;
                        let x = bp.x as f32;
                        let y = bp.y as f32;
                        match bp.button {
                            1 => {
                                let now = std::time::Instant::now();
                                if let Some((prev_time, px, py)) = self.last_click {
                                    if now.duration_since(prev_time).as_millis() < 400
                                        && (px - x).abs() < 6.0
                                        && (py - y).abs() < 6.0
                                    {
                                        events.push(PlatformEvent::DoubleClick {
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
                                events.push(PlatformEvent::MouseDown {
                                    button: MouseButton::Left,
                                    x,
                                    y,
                                });
                            }
                            2 => events.push(PlatformEvent::MouseDown {
                                button: MouseButton::Middle,
                                x,
                                y,
                            }),
                            3 => events.push(PlatformEvent::MouseDown {
                                button: MouseButton::Right,
                                x,
                                y,
                            }),
                            4 => events.push(PlatformEvent::Scroll {
                                delta_x: 0.0,
                                delta_y: -64.0,
                                is_momentum: false,
                            }),
                            5 => events.push(PlatformEvent::Scroll {
                                delta_x: 0.0,
                                delta_y: 64.0,
                                is_momentum: false,
                            }),
                            6 => events.push(PlatformEvent::Scroll {
                                delta_x: -64.0,
                                delta_y: 0.0,
                                is_momentum: false,
                            }),
                            7 => events.push(PlatformEvent::Scroll {
                                delta_x: 64.0,
                                delta_y: 0.0,
                                is_momentum: false,
                            }),
                            b => events.push(PlatformEvent::MouseDown {
                                button: MouseButton::Other(b as u16),
                                x,
                                y,
                            }),
                        }
                    }
                    xlib::ButtonRelease => {
                        let bp = xevent.button;
                        let x = bp.x as f32;
                        let y = bp.y as f32;
                        let button = match bp.button {
                            1 => MouseButton::Left,
                            2 => MouseButton::Middle,
                            3 => MouseButton::Right,
                            b => MouseButton::Other(b as u16),
                        };
                        events.push(PlatformEvent::MouseUp { button, x, y });
                    }
                    xlib::MotionNotify => {
                        let mn = xevent.motion;
                        events.push(PlatformEvent::MouseMove {
                            x: mn.x as f32,
                            y: mn.y as f32,
                        });
                    }
                    xlib::KeyPress => {
                        let mut kp = xevent.key;
                        let mut buf = [0u8; 32];
                        let mut keysym: xlib::KeySym = 0;
                        let count = xlib::XLookupString(
                            &mut kp,
                            buf.as_mut_ptr() as *mut c_char,
                            buf.len() as c_int,
                            &mut keysym,
                            std::ptr::null_mut(),
                        );
                        let code = map_x11_keysym(keysym);
                        events.push(PlatformEvent::KeyDown {
                            key: code,
                            modifiers: Modifiers::default(),
                        });
                        if count > 0 {
                            if let Ok(s) = std::str::from_utf8(&buf[..count as usize]) {
                                for ch in s.chars() {
                                    events.push(PlatformEvent::ReceivedCharacter(ch));
                                }
                            }
                        }
                    }
                    xlib::KeyRelease => {
                        let mut kp = xevent.key;
                        let mut buf = [0u8; 32];
                        let mut keysym: xlib::KeySym = 0;
                        let _ = xlib::XLookupString(
                            &mut kp,
                            buf.as_mut_ptr() as *mut c_char,
                            buf.len() as c_int,
                            &mut keysym,
                            std::ptr::null_mut(),
                        );
                        let code = map_x11_keysym(keysym);
                        events.push(PlatformEvent::KeyUp {
                            key: code,
                            modifiers: Modifiers::default(),
                        });
                    }
                    xlib::FocusIn => {
                        self.is_focused = true;
                        events.push(PlatformEvent::WindowFocused(true));
                    }
                    xlib::FocusOut => {
                        self.is_focused = false;
                        events.push(PlatformEvent::WindowFocused(false));
                    }
                    xlib::ClientMessage => {
                        let cm = xevent.client_message;
                        if cm.data.get_long(0) as c_ulong == self.wm_delete_window {
                            events.push(PlatformEvent::WindowCloseRequested);
                        }
                    }
                    _ => {}
                }
            }
        }
        events
    }
}

impl Drop for XlibWindowInner {
    fn drop(&mut self) {
        unsafe {
            if !self.display.is_null() {
                if !self.gc.is_null() {
                    xlib::XFreeGC(self.display, self.gc);
                }
                if self.window != 0 {
                    xlib::XDestroyWindow(self.display, self.window);
                }
                xlib::XCloseDisplay(self.display);
            }
        }
    }
}
