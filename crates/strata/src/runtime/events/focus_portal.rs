//! Portal Escape dismissal, input focus transitions, programmatic focus queue, and autofocus.

use super::super::*;

impl AppRuntime {
    fn find_portal_dismiss_listener(
        bp: &NodeBlueprint,
        allow_backdrop_children: bool,
    ) -> Option<&std::rc::Rc<dyn Fn(strata_dom::Event)>> {
        let NodeBlueprint::Element {
            attributes,
            children,
            ..
        } = bp
        else {
            return None;
        };
        let mut click_cb = None;
        for attr in attributes {
            if let strata_dom::Attribute::EventListener { event, handler } = attr {
                if *event == strata_dom::EventType::MouseDown {
                    return Some(handler);
                }
                if *event == strata_dom::EventType::Click && click_cb.is_none() {
                    click_cb = Some(handler);
                }
            }
        }
        if click_cb.is_some() {
            return click_cb;
        }
        if allow_backdrop_children {
            for child in children {
                if Self::is_portal_backdrop_bp(child) {
                    if let Some(cb) = Self::find_portal_dismiss_listener(child, false) {
                        return Some(cb);
                    }
                }
            }
        }
        None
    }

    fn portal_node_escape_dismiss_enabled(bp: &NodeBlueprint) -> bool {
        let NodeBlueprint::Element {
            attributes,
            children,
            ..
        } = bp
        else {
            return false;
        };
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key == "data-portal-dismissable" {
                    let v = value.trim();
                    if v.eq_ignore_ascii_case("false")
                        || v == "0"
                        || v.eq_ignore_ascii_case("no")
                        || v.eq_ignore_ascii_case("off")
                    {
                        return false;
                    }
                    return true;
                }
            }
        }
        Self::is_portal_backdrop_bp(bp) || children.iter().any(Self::is_portal_backdrop_bp)
    }

    /// Returns `true` when at least one visible Top-Layer portal carries an Escape-dismissable handler.
    pub fn has_dismissable_portal(&self) -> bool {
        let mut portals = Vec::new();
        let mut scan_path = Vec::new();
        Self::collect_top_layer_hover_portals(
            &self.root_blueprint,
            &self.layout_root,
            &mut scan_path,
            &mut portals,
        );
        portals.into_iter().rev().any(|(p_bp, _, _)| {
            Self::portal_node_escape_dismiss_enabled(p_bp)
                && Self::find_portal_dismiss_listener(p_bp, true).is_some()
        })
    }

    /// Dismisses the topmost visible Top-Layer portal (LIFO stacking order) that exposes a dismiss
    /// handler (`data-portal-dismissable="true"` or `data-portal-backdrop="true"`).
    ///
    /// Returns `true` when a portal dismiss callback was invoked so the caller consumes `Escape`
    /// before propagating to lower portals, global shortcuts, or background input blur.
    pub(crate) fn dismiss_topmost_portal_on_escape(&self) -> bool {
        let mut portals = Vec::new();
        let mut scan_path = Vec::new();
        Self::collect_top_layer_hover_portals(
            &self.root_blueprint,
            &self.layout_root,
            &mut scan_path,
            &mut portals,
        );
        for (p_bp, _, _) in portals.into_iter().rev() {
            if !Self::portal_node_escape_dismiss_enabled(p_bp) {
                continue;
            }
            if let Some(cb) = Self::find_portal_dismiss_listener(p_bp, true) {
                let mut ev = strata_dom::Event::new(strata_dom::EventType::KeyDown);
                ev.key = "Escape".to_string();
                cb(ev);
                return true;
            }
        }
        false
    }

    fn is_autofocus_input_bp(bp: &NodeBlueprint) -> bool {
        let NodeBlueprint::Element {
            tag, attributes, ..
        } = bp
        else {
            return false;
        };
        if !matches!(tag, Tag::Input | Tag::Textarea) {
            return false;
        }
        let mut has_autofocus = false;
        let mut is_disabled = false;
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key == "autofocus" {
                    let v = value.trim();
                    has_autofocus = !v.eq_ignore_ascii_case("false")
                        && v != "0"
                        && !v.eq_ignore_ascii_case("no")
                        && !v.eq_ignore_ascii_case("off");
                } else if key == "disabled" {
                    let v = value.trim();
                    is_disabled = !v.eq_ignore_ascii_case("false")
                        && v != "0"
                        && !v.eq_ignore_ascii_case("no")
                        && !v.eq_ignore_ascii_case("off");
                }
            }
        }
        has_autofocus && !is_disabled
    }

    fn collect_mounted_autofocus_inputs(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        parent_hash: u64,
        child_index: usize,
        cur_path: &mut Vec<usize>,
        out: &mut Vec<(u64, Vec<usize>)>,
        depth: usize,
    ) {
        if depth >= 256 || matches!(layout.style.display, strata_style::types::Display::None) {
            return;
        }
        let node_id = super::super::animation::blueprint_node_identity_hash(
            parent_hash,
            child_index,
            Some(blueprint),
        );
        if Self::is_autofocus_input_bp(blueprint) {
            out.push((node_id, cur_path.clone()));
        }
        for (idx, child_bp, child_layout) in Self::paired_blueprint_children(blueprint, layout) {
            cur_path.push(idx);
            Self::collect_mounted_autofocus_inputs(
                child_bp,
                child_layout,
                node_id,
                idx,
                cur_path,
                out,
                depth + 1,
            );
            cur_path.pop();
        }
    }

    fn blur_active_input(&mut self) -> bool {
        let Some(active) = self.active_focus.take() else {
            return false;
        };
        if !active.is_multiline {
            active.state.scroll_x.set(0.0);
            if let Some(layout) = Self::find_layout_for_focus_mut(
                &self.root_blueprint,
                &mut self.layout_root,
                active.input_index,
                active.input_id.as_deref(),
                active.entity_id,
            ) {
                layout.geometry.scroll_offset.x = 0.0;
            }
        }
        active.state.is_focused.set(false);
        let key = active
            .input_id
            .clone()
            .unwrap_or_else(|| format!("input:{}", active.input_index));
        self.input_states.insert(key.clone(), active.state.clone());
        if let Some(prev_prop) = self.active_input_last_prop_value.take() {
            self.input_last_prop_values.insert(key, prev_prop);
        }
        self.drag_selection_active = false;
        self.last_click_info = None;
        if let Some(ref blur_cb) = active.on_blur {
            blur_cb(strata_dom::Event::new(strata_dom::EventType::Blur));
        }
        self.sync_active_input_layout();
        true
    }

    fn activate_input_target(&mut self, target: InputHitTarget, cursor_at_end: bool) {
        let target_key = target
            .input_id
            .clone()
            .unwrap_or_else(|| format!("input:{}", target.input_index));

        if let Some(ref active) = self.active_focus {
            let current_key = active
                .input_id
                .clone()
                .unwrap_or_else(|| format!("input:{}", active.input_index));
            if current_key == target_key {
                self.reset_caret_blink();
                self.sync_active_input_layout_and_scroll_caret();
                return;
            }
        }

        self.blur_active_input();

        let state = self.input_states.remove(&target_key).unwrap_or_else(|| {
            strata_dom::text_input::TextInputState::with_text(&target.current_value)
        });
        let prev_saved_prop = self.input_last_prop_values.remove(&target_key);
        let prop_changed_while_blurred = target.has_value_prop
            && prev_saved_prop
                .as_ref()
                .is_some_and(|prev| prev != &target.current_value);
        if prop_changed_while_blurred
            || (state.text.get().is_empty() && !target.current_value.is_empty())
        {
            let new_char_len = target.current_value.chars().count();
            state.text.set(target.current_value.clone());
            state
                .cursor_index
                .set(state.cursor_index.get().min(new_char_len));
            if new_char_len == 0 {
                state.selection_anchor.set(None);
                state.scroll_x.set(0.0);
                state.scroll_y.set(0.0);
            }
        }

        let char_len = state.text.get().chars().count();
        if cursor_at_end {
            state.cursor_index.set(char_len);
        } else {
            state
                .cursor_index
                .set(state.cursor_index.get().min(char_len));
        }
        state.selection_anchor.set(None);
        state.is_focused.set(true);

        if let Some(ref focus_cb) = target.on_focus {
            focus_cb(strata_dom::Event::new(strata_dom::EventType::Focus));
        }

        self.active_input_last_prop_value = if target.has_value_prop {
            Some(target.current_value)
        } else {
            None
        };
        self.active_focus = Some(ActiveInput {
            input_index: target.input_index,
            input_id: target.input_id,
            entity_id: target.entity_id,
            is_multiline: target.is_multiline,
            state,
            on_input: target.on_input,
            on_change: target.on_change,
            on_submit: target.on_submit,
            on_blur: target.on_blur,
        });
        self.drag_selection_active = false;
        self.reset_caret_blink();
        self.sync_active_input_layout_and_scroll_caret();
    }

    /// Focuses the element at `path`, activating [`ActiveInput`] caret/IME state automatically
    /// when targeting an `<input>` or `<textarea>` and updating `:focus`/`:focus-within` styles.
    pub fn focus_node_at_path(&mut self, path: Vec<usize>) -> bool {
        let chain = Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, &path);
        if chain.is_empty()
            || chain
                .iter()
                .any(|(_, ln)| matches!(ln.style.display, strata_style::types::Display::None))
        {
            return false;
        }
        let mut cur_path = Vec::new();
        let mut counter = 0usize;
        if let Some(target) = Self::find_input_target_at_path_guarded(
            &self.root_blueprint,
            &self.layout_root,
            &path,
            &mut cur_path,
            &mut counter,
            0,
        ) {
            self.activate_input_target(target, true);
            let _ = self.set_focus_path(Some(path));
            self.compile_display_list();
            return true;
        }
        let blurred = self.blur_active_input();
        let changed = self.set_focus_path(Some(path));
        if blurred && !changed {
            self.compile_display_list();
        }
        true
    }

    /// Programmatically focuses the element with `id="<id>"`, activating input caret/keyboard
    /// state if it is an `<input>` or `<textarea>` and updating `:focus` styles.
    pub fn focus_by_id(&mut self, id: &str) -> bool {
        let mut path_buf = Vec::new();
        let Some(path) = Self::find_element_path_by_id(
            &self.root_blueprint,
            &self.layout_root,
            id,
            &mut path_buf,
        ) else {
            return false;
        };
        self.focus_node_at_path(path)
    }

    /// Programmatically clears both text-input focus (`active_focus`) and DOM `:focus` state.
    pub fn clear_focus(&mut self) -> bool {
        let had_input = self.blur_active_input();
        let had_path = self.set_focus_path(None);
        if had_input && !had_path {
            self.compile_display_list();
        }
        had_input || had_path
    }

    /// Drains any deferred focus requests queued via [`strata_dom::request_focus_by_id`] or
    /// [`strata_dom::clear_focus`] and applies them against the current layout tree.
    pub fn flush_pending_focus_commands(&mut self) -> bool {
        if self.flushing_focus_commands {
            return false;
        }
        let cmds = strata_dom::take_pending_focus_commands();
        if cmds.is_empty() {
            return false;
        }
        self.flushing_focus_commands = true;
        let mut changed = false;
        let has_pending_rebuild = strata_dom::reactive::has_dirty_signals();
        for cmd in cmds {
            match cmd {
                strata_dom::ProgrammaticFocusCommand::FocusById { id } => {
                    if self.focus_by_id(&id) {
                        changed = true;
                    } else if has_pending_rebuild {
                        // Target element may be mounted by the upcoming signal-driven `update_view()`.
                        strata_dom::request_focus_by_id(id);
                    }
                }
                strata_dom::ProgrammaticFocusCommand::ClearFocus => {
                    if self.clear_focus() {
                        changed = true;
                    }
                }
            }
        }
        self.flushing_focus_commands = false;
        changed
    }

    /// Inspects newly mounted `<input autofocus />` / `<textarea autofocus />` elements and
    /// activates focus on the first newly mounted candidate without stealing focus on subsequent
    /// rebuilds once already seen.
    pub(crate) fn apply_initial_mount_autofocus(&mut self) -> bool {
        let mut mounted = Vec::new();
        let mut cur_path = Vec::new();
        Self::collect_mounted_autofocus_inputs(
            &self.root_blueprint,
            &self.layout_root,
            0xcbf29ce484222325u64,
            0,
            &mut cur_path,
            &mut mounted,
            0,
        );
        let mut next_keys = std::collections::HashSet::with_capacity(mounted.len());
        let mut newly_mounted_path: Option<Vec<usize>> = None;
        for (key, path) in mounted {
            next_keys.insert(key);
            if !self.mounted_autofocus_keys.contains(&key) && newly_mounted_path.is_none() {
                newly_mounted_path = Some(path);
            }
        }
        self.mounted_autofocus_keys = next_keys;
        if let Some(path) = newly_mounted_path {
            self.focus_node_at_path(path)
        } else {
            false
        }
    }
}
