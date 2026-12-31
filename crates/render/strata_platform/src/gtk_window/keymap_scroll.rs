fn map_key_name_to_keycode(key_name: &str) -> crate::events::KeyCode {
    match key_name {
        "a" | "A" => crate::events::KeyCode::KeyA,
        "b" | "B" => crate::events::KeyCode::KeyB,
        "c" | "C" => crate::events::KeyCode::KeyC,
        "d" | "D" => crate::events::KeyCode::KeyD,
        "e" | "E" => crate::events::KeyCode::KeyE,
        "f" | "F" => crate::events::KeyCode::KeyF,
        "g" | "G" => crate::events::KeyCode::KeyG,
        "h" | "H" => crate::events::KeyCode::KeyH,
        "i" | "I" => crate::events::KeyCode::KeyI,
        "j" | "J" => crate::events::KeyCode::KeyJ,
        "k" | "K" => crate::events::KeyCode::KeyK,
        "l" | "L" => crate::events::KeyCode::KeyL,
        "m" | "M" => crate::events::KeyCode::KeyM,
        "n" | "N" => crate::events::KeyCode::KeyN,
        "o" | "O" => crate::events::KeyCode::KeyO,
        "p" | "P" => crate::events::KeyCode::KeyP,
        "q" | "Q" => crate::events::KeyCode::KeyQ,
        "r" | "R" => crate::events::KeyCode::KeyR,
        "s" | "S" => crate::events::KeyCode::KeyS,
        "t" | "T" => crate::events::KeyCode::KeyT,
        "u" | "U" => crate::events::KeyCode::KeyU,
        "v" | "V" => crate::events::KeyCode::KeyV,
        "w" | "W" => crate::events::KeyCode::KeyW,
        "x" | "X" => crate::events::KeyCode::KeyX,
        "y" | "Y" => crate::events::KeyCode::KeyY,
        "z" | "Z" => crate::events::KeyCode::KeyZ,
        "0" => crate::events::KeyCode::Digit0,
        "1" => crate::events::KeyCode::Digit1,
        "2" => crate::events::KeyCode::Digit2,
        "3" => crate::events::KeyCode::Digit3,
        "4" => crate::events::KeyCode::Digit4,
        "5" => crate::events::KeyCode::Digit5,
        "6" => crate::events::KeyCode::Digit6,
        "7" => crate::events::KeyCode::Digit7,
        "8" => crate::events::KeyCode::Digit8,
        "9" => crate::events::KeyCode::Digit9,
        "BackSpace" => crate::events::KeyCode::Backspace,
        "Return" => crate::events::KeyCode::Enter,
        "Tab" => crate::events::KeyCode::Tab,
        "Escape" => crate::events::KeyCode::Escape,
        "Delete" => crate::events::KeyCode::Delete,
        "Left" => crate::events::KeyCode::ArrowLeft,
        "Right" => crate::events::KeyCode::ArrowRight,
        "Up" => crate::events::KeyCode::ArrowUp,
        "Down" => crate::events::KeyCode::ArrowDown,
        "Home" => crate::events::KeyCode::Home,
        "End" => crate::events::KeyCode::End,
        "Page_Up" => crate::events::KeyCode::PageUp,
        "Page_Down" => crate::events::KeyCode::PageDown,
        "F1" => crate::events::KeyCode::F1,
        "F2" => crate::events::KeyCode::F2,
        "F3" => crate::events::KeyCode::F3,
        "F4" => crate::events::KeyCode::F4,
        "F5" => crate::events::KeyCode::F5,
        "F6" => crate::events::KeyCode::F6,
        "F7" => crate::events::KeyCode::F7,
        "F8" => crate::events::KeyCode::F8,
        "F9" => crate::events::KeyCode::F9,
        "F10" => crate::events::KeyCode::F10,
        "F11" => crate::events::KeyCode::F11,
        "F12" => crate::events::KeyCode::F12,
        "space" => crate::events::KeyCode::Space,
        "slash" | "question" | "KP_Divide" => crate::events::KeyCode::Slash,
        "comma" | "less" => crate::events::KeyCode::Comma,
        "period" | "greater" | "KP_Decimal" => crate::events::KeyCode::Period,
        "minus" | "underscore" | "KP_Subtract" => crate::events::KeyCode::Minus,
        "equal" | "plus" | "KP_Equal" | "KP_Add" => crate::events::KeyCode::Equals,
        "bracketleft" | "braceleft" => crate::events::KeyCode::BracketLeft,
        "bracketright" | "braceright" => crate::events::KeyCode::BracketRight,
        "semicolon" | "colon" => crate::events::KeyCode::Semicolon,
        "apostrophe" | "quotedbl" => crate::events::KeyCode::Quote,
        "backslash" | "bar" => crate::events::KeyCode::Backslash,
        "grave" | "asciitilde" => crate::events::KeyCode::Backquote,
        _ => crate::events::KeyCode::Unknown,
    }
}

