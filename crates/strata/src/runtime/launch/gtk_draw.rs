use super::super::*;
use super::{primary_refresh_interval, should_log_slow_frame};

pub(super) fn build_gtk_on_draw<F>(
    runtime: std::rc::Rc<std::cell::RefCell<AppRuntime>>,
    root_fn_rc: std::rc::Rc<std::cell::RefCell<F>>,
    #[cfg(feature = "hot-reload")] hmr_ctrl: std::rc::Rc<
        std::cell::RefCell<Option<HmrRuntimeController>>,
    >,
    last_presented_dl_gen: std::rc::Rc<std::cell::Cell<u64>>,
    is_primary: bool,
    transparent_bg: bool,
) -> impl FnMut(f32, f32, &strata_platform::cairo::Context) + 'static
where
    F: FnMut() -> View + 'static,
{
    let on_draw = move |width: f32, height: f32, cr: &strata_platform::cairo::Context| {
        let mut resize_fired = false;
        {
            let mut rt = runtime.borrow_mut();
            let size_changed = (rt.viewport_width - width).abs() > 0.01
                || (rt.viewport_height - height).abs() > 0.01;
            rt.viewport_width = width;
            rt.viewport_height = height;
            if size_changed {
                #[cfg(feature = "devtools")]
                if let Some(ref mut dt) = rt.devtools {
                    dt.hud.update_bounds(width, height);
                }
                {
                    let rt = &mut *rt;
                    rt.unapply_scroll_offsets();
                    let layout_start = std::time::Instant::now();
                    rt.layout_root.compute_layout(width, height);
                    rt.frame_profile.layout += layout_start.elapsed();
                    rt.layout_computations += 1;
                    AppRuntime::sync_layout_to_ir(&rt.layout_root, &mut rt.ir_graph);
                    rt.apply_viewport_clamps();
                    rt.apply_scroll_offsets();
                    rt.spatial_index
                        .rebuild(&rt.root_blueprint, &rt.layout_root);
                }
                resize_fired = rt.dispatch_resize_observers();
                rt.mark_paint_dirty();
            }
        }
        if resize_fired {
            let sig_start = std::time::Instant::now();
            let _ = strata_dom::reactive::take_dirty_signals();
            let sig_dur = sig_start.elapsed();
            let mut rt = runtime.borrow_mut();
            rt.record_signal_drain_time(sig_dur);
            #[cfg(feature = "hot-reload")]
            let hot_view = hmr_ctrl
                .borrow()
                .as_ref()
                .and_then(|h| h.render_active_view());
            #[cfg(not(feature = "hot-reload"))]
            let hot_view: Option<View> = None;
            match hot_view {
                Some(v) => rt.update_view(v),
                None => rt.update_root(|| (root_fn_rc.borrow_mut())()),
            }
        }
        let mut rt = runtime.borrow_mut();
        // Repaints with no state change (expose, focus) reuse the compiled list.
        let dl_recompiled = rt.compile_display_list_if_dirty();
        #[cfg(feature = "devtools")]
        {
            let rt_mut = &mut *rt;
            if let Some(ref dt) = rt_mut.devtools {
                if dt.hud.state.is_visible {
                    dt.render_hud_overlay(&mut rt_mut.display_list);
                }
            }
        }
        let dl_gen = rt.display_list_generation();
        let dl_changed = dl_recompiled || dl_gen != last_presented_dl_gen.get();
        #[cfg(feature = "mcp")]
        let mcp_overlay_active = rt
            .mcp_cursor
            .as_ref()
            .is_some_and(|c| c.fade_opacity > 0.001);
        #[cfg(not(feature = "mcp"))]
        let mcp_overlay_active = false;
        let overlay_dirty = dl_changed || resize_fired || mcp_overlay_active;
        let overlay_damage = if overlay_dirty {
            rt.take_pending_overlay_damage_rects()
        } else {
            None
        };
        let retained_3d_changed = rt.poll_retained_3d_dirty();
        let overlay_only_reuse_3d = overlay_dirty
            && !resize_fired
            && !retained_3d_changed
            && (rt.last_repaint_was_2d_paint_only()
                || rt.last_repaint_was_portal_only()
                || (!dl_changed && mcp_overlay_active));
        rt.set_last_overlay_only_reuse_3d(overlay_only_reuse_3d);

        #[cfg(feature = "mcp")]
        let (cursor_tuple, theme_ref) = {
            let cursor_tuple = rt
                .mcp_cursor
                .as_ref()
                .map(|c| c as *const strata_platform::McpCursorState);
            let theme_ref = if cursor_tuple.is_some() {
                Some(rt.cursor_theme() as *const strata_platform::CursorTheme)
            } else {
                None
            };
            (cursor_tuple, theme_ref)
        };
        let gpu_timings = if is_primary {
            #[cfg(feature = "mcp")]
            let cursor_pair = match (cursor_tuple, theme_ref) {
                // SAFETY: Both pointers borrow disjoint fields of `rt` for the duration of the call.
                (Some(c), Some(t)) => Some(unsafe { (&*c, &*t) }),
                _ => None,
            };
            #[cfg(not(feature = "mcp"))]
            let cursor_pair: strata_platform::CursorOverlay<'_> = None;
            strata_platform::gtk_set_pending_overlay_damage(
                overlay_damage,
                overlay_only_reuse_3d,
            );
            let timings = strata_platform::try_present_display_list_gpu_timed(
                &rt.display_list,
                width,
                height,
                overlay_dirty,
                transparent_bg,
                cursor_pair,
            );
            strata_platform::gtk_set_pending_overlay_damage(None, false);
            timings
        } else {
            strata_platform::GpuPresentTimings::default()
        };

        if gpu_timings.presented {
            last_presented_dl_gen.set(dl_gen);
            rt.record_raster_time(gpu_timings.raster_2d);
            rt.record_wgpu_3d_submit_time(gpu_timings.wgpu_3d_submit);
            rt.record_present_time(gpu_timings.swapchain_present);
            rt.frame_count += 1;
            rt.acknowledge_retained_3d_presented();
            let outcome = if overlay_dirty {
                "Dirty"
            } else {
                "RepaintCanvas3D"
            };
            rt.finalize_frame_telemetry(outcome);
            return;
        }

        let raster_start = std::time::Instant::now();
        // Clear or fill window background
        if transparent_bg {
            cr.set_operator(strata_platform::cairo::Operator::Source);
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
            let _ = cr.paint();
            cr.set_operator(strata_platform::cairo::Operator::Over);
        } else {
            cr.set_source_rgb(0.035, 0.035, 0.043);
            let _ = cr.paint();
        }

        strata_platform::render_display_list_to_cairo(cr, &rt.display_list);
        rt.acknowledge_retained_3d_presented();

        // Render MCP emulated cursor overlay if active and visible
        #[cfg(feature = "mcp")]
        if let Some(ref mcp_cursor) = rt.mcp_cursor {
            if mcp_cursor.fade_opacity > 0.001 {
                rt.cursor_theme().render_cairo(
                    cr,
                    mcp_cursor.cursor_icon,
                    mcp_cursor.current_x,
                    mcp_cursor.current_y,
                    mcp_cursor.fade_opacity,
                    mcp_cursor.is_down,
                );
            }
        }
        rt.record_raster_time(raster_start.elapsed());
        rt.frame_count += 1;
        let outcome = if overlay_dirty { "Dirty" } else { "Clean" };
        rt.finalize_frame_telemetry(outcome);
    };
    on_draw
}

