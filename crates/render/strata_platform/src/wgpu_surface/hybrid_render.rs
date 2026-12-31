//! Hybrid 2D + 3D + backdrop-filter command recording for [`WgpuWindowPresenter`].

use super::config::compute_viewports_3d_cache_key;
use super::{DisplayOffscreenTarget, WgpuWindowPresenter};
use strata_layout::Rect;
use strata_render::{Hardware2DFrame, HardwareRenderItem, Wgpu2DRenderer};

impl WgpuWindowPresenter {
    pub(super) fn ensure_display_offscreen_target(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        let format = self.renderer_2d.color_format();
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let recreate = self
            .display_offscreen
            .as_ref()
            .is_none_or(|o| o.width != w || o.height != h || o.format != format);
        if recreate {
            let dev = self.renderer_2d.device();
            let color = dev.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_hybrid_offscreen_color"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = color.create_view(&Default::default());
            let blit_bg = self.renderer_2d.create_blit_bind_group(&view);
            let rb = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strata_hybrid_offscreen_readback"),
                size: (padded * h) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.display_offscreen = Some(DisplayOffscreenTarget {
                width: w,
                height: h,
                format,
                color,
                view,
                blit_bg,
                readback: rb,
                padded_bytes_per_row: padded,
            });
            self.display_offscreen_valid = false;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn compute_hybrid_backdrop_cache_key(
        frame: &Hardware2DFrame,
        end_idx: usize,
        target_w: u32,
        target_h: u32,
        color_format: wgpu::TextureFormat,
        logical_w: f32,
        logical_h: f32,
        clear_color: [f32; 4],
        damage: Option<Rect>,
        effective_blur_px: f32,
        overlay_only_reuse_3d: bool,
    ) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let base_2d = Wgpu2DRenderer::hash_2d_items_prefix(
            frame,
            end_idx,
            target_w,
            target_h,
            color_format,
            logical_w,
            logical_h,
            Some(clear_color),
            damage,
            effective_blur_px,
        );
        base_2d.hash(&mut h);
        let end = end_idx.min(frame.items.len());
        for item in &frame.items[..end] {
            match item {
                HardwareRenderItem::Viewport3D { bounds, scene } => {
                    if !overlay_only_reuse_3d
                        && scene
                            .retained_handle()
                            .is_some_and(|rh| rh.gpu_extensions_animating())
                    {
                        return None;
                    }
                    bounds.x.to_bits().hash(&mut h);
                    bounds.y.to_bits().hash(&mut h);
                    bounds.width.to_bits().hash(&mut h);
                    bounds.height.to_bits().hash(&mut h);
                    scene.cache_fingerprint().hash(&mut h);
                }
                HardwareRenderItem::GpuSurface { .. } => {
                    return None;
                }
                _ => {}
            }
        }
        Some(h.finish())
    }

    #[allow(dead_code, clippy::too_many_arguments)]
    pub(super) fn render_hybrid_frame_to_view(
        &mut self,
        frame: &Hardware2DFrame,
        target_texture: Option<&wgpu::Texture>,
        target_view: &wgpu::TextureView,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
        dpr: f32,
        clear_color: [f32; 4],
        damage: Option<Rect>,
        overlay_only_reuse_3d: bool,
    ) {
        self.render_hybrid_frame_internal(
            frame,
            target_texture,
            target_view,
            target_w,
            target_h,
            logical_w,
            logical_h,
            dpr,
            clear_color,
            damage,
            false,
            overlay_only_reuse_3d,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_hybrid_frame_internal(
        &mut self,
        frame: &Hardware2DFrame,
        target_texture: Option<&wgpu::Texture>,
        target_view: &wgpu::TextureView,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
        dpr: f32,
        clear_color: [f32; 4],
        damage: Option<Rect>,
        copy_to_display_readback: bool,
        overlay_only_reuse_3d: bool,
    ) {
        self.render_hybrid_frame_internal_with_options(
            frame,
            target_texture,
            target_view,
            target_w,
            target_h,
            logical_w,
            logical_h,
            dpr,
            clear_color,
            damage,
            copy_to_display_readback,
            overlay_only_reuse_3d,
            false,
            false,
        );
    }

    /// Renders into persistent `display_offscreen` and blits to `target_view` in one encoder so
    /// subsequent partial-damage GPU-2D updates preserve undamaged pixels across swapchain cycles.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_hybrid_frame_internal_persistent(
        &mut self,
        frame: &Hardware2DFrame,
        target_view: &wgpu::TextureView,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
        dpr: f32,
        clear_color: [f32; 4],
        damage: Option<Rect>,
        overlay_only_reuse_3d: bool,
        preserve_offscreen_outside_damage: bool,
    ) {
        self.render_hybrid_frame_internal_with_options(
            frame,
            None,
            target_view,
            target_w,
            target_h,
            logical_w,
            logical_h,
            dpr,
            clear_color,
            damage,
            false,
            overlay_only_reuse_3d,
            true,
            preserve_offscreen_outside_damage,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_hybrid_frame_internal_with_options(
        &mut self,
        frame: &Hardware2DFrame,
        target_texture: Option<&wgpu::Texture>,
        target_view: &wgpu::TextureView,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
        dpr: f32,
        clear_color: [f32; 4],
        damage: Option<Rect>,
        copy_to_display_readback: bool,
        overlay_only_reuse_3d: bool,
        force_offscreen_blit: bool,
        preserve_offscreen_outside_damage: bool,
    ) {
        let w = target_w.max(1);
        let h = target_h.max(1);
        let need_offscreen_blit =
            force_offscreen_blit || (frame.has_backdrop_filters() && target_texture.is_none());
        if need_offscreen_blit {
            self.ensure_display_offscreen_target(w, h);
        }

        let (active_tex_owned, active_view_owned): (Option<wgpu::Texture>, Option<wgpu::TextureView>) =
            if need_offscreen_blit {
                let off = self.display_offscreen.as_ref().unwrap();
                (Some(off.color.clone()), Some(off.view.clone()))
            } else {
                (None, None)
            };
        let active_tex = active_tex_owned.as_ref().or(target_texture);
        let active_view = active_view_owned.as_ref().unwrap_or(target_view);

        self.renderer_2d
            .prepare_frame(frame, logical_w, logical_h, dpr);
        self.renderer_2d.prepare_backdrop_frame_for_items(frame);

        let shared_mode = self.renderer_2d.backdrop_blur_mode()
            == strata_render::BackdropBlurMode::SharedQuarterRes;
        let first_blurred_idx = if shared_mode {
            frame.items.iter().position(|it| {
                matches!(it, HardwareRenderItem::BackdropFilter { filter, .. }
                    if filter.operations.iter().any(|op| matches!(op, strata_style::effects::FilterOp::Blur(r) if r.is_finite() && *r > 0.05)))
            })
        } else {
            None
        };
        let effective_blur_px = if first_blurred_idx.is_some() {
            Wgpu2DRenderer::compute_shared_blur_radius_px(frame, w, h, logical_w, logical_h)
        } else {
            0.0
        };
        let prefix_key = first_blurred_idx.and_then(|first_idx| {
            Self::compute_hybrid_backdrop_cache_key(
                frame,
                first_idx,
                w,
                h,
                self.renderer_2d.color_format(),
                logical_w,
                logical_h,
                clear_color,
                damage,
                effective_blur_px,
                overlay_only_reuse_3d,
            )
        });
        let mut cache_key = if damage.is_none() {
            prefix_key
        } else {
            prefix_key.filter(|&k| self.renderer_2d.has_matching_shared_backdrop_cache(k, w, h))
        };

        let viewport_3d_count = frame
            .items
            .iter()
            .filter(|it| matches!(it, HardwareRenderItem::Viewport3D { .. }))
            .count();
        let color_fmt = self.renderer_2d.color_format();

        let mut encoder =
            self.renderer_2d
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("strata_hybrid_frame_encoder"),
                });
        let mut submit_count = 0u32;
        let mut pending_ts_slot: Option<usize> = None;
        let mut overlay_ts_slot: Option<usize> = self.renderer.acquire_overlay_timestamp_slot();
        let mut overlay_ts_written = false;
        let mut recorded_3d_in_encoder = false;
        let mut shared_pyramid_ready = false;

        let sx = w as f32 / logical_w.max(1.0);
        let sy = h as f32 / logical_h.max(1.0);
        let mut has_drawn = preserve_offscreen_outside_damage;
        let mut idx = 0usize;
        let n = frame.items.len();

        while idx < n {
            match &frame.items[idx] {
                HardwareRenderItem::Batch(_) => {
                    let start = idx;
                    while idx < n && matches!(frame.items[idx], HardwareRenderItem::Batch(_)) {
                        idx += 1;
                    }
                    let clear = if !has_drawn { Some(clear_color) } else { None };
                    let ts_range = if !overlay_ts_written {
                        overlay_ts_slot
                            .and_then(|s| self.renderer.timestamp_query_set(s).map(|qs| (qs, 4, 5)))
                    } else {
                        None
                    };
                    if self.renderer_2d.record_batch_slice_to_view_with_timestamps(
                        &mut encoder,
                        frame,
                        start..idx,
                        active_view,
                        w,
                        h,
                        logical_w,
                        logical_h,
                        clear,
                        damage,
                        ts_range,
                    ) {
                        overlay_ts_written = true;
                    }
                    has_drawn = true;
                }
                HardwareRenderItem::Viewport3D { bounds, scene } => {
                    let vp = [
                        bounds.x * sx,
                        bounds.y * sy,
                        bounds.width * sx,
                        bounds.height * sy,
                    ];
                    let covers_full_surface = bounds.x <= 0.5
                        && bounds.y <= 0.5
                        && (bounds.x + bounds.width) >= logical_w - 0.5
                        && (bounds.y + bounds.height) >= logical_h - 0.5;
                    let animated_extensions = scene
                        .retained_handle()
                        .is_some_and(|h| h.gpu_extensions_animating());
                    let use_scene3d_cache =
                        viewport_3d_count == 1 && (!animated_extensions || overlay_only_reuse_3d);

                    if use_scene3d_cache {
                        let key = compute_viewports_3d_cache_key(
                            &[(vp, scene.as_ref())],
                            w,
                            h,
                            color_fmt,
                        );
                        let cache_hit = self.scene3d_cache.as_ref().is_some_and(|c| {
                            c.width == w && c.height == h && c.format == color_fmt && c.cache_key == key
                        });
                        if cache_hit {
                            self.scene3d_cache_hits += 1;
                        } else {
                            self.scene3d_cache_misses += 1;
                            self.ensure_scene3d_cache(w, h, color_fmt);
                            if let Some(ref mut cache) = self.scene3d_cache {
                                let ts = self.renderer.record_scene_and_overlay_to_view(
                                    &mut encoder,
                                    scene,
                                    &cache.view,
                                    w,
                                    h,
                                    Some(vp),
                                    false,
                                    None,
                                );
                                pending_ts_slot = ts;
                                recorded_3d_in_encoder = true;
                                cache.cache_key = key;
                            }
                        }
                        if !has_drawn && !covers_full_surface {
                            self.renderer_2d.record_batch_slice_to_view(
                                &mut encoder,
                                frame,
                                0..0,
                                active_view,
                                w,
                                h,
                                logical_w,
                                logical_h,
                                Some(clear_color),
                                damage,
                            );
                            has_drawn = true;
                        }
                        if let Some(ref cache) = self.scene3d_cache {
                            let (mut sc_x0, mut sc_y0, mut sc_x1, mut sc_y1) = (
                                (vp[0].floor().max(0.0) as u32).min(w),
                                (vp[1].floor().max(0.0) as u32).min(h),
                                ((vp[0] + vp[2]).ceil().max(0.0) as u32).min(w),
                                ((vp[1] + vp[3]).ceil().max(0.0) as u32).min(h),
                            );
                            if let Some(dmg) = damage {
                                let dx0 = ((dmg.x * sx).floor().max(0.0) as u32).min(w);
                                let dy0 = ((dmg.y * sy).floor().max(0.0) as u32).min(h);
                                let dx1 =
                                    (((dmg.x + dmg.width) * sx).ceil().max(0.0) as u32).min(w);
                                let dy1 =
                                    (((dmg.y + dmg.height) * sy).ceil().max(0.0) as u32).min(h);
                                sc_x0 = sc_x0.max(dx0);
                                sc_y0 = sc_y0.max(dy0);
                                sc_x1 = sc_x1.min(dx1);
                                sc_y1 = sc_y1.min(dy1);
                            }
                            let scissor = [
                                sc_x0,
                                sc_y0,
                                sc_x1.saturating_sub(sc_x0),
                                sc_y1.saturating_sub(sc_y0),
                            ];
                            let clear = if !has_drawn { Some(clear_color) } else { None };
                            self.renderer_2d.record_blit_texture_to_view_scissored(
                                &mut encoder,
                                &cache.blit_bg,
                                active_view,
                                clear,
                                scissor,
                            );
                        }
                        has_drawn = true;
                    } else {
                        self.scene3d_cache_misses += 1;
                        if animated_extensions && !overlay_only_reuse_3d {
                            if let Some(ref mut cache) = self.scene3d_cache {
                                cache.cache_key = 0;
                            }
                        }
                        // Flush only if a prior Viewport3D already wrote to Wgpu3DRenderer's shared
                        // camera/instance uniform buffers in this encoder.
                        if recorded_3d_in_encoder {
                            if overlay_ts_written && overlay_ts_slot != pending_ts_slot {
                                if let Some(oslot) = overlay_ts_slot {
                                    self.renderer
                                        .resolve_overlay_timestamp_slot(&mut encoder, oslot);
                                }
                            }
                            self.renderer_2d.queue().submit(Some(encoder.finish()));
                            let finished_3d = pending_ts_slot.take();
                            self.renderer.finish_timestamp_slot(finished_3d);
                            if overlay_ts_written {
                                let finished_ov = overlay_ts_slot.take();
                                if finished_ov != finished_3d {
                                    self.renderer.finish_timestamp_slot(finished_ov);
                                }
                                overlay_ts_written = false;
                            }
                            submit_count += 1;
                            encoder = self.renderer_2d.device().create_command_encoder(
                                &wgpu::CommandEncoderDescriptor {
                                    label: Some("strata_hybrid_frame_encoder_cont"),
                                },
                            );
                        }
                        if !has_drawn && !covers_full_surface {
                            self.renderer_2d.record_batch_slice_to_view(
                                &mut encoder,
                                frame,
                                0..0,
                                active_view,
                                w,
                                h,
                                logical_w,
                                logical_h,
                                Some(clear_color),
                                damage,
                            );
                            has_drawn = true;
                        }
                        let ts = if !has_drawn {
                            self.renderer.record_scene_and_overlay_to_view(
                                &mut encoder,
                                scene,
                                active_view,
                                w,
                                h,
                                Some(vp),
                                false,
                                None,
                            )
                        } else {
                            self.renderer.record_scene_preserving_color_to_view(
                                &mut encoder,
                                scene,
                                active_view,
                                w,
                                h,
                                Some(vp),
                                false,
                            )
                        };
                        pending_ts_slot = ts;
                        recorded_3d_in_encoder = true;
                        has_drawn = true;
                    }
                    // If a later 3D viewport renders after an earlier backdrop layer, rebuild
                    // the shared blur snapshot for panels above this viewport.
                    if shared_pyramid_ready {
                        shared_pyramid_ready = false;
                        cache_key = None;
                    }
                    idx += 1;
                }
                HardwareRenderItem::GpuSurface { bounds, callback } => {
                    if has_drawn {
                        if overlay_ts_written && overlay_ts_slot != pending_ts_slot {
                            if let Some(oslot) = overlay_ts_slot {
                                self.renderer
                                    .resolve_overlay_timestamp_slot(&mut encoder, oslot);
                            }
                        }
                        self.renderer_2d.queue().submit(Some(encoder.finish()));
                        let finished_3d = pending_ts_slot.take();
                        self.renderer.finish_timestamp_slot(finished_3d);
                        if overlay_ts_written {
                            let finished_ov = overlay_ts_slot.take();
                            if finished_ov != finished_3d {
                                self.renderer.finish_timestamp_slot(finished_ov);
                            }
                            overlay_ts_written = false;
                        }
                        submit_count += 1;
                        encoder = self.renderer_2d.device().create_command_encoder(
                            &wgpu::CommandEncoderDescriptor {
                                label: Some("strata_hybrid_frame_encoder_post_gpu_surface"),
                            },
                        );
                        recorded_3d_in_encoder = false;
                    }
                    let phys_bounds = strata_layout::Rect {
                        x: bounds.x * sx,
                        y: bounds.y * sy,
                        width: bounds.width * sx,
                        height: bounds.height * sy,
                    };
                    let mut ctx = strata_render::custom_shader::GpuRenderContext {
                        viewport_bounds: phys_bounds,
                        delta_time: 0.0,
                        frame_index: 0,
                        user_data: Some(&self.renderer as &dyn std::any::Any),
                    };
                    callback.invoke(&mut ctx);
                    if shared_pyramid_ready {
                        shared_pyramid_ready = false;
                        cache_key = None;
                    }
                    idx += 1;
                }
                HardwareRenderItem::BackdropFilter {
                    bounds,
                    radius,
                    filter,
                    clip_rect,
                } => {
                    let effective_clip = match damage {
                        Some(d) => match clip_rect.intersect(d) {
                            Some(r) => r,
                            None => {
                                idx += 1;
                                continue;
                            }
                        },
                        None => *clip_rect,
                    };
                    if !has_drawn {
                        self.renderer_2d.record_batch_slice_to_view(
                            &mut encoder,
                            frame,
                            0..0,
                            active_view,
                            w,
                            h,
                            logical_w,
                            logical_h,
                            Some(clear_color),
                            damage,
                        );
                        has_drawn = true;
                    }
                    if let Some(src_tex) = active_tex {
                        if shared_mode {
                            let needs_blur = filter.operations.iter().any(|op| {
                                matches!(op, strata_style::effects::FilterOp::Blur(r) if r.is_finite() && *r > 0.05)
                            });
                            if needs_blur && !shared_pyramid_ready {
                                self.renderer_2d.record_shared_backdrop_blur_pyramid(
                                    &mut encoder,
                                    src_tex,
                                    w,
                                    h,
                                    effective_blur_px,
                                    cache_key,
                                );
                                shared_pyramid_ready = true;
                            }
                            self.renderer_2d.record_shared_backdrop_composite(
                                &mut encoder,
                                src_tex,
                                active_view,
                                w,
                                h,
                                logical_w,
                                logical_h,
                                *bounds,
                                *radius,
                                filter,
                                effective_clip,
                            );
                        } else {
                            self.renderer_2d.record_backdrop_filter_to_target(
                                &mut encoder,
                                src_tex,
                                active_view,
                                w,
                                h,
                                logical_w,
                                logical_h,
                                *bounds,
                                *radius,
                                filter,
                                effective_clip,
                            );
                        }
                    }
                    idx += 1;
                }
            }
        }

        if !has_drawn {
            self.renderer_2d.record_batch_slice_to_view(
                &mut encoder,
                frame,
                0..0,
                active_view,
                w,
                h,
                logical_w,
                logical_h,
                Some(clear_color),
                damage,
            );
        }

        if need_offscreen_blit {
            let blit_bg = &self.display_offscreen.as_ref().unwrap().blit_bg;
            let blit_ts = if !overlay_ts_written {
                overlay_ts_slot.and_then(|s| {
                    self.renderer
                        .timestamp_query_set(s)
                        .map(|qs| wgpu::RenderPassTimestampWrites {
                            query_set: qs,
                            beginning_of_pass_write_index: Some(4),
                            end_of_pass_write_index: Some(5),
                        })
                })
            } else {
                None
            };
            if blit_ts.is_some() {
                overlay_ts_written = true;
            }
            self.renderer_2d
                .record_blit_texture_to_view_with_ts(&mut encoder, blit_bg, target_view, blit_ts);
        }

        if copy_to_display_readback {
            if let Some(ref off) = self.display_offscreen {
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: &off.color,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &off.readback,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(off.padded_bytes_per_row),
                            rows_per_image: Some(h),
                        },
                    },
                    wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }

        if overlay_ts_written && overlay_ts_slot != pending_ts_slot {
            if let Some(oslot) = overlay_ts_slot {
                self.renderer
                    .resolve_overlay_timestamp_slot(&mut encoder, oslot);
            }
        }
        self.renderer_2d.queue().submit(Some(encoder.finish()));
        let finished_3d = pending_ts_slot.take();
        self.renderer.finish_timestamp_slot(finished_3d);
        let ov_slot = overlay_ts_slot.take();
        if overlay_ts_written && ov_slot != finished_3d {
            self.renderer.finish_timestamp_slot(ov_slot);
        } else if ov_slot.is_some() && ov_slot != finished_3d {
            self.renderer.release_timestamp_slot(ov_slot);
        }
        submit_count += 1;
        self.renderer_2d.set_last_frame_submit_count(submit_count);
    }
}
