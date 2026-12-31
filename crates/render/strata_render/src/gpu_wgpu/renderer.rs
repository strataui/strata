use super::*;

/// Hardware-accelerated `wgpu` 3D renderer capable of rendering directly into any `TextureView`
/// (swapchain surface) or offscreen RGBA target.
pub struct Wgpu3DRenderer {
    pub(super) _device_liveness: Arc<()>,
    pub(super) device_key: crate::gpu_ext::GpuDeviceKey,
    pub(super) device: Arc<wgpu::Device>,
    pub(super) queue: Arc<wgpu::Queue>,
    pub(super) color_format: wgpu::TextureFormat,
    pub(super) sample_count: u32,
    pub(super) supports_msaa_4x: bool,
    pub(super) camera_buffer: wgpu::Buffer,
    pub(super) sky_pipeline: wgpu::RenderPipeline,
    pub(super) sky_opaque_pipeline: wgpu::RenderPipeline,
    pub(super) sky_bind_group_layout: wgpu::BindGroupLayout,
    pub(super) sky_bind_group: wgpu::BindGroup,
    pub(super) star_pipeline: wgpu::RenderPipeline,
    pub(super) star_bind_group_layout: wgpu::BindGroupLayout,
    pub(super) star_bind_group: wgpu::BindGroup,
    pub(super) cloud_pipeline: wgpu::RenderPipeline,
    pub(super) cloud_inside_pipeline: wgpu::RenderPipeline,
    pub(super) cloud_twosided_pipeline: wgpu::RenderPipeline,
    pub(super) cloud_bind_group_layout: wgpu::BindGroupLayout,
    pub(super) cloud_bind_group: wgpu::BindGroup,
    pub(super) cloud_vbuf: wgpu::Buffer,
    pub(super) cloud_ibuf: wgpu::Buffer,
    pub(super) cloud_index_count: u32,
    pub(super) env_state: GpuEnvironmentState,
    pub(super) terrain_pipeline: wgpu::RenderPipeline,
    pub(super) terrain_opaque_pipeline: wgpu::RenderPipeline,
    pub(super) terrain_water_mask_pipeline: wgpu::RenderPipeline,
    pub(super) terrain_shadow_pipeline: wgpu::RenderPipeline,
    pub(super) terrain_bind_group_layout: wgpu::BindGroupLayout,
    pub(super) terrain_bind_group: wgpu::BindGroup,
    pub(super) terrain_sampler: wgpu::Sampler,
    pub(super) shadow_ocean_bgl: wgpu::BindGroupLayout,
    pub(super) shadow_ocean_bind_group: wgpu::BindGroup,
    pub(super) shadow_sampler: wgpu::Sampler,
    pub(super) _shadow_fallback_tex: wgpu::Texture,
    pub(super) shadow_fallback_view: wgpu::TextureView,
    pub(super) shadow_target: Option<(u32, wgpu::Texture, wgpu::TextureView)>,
    pub(super) ocean_uniform_buffer: wgpu::Buffer,
    pub(super) coastal_sdf_sampler: wgpu::Sampler,
    pub(super) _coastal_sdf_fallback_tex: wgpu::Texture,
    pub(super) coastal_sdf_fallback_view: wgpu::TextureView,
    pub(super) coastal_sdf_cached: Option<(u64, u64, u32, u32, wgpu::Texture, wgpu::TextureView)>,
    pub(super) instance_buffer: wgpu::Buffer,
    pub(super) instance_capacity: usize,
    pub(super) last_uploaded_terrain_sig: u64,
    pub(super) scratch_tagged_instances: Vec<((u32, bool), bool, GpuTileInstance)>,
    pub(super) scratch_instances_gpu: Vec<GpuTileInstance>,
    pub(super) slab: GpuTileSlabAllocator,
    pub(super) atlas: GpuImageryAtlas,
    pub(super) topologies: HashMap<(u32, bool), CachedIndexTopology>,
    pub(super) dynamic_pipeline: wgpu::RenderPipeline,
    pub(super) dynamic_bind_group_layout: wgpu::BindGroupLayout,
    pub(super) dynamic_uniform_buffer: wgpu::Buffer,
    pub(super) dynamic_uniform_capacity: usize,
    pub(super) dynamic_uniform_stride: u32,
    pub(super) dynamic_bind_group: wgpu::BindGroup,
    pub(super) dynamic_meshes: HashMap<u64, CachedDynamicGpuMesh>,
    pub(super) geo_object_pipeline: wgpu::RenderPipeline,
    pub(super) geo_object_cull_pipeline: wgpu::RenderPipeline,
    pub(super) geo_object_transparent_pipeline: wgpu::RenderPipeline,
    pub(super) geo_object_transparent_cull_pipeline: wgpu::RenderPipeline,
    pub(super) geo_object_wireframe_pipeline: Option<wgpu::RenderPipeline>,
    pub(super) geo_object_cull_wireframe_pipeline: Option<wgpu::RenderPipeline>,
    pub(super) geo_object_transparent_wireframe_pipeline: Option<wgpu::RenderPipeline>,
    pub(super) geo_object_transparent_cull_wireframe_pipeline: Option<wgpu::RenderPipeline>,
    pub(super) geo_shadow_pipeline: wgpu::RenderPipeline,
    pub(super) geo_object_bind_group_layout: wgpu::BindGroupLayout,
    pub(super) geo_object_bind_group: wgpu::BindGroup,
    pub(super) geo_tex_bgl: wgpu::BindGroupLayout,
    pub(super) geo_sampler: wgpu::Sampler,
    pub(super) _geo_default_white_tex: wgpu::Texture,
    pub(super) geo_default_white_view: wgpu::TextureView,
    pub(super) _geo_default_normal_tex: wgpu::Texture,
    pub(super) geo_default_normal_view: wgpu::TextureView,
    pub(super) geo_default_tex_bg: wgpu::BindGroup,
    pub(super) geo_instance_buffer: wgpu::Buffer,
    pub(super) geo_instance_capacity: usize,
    pub(super) geo_meshes: HashMap<u64, CachedGeoGpuMesh>,
    pub(super) geo_textures: HashMap<u64, CachedGeoTexture>,
    pub(super) geo_material_bgs: HashMap<GeoMaterialTexKey, (u64, wgpu::BindGroup)>,
    pub(super) line_opaque_depth_pipeline: wgpu::RenderPipeline,
    pub(super) line_alpha_depth_pipeline: wgpu::RenderPipeline,
    pub(super) line_overlay_no_depth_pipeline: wgpu::RenderPipeline,
    pub(super) line_bind_group_layout: wgpu::BindGroupLayout,
    pub(super) line_uniform_buffer: wgpu::Buffer,
    pub(super) line_uniform_capacity: usize,
    pub(super) line_uniform_stride: u32,
    pub(super) line_bind_group: wgpu::BindGroup,
    pub(super) line_batches: HashMap<u64, CachedLineBatch>,
    pub(super) custom_shader_bgl: wgpu::BindGroupLayout,
    pub(super) custom_shader_uniform_buffer: wgpu::Buffer,
    pub(super) custom_shader_uniform_capacity: usize,
    pub(super) custom_shader_uniform_stride: u32,
    pub(super) custom_shader_bind_group: wgpu::BindGroup,
    pub(super) custom_shader_pipelines: HashMap<(u64, u32), Option<wgpu::RenderPipeline>>,
    pub(super) custom_shader_meshes: HashMap<u64, CachedCustomShaderMesh>,
    pub(super) particle_pipeline: wgpu::RenderPipeline,
    pub(super) particle_common_bgl: wgpu::BindGroupLayout,
    pub(super) particle_tex_bgl: wgpu::BindGroupLayout,
    pub(super) particle_sampler: wgpu::Sampler,
    pub(super) particle_uniform_buffer: wgpu::Buffer,
    pub(super) particle_uniform_capacity: usize,
    pub(super) particle_uniform_stride: u32,
    pub(super) particle_common_bind_group: wgpu::BindGroup,
    pub(super) particle_default_tex_bg: wgpu::BindGroup,
    pub(super) particle_textures: HashMap<u64, CachedParticleTexture>,
    pub(super) overlay_pipeline: wgpu::RenderPipeline,
    pub(super) overlay_main_pass_pipeline: wgpu::RenderPipeline,
    pub(super) scene_blit_pipeline: wgpu::RenderPipeline,
    pub(super) overlay_bind_group_layout: wgpu::BindGroupLayout,
    pub(super) overlay_sampler: wgpu::Sampler,
    pub(super) scene_overlay_cache: Option<CachedSceneOverlay3D>,
    pub(super) depth_resolve_bgl: wgpu::BindGroupLayout,
    pub(super) depth_resolve_pipeline: wgpu::RenderPipeline,
    pub(super) depth_resolve_bg: Option<(u32, u32, wgpu::BindGroup)>,
    pub(super) supersample_resolve_bgl: wgpu::BindGroupLayout,
    pub(super) supersample_resolve_pipeline: wgpu::RenderPipeline,
    pub(super) supersample_params_buffer: wgpu::Buffer,
    pub(super) msaa_color_target: Option<(u32, u32, u32, wgpu::Texture, wgpu::TextureView)>,
    pub(super) msaa_resolve_target: Option<(u32, u32, wgpu::Texture, wgpu::TextureView, wgpu::BindGroup)>,
    pub(super) depth_target: Option<(u32, u32, u32, wgpu::TextureView)>,
    /// Backing texture of `depth_target` (copy/resolve source for the readable opaque-depth snapshot).
    pub(super) depth_texture: Option<wgpu::Texture>,
    /// Readable `Depth32Float` snapshot of the opaque pass depth handed to GPU extensions.
    pub(super) scene_depth_copy: Option<(u32, u32, wgpu::Texture, wgpu::TextureView)>,
    /// Readable `R8Unorm` screen-space terrain water mask (`0.0` = land/sky, `1.0` = water) handed to GPU extensions.
    pub(super) terrain_water_mask: Option<(u32, u32, wgpu::Texture, wgpu::TextureView)>,
    pub(super) ext_last_instant: Option<std::time::Instant>,
    /// Signature of the last rendered shadow map; an identical signature skips the shadow pass.
    pub(super) shadow_cache_sig: Option<u64>,
    pub(super) offscreen: Option<OffscreenTarget>,
    pub(super) timestamp_profiler: Option<GpuTimestampProfiler>,
    pub(super) frame_index: u64,
    pub(super) last_geometry_rev: u64,
    pub(super) last_terrain_frame: Option<Arc<RetainedTerrainFrame>>,
    pub(super) cached_fallback_frames: HashMap<(usize, u32, u32, u64), (u64, Arc<RetainedTerrainFrame>)>,
    pub(super) is_software_adapter: bool,
}