pub(super) fn build_gtk_on_event(
    mut on_event_inner: Box<dyn FnMut(&strata_platform::PlatformEvent) -> (bool, bool)>,
    runtime: std::rc::Rc<std::cell::RefCell<AppRuntime>>,
    config: &WindowConfig,
    last_presented_dl_gen: std::rc::Rc<std::cell::Cell<u64>>,
    is_primary: bool,
    transparent_bg: bool,
) -> impl FnMut(&strata_platform::PlatformEvent) -> bool + 'static {
    let perf_launch = perf_logging_enabled();
    let base_present_mode = config.present_mode;
    let text_input_present_mode = config.text_input_present_mode;
    let last_text_input_focused = std::rc::Rc::new(std::cell::Cell::new(false));
    let configured_vsync_blocking = matches!(
        config.present_mode,
        strata_platform::PresentMode::Fifo | strata_platform::PresentMode::FifoRelaxed
    );
    let mut last_present_instant = std::time::Instant::now();
    let last_presented_dl_gen = last_presented_dl_gen.clone();
    // Only 2D/UI updates invalidate the compiled display list; 3D-only retained updates keep it cached.
    let on_event = move |event: &strata_platform::PlatformEvent| -> bool {
        let t_ev_start = if perf_launch {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let (redraw, paint_dirty) = on_event_inner(event);
        if let Some(low_latency_mode) = text_input_present_mode {
            let focused = runtime.borrow().is_text_input_focused();
            if focused != last_text_input_focused.get() {
                last_text_input_focused.set(focused);
                strata_platform::gtk_set_present_mode(if focused {
                    low_latency_mode
                } else {
                    base_present_mode
                });
            }
        }
        let t_after_inner = t_ev_start.map(|_| std::time::Instant::now());
        let dl_gen_advanced = {
            let rt = runtime.borrow();
            rt.display_list_generation() != last_presented_dl_gen.get()
        };
        if paint_dirty || (redraw && dl_gen_advanced) {
            let mut rt = runtime.borrow_mut();
            let rebuild_done = (matches!(event, strata_platform::PlatformEvent::AnimationTick)
                || dl_gen_advanced)
                && !rt.is_paint_dirty();
            if paint_dirty && !rebuild_done {
                rt.mark_paint_dirty();
            }
            if redraw && is_primary && strata_platform::gtk_gpu_surface_is_active() {
                let dl_recompiled = rt.compile_display_list_if_dirty();
                #[cfg(feature = "devtools")]
                {
                    let rt_mut = &mut *rt;
                    if let Some(ref dt) = rt_mut.devtools {
                        if dt.hud.state.is_visible {
                            dt.render_hud_overlay(&mut rt_mut.display_list);
                        }
                    }
                }
                let dl_gen = rt.display_list_generation();
                let dl_changed = dl_recompiled || dl_gen != last_presented_dl_gen.get();
                #[cfg(feature = "mcp")]
                let mcp_active = rt
                    .mcp_cursor
                    .as_ref()
                    .is_some_and(|c| c.fade_opacity > 0.001);
                #[cfg(not(feature = "mcp"))]
                let mcp_active = false;
                let overlay_dirty = dl_changed || rebuild_done || mcp_active;
                let overlay_damage = if overlay_dirty {
                    rt.take_pending_overlay_damage_rects()
                } else {
                    None
                };
                // R3: Reuse cached offscreen 3D scene textures for ALL pure 2D paint-only updates
                // (portals, Explorer/Inspector/Toolbar hover, CSS color transitions, 2D scrolls,
                // Canvas2D in-place updates, and MCP cursor overlay motion) whenever no 3D
                // viewport's retained generation or camera mutated.
                let retained_3d_changed = rt.poll_retained_3d_dirty();
                let overlay_only_reuse_3d = overlay_dirty
                    && !retained_3d_changed
                    && (!dl_recompiled
                        || rt.last_repaint_was_2d_paint_only()
                        || rt.last_repaint_was_portal_only()
                        || (!dl_changed && mcp_active))
                    && (rt.last_repaint_was_2d_paint_only()
                        || rt.last_repaint_was_portal_only()
                        || (!dl_changed && mcp_active));
                rt.set_last_overlay_only_reuse_3d(overlay_only_reuse_3d);
                let (w, h) = (rt.viewport_width, rt.viewport_height);
                #[cfg(feature = "mcp")]
                let cursor_pair = {
                    let cursor_tuple = rt
                        .mcp_cursor
                        .as_ref()
                        .map(|c| c as *const strata_platform::McpCursorState);
                    let theme_ref = cursor_tuple
                        .map(|_| rt.cursor_theme() as *const strata_platform::CursorTheme);
                    match (cursor_tuple, theme_ref) {
                        (Some(c), Some(t)) => Some(unsafe { (&*c, &*t) }),
                        _ => None,
                    }
                };
                #[cfg(not(feature = "mcp"))]
                let cursor_pair: strata_platform::CursorOverlay<'_> = None;
                strata_platform::gtk_set_pending_scroll_blit(if overlay_dirty {
                    rt.take_pending_scroll_blit()
                } else {
                    None
                });
                strata_platform::gtk_set_pending_overlay_damage(
                    overlay_damage.clone(),
                    overlay_only_reuse_3d,
                );
                let gpu_timings = strata_platform::try_present_display_list_gpu_timed(
                    &rt.display_list,
                    w,
                    h,
                    overlay_dirty,
                    transparent_bg,
                    cursor_pair,
                );
                strata_platform::gtk_set_pending_scroll_blit(None);
                strata_platform::gtk_set_pending_overlay_damage(None, false);
                if gpu_timings.presented {
                    strata_platform::gtk_set_pending_cairo_damage(None);
                    last_presented_dl_gen.set(dl_gen);
                    rt.record_raster_time(gpu_timings.raster_2d);
                    rt.record_wgpu_3d_submit_time(gpu_timings.wgpu_3d_submit);
                    rt.record_present_time(gpu_timings.swapchain_present);
                    rt.frame_count += 1;
                    rt.acknowledge_retained_3d_presented();
                    rt.finalize_frame_telemetry(if overlay_dirty {
                        "Dirty"
                    } else {
                        "RepaintCanvas3D"
                    });
                    if let (Some(t0), Some(t1)) = (t_ev_start, t_after_inner) {
                        let now = std::time::Instant::now();
                        let gap_ms =
                            now.duration_since(last_present_instant).as_secs_f64() * 1000.0;
                        last_present_instant = now;
                        let inner_ms = t1.duration_since(t0).as_secs_f64() * 1000.0;
                        let pres_ms = now.duration_since(t1).as_secs_f64() * 1000.0;
                        let target_frame_ms = primary_refresh_interval().as_secs_f64() * 1000.0;
                        let vsync_blocking = strata_platform::gtk_active_present_mode_is_vsync()
                            .unwrap_or(configured_vsync_blocking);
                        if should_log_slow_frame(
                            gap_ms,
                            inner_ms,
                            pres_ms,
                            target_frame_ms,
                            vsync_blocking,
                        ) {
                            eprintln!(
                                "[perf] slow_frame({:?}, ov={}) gap={:.2}ms inner={:.2}ms gpu_ov_pres={:.2}ms",
                                event, overlay_dirty, gap_ms, inner_ms, pres_ms
                            );
                        }
                    }
                    return false;
                }
                strata_platform::gtk_set_pending_cairo_damage(overlay_damage);
            } else if redraw {
                let cairo_damage = rt.take_pending_overlay_damage_rects();
                strata_platform::gtk_set_pending_cairo_damage(cairo_damage);
            }
            return redraw;
        }
        if redraw && is_primary && !runtime.borrow().is_paint_dirty() {
            let mut gpu_timings = strata_platform::gtk_present_active_gpu_surface_now_timed();
            if !gpu_timings.presented
                && strata_platform::gtk_gpu_2d_enabled()
                && strata_platform::gtk_gpu_surface_is_active()
            {
                let rt = runtime.borrow();
                let (w, h) = (rt.viewport_width, rt.viewport_height);
                #[cfg(feature = "mcp")]
                let cursor_pair = {
                    let cursor_tuple = rt
                        .mcp_cursor
                        .as_ref()
                        .map(|c| c as *const strata_platform::McpCursorState);
                    let theme_ref = cursor_tuple
                        .map(|_| rt.cursor_theme() as *const strata_platform::CursorTheme);
                    match (cursor_tuple, theme_ref) {
                        (Some(c), Some(t)) => Some(unsafe { (&*c, &*t) }),
                        _ => None,
                    }
                };
                #[cfg(not(feature = "mcp"))]
                let cursor_pair: strata_platform::CursorOverlay<'_> = None;
                gpu_timings = strata_platform::try_present_display_list_gpu_timed(
                    &rt.display_list,
                    w,
                    h,
                    false,
                    transparent_bg,
                    cursor_pair,
                );
                if gpu_timings.presented {
                    last_presented_dl_gen.set(rt.display_list_generation());
                }
            }
            if gpu_timings.presented {
                let mut rt = runtime.borrow_mut();
                rt.record_raster_time(gpu_timings.raster_2d);
                rt.record_wgpu_3d_submit_time(gpu_timings.wgpu_3d_submit);
                rt.record_present_time(gpu_timings.swapchain_present);
                rt.frame_count += 1;
                rt.acknowledge_retained_3d_presented();
                rt.finalize_frame_telemetry("RepaintCanvas3D");
                if let (Some(t0), Some(t1)) = (t_ev_start, t_after_inner) {
                    let now = std::time::Instant::now();
                    let gap_ms = now.duration_since(last_present_instant).as_secs_f64() * 1000.0;
                    last_present_instant = now;
                    let inner_ms = t1.duration_since(t0).as_secs_f64() * 1000.0;
                    let pres_ms = now.duration_since(t1).as_secs_f64() * 1000.0;
                    let target_frame_ms = primary_refresh_interval().as_secs_f64() * 1000.0;
                    let vsync_blocking = strata_platform::gtk_active_present_mode_is_vsync()
                        .unwrap_or(configured_vsync_blocking);
                    if should_log_slow_frame(
                        gap_ms,
                        inner_ms,
                        pres_ms,
                        target_frame_ms,
                        vsync_blocking,
                    ) {
                        eprintln!(
                            "[perf] slow_frame({:?}, active_3d) gap={:.2}ms inner={:.2}ms pres={:.2}ms",
                            event, gap_ms, inner_ms, pres_ms
                        );
                    }
                }
                return false;
            }
        }
        redraw
    };
    on_event
}
