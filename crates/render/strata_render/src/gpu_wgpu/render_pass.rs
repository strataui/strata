use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct RenderPassOverrides {
    pub(super) camera: Option<RetainedCameraUniforms>,
    pub(super) transparent_background: bool,
    pub(super) background: Option<Background3D>,
}


impl Wgpu3DRenderer {
    /// Draws `scene` (or its [`RetainedScene3D`] / [`RetainedTerrainFrame`]) directly into `target_view`.
    ///
    /// When `viewport` is `Some([x, y, w, h])`, restricts rendering to that sub-rectangle of the
    /// render target and uses `w/h` as the projection aspect ratio.
    pub fn render_scene_to_view(
        &mut self,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
    ) {
        self.render_scene_and_overlay_to_view(
            scene,
            target_view,
            target_width,
            target_height,
            viewport,
            unlimited_upload_budget,
            None,
        );
    }

    /// Draws `scene` and optionally composites the cached 2D HUD `overlay_bind_group` into
    /// `target_view` using a single `CommandEncoder` and a single `queue.submit`.
    pub fn render_scene_and_overlay_to_view(
        &mut self,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
        overlay_bind_group: Option<&wgpu::BindGroup>,
    ) {
        let _ = self.render_scene_to_view_internal(
            scene,
            target_view,
            target_width,
            target_height,
            viewport,
            unlimited_upload_budget,
            true,
            false,
            overlay_bind_group,
            RenderPassOverrides::default(),
            None,
        );
    }

