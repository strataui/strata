use super::super::*;
use super::gtk::FrameHookState;
use super::gtk_input::{
    handle_gtk_animation_tick, handle_gtk_double_click, handle_gtk_mouse_down,
    handle_gtk_mouse_move, handle_gtk_mouse_up, handle_gtk_resize, handle_gtk_scroll,
};
use super::invoke_user_event_hook;

pub(super) fn build_gtk_on_event_inner<F, E>(
    runtime_event: std::rc::Rc<std::cell::RefCell<AppRuntime>>,
    root_fn_event: std::rc::Rc<std::cell::RefCell<F>>,
    event_handler_event: std::rc::Rc<std::cell::RefCell<E>>,
    frame_hook_tick: FrameHookState,
    #[cfg(feature = "hot-reload")] hmr_event: std::rc::Rc<
        std::cell::RefCell<Option<HmrRuntimeController>>,
    >,
    is_primary: bool,
    allow_maximize: bool,
) -> Box<dyn FnMut(&strata_platform::PlatformEvent) -> (bool, bool)>
where
    F: FnMut() -> View + 'static,
    E: FnMut(&strata_platform::PlatformEvent, &mut AppRuntime) -> bool + 'static,
{
    let on_event_inner = move |event: &strata_platform::PlatformEvent| -> (bool, bool) {
        let mut needs_rebuild = false;
        let mut needs_redraw = false;
        // Drain pending HMR commands before input dispatch so hot-swaps take effect immediately.
        #[cfg(feature = "hot-reload")]
        {
            if let Some(ref mut hmr) = *hmr_event.borrow_mut() {
                let mut rt = runtime_event.borrow_mut();
                if let Some(outcome) = hmr.poll_and_apply(&mut rt) {
                    if outcome.ok {
                        needs_redraw = true;
                    }
                }
                if hmr.shutdown_requested() {
                    strata_platform::gtk_close();
                    return (false, false);
                }
                if hmr.take_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                }
            }
        }
        // Drain pending MCP requests BEFORE starting `input_dispatch_us` timing so MCP
        // bridge/IPC overhead never pollutes frame input dispatch telemetry, while still
        // routing every synthetic MCP input event through the host application's event hook.
        #[cfg(feature = "mcp")]
        if is_primary {
            let mut rt = runtime_event.borrow_mut();
            let mcp_outcome = crate::mcp_bridge::drain_and_execute_mcp_requests_with_hook(
                &mut rt,
                |mcp_ev, rt_ref| {
                    invoke_user_event_hook(mcp_ev, rt_ref, &mut *event_handler_event.borrow_mut())
                },
            );
            if mcp_outcome.needs_rebuild {
                needs_rebuild = true;
            }
            if mcp_outcome.needs_redraw {
                needs_redraw = true;
            }
        }
        let input_start = std::time::Instant::now();
        {
            let mut rt = runtime_event.borrow_mut();
            #[cfg(feature = "devtools")]
            if let Some(ref mut dt) = rt.devtools {
                if strata_devtools::DevToolsEventInterceptor::intercept(&mut dt.hud, event) {
                    rt.record_input_dispatch_time(input_start.elapsed());
                    rt.mark_paint_dirty();
                    return (true, true);
                }
            }
            let hook_signals_before = strata_dom::reactive::has_dirty_signals();
            if invoke_user_event_hook(event, &mut rt, &mut *event_handler_event.borrow_mut())
                || (!hook_signals_before && strata_dom::reactive::has_dirty_signals())
            {
                needs_rebuild = true;
                needs_redraw = true;
            }
            if matches!(event, strata_platform::PlatformEvent::RedrawRequested)
                && strata_dom::reactive::has_dirty_signals()
            {
                // Another window (or a posted redraw) dirtied shared reactive signals.
                needs_rebuild = true;
                needs_redraw = true;
            }
            if let strata_platform::PlatformEvent::WindowResized { width, height } = event {
                handle_gtk_resize(&mut rt, width, height, &mut needs_rebuild, &mut needs_redraw);
            }
            if let strata_platform::PlatformEvent::Scroll {
                delta_x,
                delta_y,
                is_momentum,
            } = event
            {
                handle_gtk_scroll(
                    &mut rt,
                    delta_x,
                    delta_y,
                    is_momentum,
                    &mut needs_rebuild,
                    &mut needs_redraw,
                );
            }
            if let strata_platform::PlatformEvent::AnimationTick = event {
                handle_gtk_animation_tick(
                    &mut rt,
                    &frame_hook_tick,
                    &mut needs_rebuild,
                    &mut needs_redraw,
                );
            }
            if let strata_platform::PlatformEvent::DoubleClick { button, x, y } = event {
                handle_gtk_double_click(
                    &mut rt,
                    &event_handler_event,
                    allow_maximize,
                    button,
                    x,
                    y,
                    &mut needs_rebuild,
                );
            }
            if let strata_platform::PlatformEvent::MouseDown { x, y, button } = event {
                handle_gtk_mouse_down(
                    &mut rt,
                    button,
                    x,
                    y,
                    &mut needs_rebuild,
                    &mut needs_redraw,
                );
            }
            if let strata_platform::PlatformEvent::MouseUp { x, y, button } = event {
                handle_gtk_mouse_up(
                    &mut rt,
                    button,
                    x,
                    y,
                    &mut needs_rebuild,
                    &mut needs_redraw,
                );
            }
            if let strata_platform::PlatformEvent::MouseMove { x, y } = event {
                handle_gtk_mouse_move(
                    &mut rt,
                    &event_handler_event,
                    x,
                    y,
                    &mut needs_rebuild,
                    &mut needs_redraw,
                );
            }
            if matches!(event, strata_platform::PlatformEvent::CursorLeft) {
                if !rt.has_active_pointer_capture_or_drag() {
                    rt.is_mouse_down = false;
                }
                rt.cancel_pending_click();
                let dom_override = strata_dom::hooks::current_cursor();
                let left_cur = if dom_override != strata_dom::hooks::CursorIcon::Default
                    || rt.pointer_capture_target.is_some()
                {
                    super::super::platforms::resolved_cursor_at(
                        &rt,
                        rt.last_mouse_pos.0,
                        rt.last_mouse_pos.1,
                    )
                } else {
                    strata_platform::window::CursorIcon::Default
                };
                rt.current_cursor = left_cur;
                strata_platform::gtk_set_cursor(left_cur);
                let hover_cleared = rt.clear_hover();
                if strata_dom::reactive::has_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                } else if hover_cleared {
                    if rt.hover_is_paint_only() {
                        needs_redraw = true;
                    } else {
                        needs_rebuild = true;
                    }
                }
            }
            if matches!(event, strata_platform::PlatformEvent::WindowFocused(false)) {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let cancelled = rt.cancel_active_pointer_gesture("window_blur");
                if !signals_before && strata_dom::reactive::has_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                } else if cancelled {
                    needs_redraw = true;
                }
            }
            if matches!(event, strata_platform::PlatformEvent::PointerCancel) {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let cancelled = rt.cancel_active_pointer_gesture("grab_broken");
                if !signals_before && strata_dom::reactive::has_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                } else if cancelled {
                    needs_redraw = true;
                }
            }
            if let strata_platform::PlatformEvent::Touch {
                touch_id,
                phase: strata_platform::TouchPhase::Cancelled,
                x,
                y,
            } = event
            {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let cancelled = rt.dispatch_pointer_cancel_with_meta(
                    *x,
                    *y,
                    *touch_id as i32,
                    "touch",
                    0,
                    "touch_cancelled",
                );
                if !signals_before && strata_dom::reactive::has_dirty_signals() {
                    needs_rebuild = true;
                    needs_redraw = true;
                } else if cancelled {
                    needs_redraw = true;
                }
            }
            if matches!(
                event,
                strata_platform::PlatformEvent::KeyDown { .. }
                    | strata_platform::PlatformEvent::KeyUp { .. }
                    | strata_platform::PlatformEvent::ReceivedCharacter(_)
                    | strata_platform::PlatformEvent::ImePreedit { .. }
                    | strata_platform::PlatformEvent::ImeCommit(_)
            ) {
                if matches!(event, strata_platform::PlatformEvent::KeyDown { .. })
                    && rt.dismiss_hover_tooltip_and_repaint()
                {
                    needs_redraw = true;
                }
                let res = rt.dispatch_key_event(event);
                if res.needs_rebuild() {
                    needs_rebuild = true;
                } else if res.needs_redraw() {
                    needs_redraw = true;
                }
            }
            if let strata_platform::PlatformEvent::FileDragOver { x, y } = event {
                if rt.dispatch_file_drag_over(*x, *y) {
                    needs_rebuild = true;
                }
            }
            if matches!(event, strata_platform::PlatformEvent::FileDragLeave)
                && rt.dispatch_file_drag_leave()
            {
                needs_rebuild = true;
            }
            if let strata_platform::PlatformEvent::FileDrop(paths) = event {
                if rt.dismiss_hover_tooltip_and_repaint() {
                    needs_redraw = true;
                }
                if rt.dispatch_file_drop(paths.clone()) {
                    needs_rebuild = true;
                }
            }
        }


        if !needs_rebuild
            && strata_dom::has_pending_focus_commands()
            && runtime_event.borrow_mut().flush_pending_focus_commands()
        {
            needs_redraw = true;
        }

        if perf_logging_enabled() && needs_rebuild {
            eprintln!("[perf] rebuild_trigger: {:?}", event);
        }

        // React / browser-style automatic batching for high-frequency pointer/wheel input:
        // Raw MouseMove and Scroll bursts (500–1000 Hz) update state/dirty flags immediately
        // but defer DOM reconciliation, Canvas2D/3D repaints, and GTK queue_draw() to the next
        // VSync AnimationTick (or discrete event) so high-polling-rate mice never starve the
        // frame clock with synchronous off-VSync presents.
        let is_high_freq_pointer_event = matches!(
            event,
            strata_platform::PlatformEvent::MouseMove { .. }
                | strata_platform::PlatformEvent::Scroll { .. }
        );
        if is_high_freq_pointer_event {
            let mut rt = runtime_event.borrow_mut();
            if needs_rebuild {
                rt.mark_deferred_rebuild();
            }
            if needs_redraw {
                rt.mark_deferred_redraw();
            }
            rt.record_input_dispatch_time(input_start.elapsed());
            return (false, false);
        }

        {
            let (deferred_rebuild, deferred_redraw) =
                runtime_event.borrow_mut().take_deferred_commit();
            needs_rebuild |= deferred_rebuild;
            needs_redraw |= deferred_redraw;
        }

        let retained_3d_dirty =
            !needs_rebuild && !needs_redraw && runtime_event.borrow().poll_retained_3d_dirty();
        let canvas_2d_dirty =
            !needs_rebuild && !needs_redraw && runtime_event.borrow().poll_canvas2d_dirty();

        let refresh_pointer_cursor = |rt: &mut AppRuntime| {
            let (px, py) = rt.last_mouse_pos;
            let cur = super::super::platforms::resolved_cursor_at(rt, px, py);
            rt.current_cursor = cur;
            strata_platform::gtk_set_cursor(cur);
        };

        {
            runtime_event
                .borrow_mut()
                .record_input_dispatch_time(input_start.elapsed());
        }

        if needs_rebuild {
            #[cfg(target_os = "linux")]
            if strata_platform::gtk_is_closing() {
                return (false, false);
            }
            let sig_start = std::time::Instant::now();
            let dirty_sig_names = strata_dom::reactive::peek_dirty_signal_names();
            if !dirty_sig_names.is_empty() && strata_platform::gtk_live_window_count() > 1 {
                // The reactive dirty set is process-wide and drained by the window that
                // rebuilds first; wake every other window so it re-renders its own view too.
                strata_platform::gtk_notify_all_windows_dirty();
            }
            let reason = if !dirty_sig_names.is_empty() {
                RebuildReason::SignalWrite(dirty_sig_names.join(", "))
            } else {
                RebuildReason::PlatformEvent(format!("{:?}", event))
            };
            if runtime_event.borrow_mut().sync_dynamic_text() {
                let _ = strata_dom::reactive::take_dirty_signals();
                let sig_dur = sig_start.elapsed();
                {
                    let mut rt = runtime_event.borrow_mut();
                    rt.record_signal_drain_time(sig_dur);
                    rt.set_rebuild_reason(reason);
                }
                if !matches!(event, strata_platform::PlatformEvent::CursorLeft) {
                    refresh_pointer_cursor(&mut runtime_event.borrow_mut());
                }
                (true, true)
            } else {
                let _ = strata_dom::reactive::take_dirty_signals();
                let sig_dur = sig_start.elapsed();
                let view_start = std::time::Instant::now();
                #[cfg(feature = "hot-reload")]
                let hot_view = hmr_event
                    .borrow()
                    .as_ref()
                    .and_then(|h| h.render_active_view());
                #[cfg(not(feature = "hot-reload"))]
                let hot_view: Option<View> = None;
                let new_view = match hot_view {
                    Some(v) => v,
                    None => {
                        strata_dom::with_root_component_scope(|| (root_fn_event.borrow_mut())())
                    }
                };
                let view_dur = view_start.elapsed();
                {
                    let mut rt = runtime_event.borrow_mut();
                    rt.record_signal_drain_time(sig_dur);
                    rt.record_view_render_time(view_dur);
                    rt.set_rebuild_reason(reason);
                    rt.update_view(new_view);
                }
                if strata_dom::reactive::has_dirty_signals() {
                    let _ = strata_dom::reactive::take_dirty_signals();
                    #[cfg(feature = "hot-reload")]
                    let follow_hot = hmr_event
                        .borrow()
                        .as_ref()
                        .and_then(|h| h.render_active_view());
                    #[cfg(not(feature = "hot-reload"))]
                    let follow_hot: Option<View> = None;
                    let follow_view = match follow_hot {
                        Some(v) => v,
                        None => {
                            strata_dom::with_root_component_scope(|| (root_fn_event.borrow_mut())())
                        }
                    };
                    runtime_event.borrow_mut().update_view(follow_view);
                }
                let mut rt = runtime_event.borrow_mut();
                if !matches!(event, strata_platform::PlatformEvent::CursorLeft) {
                    refresh_pointer_cursor(&mut rt);
                }
                (true, true)
            }
        } else if needs_redraw {
            #[cfg(target_os = "linux")]
            if strata_platform::gtk_is_closing() {
                return (false, false);
            }
            if matches!(
                event,
                strata_platform::PlatformEvent::MouseDown { .. }
                    | strata_platform::PlatformEvent::MouseUp { .. }
                    | strata_platform::PlatformEvent::WindowFocused(false)
                    | strata_platform::PlatformEvent::PointerCancel
                    | strata_platform::PlatformEvent::Touch {
                        phase: strata_platform::TouchPhase::Cancelled,
                        ..
                    }
            ) {
                refresh_pointer_cursor(&mut runtime_event.borrow_mut());
            }
            (true, true)
        } else if canvas_2d_dirty || retained_3d_dirty {
            #[cfg(target_os = "linux")]
            if strata_platform::gtk_is_closing() {
                return (false, false);
            }
            {
                let mut rt = runtime_event.borrow_mut();
                if canvas_2d_dirty {
                    let _ = rt.repaint_canvas2d_in_place();
                }
                let reason = match (canvas_2d_dirty, retained_3d_dirty) {
                    (true, true) => RebuildReason::RepaintCanvases,
                    (true, false) => RebuildReason::RepaintCanvas2D,
                    (false, true) => RebuildReason::RepaintCanvas3D,
                    (false, false) => unreachable!(),
                };
                rt.set_rebuild_reason(reason);
            }
            if matches!(
                event,
                strata_platform::PlatformEvent::MouseDown { .. }
                    | strata_platform::PlatformEvent::MouseUp { .. }
                    | strata_platform::PlatformEvent::WindowFocused(false)
                    | strata_platform::PlatformEvent::PointerCancel
                    | strata_platform::PlatformEvent::Touch {
                        phase: strata_platform::TouchPhase::Cancelled,
                        ..
                    }
            ) {
                refresh_pointer_cursor(&mut runtime_event.borrow_mut());
            }
            (true, false)
        } else {
            if matches!(
                event,
                strata_platform::PlatformEvent::MouseDown { .. }
                    | strata_platform::PlatformEvent::MouseUp { .. }
                    | strata_platform::PlatformEvent::WindowFocused(false)
                    | strata_platform::PlatformEvent::PointerCancel
                    | strata_platform::PlatformEvent::Touch {
                        phase: strata_platform::TouchPhase::Cancelled,
                        ..
                    }
            ) {
                refresh_pointer_cursor(&mut runtime_event.borrow_mut());
            }
            (false, false)
        }
    };
    Box::new(on_event_inner)
}
