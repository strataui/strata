use super::*;

impl Wgpu3DRenderer {
    pub(super) fn ensure_topology(&mut self, grid_res: u32, has_skirts: bool) -> (wgpu::Buffer, u32) {
        if let Some(cached) = self.topologies.get(&(grid_res, has_skirts)) {
            return (cached.buffer.clone(), cached.index_count);
        }
        let indices = build_terrain_grid_indices(grid_res, has_skirts);
        let count = indices.len() as u32;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_grid_topology"),
            size: (indices.len() * 4) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !indices.is_empty() {
            self.queue
                .write_buffer(&buffer, 0, bytemuck::cast_slice(&indices));
        }
        self.topologies.insert(
            (grid_res, has_skirts),
            CachedIndexTopology {
                buffer: buffer.clone(),
                index_count: count,
            },
        );
        (buffer, count)
    }

    pub(super) fn ensure_depth_view(&mut self, width: u32, height: u32) -> wgpu::TextureView {
        let w = width.max(1);
        let h = height.max(1);
        let sc = self.sample_count;
        if let Some((cw, ch, csc, view)) = &self.depth_target {
            if *cw == w && *ch == h && *csc == sc {
                return view.clone();
            }
        }
        let usage = if sc > 1 {
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
        } else {
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC
        };
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: sc,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.depth_target = Some((w, h, sc, view.clone()));
        self.depth_texture = Some(tex);
        self.depth_resolve_bg = None;
        view
    }

    pub(super) fn ensure_msaa_color_view(&mut self, width: u32, height: u32) -> wgpu::TextureView {
        let w = width.max(1);
        let h = height.max(1);
        let sc = self.sample_count.max(1);
        if let Some((cw, ch, csc, _, view)) = &self.msaa_color_target {
            if *cw == w && *ch == h && *csc == sc {
                return view.clone();
            }
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_msaa_color"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: sc,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.msaa_color_target = Some((w, h, sc, tex, view.clone()));
        view
    }

    /// (Re)allocates the 1x intermediate MSAA resolve target + blit bind group used when
    /// `sample_count > 1` and preserving prior 2D UI pixels outside the 3D viewport rect.
    pub(super) fn ensure_msaa_resolve_target(
        &mut self,
        width: u32,
        height: u32,
    ) -> (wgpu::TextureView, wgpu::BindGroup) {
        let w = width.max(1);
        let h = height.max(1);
        if let Some((cw, ch, _, view, bg)) = &self.msaa_resolve_target {
            if *cw == w && *ch == h {
                return (view.clone(), bg.clone());
            }
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_msaa_resolve_1x"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let bg = self.create_overlay_bind_group(&view);
        self.msaa_resolve_target = Some((w, h, tex, view.clone(), bg.clone()));
        (view, bg)
    }

    /// (Re)allocates the readable single-sample `Depth32Float` snapshot target used by GPU extensions.
    pub(super) fn ensure_scene_depth_copy(&mut self, width: u32, height: u32) {
        let (w, h) = (width.max(1), height.max(1));
        if self
            .scene_depth_copy
            .as_ref()
            .is_some_and(|(cw, ch, _, _)| *cw == w && *ch == h)
        {
            return;
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_scene_depth_copy"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.scene_depth_copy = Some((w, h, tex, view));
    }

    /// (Re)allocates the readable single-sample `R8Unorm` screen-space terrain water mask
    /// (`0.0` = land/sky, `1.0` = sea/water) handed to GPU extensions.
    pub(super) fn ensure_terrain_water_mask(&mut self, width: u32, height: u32) {
        let (w, h) = (width.max(1), height.max(1));
        if self
            .terrain_water_mask
            .as_ref()
            .is_some_and(|(cw, ch, _, _)| *cw == w && *ch == h)
        {
            return;
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_terrain_water_mask"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.terrain_water_mask = Some((w, h, tex, view));
    }

    pub(super) fn ensure_depth_resolve_bg(
        &mut self,
        width: u32,
        height: u32,
        msaa_depth_view: &wgpu::TextureView,
    ) {
        let (w, h) = (width.max(1), height.max(1));
        if self
            .depth_resolve_bg
            .as_ref()
            .is_some_and(|(cw, ch, _)| *cw == w && *ch == h)
        {
            return;
        }
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_msaa_depth_resolve_bg"),
            layout: &self.depth_resolve_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(msaa_depth_view),
            }],
        });
        self.depth_resolve_bg = Some((w, h, bg));
    }

    fn extract_wgsl_entry_point(source: &str, stage_attr: &str, default_name: &str) -> String {
        if let Some(pos) = source.find(stage_attr) {
            let tail = &source[pos + stage_attr.len()..];
            if let Some(fn_pos) = tail.find("fn ") {
                let after_fn = tail[fn_pos + 3..].trim_start();
                let name: String = after_fn
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() {
                    return name;
                }
            }
        }
        default_name.to_string()
    }