    /// Records `scene` (and optional 2D HUD `overlay_bind_group`) directly into caller's `encoder`
    /// with zero `queue.submit()`. Call [`Self::finish_timestamp_slot`] with the returned token
    /// immediately after submitting `encoder`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_scene_and_overlay_to_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
        overlay_bind_group: Option<&wgpu::BindGroup>,
    ) -> Option<usize> {
        self.render_scene_to_view_internal(
            scene,
            target_view,
            target_width,
            target_height,
            viewport,
            unlimited_upload_budget,
            true,
            false,
            overlay_bind_group,
            RenderPassOverrides::default(),
            Some(encoder),
        )
    }

    /// Renders `scene` into `target_view` inside `viewport` without clearing prior color pixels,
    /// allowing previously rendered 2D UI layers behind the 3D viewport to remain intact.
    pub fn render_scene_preserving_color_to_view(
        &mut self,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
    ) {
        let _ = self.render_scene_to_view_internal(
            scene,
            target_view,
            target_width,
            target_height,
            viewport,
            unlimited_upload_budget,
            false,
            true,
            None,
            RenderPassOverrides::default(),
            None,
        );
    }

    /// Records `scene` into caller's `encoder` without clearing prior color pixels and with zero
    /// `queue.submit()`. Call [`Self::finish_timestamp_slot`] immediately after submitting `encoder`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_scene_preserving_color_to_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
    ) -> Option<usize> {
        self.render_scene_to_view_internal(
            scene,
            target_view,
            target_width,
            target_height,
            viewport,
            unlimited_upload_budget,
            false,
            true,
            None,
            RenderPassOverrides::default(),
            Some(encoder),
        )
    }

    /// Begins async GPU timestamp readback for a slot returned by `record_scene_*_to_view`
    /// after the caller has submitted the shared `CommandEncoder`.
    pub fn finish_timestamp_slot(&mut self, slot: Option<usize>) {
        if let (Some(slot_idx), Some(ref mut profiler)) =
            (slot, self.timestamp_profiler.as_mut())
        {
            profiler.begin_async_map(slot_idx);
        }
    }

    /// Renders multiple 3D viewports (`(viewport_rect, scene)`) sequentially into `target_view`
    /// without clearing prior viewports, and composites `overlay_bind_group` once on the final pass.
    pub fn render_viewports_and_overlay_to_view(
        &mut self,
        viewports: &[([f32; 4], &Scene3D)],
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        unlimited_upload_budget: bool,
        overlay_bind_group: Option<&wgpu::BindGroup>,
    ) {
        if viewports.is_empty() {
            if let Some(ov_bg) = overlay_bind_group {
                self.composite_overlay_to_view(target_view, ov_bg);
            }
            return;
        }
        let multi = viewports.len() > 1;
        for (idx, &(vp, scene)) in viewports.iter().enumerate() {
            let is_first = idx == 0;
            let is_last = idx + 1 == viewports.len();
            let _ = self.render_scene_to_view_internal(
                scene,
                target_view,
                target_width,
                target_height,
                Some(vp),
                unlimited_upload_budget,
                is_first,
                multi,
                if is_last { overlay_bind_group } else { None },
                RenderPassOverrides::default(),
                None,
            );
        }
    }


    fn record_overlay_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        overlay_bind_group: &wgpu::BindGroup,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("strata_2d_overlay_pass"),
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
        pass.set_pipeline(&self.overlay_pipeline);
        pass.set_bind_group(0, overlay_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Composites a GPU 2D UI HUD overlay bind group on top of `target_view` (preserving alpha).
    pub fn composite_overlay_to_view(
        &self,
        target_view: &wgpu::TextureView,
        overlay_bind_group: &wgpu::BindGroup,
    ) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_overlay_encoder"),
            });
        self.record_overlay_pass(&mut encoder, target_view, overlay_bind_group);
        self.queue.submit(Some(encoder.finish()));
    }

    /// Clears `target_view` to `clear_color` and composites a 2D UI overlay bind group on top in
    /// a single render pass and single queue submission.
    pub fn composite_overlay_to_view_with_clear(
        &self,
        target_view: &wgpu::TextureView,
        overlay_bind_group: &wgpu::BindGroup,
        clear_color: [f32; 4],
    ) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_overlay_clear_encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_overlay_clear_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear_color[0] as f64,
                            g: clear_color[1] as f64,
                            b: clear_color[2] as f64,
                            a: clear_color[3] as f64,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.overlay_pipeline);
            pass.set_bind_group(0, overlay_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
    }

    /// Blits a cached offscreen 3D scene color attachment into `target_view` and composites
    /// an optional 2D UI overlay on top in a single lightweight fullscreen render pass.
    pub fn composite_cached_scene_and_overlay_to_view(
        &mut self,
        target_view: &wgpu::TextureView,
        cached_scene_bind_group: &wgpu::BindGroup,
        overlay_bind_group: Option<&wgpu::BindGroup>,
    ) {
        let ts_slot = self
            .timestamp_profiler
            .as_mut()
            .and_then(|p| p.acquire_idle_slot(&self.device));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_cached_3d_composite_encoder"),
            });
        {
            let ov_ts = ts_slot.and_then(|slot_idx| {
                self.timestamp_profiler
                    .as_ref()
                    .map(|p| wgpu::RenderPassTimestampWrites {
                        query_set: &p.slots[slot_idx].query_set,
                        beginning_of_pass_write_index: Some(4),
                        end_of_pass_write_index: Some(5),
                    })
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_cached_3d_composite_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: ov_ts,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.scene_blit_pipeline);
            pass.set_bind_group(0, cached_scene_bind_group, &[]);
            pass.draw(0..3, 0..1);
            if let Some(ov_bg) = overlay_bind_group {
                pass.set_pipeline(&self.overlay_pipeline);
                pass.set_bind_group(0, ov_bg, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        if let (Some(slot_idx), Some(ref mut profiler)) =
            (ts_slot, self.timestamp_profiler.as_mut())
        {
            profiler.slots[slot_idx].wrote_overlay = true;
            profiler.resolve_and_copy(slot_idx, &mut encoder);
        }
        self.queue.submit(Some(encoder.finish()));
        if let (Some(slot_idx), Some(ref mut profiler)) =
            (ts_slot, self.timestamp_profiler.as_mut())
        {
            profiler.begin_async_map(slot_idx);
        }
    }

}
