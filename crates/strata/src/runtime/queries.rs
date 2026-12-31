use super::*;

impl AppRuntime {
    /// Updates `current_modifiers` from keyboard/focus platform events so pointer events
    /// on every backend (Win32, macOS, X11, Wayland, GTK, and headless tests) carry live modifiers.
    pub fn sync_modifiers_from_event(&mut self, event: &strata_platform::PlatformEvent) {
        match event {
            strata_platform::PlatformEvent::KeyDown { modifiers, .. }
            | strata_platform::PlatformEvent::KeyUp { modifiers, .. } => {
                self.current_modifiers = *modifiers;
            }
            strata_platform::PlatformEvent::WindowFocused(false) => {
                self.current_modifiers = strata_platform::Modifiers::default();
            }
            _ => {}
        }
    }

    /// Returns the live keyboard modifier state by merging runtime-tracked modifiers with
    /// the host OS query when available.
    pub fn live_modifiers(&self) -> strata_platform::Modifiers {
        let os = strata_platform::current_modifiers();
        strata_platform::Modifiers {
            shift: self.current_modifiers.shift || os.shift,
            ctrl: self.current_modifiers.ctrl || os.ctrl,
            alt: self.current_modifiers.alt || os.alt,
            meta: self.current_modifiers.meta || os.meta,
        }
    }

    /// Returns the active runtime timestamp (`manual_clock` when frozen, otherwise `Instant::now()`).
    #[inline(always)]
    pub fn now(&self) -> std::time::Instant {
        self.manual_clock.unwrap_or_else(std::time::Instant::now)
    }

    /// Returns milliseconds elapsed since `runtime_start_epoch` on the active runtime clock.
    #[inline(always)]
    pub fn now_ms(&self) -> f64 {
        self.now()
            .saturating_duration_since(self.runtime_start_epoch)
            .as_secs_f64()
            * 1000.0
    }

    /// Returns duration elapsed since `since` according to the active runtime clock.
    #[inline(always)]
    pub fn elapsed_since(&self, since: std::time::Instant) -> std::time::Duration {
        self.now().saturating_duration_since(since)
    }

    /// Freezes the runtime clock at its current instant for deterministic testing and stepping.
    pub fn freeze_clock(&mut self) -> std::time::Instant {
        let now = self.now();
        self.manual_clock = Some(now);
        strata_dom::timers::set_timer_clock(self.manual_clock);
        now
    }

    /// Freezes the runtime clock at `runtime_start_epoch` (`now_ms() == 0.0`).
    pub fn freeze_clock_at_epoch(&mut self) -> std::time::Instant {
        self.manual_clock = Some(self.runtime_start_epoch);
        strata_dom::timers::set_timer_clock(self.manual_clock);
        self.runtime_start_epoch
    }

    /// Sets the deterministic virtual clock to an explicit monotonic `Instant`.
    pub fn set_clock(&mut self, instant: std::time::Instant) {
        self.manual_clock = Some(instant);
        strata_dom::timers::set_timer_clock(self.manual_clock);
    }

    /// Advances the virtual clock by `dt`, implicitly freezing from live time if currently unfrozen.
    pub fn advance_clock(&mut self, dt: std::time::Duration) -> std::time::Instant {
        let next = self.now() + dt;
        self.manual_clock = Some(next);
        strata_dom::timers::set_timer_clock(self.manual_clock);
        next
    }

    /// Restores live wall-clock timing (`Instant::now()`).
    pub fn use_live_clock(&mut self) {
        self.manual_clock = None;
        strata_dom::timers::set_timer_clock(None);
    }

    /// Returns the remaining duration until the next scheduled DOM timer is due.
    #[inline]
    pub fn next_dom_timer_due_in(&self) -> Option<std::time::Duration> {
        strata_dom::timers::next_dom_timer_due_in(self.now())
    }

    /// Polls scheduled DOM timers against `self.now()`, returning `true` if any fired or dirtied signals.
    pub fn poll_dom_timers(&mut self) -> bool {
        let now = self.now();
        self.poll_dom_timers_at(now)
    }

    /// Polls scheduled DOM timers against an explicit timestamp `now`.
    pub fn poll_dom_timers_at(&mut self, now: std::time::Instant) -> bool {
        strata_dom::timers::set_timer_clock(self.manual_clock);
        let fired = strata_dom::timers::poll_dom_timers_at(now);
        if fired > 0 {
            self.paint_dirty = true;
            true
        } else {
            false
        }
    }

    /// Applies runtime-relevant preferences from a [`WindowConfig`] (such as native hover
    /// tooltip dwell delay, tooltip styling, and click pointer-movement tolerance).
    pub fn apply_window_config(&mut self, config: &WindowConfig) -> &mut Self {
        self.hover_tooltip_delay = config.tooltip_delay;
        self.hover_tooltip_style = config.tooltip_style;
        self.set_click_slop_px(config.click_slop_px);
        if self.hover_tooltip_visible {
            self.paint_dirty = true;
        }
        self
    }

