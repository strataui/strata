use super::super::*;

impl AppRuntime {
    #[inline]
    pub(crate) fn cancel_active_scroll_motion(&mut self) {
        self.active_smooth_scroll = None;
        self.pending_direct_scroll = None;
        self.smooth_scroll_phase = SmoothScrollPhaseState::default();
    }

    #[inline]
    fn quantize_scroll_to_device_pixel(y: f32, dpr: f32) -> f32 {
        let scale = if dpr.is_finite() && dpr > 0.0 {
            dpr
        } else {
            1.0
        };
        (y * scale).round() / scale
    }

    fn scroll_container_can_blit(node: &LayoutNode) -> bool {
        if Self::is_multiline_text_scroll_leaf(node)
            || node.is_top_layer
            || node.scene_3d.is_some()
            || node.style.background_gradient.is_some()
            || node.style.backdrop_filter.is_some()
            || node.style.filter.is_some()
            || node.style.box_shadow.iter().any(|s| s.inset)
        {
            return false;
        }
        let target_fixed_cb = node.style.establishes_fixed_containing_block();
        let target_abs_cb =
            node.style.position != strata_style::types::Position::Static || target_fixed_cb;
        let mut stack: Vec<(&LayoutNode, bool, bool)> = Vec::new();
        for child in &node.children {
            stack.push((child, target_abs_cb, target_fixed_cb));
        }
        while let Some((cur, abs_cb_inside, fixed_cb_inside)) = stack.pop() {
            if cur.style.display == strata_style::types::Display::None
                || cur.style.content_visibility == strata_style::types::ContentVisibility::Hidden
            {
                continue;
            }
            if cur.is_top_layer
                || cur.scene_3d.is_some()
                || cur.style.backdrop_filter.is_some()
                || cur.style.position == strata_style::types::Position::Sticky
                || (cur.style.position == strata_style::types::Position::Fixed && !fixed_cb_inside)
                || (cur.style.position == strata_style::types::Position::Absolute && !abs_cb_inside)
            {
                return false;
            }
            let next_fixed_cb = fixed_cb_inside || cur.style.establishes_fixed_containing_block();
            let next_abs_cb = abs_cb_inside
                || cur.style.position != strata_style::types::Position::Static
                || next_fixed_cb;
            for child in &cur.children {
                stack.push((child, next_abs_cb, next_fixed_cb));
            }
        }
        true
    }

