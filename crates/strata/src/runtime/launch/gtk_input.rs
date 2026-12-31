use super::super::*;
use super::gtk::FrameHookState;
use super::{invoke_user_event_hook, primary_refresh_interval};

pub(super) fn handle_gtk_resize(
    rt: &mut AppRuntime,
    width: &u32,
    height: &u32,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) {
                let wf = (*width).max(1) as f32;
                let hf = (*height).max(1) as f32;
                let size_changed =
                    (rt.viewport_width - wf).abs() > 0.01 || (rt.viewport_height - hf).abs() > 0.01;
                rt.viewport_width = wf;
                rt.viewport_height = hf;
                if size_changed {
                    let signals_before = strata_dom::reactive::has_dirty_signals();
                    {
                        let rt = &mut *rt;
                        rt.unapply_scroll_offsets();
                        rt.layout_root.compute_layout(wf, hf);
                        AppRuntime::sync_layout_to_ir(&rt.layout_root, &mut rt.ir_graph);
                        rt.apply_viewport_clamps();
                        rt.apply_scroll_offsets();
                        rt.spatial_index
                            .rebuild(&rt.root_blueprint, &rt.layout_root);
                    }
                    let resize_fired = rt.dispatch_resize_observers();
                    if resize_fired
                        || (!signals_before && strata_dom::reactive::has_dirty_signals())
                    {
                        *needs_rebuild = true;
                    }
                    rt.mark_paint_dirty();
                }
                *needs_redraw = true;
}

pub(super) fn handle_gtk_scroll(
    rt: &mut AppRuntime,
    delta_x: &f32,
    delta_y: &f32,
    is_momentum: &bool,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) {
                if let Some(pos) = strata_platform::gtk_take_scroll_pointer_pos() {
                    rt.last_mouse_pos = pos;
                }
                let is_continuous =
                    *is_momentum || strata_platform::gtk_take_scroll_is_continuous();
                let (px, py) = rt.last_mouse_pos;
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let (wheel_handled, scroll_changed) = rt.dispatch_scroll_input(
                    px,
                    py,
                    *delta_x,
                    *delta_y,
                    is_continuous,
                    true,
                    primary_refresh_interval(),
                );
                if wheel_handled {
                    let no_signals = !signals_before && !strata_dom::reactive::has_dirty_signals();
                    let retained_3d = no_signals && rt.target_is_retained_canvas3d(px, py);
                    let retained_2d = no_signals && strata_dom::has_canvas2d_dirty();
                    if retained_3d || retained_2d {
                        if retained_3d {
                            rt.mark_viewport_3d_dirty();
                        }
                        if retained_2d {
                            rt.mark_canvas2d_dirty();
                        }
                    } else {
                        *needs_rebuild = true;
                    }
                }
                let tooltip_dismissed = rt.dismiss_hover_tooltip_and_repaint();
                // Do not synchronously present off-VSync inside PlatformEvent::Scroll when a
                // VSync-aligned scroll frame is queued; ride the upcoming AnimationTick instead.
                if !rt.has_pending_scroll_frame() && (scroll_changed || tooltip_dismissed) {
                    *needs_redraw = true;
                }
}