    /// Compiles and caches a custom `Material3D::Shader` WGSL pipeline for `(source_hash, self.sample_count)`.
    /// Invalid WGSL is caught cleanly via a `wgpu` validation error scope so the caller can fall back to PBR.
    pub(super) fn ensure_custom_shader_pipeline(&mut self, source_hash: u64, combined_wgsl: &str) -> bool {
        let key = (source_hash, self.sample_count);
        if let Some(entry) = self.custom_shader_pipelines.get(&key) {
            return entry.is_some();
        }
        let vs_entry = Self::extract_wgsl_entry_point(combined_wgsl, "@vertex", "vs_main");
        let fs_entry = Self::extract_wgsl_entry_point(combined_wgsl, "@fragment", "fs_main");

        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("strata_3d_custom_material_wgsl"),
                source: wgpu::ShaderSource::Wgsl(combined_wgsl.into()),
            });
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("strata_3d_custom_material_pl"),
                bind_group_layouts: &[&self.custom_shader_bgl],
                push_constant_ranges: &[],
            });
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_3d_custom_material_pipeline"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(&vs_entry),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<GpuCustomShaderVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x3,
                                offset: 0,
                                shader_location: 0,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x3,
                                offset: 12,
                                shader_location: 1,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x2,
                                offset: 24,
                                shader_location: 2,
                            },
                        ],
                    }],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(&fs_entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: self.color_format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: self.sample_count,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                multiview: None,
                cache: None,
            });
        let err = pollster::block_on(self.device.pop_error_scope());
        if let Some(e) = err {
            eprintln!("[strata-render] Material3D::Shader WGSL validation failed, falling back to PBR: {e}");
            self.custom_shader_pipelines.insert(key, None);
            return false;
        }
        self.custom_shader_pipelines.insert(key, Some(pipeline));
        true
    }

    /// Rasterizes `scene.overlay()` into a cached GPU RGBA texture bind group for viewport compositing.
    pub(super) fn prepare_scene_overlay_3d(
        &mut self,
        scene: &Scene3D,
        vp_w: u32,
        vp_h: u32,
    ) -> Option<wgpu::BindGroup> {
        let overlay = scene.overlay()?;
        if overlay.is_empty() || vp_w == 0 || vp_h == 0 {
            return None;
        }
        let fp = scene.cache_fingerprint();
        if let Some(ref cached) = self.scene_overlay_cache {
            if cached.width == vp_w && cached.height == vp_h && cached.fingerprint == fp {
                return Some(cached.bind_group.clone());
            }
        }
        let mut fb = crate::rasterizer::FrameBuffer::new(vp_w as usize, vp_h as usize);
        let vp_rect = strata_layout::Rect {
            x: 0.0,
            y: 0.0,
            width: vp_w as f32,
            height: vp_h as f32,
        };
        let frame = crate::rasterizer3d::overlay_frame(scene, vp_rect);
        if let Some(rasterizer) = crate::scene3d::overlay_text_rasterizer() {
            overlay.render_with(&mut fb, vp_rect, &frame, rasterizer);
        } else {
            overlay.render(&mut fb, vp_rect, &frame);
        }
        // Premultiply straight RGBA pixels for `PREMULTIPLIED_ALPHA_BLENDING` in `overlay_main_pass_pipeline`.
        for px in fb.pixels.chunks_exact_mut(4) {
            let a = px[3] as u16;
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else if a < 255 {
                px[0] = ((px[0] as u16 * a + 127) / 255) as u8;
                px[1] = ((px[1] as u16 * a + 127) / 255) as u8;
                px[2] = ((px[2] as u16 * a + 127) / 255) as u8;
            }
        }
        let format = if self.color_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let recreate = self
            .scene_overlay_cache
            .as_ref()
            .map(|c| c.width != vp_w || c.height != vp_h)
            .unwrap_or(true);
        if recreate {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_3d_scene_overlay_tex"),
                size: wgpu::Extent3d {
                    width: vp_w,
                    height: vp_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let bind_group = self.create_overlay_bind_group(&view);
            self.scene_overlay_cache = Some(CachedSceneOverlay3D {
                width: vp_w,
                height: vp_h,
                fingerprint: fp,
                texture,
                bind_group,
            });
        }
        if let Some(ref mut cached) = self.scene_overlay_cache {
            cached.fingerprint = fp;
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &cached.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &fb.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(vp_w * 4),
                    rows_per_image: Some(vp_h),
                },
                wgpu::Extent3d {
                    width: vp_w,
                    height: vp_h,
                    depth_or_array_layers: 1,
                },
            );
            return Some(cached.bind_group.clone());
        }
        None
    }

    /// Creates an RGBA `wgpu::BindGroup` for compositing a 2D UI HUD texture over a 3D frame.
    pub fn create_overlay_bind_group(&self, overlay_view: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_2d_overlay_bg"),
            layout: &self.overlay_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(overlay_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.overlay_sampler),
                },
            ],
        })
    }

}
