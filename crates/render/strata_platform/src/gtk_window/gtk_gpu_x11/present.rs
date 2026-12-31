use super::{
    init_state_from_drawing_area, rasterize_and_upload_overlay, xlib, Arc, DisplayList,
    DrawCommand, GpuSurfaceTransitionAction, Scene3D, GPU_SURFACE_INIT_FAILED, GPU_SURFACE_STATE,
    POST_PAINT_UNMAP_SCHEDULED,
};
use gtk::prelude::*;

pub(in crate::gtk_window) fn try_present_display_list_timed(
    list: &DisplayList,
    width: f32,
    height: f32,
    overlay_dirty: bool,
    transparent_bg: bool,
    cursor_overlay: crate::CursorOverlay<'_>,
) -> crate::GpuPresentTimings {
    let overlay_damage_hint = super::super::PENDING_OVERLAY_DAMAGE.with(|d| d.borrow_mut().take());
    if super::super::IS_CLOSING.with(|c| c.get()) {
        return crate::GpuPresentTimings::default();
    }
    let mut viewports: Vec<([f32; 4], Arc<Scene3D>)> = Vec::new();
    for cmd in list.commands() {
        if let DrawCommand::DrawViewport3D { bounds, scene } = cmd {
            if bounds.width > 0.0 && bounds.height > 0.0 {
                viewports.push((
                    [bounds.x, bounds.y, bounds.width, bounds.height],
                    Arc::clone(scene),
                ));
            }
        }
    }

    let gpu_2d = super::super::gtk_gpu_2d_enabled();
    let want_gpu_surface = super::super::should_use_gtk_x11_gpu_swapchain(
        !viewports.is_empty(),
        gpu_2d,
        transparent_bg,
        super::super::gtk_force_cairo_2d_enabled(),
    );
    let in_live_draw = super::super::IN_LIVE_GTK_DRAW.with(|live| live.get());
    let w = width.max(1.0).round() as u32;
    let h = height.max(1.0).round() as u32;

    if !want_gpu_surface {
        GPU_SURFACE_STATE.with(|slot| {
            if let Some(ref mut state) = *slot.borrow_mut() {
                match state.lifecycle.plan_frame(false, in_live_draw) {
                    GpuSurfaceTransitionAction::NoOpUnmapped
                    | GpuSurfaceTransitionAction::DeferUnmapUntilAfterPaint => {}
                    GpuSurfaceTransitionAction::Present2DTransitionAndDeferUnmap => {
                        // Render and present the new 2D frame onto the still-mapped swapchain
                        // immediately so the user never sees a stale 3D buffer or an unpainted
                        // GTK DrawingArea before GTK's Cairo draw + `after-paint` unmap commit.
                        state.resize(w, h);
                        state.last_tile_hashes.clear();
                        if rasterize_and_upload_overlay(
                            state,
                            list,
                            w,
                            h,
                            transparent_bg,
                            cursor_overlay,
                            false,
                            None,
                        ) {
                            state.overlay_uploaded = true;
                            let clear_color = if transparent_bg {
                                [0.0, 0.0, 0.0, 0.0]
                            } else {
                                [0.035, 0.035, 0.043, 1.0]
                            };
                            let _ = state.presenter.present_overlay_to_surface(clear_color);
                        }
                    }
                    GpuSurfaceTransitionAction::PrepareAndPresent3D { .. } => unreachable!(),
                }
            }
        });
        return crate::GpuPresentTimings::default();
    }

    if GPU_SURFACE_INIT_FAILED.with(|f| f.get()) {
        return crate::GpuPresentTimings::default();
    }

    let (damage_rects_opt, portal_only) = match overlay_damage_hint {
        Some((rects, portal)) => (if rects.is_empty() { None } else { Some(rects) }, portal),
        None => (None, false),
    };
    let present_mode = super::super::ACTIVE_PRESENT_MODE.with(|m| m.get());
    let msaa_samples = super::super::ACTIVE_MSAA_SAMPLES.with(|m| m.get());
    GPU_SURFACE_STATE.with(|slot| {
        let mut cell = slot.borrow_mut();
        if cell.is_none() {
            let da_opt = super::super::DRAWING_AREA_HANDLE.with(|da| da.borrow().clone());
            let Some(da) = da_opt else {
                return crate::GpuPresentTimings::default();
            };
            match init_state_from_drawing_area(
                &da,
                w,
                h,
                present_mode,
                msaa_samples,
                transparent_bg,
            ) {
                Ok(state) => *cell = Some(state),
                Err(e) => {
                    if super::super::gtk_perf_logging_enabled() {
                        eprintln!("[perf] wgpu X11 swapchain init failed: {e}");
                    }
                    GPU_SURFACE_INIT_FAILED.with(|f| f.set(true));
                    return crate::GpuPresentTimings::default();
                }
            }
        }

        let Some(ref mut state) = *cell else {
            return crate::GpuPresentTimings::default();
        };
        let needs_map_before_present = match state.lifecycle.plan_frame(true, in_live_draw) {
            GpuSurfaceTransitionAction::PrepareAndPresent3D {
                needs_map_before_present,
            } => needs_map_before_present,
            _ => false,
        };
        state.resize(w, h);

        if gpu_2d {
            let clear_color = if transparent_bg {
                [0.0, 0.0, 0.0, 0.0]
            } else {
                [0.035, 0.035, 0.043, 1.0]
            };
            let tile_cols = w.div_ceil(64).max(1);
            let tile_rows = h.div_ceil(64).max(1);
            let total_tiles = tile_cols * tile_rows;
            if !overlay_dirty
                && !needs_map_before_present
                && state.overlay_uploaded
                && viewports.is_empty()
                && state.presenter.has_cached_hybrid_frame()
            {
                if let Ok((wgpu_3d_submit, swapchain_present)) =
                    state.presenter.present_cached_hybrid_frame_timed()
                {
                    super::super::record_tile_cache_stats(0, total_tiles);
                    super::super::record_gpu_telemetry(state.presenter.gpu_telemetry());
                    if state.presenter.active_wgpu_present_mode().is_some_and(|m| {
                        matches!(m, wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed)
                    }) {
                        super::super::CURR_TICK_VSYNC_PRESENTED.with(|v| v.set(true));
                    }
                    return crate::GpuPresentTimings {
                        presented: true,
                        raster_2d: std::time::Duration::ZERO,
                        wgpu_3d_submit,
                        swapchain_present,
                    };
                }
            }
            let damage_union = if !needs_map_before_present && state.overlay_uploaded {
                damage_rects_opt.as_deref().and_then(|rects| {
                    let mut iter = rects.iter().filter(|r| r.width > 0.0 && r.height > 0.0);
                    let first = iter.next()?;
                    let mut min_x = first.x;
                    let mut min_y = first.y;
                    let mut max_x = first.x + first.width;
                    let mut max_y = first.y + first.height;
                    for r in iter {
                        min_x = min_x.min(r.x);
                        min_y = min_y.min(r.y);
                        max_x = max_x.max(r.x + r.width);
                        max_y = max_y.max(r.y + r.height);
                    }
                    Some(strata_layout::Rect::new(
                        min_x,
                        min_y,
                        (max_x - min_x).max(0.0),
                        (max_y - min_y).max(0.0),
                    ))
                })
            } else {
                None
            };
            if needs_map_before_present {
                state.set_mapped(true);
            }
            if let Ok((_, raster_2d, wgpu_3d_submit, swapchain_present)) =
                state.presenter.present_display_list_to_surface_with_hint_timed(
                    list,
                    width.max(1.0),
                    height.max(1.0),
                    1.0,
                    damage_union,
                    clear_color,
                    portal_only,
                )
            {
                state.last_viewports = viewports;
                state.overlay_uploaded = true;
                let tiles_dirty = if state.presenter.last_present_was_cached_replay() {
                    0
                } else if let Some(dmg) = state.presenter.last_present_damage_used() {
                    let x0 = (dmg.x.floor().max(0.0) as u32).min(w.saturating_sub(1)) / 64;
                    let y0 = (dmg.y.floor().max(0.0) as u32).min(h.saturating_sub(1)) / 64;
                    let x1 = ((dmg.x + dmg.width).ceil().max(1.0) as u32)
                        .saturating_sub(1)
                        .min(w.saturating_sub(1))
                        / 64;
                    let y1 = ((dmg.y + dmg.height).ceil().max(1.0) as u32)
                        .saturating_sub(1)
                        .min(h.saturating_sub(1))
                        / 64;
                    ((x1.saturating_sub(x0) + 1) * (y1.saturating_sub(y0) + 1)).min(total_tiles)
                } else {
                    total_tiles
                };
                super::super::record_tile_cache_stats(tiles_dirty, total_tiles);
                super::super::record_gpu_telemetry(state.presenter.gpu_telemetry());
                if state.presenter.active_wgpu_present_mode().is_some_and(|m| {
                    matches!(m, wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed)
                }) {
                    super::super::CURR_TICK_VSYNC_PRESENTED.with(|v| v.set(true));
                }
                return crate::GpuPresentTimings {
                    presented: true,
                    raster_2d,
                    wgpu_3d_submit,
                    swapchain_present,
                };
            }
            if viewports.is_empty() {
                state.lifecycle.pending_unmap_after_cairo_draw = true;
                return crate::GpuPresentTimings::default();
            }
        }

        if viewports.is_empty() {
            // Opaque 2D-only frame: rasterize via Cairo + Pango with 64x64 incremental
            // dirty-tile caching and present atomically on the VSync Vulkan/wgpu swapchain
            // so hover redraws and focus/compositor events never trigger X11 Cairo flicker.
            let mode_changed = needs_map_before_present
                || !state.last_viewports.is_empty()
                || state.last_punch_viewport_hole;
            if mode_changed {
                state.last_tile_hashes.clear();
            }
            let mut raster_2d = std::time::Duration::ZERO;
            if overlay_dirty || mode_changed || !state.overlay_uploaded {
                let t_ov0 = std::time::Instant::now();
                let dmg_slice = if mode_changed {
                    None
                } else {
                    damage_rects_opt.as_deref()
                };
                state.overlay_uploaded = rasterize_and_upload_overlay(
                    state,
                    list,
                    w,
                    h,
                    transparent_bg,
                    cursor_overlay,
                    false,
                    dmg_slice,
                );
                raster_2d = t_ov0.elapsed();
            } else {
                let total_tiles = (state.tile_cols * state.tile_rows).max(1) as u32;
                super::super::record_tile_cache_stats(0, total_tiles);
            }
            state.last_viewports.clear();
            if !state.overlay_uploaded {
                return crate::GpuPresentTimings::default();
            }
            if needs_map_before_present {
                state.set_mapped(true);
            }
            let clear_color = if transparent_bg {
                [0.0, 0.0, 0.0, 0.0]
            } else {
                [0.035, 0.035, 0.043, 1.0]
            };
            return match state.presenter.present_overlay_to_surface_timed(clear_color) {
                Ok((wgpu_3d_submit, swapchain_present)) => {
                    super::super::record_gpu_telemetry(state.presenter.gpu_telemetry());
                    if state.presenter.active_wgpu_present_mode().is_some_and(|m| {
                        matches!(m, wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed)
                    }) {
                        super::super::CURR_TICK_VSYNC_PRESENTED.with(|v| v.set(true));
                    }
                    crate::GpuPresentTimings {
                        presented: true,
                        raster_2d,
                        wgpu_3d_submit,
                        swapchain_present,
                    }
                }
                Err(_) => crate::GpuPresentTimings::default(),
            };
        }

        // Whenever any DrawViewport3D rect moves or resizes (for example when expanding
        // or animating an adjacent split pane) or the child window is about to be mapped
        // from 2D -> 3D, force synchronous Cairo hole-punching + GPU overlay upload BEFORE
        // mapping and presenting so the 3D scene and 2D transparent hole stay in lockstep.
        let viewports_bounds_changed = needs_map_before_present
            || state.last_viewports.len() != viewports.len()
            || state
                .last_viewports
                .iter()
                .zip(viewports.iter())
                .any(|((a, _), (b, _))| {
                    (a[0] - b[0]).abs() > 0.01
                        || (a[1] - b[1]).abs() > 0.01
                        || (a[2] - b[2]).abs() > 0.01
                        || (a[3] - b[3]).abs() > 0.01
                });
        if viewports_bounds_changed {
            state.last_tile_hashes.clear();
        }

        let mut raster_2d = std::time::Duration::ZERO;
        if overlay_dirty || viewports_bounds_changed || !state.overlay_uploaded {
            let t_ov0 = std::time::Instant::now();
            let dmg_slice = if viewports_bounds_changed {
                None
            } else {
                damage_rects_opt.as_deref()
            };
            state.overlay_uploaded = rasterize_and_upload_overlay(
                state,
                list,
                w,
                h,
                transparent_bg,
                cursor_overlay,
                true,
                dmg_slice,
            );
            raster_2d = t_ov0.elapsed();
            let t_ov = raster_2d.as_secs_f64() * 1000.0;
            if super::super::gtk_perf_logging_enabled() && t_ov > 1.2 {
                eprintln!("[perf] overlay_upload total={:.2}ms", t_ov);
            }
        } else {
            let total_tiles = (state.tile_cols * state.tile_rows).max(1) as u32;
            super::super::record_tile_cache_stats(0, total_tiles);
        }

        state.last_viewports = viewports;

        // Pre-render the 3D scene into the offscreen cache BEFORE calling XMapWindow so heavy
        // first-frame rendering completes while the parent GTK 2D frame remains solid on screen.
        let warmed_before_map = if needs_map_before_present {
            let warmed = {
                let vp_refs: Vec<([f32; 4], &Scene3D)> = state
                    .last_viewports
                    .iter()
                    .map(|(vp, sc)| (*vp, sc.as_ref()))
                    .collect();
                state.presenter.warm_viewports_3d_cache(&vp_refs)
            };
            state.set_mapped(true);
            warmed
        } else {
            false
        };

        let vp_refs: Vec<([f32; 4], &Scene3D)> = state
            .last_viewports
            .iter()
            .map(|(vp, sc)| (*vp, sc.as_ref()))
            .collect();
        match state
            .presenter
            .present_viewports_to_surface_with_cache_hint_timed(
                &vp_refs,
                state.overlay_uploaded,
                portal_only || warmed_before_map,
            ) {
            Ok((wgpu_3d_submit, swapchain_present)) => {
                super::super::record_gpu_telemetry(state.presenter.gpu_telemetry());
                if state.presenter.active_wgpu_present_mode().is_some_and(|m| {
                    matches!(m, wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed)
                }) {
                    super::super::CURR_TICK_VSYNC_PRESENTED.with(|v| v.set(true));
                }
                crate::GpuPresentTimings {
                    presented: true,
                    raster_2d,
                    wgpu_3d_submit,
                    swapchain_present,
                }
            }
            Err(_) => crate::GpuPresentTimings::default(),
        }
    })
}