pub(super) fn handle_gtk_animation_tick(
    rt: &mut AppRuntime,
    frame_hook_tick: &FrameHookState,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) {
                let scroll_changed = rt.poll_smooth_scroll();
                let anim_changed = rt.poll_animations();
                let caret_changed = rt.poll_caret_blink();
                let tooltip_changed = rt.poll_hover_tooltip();
                let dom_timers_fired = rt.poll_dom_timers();
                #[cfg(feature = "mcp")]
                let mcp_changed = if let Some(ref mut c) = rt.mcp_cursor {
                    c.poll_tick()
                } else {
                    false
                };
                #[cfg(not(feature = "mcp"))]
                let mcp_changed = false;
                if anim_changed || caret_changed || tooltip_changed {
                    rt.clear_pending_scroll_blit();
                    rt.mark_paint_dirty();
                } else if mcp_changed {
                    rt.mark_paint_dirty();
                }
                if scroll_changed || anim_changed || caret_changed || tooltip_changed || mcp_changed
                {
                    *needs_redraw = true;
                }
                if strata_js::web::tick_timers() > 0
                    || dom_timers_fired
                    || strata_dom::reactive::has_dirty_signals()
                {
                    *needs_rebuild = true;
                    *needs_redraw = true;
                }
                if let Some((
                    explicit_interval,
                    ref mut last_called,
                    ref mut next_deadline_opt,
                    ref mut cb,
                )) = *frame_hook_tick.borrow_mut()
                {
                    let interval = explicit_interval.unwrap_or_else(primary_refresh_interval);
                    let now = std::time::Instant::now();
                    let deadline =
                        *next_deadline_opt.get_or_insert_with(|| *last_called + interval);
                    let vsync_driven = explicit_interval.is_none()
                        && strata_platform::gtk_prev_tick_vsync_presented();
                    let tolerance = if explicit_interval.is_none() {
                        std::time::Duration::from_micros(1_500).min(interval / 3)
                    } else {
                        std::time::Duration::from_micros(600).min(interval / 3)
                    };
                    if vsync_driven || now + tolerance >= deadline {
                        let elapsed = now.saturating_duration_since(*last_called);
                        *last_called = now;
                        let mut next_dl = if vsync_driven {
                            now + interval
                        } else {
                            let mut candidate = deadline + interval;
                            if candidate < now + (interval / 2) {
                                candidate = now + interval;
                            }
                            candidate
                        };
                        if next_dl < now {
                            next_dl = now + interval;
                        }
                        *next_deadline_opt = Some(next_dl);
                        let info = AppFrameInfo {
                            frame_index: rt.frame_count,
                            viewport_width: rt.viewport_width,
                            viewport_height: rt.viewport_height,
                            dpr: rt.dpr,
                            command_count: rt.display_list.commands.len(),
                            dt: elapsed,
                        };
                        match cb(info, rt) {
                            FrameOutcome::Dirty => {
                                *needs_rebuild = true;
                                *needs_redraw = true;
                            }
                            FrameOutcome::RepaintCanvas3D => {
                                rt.mark_viewport_3d_dirty();
                            }
                            FrameOutcome::RepaintCanvas2D => {
                                rt.mark_canvas2d_dirty();
                            }
                            FrameOutcome::RepaintCanvases => {
                                rt.mark_canvas2d_dirty();
                                rt.mark_viewport_3d_dirty();
                            }
                            FrameOutcome::Unchanged => {}
                        }
                    }
                }
                if strata_dom::reactive::has_dirty_signals() {
                    *needs_rebuild = true;
                    *needs_redraw = true;
                }
}

pub(super) fn handle_gtk_double_click<E>(
    rt: &mut AppRuntime,
    event_handler_event: &std::rc::Rc<std::cell::RefCell<E>>,
    allow_maximize: bool,
    button: &strata_platform::MouseButton,
    x: &f32,
    y: &f32,
    needs_rebuild: &mut bool,
) where
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
                let _btn_idx = button.to_button_index();
                if *button == strata_platform::MouseButton::Left && allow_maximize {
                    let region = AppRuntime::hit_test_property(
                        &rt.root_blueprint,
                        &rt.layout_root,
                        *x,
                        *y,
                        "data-app-region",
                    );
                    if region.as_deref() == Some("drag") {
                        rt.cancel_pending_click();
                        #[cfg(target_os = "linux")]
                        {
                            let new_max = strata_platform::gtk_toggle_maximize();
                            let _ = invoke_user_event_hook(
                                &strata_platform::PlatformEvent::WindowMaximized(new_max),
                                rt,
                                &mut *event_handler_event.borrow_mut(),
                            );
                        }
                        *needs_rebuild = true;
                    }
                }
                if rt.dispatch_dblclick(*x, *y) {
                    rt.cancel_pending_click();
                    *needs_rebuild = true;
                }
}

