//! Offscreen rendering and BGRA8 readback helpers for [`WgpuWindowPresenter`].

use super::{DisplayOffscreenTarget, WgpuWindowPresenter};
use strata_layout::Rect;
use strata_render::compositor::DisplayList;
use strata_render::scene3d::Scene3D;
use strata_render::{GpuBatchSummary, HardwareRenderItem};

impl WgpuWindowPresenter {
    /// Renders a `DisplayList` (pure 2D or hybrid 3D+2D) via [`UnifiedGpuCollector`],
    /// [`GpuStencilClipPipeline`], and [`Wgpu2DRenderer`] into an offscreen BGRA8 target,
    /// returning raw BGRA8 pixels when `readback` is `true`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_display_list_offscreen_bgra(
        &mut self,
        list: &DisplayList,
        width: u32,
        height: u32,
        dpr: f32,
        damage: Option<Rect>,
        clear_color: [f32; 4],
        readback: bool,
    ) -> Result<(GpuBatchSummary, Vec<u8>), String> {
        let w = width.max(1);
        let h = height.max(1);
        let lw = w as f32 / dpr.max(0.1);
        let lh = h as f32 / dpr.max(0.1);
        self.collector.resize(lw, lh);
        let frame = self.collector.collect_hardware_frame(list, damage);
        self.last_batch_summary = frame.summary;

        let has_3d = frame
            .items
            .iter()
            .any(|it| matches!(it, HardwareRenderItem::Viewport3D { .. }));
        if !has_3d {
            return self.renderer_2d.render_hardware_frame_offscreen(
                &frame,
                lw,
                lh,
                w,
                h,
                dpr,
                clear_color,
                damage,
                readback,
            );
        }

        self.ensure_display_offscreen_target(w, h);

        let target_tex = self.display_offscreen.as_ref().unwrap().color.clone();
        let target_view = self.display_offscreen.as_ref().unwrap().view.clone();
        self.render_hybrid_frame_internal(
            &frame,
            Some(&target_tex),
            &target_view,
            w,
            h,
            lw,
            lh,
            dpr,
            clear_color,
            damage,
            readback,
            false,
        );

        let dev = self.renderer_2d.device();
        if !readback {
            dev.poll(wgpu::Maintain::Wait);
            return Ok((frame.summary, Vec::new()));
        }

        let off = self.display_offscreen.as_ref().unwrap();
        let slice = off.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        dev.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| format!("hybrid readback recv error: {e}"))?
            .map_err(|e| format!("hybrid readback map error: {e:?}"))?;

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
        Ok((frame.summary, out))
    }

    /// Offscreen render returning BGRA8 pixels (or empty vec if `readback == false`).
    pub fn render_offscreen_bgra(
        &mut self,
        scene: &Scene3D,
        width: u32,
        height: u32,
        readback: bool,
    ) -> Result<Vec<u8>, String> {
        self.renderer
            .render_offscreen(scene, width, height, readback, true)
    }

    /// Renders 3D viewports through the offscreen Scene3D cache and composites the 2D UI overlay,
    /// reading back BGRA8 pixels for headless verification and benchmarking.
    pub fn render_viewports_cached_offscreen_bgra(
        &mut self,
        viewports: &[([f32; 4], &Scene3D)],
        width: u32,
        height: u32,
        composite_overlay: bool,
    ) -> Result<Vec<u8>, String> {
        let w = width.max(1);
        let h = height.max(1);
        let fmt = self.renderer.color_format();
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let recreate = self
            .display_offscreen
            .as_ref()
            .is_none_or(|o| o.width != w || o.height != h || o.format != fmt);
        if recreate {
            let dev = self.renderer.device();
            let color = dev.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_cached_3d_offscreen_color"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: fmt,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = color.create_view(&Default::default());
            let blit_bg = self.renderer_2d.create_blit_bind_group(&view);
            let rb = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strata_cached_3d_offscreen_readback"),
                size: (padded * h) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.display_offscreen = Some(DisplayOffscreenTarget {
                width: w,
                height: h,
                format: fmt,
                color,
                view,
                blit_bg,
                readback: rb,
                padded_bytes_per_row: padded,
            });
        }
        let target_view = self.display_offscreen.as_ref().unwrap().view.clone();
        self.render_viewports_cached_to_view(viewports, &target_view, w, h, fmt, composite_overlay);

        let dev = self.renderer.device();
        let off = self.display_offscreen.as_ref().unwrap();
        let mut enc = dev.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("strata_cached_3d_readback_encoder"),
        });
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
        self.renderer.queue().submit(Some(enc.finish()));

        let slice = off.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        dev.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| format!("cached 3d readback recv error: {e}"))?
            .map_err(|e| format!("cached 3d readback map error: {e:?}"))?;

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
        Ok(out)
    }
}
