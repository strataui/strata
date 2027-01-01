use super::layouts::{compute_scissor_pixels, upload_growable};
use super::stencil::Gpu2DUniformData;
use super::types::{CachedGpuImageTexture, GpuImageCacheKey, GpuImageInstance, Wgpu2DRenderer};
use super::MAX_STENCIL_LAYERS;
use crate::gpu_pipeline::{
    GpuClipVertex, GpuGradientInstance, GpuQuadInstance, Hardware2DFrame,
    HardwareDrawOpKind, HardwareRenderItem,
};
use std::ops::Range;
use std::sync::Arc;
use strata_layout::Rect;

const MAX_GPU_IMAGE_CACHE_ENTRIES: usize = 128;

impl Wgpu2DRenderer {
    /// Uploads frame uniform, quad, path, Slug glyph, and triangulated stencil clip buffers.
    pub fn prepare_frame(
        &mut self,
        frame: &Hardware2DFrame,
        logical_w: f32,
        logical_h: f32,
        dpr: f32,
    ) {
        let lw = logical_w.max(1.0);
        let lh = logical_h.max(1.0);
        let dpr_safe = dpr.max(0.1);
        let sig = (frame.frame_id, lw.to_bits(), lh.to_bits(), dpr_safe.to_bits());
        if frame.frame_id != 0 && self.last_prepared_frame_sig == Some(sig) {
            self.vram_reuse_hits = self.vram_reuse_hits.saturating_add(1);
            return;
        }
        self.last_prepared_frame_sig = if frame.frame_id != 0 { Some(sig) } else { None };

        let uni = Gpu2DUniformData {
            viewport_size: [lw, lh],
            dpr: dpr_safe,
            _pad: 0.0,
        };
        self.queue
            .write_buffer(&self.uniform_buffer, 0, uni.as_bytes());

        upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_quad_instances",
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            &mut self.quad_ibuf,
            &mut self.quad_ibuf_cap_bytes,
            frame.quads.as_bytes(),
        );
        upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_gradient_instances",
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            &mut self.gradient_ibuf,
            &mut self.gradient_ibuf_cap_bytes,
            frame.gradients.as_bytes(),
        );
        self.prepare_image_textures(frame);
        upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_path_segments",
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            &mut self.path_seg_ibuf,
            &mut self.path_seg_ibuf_cap_bytes,
            frame.paths.as_bytes(),
        );
        upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_slug_instances",
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            &mut self.slug_inst_ibuf,
            &mut self.slug_inst_ibuf_cap_bytes,
            frame.text.instance_bytes(),
        );
        if upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_slug_curves",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            &mut self.slug_curve_sbuf,
            &mut self.slug_curve_sbuf_cap_bytes,
            frame.text.curve_bytes(),
        ) {
            self.slug_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("strata_2d_slug_bg"),
                layout: &self.slug_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.slug_curve_sbuf.as_entire_binding(),
                    },
                ],
            });
        }

        // Pack all clip masks' triangulated vertex streams into a single vertex buffer.
        self.last_stencil_ranges.clear();
        let total_verts: usize = frame
            .clip_masks
            .iter()
            .map(|m| m.total_stencil_vertices())
            .sum();
        let mut max_layer_count = 1usize;
        if total_verts > 0 {
            let mut packed = Vec::<GpuClipVertex>::with_capacity(total_verts);
            for mask in &frame.clip_masks {
                let mut layer_ranges = Vec::with_capacity(mask.stencil_layers.len());
                let mut non_empty = 0usize;
                for layer in &mask.stencil_layers {
                    if layer.is_empty() {
                        continue;
                    }
                    let start_byte = (packed.len() * GpuClipVertex::BYTE_SIZE) as u64;
                    packed.extend_from_slice(layer);
                    let end_byte = (packed.len() * GpuClipVertex::BYTE_SIZE) as u64;
                    layer_ranges.push((start_byte..end_byte, layer.len() as u32));
                    non_empty += 1;
                }
                max_layer_count = max_layer_count.max(non_empty.min(MAX_STENCIL_LAYERS));
                self.last_stencil_ranges.push(layer_ranges);
            }
            upload_growable(
                &self.device,
                &self.queue,
                "strata_2d_stencil_vertices",
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                &mut self.stencil_vbuf,
                &mut self.stencil_vbuf_cap_bytes,
                GpuClipVertex::slice_to_bytes(&packed),
            );
        }
        for n in 1..=max_layer_count {
            self.ensure_stenciled_pipelines(n);
        }
    }

    /// Renders a contiguous range of `frame.items` (`Batch` items only) into `target_view`,
    /// preserving any `Viewport3D` split boundaries handled by a hybrid compositor caller.
    #[allow(clippy::too_many_arguments)]
    pub fn render_batch_slice_to_view(
        &mut self,
        frame: &Hardware2DFrame,
        item_range: Range<usize>,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        logical_w: f32,
        logical_h: f32,
        clear_color: Option<[f32; 4]>,
        damage: Option<Rect>,
    ) {
        let has_batches = frame.items[item_range.clone()]
            .iter()
            .any(|it| matches!(it, HardwareRenderItem::Batch(_)));
        if !has_batches && clear_color.is_none() {
            return;
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_encoder"),
            });
        self.record_batch_slice_to_view(
            &mut encoder,
            frame,
            item_range,
            target_view,
            target_width,
            target_height,
            logical_w,
            logical_h,
            clear_color,
            damage,
        );
        self.queue.submit(Some(encoder.finish()));
    }

    /// Records a contiguous range of `frame.items` (`Batch` items only) directly into `encoder`
    /// with zero `queue.submit()`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_batch_slice_to_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Hardware2DFrame,
        item_range: Range<usize>,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        logical_w: f32,
        logical_h: f32,
        clear_color: Option<[f32; 4]>,
        damage: Option<Rect>,
    ) {
        let _ = self.record_batch_slice_to_view_with_timestamps(
            encoder,
            frame,
            item_range,
            target_view,
            target_width,
            target_height,
            logical_w,
            logical_h,
            clear_color,
            damage,
            None,
        );
    }

    /// Records a contiguous range of `frame.items` (`Batch` items only) directly into `encoder`,
    /// optionally writing GPU timestamp query indices `(begin_idx, end_idx)` spanning the recorded
    /// render pass(es). Returns `true` when at least one render pass executed and wrote both
    /// timestamps.
    #[allow(clippy::too_many_arguments)]
    pub fn record_batch_slice_to_view_with_timestamps(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Hardware2DFrame,
        item_range: Range<usize>,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        logical_w: f32,
        logical_h: f32,
        clear_color: Option<[f32; 4]>,
        damage: Option<Rect>,
        timestamp_range: Option<(&wgpu::QuerySet, u32, u32)>,
    ) -> bool {
        let w = target_width.max(1);
        let h = target_height.max(1);
        self.ensure_stencil_target(w, h);
        let stencil_view = self.stencil_target.as_ref().unwrap().view.clone();

        let has_batches = frame.items[item_range.clone()]
            .iter()
            .any(|it| matches!(it, HardwareRenderItem::Batch(_)));
        if !has_batches && clear_color.is_none() {
            return false;
        }

        if !has_batches {
            if let Some(c) = clear_color {
                let ts_writes = timestamp_range.map(|(qs, b, e)| wgpu::RenderPassTimestampWrites {
                    query_set: qs,
                    beginning_of_pass_write_index: Some(b),
                    end_of_pass_write_index: Some(e),
                });
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_2d_clear_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: c[0] as f64,
                                g: c[1] as f64,
                                b: c[2] as f64,
                                a: c[3] as f64,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: ts_writes,
                    occlusion_query_set: None,
                });
                return timestamp_range.is_some();
            }
            return false;
        }

        // Partition ops into sub-runs that require clearing the hardware stencil buffer
        // whenever switching between distinct non-rectangular clip masks.
        let mut pass_slices: Vec<(usize, usize)> = Vec::new();
        let mut run_start = item_range.start;
        let mut active_stencil_mask: Option<usize> = None;
        for idx in item_range.clone() {
            if let HardwareRenderItem::Batch(op) = frame.items[idx] {
                if let Some(mask_id) = op.clip_mask {
                    if let Some(prev) = active_stencil_mask {
                        if prev != mask_id {
                            pass_slices.push((run_start, idx));
                            run_start = idx;
                            active_stencil_mask = Some(mask_id);
                        }
                    } else {
                        active_stencil_mask = Some(mask_id);
                    }
                }
            }
        }
        pass_slices.push((run_start, item_range.end));

        let quad_bytes = frame.quads.as_bytes();
        let path_bytes = frame.paths.as_bytes();
        let slug_inst_bytes = frame.text.instance_bytes();
        let total_passes = pass_slices.len();

        for (pass_idx, (s, e)) in pass_slices.into_iter().enumerate() {
            let color_load = if pass_idx == 0 {
                match clear_color {
                    Some(c) => wgpu::LoadOp::Clear(wgpu::Color {
                        r: c[0] as f64,
                        g: c[1] as f64,
                        b: c[2] as f64,
                        a: c[3] as f64,
                    }),
                    None => wgpu::LoadOp::Load,
                }
            } else {
                wgpu::LoadOp::Load
            };
            let ts_writes = timestamp_range.and_then(|(qs, b, e_idx)| {
                let beg = (pass_idx == 0).then_some(b);
                let end = (pass_idx + 1 == total_passes).then_some(e_idx);
                if beg.is_some() || end.is_some() {
                    Some(wgpu::RenderPassTimestampWrites {
                        query_set: qs,
                        beginning_of_pass_write_index: beg,
                        end_of_pass_write_index: end,
                    })
                } else {
                    None
                }
            });

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_batch_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: color_load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &stencil_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                timestamp_writes: ts_writes,
                occlusion_query_set: None,
            });

            let mut loaded_mask: Option<(usize, usize)> = None;
            for item in &frame.items[s..e] {
                let HardwareRenderItem::Batch(op) = item else {
                    continue;
                };
                if op.end <= op.start {
                    continue;
                }

                let mut active_layers = 0usize;
                if let Some(mask_id) = op.clip_mask {
                    if let Some((prev_id, prev_layers)) = loaded_mask {
                        if prev_id == mask_id {
                            active_layers = prev_layers;
                        }
                    } else if let Some(layers) = self.last_stencil_ranges.get(mask_id) {
                        if let Some([sx, sy, sw, sh]) =
                            compute_scissor_pixels(None, damage, w, h, logical_w, logical_h)
                        {
                            pass.set_scissor_rect(sx, sy, sw, sh);
                            active_layers = self.stencil_clip_pipeline.record_mask(
                                &mut pass,
                                &self.uniform_bind_group,
                                &self.stencil_vbuf,
                                layers,
                            );
                            loaded_mask = Some((mask_id, active_layers));
                        }
                    }
                }

                let Some([sx, sy, sw, sh]) =
                    compute_scissor_pixels(op.scissor_rect, damage, w, h, logical_w, logical_h)
                else {
                    continue;
                };
                pass.set_scissor_rect(sx, sy, sw, sh);

                let inst_count = (op.end - op.start) as u32;
                let stencil_ref = if active_layers > 0 {
                    ((1u32 << active_layers.min(MAX_STENCIL_LAYERS)) - 1) & 0xFF
                } else {
                    0
                };

                match op.kind {
                    HardwareDrawOpKind::Gradients => {
                        let start_byte = (op.start * GpuGradientInstance::BYTE_SIZE) as u64;
                        let end_byte = (op.end * GpuGradientInstance::BYTE_SIZE) as u64;
                        if end_byte as usize > frame.gradients.as_bytes().len() {
                            continue;
                        }
                        let pipe = if active_layers > 0 {
                            self.gradient_stenciled[active_layers - 1]
                                .as_ref()
                                .unwrap_or(&self.gradient_pipeline)
                        } else {
                            &self.gradient_pipeline
                        };
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                        pass.set_vertex_buffer(0, self.unit_quad_vbuf.slice(..));
                        pass.set_vertex_buffer(1, self.gradient_ibuf.slice(start_byte..end_byte));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(0..6, 0..inst_count);
                    }
                    HardwareDrawOpKind::Images => {
                        let pipe = if active_layers > 0 {
                            self.image_stenciled[active_layers - 1]
                                .as_ref()
                                .unwrap_or(&self.image_pipeline)
                        } else {
                            &self.image_pipeline
                        };
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                        pass.set_vertex_buffer(0, self.unit_quad_vbuf.slice(..));
                        pass.set_stencil_reference(stencil_ref);
                        for img_idx in op.start..op.end {
                            let Some(key) = self.last_image_keys.get(img_idx).copied().flatten()
                            else {
                                continue;
                            };
                            let Some(entry) = self.image_cache.get(&key) else {
                                continue;
                            };
                            let start_byte = (img_idx * GpuImageInstance::BYTE_SIZE) as u64;
                            let end_byte = start_byte + GpuImageInstance::BYTE_SIZE as u64;
                            if end_byte > self.image_ibuf_cap_bytes || img_idx >= frame.images.len()
                            {
                                continue;
                            }
                            pass.set_bind_group(1, &entry.bind_group, &[]);
                            pass.set_vertex_buffer(1, self.image_ibuf.slice(start_byte..end_byte));
                            pass.draw(0..6, 0..1);
                        }
                    }
                    HardwareDrawOpKind::Quads => {
                        let start_byte = (op.start * GpuQuadInstance::BYTE_SIZE) as u64;
                        let end_byte = (op.end * GpuQuadInstance::BYTE_SIZE) as u64;
                        if end_byte as usize > quad_bytes.len() {
                            continue;
                        }
                        let pipe = if active_layers > 0 {
                            self.quad_stenciled[active_layers - 1]
                                .as_ref()
                                .unwrap_or(&self.quad_pipeline)
                        } else {
                            &self.quad_pipeline
                        };
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                        pass.set_vertex_buffer(0, self.unit_quad_vbuf.slice(..));
                        pass.set_vertex_buffer(1, self.quad_ibuf.slice(start_byte..end_byte));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(0..6, 0..inst_count);
                    }
                    HardwareDrawOpKind::Paths => {
                        let stride = strata_gpu_path::GpuPathSegment::BYTE_SIZE;
                        let start_byte = (op.start * stride) as u64;
                        let end_byte = (op.end * stride) as u64;
                        if end_byte as usize > path_bytes.len() {
                            continue;
                        }
                        let pipe = if active_layers > 0 {
                            self.path_stenciled[active_layers - 1]
                                .as_ref()
                                .unwrap_or(&self.path_pipeline)
                        } else {
                            &self.path_pipeline
                        };
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                        pass.set_vertex_buffer(0, self.signed_quad_vbuf.slice(..));
                        pass.set_vertex_buffer(1, self.path_seg_ibuf.slice(start_byte..end_byte));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(0..6, 0..inst_count);
                    }
                    HardwareDrawOpKind::Text => {
                        let stride = std::mem::size_of::<strata_gpu_path::GpuGlyphInstance>();
                        let start_byte = (op.start * stride) as u64;
                        let end_byte = (op.end * stride) as u64;
                        if end_byte as usize > slug_inst_bytes.len() {
                            continue;
                        }
                        let pipe = if active_layers > 0 {
                            self.slug_stenciled[active_layers - 1]
                                .as_ref()
                                .unwrap_or(&self.slug_pipeline)
                        } else {
                            &self.slug_pipeline
                        };
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(0, &self.slug_bind_group, &[]);
                        pass.set_vertex_buffer(0, self.unit_quad_vbuf.slice(..));
                        pass.set_vertex_buffer(1, self.slug_inst_ibuf.slice(start_byte..end_byte));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(0..6, 0..inst_count);
                    }
                }
            }
        }
        timestamp_range.is_some()
    }

    fn prepare_image_textures(&mut self, frame: &Hardware2DFrame) {
        self.last_image_keys.clear();
        if frame.images.is_empty() {
            if !self.image_cache.is_empty() {
                self.image_cache.retain(|_, e| e.weak_data.strong_count() > 0);
            }
            return;
        }

        self.image_cache_tick = self.image_cache_tick.wrapping_add(1);
        let tick = self.image_cache_tick;
        let mut instances = Vec::with_capacity(frame.images.len());
        self.last_image_keys.reserve(frame.images.len());
        let mut inserted_any = false;

        for draw in &frame.images {
            let weak = Arc::downgrade(&draw.image.data);
            let key = GpuImageCacheKey {
                ptr: Arc::as_ptr(&draw.image.data) as usize,
                byte_len: draw.image.data.len(),
                width: draw.image.width,
                height: draw.image.height,
            };

            let cache_hit = match self.image_cache.get_mut(&key) {
                Some(entry) if entry.weak_data.ptr_eq(&weak) => {
                    entry.last_used_tick = tick;
                    true
                }
                _ => false,
            };

            let resolved_key = if cache_hit {
                Some(key)
            } else if let Some((w, h, rgba)) =
                crate::decode_image_to_rgba8(&draw.image.data, draw.image.width, draw.image.height)
            {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("strata_2d_image_tex"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &rgba,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * 4),
                        rows_per_image: Some(h),
                    },
                    wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                );
                let view = texture.create_view(&Default::default());
                let bind_group = self.create_blit_bind_group(&view);
                self.image_cache.insert(
                    key,
                    CachedGpuImageTexture {
                        weak_data: weak,
                        _texture: texture,
                        _view: view,
                        bind_group,
                        byte_size: (w as u64) * (h as u64) * 4,
                        last_used_tick: tick,
                    },
                );
                inserted_any = true;
                Some(key)
            } else {
                None
            };

            self.last_image_keys.push(resolved_key);
            instances.push(GpuImageInstance {
                rect: [
                    draw.dest_rect.x,
                    draw.dest_rect.y,
                    draw.dest_rect.width,
                    draw.dest_rect.height,
                ],
                clip_rect: [
                    draw.clip_rect.x,
                    draw.clip_rect.y,
                    draw.clip_rect.width,
                    draw.clip_rect.height,
                ],
                params: [draw.alpha, 0.0, 0.0, 0.0],
            });
        }

        if inserted_any || self.image_cache.len() > MAX_GPU_IMAGE_CACHE_ENTRIES {
            self.image_cache
                .retain(|_, e| e.weak_data.strong_count() > 0 || e.last_used_tick == tick);
            while self.image_cache.len() > MAX_GPU_IMAGE_CACHE_ENTRIES {
                let oldest = self
                    .image_cache
                    .iter()
                    .filter(|(_, e)| e.last_used_tick != tick)
                    .min_by_key(|(_, e)| e.last_used_tick)
                    .map(|(&k, _)| k);
                let Some(evict_key) = oldest else {
                    break;
                };
                self.image_cache.remove(&evict_key);
            }
        }

        upload_growable(
            &self.device,
            &self.queue,
            "strata_2d_image_instances",
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            &mut self.image_ibuf,
            &mut self.image_ibuf_cap_bytes,
            GpuImageInstance::slice_to_bytes(&instances),
        );
    }
}
