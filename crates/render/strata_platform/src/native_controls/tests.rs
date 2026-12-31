use super::*;
use std::sync::atomic::AtomicUsize;

struct MockNativeController {
    minimized: AtomicUsize,
    maximized: AtomicBool,
    fullscreen: AtomicBool,
    closed: AtomicBool,
    focused: AtomicUsize,
    drags: AtomicUsize,
    dirty: AtomicUsize,
    title: Mutex<String>,
}

impl MockNativeController {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            minimized: AtomicUsize::new(0),
            maximized: AtomicBool::new(false),
            fullscreen: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            focused: AtomicUsize::new(0),
            drags: AtomicUsize::new(0),
            dirty: AtomicUsize::new(0),
            title: Mutex::new(String::new()),
        })
    }
}

impl NativeWindowController for MockNativeController {
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
    fn minimize(&self) {
        self.minimized.fetch_add(1, Ordering::SeqCst);
    }
    fn toggle_maximize(&self) -> bool {
        let prev = self.maximized.fetch_xor(true, Ordering::SeqCst);
        !prev
    }
    fn is_maximized(&self) -> bool {
        self.maximized.load(Ordering::SeqCst)
    }
    fn set_title(&self, title: &str) {
        *self.title.lock().unwrap() = title.to_string();
    }
    fn focus(&self) {
        self.focused.fetch_add(1, Ordering::SeqCst);
    }
    fn begin_window_drag(&self, _x: f32, _y: f32) {
        self.drags.fetch_add(1, Ordering::SeqCst);
    }
    fn toggle_fullscreen(&self) -> bool {
        let prev = self.fullscreen.fetch_xor(true, Ordering::SeqCst);
        !prev
    }
    fn is_fullscreen(&self) -> bool {
        self.fullscreen.load(Ordering::SeqCst)
    }
    fn mark_dirty(&self) {
        self.dirty.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn cross_platform_native_controls_dispatch_to_registered_window() {
    let ctrl = MockNativeController::new();
    let id = register_native_window_controller(ctrl.clone());
    assert_eq!(active_native_window_id(), Some(id));
    assert!(live_native_window_count() >= 1);

    set_window_title(id, "Strata Telemetry");
    assert_eq!(ctrl.title.lock().unwrap().as_str(), "Strata Telemetry");

    minimize_window(id);
    assert_eq!(ctrl.minimized.load(Ordering::SeqCst), 1);

    assert!(toggle_maximize_window(id));
    assert!(is_window_maximized(id));
    assert!(!toggle_maximize_window(id));
    assert!(!is_window_maximized(id));

    assert!(toggle_window_fullscreen(id));
    assert!(is_window_fullscreen(id));

    focus_window(id);
    assert_eq!(ctrl.focused.load(Ordering::SeqCst), 1);

    begin_window_drag_by_id(id, 40.0, 12.0);
    assert_eq!(ctrl.drags.load(Ordering::SeqCst), 1);

    notify_all_windows_dirty();
    assert!(ctrl.dirty.load(Ordering::SeqCst) >= 1);
    assert!(take_native_window_dirty(id));

    close_window(id);
    assert!(ctrl.closed.load(Ordering::SeqCst));
    assert!(is_native_window_close_requested(id));

    unregister_native_window(id);
}

#[test]
fn native_modifiers_roundtrip() {
    let m = Modifiers {
        shift: true,
        ctrl: true,
        alt: false,
        meta: true,
    };
    set_native_modifiers(m);
    assert_eq!(cached_native_modifiers(), m);
    set_native_modifiers(Modifiers::default());
    assert_eq!(cached_native_modifiers(), Modifiers::default());
}
