use super::*;

impl AppRuntime {
    fn step_pointer_cancel_or_blur(&mut self, reason: &'static str) -> bool {
        let signals_before = strata_dom::reactive::has_dirty_signals();
        let cancelled = self.cancel_active_pointer_gesture(reason);
        let dynamic_updated = self.sync_dynamic_text();
        let changed =
            if (!signals_before && strata_dom::reactive::has_dirty_signals()) || dynamic_updated {
                self.rebuild_layout_tree();
                true
            } else {
                cancelled
            };
        self.current_cursor =
            self.resolved_cursor_at(self.last_mouse_pos.0, self.last_mouse_pos.1);
        changed
    }

    fn step_mouse_move(&mut self, x: f32, y: f32) -> bool {
        self.last_mouse_pos = (x, y);
        self.mark_pending_click_dragged_if_moved(x, y);
        let hit_start = std::time::Instant::now();
        let shared_hit = self.hit_test_visual_path(x, y);
        self.record_hit_test_time(hit_start.elapsed());
        let is_retained_canvas = self.target_is_retained_canvas3d_with_hit(shared_hit.as_deref());
        let signals_before = strata_dom::reactive::has_dirty_signals();
        let focus_before = strata_dom::has_pending_focus_commands();
        let dom_start = std::time::Instant::now();
        let move_action = self.dispatch_pointer_move_action_with_hit(x, y, shared_hit.as_deref());
        self.record_dom_listener_time(dom_start.elapsed());
        let signals_changed = !signals_before && strata_dom::reactive::has_dirty_signals();
        let focus_changed = !focus_before && strata_dom::has_pending_focus_commands();
        let dynamic_changed = self.sync_dynamic_text();
        let move_changed = if move_action == PointerMoveAction::DomListenerInvoked {
            if !signals_changed && is_retained_canvas {
                self.mark_viewport_3d_dirty();
                true
            } else if !signals_changed && strata_dom::has_canvas2d_dirty() {
                self.mark_canvas2d_dirty();
                true
            } else if signals_changed || focus_changed || dynamic_changed {
                true
            } else if self.poll_retained_3d_dirty() {
                self.mark_viewport_3d_dirty();
                true
            } else {
                false
            }
        } else {
            move_action.needs_redraw()
        };
        let hover_changed = self.update_hover_with_hit(x, y, shared_hit.clone());
        self.current_cursor = self.resolved_cursor_at_with_hit(x, y, shared_hit.as_deref());
        move_changed || hover_changed
    }