/// Preferred upper cap for storage buffer bindings requested from adapters (512 MiB).
const PREFERRED_MAX_STORAGE_BUFFER_BINDING_SIZE: u32 = 512 * 1024 * 1024;
/// Preferred upper cap for GPU buffer allocations requested from adapters (512 MiB).
const PREFERRED_MAX_BUFFER_SIZE: u64 = 512 * 1024 * 1024;

/// Returns adapter-supported [`wgpu::Limits`] requesting up to [`MAX_ATLAS_LAYERS`] texture array
/// layers and expanded storage/buffer size limits (up to 512 MiB when supported by the adapter).
pub fn preferred_wgpu_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
    let adapter_limits = adapter.limits();
    let mut limits = wgpu::Limits::default();
    limits.max_texture_array_layers = adapter_limits
        .max_texture_array_layers
        .min(MAX_ATLAS_LAYERS)
        .max(limits.max_texture_array_layers)
        .min(adapter_limits.max_texture_array_layers);
    limits.max_storage_buffer_binding_size = adapter_limits
        .max_storage_buffer_binding_size
        .min(PREFERRED_MAX_STORAGE_BUFFER_BINDING_SIZE)
        .max(limits.max_storage_buffer_binding_size)
        .min(adapter_limits.max_storage_buffer_binding_size);
    limits.max_buffer_size = adapter_limits
        .max_buffer_size
        .min(PREFERRED_MAX_BUFFER_SIZE)
        .max(limits.max_buffer_size)
        .min(adapter_limits.max_buffer_size);
    limits
}