/// Fallback mapping from Linux X11/Wayland evdev+8 hardware keycodes so shifted symbols
/// (e.g. `Shift+1` -> `"exclam"`) and non-Latin layouts still resolve physical keys.
fn map_evdev_hardware_keycode(hw_code: u16) -> crate::events::KeyCode {
    match hw_code {
        9 => crate::events::KeyCode::Escape,
        10 => crate::events::KeyCode::Digit1,
        11 => crate::events::KeyCode::Digit2,
        12 => crate::events::KeyCode::Digit3,
        13 => crate::events::KeyCode::Digit4,
        14 => crate::events::KeyCode::Digit5,
        15 => crate::events::KeyCode::Digit6,
        16 => crate::events::KeyCode::Digit7,
        17 => crate::events::KeyCode::Digit8,
        18 => crate::events::KeyCode::Digit9,
        19 => crate::events::KeyCode::Digit0,
        20 => crate::events::KeyCode::Minus,
        21 => crate::events::KeyCode::Equals,
        22 => crate::events::KeyCode::Backspace,
        23 => crate::events::KeyCode::Tab,
        24 => crate::events::KeyCode::KeyQ,
        25 => crate::events::KeyCode::KeyW,
        26 => crate::events::KeyCode::KeyE,
        27 => crate::events::KeyCode::KeyR,
        28 => crate::events::KeyCode::KeyT,
        29 => crate::events::KeyCode::KeyY,
        30 => crate::events::KeyCode::KeyU,
        31 => crate::events::KeyCode::KeyI,
        32 => crate::events::KeyCode::KeyO,
        33 => crate::events::KeyCode::KeyP,
        34 => crate::events::KeyCode::BracketLeft,
        35 => crate::events::KeyCode::BracketRight,
        36 => crate::events::KeyCode::Enter,
        38 => crate::events::KeyCode::KeyA,
        39 => crate::events::KeyCode::KeyS,
        40 => crate::events::KeyCode::KeyD,
        41 => crate::events::KeyCode::KeyF,
        42 => crate::events::KeyCode::KeyG,
        43 => crate::events::KeyCode::KeyH,
        44 => crate::events::KeyCode::KeyJ,
        45 => crate::events::KeyCode::KeyK,
        46 => crate::events::KeyCode::KeyL,
        47 => crate::events::KeyCode::Semicolon,
        48 => crate::events::KeyCode::Quote,
        49 => crate::events::KeyCode::Backquote,
        51 => crate::events::KeyCode::Backslash,
        52 => crate::events::KeyCode::KeyZ,
        53 => crate::events::KeyCode::KeyX,
        54 => crate::events::KeyCode::KeyC,
        55 => crate::events::KeyCode::KeyV,
        56 => crate::events::KeyCode::KeyB,
        57 => crate::events::KeyCode::KeyN,
        58 => crate::events::KeyCode::KeyM,
        59 => crate::events::KeyCode::Comma,
        60 => crate::events::KeyCode::Period,
        61 => crate::events::KeyCode::Slash,
        65 => crate::events::KeyCode::Space,
        67 => crate::events::KeyCode::F1,
        68 => crate::events::KeyCode::F2,
        69 => crate::events::KeyCode::F3,
        70 => crate::events::KeyCode::F4,
        71 => crate::events::KeyCode::F5,
        72 => crate::events::KeyCode::F6,
        73 => crate::events::KeyCode::F7,
        74 => crate::events::KeyCode::F8,
        75 => crate::events::KeyCode::F9,
        76 => crate::events::KeyCode::F10,
        95 => crate::events::KeyCode::F11,
        96 => crate::events::KeyCode::F12,
        110 => crate::events::KeyCode::Home,
        111 => crate::events::KeyCode::ArrowUp,
        112 => crate::events::KeyCode::PageUp,
        113 => crate::events::KeyCode::ArrowLeft,
        114 => crate::events::KeyCode::ArrowRight,
        115 => crate::events::KeyCode::End,
        116 => crate::events::KeyCode::ArrowDown,
        117 => crate::events::KeyCode::PageDown,
        119 => crate::events::KeyCode::Delete,
        _ => crate::events::KeyCode::Unknown,
    }
}