    /// Sets the pointer-movement tolerance (in logical pixels) for `Click` synthesis.
    pub fn set_click_slop_px(&mut self, slop_px: f32) -> &mut Self {
        self.click_slop_px = if slop_px.is_finite() {
            slop_px.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Returns the configured pointer-movement tolerance (in logical pixels) for `Click` synthesis.
    pub fn click_slop_px(&self) -> f32 {
        self.click_slop_px
    }

    /// Sets the pointer dwell delay before native hover tooltips (`title` / `alt`) become visible.
    pub fn set_hover_tooltip_delay(&mut self, delay: std::time::Duration) -> &mut Self {
        self.hover_tooltip_delay = delay;
        self
    }

    /// Sets the pointer dwell delay in milliseconds before native hover tooltips become visible.
    pub fn set_hover_tooltip_delay_ms(&mut self, delay_ms: u64) -> &mut Self {
        self.hover_tooltip_delay = std::time::Duration::from_millis(delay_ms);
        self
    }

    /// Returns the configured pointer dwell delay for native hover tooltips.
    pub fn hover_tooltip_delay(&self) -> std::time::Duration {
        self.hover_tooltip_delay
    }

    /// Sets visual styling and offset configuration for native hover tooltips.
    pub fn set_hover_tooltip_style(
        &mut self,
        style: strata_platform::HoverTooltipStyle,
    ) -> &mut Self {
        self.hover_tooltip_style = style;
        if self.hover_tooltip_visible {
            self.paint_dirty = true;
        }
        self
    }

    /// Returns the active visual styling configuration for native hover tooltips.
    pub fn hover_tooltip_style(&self) -> strata_platform::HoverTooltipStyle {
        self.hover_tooltip_style
    }

    /// Returns the current interaction context.
    pub fn interaction_context(&self) -> InteractionContext<'_> {
        InteractionContext {
            hovered_path: self.current_hover_path.as_deref(),
            focused_path: self.current_focus_path.as_deref(),
            is_mouse_down: self.is_mouse_down,
            is_dark_mode: self.is_dark_mode,
        }
    }

    /// Sets the active dark mode state and triggers a layout and style recomputation if changed.
    pub fn set_dark_mode(&mut self, is_dark: bool) -> bool {
        if self.is_dark_mode != is_dark {
            self.is_dark_mode = is_dark;
            self.rebuild_layout_tree();
            true
        } else {
            false
        }
    }

    /// Sets the active focused element path and triggers a layout and style recomputation if changed.
    pub fn set_focus_path(&mut self, path: Option<Vec<usize>>) -> bool {
        if self.current_focus_path != path {
            self.current_focus_path = path;
            self.last_dom_keydown_consumed_char = None;
            self.rebuild_layout_tree();
            true
        } else {
            false
        }
    }

    /// Returns `true` when keyboard focus currently resides in a text input, `<textarea>`,
    /// `contenteditable` element, or code editor widget (`role="textbox"` / `data-strata-code-editor="true"`).
    pub fn is_text_input_focused(&self) -> bool {
        if self.active_focus.is_some() {
            return true;
        }
        let Some(ref path) = self.current_focus_path else {
            return false;
        };
        let Some(bp) = Self::find_blueprint_at_path(&self.root_blueprint, path) else {
            return false;
        };
        if let NodeBlueprint::Element {
            tag, attributes, ..
        } = bp
        {
            if matches!(tag, Tag::Input | Tag::Textarea) {
                return true;
            }
            for attr in attributes {
                if let strata_dom::Attribute::Property { key, value } = attr {
                    if (key == "role" && value.eq_ignore_ascii_case("textbox"))
                        || (key == "data-strata-code-editor"
                            && !matches!(
                                value.to_ascii_lowercase().as_str(),
                                "false" | "0" | "no" | "off"
                            ))
                        || (key.eq_ignore_ascii_case("contenteditable")
                            && !matches!(
                                value.to_ascii_lowercase().as_str(),
                                "false" | "0" | "no" | "off"
                            ))
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Clears and rebuilds the spatial acceleration index.
    pub fn rebuild_spatial_index(&mut self) {
        self.spatial_index
            .rebuild(&self.root_blueprint, &self.layout_root);
    }

    /// Queries the front-most EntityId at point (px, py).
    pub fn query_entity_at_point(&self, px: f32, py: f32) -> Option<strata_primitives::EntityId> {
        self.spatial_index.query_entity_at_point(px, py)
    }

    /// Queries the front-most event listener registered for `event_type` at point (px, py).
    pub fn query_event_at_point(
        &self,
        px: f32,
        py: f32,
        event_type: strata_dom::EventType,
    ) -> Option<(
        strata_primitives::EntityId,
        std::rc::Rc<dyn Fn(strata_dom::Event)>,
        strata_layout::Rect,
    )> {
        self.spatial_index.query_event_at_point(px, py, event_type)
    }

    /// Recursively locates a layout node by its EntityId.
    pub fn find_layout_by_entity(
        &self,
        entity_id: strata_primitives::EntityId,
    ) -> Option<&LayoutNode> {
        self.layout_root.find_by_entity_id(entity_id)
    }

    /// Recursively locates a mutable layout node by its EntityId.
    pub fn find_layout_mut_by_entity(
        &mut self,
        entity_id: strata_primitives::EntityId,
    ) -> Option<&mut LayoutNode> {
        self.layout_root.find_by_entity_id_mut(entity_id)
    }

    /// Recursively locates a blueprint node by its EntityId.
    pub fn find_blueprint_by_entity(
        &self,
        entity_id: strata_primitives::EntityId,
    ) -> Option<&NodeBlueprint> {
        self.root_blueprint.find_by_entity_id(entity_id)
    }

    /// Queries the laid-out border-box rectangle `(x, y, width, height)` for an element by `id`.
    pub fn query_element_rect(&self, element_id: &str) -> Option<strata_layout::Rect> {
        fn find_rec(node: &LayoutNode, target_id: &str) -> Option<strata_layout::Rect> {
            if node.element_id.as_deref() == Some(target_id) {
                return Some(node.geometry.border_box);
            }
            for child in &node.children {
                if let Some(rect) = find_rec(child, target_id) {
                    return Some(rect);
                }
            }
            None
        }
        find_rec(&self.layout_root, element_id)
    }

    /// Warps the OS pointer to window-local `(x, y)` and records the target so the
    /// resulting synthetic motion delta is filtered from `movement_x` / `movement_y`.
    pub fn warp_cursor(&mut self, x: f32, y: f32) {
        self.last_pointer_pos = Some((x, y));
        self.pending_cursor_warp = Some((x, y));
        #[cfg(target_os = "linux")]
        strata_platform::gtk_warp_cursor(x as f64, y as f64);
    }

    /// Alias for [`AppRuntime::warp_cursor`].
    pub fn set_cursor_position(&mut self, x: f32, y: f32) {
        self.warp_cursor(x, y);
    }

    /// Updates `flex_grow`, `flex_shrink`, and optional `flex_basis` on the layout node
    /// matching `element_id` in-place, invalidating only its ancestor chain's layout cache.
    pub fn update_element_flex(
        &mut self,
        element_id: &str,
        flex_grow: f32,
        flex_shrink: f32,
        flex_basis: Option<strata_style::types::Dimension>,
    ) -> bool {
        fn update_rec(
            node: &mut LayoutNode,
            target_id: &str,
            flex_grow: f32,
            flex_shrink: f32,
            flex_basis: Option<strata_style::types::Dimension>,
        ) -> bool {
            if node.element_id.as_deref() == Some(target_id) {
                node.style.flex_grow = flex_grow;
                node.style.flex_shrink = flex_shrink;
                if let Some(basis) = flex_basis {
                    node.style.flex_basis = basis;
                }
                node.invalidate_self_caches();
                return true;
            }
            let mut changed = false;
            for child in &mut node.children {
                if update_rec(child, target_id, flex_grow, flex_shrink, flex_basis) {
                    changed = true;
                }
            }
            if changed {
                node.invalidate_self_caches();
            }
            changed
        }
        update_rec(
            &mut self.layout_root,
            element_id,
            flex_grow,
            flex_shrink,
            flex_basis,
        )
    }

    /// Updates `flex_grow` ratios for multiple `element_id`s in-place and runs an isolated
    /// layout-only pass without rebuilding the DOM, stylesheets, or IR graph.
    pub fn update_split_ratios(&mut self, updates: &[(&str, f32)]) -> bool {
        let mut any_changed = false;
        for &(id, ratio) in updates {
            if self.update_element_flex(id, ratio, 1.0, None) {
                any_changed = true;
            }
        }
        if any_changed {
            self.relayout_in_place();
        }
        any_changed
    }

    /// Recomputes layout, scroll/viewport clamps, resize observers, spatial index, and
    /// display list in-place without rebuilding `layout_root` or `ir_graph`.
    pub fn relayout_in_place(&mut self) {
        self.unapply_scroll_offsets();
        let compute_start = std::time::Instant::now();
        self.layout_root
            .compute_layout(self.viewport_width, self.viewport_height);
        self.layout_computations += 1;
        self.frame_profile.layout += compute_start.elapsed();
        self.apply_viewport_clamps();
        self.apply_scroll_offsets();
        self.dispatch_resize_observers();
        self.spatial_index
            .rebuild(&self.root_blueprint, &self.layout_root);
        self.paint_dirty = true;
        self.compile_display_list();
    }

    /// Returns true if any element in `bp` registers an `EventType::Resize` listener.
    pub(crate) fn blueprint_has_resize_listeners(bp: &NodeBlueprint) -> bool {
        match bp {
            NodeBlueprint::Element {
                attributes,
                children,
                ..
            } => {
                attributes.iter().any(|a| {
                    matches!(
                        a,
                        strata_dom::Attribute::EventListener {
                            event: strata_dom::EventType::Resize,
                            ..
                        }
                    )
                }) || children.iter().any(Self::blueprint_has_resize_listeners)
            }
            NodeBlueprint::Fragment(children) => {
                children.iter().any(Self::blueprint_has_resize_listeners)
            }
            _ => false,
        }
    }

    /// Dispatches `EventType::Resize` (`onresize`) callbacks for any element whose laid-out
    /// `(width, height)` changed since the last observation. Returns `true` if any callback fired.
    pub fn dispatch_resize_observers(&mut self) -> bool {
        if !self.has_resize_listeners {
            return false;
        }
        let mut pending: Vec<(std::rc::Rc<dyn Fn(strata_dom::Event)>, strata_layout::Rect)> =
            Vec::new();
        let mut active_ids = std::collections::HashSet::new();
        let mut path = Vec::new();

        #[allow(clippy::too_many_arguments)]
        fn collect_rec(
            bp: &NodeBlueprint,
            layout: &LayoutNode,
            path: &mut Vec<usize>,
            path_node_ids: &std::collections::HashMap<Vec<usize>, u64>,
            observed: &mut std::collections::HashMap<u64, (f32, f32)>,
            active_ids: &mut std::collections::HashSet<u64>,
            pending: &mut Vec<(std::rc::Rc<dyn Fn(strata_dom::Event)>, strata_layout::Rect)>,
        ) {
            match bp {
                NodeBlueprint::Element {
                    attributes,
                    children,
                    ..
                } => {
                    let node_id = path_node_ids
                        .get(path)
                        .copied()
                        .unwrap_or_else(|| path_to_node_id(path));
                    let mut resize_handlers = Vec::new();
                    for attr in attributes {
                        if let strata_dom::Attribute::EventListener {
                            event: strata_dom::EventType::Resize,
                            handler,
                        } = attr
                        {
                            resize_handlers.push(handler.clone());
                        }
                    }
                    if !resize_handlers.is_empty() {
                        active_ids.insert(node_id);
                        let w = layout.geometry.border_box.width;
                        let h = layout.geometry.border_box.height;
                        let changed = match observed.get(&node_id) {
                            Some(&(pw, ph)) => (w - pw).abs() > 0.25 || (h - ph).abs() > 0.25,
                            None => true,
                        };
                        if changed {
                            observed.insert(node_id, (w, h));
                            for handler in resize_handlers {
                                pending.push((handler, layout.geometry.border_box));
                            }
                        }
                    }
                    let mut flat = Vec::new();
                    for c in children {
                        AppRuntime::flatten_blueprints(c, &mut flat);
                    }
                    for (idx, child_layout) in layout.children.iter().enumerate() {
                        if let Some(&child_bp) = flat.get(idx) {
                            path.push(idx);
                            collect_rec(
                                child_bp,
                                child_layout,
                                path,
                                path_node_ids,
                                observed,
                                active_ids,
                                pending,
                            );
                            path.pop();
                        }
                    }
                }
                NodeBlueprint::Fragment(children) => {
                    let mut flat = Vec::new();
                    for c in children {
                        AppRuntime::flatten_blueprints(c, &mut flat);
                    }
                    for (idx, child_layout) in layout.children.iter().enumerate() {
                        if let Some(&child_bp) = flat.get(idx) {
                            path.push(idx);
                            collect_rec(
                                child_bp,
                                child_layout,
                                path,
                                path_node_ids,
                                observed,
                                active_ids,
                                pending,
                            );
                            path.pop();
                        }
                    }
                }
                _ => {}
            }
        }

        collect_rec(
            &self.root_blueprint,
            &self.layout_root,
            &mut path,
            &self.path_node_ids,
            &mut self.observed_element_sizes,
            &mut active_ids,
            &mut pending,
        );
        self.observed_element_sizes
            .retain(|id, _| active_ids.contains(id));

        if pending.is_empty() {
            return false;
        }
        for (handler, rect) in pending {
            let mut ev = strata_dom::Event::new(strata_dom::EventType::Resize);
            ev.client_x = rect.x as f64;
            ev.client_y = rect.y as f64;
            ev.offset_x = rect.width as f64;
            ev.offset_y = rect.height as f64;
            ev.width = rect.width as f64;
            ev.height = rect.height as f64;
            handler(ev);
        }
        true
    }
}
