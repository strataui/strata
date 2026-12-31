use super::*;

/// GPU-resident offscreen render target produced by [`Wgpu3DRenderer::render_retained_to_texture`]
/// or [`RetainedScene3D::render_to_texture_with_renderer`].
#[derive(Debug)]
pub struct OffscreenRenderTexture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    pub format: wgpu::TextureFormat,
    pub effective_supersample: u32,
    pub effective_msaa_samples: u32,
}

static SHARED_OFFSCREEN_RENDERER: std::sync::OnceLock<std::sync::Mutex<Option<Wgpu3DRenderer>>> =
    std::sync::OnceLock::new();


impl Wgpu3DRenderer {
    /// Renders `scene` into a persistent offscreen texture and performs GPU->CPU readback only
    /// when `readback` is `true` (pure GPU timing benchmarks pass `readback = false`).
    pub fn render_offscreen(
        &mut self,
        scene: &Scene3D,
        width: u32,
        height: u32,
        readback: bool,
        unlimited_upload_budget: bool,
    ) -> Result<Vec<u8>, String> {
        let w = width.max(1);
        let h = height.max(1);
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = w * 4;
        let padded = unpadded.div_ceil(align) * align;

        let recreate = self
            .offscreen
            .as_ref()
            .map(|o| o.width != w || o.height != h || o.format != self.color_format)
            .unwrap_or(true);
        if recreate {
            let color = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_3d_offscreen_color"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let color_view = color.create_view(&Default::default());
            let rb = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strata_3d_offscreen_readback"),
                size: (padded * h) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.offscreen = Some(OffscreenTarget {
                width: w,
                height: h,
                format: self.color_format,
                color,
                color_view,
                readback: rb,
                padded_bytes_per_row: padded,
            });
        }

        let target_view = self.offscreen.as_ref().unwrap().color_view.clone();
        self.render_scene_to_view(scene, &target_view, w, h, None, unlimited_upload_budget);

        if !readback {
            self.device.poll(wgpu::Maintain::Wait);
            return Ok(Vec::new());
        }

        let off = self.offscreen.as_ref().unwrap();
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_3d_readback_encoder"),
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
        self.queue.submit(Some(enc.finish()));

        let slice = off.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| format!("readback recv error: {e}"))?
            .map_err(|e| format!("readback map error: {e:?}"))?;

