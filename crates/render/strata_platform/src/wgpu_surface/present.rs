//! Swapchain presentation paths and backdrop blur controls for [`WgpuWindowPresenter`].

use super::config::surface_perf_logging_enabled;
use super::{CachedHybridFrame, WgpuWindowPresenter};
use strata_layout::Rect;
use strata_render::compositor::{DisplayList, DrawCommand};
use strata_render::scene3d::Scene3D;
use strata_render::{
    GpuBatchSummary, GpuQuadInstance, Hardware2DFrame, HardwareDrawOp, HardwareDrawOpKind,
    HardwareRenderItem,
};

fn list_has_backdrop_filter(list: &DisplayList) -> bool {
    list.commands().iter().any(|cmd| {
        matches!(cmd, DrawCommand::PushBackdropFilter { filter, bounds, .. }
            if !filter.is_empty() && bounds.width > 0.0 && bounds.height > 0.0)
    })
}

fn snap_damage_rect(dmg: Rect, logical_w: f32, logical_h: f32) -> Option<Rect> {
    let x0 = dmg.x.floor().clamp(0.0, logical_w);
    let y0 = dmg.y.floor().clamp(0.0, logical_h);
    let x1 = (dmg.x + dmg.width).ceil().clamp(0.0, logical_w);
    let y1 = (dmg.y + dmg.height).ceil().clamp(0.0, logical_h);
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    Some(Rect::new(x0, y0, w, h))
}

impl WgpuWindowPresenter {
    /// Presents `scene` directly to the swapchain surface and composites cached 2D UI overlay if enabled.
    pub fn present_to_surface(
        &mut self,
        scene: &Scene3D,
        viewport: Option<[f32; 4]>,
        draw_overlay: bool,
    ) -> Result<(), String> {
        let vp = viewport.unwrap_or_else(|| {
            let (w, h) = self
                .surface_config
                .as_ref()
                .map(|c| (c.width as f32, c.height as f32))
                .unwrap_or((1.0, 1.0));
            [0.0, 0.0, w, h]
        });
        self.present_viewports_to_surface(&[(vp, scene)], draw_overlay)
    }

    /// Presents one or more 3D viewports directly into the single swapchain frame and composites
    /// the cached 2D UI overlay once on top before presenting.
    pub fn present_viewports_to_surface(
        &mut self,
        viewports: &[([f32; 4], &Scene3D)],
        draw_overlay: bool,
    ) -> Result<(), String> {
        self.present_viewports_to_surface_timed(viewports, draw_overlay)
            .map(|_| ())
    }

    /// Presents one or more 3D viewports directly into the swapchain frame and returns
    /// `(wgpu_submit_duration, swapchain_present_duration)`.
    pub fn present_viewports_to_surface_timed(
        &mut self,
        viewports: &[([f32; 4], &Scene3D)],
        draw_overlay: bool,
    ) -> Result<(std::time::Duration, std::time::Duration), String> {
        self.present_viewports_to_surface_with_cache_hint_timed(viewports, draw_overlay, false)
    }