/// Acquires the first compatible [`wgpu::Adapter`] whose `request_device` succeeds,
/// preferring discrete GPUs first and automatically failing over across integrated/software
/// adapters when the primary GPU driver reports device loss or resource exhaustion.
pub fn request_working_adapter_and_device(
    instance: &wgpu::Instance,
    compatible_surface: Option<&wgpu::Surface<'_>>,
    label: &str,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let mut candidates: Vec<wgpu::Adapter> = Vec::new();
    let mut seen: Vec<(u32, u32, wgpu::DeviceType, wgpu::Backend, String)> = Vec::new();
    let mut push_unique = |adapter: wgpu::Adapter| {
        if let Some(surface) = compatible_surface {
            if !adapter.is_surface_supported(surface) {
                return;
            }
        }
        let info = adapter.get_info();
        let key = (
            info.vendor,
            info.device,
            info.device_type,
            info.backend,
            info.name,
        );
        if !seen.contains(&key) {
            seen.push(key);
            candidates.push(adapter);
        }
    };

    if let Some(preferred) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface,
            force_fallback_adapter: false,
        }))
    {
        push_unique(preferred);
    }

    let mut enumerated: Vec<wgpu::Adapter> = instance
        .enumerate_adapters(wgpu::Backends::all())
        .into_iter()
        .collect();
    enumerated.sort_by_key(|a| {
        let info = a.get_info();
        let dev_rank = match info.device_type {
            wgpu::DeviceType::DiscreteGpu => 0u8,
            wgpu::DeviceType::IntegratedGpu => 1,
            wgpu::DeviceType::VirtualGpu => 2,
            wgpu::DeviceType::Cpu => 3,
            wgpu::DeviceType::Other => 4,
        };
        let backend_rank = match info.backend {
            wgpu::Backend::Vulkan => 0u8,
            wgpu::Backend::Metal | wgpu::Backend::Dx12 => 1,
            wgpu::Backend::Gl => 2,
            _ => 3,
        };
        (dev_rank, backend_rank)
    });
    for adapter in enumerated {
        push_unique(adapter);
    }

    if candidates.is_empty() {
        return Err(if compatible_surface.is_some() {
            "no compatible wgpu adapter for window surface".to_string()
        } else {
            "no wgpu adapter available".to_string()
        });
    }

    let mut errors = Vec::new();
    for adapter in candidates {
        let info = adapter.get_info();
        let required_limits = preferred_wgpu_limits(&adapter);
        let avail = adapter.features();
        let optional_both =
            avail & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::POLYGON_MODE_LINE);
        let optional_line = avail & wgpu::Features::POLYGON_MODE_LINE;
        let optional_ts = avail & wgpu::Features::TIMESTAMP_QUERY;
        let mut feature_attempts = Vec::with_capacity(4);
        if !optional_both.is_empty() {
            feature_attempts.push(optional_both);
        }
        if !optional_line.is_empty() && !feature_attempts.contains(&optional_line) {
            feature_attempts.push(optional_line);
        }
        if !optional_ts.is_empty() && !feature_attempts.contains(&optional_ts) {
            feature_attempts.push(optional_ts);
        }
        feature_attempts.push(wgpu::Features::empty());

        let mut last_err = None;
        for req_features in feature_attempts {
            match pollster::block_on(adapter.request_device(
                &wgpu::DeviceDescriptor {
                    label: Some(label),
                    required_features: req_features,
                    required_limits: required_limits.clone(),
                    memory_hints: wgpu::MemoryHints::Performance,
                },
                None,
            )) {
                Ok((device, queue)) => return Ok((adapter, device, queue)),
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        if let Some(e) = last_err {
            errors.push(format!(
                "{} ({:?}/{:?}): {e}",
                info.name, info.backend, info.device_type
            ));
        }
    }

    Err(format!("request_device failed: {}", errors.join("; ")))
}

