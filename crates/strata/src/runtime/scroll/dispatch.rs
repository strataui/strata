use super::super::*;

impl AppRuntime {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_scroll_xy_delta_to_container(
        &mut self,
        path: &[usize],
        is_id: bool,
        id: &str,
        new_scroll_x: f32,
        new_scroll_y: f32,
        dx: f32,
        dy: f32,
    ) {
        if is_id && !id.is_empty() {
            self.scroll_offsets_by_id
                .insert(id.to_string(), (new_scroll_x, new_scroll_y));
            strata_dom::hooks::set_live_scroll_offset(id, new_scroll_x, new_scroll_y);
        }
        self.scroll_offsets
            .insert(path.to_vec(), (new_scroll_x, new_scroll_y));
        self.applied_scroll_offsets
            .insert(path.to_vec(), (new_scroll_x, new_scroll_y));

        let mut client_w = 0.0_f32;
        let mut client_h = 0.0_f32;
        let mut content_h = 0.0_f32;
        let mut is_text_leaf = false;
        let mut target_entity_id: Option<strata_primitives::EntityId> = None;
        if let Some(target) = Self::get_layout_node_mut(&mut self.layout_root, path) {
            client_w = target.geometry.content_box.width;
            client_h = target.geometry.content_box.height;
            target_entity_id = Some(target.entity_id);
            if Self::is_multiline_text_scroll_leaf(target) {
                is_text_leaf = true;
                target.geometry.scroll_offset.y = new_scroll_y;
            } else {
                let target_fixed_cb = target.style.establishes_fixed_containing_block();
                let target_abs_cb = target.style.position != strata_style::types::Position::Static
                    || target_fixed_cb;
                for child in &mut target.children {
                    child.translate_scrolled(-dx, -dy, target_abs_cb, target_fixed_cb);
                }
                for line in &mut target.line_boxes {
                    line.bounds.x -= dx;
                    line.bounds.y -= dy;
                    for frag in &mut line.text_fragments {
                        frag.bounds.x -= dx;
                        frag.bounds.y -= dy;
                        frag.baseline_y -= dy;
                    }
                    for atomic in &mut line.atomic_fragments {
                        atomic.bounds.x -= dx;
                        atomic.bounds.y -= dy;
                    }
                }
                target.geometry.scroll_offset =
                    strata_layout::Point::new(new_scroll_x, new_scroll_y);
                target.geometry.scroll_offset_applied_to_children =
                    new_scroll_x != 0.0 || new_scroll_y != 0.0;
            }
            let (_, ch, _, _) =
                Self::compute_container_scroll_extents(target, new_scroll_x, new_scroll_y);
            content_h = ch;
        }
        if is_text_leaf {
            if let Some(ref active) = self.active_focus {
                if active.is_multiline {
                    let matches_active =
                        (is_id && !id.is_empty() && active.input_id.as_deref() == Some(id))
                            || (target_entity_id.is_some() && active.entity_id == target_entity_id)
                            || Self::find_layout_path_for_focus(
                                &self.root_blueprint,
                                &self.layout_root,
                                active.input_index,
                                active.input_id.as_deref(),
                                active.entity_id,
                            )
                            .as_deref()
                                == Some(path);
                    if matches_active {
                        active.state.scroll_y.set(new_scroll_y);
                    }
                }
            }
            if is_id && !id.is_empty() {
                if let Some(saved) = self.input_states.get(id) {
                    saved.scroll_y.set(new_scroll_y);
                }
            }
        }
        let has_descendant_scrollbar = self
            .active_scrollbars
            .iter()
            .any(|b| b.path.len() > path.len() && b.path.starts_with(path));
        if self.has_anchored_portals {
            self.resolve_top_layer_portals();
        }
        if self.has_anchored_portals || has_descendant_scrollbar {
            self.rebuild_active_scrollbars();
        } else {
            for bar in &mut self.active_scrollbars {
                let matches = if is_id && !id.is_empty() && bar.is_id {
                    bar.id == id
                } else {
                    bar.path == path
                };
                if matches {
                    let clamped_y = new_scroll_y.clamp(0.0, bar.max_scroll_y);
                    bar.scroll_y = clamped_y;
                    bar.thumb_bounds.y = if bar.max_scroll_y > 0.0 && bar.available_travel > 0.0 {
                        bar.track_bounds.y + (clamped_y / bar.max_scroll_y) * bar.available_travel
                    } else {
                        bar.track_bounds.y
                    };
                }
            }
        }
        if self.has_anchored_portals {
            self.spatial_index.sync_bounds(&self.layout_root);
        } else {
            self.spatial_index
                .sync_bounds_for_prefix(&self.layout_root, path);
        }
        self.fire_scroll_event(
            path,
            new_scroll_x,
            new_scroll_y,
            dx,
            dy,
            client_w,
            content_h,
            client_w,
            client_h,
        );
    }