pub(super) fn handle_gtk_mouse_down(
    rt: &mut AppRuntime,
    button: &strata_platform::MouseButton,
    x: &f32,
    y: &f32,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) {
                rt.last_mouse_pos = (*x, *y);
                if rt.dismiss_hover_tooltip_and_repaint() {
                    *needs_redraw = true;
                }
                let btn_idx = button.to_button_index();
                let signals_before = strata_dom::reactive::has_dirty_signals();
                if *button == strata_platform::MouseButton::Left {
                    rt.is_mouse_down = true;
                    if rt.check_scrollbar_thumb_press(*x, *y) {
                        rt.cancel_pending_click();
                        *needs_redraw = true;
                    } else {
                        rt.record_pending_click(btn_idx, *x, *y);
                        rt.begin_window_drag_candidate(*x, *y);
                        let action = rt.dispatch_pointer_down_action_with_button_and_modifiers(
                            *x,
                            *y,
                            btn_idx,
                            strata_platform::gtk_current_modifiers(),
                        );
                        let retained_only = action == PointerDownAction::DomListenerInvoked
                            && !signals_before
                            && !strata_dom::reactive::has_dirty_signals()
                            && rt.target_is_retained_canvas3d(*x, *y);
                        if retained_only {
                            rt.mark_viewport_3d_dirty();
                        } else if action.needs_rebuild() {
                            *needs_rebuild = true;
                        } else if action.needs_redraw() {
                            *needs_redraw = true;
                        }
                        if rt.drain_edit_commands() {
                            *needs_rebuild = true;
                        }
                        if !*needs_rebuild && rt.restyle_for_active_change() {
                            *needs_redraw = true;
                        }
                    }
                } else if *button == strata_platform::MouseButton::Middle {
                    rt.record_pending_click(btn_idx, *x, *y);
                    let action = rt.dispatch_pointer_down_action_with_button_and_modifiers(
                        *x,
                        *y,
                        btn_idx,
                        strata_platform::gtk_current_modifiers(),
                    );
                    let retained_only = action == PointerDownAction::DomListenerInvoked
                        && !signals_before
                        && !strata_dom::reactive::has_dirty_signals()
                        && rt.target_is_retained_canvas3d(*x, *y);
                    if retained_only {
                        rt.mark_viewport_3d_dirty();
                    } else if action.needs_rebuild() {
                        *needs_rebuild = true;
                    } else if action.needs_redraw() {
                        *needs_redraw = true;
                    }
                } else if *button == strata_platform::MouseButton::Right {
                    let action = rt.dispatch_pointer_down_action_with_button_and_modifiers(
                        *x,
                        *y,
                        btn_idx,
                        strata_platform::gtk_current_modifiers(),
                    );
                    let retained_only = action == PointerDownAction::DomListenerInvoked
                        && !signals_before
                        && !strata_dom::reactive::has_dirty_signals()
                        && rt.target_is_retained_canvas3d(*x, *y);
                    if retained_only {
                        rt.mark_viewport_3d_dirty();
                    } else if action.needs_rebuild() {
                        *needs_rebuild = true;
                    } else if action.needs_redraw() {
                        *needs_redraw = true;
                    }
                    if rt.dispatch_context_menu(*x, *y) {
                        *needs_rebuild = true;
                    }
                    if rt.drain_edit_commands() {
                        *needs_rebuild = true;
                    }
                }
}

pub(super) fn handle_gtk_mouse_up(
    rt: &mut AppRuntime,
    button: &strata_platform::MouseButton,
    x: &f32,
    y: &f32,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) {
                rt.last_mouse_pos = (*x, *y);
                let btn_idx = button.to_button_index();
                let was_mouse_down = rt.is_mouse_down;
                if *button == strata_platform::MouseButton::Left {
                    rt.is_mouse_down = false;
                }
                let suppressed_by_drag = rt.is_pointer_drag_suppressing_click();
                if rt.scrollbar_drag.is_some() {
                    rt.scrollbar_drag = None;
                    *needs_redraw = true;
                }
                rt.pending_window_drag = None;
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let was_retained_canvas = rt.target_is_retained_canvas3d(*x, *y);
                let action = rt.dispatch_pointer_up_action_with_button(*x, *y, btn_idx);
                let retained_only = action == PointerUpAction::DomListenerInvoked
                    && !signals_before
                    && !strata_dom::reactive::has_dirty_signals()
                    && was_retained_canvas;
                if retained_only {
                    rt.mark_viewport_3d_dirty();
                } else if action.needs_rebuild() {
                    *needs_rebuild = true;
                } else if action.needs_redraw() {
                    *needs_redraw = true;
                }
                if *button != strata_platform::MouseButton::Right
                    && rt.dispatch_click_on_mouse_up(btn_idx, *x, *y, suppressed_by_drag)
                {
                    *needs_rebuild = true;
                }
                if rt.drain_edit_commands() {
                    *needs_rebuild = true;
                }
                if was_mouse_down && !*needs_rebuild && rt.restyle_for_active_change() {
                    *needs_redraw = true;
                }
}

