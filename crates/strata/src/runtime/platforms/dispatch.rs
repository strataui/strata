use super::super::*;
use super::{resolved_cursor_at, resolved_cursor_at_with_hit};

#[inline]
fn try_retained_canvas3d_redraw_only(
    runtime: &mut AppRuntime,
    x: f32,
    y: f32,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) {
    if runtime.target_is_retained_canvas3d(x, y) && !strata_dom::reactive::has_dirty_signals() {
        runtime.mark_viewport_3d_dirty();
        *needs_redraw = true;
    } else {
        *needs_rebuild = true;
    }
}

/// Dispatches a native platform event into the AppRuntime, updating geometry, focus, input, and styling.
/// Returns `(needs_rebuild, needs_redraw, should_exit)`.
pub fn dispatch_native_platform_event<E>(
    event: &strata_platform::PlatformEvent,
    runtime: &mut AppRuntime,
    compositor: &mut SwapchainCompositor,
    presenter: &mut SoftwareSurfacePresenter,
    event_handler: &mut E,
) -> (bool, bool, bool)
where
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool,
{
    let mut needs_rebuild = false;
    let mut needs_redraw = false;
    let mut should_exit = false;

    runtime.sync_modifiers_from_event(event);

    if event_handler(event, runtime) {
        needs_rebuild = true;
    }

    match event {
        strata_platform::PlatformEvent::WindowCloseRequested => {
            should_exit = true;
        }
        strata_platform::PlatformEvent::WindowResized {
            width: w,
            height: h,
        } => {
            let wf = (*w).max(1) as f32;
            let hf = (*h).max(1) as f32;
            compositor.resize(*w, *h, runtime.dpr);
            let _ = presenter.resize(*w, *h);
            let size_changed = (runtime.viewport_width - wf).abs() > 0.01
                || (runtime.viewport_height - hf).abs() > 0.01;
            runtime.viewport_width = wf;
            runtime.viewport_height = hf;
            if size_changed {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                runtime.unapply_scroll_offsets();
                runtime.layout_root.compute_layout(wf, hf);
                AppRuntime::sync_layout_to_ir(&runtime.layout_root, &mut runtime.ir_graph);
                runtime.apply_viewport_clamps();
                runtime.apply_scroll_offsets();
                runtime
                    .spatial_index
                    .rebuild(&runtime.root_blueprint, &runtime.layout_root);
                let resize_fired = runtime.dispatch_resize_observers();
                if resize_fired || (!signals_before && strata_dom::reactive::has_dirty_signals()) {
                    needs_rebuild = true;
                }
                runtime.mark_paint_dirty();
            }
            needs_redraw = true;
        }
        strata_platform::PlatformEvent::ScaleFactorChanged { scale_factor } => {
            compositor.resize(
                runtime.viewport_width as u32,
                runtime.viewport_height as u32,
                *scale_factor,
            );
            runtime.dpr = *scale_factor;
            needs_redraw = true;
        }
        strata_platform::PlatformEvent::Scroll {
            delta_x,
            delta_y,
            is_momentum,
        } => {
            let (px, py) = runtime.last_mouse_pos;
            let (wheel_handled, scroll_changed) = runtime.dispatch_scroll_input(
                px,
                py,
                *delta_x,
                *delta_y,
                *is_momentum,
                false,
                std::time::Duration::from_millis(16),
            );
            if wheel_handled {
                try_retained_canvas3d_redraw_only(
                    runtime,
                    px,
                    py,
                    &mut needs_rebuild,
                    &mut needs_redraw,
                );
            }
            if runtime.dismiss_hover_tooltip_and_repaint() {
                needs_redraw = true;
            }
            if scroll_changed {
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::AnimationTick => {
            let scroll_changed = runtime.poll_smooth_scroll();
            let anim_changed = runtime.poll_animations();
            let caret_changed = runtime.poll_caret_blink();
            let tooltip_changed = runtime.poll_hover_tooltip();
            let dom_timers_fired = runtime.poll_dom_timers();
            #[cfg(feature = "mcp")]
            let mcp_changed = if let Some(ref mut c) = runtime.mcp_cursor {
                c.poll_tick()
            } else {
                false
            };
            #[cfg(not(feature = "mcp"))]
            let mcp_changed = false;
            if scroll_changed || anim_changed || caret_changed || tooltip_changed || mcp_changed {
                needs_redraw = true;
            }
            if dom_timers_fired || strata_dom::reactive::has_dirty_signals() {
                needs_rebuild = true;
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::DoubleClick { button, x, y } => {
            let _btn_idx = button.to_button_index();
            if *button == strata_platform::MouseButton::Left {
                let region = AppRuntime::hit_test_property(
                    &runtime.root_blueprint,
                    &runtime.layout_root,
                    *x,
                    *y,
                    "data-app-region",
                );
                if region.as_deref() == Some("drag") {
                    runtime.cancel_pending_click();
                    needs_rebuild = true;
                }
            }
            if runtime.dispatch_dblclick(*x, *y) {
                runtime.cancel_pending_click();
                needs_rebuild = true;
            }
        }
        strata_platform::PlatformEvent::MouseDown { button, x, y } => {
            handle_native_mouse_down(
                runtime,
                *button,
                *x,
                *y,
                &mut needs_rebuild,
                &mut needs_redraw,
            );
        }
        strata_platform::PlatformEvent::MouseUp { button, x, y } => {
            handle_native_mouse_up(
                runtime,
                *button,
                *x,
                *y,
                &mut needs_rebuild,
                &mut needs_redraw,
            );
        }
        strata_platform::PlatformEvent::MouseMove { x, y } => {
            handle_native_mouse_move(runtime, *x, *y, &mut needs_rebuild, &mut needs_redraw);
        }
        strata_platform::PlatformEvent::CursorLeft => {
            if !runtime.has_active_pointer_capture_or_drag() {
                runtime.is_mouse_down = false;
            }
            runtime.cancel_pending_click();
            let dom_override = strata_dom::hooks::current_cursor();
            runtime.current_cursor = if dom_override != strata_dom::hooks::CursorIcon::Default
                || runtime.pointer_capture_target.is_some()
            {
                resolved_cursor_at(runtime, runtime.last_mouse_pos.0, runtime.last_mouse_pos.1)
            } else {
                strata_platform::window::CursorIcon::Default
            };
            if runtime.clear_hover() {
                if runtime.hover_is_paint_only() {
                    needs_redraw = true;
                } else {
                    needs_rebuild = true;
                }
            }
        }
        strata_platform::PlatformEvent::WindowFocused(false) => {
            let signals_before = strata_dom::reactive::has_dirty_signals();
            let cancelled = runtime.cancel_active_pointer_gesture("window_blur");
            runtime.current_cursor =
                resolved_cursor_at(runtime, runtime.last_mouse_pos.0, runtime.last_mouse_pos.1);
            if !signals_before && strata_dom::reactive::has_dirty_signals() {
                needs_rebuild = true;
                needs_redraw = true;
            } else if cancelled {
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::PointerCancel => {
            let signals_before = strata_dom::reactive::has_dirty_signals();
            let cancelled = runtime.cancel_active_pointer_gesture("grab_broken");
            runtime.current_cursor =
                resolved_cursor_at(runtime, runtime.last_mouse_pos.0, runtime.last_mouse_pos.1);
            if !signals_before && strata_dom::reactive::has_dirty_signals() {
                needs_rebuild = true;
                needs_redraw = true;
            } else if cancelled {
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::Touch {
            touch_id,
            phase: strata_platform::TouchPhase::Cancelled,
            x,
            y,
        } => {
            let signals_before = strata_dom::reactive::has_dirty_signals();
            let cancelled = runtime.dispatch_pointer_cancel_with_meta(
                *x,
                *y,
                *touch_id as i32,
                "touch",
                0,
                "touch_cancelled",
            );
            runtime.current_cursor = resolved_cursor_at(runtime, *x, *y);
            if !signals_before && strata_dom::reactive::has_dirty_signals() {
                needs_rebuild = true;
                needs_redraw = true;
            } else if cancelled {
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::KeyDown { .. }
        | strata_platform::PlatformEvent::KeyUp { .. }
        | strata_platform::PlatformEvent::ReceivedCharacter(_)
        | strata_platform::PlatformEvent::ImePreedit { .. }
        | strata_platform::PlatformEvent::ImeCommit(_) => {
            if matches!(event, strata_platform::PlatformEvent::KeyDown { .. })
                && runtime.dismiss_hover_tooltip_and_repaint()
            {
                needs_redraw = true;
            }
            let res = runtime.dispatch_key_event(event);
            if res.needs_rebuild() {
                needs_rebuild = true;
            } else if res.needs_redraw() {
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::WindowMaximized(_) => {
            needs_rebuild = true;
            needs_redraw = true;
        }
        strata_platform::PlatformEvent::FileDragOver { x, y } => {
            if runtime.dispatch_file_drag_over(*x, *y) {
                needs_rebuild = true;
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::FileDragLeave => {
            if runtime.dispatch_file_drag_leave() {
                needs_rebuild = true;
                needs_redraw = true;
            }
        }
        strata_platform::PlatformEvent::FileDrop(paths) => {
            if runtime.dismiss_hover_tooltip_and_repaint() {
                needs_redraw = true;
            }
            if runtime.dispatch_file_drop(paths.clone()) {
                needs_rebuild = true;
                needs_redraw = true;
            }
        }
        _ => {}
    }

    (needs_rebuild, needs_redraw, should_exit)
}

fn handle_native_mouse_down(
    runtime: &mut AppRuntime,
    button: strata_platform::MouseButton,
    x: f32,
    y: f32,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) {
    runtime.last_mouse_pos = (x, y);
    if runtime.dismiss_hover_tooltip_and_repaint() {
        *needs_redraw = true;
    }
    let btn_idx = button.to_button_index();
    let mods = runtime.live_modifiers();
    if button == strata_platform::MouseButton::Left {
        runtime.is_mouse_down = true;
        if runtime.check_scrollbar_thumb_press(x, y) {
            runtime.cancel_pending_click();
            *needs_redraw = true;
        } else {
            runtime.record_pending_click(btn_idx, x, y);
            runtime.begin_window_drag_candidate(x, y);
            let action =
                runtime.dispatch_pointer_down_action_with_button_and_modifiers(x, y, btn_idx, mods);
            if action.needs_rebuild() {
                try_retained_canvas3d_redraw_only(runtime, x, y, needs_rebuild, needs_redraw);
            } else if action.needs_redraw() {
                *needs_redraw = true;
            }
            if runtime.drain_edit_commands() {
                *needs_rebuild = true;
            }
            if !*needs_rebuild && runtime.restyle_for_active_change() {
                *needs_redraw = true;
            }
        }
    } else if button == strata_platform::MouseButton::Middle {
        runtime.record_pending_click(btn_idx, x, y);
        let action =
            runtime.dispatch_pointer_down_action_with_button_and_modifiers(x, y, btn_idx, mods);
        if action.needs_rebuild() {
            try_retained_canvas3d_redraw_only(runtime, x, y, needs_rebuild, needs_redraw);
        } else if action.needs_redraw() {
            *needs_redraw = true;
        }
    } else if button == strata_platform::MouseButton::Right {
        let action =
            runtime.dispatch_pointer_down_action_with_button_and_modifiers(x, y, btn_idx, mods);
        if action.needs_rebuild() {
            try_retained_canvas3d_redraw_only(runtime, x, y, needs_rebuild, needs_redraw);
        } else if action.needs_redraw() {
            *needs_redraw = true;
        }
        if runtime.dispatch_context_menu(x, y) {
            *needs_rebuild = true;
        }
        if runtime.drain_edit_commands() {
            *needs_rebuild = true;
        }
    }
    runtime.current_cursor = resolved_cursor_at(runtime, x, y);
}

fn handle_native_mouse_up(
    runtime: &mut AppRuntime,
    button: strata_platform::MouseButton,
    x: f32,
    y: f32,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) {
    runtime.last_mouse_pos = (x, y);
    let btn_idx = button.to_button_index();
    let was_mouse_down = runtime.is_mouse_down;
    if button == strata_platform::MouseButton::Left {
        runtime.is_mouse_down = false;
    }
    let suppressed_by_drag = runtime.is_pointer_drag_suppressing_click();
    if runtime.scrollbar_drag.is_some() {
        runtime.scrollbar_drag = None;
        *needs_redraw = true;
    }
    runtime.pending_window_drag = None;
    let was_retained_canvas = runtime.target_is_retained_canvas3d(x, y);
    let action = runtime.dispatch_pointer_up_action_with_button(x, y, btn_idx);
    if action.needs_rebuild() {
        if was_retained_canvas && !strata_dom::reactive::has_dirty_signals() {
            runtime.mark_viewport_3d_dirty();
            *needs_redraw = true;
        } else {
            *needs_rebuild = true;
        }
    } else if action.needs_redraw() {
        *needs_redraw = true;
    }
    if button != strata_platform::MouseButton::Right
        && runtime.dispatch_click_on_mouse_up(btn_idx, x, y, suppressed_by_drag)
    {
        *needs_rebuild = true;
    }
    if runtime.drain_edit_commands() {
        *needs_rebuild = true;
    }
    if was_mouse_down && !*needs_rebuild && runtime.restyle_for_active_change() {
        *needs_redraw = true;
    }
    runtime.current_cursor = resolved_cursor_at(runtime, x, y);
}

fn handle_native_mouse_move(
    runtime: &mut AppRuntime,
    x: f32,
    y: f32,
    needs_rebuild: &mut bool,
    needs_redraw: &mut bool,
) {
    runtime.last_mouse_pos = (x, y);
    runtime.mark_pending_click_dragged_if_moved(x, y);
    if runtime.scrollbar_drag.is_some() {
        if runtime.poll_scrollbar_drag(x, y) {
            *needs_redraw = true;
        }
    } else {
        if runtime.poll_window_drag(x, y) {
            *needs_rebuild = true;
        }
        let hit_start = std::time::Instant::now();
        let shared_hit = runtime.hit_test_visual_path(x, y);
        runtime.record_hit_test_time(hit_start.elapsed());
        let is_retained_canvas =
            runtime.target_is_retained_canvas3d_with_hit(shared_hit.as_deref());
        let signals_before = strata_dom::reactive::has_dirty_signals();
        let focus_before = strata_dom::has_pending_focus_commands();
        let dom_start = std::time::Instant::now();
        let action = runtime.dispatch_pointer_move_action_with_hit(x, y, shared_hit.as_deref());
        runtime.record_dom_listener_time(dom_start.elapsed());
        let signals_changed = !signals_before && strata_dom::reactive::has_dirty_signals();
        let focus_changed = !focus_before && strata_dom::has_pending_focus_commands();
        let dynamic_changed = runtime.sync_dynamic_text();
        let is_dom_invoked = action == PointerMoveAction::DomListenerInvoked;
        if is_dom_invoked {
            if !signals_changed && is_retained_canvas {
                runtime.mark_viewport_3d_dirty();
                *needs_redraw = true;
            } else if !signals_changed && strata_dom::has_canvas2d_dirty() {
                runtime.mark_canvas2d_dirty();
                *needs_redraw = true;
            } else if signals_changed || focus_changed || dynamic_changed {
                *needs_rebuild = true;
            } else if runtime.poll_retained_3d_dirty() {
                runtime.mark_viewport_3d_dirty();
                *needs_redraw = true;
            }
        } else if action.needs_rebuild() {
            *needs_rebuild = true;
        } else if action.needs_redraw() {
            *needs_redraw = true;
        }
        if runtime.update_hover_with_hit(x, y, shared_hit.clone()) {
            if strata_dom::reactive::has_dirty_signals() {
                *needs_rebuild = true;
                *needs_redraw = true;
            } else if runtime.hover_is_paint_only() {
                *needs_redraw = true;
            } else {
                *needs_rebuild = true;
            }
        }
        runtime.current_cursor =
            resolved_cursor_at_with_hit(runtime, x, y, shared_hit.as_deref());
    }
}