        let data = slice.get_mapped_range();
        let mut out = vec![0u8; (w * h * 4) as usize];
        for row in 0..h as usize {
            let src_start = row * off.padded_bytes_per_row as usize;
            let dst_start = row * (w as usize * 4);
            out[dst_start..dst_start + w as usize * 4]
                .copy_from_slice(&data[src_start..src_start + w as usize * 4]);
        }
        drop(data);
        off.readback.unmap();
        Ok(out)
    }

    /// Renders `scene` into a newly allocated GPU-resident [`OffscreenRenderTexture`] at
    /// `(options.width, options.height)`, applying optional GPU supersampling (`1..=4`), MSAA
    /// (`1` or `4`), transparent background clearing with halo-free straight-alpha resolve, and
    /// one-shot camera/background overrides without mutating `scene` or perturbing this renderer's
    /// active MSAA configuration.
    pub fn render_retained_to_texture(
        &mut self,
        scene: &RetainedScene3D,
        options: &OffscreenRenderOptions,
    ) -> Result<OffscreenRenderTexture, String> {
        let max_dim = self.device.limits().max_texture_dimension_2d.max(1);
        let out_w = options.width.max(1).min(max_dim);
        let out_h = options.height.max(1).min(max_dim);
        let req_ss = options.supersample.clamp(1, 4);
        let max_ss_w = (max_dim / out_w).max(1);
        let max_ss_h = (max_dim / out_h).max(1);
        let effective_ss = req_ss.min(max_ss_w).min(max_ss_h).max(1);
        let render_w = (out_w * effective_ss).min(max_dim);
        let render_h = (out_h * effective_ss).min(max_dim);

        let prev_msaa = self.sample_count;
        let req_msaa = if options.msaa_samples >= 4 { 4 } else { 1 };
        let effective_msaa = self.set_sample_count(req_msaa);

        let mut wrapper = scene
            .fallback_scene()
            .map(|fb| (*fb).clone())
            .unwrap_or_default();
        wrapper.set_retained_handle(Some(scene.clone()));
        wrapper.set_msaa_samples(effective_msaa);

        let overrides = RenderPassOverrides {
            camera: options.camera_override,
            transparent_background: options.transparent_background,
            background: options.background_override,
        };

        let out_texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_retained_offscreen_out"),
            size: wgpu::Extent3d {
                width: out_w,
                height: out_h,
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
        let out_view = out_texture.create_view(&Default::default());

        let needs_resolve_pass = effective_ss > 1 || options.transparent_background;
        if !needs_resolve_pass {
            let _ = self.render_scene_to_view_internal(
                &wrapper,
                &out_view,
                out_w,
                out_h,
                None,
                options.unlimited_upload_budget,
                true,
                false,
                None,
                overrides,
                None,
            );
        } else {
            let src_texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_3d_retained_offscreen_ss"),
                size: wgpu::Extent3d {
                    width: render_w,
                    height: render_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let src_view = src_texture.create_view(&Default::default());

            let _ = self.render_scene_to_view_internal(
                &wrapper,
                &src_view,
                render_w,
                render_h,
                None,
                options.unlimited_upload_budget,
                true,
                false,
                None,
                overrides,
                None,
            );

            let params = GpuSupersampleResolveParams {
                factor: effective_ss,
                src_width: render_w,
                src_height: render_h,
                unpremultiply: u32::from(options.transparent_background),
            };
            self.queue.write_buffer(
                &self.supersample_params_buffer,
                0,
                bytemuck::bytes_of(&params),
            );
            let resolve_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("strata_3d_supersample_resolve_bg"),
                layout: &self.supersample_resolve_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.supersample_params_buffer.as_entire_binding(),
                    },
                ],
            });
            let mut enc = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("strata_3d_supersample_resolve_encoder"),
                });
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_3d_supersample_resolve_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &out_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    occlusion_query_set: None,
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.supersample_resolve_pipeline);
                pass.set_bind_group(0, &resolve_bg, &[]);
                pass.draw(0..3, 0..1);
            }
            self.queue.submit(Some(enc.finish()));
        }

        if self.sample_count != prev_msaa {
            self.set_sample_count(prev_msaa);
        }

        Ok(OffscreenRenderTexture {
            texture: out_texture,
            view: out_view,
            width: out_w,
            height: out_h,
            format: self.color_format,
            effective_supersample: effective_ss,
            effective_msaa_samples: effective_msaa,
        })
    }

    /// Reads a GPU-resident [`OffscreenRenderTexture`] back into straight-alpha RGBA8 pixels,
    /// automatically swizzling `BGRA8 -> RGBA8` when the renderer uses a BGRA swapchain format.
    pub fn readback_texture_rgba8(
        &self,
        target: &OffscreenRenderTexture,
    ) -> Result<OffscreenRgbaImage, String> {
        let w = target.width.max(1);
        let h = target.height.max(1);
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = w * 4;
        let padded = unpadded.div_ceil(align) * align;

        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_retained_offscreen_readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_3d_retained_readback_encoder"),
            });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(enc.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| format!("offscreen readback recv error: {e}"))?
            .map_err(|e| format!("offscreen readback map error: {e:?}"))?;

        let data = slice.get_mapped_range();
        let mut rgba8 = vec![0u8; (w * h * 4) as usize];
        let row_bytes = (w as usize) * 4;
        for row in 0..h as usize {
            let src_start = row * padded as usize;
            let dst_start = row * row_bytes;
            rgba8[dst_start..dst_start + row_bytes]
                .copy_from_slice(&data[src_start..src_start + row_bytes]);
        }
        drop(data);
        staging.unmap();

        if matches!(
            target.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        ) {
            for px in rgba8.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
        }

        Ok(OffscreenRgbaImage {
            width: w,
            height: h,
            effective_supersample: target.effective_supersample,
            effective_msaa_samples: target.effective_msaa_samples,
            rgba8,
        })
    }

    /// Renders `scene` offscreen with configurable supersampling and transparent-background
    /// support, then reads back straight-alpha RGBA8 pixels.
    pub fn render_retained_rgba8(
        &mut self,
        scene: &RetainedScene3D,
        options: &OffscreenRenderOptions,
    ) -> Result<OffscreenRgbaImage, String> {
        let target = self.render_retained_to_texture(scene, options)?;
        self.readback_texture_rgba8(&target)
    }

    pub(crate) fn render_retained_rgba8_shared(
        scene: &RetainedScene3D,
        options: &OffscreenRenderOptions,
    ) -> Result<OffscreenRgbaImage, String> {
        let lock = SHARED_OFFSCREEN_RENDERER.get_or_init(|| std::sync::Mutex::new(None));
        let mut guard = lock
            .lock()
            .map_err(|_| "shared offscreen renderer mutex poisoned".to_string())?;
        if guard.is_none() {
            *guard = Some(Self::new_headless_rgba8()?);
        }
        guard
            .as_mut()
            .expect("shared offscreen renderer initialized")
            .render_retained_rgba8(scene, options)
    }

    /// Releases the shared headless offscreen [`Wgpu3DRenderer`] cached by
    /// [`RetainedScene3D::render_to_rgba8`], freeing its GPU resources immediately.
    pub fn release_shared_offscreen_renderer() {
        if let Some(lock) = SHARED_OFFSCREEN_RENDERER.get() {
            if let Ok(mut guard) = lock.lock() {
                *guard = None;
            }
        }
    }
}
