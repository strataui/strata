//! Keyboard event translation, global shortcuts, focus-path dispatch, and input editing.

use super::super::*;

impl AppRuntime {
    /// Finds the deepest focusable element path at `(px, py)`.
    pub(crate) fn find_focus_path_at(&self, px: f32, py: f32) -> Option<Vec<usize>> {
        let hit_path = Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py)?;
        let mut cur = &self.root_blueprint;
        let is_focusable = |bp: &NodeBlueprint| -> bool {
            if let NodeBlueprint::Element {
                tag, attributes, ..
            } = bp
            {
                let tag_lower = Self::tag_as_str(tag).to_ascii_lowercase();
                if matches!(
                    tag_lower.as_str(),
                    "button" | "input" | "textarea" | "select" | "a"
                ) {
                    return true;
                }
                for attr in attributes {
                    match attr {
                        strata_dom::Attribute::EventListener { event, .. }
                            if *event == strata_dom::EventType::KeyDown
                                || *event == strata_dom::EventType::KeyUp =>
                        {
                            return true;
                        }
                        strata_dom::Attribute::Property { key, .. }
                            if key == "tabindex" || key == "role" =>
                        {
                            return true;
                        }
                        _ => {}
                    }
                }
            }
            false
        };
        let mut best: Option<Vec<usize>> = if is_focusable(cur) {
            Some(Vec::new())
        } else {
            None
        };
        let mut prefix = Vec::with_capacity(hit_path.len());
        for &idx in &hit_path {
            let mut flat = Vec::new();
            match cur {
                NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                }
                _ => break,
            }
            if idx >= flat.len() {
                break;
            }
            cur = flat[idx];
            prefix.push(idx);
            if is_focusable(cur) {
                best = Some(prefix.clone());
            }
        }
        best
    }

    fn keycode_to_dom_key(key: strata_platform::KeyCode, shift: bool) -> String {
        use strata_platform::KeyCode;
        match key {
            KeyCode::ArrowDown => "ArrowDown".to_string(),
            KeyCode::ArrowUp => "ArrowUp".to_string(),
            KeyCode::ArrowLeft => "ArrowLeft".to_string(),
            KeyCode::ArrowRight => "ArrowRight".to_string(),
            KeyCode::Home => "Home".to_string(),
            KeyCode::End => "End".to_string(),
            KeyCode::PageUp => "PageUp".to_string(),
            KeyCode::PageDown => "PageDown".to_string(),
            KeyCode::Enter => "Enter".to_string(),
            KeyCode::Escape => "Escape".to_string(),
            KeyCode::Tab => "Tab".to_string(),
            KeyCode::Space => " ".to_string(),
            KeyCode::Backspace => "Backspace".to_string(),
            KeyCode::Delete => "Delete".to_string(),
            KeyCode::Digit0 => if shift { ")" } else { "0" }.to_string(),
            KeyCode::Digit1 => if shift { "!" } else { "1" }.to_string(),
            KeyCode::Digit2 => if shift { "@" } else { "2" }.to_string(),
            KeyCode::Digit3 => if shift { "#" } else { "3" }.to_string(),
            KeyCode::Digit4 => if shift { "$" } else { "4" }.to_string(),
            KeyCode::Digit5 => if shift { "%" } else { "5" }.to_string(),
            KeyCode::Digit6 => if shift { "^" } else { "6" }.to_string(),
            KeyCode::Digit7 => if shift { "&" } else { "7" }.to_string(),
            KeyCode::Digit8 => if shift { "*" } else { "8" }.to_string(),
            KeyCode::Digit9 => if shift { "(" } else { "9" }.to_string(),
            KeyCode::Slash => if shift { "?" } else { "/" }.to_string(),
            KeyCode::Comma => if shift { "<" } else { "," }.to_string(),
            KeyCode::Period => if shift { ">" } else { "." }.to_string(),
            KeyCode::Minus => if shift { "_" } else { "-" }.to_string(),
            KeyCode::Equals => if shift { "+" } else { "=" }.to_string(),
            KeyCode::BracketLeft => if shift { "{" } else { "[" }.to_string(),
            KeyCode::BracketRight => if shift { "}" } else { "]" }.to_string(),
            KeyCode::Semicolon => if shift { ":" } else { ";" }.to_string(),
            KeyCode::Quote => if shift { "\"" } else { "'" }.to_string(),
            KeyCode::Backslash => if shift { "|" } else { "\\" }.to_string(),
            KeyCode::Backquote => if shift { "~" } else { "`" }.to_string(),
            other => {
                let dbg = format!("{:?}", other);
                if let Some(letter) = dbg.strip_prefix("Key") {
                    if shift {
                        letter.to_string()
                    } else {
                        letter.to_ascii_lowercase()
                    }
                } else {
                    dbg
                }
            }
        }
    }

    fn dispatch_global_shortcut_for_key(
        key: strata_platform::KeyCode,
        modifiers: strata_platform::Modifiers,
    ) -> bool {
        let dom_key = Self::keycode_to_dom_key(key, false);
        strata_dom::hooks::dispatch_global_keydown(
            &dom_key,
            modifiers.ctrl,
            modifiers.shift,
            modifiers.alt,
            modifiers.meta,
        )
    }

    /// Dispatches a bubbling DOM event along the active focus path (or the focused `<input>`'s
    /// path when `current_focus_path` is unset), returning `(handled, default_prevented, propagation_stopped)`.
    fn dispatch_dom_event_along_focus_path(&self, ev: strata_dom::Event) -> (bool, bool, bool) {
        let fallback_path;
        let path: &[usize] = if let Some(ref p) = self.current_focus_path {
            p.as_slice()
        } else if let Some(ref active) = self.active_focus {
            if let Some(p) = active
                .entity_id
                .and_then(|eid| self.layout_root.find_path_by_entity_id(eid))
            {
                fallback_path = p;
                &fallback_path
            } else {
                return (false, false, false);
            }
        } else {
            return (false, false, false);
        };

        let chain = Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, path);
        let event_type = ev.event_type;
        let mut handled = false;
        let mut default_prevented = false;
        for (bp, _) in chain.into_iter().rev() {
            if let NodeBlueprint::Element { attributes, .. } = bp {
                for attr in attributes {
                    if let strata_dom::Attribute::EventListener { event, handler } = attr {
                        if *event == event_type {
                            let call_ev = ev.clone();
                            let prevented_cell = call_ev.default_prevented.clone();
                            let stopped_cell = call_ev.propagation_stopped.clone();
                            handler(call_ev);
                            handled = true;
                            if prevented_cell.get() {
                                default_prevented = true;
                            }
                            if stopped_cell.get() {
                                return (true, default_prevented, true);
                            }
                        }
                    }
                }
            }
        }
        (handled, default_prevented, false)
    }

    /// Resolves the W3C `KeyboardEvent.key` string for a platform key event, preferring the
    /// OS keyboard-layout Unicode character when inside a printable non-chord physical key press
    /// (so non-US layouts where `Shift+,` produces `;` emit `";"` instead of `":"`).
    fn resolve_dom_key_for_event(
        key: strata_platform::KeyCode,
        modifiers: strata_platform::Modifiers,
    ) -> String {
        if !modifiers.ctrl && !modifiers.alt && !modifiers.meta {
            if let Some(ch) = strata_platform::current_physical_key_char() {
                return ch.to_string();
            }
        }
        Self::keycode_to_dom_key(key, modifiers.shift)
    }

    fn dispatch_dom_key_event(
        &self,
        event_type: strata_dom::EventType,
        key: strata_platform::KeyCode,
        modifiers: strata_platform::Modifiers,
    ) -> (bool, bool, bool) {
        let dom_key = Self::resolve_dom_key_for_event(key, modifiers);
        let mut ev = strata_dom::Event::new(event_type);
        ev.key = dom_key;
        ev.ctrl_key = modifiers.ctrl;
        ev.shift_key = modifiers.shift;
        ev.alt_key = modifiers.alt;
        ev.meta_key = modifiers.meta;
        self.dispatch_dom_event_along_focus_path(ev)
    }

    /// Case-insensitive Unicode scalar comparison used by the key/text echo de-duplication guard.
    pub(crate) fn chars_eq_ignore_case(a: char, b: char) -> bool {
        a == b || a.to_lowercase().eq(b.to_lowercase())
    }

    /// Dispatches keyboard events to the active focused input element, returning a fine-grained KeyDispatchResult.
    pub fn dispatch_key_event(&mut self, event: &PlatformEvent) -> KeyDispatchResult {
        if self.active_focus.is_none() {
            return self.dispatch_unfocused_key_event(event);
        }

        match event {
            PlatformEvent::ImeCommit(text) => {
                if !text.is_empty() {
                    self.reset_caret_blink();
                    let active = self.active_focus.as_mut().unwrap();
                    active.state.insert_text(text);
                    let val = active.state.text.get();
                    if let Some(ref on_input) = active.on_input {
                        on_input(strata_dom::Event::with_value(
                            strata_dom::EventType::Input,
                            val,
                        ));
                    }
                    self.sync_active_input_layout_and_scroll_caret();
                    KeyDispatchResult::NeedsRebuild
                } else {
                    KeyDispatchResult::Ignored
                }
            }
            PlatformEvent::ImePreedit { .. } => KeyDispatchResult::RedrawOnly,
            PlatformEvent::ReceivedCharacter(ch) => {
                if !ch.is_control() {
                    self.reset_caret_blink();
                    let active = self.active_focus.as_mut().unwrap();
                    active.state.insert_text(&ch.to_string());
                    let val = active.state.text.get();
                    if let Some(ref on_input) = active.on_input {
                        on_input(strata_dom::Event::with_value(
                            strata_dom::EventType::Input,
                            val,
                        ));
                    }
                    self.sync_active_input_layout_and_scroll_caret();
                    KeyDispatchResult::NeedsRebuild
                } else {
                    KeyDispatchResult::Ignored
                }
            }
            PlatformEvent::KeyUp { key, modifiers } => {
                if self
                    .dispatch_dom_key_event(strata_dom::EventType::KeyUp, *key, *modifiers)
                    .0
                {
                    KeyDispatchResult::NeedsRebuild
                } else {
                    KeyDispatchResult::Ignored
                }
            }
            PlatformEvent::KeyDown { key, modifiers } => {
                self.dispatch_focused_keydown_event(*key, *modifiers)
            }
            _ => KeyDispatchResult::Ignored,
        }
    }

    fn dispatch_unfocused_key_event(&mut self, event: &PlatformEvent) -> KeyDispatchResult {
        match event {
            PlatformEvent::KeyDown { key, modifiers } => {
                self.last_dom_keydown_consumed_char = None;
                let (dom_handled, dom_default_prevented, dom_stopped) =
                    self.dispatch_dom_key_event(strata_dom::EventType::KeyDown, *key, *modifiers);
                if (dom_handled || dom_default_prevented || dom_stopped)
                    && !modifiers.ctrl
                    && !modifiers.alt
                    && !modifiers.meta
                {
                    let dom_key = Self::resolve_dom_key_for_event(*key, *modifiers);
                    let mut chars = dom_key.chars();
                    if let (Some(ch), None) = (chars.next(), chars.next()) {
                        if !ch.is_control() {
                            self.last_dom_keydown_consumed_char =
                                Some((ch, strata_platform::current_physical_key_event_id()));
                        }
                    }
                }
                if dom_default_prevented || dom_stopped {
                    return KeyDispatchResult::NeedsRebuild;
                }
                if matches!(key, strata_platform::KeyCode::Escape)
                    && !modifiers.ctrl
                    && !modifiers.alt
                    && !modifiers.meta
                    && self.dismiss_topmost_portal_on_escape()
                {
                    return KeyDispatchResult::NeedsRebuild;
                }
                if Self::dispatch_global_shortcut_for_key(*key, *modifiers) || dom_handled {
                    return KeyDispatchResult::NeedsRebuild;
                }
                let (px, py) = self.last_mouse_pos;
                let scrolled = match key {
                    strata_platform::KeyCode::ArrowDown => {
                        self.dispatch_scroll(px, py, 0.0, 40.0)
                    }
                    strata_platform::KeyCode::ArrowUp => {
                        self.dispatch_scroll(px, py, 0.0, -40.0)
                    }
                    strata_platform::KeyCode::PageDown => {
                        self.dispatch_scroll(px, py, 0.0, 400.0)
                    }
                    strata_platform::KeyCode::PageUp => {
                        self.dispatch_scroll(px, py, 0.0, -400.0)
                    }
                    strata_platform::KeyCode::Home => self.scroll_to_top(px, py),
                    strata_platform::KeyCode::End => self.scroll_to_bottom(px, py),
                    _ => false,
                };
                if scrolled {
                    return KeyDispatchResult::RedrawOnly;
                }
            }
            PlatformEvent::KeyUp { key, modifiers } => {
                self.last_dom_keydown_consumed_char = None;
                if self
                    .dispatch_dom_key_event(strata_dom::EventType::KeyUp, *key, *modifiers)
                    .0
                {
                    return KeyDispatchResult::NeedsRebuild;
                }
            }
            PlatformEvent::ReceivedCharacter(ch) => {
                if !ch.is_control() && self.current_focus_path.is_some() {
                    if let Some((prev, prev_phys)) = self.last_dom_keydown_consumed_char.take() {
                        let cur_phys = strata_platform::current_physical_key_event_id();
                        let same_physical = if cur_phys != 0 {
                            prev_phys == cur_phys
                        } else {
                            prev_phys == 0
                        };
                        if same_physical && Self::chars_eq_ignore_case(prev, *ch) {
                            return KeyDispatchResult::Ignored;
                        }
                    }
                    let text = ch.to_string();
                    let mut key_ev = strata_dom::Event::new(strata_dom::EventType::KeyDown);
                    key_ev.key = text.clone();
                    key_ev.data = Some(text.clone());
                    key_ev.input_type = "insertText".to_string();
                    let (key_handled, _, _) = self.dispatch_dom_event_along_focus_path(key_ev);
                    if key_handled {
                        return KeyDispatchResult::NeedsRebuild;
                    }
                    let mut input_ev =
                        strata_dom::Event::with_value(strata_dom::EventType::Input, text.clone());
                    input_ev.data = Some(text);
                    input_ev.input_type = "insertText".to_string();
                    if self.dispatch_dom_event_along_focus_path(input_ev).0 {
                        return KeyDispatchResult::NeedsRebuild;
                    }
                }
            }
            PlatformEvent::ImeCommit(text) => {
                // A single-character commit that follows a consumed physical `KeyDown`
                // within the same physical key event is the input method echoing the same keystroke.
                let consumed = self.last_dom_keydown_consumed_char.take();
                if let Some((prev, prev_phys)) = consumed {
                    let cur_phys = strata_platform::current_physical_key_event_id();
                    let same_physical = if cur_phys != 0 {
                        prev_phys == cur_phys
                    } else {
                        prev_phys == 0
                    };
                    let mut chars = text.chars();
                    if let (Some(ch), None) = (chars.next(), chars.next()) {
                        if same_physical && Self::chars_eq_ignore_case(prev, ch) {
                            return KeyDispatchResult::Ignored;
                        }
                    }
                }
                if !text.is_empty() && self.current_focus_path.is_some() {
                    let mut input_ev =
                        strata_dom::Event::with_value(strata_dom::EventType::Input, text.clone());
                    input_ev.data = Some(text.clone());
                    input_ev.input_type = "insertCompositionText".to_string();
                    if self.dispatch_dom_event_along_focus_path(input_ev).0 {
                        return KeyDispatchResult::NeedsRebuild;
                    }
                    let mut any_handled = false;
                    for ch in text.chars() {
                        if ch.is_control() {
                            continue;
                        }
                        let s = ch.to_string();
                        let mut key_ev = strata_dom::Event::new(strata_dom::EventType::KeyDown);
                        key_ev.key = s.clone();
                        key_ev.data = Some(s);
                        key_ev.input_type = "insertCompositionText".to_string();
                        if self.dispatch_dom_event_along_focus_path(key_ev).0 {
                            any_handled = true;
                        }
                    }
                    if any_handled {
                        return KeyDispatchResult::NeedsRebuild;
                    }
                }
            }
            _ => {}
        }
        KeyDispatchResult::Ignored
    }

    fn dispatch_focused_edit_shortcut(
        &mut self,
        key: strata_platform::KeyCode,
        modifiers: strata_platform::Modifiers,
        dom_handled: bool,
    ) -> Option<KeyDispatchResult> {
        let cmd = match key {
            strata_platform::KeyCode::KeyA => Some(EditCommand::SelectAll),
            strata_platform::KeyCode::KeyC => Some(EditCommand::Copy),
            strata_platform::KeyCode::KeyX => Some(EditCommand::Cut),
            strata_platform::KeyCode::KeyV => Some(EditCommand::Paste),
            strata_platform::KeyCode::KeyZ if modifiers.shift => Some(EditCommand::Redo),
            strata_platform::KeyCode::KeyZ => Some(EditCommand::Undo),
            strata_platform::KeyCode::KeyY => Some(EditCommand::Redo),
            _ => None,
        }?;
        let res = self.apply_edit_command(cmd);
        if matches!(cmd, EditCommand::Copy | EditCommand::SelectAll) {
            self.sync_active_input_layout();
        } else {
            self.sync_active_input_layout_and_scroll_caret();
        }
        if res {
            Some(match cmd {
                EditCommand::SelectAll | EditCommand::Copy => {
                    self.mark_paint_dirty();
                    KeyDispatchResult::RedrawOnly
                }
                _ => KeyDispatchResult::NeedsRebuild,
            })
        } else if dom_handled {
            Some(KeyDispatchResult::NeedsRebuild)
        } else {
            Some(KeyDispatchResult::Ignored)
        }
    }

    fn dispatch_focused_keydown_event(
        &mut self,
        key: strata_platform::KeyCode,
        modifiers: strata_platform::Modifiers,
    ) -> KeyDispatchResult {
        let (dom_handled, dom_default_prevented, dom_stopped) =
            self.dispatch_dom_key_event(strata_dom::EventType::KeyDown, key, modifiers);
        if dom_default_prevented || dom_stopped {
            return KeyDispatchResult::NeedsRebuild;
        }

        if matches!(key, strata_platform::KeyCode::Escape)
            && !modifiers.ctrl
            && !modifiers.alt
            && !modifiers.meta
            && self.dismiss_topmost_portal_on_escape()
        {
            return KeyDispatchResult::NeedsRebuild;
        }

        let mut text_changed = false;
        let mut nav_or_sel = false;
        let mut submit = false;
        let mut blur = false;

        let is_cmd = modifiers.ctrl || modifiers.meta;
        if is_cmd && !modifiers.alt {
            if let Some(res) = self.dispatch_focused_edit_shortcut(key, modifiers, dom_handled) {
                return res;
            }
        }

        let is_global_candidate = is_cmd
            || modifiers.alt
            || matches!(
                key,
                strata_platform::KeyCode::Escape
                    | strata_platform::KeyCode::F1
                    | strata_platform::KeyCode::F2
                    | strata_platform::KeyCode::F3
                    | strata_platform::KeyCode::F4
                    | strata_platform::KeyCode::F5
                    | strata_platform::KeyCode::F6
                    | strata_platform::KeyCode::F7
                    | strata_platform::KeyCode::F8
                    | strata_platform::KeyCode::F9
                    | strata_platform::KeyCode::F10
                    | strata_platform::KeyCode::F11
                    | strata_platform::KeyCode::F12
            );
        if is_global_candidate && Self::dispatch_global_shortcut_for_key(key, modifiers) {
            return KeyDispatchResult::NeedsRebuild;
        }

        let is_multiline = self.active_focus.as_ref().is_some_and(|a| a.is_multiline);
        if is_multiline {
            match key {
                strata_platform::KeyCode::ArrowUp => {
                    self.move_active_input_vertical(-1, false, modifiers.shift);
                    nav_or_sel = true;
                }
                strata_platform::KeyCode::ArrowDown => {
                    self.move_active_input_vertical(1, false, modifiers.shift);
                    nav_or_sel = true;
                }
                strata_platform::KeyCode::PageUp => {
                    self.move_active_input_vertical(-1, true, modifiers.shift);
                    nav_or_sel = true;
                }
                strata_platform::KeyCode::PageDown => {
                    self.move_active_input_vertical(1, true, modifiers.shift);
                    nav_or_sel = true;
                }
                strata_platform::KeyCode::Home if !is_cmd => {
                    self.move_active_input_line_edge(false, modifiers.shift);
                    nav_or_sel = true;
                }
                strata_platform::KeyCode::End if !is_cmd => {
                    self.move_active_input_line_edge(true, modifiers.shift);
                    nav_or_sel = true;
                }
                _ => {}
            }
        }

        if !text_changed && !nav_or_sel {
            let active = self.active_focus.as_mut().unwrap();
            match key {
                strata_platform::KeyCode::Backspace => {
                    if is_cmd {
                        active.state.delete_word_backward();
                    } else {
                        active.state.delete_backward();
                    }
                    text_changed = true;
                }
                strata_platform::KeyCode::Delete => {
                    if is_cmd {
                        active.state.delete_word_forward();
                    } else {
                        active.state.delete_forward();
                    }
                    text_changed = true;
                }
                strata_platform::KeyCode::ArrowLeft => {
                    active.state.move_left(modifiers.shift, is_cmd);
                    nav_or_sel = true;
                }
                strata_platform::KeyCode::ArrowRight => {
                    active.state.move_right(modifiers.shift, is_cmd);
                    nav_or_sel = true;
                }
                strata_platform::KeyCode::Home => {
                    active.state.move_home(modifiers.shift);
                    nav_or_sel = true;
                }
                strata_platform::KeyCode::End => {
                    active.state.move_end(modifiers.shift);
                    nav_or_sel = true;
                }
                strata_platform::KeyCode::Enter => {
                    if active.is_multiline && !is_cmd {
                        active.state.insert_text("\n");
                        text_changed = true;
                    } else {
                        submit = true;
                    }
                }
                strata_platform::KeyCode::Escape => {
                    blur = true;
                }
                _ => {}
            }
        }

        if text_changed || nav_or_sel {
            self.caret_blink_epoch = self.now();
        }

        if text_changed {
            let active = self.active_focus.as_ref().unwrap();
            let val = active.state.text.get();
            if let Some(ref on_input) = active.on_input {
                on_input(strata_dom::Event::with_value(
                    strata_dom::EventType::Input,
                    val,
                ));
            }
            self.sync_active_input_layout_and_scroll_caret();
            return KeyDispatchResult::NeedsRebuild;
        }

        if nav_or_sel {
            self.sync_active_input_layout_and_scroll_caret();
            self.mark_paint_dirty();
            return KeyDispatchResult::RedrawOnly;
        }

        if submit {
            let active = self.active_focus.as_ref().unwrap();
            let val = active.state.text.get();
            if let Some(ref on_submit) = active.on_submit {
                on_submit(strata_dom::Event::with_value(
                    strata_dom::EventType::Submit,
                    val.clone(),
                ));
            }
            if let Some(ref on_change) = active.on_change {
                on_change(strata_dom::Event::with_value(
                    strata_dom::EventType::Change,
                    val,
                ));
            }
            return KeyDispatchResult::NeedsRebuild;
        }

        if blur {
            let active = self.active_focus.take().unwrap();
            if !active.is_multiline {
                active.state.scroll_x.set(0.0);
            }
            let key = active
                .input_id
                .clone()
                .unwrap_or_else(|| format!("input:{}", active.input_index));
            self.input_states.insert(key.clone(), active.state.clone());
            if let Some(prev_prop) = self.active_input_last_prop_value.take() {
                self.input_last_prop_values.insert(key, prev_prop);
            }
            if let Some(ref on_blur) = active.on_blur {
                on_blur(strata_dom::Event::new(strata_dom::EventType::Blur));
            }
            return KeyDispatchResult::NeedsRebuild;
        }

        if Self::dispatch_global_shortcut_for_key(key, modifiers) || dom_handled {
            return KeyDispatchResult::NeedsRebuild;
        }

        KeyDispatchResult::Ignored
    }

    /// Dispatches keyboard events to the active focused input element.
    /// Returns true if the key event was consumed by the focused input.
    pub fn handle_key_event(&mut self, event: &PlatformEvent) -> bool {
        self.dispatch_key_event(event).is_handled()
    }
}