    /// Applies a scroll delta to `path`, attempts an in-place [`Self::patch_display_list_for_scroll`]
    /// splice (avoiding full-tree display-list recompilation), and queues a pixel-exact
    /// [`strata_render::compositor::ScrollBlitHint`] when eligible for Cairo surface shifting.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn commit_scroll_frame_update(
        &mut self,
        path: &[usize],
        is_id: bool,
        id: &str,
        new_scroll_x: f32,
        new_scroll_y: f32,
        dx: f32,
        dy: f32,
    ) {
        let old_thumb = self.find_scrollbar_thumb_bounds(path, is_id, id);
        self.apply_scroll_xy_delta_to_container(
            path,
            is_id,
            id,
            new_scroll_x,
            new_scroll_y,
            dx,
            dy,
        );
        let new_thumb = self.find_scrollbar_thumb_bounds(path, is_id, id);

        if !self.patch_display_list_for_scroll(path, new_thumb) {
            self.mark_paint_dirty();
        }

        // Queue a pixel-exact Cairo scroll-blit hint for pure vertical integer pixel shifts.
        if dx.abs() < 1e-4 && dy.abs() >= 0.5 && (self.dpr - 1.0).abs() < 0.01 {
            let dy_px = (-dy).round() as i32;
            if dy_px != 0 && (dy_px as f32 + dy).abs() < 1e-3 {
                if let Some(node) = Self::get_layout_node(&self.layout_root, path) {
                    if Self::scroll_container_can_blit(node) {
                        let clip_bounds = if node.geometry.padding_box.width > 0.0
                            && node.geometry.padding_box.height > 0.0
                        {
                            node.geometry.padding_box
                        } else {
                            node.geometry.border_box
                        };
                        let opaque_background =
                            node.style.background_color.is_some_and(|c| c.a == 255)
                                && node.style.background_gradient.is_none();
                        let hint = strata_render::compositor::ScrollBlitHint {
                            clip_bounds,
                            clip_radius: node.style.border_radius,
                            dx_px: 0,
                            dy_px,
                            old_thumb_bounds: old_thumb,
                            new_thumb_bounds: new_thumb,
                            opaque_background,
                        };
                        match self.pending_scroll_blit {
                            Some(ref mut prev)
                                if (prev.clip_bounds.x - hint.clip_bounds.x).abs() < 0.5
                                    && (prev.clip_bounds.y - hint.clip_bounds.y).abs() < 0.5
                                    && (prev.clip_bounds.width - hint.clip_bounds.width).abs()
                                        < 0.5
                                    && (prev.clip_bounds.height - hint.clip_bounds.height)
                                        .abs()
                                        < 0.5 =>
                            {
                                prev.dy_px = prev.dy_px.saturating_add(hint.dy_px);
                                prev.new_thumb_bounds = hint.new_thumb_bounds;
                            }
                            Some(_) => {
                                // Two distinct containers scrolled before presenting; fall back cleanly.
                                self.pending_scroll_blit = None;
                            }
                            None => {
                                self.pending_scroll_blit = Some(hint);
                            }
                        }
                        return;
                    }
                }
            }
        }
        self.pending_scroll_blit = None;
    }

    fn matching_scrollbars_with_focus_fallback(
        &self,
        px: f32,
        py: f32,
        wheel_handled: bool,
    ) -> Vec<ActiveScrollbar> {
        let mut matching_bars = self.matching_scrollbars_at(px, py);
        if matching_bars.is_empty() && !wheel_handled {
            if let Some(ref active) = self.active_focus {
                if active.is_multiline {
                    let (_, canvas_depth) = self.hit_path_and_canvas_depth(px, py);
                    if canvas_depth.is_none() {
                        if let Some(focus_path) = Self::find_layout_path_for_focus(
                            &self.root_blueprint,
                            &self.layout_root,
                            active.input_index,
                            active.input_id.as_deref(),
                            active.entity_id,
                        ) {
                            let covered_by_top_layer =
                                self.point_hits_non_backdrop_top_layer_portal(px, py);
                            let focused_bars: Vec<ActiveScrollbar> = self
                                .active_scrollbars
                                .iter()
                                .filter(|bar| {
                                    focus_path.starts_with(&bar.path)
                                        && (!covered_by_top_layer || bar.is_top_layer)
                                })
                                .cloned()
                                .collect();
                            if focused_bars.iter().any(|b| b.path == focus_path) {
                                matching_bars = focused_bars;
                            }
                        }
                    }
                }
            }
        }
        matching_bars
    }

    fn select_scroll_chain_target(
        &self,
        matching_bars: &[ActiveScrollbar],
        delta_y: f32,
    ) -> Option<ActiveScrollbar> {
        matching_bars
            .iter()
            .rev()
            .find(|b| {
                if b.max_scroll_y <= 0.0 {
                    return false;
                }
                let cur_y = if b.is_id {
                    self.scroll_offsets_by_id
                        .get(&b.id)
                        .copied()
                        .or_else(|| self.scroll_offsets.get(&b.path).copied())
                        .map(|(_, y)| y)
                        .unwrap_or(b.scroll_y)
                } else {
                    self.scroll_offsets
                        .get(&b.path)
                        .copied()
                        .map(|(_, y)| y)
                        .unwrap_or(b.scroll_y)
                };
                if delta_y < 0.0 {
                    cur_y > 0.01
                } else {
                    cur_y < b.max_scroll_y - 0.01
                }
            })
            .cloned()
            .or_else(|| matching_bars.iter().find(|b| b.max_scroll_y > 0.0).cloned())
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_continuous_scroll_input(
        &mut self,
        bar: ActiveScrollbar,
        cur_x: f32,
        cur_y: f32,
        delta_x: f32,
        delta_y: f32,
        defer_to_vsync: bool,
        wheel_handled: bool,
    ) -> (bool, bool) {
        self.active_smooth_scroll = None;
        self.smooth_scroll_phase.last_tick_time = None;
        self.smooth_scroll_phase.vsync_phase_align = false;

        let clamped_probe = (cur_y + delta_y).clamp(0.0, bar.max_scroll_y);
        if (clamped_probe - cur_y).abs() <= 0.0001 && delta_x.abs() < 0.01 {
            self.smooth_scroll_phase.direct_subpixel_rem_y = 0.0;
            return (wheel_handled, false);
        }

        if defer_to_vsync {
            if let Some(ref mut pending) = self.pending_direct_scroll {
                let same_target = if pending.is_id && bar.is_id {
                    !pending.container_id.is_empty() && pending.container_id == bar.id
                } else if !pending.is_id && !bar.is_id {
                    pending.container_path == bar.path
                } else {
                    false
                };
                if same_target {
                    pending.container_path = bar.path;
                    pending.delta_x += delta_x;
                    pending.delta_y += delta_y;
                    self.smooth_scroll_phase.first_frame_pending = true;
                    return (wheel_handled, true);
                }
            }
            self.pending_direct_scroll = Some(PendingDirectScroll {
                container_path: bar.path,
                container_id: bar.id,
                is_id: bar.is_id,
                delta_x,
                delta_y,
            });
            self.smooth_scroll_phase.first_frame_pending = true;
            return (wheel_handled, true);
        }

        // Synchronous headless/direct path: apply 1:1 immediately with sub-pixel carry.
        let raw_y = (cur_y + delta_y + self.smooth_scroll_phase.direct_subpixel_rem_y)
            .clamp(0.0, bar.max_scroll_y);
        let q_y = if raw_y <= 0.001 {
            0.0
        } else if raw_y >= bar.max_scroll_y - 0.001 {
            bar.max_scroll_y
        } else {
            Self::quantize_scroll_to_device_pixel(raw_y, self.dpr).clamp(0.0, bar.max_scroll_y)
        };
        self.smooth_scroll_phase.direct_subpixel_rem_y =
            if q_y <= 0.001 || q_y >= bar.max_scroll_y - 0.001 {
                0.0
            } else {
                (raw_y - q_y).clamp(-1.0, 1.0)
            };
        let dy = q_y - cur_y;
        if dy.abs() > 0.001 {
            self.commit_scroll_frame_update(&bar.path, bar.is_id, &bar.id, cur_x, q_y, 0.0, dy);
            return (wheel_handled, true);
        }
        (wheel_handled, false)
    }

    fn update_active_smooth_scroll_tracker(
        &mut self,
        bar: &ActiveScrollbar,
        delta_y: f32,
        now: std::time::Instant,
        frame_dt: f32,
        defer_to_vsync: bool,
    ) -> bool {
        if self
            .active_smooth_scroll
            .as_ref()
            .is_some_and(|t| Self::smooth_scroll_matches_bar(t, bar))
        {
            if let Some(mut tracker) = self.active_smooth_scroll.take() {
                // Refresh path & bounds in case sibling DOM insertions shifted indices mid-scroll.
                tracker.container_path = bar.path.clone();
                tracker.max_scroll_y = bar.max_scroll_y;
                tracker.available_travel = bar.available_travel;
                tracker.bounds_y = bar.bounds.y;

                let dt_flick = now
                    .saturating_duration_since(tracker.last_event_time)
                    .as_secs_f32();
                let remaining = tracker.target_y - tracker.current_y;
                let same_dir = remaining == 0.0 || (remaining > 0.0) == (delta_y > 0.0);
                // Continuous touchpad / high-resolution streams emit <48px packets or arrive on a
                // 2-18ms (60-500Hz) HID cadence; only discrete wheel flicks receive momentum.
                let is_continuous_hid_cadence = (0.002..0.018).contains(&dt_flick);
                let is_discrete_flick =
                    same_dir && delta_y.abs() >= 48.0 && !is_continuous_hid_cadence;
                let accel = if is_discrete_flick && dt_flick < 0.20 {
                    (1.0 + (0.05 / dt_flick.max(0.02)).min(1.3)).min(2.3)
                } else {
                    1.0
                };

                let eval_time = self
                    .smooth_scroll_phase
                    .last_tick_time
                    .map_or(now, |lt| lt.max(now));
                let t_prev = eval_time
                    .saturating_duration_since(tracker.start_time)
                    .as_secs_f32();
                let omega = tracker.omega;
                let e0 = tracker.start_y - tracker.target_y;
                let c2 = tracker.initial_velocity + omega * e0;
                let decay = (-omega * t_prev).exp();
                let v_now = (tracker.initial_velocity - omega * c2 * t_prev) * decay;

                let impulse = delta_y * accel;
                let new_target = (tracker.target_y + impulse).clamp(0.0, bar.max_scroll_y);
                let new_remaining = new_target - tracker.current_y;

                // Keep Notch 1 and Notch 2+ completely uniform: never teleport off-VSync,
                // anchor cleanly to the last painted VSync frame when mid-frame, and clamp
                // initial_velocity below omega * new_remaining for strictly monotonic glide.
                let next_vel = if self.smooth_scroll_phase.last_tick_time.is_none() {
                    new_remaining * (omega * 0.25)
                } else if same_dir && new_remaining.abs() > 0.01 {
                    let max_v = new_remaining.abs() * omega * 0.85;
                    let boosted = v_now + impulse * (omega * 0.15);
                    if new_remaining > 0.0 {
                        boosted.clamp(0.0, max_v)
                    } else {
                        boosted.clamp(-max_v, 0.0)
                    }
                } else {
                    new_remaining * (omega * 0.25)
                };

                let mid_frame_anchor = self.smooth_scroll_phase.last_tick_time.filter(|&lt| {
                    lt <= now && now.duration_since(lt).as_secs_f32() <= frame_dt * 1.5
                });

                tracker.start_y = tracker.current_y;
                tracker.initial_velocity = next_vel;
                tracker.target_y = new_target;
                tracker.start_time = mid_frame_anchor.unwrap_or(now);
                tracker.last_event_time = now;
                self.smooth_scroll_phase.nominal_frame_dt = frame_dt;
                self.smooth_scroll_phase.vsync_phase_align = defer_to_vsync;
                self.smooth_scroll_phase.first_frame_pending =
                    self.smooth_scroll_phase.last_tick_time.is_none();
                self.active_smooth_scroll = Some(tracker);
                return true;
            }
        }
        false
    }

    /// Dispatches a smooth scroll or DOM wheel event, returning `(wheel_handled, scroll_changed)`.
    ///
    /// Routes discrete notched wheels through a uniform, VSync-aligned critically damped spring
    /// (with zero frame-0 teleport and zero 0.40 s hard snap), and routes continuous/high-res
    /// touchpad & smooth-wheel streams through direct 1:1 VSync-aligned tracking.
    #[allow(clippy::too_many_arguments)]
    pub fn dispatch_scroll_input(
        &mut self,
        px: f32,
        py: f32,
        delta_x: f32,
        delta_y: f32,
        is_continuous: bool,
        defer_to_vsync: bool,
        frame_interval: std::time::Duration,
    ) -> (bool, bool) {
        self.last_mouse_pos = (px, py);
        if delta_y.abs() < 0.01 && delta_x.abs() < 0.01 {
            return (false, false);
        }

        let (wheel_handled, default_prevented, captured_canvas) =
            self.dispatch_dom_wheel_event(px, py, delta_x, delta_y);
        let hits_canvas = captured_canvas || self.hit_path_and_canvas_depth(px, py).1.is_some();
        if wheel_handled && hits_canvas {
            if self.target_is_retained_canvas3d(px, py) {
                self.mark_viewport_3d_dirty();
            }
            return (true, false);
        }
        if default_prevented {
            return (wheel_handled, false);
        }
        if delta_y.abs() < 0.01 {
            if delta_x.abs() >= 0.01 && self.dispatch_horizontal_wheel_at(px, py, delta_x) {
                return (wheel_handled, true);
            }
            return (wheel_handled, false);
        }

        let matching_bars = self.matching_scrollbars_with_focus_fallback(px, py, wheel_handled);
        if matching_bars.is_empty() && delta_x.abs() >= 0.01 {
            let horiz_changed = self.dispatch_horizontal_wheel_at(px, py, delta_x);
            return (wheel_handled, horiz_changed);
        }

        // Scroll chaining: target the innermost container that can still absorb the delta.
        // When every matching container is already at its limit, fall back to the outermost
        // container so the event is not trapped by the innermost saturated scroller.
        let target_bar = self.select_scroll_chain_target(&matching_bars, delta_y);

        let Some(bar) = target_bar else {
            return (wheel_handled, false);
        };

        let now = self.now();
        self.last_scroll_interaction = Some(now);

        let (cur_x, cur_y) = if bar.is_id {
            self.scroll_offsets_by_id
                .get(&bar.id)
                .copied()
                .or_else(|| self.scroll_offsets.get(&bar.path).copied())
                .unwrap_or((0.0, bar.scroll_y))
        } else {
            self.scroll_offsets
                .get(&bar.path)
                .copied()
                .unwrap_or((0.0, bar.scroll_y))
        };

        // Direct 1:1 tracking for continuous touchpad / high-resolution wheels / OS momentum:
        // bypasses the discrete wheel spring completely for zero lag and crisp VSync alignment.
        if is_continuous {
            return self.handle_continuous_scroll_input(
                bar,
                cur_x,
                cur_y,
                delta_x,
                delta_y,
                defer_to_vsync,
                wheel_handled,
            );
        }

        // Discrete notched mouse wheel: smooth, uniform VSync-aligned critically damped spring.
        self.pending_direct_scroll = None;
        self.smooth_scroll_phase.direct_subpixel_rem_y = 0.0;
        let frame_dt = frame_interval.as_secs_f32().clamp(1.0 / 360.0, 1.0 / 24.0);

        if self.update_active_smooth_scroll_tracker(&bar, delta_y, now, frame_dt, defer_to_vsync) {
            return (wheel_handled, true);
        }

        let new_target = (cur_y + delta_y).clamp(0.0, bar.max_scroll_y);
        let total_delta = new_target - cur_y;
        if total_delta.abs() <= 0.001 {
            return (wheel_handled, false);
        }

        // Uniform VSync-aligned critically damped spring: zero uneven 22% frame-0 teleport,
        // smooth proportional initial velocity (0.25 * omega * delta < omega * delta -> monotonic,
        // zero overshoot) stepped cleanly on the next VSync AnimationTick.
        let omega = 20.0_f32;
        let initial_velocity = total_delta * (omega * 0.25);
        self.active_smooth_scroll = Some(SmoothScrollTracker {
            container_path: bar.path,
            container_id: bar.id,
            is_id: bar.is_id,
            max_scroll_y: bar.max_scroll_y,
            available_travel: bar.available_travel,
            bounds_y: bar.bounds.y,
            current_y: cur_y,
            target_y: new_target,
            start_y: cur_y,
            initial_velocity,
            start_time: now,
            last_event_time: now,
            omega,
        });
        self.smooth_scroll_phase = SmoothScrollPhaseState {
            last_tick_time: None,
            vsync_phase_align: defer_to_vsync,
            nominal_frame_dt: frame_dt,
            first_frame_pending: true,
            rendered_y: cur_y,
            direct_subpixel_rem_y: 0.0,
        };

        (wheel_handled, true)
    }

    /// Dispatches a smooth kinetic scroll impulse to the innermost scrollable container under (px, py).
    /// Returns `(wheel_handled, scroll_changed)`.
    pub fn dispatch_smooth_scroll_action(
        &mut self,
        px: f32,
        py: f32,
        delta_x: f32,
        delta_y: f32,
    ) -> (bool, bool) {
        self.dispatch_scroll_input(
            px,
            py,
            delta_x,
            delta_y,
            false,
            false,
            std::time::Duration::from_millis(16),
        )
    }

    /// Matches an active smooth-scroll tracker against a live [`ActiveScrollbar`],
    /// preferring stable `container_id` when present so sibling DOM insertions cannot
    /// reset or hijack mid-scroll tracking.
    #[inline]
    pub(in crate::runtime) fn smooth_scroll_matches_bar(
        tracker: &SmoothScrollTracker,
        bar: &ActiveScrollbar,
    ) -> bool {
        if tracker.is_id && bar.is_id {
            !tracker.container_id.is_empty() && tracker.container_id == bar.id
        } else if !tracker.is_id && !bar.is_id {
            tracker.container_path == bar.path
        } else {
            false
        }
    }

    /// Matches an active scrollbar thumb drag against a live [`ActiveScrollbar`],
    /// preferring stable `id` when present.
    #[inline]
    pub(in crate::runtime) fn scrollbar_drag_matches_bar(
        drag: &ScrollbarDrag,
        bar: &ActiveScrollbar,
    ) -> bool {
        if drag.is_id && bar.is_id {
            !drag.id.is_empty() && drag.id == bar.id
        } else if !drag.is_id && !bar.is_id {
            drag.path == bar.path
        } else {
            false
        }
    }

    /// Dispatches a smooth kinetic scroll impulse to the innermost scrollable container under (px, py).
    /// Returns `true` if either a DOM `wheel` listener handled the event or a scroll animation updated.
    pub fn dispatch_smooth_scroll(&mut self, px: f32, py: f32, delta_x: f32, delta_y: f32) -> bool {
        let (wheel_handled, scroll_changed) =
            self.dispatch_smooth_scroll_action(px, py, delta_x, delta_y);
        wheel_handled || scroll_changed
    }

    fn flush_pending_direct_scroll(&mut self) -> bool {
        let mut redraw = false;
        // 1. Flush any coalesced 1:1 continuous/high-resolution scroll delta on this VSync tick.
        if let Some(pending) = self.pending_direct_scroll.take() {
            self.smooth_scroll_phase.first_frame_pending = false;
            if let Some(live_bar) = self
                .active_scrollbars
                .iter()
                .find(|b| {
                    if pending.is_id && b.is_id {
                        !pending.container_id.is_empty() && pending.container_id == b.id
                    } else if !pending.is_id && !b.is_id {
                        pending.container_path == b.path
                    } else {
                        false
                    }
                })
                .cloned()
            {
                let (cur_x, cur_y) = if live_bar.is_id {
                    self.scroll_offsets_by_id
                        .get(&live_bar.id)
                        .copied()
                        .or_else(|| self.scroll_offsets.get(&live_bar.path).copied())
                        .unwrap_or((0.0, live_bar.scroll_y))
                } else {
                    self.scroll_offsets
                        .get(&live_bar.path)
                        .copied()
                        .unwrap_or((0.0, live_bar.scroll_y))
                };
                let raw_y =
                    (cur_y + pending.delta_y + self.smooth_scroll_phase.direct_subpixel_rem_y)
                        .clamp(0.0, live_bar.max_scroll_y);
                let q_y = if raw_y <= 0.001 {
                    0.0
                } else if raw_y >= live_bar.max_scroll_y - 0.001 {
                    live_bar.max_scroll_y
                } else {
                    Self::quantize_scroll_to_device_pixel(raw_y, self.dpr)
                        .clamp(0.0, live_bar.max_scroll_y)
                };
                self.smooth_scroll_phase.direct_subpixel_rem_y =
                    if q_y <= 0.001 || q_y >= live_bar.max_scroll_y - 0.001 {
                        0.0
                    } else {
                        (raw_y - q_y).clamp(-1.0, 1.0)
                    };
                let dy = q_y - cur_y;
                if dy.abs() > 0.001 {
                    self.commit_scroll_frame_update(
                        &live_bar.path,
                        live_bar.is_id,
                        &live_bar.id,
                        cur_x,
                        q_y,
                        0.0,
                        dy,
                    );
                    redraw = true;
                }
            }
        }
        redraw
    }

    /// Polls and updates active VSync-aligned direct/continuous and discrete smooth scroll
    /// animations at a specific timestamp. Returns `true` if a position changed and a redraw
    /// is required.
    pub fn poll_smooth_scroll_at(&mut self, now: std::time::Instant) -> bool {
        let mut redraw = self.flush_pending_direct_scroll();

        let Some(mut tracker) = self.active_smooth_scroll.take() else {
            return redraw;
        };

        self.smooth_scroll_phase.first_frame_pending = false;

        // Re-resolve the live scrollbar container so sibling DOM insertions/removals
        // update `container_path` & bounds cleanly, and unmounted targets drop cleanly.
        let Some(live_bar) = self
            .active_scrollbars
            .iter()
            .find(|b| Self::smooth_scroll_matches_bar(&tracker, b))
            .cloned()
        else {
            self.smooth_scroll_phase.last_tick_time = None;
            self.smooth_scroll_phase.vsync_phase_align = false;
            return redraw;
        };
        tracker.container_path = live_bar.path;
        tracker.max_scroll_y = live_bar.max_scroll_y;
        tracker.available_travel = live_bar.available_travel;
        tracker.bounds_y = live_bar.bounds.y;
        tracker.target_y = tracker.target_y.clamp(0.0, tracker.max_scroll_y);

        if now <= tracker.start_time {
            self.active_smooth_scroll = Some(tracker);
            return redraw;
        }

        // VSync first-frame phase alignment: when a wheel notch arrived just before an already-armed
        // VBlank tick (e.g. 0.5-1.0 ms prior), anchor frame 1 to one clean nominal refresh period
        // instead of emitting a jittery ~0.3 px micro-step followed by a full-frame step.
        if self.smooth_scroll_phase.last_tick_time.is_none()
            && self.smooth_scroll_phase.vsync_phase_align
        {
            let nominal = self.smooth_scroll_phase.nominal_frame_dt.max(1.0 / 360.0);
            let raw_t = now.duration_since(tracker.start_time).as_secs_f32();
            if raw_t < nominal * 0.75 {
                if let Some(aligned_start) =
                    now.checked_sub(std::time::Duration::from_secs_f32(nominal))
                {
                    tracker.start_time = aligned_start;
                }
            }
        }

        let t = now.duration_since(tracker.start_time).as_secs_f32();
        let omega = tracker.omega;
        let e0 = tracker.start_y - tracker.target_y;
        let c2 = tracker.initial_velocity + omega * e0;
        let decay = (-omega * t).exp();

        let raw_y = tracker.target_y + (e0 + c2 * t) * decay;
        let clamped_y = raw_y.clamp(0.0, tracker.max_scroll_y);
        let vel = (tracker.initial_velocity - omega * c2 * t) * decay;

        // Converge physically once within half a pixel and low velocity (< 15 px/s ~= 0.10 px/frame
        // at 144 Hz, where device-pixel rounding already hits target_y), with a 1.50 s safety cap so
        // large flicks never hard-snap at 0.40 s.
        let is_settled =
            ((clamped_y - tracker.target_y).abs() < 0.50 && vel.abs() < 15.0) || t >= 1.50;
        let new_y = if is_settled {
            tracker.target_y
        } else {
            Self::quantize_scroll_to_device_pixel(clamped_y, self.dpr)
                .clamp(0.0, tracker.max_scroll_y)
        };

        let dy = new_y - tracker.current_y;
        if dy.abs() > 0.001 {
            let cur_x = if tracker.is_id && !tracker.container_id.is_empty() {
                self.scroll_offsets_by_id
                    .get(&tracker.container_id)
                    .map(|(x, _)| *x)
                    .unwrap_or_else(|| {
                        self.scroll_offsets
                            .get(&tracker.container_path)
                            .map(|(x, _)| *x)
                            .unwrap_or(0.0)
                    })
            } else {
                self.scroll_offsets
                    .get(&tracker.container_path)
                    .map(|(x, _)| *x)
                    .unwrap_or(0.0)
            };
            self.commit_scroll_frame_update(
                &tracker.container_path,
                tracker.is_id,
                &tracker.container_id,
                cur_x,
                new_y,
                0.0,
                dy,
            );
            tracker.current_y = new_y;
            self.smooth_scroll_phase.rendered_y = new_y;
            redraw = true;
        }

        if !is_settled {
            self.smooth_scroll_phase.last_tick_time = Some(now);
            self.active_smooth_scroll = Some(tracker);
        } else {
            self.smooth_scroll_phase.last_tick_time = None;
            self.smooth_scroll_phase.vsync_phase_align = false;
        }

        redraw
    }

    /// Evaluates active smooth scroll animation at the current instant.
    #[inline]
    pub fn poll_smooth_scroll(&mut self) -> bool {
        self.poll_smooth_scroll_at(self.now())
    }
}
