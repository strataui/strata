use super::stencil::Offscreen2DTarget;
use super::types::Wgpu2DRenderer;
use crate::gpu_pipeline::{Hardware2DFrame, HardwareRenderItem};
use strata_layout::Rect;

impl Wgpu2DRenderer {
    /// Records a fullscreen texture blit into `encoder` using a pre-built bind group from
    /// [`Self::create_blit_bind_group`] with zero `queue.submit()`.
    pub fn record_blit_texture_to_view(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_bg: &wgpu::BindGroup,
        target_view: &wgpu::TextureView,
    ) {
        self.record_blit_texture_to_view_with_ts(encoder, src_bg, target_view, None);
    }

    /// Records a fullscreen texture blit into `encoder` with optional GPU render-pass timestamps.
    pub fn record_blit_texture_to_view_with_ts(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_bg: &wgpu::BindGroup,
        target_view: &wgpu::TextureView,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("strata_2d_backdrop_blit_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.backdrop_blit_pipeline);
        pass.set_bind_group(0, src_bg, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Records a scissored texture blit into `encoder`, optionally clearing the target first or
    /// preserving previously rendered 2D layers outside `scissor` (used to blit cached 3D
    /// viewports in hybrid single-pass GPU 2D+3D compositing).
    pub fn record_blit_texture_to_view_scissored(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_bg: &wgpu::BindGroup,
        target_view: &wgpu::TextureView,
        clear_color: Option<[f32; 4]>,
        scissor: [u32; 4],
    ) {
        if scissor[2] == 0 || scissor[3] == 0 {
            return;
        }
        let load = match clear_color {
            Some(c) => wgpu::LoadOp::Clear(wgpu::Color {
                r: c[0] as f64,
                g: c[1] as f64,
                b: c[2] as f64,
                a: c[3] as f64,
            }),
            None => wgpu::LoadOp::Load,
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("strata_2d_scissored_blit_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
        pass.set_pipeline(&self.backdrop_blit_pipeline);
        pass.set_bind_group(0, src_bg, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Blits `src_view` directly onto `target_view` using a fullscreen triangle pass.
    pub fn blit_texture_to_view(
        &self,
        src_view: &wgpu::TextureView,
        target_view: &wgpu::TextureView,
    ) {
        let bg = self.create_blit_bind_group(src_view);
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_backdrop_blit_encoder"),
            });
        self.record_blit_texture_to_view(&mut enc, &bg, target_view);
        self.queue.submit(Some(enc.finish()));
    }

    fn ensure_offscreen_target(&mut self, w: u32, h: u32) {
        let w = w.max(1);
        let h = h.max(1);
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = w * 4;
        let padded = unpadded.div_ceil(align) * align;

        let recreate = self
            .offscreen
            .as_ref()
            .is_none_or(|o| o.width != w || o.height != h || o.format != self.color_format);
        if recreate {
            let color = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_2d_offscreen_color"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = color.create_view(&Default::default());
            let blit_bg = self.create_blit_bind_group(&view);
            let rb = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strata_2d_offscreen_readback"),
                size: (padded * h) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.offscreen = Some(Offscreen2DTarget {
                width: w,
                height: h,
                format: self.color_format,
                color,
                view,
                blit_bg,
                readback: rb,
                padded_bytes_per_row: padded,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_frame_items_into_offscreen(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Hardware2DFrame,
        w: u32,
        h: u32,
        logical_w: f32,
        logical_h: f32,
        clear_color: Option<[f32; 4]>,
        damage: Option<Rect>,
    ) {
        self.ensure_offscreen_target(w, h);
        self.prepare_backdrop_frame_for_items(frame);
        let target_view = self.offscreen.as_ref().unwrap().view.clone();
        let target_tex = self.offscreen.as_ref().unwrap().color.clone();

        let shared_mode =
            self.backdrop_blur_mode == crate::blur::BackdropBlurMode::SharedQuarterRes;
        let first_blurred_idx = if shared_mode {
            frame.items.iter().position(|it| {
                matches!(it, HardwareRenderItem::BackdropFilter { filter, .. }
                    if filter.operations.iter().any(|op| matches!(op, strata_style::effects::FilterOp::Blur(r) if r.is_finite() && *r > 0.05)))
            })
        } else {
            None
        };
        let effective_blur_px = if first_blurred_idx.is_some() {
            Self::compute_shared_blur_radius_px(frame, w, h, logical_w, logical_h)
        } else {
            0.0
        };
        let prefix_key = first_blurred_idx.map(|first_idx| {
            Self::hash_2d_items_prefix(
                frame,
                first_idx,
                w,
                h,
                self.color_format,
                logical_w,
                logical_h,
                clear_color,
                damage,
                effective_blur_px,
            )
        });
        let cache_key = if damage.is_none() {
            prefix_key
        } else {
            prefix_key.filter(|&k| self.has_matching_shared_backdrop_cache(k, w, h))
        };
        let mut shared_pyramid_ready = false;

        let mut has_drawn = false;
        let mut idx = 0usize;
        let n = frame.items.len();
        while idx < n {
            match &frame.items[idx] {
                HardwareRenderItem::Batch(_) => {
                    let start = idx;
                    while idx < n && matches!(frame.items[idx], HardwareRenderItem::Batch(_)) {
                        idx += 1;
                    }
                    let clear = if !has_drawn { clear_color } else { None };
                    self.record_batch_slice_to_view(
                        encoder,
                        frame,
                        start..idx,
                        &target_view,
                        w,
                        h,
                        logical_w,
                        logical_h,
                        clear,
                        damage,
                    );
                    has_drawn = true;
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
                        self.record_batch_slice_to_view(
                            encoder,
                            frame,
                            0..0,
                            &target_view,
                            w,
                            h,
                            logical_w,
                            logical_h,
                            clear_color,
                            damage,
                        );
                        has_drawn = true;
                    }
                    if shared_mode {
                        let needs_blur = filter.operations.iter().any(|op| {
                            matches!(op, strata_style::effects::FilterOp::Blur(r) if r.is_finite() && *r > 0.05)
                        });
                        if needs_blur && !shared_pyramid_ready {
                            self.record_shared_backdrop_blur_pyramid(
                                encoder,
                                &target_tex,
                                w,
                                h,
                                effective_blur_px,
                                cache_key,
                            );
                            shared_pyramid_ready = true;
                        }
                        self.record_shared_backdrop_composite(
                            encoder,
                            &target_tex,
                            &target_view,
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
                        self.record_backdrop_filter_to_target(
                            encoder,
                            &target_tex,
                            &target_view,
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
                    idx += 1;
                }
                _ => {
                    idx += 1;
                }
            }
        }
        if !has_drawn {
            self.record_batch_slice_to_view(
                encoder,
                frame,
                0..0,
                &target_view,
                w,
                h,
                logical_w,
                logical_h,
                clear_color,
                damage,
            );
        }
    }

    /// Compiles `list` with `collector` and renders all 2D GPU batches (`GpuBatch`, `GpuPathBatch`,
    /// `GpuSlugTextPipeline`, [`GpuStencilClipPipeline`] clip masks, and `BackdropFilter` blur/vibrancy
    /// passes) directly into `target_view` in a single `CommandEncoder` and single `queue.submit()`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_display_list_to_view(
        &mut self,
        collector: &mut crate::gpu_pipeline::UnifiedGpuCollector,
        list: &crate::compositor::DisplayList,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        dpr: f32,
        clear_color: Option<[f32; 4]>,
        damage: Option<Rect>,
    ) -> crate::gpu_pipeline::GpuBatchSummary {
        let frame = collector.collect_hardware_frame(list, damage);
        self.prepare_frame(
            &frame,
            collector.viewport_width,
            collector.viewport_height,
            dpr,
        );
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_frame_encoder"),
            });
        if frame.has_backdrop_filters() {
            let w = target_width.max(1);
            let h = target_height.max(1);
            self.record_frame_items_into_offscreen(
                &mut encoder,
                &frame,
                w,
                h,
                collector.viewport_width,
                collector.viewport_height,
                clear_color,
                damage,
            );
            let blit_bg = &self.offscreen.as_ref().unwrap().blit_bg;
            self.record_blit_texture_to_view(&mut encoder, blit_bg, target_view);
        } else {
            self.record_batch_slice_to_view(
                &mut encoder,
                &frame,
                0..frame.items.len(),
                target_view,
                target_width,
                target_height,
                collector.viewport_width,
                collector.viewport_height,
                clear_color,
                damage,
            );
        }
        self.queue.submit(Some(encoder.finish()));
        self.last_frame_submit_count = 1;
        frame.summary
    }

    /// Renders `list` into a reusable hardware offscreen texture and reads back RGBA/BGRA bytes
    /// (matching [`Self::color_format`]) when `readback` is `true`, using a single `CommandEncoder`
    /// and a single `queue.submit()`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_display_list_offscreen(
        &mut self,
        collector: &mut crate::gpu_pipeline::UnifiedGpuCollector,
        list: &crate::compositor::DisplayList,
        width: u32,
        height: u32,
        dpr: f32,
        clear_color: [f32; 4],
        damage: Option<Rect>,
        readback: bool,
    ) -> Result<(crate::gpu_pipeline::GpuBatchSummary, Vec<u8>), String> {
        let frame = collector.collect_hardware_frame(list, damage);
        self.render_hardware_frame_offscreen(
            &frame,
            collector.viewport_width,
            collector.viewport_height,
            width,
            height,
            dpr,
            clear_color,
            damage,
            readback,
        )
    }

    /// Renders a pre-collected [`Hardware2DFrame`] into a reusable hardware offscreen texture and
    /// optionally reads back RGBA/BGRA pixels in a single `CommandEncoder` and single `queue.submit()`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_hardware_frame_offscreen(
        &mut self,
        frame: &Hardware2DFrame,
        logical_w: f32,
        logical_h: f32,
        width: u32,
        height: u32,
        dpr: f32,
        clear_color: [f32; 4],
        damage: Option<Rect>,
        readback: bool,
    ) -> Result<(crate::gpu_pipeline::GpuBatchSummary, Vec<u8>), String> {
        let w = width.max(1);
        let h = height.max(1);
        self.ensure_offscreen_target(w, h);
        self.prepare_frame(frame, logical_w, logical_h, dpr);

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_offscreen_frame_encoder"),
            });
        self.record_frame_items_into_offscreen(
            &mut enc,
            frame,
            w,
            h,
            logical_w,
            logical_h,
            Some(clear_color),
            damage,
        );
        let summary = frame.summary;

        if readback {
            let off = self.offscreen.as_ref().unwrap();
            enc.copy_texture_to_buffer(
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
        self.queue.submit(Some(enc.finish()));
        self.last_frame_submit_count = 1;

        if !readback {
            self.device.poll(wgpu::Maintain::Wait);
            return Ok((summary, Vec::new()));
        }

        let off = self.offscreen.as_ref().unwrap();
        let slice = off.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| format!("2d readback recv error: {e}"))?
            .map_err(|e| format!("2d readback map error: {e:?}"))?;

        let data = slice.get_mapped_range();
        let mut out = vec![0u8; (w * h * 4) as usize];
        let row_len = w as usize * 4;
        for row in 0..h as usize {
            let src_start = row * off.padded_bytes_per_row as usize;
            let dst_start = row * row_len;
            out[dst_start..dst_start + row_len]
                .copy_from_slice(&data[src_start..src_start + row_len]);
        }
        drop(data);
        off.readback.unmap();
        Ok((summary, out))
    }
}
