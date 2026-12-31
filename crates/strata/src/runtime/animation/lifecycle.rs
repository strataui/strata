use super::super::*;

impl AppRuntime {
    /// Returns true if any CSS property transitions or view transitions are currently active.
    pub fn has_active_transitions(&self) -> bool {
        self.transition_manager.has_active_transitions()
            || self.view_transition_manager.has_active_transitions()
            || self.layout_root.has_active_transitions()
    }

    /// Returns true if there are any active transitions or keyframe animations running.
    pub fn has_active_animations(&self) -> bool {
        self.transition_manager.has_active_transitions()
            || self.animation_manager.has_time_based_animations()
            || self.view_transition_manager.has_active_transitions()
    }

    /// Advances active animations and transitions by current runtime clock time.
    /// Returns true if any animation stepped and a redraw is needed.
    #[inline]
    pub fn poll_animations(&mut self) -> bool {
        let now = self.now();
        self.poll_animations_at(now)
    }

    /// Advances the virtual clock by `dt` and steps active animations/transitions at that instant.
    pub fn advance_animations(&mut self, dt: std::time::Duration) -> bool {
        let now = self.advance_clock(dt);
        self.poll_animations_at(now)
    }

    /// Advances active animations and transitions at an explicit monotonic `Instant`.
    /// Returns true if any animation stepped and a redraw is needed.
    pub fn poll_animations_at(&mut self, now: std::time::Instant) -> bool {
        if !self.has_active_animations() {
            return false;
        }

        // Capture active node IDs before advancing so transitions finishing on this tick are
        // included when computing layout invalidations and localized portal/hover patches.
        let mut layout_node_ids = self.transition_manager.layout_affecting_node_ids();
        layout_node_ids.extend(self.animation_manager.layout_affecting_node_ids());
        let layout_affecting = !layout_node_ids.is_empty()
            || self.transition_manager.has_layout_affecting_transitions()
            || self.animation_manager.has_layout_affecting_animations();

        let paint_only_paths: Option<Vec<Vec<usize>>> =
            if !layout_affecting && !self.view_transition_manager.has_active_transitions() {
                let mut active_ids = self.transition_manager.active_node_ids();
                active_ids.extend(self.animation_manager.active_node_ids());
                if active_ids.is_empty() {
                    None
                } else {
                    let mut paths = Vec::with_capacity(active_ids.len());
                    let mut all_resolved = true;
                    for id in active_ids {
                        if let Some(p) = self.node_paths.get(&id) {
                            if !paths.contains(p) {
                                paths.push(p.clone());
                            }
                        } else {
                            all_resolved = false;
                            break;
                        }
                    }
                    if all_resolved {
                        Some(paths)
                    } else {
                        None
                    }
                }
            } else {
                None
            };

        let mut pre_damage_rects: Option<Vec<strata_layout::Rect>> =
            paint_only_paths.as_ref().and_then(|paths| {
                let mut rects = Vec::with_capacity(paths.len());
                for p in paths {
                    let node = Self::get_layout_node(&self.layout_root, p)?;
                    rects.push(Self::compute_node_paint_damage_rect(node)?);
                }
                Some(rects)
            });

        let now_ms = now
            .saturating_duration_since(self.runtime_start_epoch)
            .as_secs_f64()
            * 1000.0;
        let trans_events = self.transition_manager.advance(now_ms);
        let anim_events = self
            .animation_manager
            .advance(now_ms, &self.base_node_styles);
        let _vt_active = self.view_transition_manager.step(now_ms);

        for ev in trans_events {
            self.dispatch_transition_event(ev);
        }
        for ev in anim_events {
            self.dispatch_animation_event(ev);
        }

        self.apply_animations_to_layout_tree();

        // Paint-only animations (colour, opacity, transform, shadow, ...) write new style
        // values onto the existing layout tree. Only properties that feed box layout require
        // a fresh layout pass; everything else can splice portal/isolated slots or recompile.
        if layout_affecting {
            self.invalidate_layout_for_node_ids(&layout_node_ids);
            self.tick_frame();
        } else if let Some(paths) = paint_only_paths {
            for p in &paths {
                if let Some(node) = Self::find_layout_node_mut(&mut self.layout_root, p) {
                    strata_layout::box_model::refresh_inline_fragment_styles(node);
                }
            }
            if let Some(ref mut rects) = pre_damage_rects {
                let mut post_ok = true;
                for p in &paths {
                    match Self::get_layout_node(&self.layout_root, p)
                        .and_then(Self::compute_node_paint_damage_rect)
                    {
                        Some(r) => rects.push(r),
                        None => {
                            post_ok = false;
                            break;
                        }
                    }
                }
                if !post_ok {
                    pre_damage_rects = None;
                }
            }
            if !self.try_patch_display_list_for_restyled_paths(&paths, pre_damage_rects.clone()) {
                strata_layout::box_model::refresh_inline_fragment_styles(&mut self.layout_root);
                self.compile_display_list_preserving_damage(pre_damage_rects, true);
            }
        } else {
            strata_layout::box_model::refresh_inline_fragment_styles(&mut self.layout_root);
            self.compile_display_list_preserving_damage(None, true);
        }

        true
    }