pub(super) fn handle_gtk_mouse_move<E>(
    rt: &mut AppRuntime,
    event_handler_event: &std::rc::Rc<std::cell::RefCell<E>>,
    x: &f32,
    y: &f32,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) where
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
                rt.last_mouse_pos = (*x, *y);
                rt.mark_pending_click_dragged_if_moved(*x, *y);
                if rt.scrollbar_drag.is_some() {
                    if rt.poll_scrollbar_drag(*x, *y) {
                        *needs_redraw = true;
                    }
                } else {
                    if rt.poll_window_drag(*x, *y) {
                        #[cfg(target_os = "linux")]
                        {
                            let is_max = strata_platform::gtk_is_maximized();
                            let _ = invoke_user_event_hook(
                                &strata_platform::PlatformEvent::WindowMaximized(is_max),
                                rt,
                                &mut *event_handler_event.borrow_mut(),
                            );
                        }
                        *needs_rebuild = true;
                    }
                    // R2: Perform a single shared visual hit-test per MouseMove and share it
                    // across retained-3D checks, PointerMove/MouseMove listeners, hover updates,
                    // and cursor resolution.
                    let hit_start = std::time::Instant::now();
                    let shared_hit = rt.hit_test_visual_path(*x, *y);
                    rt.record_hit_test_time(hit_start.elapsed());

                    let signals_before = strata_dom::reactive::has_dirty_signals();
                    let focus_before = strata_dom::has_pending_focus_commands();
                    let is_retained_canvas =
                        rt.target_is_retained_canvas3d_with_hit(shared_hit.as_deref());
                    let dom_start = std::time::Instant::now();
                    let action =
                        rt.dispatch_pointer_move_action_with_hit(*x, *y, shared_hit.as_deref());
                    rt.record_dom_listener_time(dom_start.elapsed());
                    let signals_changed =
                        !signals_before && strata_dom::reactive::has_dirty_signals();
                    let focus_changed =
                        !focus_before && strata_dom::has_pending_focus_commands();
                    let dynamic_changed = rt.sync_dynamic_text();
                    let no_signals =
                        !signals_before && !strata_dom::reactive::has_dirty_signals();
                    let is_dom_invoked = action == PointerMoveAction::DomListenerInvoked;
                    let retained_3d = is_dom_invoked && no_signals && is_retained_canvas;
                    let retained_2d =
                        is_dom_invoked && no_signals && strata_dom::has_canvas2d_dirty();
                    if retained_3d || retained_2d {
                        if retained_3d {
                            rt.mark_viewport_3d_dirty();
                        }
                        if retained_2d {
                            rt.mark_canvas2d_dirty();
                        }
                    } else if is_dom_invoked {
                        // R1: Only rebuild when reactive signals, focus/caret, or dynamic text
                        // actually mutated inside the listener — never merely because a no-op
                        // onmousemove/onpointermove handler existed and returned.
                        if signals_changed || focus_changed || dynamic_changed {
                            *needs_rebuild = true;
                        } else if rt.poll_retained_3d_dirty() {
                            rt.mark_viewport_3d_dirty();
                        }
                    } else if action.needs_rebuild() {
                        *needs_rebuild = true;
                    } else if action.needs_redraw() {
                        *needs_redraw = true;
                    }
                    let hover_changed = rt.update_hover_with_hit(*x, *y, shared_hit.clone());
                    if strata_dom::reactive::has_dirty_signals() {
                        *needs_rebuild = true;
                        *needs_redraw = true;
                    } else if hover_changed {
                        if rt.hover_is_paint_only() {
                            *needs_redraw = true;
                        } else {
                            *needs_rebuild = true;
                        }
                    }
                    let cur = super::super::platforms::resolved_cursor_at_with_hit(
                        rt,
                        *x,
                        *y,
                        shared_hit.as_deref(),
                    );
                    rt.current_cursor = cur;
                    strata_platform::gtk_set_cursor(cur);
                }
}