#[inline]
pub(super) fn resolve_gtk_keycode(key_name: &str, hardware_keycode: u16) -> crate::events::KeyCode {
    let by_name = map_key_name_to_keycode(key_name);
    if by_name != crate::events::KeyCode::Unknown {
        by_name
    } else {
        map_evdev_hardware_keycode(hardware_keycode)
    }
}

pub(super) const GTK_DISCRETE_WHEEL_STEP_PX: f32 = 64.0;
pub(super) const GTK_TOUCHPAD_SCROLL_SCALE_PX: f32 = 40.0;

/// Calibrates GTK scroll deltas and classifies whether the event comes from a continuous or
/// high-resolution source (`Touchpad`/`Touchscreen`/`Trackpoint` or fractional `REL_WHEEL_HI_RES`
/// mouse wheel deltas) versus a discrete notched mouse wheel (`±1.0` detents).
///
/// Returns `(dx_px, dy_px, is_continuous, is_fractional_hires_mouse)`.
#[inline]
pub(super) fn classify_gtk_scroll_event(
    smooth_deltas: Option<(f64, f64)>,
    direction: gtk::gdk::ScrollDirection,
    is_stop: bool,
    is_continuous_device: bool,
    recent_hires_mouse: bool,
) -> Option<(f32, f32, bool, bool)> {
    if is_stop {
        return None;
    }
    let mut is_fractional_hires_mouse = false;
    let (dx, dy) = if let Some((smooth_dx, smooth_dy)) = smooth_deltas {
        if !smooth_dx.is_finite() || !smooth_dy.is_finite() {
            return None;
        }
        if !is_continuous_device {
            let frac_x = smooth_dx.abs() > 1e-4 && (smooth_dx - smooth_dx.round()).abs() > 0.02;
            let frac_y = smooth_dy.abs() > 1e-4 && (smooth_dy - smooth_dy.round()).abs() > 0.02;
            is_fractional_hires_mouse = frac_x || frac_y;
        }
        let scale = if is_continuous_device {
            GTK_TOUCHPAD_SCROLL_SCALE_PX
        } else {
            GTK_DISCRETE_WHEEL_STEP_PX
        };
        (smooth_dx as f32 * scale, smooth_dy as f32 * scale)
    } else {
        match direction {
            gtk::gdk::ScrollDirection::Up => (0.0, -GTK_DISCRETE_WHEEL_STEP_PX),
            gtk::gdk::ScrollDirection::Down => (0.0, GTK_DISCRETE_WHEEL_STEP_PX),
            gtk::gdk::ScrollDirection::Left => (-GTK_DISCRETE_WHEEL_STEP_PX, 0.0),
            gtk::gdk::ScrollDirection::Right => (GTK_DISCRETE_WHEEL_STEP_PX, 0.0),
            _ => return None,
        }
    };
    if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
        return None;
    }
    let is_continuous = is_continuous_device
        || is_fractional_hires_mouse
        || (recent_hires_mouse && smooth_deltas.is_some());
    Some((dx, dy, is_continuous, is_fractional_hires_mouse))
}

#[cfg(test)]
#[inline]
pub(super) fn compute_gtk_scroll_deltas(
    smooth_deltas: Option<(f64, f64)>,
    direction: gtk::gdk::ScrollDirection,
    is_stop: bool,
    is_continuous_device: bool,
) -> Option<(f32, f32)> {
    classify_gtk_scroll_event(
        smooth_deltas,
        direction,
        is_stop,
        is_continuous_device,
        false,
    )
    .map(|(dx, dy, _, _)| (dx, dy))
}

/// Deduplicates colliding X11/XInput2 smooth and discrete scroll events emitted with the same
/// non-zero GDK timestamp for a single wheel notch.
#[inline]
pub(super) fn should_dedup_discrete_scroll_event(
    last_smooth_time: &mut Option<u32>,
    is_smooth: bool,
    timestamp: u32,
) -> bool {
    if is_smooth {
        if timestamp != 0 {
            *last_smooth_time = Some(timestamp);
        }
        false
    } else {
        timestamp != 0 && *last_smooth_time == Some(timestamp)
    }
}