    #[allow(clippy::too_many_arguments)]
    fn step_stylus_event(
        &mut self,
        phase: strata_platform::StylusPhase,
        pointer_id: u64,
        tool: strata_platform::PointerKind,
        x: f32,
        y: f32,
        pressure: f32,
        tilt_x: f32,
        tilt_y: f32,
        twist: f32,
        tangential_pressure: f32,
        hovering: bool,
        buttons: u16,
    ) -> bool {
        self.last_mouse_pos = (x, y);
        let hover_changed = self.update_hover(x, y);
        let dom_ev_type = match phase {
            strata_platform::StylusPhase::Down => strata_dom::EventType::PointerDown,
            strata_platform::StylusPhase::Move | strata_platform::StylusPhase::Hover => {
                strata_dom::EventType::PointerMove
            }
            strata_platform::StylusPhase::Up => strata_dom::EventType::PointerUp,
            strata_platform::StylusPhase::Cancel => strata_dom::EventType::PointerCancel,
        };
        let effective_pressure = if hovering { 0.0 } else { pressure };
        let signals_before = strata_dom::reactive::has_dirty_signals();
        let outcome = self.dispatch_bubbling_event_detailed_at(dom_ev_type, x, y, 0, 1, |ev| {
            ev.pointer_id = pointer_id as i32;
            ev.pointer_type = tool.as_w3c_str();
            ev.pressure = effective_pressure;
            ev.tilt_x = tilt_x;
            ev.tilt_y = tilt_y;
            ev.twist = twist;
            ev.tangential_pressure = tangential_pressure;
            ev.buttons = buttons;
            ev.is_primary = true;
        });
        if matches!(phase, strata_platform::StylusPhase::Up) {
            let mut up_ev =
                self.create_mouse_event(strata_dom::EventType::PointerUp, x, y, 0, 1, None);
            up_ev.pointer_id = pointer_id as i32;
            up_ev.pointer_type = tool.as_w3c_str();
            up_ev.pressure = effective_pressure;
            up_ev.buttons = buttons;
            let _ = self.dispatch_window_and_global_pointer_up(&up_ev);
        } else if matches!(phase, strata_platform::StylusPhase::Cancel) {
            self.pointer_capture_target = None;
            let mut cancel_ev =
                self.create_mouse_event(strata_dom::EventType::PointerCancel, x, y, 0, 0, None);
            cancel_ev.pointer_id = pointer_id as i32;
            cancel_ev.pointer_type = tool.as_w3c_str();
            cancel_ev.pressure = effective_pressure;
            cancel_ev.buttons = buttons;
            cancel_ev.data = Some("stylus_cancelled".to_string());
            let _ = self.dispatch_window_and_global_pointer_cancel(&cancel_ev);
        }
        let dynamic_updated = self.sync_dynamic_text();
        if outcome.handled
            || (!signals_before && strata_dom::reactive::has_dirty_signals())
            || dynamic_updated
        {
            self.rebuild_layout_tree();
            true
        } else {
            hover_changed
        }
    }

    fn step_mouse_down(&mut self, button: strata_platform::MouseButton, x: f32, y: f32) -> bool {
        self.last_mouse_pos = (x, y);
        let tooltip_dismissed = self.dismiss_hover_tooltip_and_repaint();
        let btn_idx = button.to_button_index();
        if button == strata_platform::MouseButton::Left {
            self.is_mouse_down = true;
        }
        if button != strata_platform::MouseButton::Right {
            self.record_pending_click(btn_idx, x, y);
        }
        let signals_before = strata_dom::reactive::has_dirty_signals();
        let action = self.dispatch_pointer_down_action_with_button_and_modifiers(
            x,
            y,
            btn_idx,
            Default::default(),
        );
        let retained_canvas = action == PointerDownAction::DomListenerInvoked
            && !signals_before
            && !strata_dom::reactive::has_dirty_signals()
            && self.target_is_retained_canvas3d(x, y);
        if retained_canvas {
            self.mark_viewport_3d_dirty();
        }
        let ctx_invoked = if button == strata_platform::MouseButton::Right {
            self.dispatch_context_menu(x, y)
        } else {
            false
        };
        let dynamic_updated = self.sync_dynamic_text();
        let changed =
            if (!retained_canvas && action.needs_rebuild()) || ctx_invoked || dynamic_updated {
                self.rebuild_layout_tree();
                true
            } else {
                retained_canvas
                    || tooltip_dismissed
                    || action.needs_redraw()
                    || self.restyle_for_active_change()
            };
        self.current_cursor = self.resolved_cursor_at(x, y);
        changed
    }

    fn step_mouse_up(&mut self, button: strata_platform::MouseButton, x: f32, y: f32) -> bool {
        self.last_mouse_pos = (x, y);
        let btn_idx = button.to_button_index();
        let was_mouse_down = self.is_mouse_down;
        if button == strata_platform::MouseButton::Left {
            self.is_mouse_down = false;
        }
        let suppressed_by_drag = self.is_pointer_drag_suppressing_click();
        let signals_before = strata_dom::reactive::has_dirty_signals();
        let was_retained_canvas = self.target_is_retained_canvas3d(x, y);
        let action = self.dispatch_pointer_up_action_with_button(x, y, btn_idx);
        let retained_canvas = action == PointerUpAction::DomListenerInvoked
            && !signals_before
            && !strata_dom::reactive::has_dirty_signals()
            && was_retained_canvas;
        if retained_canvas {
            self.mark_viewport_3d_dirty();
        }
        let click_invoked = if button != strata_platform::MouseButton::Right {
            self.dispatch_click_on_mouse_up(btn_idx, x, y, suppressed_by_drag)
        } else {
            false
        };
        let dynamic_updated = self.sync_dynamic_text();
        let changed =
            if (!retained_canvas && action.needs_rebuild()) || click_invoked || dynamic_updated {
                self.rebuild_layout_tree();
                true
            } else if was_mouse_down {
                retained_canvas || action.needs_redraw() || self.restyle_for_active_change()
            } else {
                retained_canvas || action.needs_redraw()
            };
        self.current_cursor = self.resolved_cursor_at(x, y);
        changed
    }