pub(in crate::gtk_window) fn has_pending_unmap() -> bool {
    GPU_SURFACE_STATE
        .try_with(|slot| {
            slot.try_borrow()
                .ok()
                .and_then(|s| {
                    s.as_ref()
                        .map(|st| st.lifecycle.mapped && st.lifecycle.pending_unmap_after_cairo_draw)
                })
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

pub(in crate::gtk_window) fn commit_pending_unmap() {
    let _ = POST_PAINT_UNMAP_SCHEDULED.try_with(|f| f.set(false));
    let _ = GPU_SURFACE_STATE.try_with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            if let Some(ref mut state) = *guard {
                if state.lifecycle.commit_after_paint_unmap() {
                    unsafe {
                        xlib::XSync(state.xdisplay, 0);
                        xlib::XUnmapWindow(state.xdisplay, state.child_xid);
                        xlib::XFlush(state.xdisplay);
                    }
                    state.last_viewports.clear();
                    state.last_tile_hashes.clear();
                }
            }
        }
    });
}

pub(in crate::gtk_window) fn schedule_post_paint_unmap(widget: &gtk::DrawingArea) {
    if POST_PAINT_UNMAP_SCHEDULED.with(|f| f.replace(true)) {
        return;
    }
    let fired = std::rc::Rc::new(std::cell::Cell::new(false));
    let handler_id: std::rc::Rc<std::cell::RefCell<Option<gtk::glib::SignalHandlerId>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));

    if let Some(fc) = widget.frame_clock() {
        let fired_ap = fired.clone();
        let handler_ap = handler_id.clone();
        let widget_ap = widget.clone();
        let id = fc.connect_after_paint(move |clock| {
            if let Some(sig) = handler_ap.borrow_mut().take() {
                clock.disconnect(sig);
            }
            if !fired_ap.replace(true) {
                widget_ap.display().flush();
                commit_pending_unmap();
            }
        });
        *handler_id.borrow_mut() = Some(id);
    }

    // Safety fallback at priority 125 (strictly after GDK_PRIORITY_REDRAW = 120) in case
    // `frame_clock()` is unavailable or a synthetic draw does not emit `after-paint`.
    let fired_idle = fired;
    let handler_idle = handler_id;
    let widget_idle = widget.clone();
    gtk::glib::idle_add_local_full(gtk::glib::Priority::from(125), move || {
        if let Some(sig) = handler_idle.borrow_mut().take() {
            if let Some(fc) = widget_idle.frame_clock() {
                fc.disconnect(sig);
            }
        }
        if !fired_idle.replace(true) {
            widget_idle.display().flush();
            commit_pending_unmap();
        }
        gtk::glib::ControlFlow::Break
    });
}