    /// Presents one or more 3D viewports into the swapchain frame, optionally hinting that
    /// only the 2D overlay (e.g., top-layer `<Portal>` hover) changed so cached 3D content
    /// should be reused without re-rendering the 3D scene.
    pub fn present_viewports_to_surface_with_cache_hint_timed(
        &mut self,
        viewports: &[([f32; 4], &Scene3D)],
        draw_overlay: bool,
        overlay_only_reuse_3d: bool,
    ) -> Result<(std::time::Duration, std::time::Duration), String> {
        if viewports.is_empty() {
            return Err("no 3D viewports to present".to_string());
        }
        let (cfg_w, cfg_h, cfg_fmt) = {
            let Some(ref cfg) = self.surface_config else {
                return Err("surface not configured".to_string());
            };
            (cfg.width, cfg.height, cfg.format)
        };
        let perf = surface_perf_logging_enabled();
        let t0 = std::time::Instant::now();
        let output = {
            let Some(ref surface) = self.surface else {
                return Err("no active wgpu swapchain surface".to_string());
            };
            let Some(ref cfg) = self.surface_config else {
                return Err("surface not configured".to_string());
            };
            match surface.get_current_texture() {
                Ok(frame) => frame,
                Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                    surface.configure(self.renderer.device(), cfg);
                    surface
                        .get_current_texture()
                        .map_err(|e| format!("acquire surface texture failed: {e}"))?
                }
                Err(e) => return Err(format!("acquire surface texture failed: {e}")),
            }
        };
        let t_acq = std::time::Instant::now();
        let view = output.texture.create_view(&Default::default());
        let _cache_hit = self.render_viewports_cached_to_view_with_hint(
            viewports,
            &view,
            cfg_w,
            cfg_h,
            cfg_fmt,
            draw_overlay,
            overlay_only_reuse_3d,
        );
        let t_3d = std::time::Instant::now();
        let t_ov = t_3d;
        output.present();
        let t_end = std::time::Instant::now();
        let wgpu_submit_dur = t_3d.duration_since(t0);
        let present_dur = t_end.duration_since(t_ov);
        if perf {
            let acq_ms = t_acq.duration_since(t0).as_secs_f64() * 1000.0;
            let r3d_ms = t_3d.duration_since(t_acq).as_secs_f64() * 1000.0;
            let pres_ms = present_dur.as_secs_f64() * 1000.0;
            let total_ms = t_end.duration_since(t0).as_secs_f64() * 1000.0;
            thread_local! {
                static WIN_STATS: std::cell::Cell<(u32, f64, f64, f64, f64, f64, f64)> =
                    const { std::cell::Cell::new((0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)) };
            }
            WIN_STATS.with(|c| {
                let (n, sum_a, max_a, sum_r, max_r, sum_p, max_p) = c.get();
                let next = (
                    n + 1,
                    sum_a + acq_ms,
                    max_a.max(acq_ms),
                    sum_r + r3d_ms,
                    max_r.max(r3d_ms),
                    sum_p + pres_ms,
                    max_p.max(pres_ms),
                );
                if next.0 >= 65 {
                    let nf = next.0 as f64;
                    eprintln!(
                        "[perf] present65 acq_avg={:.2} max={:.2} | r3d_avg={:.2} max={:.2} | pres_avg={:.2} max={:.2}",
                        next.1 / nf, next.2, next.3 / nf, next.4, next.5 / nf, next.6
                    );
                    c.set((0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0));
                } else {
                    c.set(next);
                }
            });
            if total_ms > 7.5 {
                eprintln!(
                    "[perf] present_to_surface SPIKE total={:.2}ms (acq={:.2} render3d={:.2} present={:.2})",
                    total_ms, acq_ms, r3d_ms, pres_ms
                );
            }
        }
        Ok((wgpu_submit_dur, present_dur))
    }

    /// Configures GPU `backdrop-filter` blur mode (`ExactPerPanel` default vs `SharedQuarterRes`).
    #[inline]
    pub fn set_backdrop_blur_mode(&mut self, mode: strata_render::BackdropBlurMode) {
        self.renderer_2d.set_backdrop_blur_mode(mode);
    }

    /// Returns the active [`strata_render::BackdropBlurMode`].
    #[inline]
    pub fn backdrop_blur_mode(&self) -> strata_render::BackdropBlurMode {
        self.renderer_2d.backdrop_blur_mode()
    }

    /// Invalidates the cached 1/4-res shared backdrop blur texture.
    #[inline]
    pub fn invalidate_backdrop_blur_cache(&mut self) {
        self.renderer_2d.invalidate_backdrop_blur_cache();
    }

    /// Returns `(cache_hits, cache_misses)` for the shared 1/4-res backdrop blur pyramid.
    #[inline]
    pub fn backdrop_blur_cache_stats(&self) -> (u64, u64) {
        self.renderer_2d.backdrop_blur_cache_stats()
    }

    /// Returns the number of `queue.submit()` calls executed on the most recent frame.
    #[inline]
    pub fn last_frame_submit_count(&self) -> u32 {
        self.renderer_2d.last_frame_submit_count()
    }

    /// Presents an entire `DisplayList` (2D quads, vector paths with caps/joins, dashed strokes,
    /// Slug text, polygonal [`GpuStencilClipPipeline`] masks, and any interleaved `DrawViewport3D`)
    /// directly onto the hardware `wgpu::Surface` swapchain via [`UnifiedGpuCollector`] + [`Wgpu2DRenderer`].
    pub fn present_display_list_to_surface(
        &mut self,
        list: &DisplayList,
        logical_width: f32,
        logical_height: f32,
        dpr: f32,
        damage: Option<Rect>,
        clear_color: [f32; 4],
    ) -> Result<GpuBatchSummary, String> {
        self.present_display_list_to_surface_timed(
            list,
            logical_width,
            logical_height,
            dpr,
            damage,
            clear_color,
        )
        .map(|(summary, _, _, _)| summary)
    }

    /// Presents an entire `DisplayList` onto the swapchain and returns
    /// `(summary, raster_2d_collect_dur, wgpu_submit_dur, swapchain_present_dur)`.
    pub fn present_display_list_to_surface_timed(
        &mut self,
        list: &DisplayList,
        logical_width: f32,
        logical_height: f32,
        dpr: f32,
        damage: Option<Rect>,
        clear_color: [f32; 4],
    ) -> Result<
        (
            GpuBatchSummary,
            std::time::Duration,
            std::time::Duration,
            std::time::Duration,
        ),
        String,
    > {
        self.present_display_list_to_surface_with_hint_timed(
            list,
            logical_width,
            logical_height,
            dpr,
            damage,
            clear_color,
            false,
        )
    }

    /// Presents an entire `DisplayList` onto the swapchain with an `overlay_only_reuse_3d` hint
    /// so pure-2D hover/transition/scroll/portal updates reuse both the cached 3D target and the
    /// `SharedQuarterRes` backdrop blur pyramid in a single GPU pass (R3/R6).
    #[allow(clippy::too_many_arguments)]
    pub fn present_display_list_to_surface_with_hint_timed(
        &mut self,
        list: &DisplayList,
        logical_width: f32,
        logical_height: f32,
        dpr: f32,
        damage: Option<Rect>,
        clear_color: [f32; 4],
        overlay_only_reuse_3d: bool,
    ) -> Result<
        (
            GpuBatchSummary,
            std::time::Duration,
            std::time::Duration,
            std::time::Duration,
        ),
        String,
    > {
        let Some(ref surface) = self.surface else {
            return Err("no active wgpu swapchain surface".to_string());
        };
        let Some(ref cfg) = self.surface_config else {
            return Err("surface not configured".to_string());
        };
        let target_w = cfg.width;
        let target_h = cfg.height;
        let surface_supports_copy_src = cfg.usage.contains(wgpu::TextureUsages::COPY_SRC);

        let t_collect0 = std::time::Instant::now();
        let lw = logical_width.max(1.0);
        let lh = logical_height.max(1.0);
        let snapped_damage = damage.and_then(|d| snap_damage_rect(d, lw, lh));
        let damage_small_enough = snapped_damage.is_some_and(|d| {
            let area = d.width * d.height;
            let full = (lw * lh).max(1.0);
            area <= full * 0.70
        });
        let use_partial_damage = damage_small_enough
            && overlay_only_reuse_3d
            && self.display_offscreen_valid
            && self.display_offscreen_size == (target_w, target_h)
            && self.display_offscreen_clear == clear_color
            && !self.display_offscreen_has_backdrop
            && clear_color[3] >= 0.999
            && !list_has_backdrop_filter(list);
        let active_damage = if use_partial_damage {
            snapped_damage
        } else {
            None
        };
        self.collector.resize(lw, lh);
        let mut frame = self.collector.collect_hardware_frame(list, active_damage);
        if let Some(dmg) = active_damage {
            // Reset only the damaged sub-rect on persistent `display_offscreen` before replaying
            // the damaged commands with LoadOp::Load.
            let bg_col = strata_style::types::Color::rgba(
                (clear_color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                (clear_color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                (clear_color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                (clear_color[3].clamp(0.0, 1.0) * 255.0).round() as u8,
            );
            let q_idx = frame.quads.len();
            frame
                .quads
                .push(GpuQuadInstance::from_rect(dmg, bg_col, dmg));
            frame.items.insert(
                0,
                HardwareRenderItem::Batch(HardwareDrawOp {
                    kind: HardwareDrawOpKind::Quads,
                    start: q_idx,
                    end: q_idx + 1,
                    clip_mask: None,
                    scissor_rect: Some(dmg),
                }),
            );
        }
        self.last_batch_summary = frame.summary;
        let raster_2d_dur = t_collect0.elapsed();

        let t_sub0 = std::time::Instant::now();
        let output = match surface.get_current_texture() {
            Ok(frame_tex) => frame_tex,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                surface.configure(self.renderer.device(), cfg);
                self.display_offscreen_valid = false;
                surface
                    .get_current_texture()
                    .map_err(|e| format!("acquire surface texture failed: {e}"))?
            }
            Err(e) => return Err(format!("acquire surface texture failed: {e}")),
        };
        let view = output.texture.create_view(&Default::default());
        let _ = surface_supports_copy_src;
        self.render_hybrid_frame_internal_persistent(
            &frame,
            &view,
            target_w,
            target_h,
            lw,
            lh,
            dpr,
            clear_color,
            active_damage,
            overlay_only_reuse_3d,
            use_partial_damage,
        );
        let wgpu_submit_dur = t_sub0.elapsed();
        let t_pres0 = std::time::Instant::now();
        output.present();
        let present_dur = t_pres0.elapsed();
        let summary = frame.summary;
        self.last_present_used_damage = active_damage;
        self.last_present_was_cached_replay = false;
        self.display_offscreen_valid = true;
        self.display_offscreen_size = (target_w, target_h);
        self.display_offscreen_clear = clear_color;
        self.display_offscreen_has_backdrop = frame.has_backdrop_filters();
        if active_damage.is_none() {
            self.cached_hybrid_frame = Some(CachedHybridFrame {
                frame,
                logical_w: lw,
                logical_h: lh,
                dpr,
                clear_color,
            });
        } else {
            self.cached_hybrid_frame = None;
        }
        Ok((summary, raster_2d_dur, wgpu_submit_dur, present_dur))
    }

    /// Returns `true` if a compiled hybrid 2D+3D [`Hardware2DFrame`] is cached and ready for
    /// zero-CPU-2D replay via [`Self::present_cached_hybrid_frame_timed`].
    #[inline]
    pub fn has_cached_hybrid_frame(&self) -> bool {
        self.cached_hybrid_frame.is_some()
    }

    /// Re-presents the last cached hybrid 2D+3D [`Hardware2DFrame`] onto the active swapchain
    /// surface on 3D-only ticks (`RepaintCanvas3D`) when GPU 2D is enabled.
    ///
    /// Replays all 2D UI batches directly from resident VRAM (`Wgpu2DRenderer::prepare_frame`
    /// hits its `frame_id` cache with zero buffer re-uploads) while rendering live updated
    /// `RetainedScene3D` viewports and refreshing backdrop blur in a single `CommandEncoder`
    /// and single `queue.submit()`.
    pub fn present_cached_hybrid_frame_timed(
        &mut self,
    ) -> Result<(std::time::Duration, std::time::Duration), String> {
        let cached = self
            .cached_hybrid_frame
            .take()
            .ok_or_else(|| "no cached hybrid frame available".to_string())?;
        let Some(ref surface) = self.surface else {
            self.cached_hybrid_frame = Some(cached);
            return Err("no active wgpu swapchain surface".to_string());
        };
        let Some(ref cfg) = self.surface_config else {
            self.cached_hybrid_frame = Some(cached);
            return Err("surface not configured".to_string());
        };
        let target_w = cfg.width;
        let target_h = cfg.height;
        let surface_supports_copy_src = cfg.usage.contains(wgpu::TextureUsages::COPY_SRC);

        let t_sub0 = std::time::Instant::now();
        let output = match surface.get_current_texture() {
            Ok(frame_tex) => frame_tex,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                surface.configure(self.renderer.device(), cfg);
                match surface.get_current_texture() {
                    Ok(tex) => tex,
                    Err(e) => {
                        self.cached_hybrid_frame = Some(cached);
                        return Err(format!("acquire surface texture failed: {e}"));
                    }
                }
            }
            Err(e) => {
                self.cached_hybrid_frame = Some(cached);
                return Err(format!("acquire surface texture failed: {e}"));
            }
        };
        let view = output.texture.create_view(&Default::default());
        let _ = surface_supports_copy_src;
        self.render_hybrid_frame_internal_persistent(
            &cached.frame,
            &view,
            target_w,
            target_h,
            cached.logical_w,
            cached.logical_h,
            cached.dpr,
            cached.clear_color,
            None,
            false,
            false,
        );
        let wgpu_submit_dur = t_sub0.elapsed();
        let t_pres0 = std::time::Instant::now();
        output.present();
        let present_dur = t_pres0.elapsed();
        self.last_present_used_damage = None;
        self.last_present_was_cached_replay = true;
        self.display_offscreen_valid = true;
        self.display_offscreen_size = (target_w, target_h);
        self.display_offscreen_clear = cached.clear_color;
        self.display_offscreen_has_backdrop = cached.frame.has_backdrop_filters();
        self.cached_hybrid_frame = Some(cached);
        Ok((wgpu_submit_dur, present_dur))
    }

    /// Presents the cached `ui_overlay` texture directly onto the swapchain surface, returning
    /// `(wgpu_submit_duration, swapchain_present_duration)`.
    pub fn present_overlay_to_surface_timed(
        &mut self,
        clear_color: [f32; 4],
    ) -> Result<(std::time::Duration, std::time::Duration), String> {
        let Some(ref surface) = self.surface else {
            return Err("no active wgpu swapchain surface".to_string());
        };
        let Some(ref cfg) = self.surface_config else {
            return Err("surface not configured".to_string());
        };
        let t_sub0 = std::time::Instant::now();
        let output = match surface.get_current_texture() {
            Ok(frame_tex) => frame_tex,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                surface.configure(self.renderer.device(), cfg);
                surface
                    .get_current_texture()
                    .map_err(|e| format!("acquire surface texture failed: {e}"))?
            }
            Err(e) => return Err(format!("acquire surface texture failed: {e}")),
        };
        let view = output.texture.create_view(&Default::default());
        if let Some(ref ov) = self.ui_overlay {
            self.renderer
                .composite_overlay_to_view_with_clear(&view, &ov.bind_group, clear_color);
        } else {
            let empty = Hardware2DFrame::default();
            self.renderer_2d.render_batch_slice_to_view(
                &empty,
                0..0,
                &view,
                cfg.width,
                cfg.height,
                cfg.width.max(1) as f32,
                cfg.height.max(1) as f32,
                Some(clear_color),
                None,
            );
        }
        let wgpu_submit_dur = t_sub0.elapsed();
        let t_pres0 = std::time::Instant::now();
        output.present();
        let present_dur = t_pres0.elapsed();
        Ok((wgpu_submit_dur, present_dur))
    }

    /// Presents the cached `ui_overlay` texture directly onto the swapchain surface.
    pub fn present_overlay_to_surface(&mut self, clear_color: [f32; 4]) -> Result<(), String> {
        self.present_overlay_to_surface_timed(clear_color)
            .map(|_| ())
    }
}
