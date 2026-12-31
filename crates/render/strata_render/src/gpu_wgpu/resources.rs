use super::*;

impl Wgpu3DRenderer {
    pub(super) fn ensure_geo_texture(
        &mut self,
        tex: &crate::scene3d::RetainedTileTexture,
        seq: u64,
    ) -> Option<(u64, bool)> {
        if tex.width == 0
            || tex.height == 0
            || tex.rgba8.len() < (tex.width as usize) * (tex.height as usize) * 4
        {
            return None;
        }
        let need_upload = match self.geo_textures.get_mut(&tex.id) {
            Some(existing) => {
                existing.last_used_seq = seq;
                if existing.revision == tex.revision
                    && existing.width == tex.width
                    && existing.height == tex.height
                {
                    return Some((tex.id, existing.has_alpha));
                }
                true
            }
            None => true,
        };
        if need_upload {
            let byte_len = (tex.width as usize) * (tex.height as usize) * 4;
            let bytes = &tex.rgba8[..byte_len];
            let has_alpha = bytes.chunks_exact(4).any(|px| px[3] < 255);
            let gpu_tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_3d_geo_pbr_tex"),
                size: wgpu::Extent3d {
                    width: tex.width,
                    height: tex.height,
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
                    texture: &gpu_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(tex.width * 4),
                    rows_per_image: Some(tex.height),
                },
                wgpu::Extent3d {
                    width: tex.width,
                    height: tex.height,
                    depth_or_array_layers: 1,
                },
            );
            let view = gpu_tex.create_view(&Default::default());
            self.geo_textures.insert(
                tex.id,
                CachedGeoTexture {
                    revision: tex.revision,
                    width: tex.width,
                    height: tex.height,
                    has_alpha,
                    _texture: gpu_tex,
                    view,
                    last_used_seq: seq,
                },
            );
            // Invalidate any composite material bind groups referencing the updated texture ID.
            let updated_id = Some(tex.id);
            self.geo_material_bgs.retain(|k, _| !k.contains(&updated_id));
            return Some((tex.id, has_alpha));
        }
        None
    }

    pub(super) fn ensure_geo_material_bg(&mut self, key: GeoMaterialTexKey, seq: u64) {
        if key == [None; 10] {
            return;
        }
        if let Some((last_seq, _)) = self.geo_material_bgs.get_mut(&key) {
            *last_seq = seq;
            return;
        }
        let view_or = |slot: Option<u64>, fallback: &'static ()| {
            let _ = fallback;
            slot.and_then(|id| self.geo_textures.get(&id))
                .map(|t| &t.view)
        };
        let albedo_view = view_or(key[0], &()).unwrap_or(&self.geo_default_white_view);
        let normal_view = view_or(key[1], &()).unwrap_or(&self.geo_default_normal_view);
        let mr_view = view_or(key[2], &()).unwrap_or(&self.geo_default_white_view);
        let ao_view = view_or(key[3], &()).unwrap_or(&self.geo_default_white_view);
        let emissive_view = view_or(key[4], &()).unwrap_or(&self.geo_default_white_view);
        let clearcoat_view = view_or(key[5], &()).unwrap_or(&self.geo_default_white_view);
        let anisotropy_view = view_or(key[6], &()).unwrap_or(&self.geo_default_normal_view);
        let sheen_view = view_or(key[7], &()).unwrap_or(&self.geo_default_white_view);
        let transmission_view = view_or(key[8], &()).unwrap_or(&self.geo_default_white_view);
        let height_view = view_or(key[9], &()).unwrap_or(&self.geo_default_white_view);
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_geo_material_bg"),
            layout: &self.geo_tex_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(albedo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.geo_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(normal_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(mr_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(ao_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(emissive_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(clearcoat_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(anisotropy_view),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(sheen_view),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(transmission_view),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(height_view),
                },
            ],
        });
        self.geo_material_bgs.insert(key, (seq, bg));
    }

    #[inline]
    pub(super) fn geo_material_bg(&self, key: &GeoMaterialTexKey) -> &wgpu::BindGroup {
        if *key == [None; 10] {
            return &self.geo_default_tex_bg;
        }
        self.geo_material_bgs
            .get(key)
            .map(|(_, bg)| bg)
            .unwrap_or(&self.geo_default_tex_bg)
    }

    #[inline]
    pub(super) fn select_geo_pipeline(
        &self,
        transparent: bool,
        double_sided: bool,
        wireframe: bool,
    ) -> &wgpu::RenderPipeline {
        match (transparent, double_sided, wireframe) {
            (false, true, true) => self
                .geo_object_wireframe_pipeline
                .as_ref()
                .unwrap_or(&self.geo_object_pipeline),
            (false, false, true) => self
                .geo_object_cull_wireframe_pipeline
                .as_ref()
                .unwrap_or(&self.geo_object_cull_pipeline),
            (true, true, true) => self
                .geo_object_transparent_wireframe_pipeline
                .as_ref()
                .unwrap_or(&self.geo_object_transparent_pipeline),
            (true, false, true) => self
                .geo_object_transparent_cull_wireframe_pipeline
                .as_ref()
                .unwrap_or(&self.geo_object_transparent_cull_pipeline),
            (false, true, false) => &self.geo_object_pipeline,
            (false, false, false) => &self.geo_object_cull_pipeline,
            (true, true, false) => &self.geo_object_transparent_pipeline,
            (true, false, false) => &self.geo_object_transparent_cull_pipeline,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_cloud_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        label: &str,
        camera_buffer: &wgpu::Buffer,
        cloud_view: &wgpu::TextureView,
        cloud_sampler: &wgpu::Sampler,
        noise_view: &wgpu::TextureView,
        noise_sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(cloud_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(cloud_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(noise_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(noise_sampler),
                },
            ],
        })
    }

    pub(super) fn create_sky_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        camera_buffer: &wgpu::Buffer,
        moon_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        skybox_cube_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_sky_bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(moon_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(skybox_cube_view),
                },
            ],
        })
    }

    pub(super) fn create_star_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        camera_buffer: &wgpu::Buffer,
        star_buffer: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_stars_bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: star_buffer.as_entire_binding(),
                },
            ],
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_shadow_ocean_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        shadow_view: &wgpu::TextureView,
        shadow_sampler: &wgpu::Sampler,
        ocean_buffer: &wgpu::Buffer,
        coastal_sdf_view: &wgpu::TextureView,
        coastal_sdf_sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_shadow_ocean_bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ocean_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(coastal_sdf_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(coastal_sdf_sampler),
                },
            ],
        })
    }

    pub(super) fn sync_shadow_and_ocean_resources(
        &mut self,
        shadows_active: bool,
        shadow_size: u32,
        ocean_opt: Option<&RetainedOceanSurface>,
    ) {
        let mut need_rebind = false;
        let clamped_shadow = shadow_size.clamp(512, 4096);
        if shadows_active {
            let needs_alloc = match self.shadow_target {
                Some((sz, _, _)) => sz != clamped_shadow,
                None => true,
            };
            if needs_alloc {
                let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("strata_3d_shadow_map"),
                    size: wgpu::Extent3d {
                        width: clamped_shadow,
                        height: clamped_shadow,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Depth32Float,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                self.shadow_target = Some((clamped_shadow, tex, view));
                self.shadow_cache_sig = None;
                need_rebind = true;
            }
        }

        let mut has_sdf = false;
        if let Some(ocean) = ocean_opt {
            if ocean.enabled && ocean.coastal_shoaling {
                if let Some(ref sdf) = ocean.coastal_sdf {
                    let expected_bytes = (sdf.width as usize)
                        .saturating_mul(sdf.height as usize)
                        .saturating_mul(4);
                    if sdf.width > 0 && sdf.height > 0 && sdf.rgba8.len() == expected_bytes {
                        has_sdf = true;
                        let needs_upload = match self.coastal_sdf_cached {
                            Some((id, rev, w, h, _, _)) => {
                                id != sdf.id
                                    || rev != sdf.revision
                                    || w != sdf.width
                                    || h != sdf.height
                            }
                            None => true,
                        };
                        if needs_upload {
                            let same_dims = match self.coastal_sdf_cached {
                                Some((_, _, w, h, _, _)) => w == sdf.width && h == sdf.height,
                                None => false,
                            };
                            if same_dims {
                                if let Some((id, rev, w, h, ref tex, _)) =
                                    self.coastal_sdf_cached.as_mut()
                                {
                                    self.queue.write_texture(
                                        wgpu::TexelCopyTextureInfo {
                                            texture: tex,
                                            mip_level: 0,
                                            origin: wgpu::Origin3d::ZERO,
                                            aspect: wgpu::TextureAspect::All,
                                        },
                                        &sdf.rgba8,
                                        wgpu::TexelCopyBufferLayout {
                                            offset: 0,
                                            bytes_per_row: Some(*w * 4),
                                            rows_per_image: Some(*h),
                                        },
                                        wgpu::Extent3d {
                                            width: *w,
                                            height: *h,
                                            depth_or_array_layers: 1,
                                        },
                                    );
                                    *id = sdf.id;
                                    *rev = sdf.revision;
                                }
                            } else {
                                let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                                    label: Some("strata_3d_coastal_sdf_tex"),
                                    size: wgpu::Extent3d {
                                        width: sdf.width,
                                        height: sdf.height,
                                        depth_or_array_layers: 1,
                                    },
                                    mip_level_count: 1,
                                    sample_count: 1,
                                    dimension: wgpu::TextureDimension::D2,
                                    format: wgpu::TextureFormat::Rgba8Unorm,
                                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                                        | wgpu::TextureUsages::COPY_DST,
                                    view_formats: &[],
                                });
                                self.queue.write_texture(
                                    wgpu::TexelCopyTextureInfo {
                                        texture: &tex,
                                        mip_level: 0,
                                        origin: wgpu::Origin3d::ZERO,
                                        aspect: wgpu::TextureAspect::All,
                                    },
                                    &sdf.rgba8,
                                    wgpu::TexelCopyBufferLayout {
                                        offset: 0,
                                        bytes_per_row: Some(sdf.width * 4),
                                        rows_per_image: Some(sdf.height),
                                    },
                                    wgpu::Extent3d {
                                        width: sdf.width,
                                        height: sdf.height,
                                        depth_or_array_layers: 1,
                                    },
                                );
                                let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                                self.coastal_sdf_cached =
                                    Some((sdf.id, sdf.revision, sdf.width, sdf.height, tex, view));
                                need_rebind = true;
                            }
                        }
                    }
                }
            }
            let gpu_ocean = GpuOceanUniforms::from_retained(ocean, has_sdf);
            self.queue.write_buffer(
                &self.ocean_uniform_buffer,
                0,
                bytemuck::bytes_of(&gpu_ocean),
            );
        } else {
            self.queue.write_buffer(
                &self.ocean_uniform_buffer,
                0,
                bytemuck::bytes_of(&GpuOceanUniforms::disabled()),
            );
        }

        if need_rebind {
            let shadow_view = self
                .shadow_target
                .as_ref()
                .map(|(_, _, v)| v)
                .unwrap_or(&self.shadow_fallback_view);
            let sdf_view = self
                .coastal_sdf_cached
                .as_ref()
                .map(|(_, _, _, _, _, v)| v)
                .unwrap_or(&self.coastal_sdf_fallback_view);
            self.shadow_ocean_bind_group = Self::create_shadow_ocean_bind_group(
                &self.device,
                &self.shadow_ocean_bgl,
                shadow_view,
                &self.shadow_sampler,
                &self.ocean_uniform_buffer,
                sdf_view,
                &self.coastal_sdf_sampler,
            );
        }
    }

    pub(super) fn create_terrain_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        camera_buffer: &wgpu::Buffer,
        slab_buffer: &wgpu::Buffer,
        instance_buffer: &wgpu::Buffer,
        atlas_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        land_mask_view: &wgpu::TextureView,
        env_wrap_sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_terrain_bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: slab_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: instance_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(land_mask_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(env_wrap_sampler),
                },
            ],
        })
    }

    pub(super) fn upload_environment_assets(
        &mut self,
        env: &RetainedEnvironmentAssets,
        unlimited_budget: bool,
    ) -> (bool, bool) {
        let perf = gpu_perf_logging_enabled();
        let mut terrain_rebind = false;
        let mut env_deferred = false;
        let mut heavy_uploads = 0usize;

        if let Some(ref land) = env.land_mask {
            let key = Some((land.id, land.revision));
            if self.env_state.land_mask_id_rev != key {
                if !unlimited_budget && heavy_uploads >= 1 {
                    env_deferred = true;
                } else {
                    let t0 = std::time::Instant::now();
                    self.env_state.land_mask_view = create_rgba8_2d_view_opts(
                        &self.device,
                        &self.queue,
                        "strata_env_land_mask",
                        land.width,
                        land.height,
                        &land.rgba8,
                        MipGenMode::LinearBox,
                    );
                    if perf {
                        eprintln!(
                            "[perf] env land_mask {}x{} -> {:.2}ms",
                            land.width,
                            land.height,
                            t0.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                    self.env_state.land_mask_id_rev = key;
                    terrain_rebind = true;
                    heavy_uploads += 1;
                }
            }
        }

        if let Some(ref clouds) = env.cloud_map {
            let key = Some((clouds.id, clouds.revision));
            if self.env_state.cloud_map_id_rev != key {
                if !unlimited_budget && heavy_uploads >= 1 {
                    env_deferred = true;
                } else {
                    let t0 = std::time::Instant::now();
                    self.env_state.cloud_map_view = create_cloud_density_r8_view(
                        &self.device,
                        &self.queue,
                        "strata_env_cloud_map",
                        clouds.width,
                        clouds.height,
                        &clouds.rgba8,
                    );
                    if perf {
                        eprintln!(
                            "[perf] env cloud_map {}x{} -> {:.2}ms",
                            clouds.width,
                            clouds.height,
                            t0.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                    self.env_state.cloud_map_id_rev = key;
                    self.cloud_bind_group = Self::create_cloud_bind_group(
                        &self.device,
                        &self.cloud_bind_group_layout,
                        "strata_3d_cloud_bg",
                        &self.camera_buffer,
                        &self.env_state.cloud_map_view,
                        &self.env_state.env_sampler,
                        &self.env_state.cloud_noise_view,
                        &self.env_state.cloud_noise_sampler,
                    );
                    heavy_uploads += 1;
                }
            }
        }

        let mut sky_rebind = false;

        if let Some(ref moon) = env.moon_texture {
            let key = Some((moon.id, moon.revision));
            if self.env_state.moon_tex_id_rev != key {
                if !unlimited_budget && heavy_uploads >= 1 {
                    env_deferred = true;
                } else {
                    let t0 = std::time::Instant::now();
                    self.env_state.moon_view = create_rgba8_2d_view(
                        &self.device,
                        &self.queue,
                        "strata_env_moon_tex",
                        moon.width,
                        moon.height,
                        &moon.rgba8,
                    );
                    if perf {
                        eprintln!(
                            "[perf] env moon {}x{} -> {:.2}ms",
                            moon.width,
                            moon.height,
                            t0.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                    self.env_state.moon_tex_id_rev = key;
                    sky_rebind = true;
                    heavy_uploads += 1;
                }
            }
        }

        match &env.skybox_cubemap {
            Some(cube) => {
                let key = Some((cube.id, cube.revision));
                if self.env_state.skybox_cube_id_rev != key {
                    if !unlimited_budget && heavy_uploads >= 1 {
                        env_deferred = true;
                    } else {
                        let t0 = std::time::Instant::now();
                        self.env_state.skybox_cube_view = create_rgba8_cube_view(
                            &self.device,
                            &self.queue,
                            "strata_env_skybox_cube",
                            cube.face_size,
                            &cube.faces_rgba8,
                            wgpu::TextureFormat::Rgba8Unorm,
                        );
                        if perf {
                            eprintln!(
                                "[perf] env skybox 6x{} -> {:.2}ms",
                                cube.face_size,
                                t0.elapsed().as_secs_f64() * 1000.0
                            );
                        }
                        self.env_state.skybox_cube_id_rev = key;
                        sky_rebind = true;
                        heavy_uploads += 1;
                    }
                }
            }
            None => {
                if self.env_state.skybox_cube_id_rev.is_some() {
                    let black_face = Arc::new(vec![0u8, 0, 0, 0]);
                    self.env_state.skybox_cube_view = create_rgba8_cube_view(
                        &self.device,
                        &self.queue,
                        "strata_env_skybox_fallback",
                        1,
                        &[
                            Arc::clone(&black_face),
                            Arc::clone(&black_face),
                            Arc::clone(&black_face),
                            Arc::clone(&black_face),
                            Arc::clone(&black_face),
                            black_face,
                        ],
                        wgpu::TextureFormat::Rgba8Unorm,
                    );
                    self.env_state.skybox_cube_id_rev = None;
                    sky_rebind = true;
                }
            }
        }

        if sky_rebind {
            self.sky_bind_group = Self::create_sky_bind_group(
                &self.device,
                &self.sky_bind_group_layout,
                &self.camera_buffer,
                &self.env_state.moon_view,
                &self.env_state.env_sampler,
                &self.env_state.skybox_cube_view,
            );
        }

        if let Some(ref stars) = env.stars {
            let ptr = Arc::as_ptr(stars) as usize;
            let len = stars.len();
            if self.env_state.stars_ptr != ptr || self.env_state.stars_len != len {
                let gpu_stars: Vec<GpuStar> = stars
                    .iter()
                    .map(|s: &RetainedStar| GpuStar {
                        icrf_dir_mag: [s.icrf_dir[0], s.icrf_dir[1], s.icrf_dir[2], s.vmag],
                        color: s.color,
                    })
                    .collect();
                if gpu_stars.len() > self.env_state.star_capacity {
                    let new_cap = gpu_stars.len().next_power_of_two().max(64);
                    self.env_state.star_buffer =
                        self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("strata_3d_stars_grown"),
                            size: (new_cap * std::mem::size_of::<GpuStar>()) as u64,
                            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                    self.env_state.star_capacity = new_cap;
                    self.star_bind_group = Self::create_star_bind_group(
                        &self.device,
                        &self.star_bind_group_layout,
                        &self.camera_buffer,
                        &self.env_state.star_buffer,
                    );
                }
                if !gpu_stars.is_empty() {
                    self.queue.write_buffer(
                        &self.env_state.star_buffer,
                        0,
                        bytemuck::cast_slice(&gpu_stars),
                    );
                }
                self.env_state.stars_ptr = ptr;
                self.env_state.stars_len = len;
                self.env_state.star_count = gpu_stars.len() as u32;
            }
        }

        let _ = heavy_uploads;
        (terrain_rebind, env_deferred)
    }

}