pub(in crate::gtk_window) fn present_active_now_timed() -> crate::GpuPresentTimings {
    if super::super::IS_CLOSING.with(|c| c.get()) {
        return crate::GpuPresentTimings::default();
    }
    let gpu_2d = super::super::gtk_gpu_2d_enabled();
    GPU_SURFACE_STATE.with(|slot| {
        let mut cell = slot.borrow_mut();
        let Some(ref mut state) = *cell else {
            return crate::GpuPresentTimings::default();
        };
        if !state.lifecycle.mapped || state.lifecycle.pending_unmap_after_cairo_draw {
            return crate::GpuPresentTimings::default();
        }
        if gpu_2d {
            // Under GPU 2D, Cairo `ui_overlay` is never uploaded; replay the cached hybrid
            // `Hardware2DFrame` (resident 2D VRAM batches + live `RetainedScene3D` viewports)
            // or return default so the caller re-presents the full DisplayList.
            return match state.presenter.present_cached_hybrid_frame_timed() {
                Ok((wgpu_3d_submit, swapchain_present)) => {
                    super::super::record_gpu_telemetry(state.presenter.gpu_telemetry());
                    if state.presenter.active_wgpu_present_mode().is_some_and(|m| {
                        matches!(m, wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed)
                    }) {
                        super::super::CURR_TICK_VSYNC_PRESENTED.with(|v| v.set(true));
                    }
                    crate::GpuPresentTimings {
                        presented: true,
                        raster_2d: std::time::Duration::ZERO,
                        wgpu_3d_submit,
                        swapchain_present,
                    }
                }
                Err(_) => crate::GpuPresentTimings::default(),
            };
        }
        if !state.overlay_uploaded || state.last_viewports.is_empty() {
            return crate::GpuPresentTimings::default();
        }
        let vp_refs: Vec<([f32; 4], &Scene3D)> = state
            .last_viewports
            .iter()
            .map(|(vp, sc)| (*vp, sc.as_ref()))
            .collect();
        match state
            .presenter
            .present_viewports_to_surface_timed(&vp_refs, state.overlay_uploaded)
        {
            Ok((wgpu_3d_submit, swapchain_present)) => {
                super::super::record_gpu_telemetry(state.presenter.gpu_telemetry());
                if state.presenter.active_wgpu_present_mode().is_some_and(|m| {
                    matches!(m, wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed)
                }) {
                    super::super::CURR_TICK_VSYNC_PRESENTED.with(|v| v.set(true));
                }
                crate::GpuPresentTimings {
                    presented: true,
                    raster_2d: std::time::Duration::ZERO,
                    wgpu_3d_submit,
                    swapchain_present,
                }
            }
            Err(_) => crate::GpuPresentTimings::default(),
        }
    })
}

