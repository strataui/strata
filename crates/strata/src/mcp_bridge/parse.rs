use serde_json::Value;
use strata_platform::{KeyCode, Modifiers, MouseButton};

pub(super) fn parse_mouse_button(s: &str) -> MouseButton {
    match s.to_ascii_lowercase().as_str() {
        "middle" | "wheel" => MouseButton::Middle,
        "right" => MouseButton::Right,
        _ => MouseButton::Left,
    }
}

pub(super) fn parse_key_code(s: &str) -> KeyCode {
    match s.trim().to_ascii_lowercase().as_str() {
        "enter" | "return" => KeyCode::Enter,
        "escape" | "esc" => KeyCode::Escape,
        "backspace" => KeyCode::Backspace,
        "delete" | "del" => KeyCode::Delete,
        "tab" => KeyCode::Tab,
        "space" | " " => KeyCode::Space,
        "arrowleft" | "left" => KeyCode::ArrowLeft,
        "arrowright" | "right" => KeyCode::ArrowRight,
        "arrowup" | "up" => KeyCode::ArrowUp,
        "arrowdown" | "down" => KeyCode::ArrowDown,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "a" | "keya" => KeyCode::KeyA,
        "b" | "keyb" => KeyCode::KeyB,
        "c" | "keyc" => KeyCode::KeyC,
        "d" | "keyd" => KeyCode::KeyD,
        "e" | "keye" => KeyCode::KeyE,
        "f" | "keyf" => KeyCode::KeyF,
        "g" | "keyg" => KeyCode::KeyG,
        "h" | "keyh" => KeyCode::KeyH,
        "i" | "keyi" => KeyCode::KeyI,
        "j" | "keyj" => KeyCode::KeyJ,
        "k" | "keyk" => KeyCode::KeyK,
        "l" | "keyl" => KeyCode::KeyL,
        "m" | "keym" => KeyCode::KeyM,
        "n" | "keyn" => KeyCode::KeyN,
        "o" | "keyo" => KeyCode::KeyO,
        "p" | "keyp" => KeyCode::KeyP,
        "q" | "keyq" => KeyCode::KeyQ,
        "r" | "keyr" => KeyCode::KeyR,
        "s" | "keys" => KeyCode::KeyS,
        "t" | "keyt" => KeyCode::KeyT,
        "u" | "keyu" => KeyCode::KeyU,
        "v" | "keyv" => KeyCode::KeyV,
        "w" | "keyw" => KeyCode::KeyW,
        "x" | "keyx" => KeyCode::KeyX,
        "y" | "keyy" => KeyCode::KeyY,
        "z" | "keyz" => KeyCode::KeyZ,
        "0" | "digit0" => KeyCode::Digit0,
        "1" | "digit1" => KeyCode::Digit1,
        "2" | "digit2" => KeyCode::Digit2,
        "3" | "digit3" => KeyCode::Digit3,
        "4" | "digit4" => KeyCode::Digit4,
        "5" | "digit5" => KeyCode::Digit5,
        "6" | "digit6" => KeyCode::Digit6,
        "7" | "digit7" => KeyCode::Digit7,
        "8" | "digit8" => KeyCode::Digit8,
        "9" | "digit9" => KeyCode::Digit9,
        "f1" => KeyCode::F1,
        "f2" => KeyCode::F2,
        "f3" => KeyCode::F3,
        "f4" => KeyCode::F4,
        "f5" => KeyCode::F5,
        "f6" => KeyCode::F6,
        "f7" => KeyCode::F7,
        "f8" => KeyCode::F8,
        "f9" => KeyCode::F9,
        "f10" => KeyCode::F10,
        "f11" => KeyCode::F11,
        "f12" => KeyCode::F12,
        "/" | "slash" => KeyCode::Slash,
        "," | "comma" => KeyCode::Comma,
        "." | "period" => KeyCode::Period,
        "-" | "minus" => KeyCode::Minus,
        "=" | "+" | "equal" | "equals" | "plus" => KeyCode::Equals,
        "[" | "bracketleft" => KeyCode::BracketLeft,
        "]" | "bracketright" => KeyCode::BracketRight,
        ";" | "semicolon" => KeyCode::Semicolon,
        "'" | "\"" | "quote" | "apostrophe" => KeyCode::Quote,
        "\\" | "|" | "backslash" => KeyCode::Backslash,
        "`" | "backquote" | "grave" => KeyCode::Backquote,
        _ => KeyCode::Space,
    }
}

fn apply_modifier_token(mods: &mut Modifiers, token: &str) -> bool {
    match token.trim().to_ascii_lowercase().as_str() {
        "ctrl" | "control" => {
            mods.ctrl = true;
            true
        }
        "shift" => {
            mods.shift = true;
            true
        }
        "alt" | "option" => {
            mods.alt = true;
            true
        }
        "meta" | "cmd" | "command" | "super" | "win" => {
            mods.meta = true;
            true
        }
        _ => false,
    }
}

fn merge_modifiers_from_object(mods: &mut Modifiers, v: &Value) {
    let flag = |keys: &[&str]| keys.iter().any(|k| v.get(*k).and_then(|b| b.as_bool()).unwrap_or(false));
    mods.shift |= flag(&["shift"]);
    mods.ctrl |= flag(&["ctrl", "control"]);
    mods.alt |= flag(&["alt", "option"]);
    mods.meta |= flag(&["meta", "cmd", "command", "super", "win"]);
}

pub(super) fn parse_modifiers(val: Option<&Value>) -> Modifiers {
    let mut mods = Modifiers::default();
    if let Some(v) = val {
        if let Some(arr) = v.as_array() {
            for item in arr {
                if let Some(s) = item.as_str() {
                    for part in s.split('+') {
                        apply_modifier_token(&mut mods, part);
                    }
                }
            }
        } else if let Some(s) = v.as_str() {
            for part in s.split('+') {
                apply_modifier_token(&mut mods, part);
            }
        } else if v.is_object() {
            merge_modifiers_from_object(&mut mods, v);
        }
    }
    mods
}

pub(super) fn parse_key_and_modifiers(obj: &Value) -> (KeyCode, Modifiers) {
    let raw_key = obj.get("key").and_then(|k| k.as_str()).unwrap_or("");
    let mut mods = Modifiers::default();
    let key_part = if raw_key.contains('+') && raw_key.trim() != "+" {
        let mut last_non_mod = "";
        for part in raw_key.split('+') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !apply_modifier_token(&mut mods, trimmed) {
                last_non_mod = trimmed;
            }
        }
        last_non_mod
    } else {
        raw_key
    };
    let extra = parse_modifiers(obj.get("modifiers"));
    mods.shift |= extra.shift;
    mods.ctrl |= extra.ctrl;
    mods.alt |= extra.alt;
    mods.meta |= extra.meta;
    if obj.is_object() {
        merge_modifiers_from_object(&mut mods, obj);
    }
    (parse_key_code(key_part), mods)
}

pub(super) fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };

        let n = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);

        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