    /// Helper translating children and line fragments in an overflowing container by `-dy` and recording offsets.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_scroll_delta_to_container(
        &mut self,
        path: &[usize],
        is_id: bool,
        id: &str,
        new_scroll_y: f32,
        dy: f32,
        _max_scroll_y: f32,
        _available_travel: f32,
        _bounds_y: f32,
    ) {
        let cur_x = if is_id && !id.is_empty() {
            self.scroll_offsets_by_id
                .get(id)
                .map(|(x, _)| *x)
                .unwrap_or_else(|| {
                    self.scroll_offsets
                        .get(path)
                        .map(|(x, _)| *x)
                        .unwrap_or(0.0)
                })
        } else {
            self.scroll_offsets
                .get(path)
                .map(|(x, _)| *x)
                .unwrap_or(0.0)
        };
        self.apply_scroll_xy_delta_to_container(path, is_id, id, cur_x, new_scroll_y, 0.0, dy);
    }

    pub(crate) fn fire_scroll_event(
        &self,
        container_path: &[usize],
        scroll_x: f32,
        scroll_y: f32,
        delta_x: f32,
        delta_y: f32,
        content_w: f32,
        content_h: f32,
        client_w: f32,
        client_h: f32,
    ) -> bool {
        if let Some((handler, target_box, _)) = Self::find_event_at_or_above_path(
            &self.root_blueprint,
            &self.layout_root,
            container_path,
            strata_dom::EventType::Scroll,
        ) {
            let mut ev = strata_dom::Event::new(strata_dom::EventType::Scroll);
            ev.scroll_left = scroll_x as f64;
            ev.scroll_top = scroll_y as f64;
            ev.scroll_width = content_w as f64;
            ev.scroll_height = content_h as f64;
            ev.client_width = client_w as f64;
            ev.client_height = client_h as f64;
            ev.delta_x = delta_x as f64;
            ev.delta_y = delta_y as f64;
            ev.width = target_box.width as f64;
            ev.height = target_box.height as f64;
            ev.value = format!("{:.1}", scroll_y);
            handler(ev);
            return true;
        }
        false
    }

    fn blueprint_has_wheel_listener(bp: &NodeBlueprint) -> bool {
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
                            event: strata_dom::EventType::Wheel,
                            ..
                        }
                    )
                }) || children.iter().any(Self::blueprint_has_wheel_listener)
            }
            NodeBlueprint::Fragment(children) => {
                children.iter().any(Self::blueprint_has_wheel_listener)
            }
            _ => false,
        }
    }

    pub(super) fn dispatch_dom_wheel_event(
        &mut self,
        px: f32,
        py: f32,
        delta_x: f32,
        delta_y: f32,
    ) -> (bool, bool, bool) {
        if !Self::blueprint_has_wheel_listener(&self.root_blueprint) {
            return (false, false, false);
        }
        if let Some(cap) = self.pointer_capture_target.clone() {
            if let CaptureResolution::Resolved(resolved_path) = self.resolve_pointer_capture(&cap) {
                if let Some(ref mut live_cap) = self.pointer_capture_target {
                    if live_cap.path != resolved_path {
                        live_cap.path = resolved_path.clone();
                    }
                    if let Some((_, l)) = Self::resolve_chain_for_path(
                        &self.root_blueprint,
                        &self.layout_root,
                        &resolved_path,
                    )
                    .last()
                    {
                        if l.entity_id.is_valid() {
                            live_cap.entity_id = Some(l.entity_id);
                        }
                    }
                }
                let outcome = self.dispatch_bubbling_event_from_path(
                    strata_dom::EventType::Wheel,
                    &resolved_path,
                    px,
                    py,
                    0,
                    0,
                    |ev| {
                        ev.delta_x = delta_x as f64;
                        ev.delta_y = delta_y as f64;
                    },
                );
                let captured_canvas = self.canvas_depth_for_path(&resolved_path).is_some();
                if outcome.handled || cap.explicit {
                    return (outcome.handled, outcome.default_prevented, captured_canvas);
                }
            }
        }
        let (handled, default_prevented) =
            self.dispatch_bubbling_event_at(strata_dom::EventType::Wheel, px, py, 0, 0, |ev| {
                ev.delta_x = delta_x as f64;
                ev.delta_y = delta_y as f64;
            });
        (handled, default_prevented, false)
    }

    /// Dispatches an immediate synchronous scroll wheel delta to the innermost scrollable container under (px, py).
    /// Cancels any active kinetic smooth scroll animation.
    /// Returns true if a scroll offset changed or a DOM wheel listener handled the event.
    pub fn dispatch_scroll(&mut self, px: f32, py: f32, delta_x: f32, delta_y: f32) -> bool {
        self.last_mouse_pos = (px, py);
        self.cancel_active_scroll_motion();

        let (wheel_handled, default_prevented, captured_canvas) =
            self.dispatch_dom_wheel_event(px, py, delta_x, delta_y);
        let hits_canvas = captured_canvas || self.hit_path_and_canvas_depth(px, py).1.is_some();
        if wheel_handled && hits_canvas {
            if self.target_is_retained_canvas3d(px, py) {
                self.mark_viewport_3d_dirty();
            }
            return true;
        }
        if default_prevented {
            return wheel_handled;
        }

        let matching_bars = self.matching_scrollbars_at(px, py);

        for bar in matching_bars.into_iter().rev() {
            if bar.max_scroll_y <= 0.0 {
                continue;
            }

            let cur_y = if bar.is_id {
                self.scroll_offsets_by_id
                    .get(&bar.id)
                    .copied()
                    .or_else(|| self.scroll_offsets.get(&bar.path).copied())
                    .map(|(_, y)| y)
                    .unwrap_or(bar.scroll_y)
            } else {
                self.scroll_offsets
                    .get(&bar.path)
                    .copied()
                    .map(|(_, y)| y)
                    .unwrap_or(bar.scroll_y)
            };

            let candidate_y = (cur_y + delta_y).clamp(0.0, bar.max_scroll_y);
            let dy = candidate_y - cur_y;
            if dy.abs() > 0.01 {
                self.last_scroll_interaction = Some(self.now());
                self.apply_scroll_delta_to_container(
                    &bar.path,
                    bar.is_id,
                    &bar.id,
                    candidate_y,
                    dy,
                    bar.max_scroll_y,
                    bar.available_travel,
                    bar.bounds.y,
                );
                return true;
            }
        }

        if delta_x.abs() >= 0.01 && self.dispatch_horizontal_wheel_at(px, py, delta_x) {
            return true;
        }

        wheel_handled
    }

    fn collect_horizontal_scroll_paths_at(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        px: f32,
        py: f32,
        current_path: &mut Vec<usize>,
        inherited_steps: &[super::super::hit_test::HitClipStep],
        in_top_layer: bool,
        out: &mut Vec<(Vec<usize>, Option<String>, f32, f32, bool)>,
    ) {
        if current_path.len() >= 256
            || matches!(layout.style.display, strata_style::types::Display::None)
        {
            return;
        }
        let node_in_top_layer = in_top_layer || layout.is_top_layer;
        let eff_inherited = if layout.is_top_layer {
            &[][..]
        } else {
            Self::effective_hit_clip_steps(layout, inherited_steps)
        };
        let is_scroll_x = matches!(
            layout.style.overflow_x,
            strata_style::types::Overflow::Auto | strata_style::types::Overflow::Scroll
        );
        if is_scroll_x
            && layout.geometry.border_box.contains_point(px, py)
            && Self::hit_clip_steps_allow(eff_inherited, px, py)
        {
            let elem_id = layout.element_id.clone().or_else(|| {
                if let NodeBlueprint::Element { attributes, .. } = blueprint {
                    attributes.iter().find_map(|a| {
                        if let strata_dom::Attribute::Property { key, value } = a {
                            if key == "id" {
                                Some(value.clone())
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    })
                } else {
                    None
                }
            });
            out.push((current_path.clone(), elem_id, 0.0, 0.0, node_in_top_layer));
        }

        let mut next_steps = Vec::with_capacity(eff_inherited.len() + 1);
        next_steps.extend_from_slice(eff_inherited);
        let own_step = Self::hit_clip_step_for(layout);
        if own_step.clip.is_some() || own_step.is_abs_cb || own_step.is_fixed_cb {
            next_steps.push(own_step);
        }

        for (i, child_bp, child_layout) in Self::paired_blueprint_children(blueprint, layout) {
            current_path.push(i);
            Self::collect_horizontal_scroll_paths_at(
                child_bp,
                child_layout,
                px,
                py,
                current_path,
                &next_steps,
                node_in_top_layer,
                out,
            );
            current_path.pop();
        }
    }

    pub(super) fn dispatch_horizontal_wheel_at(&mut self, px: f32, py: f32, delta_x: f32) -> bool {
        let (hit_path, canvas_depth) = self.hit_path_and_canvas_depth(px, py);
        let Some(ref hp) = hit_path else {
            return false;
        };
        let mut hits = Vec::new();
        let mut path_buf = Vec::new();
        Self::collect_horizontal_scroll_paths_at(
            &self.root_blueprint,
            &self.layout_root,
            px,
            py,
            &mut path_buf,
            &[],
            false,
            &mut hits,
        );
        hits.retain(|(path, _, _, _, _)| {
            hp.starts_with(path) && canvas_depth.is_none_or(|cd| path.len() > cd)
        });
        hits.sort_by_key(|h| h.4);
        for (path, elem_id, _, _, _) in hits.into_iter().rev() {
            let (cur_x, cur_y) = if let Some(ref id) = elem_id {
                self.scroll_offsets_by_id
                    .get(id)
                    .copied()
                    .or_else(|| self.scroll_offsets.get(&path).copied())
                    .unwrap_or((0.0, 0.0))
            } else {
                self.scroll_offsets
                    .get(&path)
                    .copied()
                    .unwrap_or((0.0, 0.0))
            };
            let (applied_x, applied_y) = self
                .applied_scroll_offsets
                .get(&path)
                .copied()
                .unwrap_or((0.0, 0.0));
            let Some(node) = Self::get_layout_node(&self.layout_root, &path) else {
                continue;
            };
            let (_, _, max_scroll_x, _) =
                Self::compute_container_scroll_extents(node, applied_x, applied_y);
            if max_scroll_x <= 0.0 {
                continue;
            }
            let target_x = (cur_x + delta_x).clamp(0.0, max_scroll_x);
            let dx = target_x - applied_x;
            if dx.abs() > 0.01 {
                self.last_scroll_interaction = Some(self.now());
                let is_id = elem_id.is_some();
                let id_str = elem_id.unwrap_or_default();
                self.apply_scroll_xy_delta_to_container(
                    &path, is_id, &id_str, target_x, cur_y, dx, 0.0,
                );
                return true;
            }
        }
        false
    }
}