pub(in crate::gtk_window) fn try_capture_from_cached_overlay(
    list: &DisplayList,
    width: i32,
    height: i32,
    cursor_overlay: crate::CursorOverlay<'_>,
) -> Option<Result<crate::CapturedSurfaceBuffer, String>> {
    if super::super::gtk_gpu_2d_enabled() {
        return None;
    }
    let w = width as u32;
    let h = height as u32;
    GPU_SURFACE_STATE.with(|slot| {
        let mut cell = slot.borrow_mut();
        let state = cell.as_mut()?;
        if !state.lifecycle.mapped
            || state.lifecycle.pending_unmap_after_cairo_draw
            || state.width != w
            || state.height != h
        {
            return None;
        }
        // Refresh the live 64x64 incremental dirty-tile overlay surface so screenshot capture
        // exercises and reflects the exact live cached 2D surface composited onto the swapchain.
        let transparent_bg = state.last_transparent_bg;
        let punch_hole = !state.last_viewports.is_empty();
        if !rasterize_and_upload_overlay(
            state,
            list,
            w,
            h,
            transparent_bg,
            cursor_overlay,
            punch_hole,
            None,
        ) {
            return None;
        }
        state.overlay_uploaded = true;
        let (_, _, ref overlay_surf) = state.overlay_surface.as_ref()?;

        let capture_res = (|| -> Result<crate::CapturedSurfaceBuffer, String> {
            let mut out_surface =
                cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)
                    .map_err(|e| format!("Failed to create Cairo capture surface: {:?}", e))?;
            {
                let cr = cairo::Context::new(&out_surface)
                    .map_err(|e| format!("Failed to create Cairo context: {:?}", e))?;
                cr.set_font_options(&super::super::parity_font_options());
                cr.set_source_rgb(0.035, 0.035, 0.043);
                let _ = cr.paint();

                // Paint 3D viewports underneath matching the live swapchain composite order
                // (overlay_surface punches transparent holes over DrawViewport3D rects).
                for cmd in list.commands() {
                    if let DrawCommand::DrawViewport3D { bounds, scene } = cmd {
                        if bounds.width > 0.0 && bounds.height > 0.0 {
                            let vw = bounds.width.max(1.0).round() as usize;
                            let vh = bounds.height.max(1.0).round() as usize;
                            if let Some(res) =
                                super::super::viewport_3d_surface_with_fallback(scene, vw, vh, false)
                            {
                                let _ = cr.save();
                                cr.translate(bounds.x as f64, bounds.y as f64);
                                if res.src_width != vw || res.src_height != vh {
                                    cr.scale(
                                        bounds.width as f64 / res.src_width.max(1) as f64,
                                        bounds.height as f64 / res.src_height.max(1) as f64,
                                    );
                                }
                                let _ = cr.set_source_surface(&res.surface, 0.0, 0.0);
                                let _ = cr.paint();
                                let _ = cr.restore();
                            }
                        }
                    }
                }

                // Composite the live 64x64 dirty-tile cached UI overlay directly on top.
                cr.set_operator(cairo::Operator::Over);
                let _ = cr.set_source_surface(overlay_surf, 0.0, 0.0);
                let _ = cr.paint();
            }
            out_surface.flush();
            let stride = out_surface.stride();
            let pixels = out_surface
                .data()
                .map_err(|e| format!("Failed to borrow captured Cairo surface data: {:?}", e))?
                .to_vec();
            Ok(crate::CapturedSurfaceBuffer {
                width: w,
                height: h,
                stride,
                pixels,
                is_cairo_argb32: true,
            })
        })();
        Some(capture_res)
    })
}

