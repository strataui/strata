use super::*;

pub(super) struct RetainedSceneState {
    pub(super) camera: RetainedCameraUniforms,
    pub(super) terrain: Option<std::sync::Arc<RetainedTerrainFrame>>,
    pub(super) fallback_scene: Option<std::sync::Arc<Scene3D>>,
    /// Weak cached wrapper `Arc<Scene3D>` handed out by `Canvas3DBuilder::build()` under
    /// `.retained(handle)` so repeated view renders reuse the exact same `Arc` pointer (and
    /// never leak via an `Arc` cycle once unmounted).
    pub(super) cached_canvas_scene: Option<std::sync::Weak<Scene3D>>,
    /// Optional host-registered offscreen rasterizer hook (e.g. a live window's GPU presenter).
    pub(super) offscreen_hook: Option<OffscreenRasterizerHook>,
}

impl std::fmt::Debug for RetainedSceneState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetainedSceneState")
            .field("camera", &self.camera)
            .field("has_terrain", &self.terrain.is_some())
            .field("has_fallback_scene", &self.fallback_scene.is_some())
            .field("has_offscreen_hook", &self.offscreen_hook.is_some())
            .finish()
    }
}

#[derive(Debug)]
pub(super) struct RetainedScene3DInner {
    pub(super) camera_generation: std::sync::atomic::AtomicU64,
    pub(super) geometry_generation: std::sync::atomic::AtomicU64,
    pub(super) overlay_generation: std::sync::atomic::AtomicU64,
    pub(super) geo_revision: std::sync::atomic::AtomicU64,
    pub(super) state: std::sync::RwLock<RetainedSceneState>,
    #[cfg(feature = "wgpu-backend")]
    extensions: crate::gpu_ext::GpuExtensionRegistry,
}

/// Thread-safe retained 3D scene handle shared between host state (camera/worker) and `Canvas3D`.
///
/// Calling [`RetainedScene3D::update_camera`] updates camera uniforms in place and bumps only
/// `camera_generation`, allowing the GPU backend to re-render at uncapped framerates without
/// rebuilding DOM nodes, layout, display lists, or tile meshes.
#[derive(Clone)]
pub struct RetainedScene3D {
    pub(super) inner: std::sync::Arc<RetainedScene3DInner>,
}

impl std::fmt::Debug for RetainedScene3D {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (cam, geom, overlay) = self.generations();
        f.debug_struct("RetainedScene3D")
            .field("camera_generation", &cam)
            .field("geometry_generation", &geom)
            .field("overlay_generation", &overlay)
            .finish()
    }
}

impl PartialEq for RetainedScene3D {
    fn eq(&self, other: &Self) -> bool {
        if std::sync::Arc::ptr_eq(&self.inner, &other.inner) {
            return true;
        }
        let Ok(a) = self.inner.state.read() else {
            return false;
        };
        let Ok(b) = other.inner.state.read() else {
            return false;
        };
        a.camera == b.camera && a.terrain == b.terrain && a.fallback_scene == b.fallback_scene
    }
}

impl RetainedScene3D {
    pub fn new(camera: RetainedCameraUniforms) -> Self {
        Self {
            inner: std::sync::Arc::new(RetainedScene3DInner {
                camera_generation: std::sync::atomic::AtomicU64::new(1),
                geometry_generation: std::sync::atomic::AtomicU64::new(0),
                overlay_generation: std::sync::atomic::AtomicU64::new(0),
                geo_revision: std::sync::atomic::AtomicU64::new(0),
                state: std::sync::RwLock::new(RetainedSceneState {
                    camera,
                    terrain: None,
                    fallback_scene: None,
                    cached_canvas_scene: None,
                    offscreen_hook: None,
                }),
                #[cfg(feature = "wgpu-backend")]
                extensions: crate::gpu_ext::GpuExtensionRegistry::default(),
            }),
        }
    }

    /// Attaches a low-level [`crate::GpuSceneExtension`] that runs inside this scene's renderer
    /// frame (compute before passes; water / transparent draws after the opaque depth snapshot).
    #[cfg(feature = "wgpu-backend")]
    pub fn attach_gpu_extension(&self, ext: crate::gpu_ext::SharedGpuExtension) {
        self.inner.extensions.attach(ext);
        self.request_gpu_continuation();
    }

