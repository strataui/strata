use super::types::{
    BackdropBlurUniformData, BackdropCompositeUniformData, KawaseBlurUniformData,
    Wgpu2DRenderer,
};
use strata_layout::Rect;

impl Wgpu2DRenderer {
    /// Executes a standalone GPU backdrop-filter pass (separable Gaussian blur + CSS vibrancy
    /// color filters + per-corner rounded-rectangle SDF clipping) sampling pixels directly from
    /// `source_texture` and compositing onto `target_view` in a single `queue.submit()`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_backdrop_filter_to_target(
        &mut self,
        source_texture: &wgpu::Texture,
        target_view: &wgpu::TextureView,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
        bounds: Rect,
        radius: strata_style::types::BorderRadius,
        filter: &strata_style::effects::BackdropFilter,
        clip_rect: Rect,
    ) {
        if filter.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        self.begin_backdrop_frame(2, 0, 1);
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_backdrop_encoder"),
            });
        self.record_backdrop_filter_to_target(
            &mut enc,
            source_texture,
            target_view,
            target_w,
            target_h,
            logical_w,
            logical_h,
            bounds,
            radius,
            filter,
            clip_rect,
        );
        self.queue.submit(Some(enc.finish()));
    }

    /// Records an exact per-panel GPU backdrop-filter pass (copy + horizontal Gaussian blur +
    /// vertical Gaussian blur + rounded-rect vibrancy composite) into `encoder` with **zero**
    /// `queue.submit()` calls using disjoint dynamic uniform offsets.
    #[allow(clippy::too_many_arguments)]
    pub fn record_backdrop_filter_to_target(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        source_texture: &wgpu::Texture,
        target_view: &wgpu::TextureView,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
        bounds: Rect,
        radius: strata_style::types::BorderRadius,
        filter: &strata_style::effects::BackdropFilter,
        clip_rect: Rect,
    ) {
        if filter.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let w = target_w.max(1);
        let h = target_h.max(1);
        let sx = w as f32 / logical_w.max(1.0);
        let sy = h as f32 / logical_h.max(1.0);
        let avg_scale = ((sx + sy) * 0.5).max(0.01);

        let Some(visible) = bounds.intersect(clip_rect) else {
            return;
        };
        let sc_x0 = (visible.x * sx).floor().clamp(0.0, w as f32) as u32;
        let sc_y0 = (visible.y * sy).floor().clamp(0.0, h as f32) as u32;
        let sc_x1 = (visible.max_x() * sx).ceil().clamp(0.0, w as f32) as u32;
        let sc_y1 = (visible.max_y() * sy).ceil().clamp(0.0, h as f32) as u32;
        if sc_x1 <= sc_x0 || sc_y1 <= sc_y0 {
            return;
        }

        let (
            raw_blur_px,
            saturate,
            brightness,
            contrast,
            grayscale,
            invert,
            sepia,
            hue_rotate_deg,
            opacity,
        ) = Self::parse_backdrop_filter_params(filter, avg_scale);

        let blur_radius_px = raw_blur_px.clamp(0.0, 64.0 * avg_scale);
        let pad_px = (blur_radius_px * 1.5).ceil() as u32;
        let cp_x0 = sc_x0.saturating_sub(pad_px);
        let cp_y0 = sc_y0.saturating_sub(pad_px);
        let cp_x1 = (sc_x1 + pad_px).min(w);
        let cp_y1 = (sc_y1 + pad_px).min(h);
        if cp_x1 <= cp_x0 || cp_y1 <= cp_y0 {
            return;
        }

        self.ensure_backdrop_targets(w, h);

        let uv_min = [
            (cp_x0 as f32 + 0.5) / w as f32,
            (cp_y0 as f32 + 0.5) / h as f32,
        ];
        let uv_max = [
            (cp_x1 as f32 - 0.5).max(cp_x0 as f32 + 0.5) / w as f32,
            (cp_y1 as f32 - 0.5).max(cp_y0 as f32 + 0.5) / h as f32,
        ];

        let comp_uni = BackdropCompositeUniformData {
            viewport_px: [w as f32, h as f32],
            _pad0: [0.0, 0.0],
            rect_xywh: [
                bounds.x * sx,
                bounds.y * sy,
                bounds.width * sx,
                bounds.height * sy,
            ],
            radii: [
                radius.top_left * avg_scale,
                radius.top_right * avg_scale,
                radius.bottom_right * avg_scale,
                radius.bottom_left * avg_scale,
            ],
            color_params0: [saturate, brightness, contrast, grayscale],
            color_params1: [invert, sepia, hue_rotate_deg.to_radians(), opacity],
        };
        let comp_off = self.alloc_composite_uniform_offset(&comp_uni);

        let use_blur = blur_radius_px > 0.05;
        let (h_off, v_off) = if use_blur {
            let footprint = (blur_radius_px * 1.5).max(1.0);
            let taps = footprint.ceil().clamp(1.0, 16.0);
            let stride = (footprint / taps).max(1.0);
            let sigma_in_taps = ((blur_radius_px * 0.5).max(0.5)) / stride;
            let h_uni = BackdropBlurUniformData {
                texel_dir: [stride / w as f32, 0.0],
                sigma: sigma_in_taps,
                taps,
                uv_min,
                uv_max,
            };
            let v_uni = BackdropBlurUniformData {
                texel_dir: [0.0, stride / h as f32],
                sigma: sigma_in_taps,
                taps,
                uv_min,
                uv_max,
            };
            (
                self.alloc_blur_uniform_offset(&h_uni),
                self.alloc_blur_uniform_offset(&v_uni),
            )
        } else {
            (0, 0)
        };

        let targets = self.backdrop_targets.as_ref().unwrap();

        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: source_texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: cp_x0,
                    y: cp_y0,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &targets.src_tex,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: cp_x0,
                    y: cp_y0,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: cp_x1 - cp_x0,
                height: cp_y1 - cp_y0,
                depth_or_array_layers: 1,
            },
        );

        if use_blur {
            // Horizontal Gaussian blur: src_tex -> ping_view (no mid-frame submit!)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_backdrop_hblur"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &targets.ping_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_scissor_rect(cp_x0, cp_y0, cp_x1 - cp_x0, cp_y1 - cp_y0);
                pass.set_pipeline(&self.backdrop_blur_pipeline);
                pass.set_bind_group(0, &targets.src_blur_bg, &[h_off]);
                pass.draw(0..3, 0..1);
            }
            // Vertical Gaussian blur: ping_view -> pong_view
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_backdrop_vblur"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &targets.pong_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_scissor_rect(sc_x0, sc_y0, sc_x1 - sc_x0, sc_y1 - sc_y0);
                pass.set_pipeline(&self.backdrop_blur_pipeline);
                pass.set_bind_group(0, &targets.ping_blur_bg, &[v_off]);
                pass.draw(0..3, 0..1);
            }
            // Rounded-Rect Vibrancy Composite: pong_view -> target_view
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_backdrop_composite"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_scissor_rect(sc_x0, sc_y0, sc_x1 - sc_x0, sc_y1 - sc_y0);
                pass.set_pipeline(&self.backdrop_composite_pipeline);
                pass.set_bind_group(0, &targets.pong_comp_bg, &[comp_off]);
                pass.draw(0..3, 0..1);
            }
        } else {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_backdrop_color_composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_scissor_rect(sc_x0, sc_y0, sc_x1 - sc_x0, sc_y1 - sc_y0);
            pass.set_pipeline(&self.backdrop_composite_pipeline);
            pass.set_bind_group(0, &targets.src_comp_bg, &[comp_off]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Returns `true` if the cached shared quarter-resolution backdrop blur pyramid matches
    /// `key` and the requested output dimensions and color format.
    pub fn has_matching_shared_backdrop_cache(
        &self,
        key: u64,
        target_w: u32,
        target_h: u32,
    ) -> bool {
        let w = target_w.max(1);
        let h = target_h.max(1);
        self.shared_backdrop_cache_key == Some(key)
            && self
                .shared_backdrop_targets
                .as_ref()
                .is_some_and(|t| t.width == w && t.height == h && t.format == self.color_format)
    }

    /// Builds (or reuses from cache) the shared 1/4-resolution Dual-Kawase `quarter_blur_tex`
    /// inside `encoder` with zero `queue.submit()`.
    ///
    /// Returns `true` on a cache hit (0 copies, 0 blur passes), or `false` when the pyramid
    /// was regenerated.
    #[allow(clippy::too_many_arguments)]
    pub fn record_shared_backdrop_blur_pyramid(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        source_texture: &wgpu::Texture,
        target_w: u32,
        target_h: u32,
        effective_blur_px: f32,
        cache_key: Option<u64>,
    ) -> bool {
        let w = target_w.max(1);
        let h = target_h.max(1);
        if let Some(key) = cache_key {
            let valid = self.shared_backdrop_cache_key == Some(key)
                && self.shared_backdrop_targets.as_ref().is_some_and(|t| {
                    t.width == w && t.height == h && t.format == self.color_format
                });
            if valid {
                self.backdrop_cache_hits += 1;
                return true;
            }
        }

        self.backdrop_cache_misses += 1;
        self.ensure_shared_backdrop_targets(w, h);

        let (half_w, half_h, quarter_w, quarter_h, eighth_w, eighth_h) = {
            let st = self.shared_backdrop_targets.as_ref().unwrap();
            (
                st.half_w,
                st.half_h,
                st.quarter_w,
                st.quarter_h,
                st.eighth_w,
                st.eighth_h,
            )
        };

        let use_eighth = effective_blur_px > 8.0 && eighth_w >= 2 && eighth_h >= 2;
        let down0_off = self.alloc_kawase_uniform_offset(&KawaseBlurUniformData {
            halfpixel: [0.5 / w as f32, 0.5 / h as f32],
            offset: 1.0,
            _pad: 0.0,
        });
        let down1_off = self.alloc_kawase_uniform_offset(&KawaseBlurUniformData {
            halfpixel: [0.5 / half_w as f32, 0.5 / half_h as f32],
            offset: (effective_blur_px / 10.0).clamp(0.75, 1.75),
            _pad: 0.0,
        });
        let (down2_off, up_off) = if use_eighth {
            let d2 = self.alloc_kawase_uniform_offset(&KawaseBlurUniformData {
                halfpixel: [0.5 / quarter_w as f32, 0.5 / quarter_h as f32],
                offset: (effective_blur_px / 12.0).clamp(0.75, 2.0),
                _pad: 0.0,
            });
            let u = self.alloc_kawase_uniform_offset(&KawaseBlurUniformData {
                halfpixel: [0.5 / eighth_w as f32, 0.5 / eighth_h as f32],
                offset: (effective_blur_px / 10.0).clamp(0.75, 2.0),
                _pad: 0.0,
            });
            (d2, u)
        } else {
            let u = self.alloc_kawase_uniform_offset(&KawaseBlurUniformData {
                halfpixel: [0.5 / quarter_w as f32, 0.5 / quarter_h as f32],
                offset: (effective_blur_px / 6.0).clamp(0.5, 1.8),
                _pad: 0.0,
            });
            (0, u)
        };

        let st = self.shared_backdrop_targets.as_ref().unwrap();

        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: source_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &st.src_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );

        // Pass 1: Full-res -> 1/2-res downsample
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_kawase_down_half"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &st.half_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.backdrop_kawase_down_pipeline);
            pass.set_bind_group(0, &st.src_down_bg, &[down0_off]);
            pass.draw(0..3, 0..1);
        }

        // Pass 2: 1/2-res -> 1/4-res downsample
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_kawase_down_quarter"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &st.quarter_a_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.backdrop_kawase_down_pipeline);
            pass.set_bind_group(0, &st.half_down_bg, &[down1_off]);
            pass.draw(0..3, 0..1);
        }

        if use_eighth {
            // Pass 3: 1/4-res -> 1/8-res downsample
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_kawase_down_eighth"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &st.eighth_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&self.backdrop_kawase_down_pipeline);
                pass.set_bind_group(0, &st.quarter_down_bg, &[down2_off]);
                pass.draw(0..3, 0..1);
            }
            // Pass 4: 1/8-res -> 1/4-res upsample (Dual-Kawase tent)
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_kawase_up_quarter_from_eighth"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &st.quarter_blur_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&self.backdrop_kawase_up_pipeline);
                pass.set_bind_group(0, &st.eighth_up_bg, &[up_off]);
                pass.draw(0..3, 0..1);
            }
        } else {
            // Pass 3: 1/4-res -> 1/4-res Dual-Kawase tent smoothing
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_kawase_up_quarter"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &st.quarter_blur_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.backdrop_kawase_up_pipeline);
            pass.set_bind_group(0, &st.quarter_up_bg, &[up_off]);
            pass.draw(0..3, 0..1);
        }

        self.shared_backdrop_cache_key = cache_key;
        false
    }

    /// Composites a single panel's rounded-rectangle vibrancy backdrop from the shared 1/4-res
    /// cached blur texture (or sharp unblurred pixels for color-only panels with `blur == 0`).
    #[allow(clippy::too_many_arguments)]
    pub fn record_shared_backdrop_composite(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        source_texture: &wgpu::Texture,
        target_view: &wgpu::TextureView,
        target_w: u32,
        target_h: u32,
        logical_w: f32,
        logical_h: f32,
        bounds: Rect,
        radius: strata_style::types::BorderRadius,
        filter: &strata_style::effects::BackdropFilter,
        clip_rect: Rect,
    ) {
        if filter.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let w = target_w.max(1);
        let h = target_h.max(1);
        let sx = w as f32 / logical_w.max(1.0);
        let sy = h as f32 / logical_h.max(1.0);
        let avg_scale = ((sx + sy) * 0.5).max(0.01);

        let Some(visible) = bounds.intersect(clip_rect) else {
            return;
        };
        let sc_x0 = (visible.x * sx).floor().clamp(0.0, w as f32) as u32;
        let sc_y0 = (visible.y * sy).floor().clamp(0.0, h as f32) as u32;
        let sc_x1 = (visible.max_x() * sx).ceil().clamp(0.0, w as f32) as u32;
        let sc_y1 = (visible.max_y() * sy).ceil().clamp(0.0, h as f32) as u32;
        if sc_x1 <= sc_x0 || sc_y1 <= sc_y0 {
            return;
        }

        let (
            blur_radius_px,
            saturate,
            brightness,
            contrast,
            grayscale,
            invert,
            sepia,
            hue_rotate_deg,
            opacity,
        ) = Self::parse_backdrop_filter_params(filter, avg_scale);

        self.ensure_shared_backdrop_targets(w, h);
        let comp_uni = BackdropCompositeUniformData {
            viewport_px: [w as f32, h as f32],
            _pad0: [0.0, 0.0],
            rect_xywh: [
                bounds.x * sx,
                bounds.y * sy,
                bounds.width * sx,
                bounds.height * sy,
            ],
            radii: [
                radius.top_left * avg_scale,
                radius.top_right * avg_scale,
                radius.bottom_right * avg_scale,
                radius.bottom_left * avg_scale,
            ],
            color_params0: [saturate, brightness, contrast, grayscale],
            color_params1: [invert, sepia, hue_rotate_deg.to_radians(), opacity],
        };
        let comp_off = self.alloc_composite_uniform_offset(&comp_uni);

        let st = self.shared_backdrop_targets.as_ref().unwrap();
        let bg = if blur_radius_px > 0.05 {
            &st.shared_comp_bg
        } else {
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: source_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: sc_x0,
                        y: sc_y0,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &st.src_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: sc_x0,
                        y: sc_y0,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: sc_x1 - sc_x0,
                    height: sc_y1 - sc_y0,
                    depth_or_array_layers: 1,
                },
            );
            &st.src_comp_bg
        };

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("strata_2d_shared_backdrop_composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_scissor_rect(sc_x0, sc_y0, sc_x1 - sc_x0, sc_y1 - sc_y0);
        pass.set_pipeline(&self.backdrop_composite_pipeline);
        pass.set_bind_group(0, bg, &[comp_off]);
        pass.draw(0..3, 0..1);
    }
}
