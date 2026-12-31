use super::*;

impl Wgpu3DRenderer {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_scene_to_view_internal(
        &mut self,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
        clear_color_target: bool,
        multi_viewport_mode: bool,
        overlay_bind_group: Option<&wgpu::BindGroup>,
        overrides: RenderPassOverrides,
        external_encoder: Option<&mut wgpu::CommandEncoder>,
    ) -> Option<usize> {
        if scene.msaa_samples() > 0 && scene.msaa_samples() != self.sample_count {
            self.set_sample_count(scene.msaa_samples());
        }
        let perf = gpu_perf_logging_enabled();
        let t_start = std::time::Instant::now();
        let mut t_env = 0.0f64;
        let mut t_slab = 0.0f64;
        let mut t_atlas = 0.0f64;
        let mut t_inst = 0.0f64;
        let mut t_dyn = 0.0f64;

        self.frame_index += 1;
        let frame_idx = self.frame_index;
        let mesh_budget = usize::MAX;
        let tex_budget = if unlimited_upload_budget || frame_idx <= 2 {
            usize::MAX
        } else {
            DEFAULT_TEXTURE_UPLOAD_BUDGET
        };

        let vp_w_u32 = viewport
            .map(|v| v[2].max(1.0).round() as u32)
            .unwrap_or_else(|| target_width.max(1));
        let vp_h_u32 = viewport
            .map(|v| v[3].max(1.0).round() as u32)
            .unwrap_or_else(|| target_height.max(1));

        let mut used_fallback_scene_meshes = false;
        let (mut cam, terrain_frame_opt) = if let Some(retained) = scene.retained_handle() {
            let terrain = retained.snapshot_terrain();
            if terrain.is_some() || scene.meshes.is_empty() {
                (retained.camera(), terrain)
            } else {
                used_fallback_scene_meshes = true;
                let scene_key = (
                    retained.identity_id(),
                    vp_w_u32,
                    vp_h_u32,
                    scene.cache_fingerprint(),
                );
                let frame = if let Some((seq, existing)) =
                    self.cached_fallback_frames.get_mut(&scene_key)
                {
                    *seq = frame_idx;
                    Arc::clone(existing)
                } else {
                    let built = Arc::new(fallback_frame_from_scene3d(
                        scene,
                        vp_w_u32 as f32,
                        vp_h_u32 as f32,
                    ));
                    self.cached_fallback_frames
                        .insert(scene_key, (frame_idx, Arc::clone(&built)));
                    built
                };
                (frame.camera, Some(frame))
            }
        } else if let Some(terrain) = scene.retained_terrain() {
            (terrain.camera, Some(Arc::clone(terrain)))
        } else {
            used_fallback_scene_meshes = true;
            let scene_key = (
                scene as *const Scene3D as usize,
                vp_w_u32,
                vp_h_u32,
                scene.cache_fingerprint(),
            );
            let frame =
                if let Some((seq, existing)) = self.cached_fallback_frames.get_mut(&scene_key) {
                    *seq = frame_idx;
                    Arc::clone(existing)
                } else {
                    let built = Arc::new(fallback_frame_from_scene3d(
                        scene,
                        vp_w_u32 as f32,
                        vp_h_u32 as f32,
                    ));
                    self.cached_fallback_frames
                        .insert(scene_key, (frame_idx, Arc::clone(&built)));
                    built
                };
            (frame.camera, Some(frame))
        };
        if let Some(ov_cam) = overrides.camera {
            cam = ov_cam;
        }
        if overrides.transparent_background {
            cam.background = Background3D::Transparent;
            cam.stars_visible = false;
            cam.sun_visible = false;
            cam.moon_visible = false;
            cam.realistic_25d_sky = 0.0;
            cam.stars_intensity = 0.0;
        } else if let Some(bg) = overrides.background {
            cam.background = bg;
        }

        // 1. Update camera uniform buffer unconditionally (O(1) tiny uniform write).
        let vp_w = viewport
            .map(|v| v[2])
            .unwrap_or_else(|| target_width.max(1) as f32)
            .max(1.0);
        let vp_h = viewport
            .map(|v| v[3])
            .unwrap_or_else(|| target_height.max(1) as f32)
            .max(1.0);
        let shadow_frustum = compute_shadow_light_vp_rte(&cam, cam.shadow_map_size);
        let shadows_active = shadow_frustum.active;
        let gpu_cam = GpuCameraUniforms::from_retained(
            &cam,
            vp_w,
            vp_h,
            shadow_frustum.light_vp_rte,
            shadow_frustum.shadow_radius_m,
            shadows_active,
        );
        self.queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&gpu_cam));

        // 2. Upload incremental tile meshes/textures, environment assets, and prepare draw instances.
        let mut draw_count = 0usize;
        let mut all_terrain_opaque = true;
        let mut terrain_batches: Vec<((u32, bool), std::ops::Range<u32>)> = Vec::new();
        let mut shadow_terrain_batches: Vec<((u32, bool), std::ops::Range<u32>)> = Vec::new();
        let mut dynamic_draws: Vec<(u64, [f64; 3], [f32; 4], bool)> = Vec::new();
        let mut geo_opaque_batches: Vec<(GeoBatchKey, std::ops::Range<u32>)> = Vec::new();
        let mut geo_transparent_batches: Vec<(GeoBatchKey, std::ops::Range<u32>)> = Vec::new();
        let mut staged_geo_instances: Vec<GpuGeoInstance> = Vec::new();
        let mut terrain_inst_sig: u64 = 0;

        if let Some(frame) = terrain_frame_opt.as_ref() {
            let frame_changed = frame.geometry_revision != self.last_geometry_rev
                || self
                    .last_terrain_frame
                    .as_ref()
                    .map(|p| !Arc::ptr_eq(p, frame))
                    .unwrap_or(true);
            let _ = frame_changed;
            self.last_geometry_rev = frame.geometry_revision;
            self.last_terrain_frame = Some(Arc::clone(frame));

            let tp0 = std::time::Instant::now();
            let (env_dirty, env_deferred) = if let Some(ref env) = frame.environment {
                self.upload_environment_assets(env, unlimited_upload_budget || frame_idx <= 1)
            } else {
                (false, false)
            };
            t_env = tp0.elapsed().as_secs_f64() * 1000.0;

            let tp1 = std::time::Instant::now();
            let (bg_dirty, mesh_deferred) = self.slab.upload_meshes(
                &self.device,
                &self.queue,
                &frame.meshes,
                frame.instances.iter().map(|inst| inst.key),
                frame_idx,
                mesh_budget,
            );
            t_slab = tp1.elapsed().as_secs_f64() * 1000.0;

            let tp2 = std::time::Instant::now();
            let tex_deferred =
                self.atlas
                    .upload_textures(&self.queue, &frame.textures, frame_idx, tex_budget);
            t_atlas = tp2.elapsed().as_secs_f64() * 1000.0;

            if env_deferred || mesh_deferred || tex_deferred {
                if let Some(retained) = scene.retained_handle() {
                    retained.request_gpu_continuation();
                }
            }

            let tp3 = std::time::Instant::now();
            let mut tagged_instances = std::mem::take(&mut self.scratch_tagged_instances);
            tagged_instances.clear();
            tagged_instances.reserve(frame.instances.len());
            for inst in &frame.instances {
                let Some((base_v, grid_res, has_skirts, bounding_radius)) =
                    self.slab.resident_slot(inst.key, inst.mesh_revision)
                else {
                    continue;
                };
                let (cx_hi, cx_lo) = split_f64_to_f32(inst.center_ecef[0]);
                let (cy_hi, cy_lo) = split_f64_to_f32(inst.center_ecef[1]);
                let (cz_hi, cz_lo) = split_f64_to_f32(inst.center_ecef[2]);
                let tex_layer = self.atlas.layer_for(inst.texture_id, inst.texture_revision);
                let night_layer = self
                    .atlas
                    .layer_for(inst.night_texture_id, inst.night_texture_revision);
                let mut blend_alpha = inst.blend_alpha.clamp(0.0, 1.0);
                let mut blend_layer = if inst.blend_texture_id.is_some()
                    && (blend_alpha < 0.999 || (inst.texture_id.is_some() && tex_layer == 0))
                {
                    self.atlas
                        .layer_for(inst.blend_texture_id, inst.blend_texture_revision)
                } else {
                    0
                };
                // If the newly requested child texture hasn't finished uploading to the GPU atlas yet
                // (`tex_layer == 0`), keep showing 100% of the resident parent texture (`blend_alpha = 0.0`)
                // instead of flashing a solid fallback color for a frame!
                let eff_tint = if inst.texture_id.is_some() && tex_layer == 0 {
                    if blend_layer != 0 {
                        blend_alpha = 0.0;
                        inst.tint
                    } else {
                        [0.14, 0.19, 0.27, 1.0]
                    }
                } else {
                    inst.tint
                };
                if blend_layer == tex_layer {
                    blend_layer = 0;
                    blend_alpha = 1.0;
                }
                if eff_tint[3] < 0.999 {
                    all_terrain_opaque = false;
                }
                let in_shadow = shadows_active
                    && shadow_frustum
                        .tile_intersects_shadow_frustum(inst.center_ecef, bounding_radius);
                tagged_instances.push((
                    (grid_res, has_skirts),
                    in_shadow,
                    GpuTileInstance {
                        center_high: [cx_hi, cy_hi, cz_hi, 0.0],
                        center_low: [cx_lo, cy_lo, cz_lo, 0.0],
                        uv_rect: inst.uv_rect,
                        night_uv_rect: inst.night_uv_rect,
                        blend_uv_rect: inst.blend_uv_rect,
                        tint: eff_tint,
                        tile_meta: [base_v, tex_layer, u32::from(inst.unlit), night_layer],
                        blend_meta: [blend_layer, blend_alpha.to_bits(), 0, 0],
                    },
                ));
            }
            // Group by topology, placing shadow-frustum tiles contiguously first within each group
            // so main pass draws full topology ranges and shadow pass draws only culled subranges.
            tagged_instances.sort_by_key(|(topo, in_shadow, _)| (*topo, !*in_shadow));
            let max_storage_bytes = (self.device.limits().max_storage_buffer_binding_size as u64)
                .min(self.device.limits().max_buffer_size);
            let max_instances =
                ((max_storage_bytes / std::mem::size_of::<GpuTileInstance>() as u64)
                    .min(usize::MAX as u64) as usize)
                    .max(1);
            if tagged_instances.len() > max_instances {
                tagged_instances.truncate(max_instances);
            }
            let mut instances_gpu = std::mem::take(&mut self.scratch_instances_gpu);
            instances_gpu.clear();
            instances_gpu.reserve(tagged_instances.len());
            for (topo, in_shadow, gpu_inst) in tagged_instances.drain(..) {
                let idx = instances_gpu.len() as u32;
                instances_gpu.push(gpu_inst);
                if in_shadow {
                    if let Some((last_topo, range)) = shadow_terrain_batches.last_mut() {
                        if *last_topo == topo && range.end == idx {
                            range.end = idx + 1;
                        } else {
                            shadow_terrain_batches.push((topo, idx..(idx + 1)));
                        }
                    } else {
                        shadow_terrain_batches.push((topo, idx..(idx + 1)));
                    }
                }
                if let Some((last_topo, range)) = terrain_batches.last_mut() {
                    if *last_topo == topo && range.end == idx {
                        range.end = idx + 1;
                        continue;
                    }
                }
                terrain_batches.push((topo, idx..(idx + 1)));
            }

            let inst_bytes: &[u8] = bytemuck::cast_slice(&instances_gpu);
            let inst_sig = hash_bytes64(inst_bytes);
            if shadows_active {
                terrain_inst_sig = inst_sig;
            }
            let mut instance_resized = false;
            if instances_gpu.len() > self.instance_capacity {
                let new_cap = instances_gpu
                    .len()
                    .next_power_of_two()
                    .max(2048)
                    .min(max_instances);
                self.instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("strata_3d_tile_instances_grown"),
                    size: (new_cap * std::mem::size_of::<GpuTileInstance>()) as u64,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.instance_capacity = new_cap;
                instance_resized = true;
            }
            if bg_dirty || instance_resized || env_dirty {
                self.terrain_bind_group = Self::create_terrain_bind_group(
                    &self.device,
                    &self.terrain_bind_group_layout,
                    &self.camera_buffer,
                    &self.slab.buffer,
                    &self.instance_buffer,
                    &self.atlas.view,
                    &self.terrain_sampler,
                    &self.env_state.land_mask_view,
                    &self.env_state.env_sampler,
                );
            }
            if !instances_gpu.is_empty() {
                if instance_resized || inst_sig != self.last_uploaded_terrain_sig {
                    self.queue
                        .write_buffer(&self.instance_buffer, 0, inst_bytes);
                    self.last_uploaded_terrain_sig = inst_sig;
                }
                draw_count = instances_gpu.len();
            } else {
                self.last_uploaded_terrain_sig = 0;
            }
            self.scratch_tagged_instances = tagged_instances;
            self.scratch_instances_gpu = instances_gpu;
            t_inst = tp3.elapsed().as_secs_f64() * 1000.0;

            let tp4 = std::time::Instant::now();
            for dm in &frame.dynamic_meshes {
                if dm.vertices.is_empty() || dm.indices.is_empty() {
                    continue;
                }
                let vb_bytes: &[u8] = bytemuck::cast_slice(&dm.vertices);
                let ib_bytes: &[u8] = bytemuck::cast_slice(&dm.indices);
                let mut need_recreate = true;
                if let Some(existing) = self.dynamic_meshes.get_mut(&dm.id) {
                    existing.last_used_seq = frame_idx;
                    if existing.revision == dm.revision {
                        need_recreate = false;
                    } else if existing.vbuf.size() >= vb_bytes.len() as u64
                        && existing.ibuf.size() >= ib_bytes.len() as u64
                    {
                        self.queue.write_buffer(&existing.vbuf, 0, vb_bytes);
                        self.queue.write_buffer(&existing.ibuf, 0, ib_bytes);
                        existing.revision = dm.revision;
                        existing.index_count = dm.indices.len() as u32;
                        need_recreate = false;
                    }
                }
                if need_recreate {
                    let vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("strata_3d_dyn_vb"),
                        size: (vb_bytes.len() as u64).next_power_of_two().max(256),
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.queue.write_buffer(&vbuf, 0, vb_bytes);
                    let ibuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("strata_3d_dyn_ib"),
                        size: (ib_bytes.len() as u64).next_power_of_two().max(64),
                        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.queue.write_buffer(&ibuf, 0, ib_bytes);
                    self.dynamic_meshes.insert(
                        dm.id,
                        CachedDynamicGpuMesh {
                            revision: dm.revision,
                            vbuf,
                            ibuf,
                            index_count: dm.indices.len() as u32,
                            last_used_seq: frame_idx,
                        },
                    );
                }
                dynamic_draws.push((dm.id, dm.anchor_ecef, dm.color, dm.unlit));
            }

            for asset in frame.geo_mesh_assets.iter() {
                if asset.vertices.is_empty() || asset.indices.is_empty() {
                    continue;
                }
                let asset_tex_id = asset
                    .albedo_texture
                    .as_deref()
                    .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                    .map(|(tid, _)| tid);
                let mut need_upload = true;
                if let Some(existing) = self.geo_meshes.get_mut(&asset.id) {
                    existing.last_used_seq = frame_idx;
                    existing.albedo_tex_id = asset_tex_id;
                    if existing.revision == asset.revision {
                        need_upload = false;
                    }
                }
                if need_upload {
                    let mut packed_verts: Vec<GpuGeoVertex> =
                        Vec::with_capacity(asset.vertices.len());
                    let mut has_vertex_alpha = false;
                    let vcols = asset.vertex_colors.as_deref();
                    for (vi, v) in asset.vertices.iter().enumerate() {
                        let c = vcols
                            .and_then(|cols| cols.get(vi).copied())
                            .unwrap_or([1.0, 1.0, 1.0, 1.0]);
                        if c[3] < 0.999 {
                            has_vertex_alpha = true;
                        }
                        packed_verts.push(GpuGeoVertex {
                            pos_u: v.pos_u,
                            norm_v: v.norm_v,
                            color: c,
                        });
                    }
                    let vb_bytes: &[u8] = bytemuck::cast_slice(&packed_verts);
                    let ib_bytes: &[u8] = bytemuck::cast_slice(&asset.indices);
                    let mut need_recreate = true;
                    if let Some(existing) = self.geo_meshes.get_mut(&asset.id) {
                        if existing.vbuf.size() >= vb_bytes.len() as u64
                            && existing.ibuf.size() >= ib_bytes.len() as u64
                        {
                            self.queue.write_buffer(&existing.vbuf, 0, vb_bytes);
                            self.queue.write_buffer(&existing.ibuf, 0, ib_bytes);
                            existing.revision = asset.revision;
                            existing.index_count = asset.indices.len() as u32;
                            existing.has_vertex_alpha = has_vertex_alpha;
                            existing.albedo_tex_id = asset_tex_id;
                            existing.last_used_seq = frame_idx;
                            need_recreate = false;
                        }
                    }
                    if need_recreate {
                        let vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("strata_3d_geo_vb"),
                            size: (vb_bytes.len() as u64).next_power_of_two().max(256),
                            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        self.queue.write_buffer(&vbuf, 0, vb_bytes);
                        let ibuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("strata_3d_geo_ib"),
                            size: (ib_bytes.len() as u64).next_power_of_two().max(64),
                            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        self.queue.write_buffer(&ibuf, 0, ib_bytes);
                        self.geo_meshes.insert(
                            asset.id,
                            CachedGeoGpuMesh {
                                revision: asset.revision,
                                vbuf,
                                ibuf,
                                index_count: asset.indices.len() as u32,
                                has_vertex_alpha,
                                albedo_tex_id: asset_tex_id,
                                last_used_seq: frame_idx,
                            },
                        );
                    }
                }
            }

            if !frame.geo_instances.is_empty() {
                let mut opaque_items: Vec<(GeoBatchKey, GpuGeoInstance)> =
                    Vec::with_capacity(frame.geo_instances.len());
                let mut transparent_items: Vec<(f64, GeoBatchKey, GpuGeoInstance)> = Vec::new();

                for inst in frame.geo_instances.iter() {
                    let inst_tex_info = inst
                        .albedo_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx));
                    let normal_tid = inst
                        .normal_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let mr_tid = inst
                        .metallic_roughness_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let ao_tid = inst
                        .ao_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let emissive_tid = inst
                        .emissive_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let clearcoat_tid = inst
                        .clearcoat_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let anisotropy_tid = inst
                        .anisotropy_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let sheen_tid = inst
                        .sheen_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let transmission_tid = inst
                        .transmission_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let height_tid = inst
                        .height_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);

                    let Some((mesh_has_alpha, mesh_tex_id)) =
                        self.geo_meshes.get_mut(&inst.mesh_id).map(|m| {
                            m.last_used_seq = frame_idx;
                            (m.has_vertex_alpha, m.albedo_tex_id)
                        })
                    else {
                        continue;
                    };
                    let (eff_albedo_tid, tex_has_alpha) =
                        if let Some((tid, t_alpha)) = inst_tex_info {
                            (Some(tid), t_alpha)
                        } else if let Some(tid) = mesh_tex_id {
                            let t_alpha = self
                                .geo_textures
                                .get_mut(&tid)
                                .map(|t| {
                                    t.last_used_seq = frame_idx;
                                    t.has_alpha
                                })
                                .unwrap_or(false);
                            (Some(tid), t_alpha)
                        } else {
                            (None, false)
                        };

                    let tex_key: GeoMaterialTexKey = [
                        eff_albedo_tid,
                        normal_tid,
                        mr_tid,
                        ao_tid,
                        emissive_tid,
                        clearcoat_tid,
                        anisotropy_tid,
                        sheen_tid,
                        transmission_tid,
                        height_tid,
                    ];
                    self.ensure_geo_material_bg(tex_key, frame_idx);

                    let mut flags: u32 = 0;
                    if inst.receive_shadows {
                        flags |= 1 << 0;
                    }
                    if normal_tid.is_some() {
                        flags |= 1 << 1;
                    }
                    if mr_tid.is_some() {
                        flags |= 1 << 2;
                    }
                    if ao_tid.is_some() {
                        flags |= 1 << 3;
                    }
                    if emissive_tid.is_some() {
                        flags |= 1 << 4;
                    }
                    if clearcoat_tid.is_some() {
                        flags |= 1 << 5;
                    }
                    if anisotropy_tid.is_some() {
                        flags |= 1 << 6;
                    }
                    if sheen_tid.is_some() {
                        flags |= 1 << 7;
                    }
                    if transmission_tid.is_some() {
                        flags |= 1 << 8;
                    }
                    if height_tid.is_some() {
                        flags |= 1 << 9;
                    }
                    if eff_albedo_tid.is_some() {
                        flags |= 1 << 10;
                    }

                    let alpha_mode_bits: u32 = match inst.alpha_mode {
                        AlphaMode3D::Opaque => 0,
                        AlphaMode3D::Mask => 1,
                        AlphaMode3D::Blend => 2,
                    };
                    let is_standard_opaque_pbr = !inst.unlit
                        && inst.alpha_mode == AlphaMode3D::Opaque
                        && inst.clearcoat <= 1e-4
                        && inst.anisotropy.abs() <= 1e-3
                        && inst.sheen_color == [0.0, 0.0, 0.0]
                        && inst.iridescence <= 1e-3
                        && inst.transmission <= 1e-4
                        && inst.subsurface <= 1e-3
                        && inst.height_scale <= 1e-4
                        && inst.uv_rotation_rad.abs() <= 1e-6
                        && (inst.ior - 1.5).abs() <= 1e-4
                        && (inst.specular_factor - 1.0).abs() <= 1e-4
                        && (inst.specular_color[0] - 1.0).abs() <= 1e-4
                        && (inst.specular_color[1] - 1.0).abs() <= 1e-4
                        && (inst.specular_color[2] - 1.0).abs() <= 1e-4
                        && (flags & ((1 << 1) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 8) | (1 << 9))) == 0;
                    let mode_bits = alpha_mode_bits
                        | if inst.unlit { 4 } else { 0 }
                        | if self.color_format.is_srgb() { 8 } else { 0 }
                        | if is_standard_opaque_pbr { 16 } else { 0 };

                    let eff_emissive = if emissive_tid.is_some()
                        && inst.emissive_rgb[0] == 0.0
                        && inst.emissive_rgb[1] == 0.0
                        && inst.emissive_rgb[2] == 0.0
                    {
                        [1.0, 1.0, 1.0]
                    } else {
                        [
                            inst.emissive_rgb[0].max(0.0),
                            inst.emissive_rgb[1].max(0.0),
                            inst.emissive_rgb[2].max(0.0),
                        ]
                    };
                    let eff_sheen_color = if sheen_tid.is_some()
                        && inst.sheen_color[0] == 0.0
                        && inst.sheen_color[1] == 0.0
                        && inst.sheen_color[2] == 0.0
                    {
                        [1.0, 1.0, 1.0]
                    } else {
                        inst.sheen_color
                    };

                    let (ax_hi, ax_lo) = split_f64_to_f32(inst.anchor_ecef[0]);
                    let (ay_hi, ay_lo) = split_f64_to_f32(inst.anchor_ecef[1]);
                    let (az_hi, az_lo) = split_f64_to_f32(inst.anchor_ecef[2]);
                    let gpu_inst = GpuGeoInstance {
                        anchor_high: [ax_hi, ay_hi, az_hi, inst.alpha_cutoff.clamp(0.0, 1.0)],
                        anchor_low: [ax_lo, ay_lo, az_lo, inst.accent_mix],
                        col0: [
                            inst.model_cols[0][0],
                            inst.model_cols[0][1],
                            inst.model_cols[0][2],
                            inst.roughness.clamp(0.04, 1.0),
                        ],
                        col1: [
                            inst.model_cols[1][0],
                            inst.model_cols[1][1],
                            inst.model_cols[1][2],
                            inst.metalness.clamp(0.0, 1.0),
                        ],
                        col2: [
                            inst.model_cols[2][0],
                            inst.model_cols[2][1],
                            inst.model_cols[2][2],
                            inst.normal_scale.clamp(0.0, 4.0),
                        ],
                        base_color: inst.base_color,
                        emissive: [
                            eff_emissive[0],
                            eff_emissive[1],
                            eff_emissive[2],
                            inst.ao_strength.clamp(0.0, 1.0),
                        ],
                        specular_ior: [
                            inst.specular_color[0].clamp(0.0, 1.0),
                            inst.specular_color[1].clamp(0.0, 1.0),
                            inst.specular_color[2].clamp(0.0, 1.0),
                            inst.ior.clamp(1.0, 2.5),
                        ],
                        clearcoat_spec: [
                            inst.clearcoat.clamp(0.0, 1.0),
                            inst.clearcoat_roughness.clamp(0.04, 1.0),
                            inst.clearcoat_normal_scale.clamp(0.0, 4.0),
                            inst.specular_factor.clamp(0.0, 1.0),
                        ],
                        aniso_height: [
                            inst.anisotropy.clamp(-1.0, 1.0),
                            inst.anisotropy_rotation_rad,
                            inst.sheen_roughness.clamp(0.04, 1.0),
                            inst.height_scale.max(0.0),
                        ],
                        sheen_irid: [
                            eff_sheen_color[0].clamp(0.0, 1.0),
                            eff_sheen_color[1].clamp(0.0, 1.0),
                            eff_sheen_color[2].clamp(0.0, 1.0),
                            inst.iridescence.clamp(0.0, 1.0),
                        ],
                        irid_trans: [
                            inst.iridescence_ior.clamp(1.0, 2.5),
                            inst.iridescence_thickness_nm.clamp(100.0, 1200.0),
                            inst.transmission.clamp(0.0, 1.0),
                            inst.thickness.clamp(0.0, 10.0),
                        ],
                        attenuation: [
                            inst.attenuation_color[0].clamp(0.0, 1.0),
                            inst.attenuation_color[1].clamp(0.0, 1.0),
                            inst.attenuation_color[2].clamp(0.0, 1.0),
                            inst.attenuation_distance.max(1e-4),
                        ],
                        subsurface: [
                            inst.subsurface_color[0].clamp(0.0, 1.0),
                            inst.subsurface_color[1].clamp(0.0, 1.0),
                            inst.subsurface_color[2].clamp(0.0, 1.0),
                            inst.subsurface.clamp(0.0, 1.0),
                        ],
                        uv_params: [
                            inst.uv_offset[0],
                            inst.uv_offset[1],
                            inst.uv_scale[0],
                            inst.uv_scale[1],
                        ],
                        uv_rotation_rad: inst.uv_rotation_rad,
                        subsurface_radius: inst.subsurface_radius.max(0.0),
                        flags,
                        mode_bits,
                    };
                    let batch_key = GeoBatchKey {
                        mesh_id: inst.mesh_id,
                        tex_key,
                        double_sided: inst.double_sided,
                        wireframe: inst.wireframe,
                        cast_shadows: inst.cast_shadows,
                    };
                    let has_transmission =
                        inst.transmission > 0.001 && inst.metalness < 0.999;
                    let is_transparent = match inst.alpha_mode {
                        AlphaMode3D::Blend => true,
                        AlphaMode3D::Mask => has_transmission,
                        AlphaMode3D::Opaque => {
                            has_transmission
                                || inst.base_color[3] < 0.999
                                || mesh_has_alpha
                                || tex_has_alpha
                        }
                    };
                    if !is_transparent {
                        opaque_items.push((batch_key, gpu_inst));
                    } else {
                        let dx = inst.anchor_ecef[0] - cam.eye_ecef[0];
                        let dy = inst.anchor_ecef[1] - cam.eye_ecef[1];
                        let dz = inst.anchor_ecef[2] - cam.eye_ecef[2];
                        let dist_sq = dx * dx + dy * dy + dz * dz;
                        transparent_items.push((dist_sq, batch_key, gpu_inst));
                    }
                }

                opaque_items.sort_by_key(|(key, _)| *key);
                // Sort transparent instances back-to-front (largest distance from camera eye first).
                transparent_items.sort_by(|a, b| b.0.total_cmp(&a.0));
                staged_geo_instances.reserve(opaque_items.len() + transparent_items.len());

                let push_batches =
                    |items: Vec<(GeoBatchKey, GpuGeoInstance)>,
                     staged: &mut Vec<GpuGeoInstance>,
                     batches: &mut Vec<(GeoBatchKey, std::ops::Range<u32>)>| {
                        for (key, gpu_inst) in items {
                            let idx = staged.len() as u32;
                            staged.push(gpu_inst);
                            if let Some((last_key, range)) = batches.last_mut() {
                                if *last_key == key && range.end == idx {
                                    range.end = idx + 1;
                                    continue;
                                }
                            }
                            batches.push((key, idx..(idx + 1)));
                        }
                    };
                push_batches(
                    opaque_items,
                    &mut staged_geo_instances,
                    &mut geo_opaque_batches,
                );
                let sorted_transparent: Vec<(GeoBatchKey, GpuGeoInstance)> = transparent_items
                    .into_iter()
                    .map(|(_, key, gi)| (key, gi))
                    .collect();
                push_batches(
                    sorted_transparent,
                    &mut staged_geo_instances,
                    &mut geo_transparent_batches,
                );
            }

            // Evict deleted/unreferenced geo meshes, geo textures, material bind groups, dynamic
            // meshes, and fallback scenes after a 32-frame grace window.
            const GEO_CACHE_EVICT_FRAMES: u64 = 32;
            self.geo_meshes
                .retain(|_, m| frame_idx.saturating_sub(m.last_used_seq) <= GEO_CACHE_EVICT_FRAMES);
            self.geo_textures
                .retain(|_, t| frame_idx.saturating_sub(t.last_used_seq) <= GEO_CACHE_EVICT_FRAMES);
            self.geo_material_bgs
                .retain(|_, (seq, _)| frame_idx.saturating_sub(*seq) <= GEO_CACHE_EVICT_FRAMES);
            self.dynamic_meshes
                .retain(|_, m| frame_idx.saturating_sub(m.last_used_seq) <= GEO_CACHE_EVICT_FRAMES);
            self.cached_fallback_frames
                .retain(|_, (seq, _)| frame_idx.saturating_sub(*seq) <= GEO_CACHE_EVICT_FRAMES);

            t_dyn = tp4.elapsed().as_secs_f64() * 1000.0;
        }

        if !staged_geo_instances.is_empty() {
            if staged_geo_instances.len() > self.geo_instance_capacity {
                let new_cap = staged_geo_instances.len().next_power_of_two().max(256);
                self.geo_instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("strata_3d_geo_instances_grown"),
                    size: (new_cap * std::mem::size_of::<GpuGeoInstance>()) as u64,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.geo_instance_capacity = new_cap;
                self.geo_object_bind_group =
                    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("strata_3d_geo_object_bg_grown"),
                        layout: &self.geo_object_bind_group_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: self.camera_buffer.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: self.geo_instance_buffer.as_entire_binding(),
                            },
                        ],
                    });
            }
            self.queue.write_buffer(
                &self.geo_instance_buffer,
                0,
                bytemuck::cast_slice(&staged_geo_instances),
            );
        }

        if !dynamic_draws.is_empty() {
            let stride = self.dynamic_uniform_stride as usize;
            if dynamic_draws.len() > self.dynamic_uniform_capacity {
                let new_cap = dynamic_draws.len().next_power_of_two().max(64);
                self.dynamic_uniform_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("strata_3d_dynamic_uniforms_grown"),
                    size: (new_cap * stride) as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.dynamic_uniform_capacity = new_cap;
                self.dynamic_bind_group =
                    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("strata_3d_dynamic_bg_grown"),
                        layout: &self.dynamic_bind_group_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: self.camera_buffer.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: &self.dynamic_uniform_buffer,
                                    offset: 0,
                                    size: std::num::NonZeroU64::new(std::mem::size_of::<
                                        GpuDynamicUniforms,
                                    >(
                                    )
                                        as u64),
                                }),
                            },
                        ],
                    });
            }
            let mut staged = vec![0u8; dynamic_draws.len() * stride];
            for (i, (_, anchor, color, unlit)) in dynamic_draws.iter().enumerate() {
                let (ax_hi, ax_lo) = split_f64_to_f32(anchor[0]);
                let (ay_hi, ay_lo) = split_f64_to_f32(anchor[1]);
                let (az_hi, az_lo) = split_f64_to_f32(anchor[2]);
                let dyn_u = GpuDynamicUniforms {
                    anchor_high: [ax_hi, ay_hi, az_hi, 0.0],
                    anchor_low: [ax_lo, ay_lo, az_lo, 0.0],
                    color: *color,
                    dyn_meta: [u32::from(*unlit), 0, 0, 0],
                };
                let bytes = bytemuck::bytes_of(&dyn_u);
                staged[i * stride..i * stride + bytes.len()].copy_from_slice(bytes);
            }
            self.queue
                .write_buffer(&self.dynamic_uniform_buffer, 0, &staged);
        }

        let mut particle_draws: Vec<(u32, Option<u64>)> = Vec::new();
        if let Some(frame) = terrain_frame_opt.as_ref() {
            if !frame.particle_layers.is_empty() {
                for tex in frame.particle_textures.iter() {
                    if tex.width == 0
                        || tex.height == 0
                        || tex.rgba8.len() < (tex.width as usize) * (tex.height as usize) * 4
                    {
                        continue;
                    }
                    let need_upload = match self.particle_textures.get(&tex.id) {
                        Some(cached) => {
                            cached.revision != tex.revision
                                || cached.width != tex.width
                                || cached.height != tex.height
                        }
                        None => true,
                    };
                    if need_upload {
                        let gpu_tex = self.device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("strata_3d_particle_sprite_tex"),
                            size: wgpu::Extent3d {
                                width: tex.width,
                                height: tex.height,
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
                                texture: &gpu_tex,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::All,
                            },
                            &tex.rgba8[..(tex.width as usize) * (tex.height as usize) * 4],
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
                        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("strata_3d_particle_sprite_bg"),
                            layout: &self.particle_tex_bgl,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::TextureView(&view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::Sampler(
                                        &self.particle_sampler,
                                    ),
                                },
                            ],
                        });
                        self.particle_textures.insert(
                            tex.id,
                            CachedParticleTexture {
                                revision: tex.revision,
                                width: tex.width,
                                height: tex.height,
                                _texture: gpu_tex,
                                bind_group: bg,
                            },
                        );
                    }
                }

                let norm3 = |v: [f32; 3], fallback: [f32; 3]| -> [f32; 3] {
                    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    if l > 1e-6 {
                        [v[0] / l, v[1] / l, v[2] / l]
                    } else {
                        fallback
                    }
                };
                let cam_right = norm3(
                    [cam.view_rot[0][0], cam.view_rot[1][0], cam.view_rot[2][0]],
                    [1.0, 0.0, 0.0],
                );
                let cam_up = norm3(
                    [cam.view_rot[0][1], cam.view_rot[1][1], cam.view_rot[2][1]],
                    [0.0, 1.0, 0.0],
                );
                let meters_per_px_at_1m = 2.0 / (vp_h * cam.proj[1][1].abs().max(0.05));

                let active_layers: Vec<&RetainedParticleLayer> = frame
                    .particle_layers
                    .iter()
                    .filter(|l| l.particle_count > 0 && l.color[3] > 0.002)
                    .collect();
                if !active_layers.is_empty() {
                    let stride = self.particle_uniform_stride as usize;
                    if active_layers.len() > self.particle_uniform_capacity {
                        let new_cap = active_layers.len().next_power_of_two().max(16);
                        let u_size = std::mem::size_of::<GpuParticleLayerUniforms>() as u64;
                        self.particle_uniform_buffer =
                            self.device.create_buffer(&wgpu::BufferDescriptor {
                                label: Some("strata_3d_particle_uniforms_grown"),
                                size: (new_cap * stride) as u64,
                                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                                mapped_at_creation: false,
                            });
                        self.particle_uniform_capacity = new_cap;
                        self.particle_common_bind_group =
                            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                                label: Some("strata_3d_particle_common_bg_grown"),
                                layout: &self.particle_common_bgl,
                                entries: &[
                                    wgpu::BindGroupEntry {
                                        binding: 0,
                                        resource: self.camera_buffer.as_entire_binding(),
                                    },
                                    wgpu::BindGroupEntry {
                                        binding: 1,
                                        resource: wgpu::BindingResource::Buffer(
                                            wgpu::BufferBinding {
                                                buffer: &self.particle_uniform_buffer,
                                                offset: 0,
                                                size: std::num::NonZeroU64::new(u_size),
                                            },
                                        ),
                                    },
                                ],
                            });
                    }
                    let mut staged = vec![0u8; active_layers.len() * stride];
                    for (i, layer) in active_layers.iter().enumerate() {
                        let (sprite_mode, tex_id_opt) = match layer.sprite {
                            RetainedParticleSprite::Textured(tid) => (0u32, Some(tid)),
                            RetainedParticleSprite::ProceduralStreak => (1u32, None),
                            RetainedParticleSprite::ProceduralSnowflake => (2u32, None),
                            RetainedParticleSprite::ProceduralPellet => (3u32, None),
                            RetainedParticleSprite::ProceduralCurtain => (4u32, None),
                        };
                        let billboard_mode = match layer.billboard {
                            RetainedParticleBillboard::VelocityAligned => 0u32,
                            RetainedParticleBillboard::CameraFacing => 1u32,
                        };
                        let gpu_u = GpuParticleLayerUniforms {
                            basis_east: [
                                layer.basis_east[0],
                                layer.basis_east[1],
                                layer.basis_east[2],
                                layer.wrapped_phase[0],
                            ],
                            basis_north: [
                                layer.basis_north[0],
                                layer.basis_north[1],
                                layer.basis_north[2],
                                layer.wrapped_phase[1],
                            ],
                            basis_up: [
                                layer.basis_up[0],
                                layer.basis_up[1],
                                layer.basis_up[2],
                                layer.wrapped_phase[2],
                            ],
                            forward_bias: [
                                layer.forward_bias_world[0],
                                layer.forward_bias_world[1],
                                layer.forward_bias_world[2],
                                0.0,
                            ],
                            cam_right_mpx: [
                                cam_right[0],
                                cam_right[1],
                                cam_right[2],
                                meters_per_px_at_1m,
                            ],
                            cam_up_pad: [cam_up[0], cam_up[1], cam_up[2], 0.0],
                            altitude_bounds: layer.altitude_bounds,
                            volume_params: layer.volume_params,
                            motion_params: layer.motion_params,
                            size_params: layer.size_params,
                            flutter_clamp: layer.flutter_clamp,
                            color: layer.color,
                            meta: [
                                sprite_mode,
                                billboard_mode,
                                layer.seed,
                                layer.particle_count,
                            ],
                        };
                        let bytes = bytemuck::bytes_of(&gpu_u);
                        staged[i * stride..i * stride + bytes.len()].copy_from_slice(bytes);
                        particle_draws.push((layer.particle_count, tex_id_opt));
                    }
                    self.queue
                        .write_buffer(&self.particle_uniform_buffer, 0, &staged);
                }
            }
        }

        // 2b. Upload retained `PrimitiveTopology::LineList` batches and stage RTE anchor offsets.
        let mut line_opaque_draws: Vec<(u64, u32)> = Vec::new();
        let mut line_alpha_draws: Vec<(u64, u32)> = Vec::new();
        let mut line_overlay_draws: Vec<(u64, u32)> = Vec::new();
        if let Some(frame) = terrain_frame_opt.as_ref() {
            if !frame.line_batches.is_empty() {
                let mut active_lines: Vec<(&RetainedLineBatch, u32)> = Vec::new();
                for batch in frame.line_batches.iter() {
                    if batch.vertices.len() < 2 {
                        continue;
                    }
                    let usable_verts = (batch.vertices.len() & !1) as u32;
                    let needs_upload = self
                        .line_batches
                        .get(&batch.id)
                        .map(|c| c.revision != batch.revision || c.vertex_count != usable_verts)
                        .unwrap_or(true);
                    if needs_upload {
                        let byte_len = (usable_verts as usize
                            * std::mem::size_of::<RetainedLineVertex>())
                            as u64;
                        let vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("strata_3d_line_batch_vb"),
                            size: byte_len.max(4),
                            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        self.queue.write_buffer(
                            &vbuf,
                            0,
                            bytemuck::cast_slice(&batch.vertices[..usable_verts as usize]),
                        );
                        self.line_batches.insert(
                            batch.id,
                            CachedLineBatch {
                                revision: batch.revision,
                                vbuf,
                                vertex_count: usable_verts,
                                last_used_seq: frame_idx,
                            },
                        );
                    } else if let Some(cached) = self.line_batches.get_mut(&batch.id) {
                        cached.last_used_seq = frame_idx;
                    }
                    active_lines.push((batch, usable_verts));
                }
                if !active_lines.is_empty() {
                    let stride = self.line_uniform_stride as usize;
                    if active_lines.len() > self.line_uniform_capacity {
                        self.line_uniform_capacity = active_lines.len().next_power_of_two();
                        self.line_uniform_buffer =
                            self.device.create_buffer(&wgpu::BufferDescriptor {
                                label: Some("strata_3d_line_uniforms_grown"),
                                size: (self.line_uniform_capacity * stride) as u64,
                                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                                mapped_at_creation: false,
                            });
                        self.line_bind_group =
                            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                                label: Some("strata_3d_line_bg_grown"),
                                layout: &self.line_bind_group_layout,
                                entries: &[
                                    wgpu::BindGroupEntry {
                                        binding: 0,
                                        resource: self.camera_buffer.as_entire_binding(),
                                    },
                                    wgpu::BindGroupEntry {
                                        binding: 1,
                                        resource: wgpu::BindingResource::Buffer(
                                            wgpu::BufferBinding {
                                                buffer: &self.line_uniform_buffer,
                                                offset: 0,
                                                size: std::num::NonZeroU64::new(
                                                    std::mem::size_of::<GpuLineUniforms>() as u64,
                                                ),
                                            },
                                        ),
                                    },
                                ],
                            });
                    }
                    let mut staged = vec![0u8; active_lines.len() * stride];
                    for (i, (batch, _)) in active_lines.iter().enumerate() {
                        let u = GpuLineUniforms {
                            anchor_rel_eye: [
                                (batch.anchor_ecef[0] - cam.eye_ecef[0]) as f32,
                                (batch.anchor_ecef[1] - cam.eye_ecef[1]) as f32,
                                (batch.anchor_ecef[2] - cam.eye_ecef[2]) as f32,
                                0.0,
                            ],
                        };
                        let bytes = bytemuck::bytes_of(&u);
                        staged[i * stride..i * stride + bytes.len()].copy_from_slice(bytes);
                        let offset = (i as u32) * self.line_uniform_stride;
                        if !batch.depth_test {
                            line_overlay_draws.push((batch.id, offset));
                        } else if batch.opaque {
                            line_opaque_draws.push((batch.id, offset));
                        } else {
                            line_alpha_draws.push((batch.id, offset));
                        }
                    }
                    self.queue
                        .write_buffer(&self.line_uniform_buffer, 0, &staged);
                }
            }
            if frame_idx.is_multiple_of(256) && self.line_batches.len() > 64 {
                self.line_batches
                    .retain(|_, v| frame_idx.saturating_sub(v.last_used_seq) < 256);
            }
        }

        // 2c. Compile & stage custom `Material3D::Shader` WGSL draws (graceful PBR fallback on failure).
        let mut custom_shader_draws: Vec<(u64, u64, u32)> = Vec::new();
        let mut custom_shader_handled_mesh_ids: HashSet<u64> = HashSet::new();
        if used_fallback_scene_meshes {
            let mut staged_uniforms: Vec<(u64, u64, GpuCustomShaderUniforms)> = Vec::new();
            for (mesh_idx, mesh) in scene.meshes.iter().enumerate() {
                let Material3D::Shader {
                    vertex_shader,
                    fragment_shader,
                    uniforms,
                    ..
                } = &mesh.material
                else {
                    continue;
                };
                let vs_wgsl = match vertex_shader {
                    Some(ShaderSource::Wgsl(s)) => Some(s.as_str()),
                    _ => None,
                };
                let fs_wgsl = match fragment_shader {
                    Some(ShaderSource::Wgsl(s)) => Some(s.as_str()),
                    _ => None,
                };
                let combined_wgsl = match (vs_wgsl, fs_wgsl) {
                    (Some(vs), Some(fs)) if vs == fs => vs.to_string(),
                    (Some(vs), Some(fs)) => format!("{vs}\n{fs}"),
                    (Some(vs), None) if vs.contains("@fragment") => vs.to_string(),
                    (None, Some(fs)) if fs.contains("@vertex") => fs.to_string(),
                    (None, Some(fs)) => format!("{CUSTOM_SHADER_WGSL_VS_PRELUDE}\n{fs}"),
                    _ => continue,
                };
                let source_hash = hash_bytes64(combined_wgsl.as_bytes());
                if !self.ensure_custom_shader_pipeline(source_hash, &combined_wgsl) {
                    continue;
                }
                let mesh_key =
                    hash_mesh_geometry(&mesh.geometry, crate::texture3d::UvTransform::IDENTITY);
                if !self.custom_shader_meshes.contains_key(&mesh_key) {
                    let Some((rte_verts, inds)) = mesh3d_geometry_to_rte(
                        &mesh.geometry,
                        crate::texture3d::UvTransform::IDENTITY,
                    ) else {
                        continue;
                    };
                    if inds.is_empty() {
                        continue;
                    }
                    let cverts: Vec<GpuCustomShaderVertex> = rte_verts
                        .iter()
                        .map(|v| GpuCustomShaderVertex {
                            position: v.position(),
                            normal: v.normal(),
                            uv: v.uv(),
                        })
                        .collect();
                    let vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("strata_3d_custom_shader_vb"),
                        size: (cverts.len() * std::mem::size_of::<GpuCustomShaderVertex>()) as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.queue
                        .write_buffer(&vbuf, 0, bytemuck::cast_slice(&cverts));
                    let ibuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("strata_3d_custom_shader_ib"),
                        size: (inds.len() * 4) as u64,
                        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.queue
                        .write_buffer(&ibuf, 0, bytemuck::cast_slice(&inds));
                    self.custom_shader_meshes.insert(
                        mesh_key,
                        CachedCustomShaderMesh {
                            vbuf,
                            ibuf,
                            index_count: inds.len() as u32,
                            last_used_seq: frame_idx,
                        },
                    );
                } else if let Some(cached) = self.custom_shader_meshes.get_mut(&mesh_key) {
                    cached.last_used_seq = frame_idx;
                }
                let model_cols =
                    transform3d_model_cols(mesh.transform.rotation, mesh.transform.scale);
                let rel_x = (mesh.transform.position[0] as f64 - cam.eye_ecef[0]) as f32;
                let rel_y = (mesh.transform.position[1] as f64 - cam.eye_ecef[1]) as f32;
                let rel_z = (mesh.transform.position[2] as f64 - cam.eye_ecef[2]) as f32;
                let mut custom_f32 = [[0.0f32; 4]; 16];
                for (ui, (_, &val)) in uniforms.iter().take(64).enumerate() {
                    custom_f32[ui / 4][ui % 4] = val;
                }
                let gpu_u = GpuCustomShaderUniforms {
                    view_proj_rte: cam.view_proj_rte,
                    model_col0: [model_cols[0][0], model_cols[0][1], model_cols[0][2], rel_x],
                    model_col1: [model_cols[1][0], model_cols[1][1], model_cols[1][2], rel_y],
                    model_col2: [model_cols[2][0], model_cols[2][1], model_cols[2][2], rel_z],
                    eye_time: [
                        cam.eye_ecef[0] as f32,
                        cam.eye_ecef[1] as f32,
                        cam.eye_ecef[2] as f32,
                        cam.time_s,
                    ],
                    sun_dir: [
                        cam.sun_dir[0],
                        cam.sun_dir[1],
                        cam.sun_dir[2],
                        uniforms.len().min(64) as f32,
                    ],
                    custom_f32,
                };
                staged_uniforms.push((source_hash, mesh_key, gpu_u));
                custom_shader_handled_mesh_ids
                    .insert(0xD800_0000_0000_0000u64 | (mesh_idx as u64 + 1));
            }
            if !staged_uniforms.is_empty() {
                let stride = self.custom_shader_uniform_stride as usize;
                if staged_uniforms.len() > self.custom_shader_uniform_capacity {
                    self.custom_shader_uniform_capacity = staged_uniforms.len().next_power_of_two();
                    self.custom_shader_uniform_buffer =
                        self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("strata_3d_custom_shader_uniforms_grown"),
                            size: (self.custom_shader_uniform_capacity * stride) as u64,
                            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                    self.custom_shader_bind_group =
                        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("strata_3d_custom_shader_bg_grown"),
                            layout: &self.custom_shader_bgl,
                            entries: &[wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: &self.custom_shader_uniform_buffer,
                                    offset: 0,
                                    size: std::num::NonZeroU64::new(std::mem::size_of::<
                                        GpuCustomShaderUniforms,
                                    >(
                                    )
                                        as u64),
                                }),
                            }],
                        });
                }
                let mut staged = vec![0u8; staged_uniforms.len() * stride];
                for (i, (sh_hash, mesh_key, u)) in staged_uniforms.iter().enumerate() {
                    let bytes = bytemuck::bytes_of(u);
                    staged[i * stride..i * stride + bytes.len()].copy_from_slice(bytes);
                    custom_shader_draws.push((
                        *sh_hash,
                        *mesh_key,
                        (i as u32) * self.custom_shader_uniform_stride,
                    ));
                }
                self.queue
                    .write_buffer(&self.custom_shader_uniform_buffer, 0, &staged);
            }
            if frame_idx.is_multiple_of(256) && self.custom_shader_meshes.len() > 64 {
                self.custom_shader_meshes
                    .retain(|_, v| frame_idx.saturating_sub(v.last_used_seq) < 256);
            }
        }

        // 2d. Rasterize `Scene3D::overlay` (if present) into a cached GPU RGBA texture bind group.
        let scene_overlay_bg = self.prepare_scene_overlay_3d(scene, vp_w_u32, vp_h_u32);

        let ocean_opt = terrain_frame_opt.as_ref().and_then(|f| f.ocean.as_deref());
        self.sync_shadow_and_ocean_resources(shadows_active, cam.shadow_map_size, ocean_opt);

        let topology_batches: Vec<(wgpu::Buffer, u32, std::ops::Range<u32>)> = terrain_batches
            .into_iter()
            .filter_map(|((g, s), range)| {
                let (buf, cnt) = self.ensure_topology(g, s);
                if cnt > 0 && !range.is_empty() {
                    Some((buf, cnt, range))
                } else {
                    None
                }
            })
            .collect();
        let shadow_topology_batches: Vec<(wgpu::Buffer, u32, std::ops::Range<u32>)> =
            shadow_terrain_batches
                .into_iter()
                .filter_map(|((g, s), range)| {
                    let (buf, cnt) = self.ensure_topology(g, s);
                    if cnt > 0 && !range.is_empty() {
                        Some((buf, cnt, range))
                    } else {
                        None
                    }
                })
                .collect();
        let tw_safe = target_width.max(1);
        let th_safe = target_height.max(1);
        let depth_view = self.ensure_depth_view(tw_safe, th_safe);
        let msaa_color_view = if self.sample_count > 1 {
            Some(self.ensure_msaa_color_view(tw_safe, th_safe))
        } else {
            None
        };
        // Never resolve a fullscreen MSAA attachment directly over a 1x `target_view` that
        // already contains 2D UI pixels: resolve into a 1x intermediate texture and blit
        // scissored strictly to `viewport` onto `target_view` with `LoadOp::Load`.
        let preserve_via_msaa_blit = self.sample_count > 1 && !clear_color_target;
        let msaa_resolve_pair = if preserve_via_msaa_blit {
            Some(self.ensure_msaa_resolve_target(tw_safe, th_safe))
        } else {
            None
        };

        // Low-level GPU extensions (compute + shadow/opaque/water/transparent draws) attached to the scene.
        let gpu_extensions: Vec<crate::gpu_ext::SharedGpuExtension> = scene
            .retained_handle()
            .map(|h| h.gpu_extensions())
            .unwrap_or_default();
        let ext_active = !gpu_extensions.is_empty() && self.depth_texture.is_some();
        let build_terrain_water_mask = ext_active && !topology_batches.is_empty();
        let mut ext_dt_s = 0.0f32;
        if ext_active {
            self.ensure_scene_depth_copy(tw_safe, th_safe);
            if build_terrain_water_mask {
                self.ensure_terrain_water_mask(tw_safe, th_safe);
            }
            if self.sample_count > 1 {
                self.ensure_depth_resolve_bg(tw_safe, th_safe, &depth_view);
            }
            let now = std::time::Instant::now();
            ext_dt_s = self
                .ext_last_instant
                .map(|l| now.duration_since(l).as_secs_f32())
                .unwrap_or(0.0)
                .clamp(0.0, 0.25);
            self.ext_last_instant = Some(now);
        }

        let clear_op = if !clear_color_target && !preserve_via_msaa_blit {
            wgpu::LoadOp::Load
        } else if multi_viewport_mode && !preserve_via_msaa_blit {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            match cam.background {
                Background3D::Transparent => wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                Background3D::Solid(c) => wgpu::LoadOp::Clear(wgpu::Color {
                    r: c.r() as f64,
                    g: c.g() as f64,
                    b: c.b() as f64,
                    a: c.a() as f64,
                }),
                Background3D::VerticalGradient { .. } => wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            }
        };

        let tp_pass = std::time::Instant::now();
        let ts_slot = self
            .timestamp_profiler
            .as_mut()
            .and_then(|p| p.acquire_idle_slot(&self.device));
        let mut owned_encoder = if external_encoder.is_none() {
            Some(
                self.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("strata_3d_render_encoder"),
                    }),
            )
        } else {
            None
        };
        let encoder: &mut wgpu::CommandEncoder = match external_encoder {
            Some(ext) => ext,
            None => owned_encoder.as_mut().unwrap(),
        };

        let terrain_mask_view = if build_terrain_water_mask {
            self.terrain_water_mask.as_ref().map(|(_, _, _, v)| v)
        } else {
            None
        };
        let ext_ctx = if ext_active {
            Some(crate::gpu_ext::GpuExtensionFrameCtx {
                device_key: self.device_key.clone(),
                device: &self.device,
                queue: &self.queue,
                color_format: self.color_format,
                depth_format: wgpu::TextureFormat::Depth32Float,
                sample_count: self.sample_count,
                camera_buffer: &self.camera_buffer,
                camera: &cam,
                viewport_size: [vp_w, vp_h],
                target_size: [tw_safe, th_safe],
                frame_index: frame_idx,
                dt_s: ext_dt_s,
                scene_depth_view: self.scene_depth_copy.as_ref().map(|(_, _, _, v)| v),
                shadow_map_view: if shadows_active {
                    self.shadow_target.as_ref().map(|(_, _, v)| v)
                } else {
                    None
                },
                shadow_sampler: &self.shadow_sampler,
                land_mask_view: &self.env_state.land_mask_view,
                terrain_water_mask_view: terrain_mask_view,
            })
        } else {
            None
        };
        let ext_opaque_ctx = if ext_active {
            Some(crate::gpu_ext::GpuExtensionFrameCtx {
                device_key: self.device_key.clone(),
                device: &self.device,
                queue: &self.queue,
                color_format: self.color_format,
                depth_format: wgpu::TextureFormat::Depth32Float,
                sample_count: self.sample_count,
                camera_buffer: &self.camera_buffer,
                camera: &cam,
                viewport_size: [vp_w, vp_h],
                target_size: [tw_safe, th_safe],
                frame_index: frame_idx,
                dt_s: ext_dt_s,
                scene_depth_view: None,
                shadow_map_view: if shadows_active {
                    self.shadow_target.as_ref().map(|(_, _, v)| v)
                } else {
                    None
                },
                shadow_sampler: &self.shadow_sampler,
                land_mask_view: &self.env_state.land_mask_view,
                terrain_water_mask_view: terrain_mask_view,
            })
        } else {
            None
        };
        if let Some(ref ctx) = ext_ctx {
            for ext in &gpu_extensions {
                if let Ok(mut g) = ext.lock() {
                    g.encode_compute(ctx, encoder);
                }
            }
        }

        // Opt-in directional shadow map pass for 2.5D mountains, opaque 3D objects, & shadow extensions.
        let mut wrote_shadow_ts = false;
        let has_geo_shadow_casters = geo_opaque_batches.iter().any(|(k, _)| k.cast_shadows);
        let has_ext_shadow_casters = gpu_extensions
            .iter()
            .any(|e| e.lock().map(|g| g.casts_shadows()).unwrap_or(false));
        let any_ext_animating = gpu_extensions
            .iter()
            .any(|e| e.lock().map(|g| g.is_animating()).unwrap_or(false));
        // A shadow map is a pure function of the light frustum and the caster set. When the
        // camera, sun, tiles and shadow-casting objects are bit-identical to the previous
        // frame (and no animated extension casts shadows), reuse the stored depth map (0.00 ms).
        let shadow_sig = if shadows_active && !(has_ext_shadow_casters && any_ext_animating) {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            terrain_inst_sig.hash(&mut h);
            has_ext_shadow_casters.hash(&mut h);
            for col in shadow_frustum.light_vp_rte.iter() {
                for v in col.iter() {
                    v.to_bits().hash(&mut h);
                }
            }
            shadow_frustum.shadow_radius_m.to_bits().hash(&mut h);
            cam.shadow_map_size.hash(&mut h);
            for (key, range) in &geo_opaque_batches {
                if !key.cast_shadows {
                    continue;
                }
                key.mesh_id.hash(&mut h);
                range.start.hash(&mut h);
                range.end.hash(&mut h);
                if let Some(slice) =
                    staged_geo_instances.get(range.start as usize..range.end as usize)
                {
                    hash_bytes64(bytemuck::cast_slice(slice)).hash(&mut h);
                }
                self.geo_meshes
                    .get(&key.mesh_id)
                    .map(|m| m.revision)
                    .hash(&mut h);
            }
            Some(h.finish())
        } else {
            None
        };
        let shadow_cached = shadow_sig.is_some() && self.shadow_cache_sig == shadow_sig;
        if shadows_active
            && !shadow_cached
            && (draw_count > 0 || has_geo_shadow_casters || has_ext_shadow_casters)
        {
            self.shadow_cache_sig = shadow_sig;
            if let Some((_, _, ref shadow_view)) = self.shadow_target {
                let shadow_ts = ts_slot.and_then(|slot_idx| {
                    self.timestamp_profiler.as_ref().map(|p| {
                        wrote_shadow_ts = true;
                        wgpu::RenderPassTimestampWrites {
                            query_set: &p.slots[slot_idx].query_set,
                            beginning_of_pass_write_index: Some(0),
                            end_of_pass_write_index: Some(1),
                        }
                    })
                });
                let mut spass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_3d_shadow_pass"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: shadow_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: shadow_ts,
                    occlusion_query_set: None,
                });
                if !shadow_topology_batches.is_empty() {
                    spass.set_pipeline(&self.terrain_shadow_pipeline);
                    spass.set_bind_group(0, &self.terrain_bind_group, &[]);
                    for (idx_buf, idx_count, range) in &shadow_topology_batches {
                        spass.set_index_buffer(idx_buf.slice(..), wgpu::IndexFormat::Uint32);
                        spass.draw_indexed(0..*idx_count, 0, range.clone());
                    }
                }
                if has_geo_shadow_casters {
                    spass.set_pipeline(&self.geo_shadow_pipeline);
                    spass.set_bind_group(0, &self.geo_object_bind_group, &[]);
                    for (key, range) in &geo_opaque_batches {
                        if !key.cast_shadows {
                            continue;
                        }
                        let Some(gpu_mesh) = self.geo_meshes.get(&key.mesh_id) else {
                            continue;
                        };
                        spass.set_vertex_buffer(0, gpu_mesh.vbuf.slice(..));
                        spass.set_index_buffer(gpu_mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                        spass.draw_indexed(0..gpu_mesh.index_count, 0, range.clone());
                    }
                }
                if has_ext_shadow_casters {
                    let shadow_ctx = crate::gpu_ext::GpuExtensionShadowCtx {
                        device_key: self.device_key.clone(),
                        device: &self.device,
                        queue: &self.queue,
                        depth_format: wgpu::TextureFormat::Depth32Float,
                        shadow_map_size: cam.shadow_map_size.clamp(512, 4096),
                        light_view_proj_rte: shadow_frustum.light_vp_rte,
                        shadow_radius_m: shadow_frustum.shadow_radius_m,
                        camera_buffer: &self.camera_buffer,
                        camera: &cam,
                        frame_index: frame_idx,
                    };
                    for ext in &gpu_extensions {
                        if let Ok(mut g) = ext.lock() {
                            if g.casts_shadows() {
                                g.render_shadow(&shadow_ctx, &mut spass);
                            }
                        }
                    }
                }
            }
        }

        if build_terrain_water_mask {
            if let (Some((_, _, _, mask_view)), Some((_, _, _, scratch_depth_view))) = (
                self.terrain_water_mask.as_ref(),
                self.scene_depth_copy.as_ref(),
            ) {
                let mut mpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_3d_terrain_water_mask_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: mask_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: scratch_depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                if let Some([vx, vy, vw, vh]) = viewport {
                    let x = vx.max(0.0).min((target_width.saturating_sub(1)) as f32);
                    let y = vy.max(0.0).min((target_height.saturating_sub(1)) as f32);
                    let max_w = (target_width as f32 - x).max(1.0);
                    let max_h = (target_height as f32 - y).max(1.0);
                    let w = vw.max(1.0).min(max_w);
                    let h = vh.max(1.0).min(max_h);
                    let xi = (x.floor() as u32).min(target_width.saturating_sub(1));
                    let yi = (y.floor() as u32).min(target_height.saturating_sub(1));
                    let wi = (w.round() as u32)
                        .max(1)
                        .min(target_width.saturating_sub(xi).max(1));
                    let hi = (h.round() as u32)
                        .max(1)
                        .min(target_height.saturating_sub(yi).max(1));
                    mpass.set_viewport(x, y, w, h, 0.0, 1.0);
                    mpass.set_scissor_rect(xi, yi, wi, hi);
                }
                mpass.set_pipeline(&self.terrain_water_mask_pipeline);
                mpass.set_bind_group(0, &self.terrain_bind_group, &[]);
                mpass.set_bind_group(1, &self.shadow_ocean_bind_group, &[]);
                for (idx_buf, idx_count, range) in &topology_batches {
                    mpass.set_index_buffer(idx_buf.slice(..), wgpu::IndexFormat::Uint32);
                    mpass.draw_indexed(0..*idx_count, 0, range.clone());
                }
            }
        }

        {
            let main_ts = ts_slot.and_then(|slot_idx| {
                self.timestamp_profiler
                    .as_ref()
                    .map(|p| wgpu::RenderPassTimestampWrites {
                        query_set: &p.slots[slot_idx].query_set,
                        beginning_of_pass_write_index: Some(2),
                        end_of_pass_write_index: if ext_active { None } else { Some(3) },
                    })
            });
            let active_color_view = msaa_color_view.as_ref().unwrap_or(target_view);
            let resolve_dest_view = msaa_resolve_pair
                .as_ref()
                .map(|(v, _)| v)
                .unwrap_or(target_view);
            let main_resolve_target = if self.sample_count > 1 && !ext_active {
                Some(resolve_dest_view)
            } else {
                None
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_3d_main_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: active_color_view,
                    resolve_target: main_resolve_target,
                    ops: wgpu::Operations {
                        load: clear_op,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: if ext_active {
                            wgpu::StoreOp::Store
                        } else {
                            wgpu::StoreOp::Discard
                        },
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: main_ts,
                occlusion_query_set: None,
            });

            let apply_viewport = |pass: &mut wgpu::RenderPass<'_>| {
                if let Some([vx, vy, vw, vh]) = viewport {
                    let x = vx.max(0.0).min((target_width.saturating_sub(1)) as f32);
                    let y = vy.max(0.0).min((target_height.saturating_sub(1)) as f32);
                    let max_w = (target_width as f32 - x).max(1.0);
                    let max_h = (target_height as f32 - y).max(1.0);
                    let w = vw.max(1.0).min(max_w);
                    let h = vh.max(1.0).min(max_h);
                    let xi = (x.floor() as u32).min(target_width.saturating_sub(1));
                    let yi = (y.floor() as u32).min(target_height.saturating_sub(1));
                    let wi = (w.round() as u32)
                        .max(1)
                        .min(target_width.saturating_sub(xi).max(1));
                    let hi = (h.round() as u32)
                        .max(1)
                        .min(target_height.saturating_sub(yi).max(1));
                    pass.set_viewport(x, y, w, h, 0.0, 1.0);
                    pass.set_scissor_rect(xi, yi, wi, hi);
                }
            };
            apply_viewport(&mut pass);

            let terrain_first = draw_count > 0
                && all_terrain_opaque
                && !matches!(cam.background, Background3D::Transparent);

            if terrain_first && !topology_batches.is_empty() {
                pass.set_pipeline(&self.terrain_opaque_pipeline);
                pass.set_bind_group(0, &self.terrain_bind_group, &[]);
                pass.set_bind_group(1, &self.shadow_ocean_bind_group, &[]);
                for (idx_buf, idx_count, range) in &topology_batches {
                    pass.set_index_buffer(idx_buf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*idx_count, 0, range.clone());
                }
            }

            let need_scissored_solid_bg = (multi_viewport_mode || !clear_color_target)
                && matches!(cam.background, Background3D::Solid(_));
            if need_scissored_solid_bg
                || matches!(cam.background, Background3D::VerticalGradient { .. })
                || cam.stars_visible
                || cam.sun_visible
                || cam.moon_visible
                || cam.realistic_25d_sky > 0.001
            {
                let grad_opaque = match cam.background {
                    Background3D::VerticalGradient { top, bottom } => {
                        (multi_viewport_mode || !clear_color_target)
                            && top.a() >= 0.999
                            && bottom.a() >= 0.999
                    }
                    Background3D::Solid(c) => c.a() >= 0.999,
                    Background3D::Transparent => false,
                };
                let sky_opaque = grad_opaque
                    || cam.stars_visible
                    || cam.sun_visible
                    || cam.moon_visible
                    || cam.realistic_25d_sky > 0.001;
                pass.set_pipeline(if sky_opaque {
                    &self.sky_opaque_pipeline
                } else {
                    &self.sky_pipeline
                });
                pass.set_bind_group(0, &self.sky_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }

            if cam.stars_visible
                && cam.stars_intensity > 0.001
                && self.env_state.star_count > 0
                && (cam.local_25d_blend < 0.85 || cam.night_stars_25d > 0.001)
            {
                pass.set_pipeline(&self.star_pipeline);
                pass.set_bind_group(0, &self.star_bind_group, &[]);
                pass.draw(0..6, 0..self.env_state.star_count);
            }

            if !terrain_first && !topology_batches.is_empty() {
                pass.set_pipeline(&self.terrain_pipeline);
                pass.set_bind_group(0, &self.terrain_bind_group, &[]);
                pass.set_bind_group(1, &self.shadow_ocean_bind_group, &[]);
                for (idx_buf, idx_count, range) in &topology_batches {
                    pass.set_index_buffer(idx_buf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*idx_count, 0, range.clone());
                }
            }

            if !geo_opaque_batches.is_empty() {
                pass.set_bind_group(0, &self.geo_object_bind_group, &[]);
                pass.set_bind_group(1, &self.shadow_ocean_bind_group, &[]);
                for (key, range) in &geo_opaque_batches {
                    if custom_shader_handled_mesh_ids.contains(&key.mesh_id) {
                        continue;
                    }
                    let Some(gpu_mesh) = self.geo_meshes.get(&key.mesh_id) else {
                        continue;
                    };
                    pass.set_pipeline(self.select_geo_pipeline(
                        false,
                        key.double_sided,
                        key.wireframe,
                    ));
                    pass.set_bind_group(2, self.geo_material_bg(&key.tex_key), &[]);
                    pass.set_vertex_buffer(0, gpu_mesh.vbuf.slice(..));
                    pass.set_index_buffer(gpu_mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..gpu_mesh.index_count, 0, range.clone());
                }
            }

            if !custom_shader_draws.is_empty() {
                for &(sh_hash, mesh_key, dyn_offset) in &custom_shader_draws {
                    let Some(Some(pipeline)) = self
                        .custom_shader_pipelines
                        .get(&(sh_hash, self.sample_count))
                    else {
                        continue;
                    };
                    let Some(mesh) = self.custom_shader_meshes.get(&mesh_key) else {
                        continue;
                    };
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &self.custom_shader_bind_group, &[dyn_offset]);
                    pass.set_vertex_buffer(0, mesh.vbuf.slice(..));
                    pass.set_index_buffer(mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.index_count, 0, 0..1);
                }
            }

            if !line_opaque_draws.is_empty() {
                pass.set_pipeline(&self.line_opaque_depth_pipeline);
                for &(batch_id, dyn_offset) in &line_opaque_draws {
                    let Some(batch) = self.line_batches.get(&batch_id) else {
                        continue;
                    };
                    pass.set_bind_group(0, &self.line_bind_group, &[dyn_offset]);
                    pass.set_vertex_buffer(0, batch.vbuf.slice(..));
                    pass.draw(0..batch.vertex_count, 0..1);
                }
            }

            // Extension opaque geometry writes into the opaque depth buffer BEFORE the depth snapshot copy.
            if let Some(ref octx) = ext_opaque_ctx {
                for ext in &gpu_extensions {
                    if let Ok(mut g) = ext.lock() {
                        g.render_opaque(octx, &mut pass);
                    }
                }
            }

            if let Some(ref ctx) = ext_ctx {
                // End the opaque pass, snapshot (or MSAA-resolve) its depth so water can read the
                // true seabed / hull / custom-opaque distance, then continue drawing with `LoadOp::Load`.
                drop(pass);
                if self.sample_count > 1 {
                    if let (Some((_, _, _, dst_view)), Some((_, _, resolve_bg))) = (
                        self.scene_depth_copy.as_ref(),
                        self.depth_resolve_bg.as_ref(),
                    ) {
                        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("strata_3d_msaa_depth_resolve_pass"),
                            color_attachments: &[],
                            depth_stencil_attachment: Some(
                                wgpu::RenderPassDepthStencilAttachment {
                                    view: dst_view,
                                    depth_ops: Some(wgpu::Operations {
                                        load: wgpu::LoadOp::Clear(1.0),
                                        store: wgpu::StoreOp::Store,
                                    }),
                                    stencil_ops: None,
                                },
                            ),
                            timestamp_writes: None,
                            occlusion_query_set: None,
                        });
                        rpass.set_pipeline(&self.depth_resolve_pipeline);
                        rpass.set_bind_group(0, resolve_bg, &[]);
                        rpass.draw(0..3, 0..1);
                    }
                } else if let (Some(src), Some((cw, ch, dst, _))) =
                    (self.depth_texture.as_ref(), self.scene_depth_copy.as_ref())
                {
                    encoder.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: src,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::DepthOnly,
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: dst,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::DepthOnly,
                        },
                        wgpu::Extent3d {
                            width: *cw,
                            height: *ch,
                            depth_or_array_layers: 1,
                        },
                    );
                }
                let water_ts = ts_slot.and_then(|slot_idx| {
                    self.timestamp_profiler
                        .as_ref()
                        .map(|p| wgpu::RenderPassTimestampWrites {
                            query_set: &p.slots[slot_idx].query_set,
                            beginning_of_pass_write_index: None,
                            end_of_pass_write_index: Some(3),
                        })
                });
                let water_resolve_target = if self.sample_count > 1 {
                    Some(resolve_dest_view)
                } else {
                    None
                };
                pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_3d_water_transparent_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: active_color_view,
                        resolve_target: water_resolve_target,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: water_ts,
                    occlusion_query_set: None,
                });
                apply_viewport(&mut pass);
                for ext in &gpu_extensions {
                    if let Ok(mut g) = ext.lock() {
                        g.render_water(ctx, &mut pass);
                    }
                }
            }

            if (cam.cloud_layer_opacity > 0.004 || cam.local_cloud_opacity > 0.004)
                && self.cloud_index_count > 0
            {
                let eye_r2 = cam.eye_ecef[0] * cam.eye_ecef[0]
                    + cam.eye_ecef[1] * cam.eye_ecef[1]
                    + cam.eye_ecef[2] * cam.eye_ecef[2];
                let cloud_pl = if eye_r2 > 6_396_000.0 * 6_396_000.0 {
                    &self.cloud_pipeline
                } else if eye_r2 < 6_390_000.0 * 6_390_000.0 {
                    &self.cloud_inside_pipeline
                } else {
                    &self.cloud_twosided_pipeline
                };
                pass.set_pipeline(cloud_pl);
                pass.set_bind_group(0, &self.cloud_bind_group, &[]);
                pass.set_vertex_buffer(0, self.cloud_vbuf.slice(..));
                pass.set_index_buffer(self.cloud_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.cloud_index_count, 0, 0..1);
            }

            if !dynamic_draws.is_empty() {
                pass.set_pipeline(&self.dynamic_pipeline);
                for (i, (id, _, _, _)) in dynamic_draws.iter().enumerate() {
                    let Some(gpu_mesh) = self.dynamic_meshes.get(id) else {
                        continue;
                    };
                    let offset = (i as u32) * self.dynamic_uniform_stride;
                    pass.set_bind_group(0, &self.dynamic_bind_group, &[offset]);
                    pass.set_vertex_buffer(0, gpu_mesh.vbuf.slice(..));
                    pass.set_index_buffer(gpu_mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..gpu_mesh.index_count, 0, 0..1);
                }
            }

            if !geo_transparent_batches.is_empty() {
                pass.set_bind_group(0, &self.geo_object_bind_group, &[]);
                pass.set_bind_group(1, &self.shadow_ocean_bind_group, &[]);
                for (key, range) in &geo_transparent_batches {
                    if custom_shader_handled_mesh_ids.contains(&key.mesh_id) {
                        continue;
                    }
                    let Some(gpu_mesh) = self.geo_meshes.get(&key.mesh_id) else {
                        continue;
                    };
                    pass.set_pipeline(self.select_geo_pipeline(
                        true,
                        key.double_sided,
                        key.wireframe,
                    ));
                    pass.set_bind_group(2, self.geo_material_bg(&key.tex_key), &[]);
                    pass.set_vertex_buffer(0, gpu_mesh.vbuf.slice(..));
                    pass.set_index_buffer(gpu_mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..gpu_mesh.index_count, 0, range.clone());
                }
            }

            if let Some(ref ctx) = ext_ctx {
                for ext in &gpu_extensions {
                    if let Ok(mut g) = ext.lock() {
                        g.render_transparent(ctx, &mut pass);
                    }
                }
            }

            if !line_alpha_draws.is_empty() {
                pass.set_pipeline(&self.line_alpha_depth_pipeline);
                for &(batch_id, dyn_offset) in &line_alpha_draws {
                    let Some(batch) = self.line_batches.get(&batch_id) else {
                        continue;
                    };
                    pass.set_bind_group(0, &self.line_bind_group, &[dyn_offset]);
                    pass.set_vertex_buffer(0, batch.vbuf.slice(..));
                    pass.draw(0..batch.vertex_count, 0..1);
                }
            }

            if !line_overlay_draws.is_empty() {
                pass.set_pipeline(&self.line_overlay_no_depth_pipeline);
                for &(batch_id, dyn_offset) in &line_overlay_draws {
                    let Some(batch) = self.line_batches.get(&batch_id) else {
                        continue;
                    };
                    pass.set_bind_group(0, &self.line_bind_group, &[dyn_offset]);
                    pass.set_vertex_buffer(0, batch.vbuf.slice(..));
                    pass.draw(0..batch.vertex_count, 0..1);
                }
            }

            if !particle_draws.is_empty() {
                pass.set_pipeline(&self.particle_pipeline);
                for (i, (count, tex_id_opt)) in particle_draws.iter().enumerate() {
                    let offset = (i as u32) * self.particle_uniform_stride;
                    pass.set_bind_group(0, &self.particle_common_bind_group, &[offset]);
                    let tex_bg = tex_id_opt
                        .and_then(|tid| self.particle_textures.get(&tid))
                        .map(|c| &c.bind_group)
                        .unwrap_or(&self.particle_default_tex_bg);
                    pass.set_bind_group(1, tex_bg, &[]);
                    pass.draw(0..6, 0..*count);
                }
            }

            // Viewport-scoped `Scene3D::overlay` (`Overlay3D`: polylines, markers, circles, labels).
            if let Some(ref sc_ov_bg) = scene_overlay_bg {
                pass.set_pipeline(&self.overlay_main_pass_pipeline);
                pass.set_bind_group(0, sc_ov_bg, &[]);
                pass.draw(0..3, 0..1);
            }

            if let Some(ov_bg) = overlay_bind_group {
                if viewport.is_some() {
                    let tw = target_width.max(1);
                    let th = target_height.max(1);
                    pass.set_viewport(0.0, 0.0, tw as f32, th as f32, 0.0, 1.0);
                    pass.set_scissor_rect(0, 0, tw, th);
                }
                pass.set_pipeline(&self.overlay_main_pass_pipeline);
                pass.set_bind_group(0, ov_bg, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        if let Some((_, ref resolve_bg)) = msaa_resolve_pair {
            let mut bpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_3d_msaa_hybrid_blit_pass"),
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
            if let Some([vx, vy, vw, vh]) = viewport {
                let x = vx.max(0.0).min((tw_safe.saturating_sub(1)) as f32);
                let y = vy.max(0.0).min((th_safe.saturating_sub(1)) as f32);
                let max_w = (tw_safe as f32 - x).max(1.0);
                let max_h = (th_safe as f32 - y).max(1.0);
                let w = vw.max(1.0).min(max_w);
                let h = vh.max(1.0).min(max_h);
                let xi = (x.floor() as u32).min(tw_safe.saturating_sub(1));
                let yi = (y.floor() as u32).min(th_safe.saturating_sub(1));
                let wi = (w.round() as u32)
                    .max(1)
                    .min(tw_safe.saturating_sub(xi).max(1));
                let hi = (h.round() as u32)
                    .max(1)
                    .min(th_safe.saturating_sub(yi).max(1));
                bpass.set_scissor_rect(xi, yi, wi, hi);
            }
            let blit_pipeline = if matches!(cam.background, Background3D::Transparent) {
                &self.overlay_pipeline
            } else {
                &self.scene_blit_pipeline
            };
            bpass.set_pipeline(blit_pipeline);
            bpass.set_bind_group(0, resolve_bg, &[]);
            bpass.draw(0..3, 0..1);
        }
        let tp_sub = std::time::Instant::now();
        if let (Some(slot_idx), Some(ref mut profiler)) =
            (ts_slot, self.timestamp_profiler.as_mut())
        {
            profiler.slots[slot_idx].wrote_shadow = wrote_shadow_ts;
            profiler.slots[slot_idx].wrote_main = true;
            profiler.resolve_and_copy(slot_idx, encoder);
        }
        let returned_ts_slot = if let Some(owned) = owned_encoder {
            self.queue.submit(Some(owned.finish()));
            self.finish_timestamp_slot(ts_slot);
            None
        } else {
            ts_slot
        };
        if perf {
            let tot = t_start.elapsed().as_secs_f64() * 1000.0;
            if tot > 3.0 {
                eprintln!(
                    "[perf] render_scene_to_view tot={:.2}ms (env={:.2} slab={:.2} atlas={:.2} inst={:.2} dyn={:.2} rec={:.2} sub={:.2})",
                    tot,
                    t_env,
                    t_slab,
                    t_atlas,
                    t_inst,
                    t_dyn,
                    tp_sub.duration_since(tp_pass).as_secs_f64() * 1000.0,
                    tp_sub.elapsed().as_secs_f64() * 1000.0
                );
            }
        }
        returned_ts_slot
    }

}