    /// Detaches every attached GPU extension.
    #[cfg(feature = "wgpu-backend")]
    pub fn clear_gpu_extensions(&self) {
        self.inner.extensions.clear();
        self.request_gpu_continuation();
    }

    /// Snapshot of the currently attached GPU extensions.
    #[cfg(feature = "wgpu-backend")]
    pub fn gpu_extensions(&self) -> Vec<crate::gpu_ext::SharedGpuExtension> {
        self.inner.extensions.snapshot()
    }

    /// `true` when at least one GPU extension is attached.
    #[cfg(feature = "wgpu-backend")]
    pub fn has_gpu_extensions(&self) -> bool {
        !self.inner.extensions.is_empty()
    }

    /// `true` while any attached extension animates every frame (the presenter must not reuse
    /// a cached offscreen 3D frame while this holds).
    #[cfg(feature = "wgpu-backend")]
    pub fn gpu_extensions_animating(&self) -> bool {
        self.inner.extensions.any_animating()
    }

    /// Monotonic revision of the latest published `geo_mesh_assets` / `geo_instances`.
    #[inline]
    pub fn geo_revision(&self) -> u64 {
        self.inner
            .geo_revision
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn update_camera(&self, camera: RetainedCameraUniforms) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    pub fn update_terrain(&self, terrain: std::sync::Arc<RetainedTerrainFrame>) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = terrain.camera;
            let rev = terrain.geo_revision;
            guard.terrain = Some(terrain);
            self.inner
                .geo_revision
                .fetch_max(rev, std::sync::atomic::Ordering::AcqRel);
        }
        self.inner
            .geometry_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Publishes a new terrain tile frame from a background LOD worker while preserving the live camera,
    /// any main-thread camera-locked particle layers or GPU ocean state when omitted, and any newer
    /// main-thread `geo_mesh_assets`/`geo_instances` (preventing 1-frame rubber-banding).
    pub fn update_terrain_preserving_camera(&self, terrain: std::sync::Arc<RetainedTerrainFrame>) {
        if let Ok(mut guard) = self.inner.state.write() {
            if let Some(ref existing) = guard.terrain {
                let keep_particles =
                    terrain.particle_layers.is_empty() && !existing.particle_layers.is_empty();
                let keep_ocean = terrain.ocean.is_none() && existing.ocean.is_some();
                let keep_lines =
                    terrain.line_batches.is_empty() && !existing.line_batches.is_empty();
                let keep_geo =
                    existing.geo_revision > 0 && terrain.geo_revision < existing.geo_revision;
                if keep_particles || keep_ocean || keep_geo || keep_lines {
                    let mut merged = (*terrain).clone();
                    if keep_particles {
                        merged.particle_layers = existing.particle_layers.clone();
                        merged.particle_textures = existing.particle_textures.clone();
                    }
                    if keep_ocean {
                        merged.ocean = existing.ocean.clone();
                    }
                    if keep_lines {
                        merged.line_batches = existing.line_batches.clone();
                    }
                    if keep_geo {
                        merged.geo_revision = existing.geo_revision;
                        merged.geo_mesh_assets = existing.geo_mesh_assets.clone();
                        merged.geo_instances = existing.geo_instances.clone();
                    }
                    let rev = merged.geo_revision;
                    guard.terrain = Some(std::sync::Arc::new(merged));
                    self.inner
                        .geo_revision
                        .fetch_max(rev, std::sync::atomic::Ordering::AcqRel);
                } else {
                    let rev = terrain.geo_revision;
                    guard.terrain = Some(terrain);
                    self.inner
                        .geo_revision
                        .fetch_max(rev, std::sync::atomic::Ordering::AcqRel);
                }
            } else {
                let rev = terrain.geo_revision;
                guard.terrain = Some(terrain);
                self.inner
                    .geo_revision
                    .fetch_max(rev, std::sync::atomic::Ordering::AcqRel);
            }
        }
        self.inner
            .geometry_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Atomically publishes a new terrain tile frame together with its matching camera uniforms
    /// while preserving main-thread camera-locked particle layers, GPU ocean state, and newer
    /// main-thread `geo_mesh_assets`/`geo_instances` when omitted or stale.
    ///
    /// Used on the single boundary frame switching between spherical/tangent 3D and the canonical
    /// 2D flat-map plane so terrain geometry and camera never mismatch even transiently.
    pub fn update_terrain_with_camera_preserving_overlays(
        &self,
        terrain: std::sync::Arc<RetainedTerrainFrame>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = terrain.camera;
            if let Some(ref existing) = guard.terrain {
                let keep_particles =
                    terrain.particle_layers.is_empty() && !existing.particle_layers.is_empty();
                let keep_ocean = terrain.ocean.is_none() && existing.ocean.is_some();
                let keep_lines =
                    terrain.line_batches.is_empty() && !existing.line_batches.is_empty();
                let keep_geo =
                    existing.geo_revision > 0 && terrain.geo_revision < existing.geo_revision;
                if keep_particles || keep_ocean || keep_geo || keep_lines {
                    let mut merged = (*terrain).clone();
                    if keep_particles {
                        merged.particle_layers = existing.particle_layers.clone();
                        merged.particle_textures = existing.particle_textures.clone();
                    }
                    if keep_ocean {
                        merged.ocean = existing.ocean.clone();
                    }
                    if keep_lines {
                        merged.line_batches = existing.line_batches.clone();
                    }
                    if keep_geo {
                        merged.geo_revision = existing.geo_revision;
                        merged.geo_mesh_assets = existing.geo_mesh_assets.clone();
                        merged.geo_instances = existing.geo_instances.clone();
                    }
                    let rev = merged.geo_revision;
                    guard.terrain = Some(std::sync::Arc::new(merged));
                    self.inner
                        .geo_revision
                        .fetch_max(rev, std::sync::atomic::Ordering::AcqRel);
                } else {
                    let rev = terrain.geo_revision;
                    guard.terrain = Some(terrain);
                    self.inner
                        .geo_revision
                        .fetch_max(rev, std::sync::atomic::Ordering::AcqRel);
                }
            } else {
                let rev = terrain.geo_revision;
                guard.terrain = Some(terrain);
                self.inner
                    .geo_revision
                    .fetch_max(rev, std::sync::atomic::Ordering::AcqRel);
            }
        }
        self.inner
            .geometry_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Marks the retained 3D scene dirty for one more frame when per-frame GPU texture/mesh upload budgets deferred remaining work.
    pub fn request_gpu_continuation(&self) {
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates camera uniforms and replaces only dynamic 3D overlays (e.g. orbital satellites)
    /// without rebuilding or re-allocating cached terrain tiles, textures, particle volumes, ocean, or environment assets.
    pub fn update_camera_and_dynamic_meshes(
        &self,
        camera: RetainedCameraUniforms,
        dynamic_meshes: Vec<RetainedDynamicMesh>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: existing.geo_revision,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes,
                    geo_mesh_assets: existing.geo_mesh_assets.clone(),
                    geo_instances: existing.geo_instances.clone(),
                    line_batches: existing.line_batches.clone(),
                    particle_layers: existing.particle_layers.clone(),
                    particle_textures: existing.particle_textures.clone(),
                    ocean: existing.ocean.clone(),
                    environment: existing.environment.clone(),
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates retained `PrimitiveTopology::LineList` batches in O(1) without touching terrain,
    /// geodetic objects, particles, ocean, or environment assets.
    pub fn update_line_batches(&self, line_batches: std::sync::Arc<Vec<RetainedLineBatch>>) {
        if let Ok(mut guard) = self.inner.state.write() {
            let camera = guard.camera;
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: existing.geo_revision,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes: existing.dynamic_meshes.clone(),
                    geo_mesh_assets: existing.geo_mesh_assets.clone(),
                    geo_instances: existing.geo_instances.clone(),
                    line_batches,
                    particle_layers: existing.particle_layers.clone(),
                    particle_textures: existing.particle_textures.clone(),
                    ocean: existing.ocean.clone(),
                    environment: existing.environment.clone(),
                }));
            } else if !line_batches.is_empty() {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    line_batches,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .geometry_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates camera uniforms and retained `PrimitiveTopology::LineList` batches atomically in O(1).
    pub fn update_camera_and_line_batches(
        &self,
        camera: RetainedCameraUniforms,
        line_batches: std::sync::Arc<Vec<RetainedLineBatch>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: existing.geo_revision,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes: existing.dynamic_meshes.clone(),
                    geo_mesh_assets: existing.geo_mesh_assets.clone(),
                    geo_instances: existing.geo_instances.clone(),
                    line_batches,
                    particle_layers: existing.particle_layers.clone(),
                    particle_textures: existing.particle_textures.clone(),
                    ocean: existing.ocean.clone(),
                    environment: existing.environment.clone(),
                }));
            } else if !line_batches.is_empty() {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    line_batches,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates hardware-instanced geodetic objects in O(1) TerrainFrame shallow-clone time without
    /// rebuilding terrain tiles, textures, particle volumes, ocean, or environment state.
    pub fn update_geo_objects(
        &self,
        geo_mesh_assets: std::sync::Arc<Vec<std::sync::Arc<RetainedMeshAsset>>>,
        geo_instances: std::sync::Arc<Vec<RetainedGeoInstance>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            let camera = guard.camera;
            let next_geo_rev = self
                .inner
                .geo_revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                .wrapping_add(1)
                .max(1);
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: next_geo_rev,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes: existing.dynamic_meshes.clone(),
                    geo_mesh_assets,
                    geo_instances,
                    line_batches: existing.line_batches.clone(),
                    particle_layers: existing.particle_layers.clone(),
                    particle_textures: existing.particle_textures.clone(),
                    ocean: existing.ocean.clone(),
                    environment: existing.environment.clone(),
                }));
            } else {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    geo_revision: next_geo_rev,
                    geo_mesh_assets,
                    geo_instances,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .geometry_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates camera uniforms, dynamic 3D overlays, and hardware-instanced geodetic objects atomically.
    pub fn update_camera_and_world_overlays(
        &self,
        camera: RetainedCameraUniforms,
        dynamic_meshes: Vec<RetainedDynamicMesh>,
        geo_mesh_assets: std::sync::Arc<Vec<std::sync::Arc<RetainedMeshAsset>>>,
        geo_instances: std::sync::Arc<Vec<RetainedGeoInstance>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
            let next_geo_rev = self
                .inner
                .geo_revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                .wrapping_add(1)
                .max(1);
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: next_geo_rev,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes,
                    geo_mesh_assets,
                    geo_instances,
                    line_batches: existing.line_batches.clone(),
                    particle_layers: existing.particle_layers.clone(),
                    particle_textures: existing.particle_textures.clone(),
                    ocean: existing.ocean.clone(),
                    environment: existing.environment.clone(),
                }));
            } else if !geo_instances.is_empty() || !dynamic_meshes.is_empty() {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    geo_revision: next_geo_rev,
                    dynamic_meshes,
                    geo_mesh_assets,
                    geo_instances,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates camera uniforms and hardware-instanced geodetic objects atomically while preserving
    /// existing terrain meshes, textures, particle volumes, ocean, and dynamic 3D overlays.
    pub fn update_camera_and_geo_objects(
        &self,
        camera: RetainedCameraUniforms,
        geo_mesh_assets: std::sync::Arc<Vec<std::sync::Arc<RetainedMeshAsset>>>,
        geo_instances: std::sync::Arc<Vec<RetainedGeoInstance>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
            let next_geo_rev = self
                .inner
                .geo_revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                .wrapping_add(1)
                .max(1);
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: next_geo_rev,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes: existing.dynamic_meshes.clone(),
                    geo_mesh_assets,
                    geo_instances,
                    line_batches: existing.line_batches.clone(),
                    particle_layers: existing.particle_layers.clone(),
                    particle_textures: existing.particle_textures.clone(),
                    ocean: existing.ocean.clone(),
                    environment: existing.environment.clone(),
                }));
            } else if !geo_instances.is_empty() {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    geo_revision: next_geo_rev,
                    geo_mesh_assets,
                    geo_instances,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates only GPU-instanced 2D camera-local particle volumes in O(1) without touching terrain,
    /// dynamic meshes, ocean, or geodetic objects.
    pub fn update_particles(
        &self,
        particle_layers: std::sync::Arc<Vec<RetainedParticleLayer>>,
        particle_textures: std::sync::Arc<Vec<std::sync::Arc<RetainedTileTexture>>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            let camera = guard.camera;
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: existing.geo_revision,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes: existing.dynamic_meshes.clone(),
                    geo_mesh_assets: existing.geo_mesh_assets.clone(),
                    geo_instances: existing.geo_instances.clone(),
                    line_batches: existing.line_batches.clone(),
                    particle_layers,
                    particle_textures,
                    ocean: existing.ocean.clone(),
                    environment: existing.environment.clone(),
                }));
            } else if !particle_layers.is_empty() {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    particle_layers,
                    particle_textures,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates camera uniforms and GPU-instanced 2D camera-local particle volumes atomically in O(1).
    pub fn update_camera_and_particles(
        &self,
        camera: RetainedCameraUniforms,
        particle_layers: std::sync::Arc<Vec<RetainedParticleLayer>>,
        particle_textures: std::sync::Arc<Vec<std::sync::Arc<RetainedTileTexture>>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: existing.geo_revision,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes: existing.dynamic_meshes.clone(),
                    geo_mesh_assets: existing.geo_mesh_assets.clone(),
                    geo_instances: existing.geo_instances.clone(),
                    line_batches: existing.line_batches.clone(),
                    particle_layers,
                    particle_textures,
                    ocean: existing.ocean.clone(),
                    environment: existing.environment.clone(),
                }));
            } else if !particle_layers.is_empty() {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    particle_layers,
                    particle_textures,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates camera uniforms and GPU ocean surface descriptor atomically in O(1).
    pub fn update_camera_and_ocean(
        &self,
        camera: RetainedCameraUniforms,
        ocean: Option<std::sync::Arc<RetainedOceanSurface>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: existing.geo_revision,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes: existing.dynamic_meshes.clone(),
                    geo_mesh_assets: existing.geo_mesh_assets.clone(),
                    geo_instances: existing.geo_instances.clone(),
                    line_batches: existing.line_batches.clone(),
                    particle_layers: existing.particle_layers.clone(),
                    particle_textures: existing.particle_textures.clone(),
                    ocean,
                    environment: existing.environment.clone(),
                }));
            } else if ocean.is_some() {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    ocean,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates camera uniforms, particle volumes, and GPU ocean surface descriptor atomically in O(1).
    pub fn update_camera_and_particles_and_ocean(
        &self,
        camera: RetainedCameraUniforms,
        particle_layers: std::sync::Arc<Vec<RetainedParticleLayer>>,
        particle_textures: std::sync::Arc<Vec<std::sync::Arc<RetainedTileTexture>>>,
        ocean: Option<std::sync::Arc<RetainedOceanSurface>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: existing.geo_revision,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes: existing.dynamic_meshes.clone(),
                    geo_mesh_assets: existing.geo_mesh_assets.clone(),
                    geo_instances: existing.geo_instances.clone(),
                    line_batches: existing.line_batches.clone(),
                    particle_layers,
                    particle_textures,
                    ocean,
                    environment: existing.environment.clone(),
                }));
            } else if !particle_layers.is_empty() || ocean.is_some() {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    particle_layers,
                    particle_textures,
                    ocean,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates camera uniforms, hardware-instanced geodetic objects, and particle volumes atomically.
    pub fn update_camera_and_geo_and_particles(
        &self,
        camera: RetainedCameraUniforms,
        geo_mesh_assets: std::sync::Arc<Vec<std::sync::Arc<RetainedMeshAsset>>>,
        geo_instances: std::sync::Arc<Vec<RetainedGeoInstance>>,
        particle_layers: std::sync::Arc<Vec<RetainedParticleLayer>>,
        particle_textures: std::sync::Arc<Vec<std::sync::Arc<RetainedTileTexture>>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
            let next_geo_rev = self
                .inner
                .geo_revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                .wrapping_add(1)
                .max(1);
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: next_geo_rev,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes: existing.dynamic_meshes.clone(),
                    geo_mesh_assets,
                    geo_instances,
                    line_batches: existing.line_batches.clone(),
                    particle_layers,
                    particle_textures,
                    ocean: existing.ocean.clone(),
                    environment: existing.environment.clone(),
                }));
            } else if !geo_instances.is_empty() || !particle_layers.is_empty() {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    geo_revision: next_geo_rev,
                    geo_mesh_assets,
                    geo_instances,
                    particle_layers,
                    particle_textures,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates camera uniforms, dynamic overlays, geodetic objects, and particle volumes atomically.
    pub fn update_camera_and_world_and_particles(
        &self,
        camera: RetainedCameraUniforms,
        dynamic_meshes: Vec<RetainedDynamicMesh>,
        geo_mesh_assets: std::sync::Arc<Vec<std::sync::Arc<RetainedMeshAsset>>>,
        geo_instances: std::sync::Arc<Vec<RetainedGeoInstance>>,
        particle_layers: std::sync::Arc<Vec<RetainedParticleLayer>>,
        particle_textures: std::sync::Arc<Vec<std::sync::Arc<RetainedTileTexture>>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
            let next_geo_rev = self
                .inner
                .geo_revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                .wrapping_add(1)
                .max(1);
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: next_geo_rev,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes,
                    geo_mesh_assets,
                    geo_instances,
                    line_batches: existing.line_batches.clone(),
                    particle_layers,
                    particle_textures,
                    ocean: existing.ocean.clone(),
                    environment: existing.environment.clone(),
                }));
            } else if !geo_instances.is_empty()
                || !dynamic_meshes.is_empty()
                || !particle_layers.is_empty()
            {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    geo_revision: next_geo_rev,
                    dynamic_meshes,
                    geo_mesh_assets,
                    geo_instances,
                    particle_layers,
                    particle_textures,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    /// Updates camera uniforms, dynamic overlays, geodetic objects, particle volumes, and GPU ocean atomically.
    pub fn update_camera_and_world_and_particles_and_ocean(
        &self,
        camera: RetainedCameraUniforms,
        dynamic_meshes: Vec<RetainedDynamicMesh>,
        geo_mesh_assets: std::sync::Arc<Vec<std::sync::Arc<RetainedMeshAsset>>>,
        geo_instances: std::sync::Arc<Vec<RetainedGeoInstance>>,
        particle_layers: std::sync::Arc<Vec<RetainedParticleLayer>>,
        particle_textures: std::sync::Arc<Vec<std::sync::Arc<RetainedTileTexture>>>,
        ocean: Option<std::sync::Arc<RetainedOceanSurface>>,
    ) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.camera = camera;
            let next_geo_rev = self
                .inner
                .geo_revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                .wrapping_add(1)
                .max(1);
            if let Some(ref existing) = guard.terrain {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: existing.geometry_revision,
                    geo_revision: next_geo_rev,
                    meshes: existing.meshes.clone(),
                    instances: existing.instances.clone(),
                    textures: existing.textures.clone(),
                    dynamic_meshes,
                    geo_mesh_assets,
                    geo_instances,
                    line_batches: existing.line_batches.clone(),
                    particle_layers,
                    particle_textures,
                    ocean,
                    environment: existing.environment.clone(),
                }));
            } else if !geo_instances.is_empty()
                || !dynamic_meshes.is_empty()
                || !particle_layers.is_empty()
                || ocean.is_some()
            {
                guard.terrain = Some(std::sync::Arc::new(RetainedTerrainFrame {
                    camera,
                    geometry_revision: 1,
                    geo_revision: next_geo_rev,
                    dynamic_meshes,
                    geo_mesh_assets,
                    geo_instances,
                    particle_layers,
                    particle_textures,
                    ocean,
                    ..Default::default()
                }));
            }
        }
        self.inner
            .camera_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }
}