    /// Processes an incoming platform event, updating viewport/scale or dispatching synthetic events.
    /// Returns true if a dirty layout or presentation redraw was triggered.
    pub fn step_event(&mut self, event: &PlatformEvent) -> bool {
        strata_dom::timers::set_timer_clock(self.manual_clock);
        let input_start = std::time::Instant::now();
        #[cfg(feature = "devtools")]
        if let Some(ref mut dt) = self.devtools {
            if strata_devtools::DevToolsEventInterceptor::intercept(&mut dt.hud, event) {
                self.frame_profile.input_dispatch += input_start.elapsed();
                return true;
            }
        }

        let mut needs_redraw = match event {
            PlatformEvent::WindowResized { width, height } => {
                self.viewport_width = *width as f32;
                self.viewport_height = *height as f32;
                #[cfg(feature = "devtools")]
                if let Some(ref mut dt) = self.devtools {
                    dt.hud
                        .update_bounds(self.viewport_width, self.viewport_height);
                }
                self.tick_frame();
                true
            }
            PlatformEvent::ScaleFactorChanged { scale_factor } => {
                self.dpr = *scale_factor;
                self.tick_frame();
                true
            }
            PlatformEvent::WindowFocused(false) => self.step_pointer_cancel_or_blur("window_blur"),
            PlatformEvent::PointerCancel => self.step_pointer_cancel_or_blur("grab_broken"),
            PlatformEvent::WindowFocused(true) => false,
            PlatformEvent::WindowCloseRequested => false,
            PlatformEvent::Scroll {
                delta_x,
                delta_y,
                is_momentum,
            } => {
                let tooltip_dismissed = self.dismiss_hover_tooltip_and_repaint();
                let (wheel_handled, scroll_changed) = self.dispatch_scroll_input(
                    self.last_mouse_pos.0,
                    self.last_mouse_pos.1,
                    *delta_x,
                    *delta_y,
                    *is_momentum,
                    false,
                    std::time::Duration::from_millis(16),
                );
                if wheel_handled {
                    self.rebuild_layout_tree();
                    true
                } else {
                    scroll_changed || tooltip_dismissed
                }
            }
            PlatformEvent::AnimationTick => {
                let scroll_changed = self.poll_smooth_scroll();
                let anim_changed = self.poll_animations();
                let caret_changed = self.poll_caret_blink();
                let tooltip_changed = self.poll_hover_tooltip();
                let dom_timers_changed = self.poll_dom_timers();
                scroll_changed
                    || anim_changed
                    || caret_changed
                    || tooltip_changed
                    || dom_timers_changed
            }
            PlatformEvent::MouseMove { x, y } => self.step_mouse_move(*x, *y),
            PlatformEvent::Touch {
                touch_id,
                phase: strata_platform::TouchPhase::Cancelled,
                x,
                y,
            } => {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let cancelled = self.dispatch_pointer_cancel_with_meta(
                    *x,
                    *y,
                    *touch_id as i32,
                    "touch",
                    0,
                    "touch_cancelled",
                );
                let dynamic_updated = self.sync_dynamic_text();
                let changed = if (!signals_before && strata_dom::reactive::has_dirty_signals())
                    || dynamic_updated
                {
                    self.rebuild_layout_tree();
                    true
                } else {
                    cancelled
                };
                self.current_cursor = self.resolved_cursor_at(*x, *y);
                changed
            }
            PlatformEvent::Stylus {
                phase,
                pointer_id,
                tool,
                x,
                y,
                pressure,
                tilt_x,
                tilt_y,
                twist,
                tangential_pressure,
                hovering,
                buttons,
            } => self.step_stylus_event(
                *phase,
                *pointer_id,
                *tool,
                *x,
                *y,
                *pressure,
                *tilt_x,
                *tilt_y,
                *twist,
                *tangential_pressure,
                *hovering,
                *buttons,
            ),
            PlatformEvent::MouseDown { button, x, y } => self.step_mouse_down(*button, *x, *y),
            PlatformEvent::MouseUp { button, x, y } => self.step_mouse_up(*button, *x, *y),
            PlatformEvent::CursorLeft => {
                if !self.has_active_pointer_capture_or_drag() {
                    self.is_mouse_down = false;
                }
                self.cancel_pending_click();
                let dom_override = strata_dom::hooks::current_cursor();
                self.current_cursor = if dom_override != strata_dom::hooks::CursorIcon::Default
                    || self.pointer_capture_target.is_some()
                {
                    self.resolved_cursor_at(self.last_mouse_pos.0, self.last_mouse_pos.1)
                } else {
                    strata_platform::window::CursorIcon::Default
                };
                self.clear_hover()
            }
            PlatformEvent::KeyDown { .. }
            | PlatformEvent::KeyUp { .. }
            | PlatformEvent::ReceivedCharacter(_)
            | PlatformEvent::ImePreedit { .. }
            | PlatformEvent::ImeCommit(_) => {
                let tooltip_dismissed = matches!(event, PlatformEvent::KeyDown { .. })
                    && self.dismiss_hover_tooltip_and_repaint();
                let res = self.dispatch_key_event(event);
                let dynamic_updated = self.sync_dynamic_text();
                tooltip_dismissed || res.needs_redraw() || dynamic_updated
            }
            PlatformEvent::DoubleClick { x, y, .. } => {
                self.last_mouse_pos = (*x, *y);
                let tooltip_dismissed = self.dismiss_hover_tooltip_and_repaint();
                let dbl_handled = self.dispatch_dblclick(*x, *y);
                if dbl_handled {
                    self.cancel_pending_click();
                }
                let dynamic_updated = self.sync_dynamic_text();
                if dbl_handled || dynamic_updated {
                    self.rebuild_layout_tree();
                    true
                } else {
                    tooltip_dismissed
                }
            }
            PlatformEvent::FileDragOver { x, y } => {
                let hover_handled = self.dispatch_file_drag_over(*x, *y);
                let dynamic_updated = self.sync_dynamic_text();
                if hover_handled || dynamic_updated {
                    self.rebuild_layout_tree();
                    true
                } else {
                    false
                }
            }
            PlatformEvent::FileDragLeave => {
                let leave_handled = self.dispatch_file_drag_leave();
                let dynamic_updated = self.sync_dynamic_text();
                if leave_handled || dynamic_updated {
                    self.rebuild_layout_tree();
                    true
                } else {
                    false
                }
            }
            PlatformEvent::FileDrop(paths) => {
                let tooltip_dismissed = self.dismiss_hover_tooltip_and_repaint();
                let drop_handled = self.dispatch_file_drop(paths.clone());
                let dynamic_updated = self.sync_dynamic_text();
                if drop_handled || dynamic_updated {
                    self.rebuild_layout_tree();
                    true
                } else {
                    tooltip_dismissed
                }
            }
            _ => false,
        };

        if self.poll_dom_mutations(None) {
            needs_redraw = true;
        }
        if strata_dom::has_pending_focus_commands() && self.flush_pending_focus_commands() {
            needs_redraw = true;
        }

        if needs_redraw {
            self.paint_dirty = true;
        }
        self.frame_profile.input_dispatch += input_start.elapsed();
        needs_redraw
    }
}