impl Wgpu3DRenderer {
    /// Returns `true` when `adapter` supports 4x MSAA on both `color_format` and `Depth32Float`.
    pub fn adapter_supports_msaa_4x(
        adapter: &wgpu::Adapter,
        color_format: wgpu::TextureFormat,
    ) -> bool {
        let color_flags = adapter.get_texture_format_features(color_format).flags;
        let depth_flags = adapter
            .get_texture_format_features(wgpu::TextureFormat::Depth32Float)
            .flags;
        color_flags.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4)
            && depth_flags.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4)
    }

    /// Creates a headless `Wgpu3DRenderer` using any available hardware or software Vulkan/GL adapter.
    pub fn new_headless(color_format: wgpu::TextureFormat) -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let (adapter, device, queue) =
            request_working_adapter_and_device(&instance, None, "strata_render_wgpu_device")?;
        let is_software = adapter.get_info().device_type == wgpu::DeviceType::Cpu;
        let msaa4 = Self::adapter_supports_msaa_4x(&adapter, color_format);
        let mut renderer = Self::from_device(Arc::new(device), Arc::new(queue), color_format);
        renderer.is_software_adapter = is_software;
        renderer.supports_msaa_4x = msaa4;
        Ok(renderer)
    }

    /// Creates a headless `Wgpu3DRenderer` configured for `wgpu::TextureFormat::Rgba8Unorm`,
    /// avoiding a direct `wgpu` dependency in downstream crates.
    pub fn new_headless_rgba8() -> Result<Self, String> {
        Self::new_headless(wgpu::TextureFormat::Rgba8Unorm)
    }

    /// Returns `true` when this renderer was initialized on a CPU software rasterizer (WARP / Lavapipe).
    #[inline]
    pub fn is_software_adapter(&self) -> bool {
        self.is_software_adapter
    }


    /// Configures hardware MSAA (`1` = disabled, `4` = 4x MSAA) for both swapchain and
    /// `render_offscreen` passes. Gracefully falls back to `1` when the adapter does not
    /// advertise 4x MSAA support on the active color/depth formats.
    ///
    /// Returns the effective active sample count (`1` or `4`).
    pub fn set_sample_count(&mut self, samples: u32) -> u32 {
        let desired = if samples >= 4 && self.supports_msaa_4x {
            4
        } else {
            1
        };
        if desired == self.sample_count {
            return self.sample_count;
        }
        self.sample_count = desired;
        self.depth_target = None;
        self.depth_texture = None;
        self.depth_resolve_bg = None;
        self.msaa_color_target = None;
        self.msaa_resolve_target = None;
        self.rebuild_main_pass_pipelines();
        self.sample_count
    }

    /// Returns the active MSAA sample count (`1` or `4`).
    #[inline]
    pub fn sample_count(&self) -> u32 {
        self.sample_count
    }

    /// Updates adapter 4x MSAA capability flag (used by window surface presenters that inspect
    /// the adapter prior to calling [`Self::from_device`]).
    pub fn set_supports_msaa_4x(&mut self, supported: bool) {
        self.supports_msaa_4x = supported;
        if !supported && self.sample_count > 1 {
            self.set_sample_count(1);
        }
    }


    pub fn device(&self) -> &Arc<wgpu::Device> {
        &self.device
    }

    /// Returns the non-owning identity and liveness key for this renderer's [`wgpu::Device`].
    pub fn device_key(&self) -> crate::gpu_ext::GpuDeviceKey {
        self.device_key.clone()
    }

    pub fn queue(&self) -> &Arc<wgpu::Queue> {
        &self.queue
    }

    pub fn color_format(&self) -> wgpu::TextureFormat {
        self.color_format
    }

    /// Number of currently cached GPU geodetic object mesh buffers.
    pub fn cached_geo_mesh_count(&self) -> usize {
        self.geo_meshes.len()
    }

    /// Number of currently cached GPU geodetic object albedo textures.
    pub fn cached_geo_texture_count(&self) -> usize {
        self.geo_textures.len()
    }

    /// Polls any completed asynchronous GPU timestamp query readbacks without stalling.
    pub fn poll_gpu_timestamps(&mut self) {
        if let Some(ref mut profiler) = self.timestamp_profiler {
            profiler.poll_ready(&self.device);
        }
    }

    /// Returns the most recently resolved hardware GPU pass timings (or `supported: false`
    /// when `wgpu::Features::TIMESTAMP_QUERY` is unavailable on the active adapter).
    pub fn last_gpu_pass_timings(&self) -> GpuPassTimings {
        self.timestamp_profiler
            .as_ref()
            .map(|p| p.last_timings)
            .unwrap_or_default()
    }

    /// Acquires an idle timestamp query slot dedicated to 2D overlay/blit timing (`queries [4..6]`).
    pub fn acquire_overlay_timestamp_slot(&mut self) -> Option<usize> {
        self.timestamp_profiler
            .as_mut()
            .and_then(|p| p.acquire_idle_slot(&self.device))
    }

    /// Returns the [`wgpu::QuerySet`] backing `slot_idx`, if timestamp queries are active.
    pub fn timestamp_query_set(&self, slot_idx: usize) -> Option<&wgpu::QuerySet> {
        self.timestamp_profiler
            .as_ref()
            .and_then(|p| p.slots.get(slot_idx).map(|s| &s.query_set))
    }

    /// Marks `slot_idx` as having recorded overlay timestamps (`[4..6]`) and emits resolve/copy
    /// commands strictly for those two indices into `encoder`.
    pub fn resolve_overlay_timestamp_slot(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        slot_idx: usize,
    ) {
        if let Some(ref mut profiler) = self.timestamp_profiler {
            if let Some(slot) = profiler.slots.get_mut(slot_idx) {
                slot.wrote_overlay = true;
            }
            profiler.resolve_overlay_only(slot_idx, encoder);
        }
    }

    /// Releases a reserved timestamp slot that was never mapped or submitted.
    pub fn release_timestamp_slot(&mut self, slot: Option<usize>) {
        if let (Some(slot_idx), Some(ref mut profiler)) =
            (slot, self.timestamp_profiler.as_mut())
        {
            profiler.release_slot(slot_idx);
        }
    }

    /// Total GPU buffer, texture atlas, and render-target memory allocated by this 3D renderer.
    pub fn gpu_memory_bytes(&self) -> u64 {
        let mut bytes = self.camera_buffer.size()
            + self.instance_buffer.size()
            + self.ocean_uniform_buffer.size()
            + self.dynamic_uniform_buffer.size()
            + self.geo_instance_buffer.size()
            + self.particle_uniform_buffer.size()
            + self.env_state.star_buffer.size()
            + self.cloud_vbuf.size()
            + self.cloud_ibuf.size()
            + self.slab.buffer.size()
            + (ATLAS_TILE_SIZE as u64)
                * (ATLAS_TILE_SIZE as u64)
                * 4
                * (self.atlas.layer_owner.len() as u64);

        for topo in self.topologies.values() {
            bytes += topo.buffer.size();
        }
        for dm in self.dynamic_meshes.values() {
            bytes += dm.vbuf.size() + dm.ibuf.size();
        }
        for gm in self.geo_meshes.values() {
            bytes += gm.vbuf.size() + gm.ibuf.size();
        }
        for gt in self.geo_textures.values() {
            bytes += (gt.width as u64) * (gt.height as u64) * 4;
        }
        for pt in self.particle_textures.values() {
            bytes += (pt.width as u64) * (pt.height as u64) * 4;
        }
        if let Some((sz, _, _)) = self.shadow_target {
            bytes += (sz as u64) * (sz as u64) * 4;
        }
        if let Some((_, _, w, h, _, _)) = self.coastal_sdf_cached {
            bytes += (w as u64) * (h as u64) * 4;
        }
        if let Some((w, h, sc, _)) = self.depth_target {
            bytes += (w as u64) * (h as u64) * 4 * (sc.max(1) as u64);
        }
        if let Some((w, h, sc, _, _)) = self.msaa_color_target {
            bytes += (w as u64) * (h as u64) * 4 * (sc.max(1) as u64);
        }
        if let Some(ref off) = self.offscreen {
            bytes += (off.width as u64) * (off.height as u64) * 4
                + (off.padded_bytes_per_row as u64) * (off.height as u64);
        }
        bytes
    }

}