    /// Invalidates cached layout geometry for each layout-animating node's ancestors and
    /// parent container subtree so flex/grid/percentage siblings reflow smoothly on tick.
    pub(crate) fn invalidate_layout_for_node_ids(&mut self, node_ids: &[u64]) {
        if node_ids.is_empty() {
            self.layout_root.invalidate_cache();
            return;
        }

        let mut invalidated_parents: std::collections::HashSet<Vec<usize>> =
            std::collections::HashSet::with_capacity(node_ids.len());
        for &node_id in node_ids {
            let Some(path) = self.node_paths.get(&node_id).cloned() else {
                self.layout_root.invalidate_cache();
                return;
            };
            self.layout_root.invalidate_ancestors(&path);
            let parent_path: Vec<usize> = if path.is_empty() {
                Vec::new()
            } else {
                path[..path.len() - 1].to_vec()
            };
            if invalidated_parents.insert(parent_path.clone()) {
                if let Some(parent_node) =
                    Self::find_layout_node_mut(&mut self.layout_root, &parent_path)
                {
                    parent_node.invalidate_cache();
                } else {
                    self.layout_root.invalidate_cache();
                    return;
                }
            }
        }
    }

    /// Dispatches a synthetic W3C animation lifecycle event to matching RSX element event listeners.
    pub fn dispatch_animation_event(
        &self,
        event: strata_style::animation::AnimationLifecycleEvent,
    ) {
        let (node_id, name, elapsed, event_type) = match event {
            strata_style::animation::AnimationLifecycleEvent::Start {
                node_id,
                name,
                elapsed_time_sec,
            } => (
                node_id,
                name,
                elapsed_time_sec,
                strata_dom::EventType::AnimationStart,
            ),
            strata_style::animation::AnimationLifecycleEvent::Iteration {
                node_id,
                name,
                elapsed_time_sec,
            } => (
                node_id,
                name,
                elapsed_time_sec,
                strata_dom::EventType::AnimationIteration,
            ),
            strata_style::animation::AnimationLifecycleEvent::End {
                node_id,
                name,
                elapsed_time_sec,
            } => (
                node_id,
                name,
                elapsed_time_sec,
                strata_dom::EventType::AnimationEnd,
            ),
            strata_style::animation::AnimationLifecycleEvent::Cancel {
                node_id,
                name,
                elapsed_time_sec,
            } => (
                node_id,
                name,
                elapsed_time_sec,
                strata_dom::EventType::AnimationCancel,
            ),
        };

        if let Some(path) = self.node_paths.get(&node_id) {
            if let Some(bp) = Self::find_blueprint_at_path(&self.root_blueprint, path) {
                if let NodeBlueprint::Element { attributes, .. } = bp {
                    for attr in attributes {
                        if let strata_dom::Attribute::EventListener {
                            event: ev_type,
                            handler,
                        } = attr
                        {
                            if *ev_type == event_type {
                                let ev =
                                    strata_dom::Event::animation(event_type, name.clone(), elapsed);
                                handler(ev);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Dispatches a synthetic W3C transition lifecycle event to matching RSX element event listeners.
    pub fn dispatch_transition_event(
        &self,
        event: strata_style::transition::TransitionLifecycleEvent,
    ) {
        let (node_id, name, elapsed, event_type) = match event {
            strata_style::transition::TransitionLifecycleEvent::Run {
                node_id,
                property,
                elapsed_time_sec,
            } => (
                node_id,
                property,
                elapsed_time_sec,
                strata_dom::EventType::TransitionRun,
            ),
            strata_style::transition::TransitionLifecycleEvent::Start {
                node_id,
                property,
                elapsed_time_sec,
            } => (
                node_id,
                property,
                elapsed_time_sec,
                strata_dom::EventType::TransitionStart,
            ),
            strata_style::transition::TransitionLifecycleEvent::End {
                node_id,
                property,
                elapsed_time_sec,
            } => (
                node_id,
                property,
                elapsed_time_sec,
                strata_dom::EventType::TransitionEnd,
            ),
            strata_style::transition::TransitionLifecycleEvent::Cancel {
                node_id,
                property,
                elapsed_time_sec,
            } => (
                node_id,
                property,
                elapsed_time_sec,
                strata_dom::EventType::TransitionCancel,
            ),
        };

        if let Some(path) = self.node_paths.get(&node_id) {
            if let Some(bp) = Self::find_blueprint_at_path(&self.root_blueprint, path) {
                if let NodeBlueprint::Element { attributes, .. } = bp {
                    for attr in attributes {
                        if let strata_dom::Attribute::EventListener {
                            event: ev_type,
                            handler,
                        } = attr
                        {
                            if *ev_type == event_type {
                                let ev = strata_dom::Event::transition(
                                    event_type,
                                    name.clone(),
                                    elapsed,
                                );
                                handler(ev);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Registers all parsed `@keyframes` rules from a stylesheet into the runtime animation registry.
    pub fn register_keyframes_stylesheet(&mut self, sheet: &strata_style::StyleSheet) {
        self.animation_manager
            .registry_mut()
            .register_stylesheet(sheet);
    }

    /// Registers a single compiled `@keyframes` rule into the runtime animation registry.
    pub fn register_keyframe_rule(&mut self, rule: &strata_style::KeyframeRule) {
        self.animation_manager.registry_mut().register_rule(rule);
    }
}