pub(in crate::gtk_window) fn is_active() -> bool {
    GPU_SURFACE_STATE
        .try_with(|slot| {
            slot.try_borrow()
                .ok()
                .and_then(|s| s.as_ref().map(|st| st.lifecycle.mapped))
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

pub(in crate::gtk_window) fn active_present_mode_is_vsync() -> Option<bool> {
    GPU_SURFACE_STATE
        .try_with(|slot| {
            slot.try_borrow().ok().and_then(|s| {
                s.as_ref()
                    .and_then(|st| st.presenter.active_wgpu_present_mode())
                    .map(|mode| {
                        matches!(
                            mode,
                            wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed
                        )
                    })
            })
        })
        .ok()
        .flatten()
}

pub(in crate::gtk_window) fn set_present_mode(mode: crate::surface::PresentMode) -> bool {
    GPU_SURFACE_STATE
        .try_with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut() {
                if let Some(ref mut state) = *guard {
                    return state.presenter.set_present_mode(mode);
                }
            }
            false
        })
        .unwrap_or(false)
}

pub(in crate::gtk_window) fn active_msaa_samples() -> Option<u32> {
    GPU_SURFACE_STATE
        .try_with(|slot| {
            slot.try_borrow()
                .ok()
                .and_then(|s| s.as_ref().map(|st| st.presenter.msaa_samples()))
        })
        .ok()
        .flatten()
}

pub(in crate::gtk_window) fn resize_active(w: u32, h: u32) {
    let _ = GPU_SURFACE_STATE.try_with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            if let Some(ref mut state) = *guard {
                state.resize(w, h);
            }
        }
    });
}

pub(in crate::gtk_window) fn destroy_active() {
    let _ = GPU_SURFACE_INIT_FAILED.try_with(|f| f.set(false));
    let _ = POST_PAINT_UNMAP_SCHEDULED.try_with(|f| f.set(false));
    let state = GPU_SURFACE_STATE
        .try_with(|slot| slot.try_borrow_mut().ok().and_then(|mut g| g.take()))
        .ok()
        .flatten();
    if let Some(state) = state {
        state.destroy();
    }
}
