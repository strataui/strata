use super::*;

/// 2D sprite rendering mode for a GPU-instanced [`RetainedParticleLayer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RetainedParticleSprite {
    /// Sample a custom 2D RGBA8 texture identified by `texture_id` inside
    /// [`RetainedTerrainFrame::particle_textures`].
    Textured(u64),
    /// Pure mathematical 2D motion-tapered raindrop streak (zero texture fetches).
    #[default]
    ProceduralStreak,
    /// Pure mathematical simplistic 6-fold geometric snowflake crystal (zero texture fetches).
    ProceduralSnowflake,
    /// Pure mathematical soft translucent sleet/graupel ice pellet (zero texture fetches).
    ProceduralPellet,
    /// Pure mathematical wide-area falling rain/snow virga curtain sheet for far-field depth illusion.
    ProceduralCurtain,
}

/// Billboard alignment strategy for a GPU-instanced [`RetainedParticleLayer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RetainedParticleBillboard {
    /// Aligns the 2D quad's vertical axis with the particle's 3D apparent velocity vector
    /// and horizontal axis perpendicular to both velocity and camera view ray.
    #[default]
    VelocityAligned,
    /// Camera-facing 2D sprite aligned with camera right/up vectors with per-particle 2D spin.
    CameraFacing,
}

/// GPU-instanced camera-local toroidal 2D billboard particle volume.
///
/// All `particle_count` particles are procedurally distributed, toroidally wrapped in
/// world-locked East-North-Up (ENU) space around the camera eye (optionally shifted forward
/// along the camera view cone via `forward_bias_world`), depth-tested against terrain and
/// 3D objects, and billboarded entirely on the GPU in one draw call.
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedParticleLayer {
    pub id: u64,
    pub particle_count: u32,
    pub sprite: RetainedParticleSprite,
    pub billboard: RetainedParticleBillboard,
    /// Local orthonormal unit East vector in world / ECEF coordinates at the camera eye.
    pub basis_east: [f32; 3],
    /// Local orthonormal unit North vector in world / ECEF coordinates at the camera eye.
    pub basis_north: [f32; 3],
    /// Local orthonormal unit Up vector in world / ECEF coordinates at the camera eye.
    pub basis_up: [f32; 3],
    /// Optional world-space offset shifting the toroidal wrap box forward into the camera view cone.
    pub forward_bias_world: [f32; 3],
    /// Pre-wrapped `f64 -> f32` fractional toroidal offsets in `[0.0, 1.0)` encoding
    /// `(wind_enu * time_s - camera_world_phase_enu) / volume_extent_enu`.
    pub wrapped_phase: [f32; 3],
    /// `[eye_alt_msl_m, ground_alt_msl_m, ceiling_alt_msl_m, ceiling_fade_band_m]`.
    pub altitude_bounds: [f32; 4],
    /// `[extent_xy_m, extent_z_m, box_edge_fade_frac, near_lens_fade_m]`.
    pub volume_params: [f32; 4],
    /// `[fall_speed_mps, wind_east_mps, wind_north_mps, wrapped_time_s]`.
    pub motion_params: [f32; 4],
    /// `[width_m, height_m, velocity_stretch, spin_rad_s]`.
    pub size_params: [f32; 4],
    /// `[flutter_amp_m, flutter_freq_hz, min_px_size, max_px_size]`.
    pub flutter_clamp: [f32; 4],
    /// Multiplicative RGBA tint (alpha modulates global opacity & cloud envelope).
    pub color: [f32; 4],
    /// Deterministic per-layer hash seed offset.
    pub seed: u32,
}

impl Default for RetainedParticleLayer {
    fn default() -> Self {
        Self {
            id: 0,
            particle_count: 0,
            sprite: RetainedParticleSprite::ProceduralStreak,
            billboard: RetainedParticleBillboard::VelocityAligned,
            basis_east: [1.0, 0.0, 0.0],
            basis_north: [0.0, 1.0, 0.0],
            basis_up: [0.0, 0.0, 1.0],
            forward_bias_world: [0.0, 0.0, 0.0],
            wrapped_phase: [0.0, 0.0, 0.0],
            altitude_bounds: [100.0, 0.0, 5_500.0, 900.0],
            volume_params: [48.0, 36.0, 0.22, 1.4],
            motion_params: [26.0, 3.0, 1.0, 0.0],
            size_params: [0.045, 0.95, 0.032, 0.0],
            flutter_clamp: [0.0, 0.0, 1.4, 52.0],
            color: [0.80, 0.89, 1.0, 0.72],
            seed: 1,
        }
    }
}

/// One directional wind-driven ocean wave train for smooth dual-state wind cross-fading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetainedOceanWaveTrain {
    /// Normalized `[east, north]` wave propagation direction.
    pub dir_en: [f32; 2],
    /// Wind speed in m/s governing wave height, wavelength dispersion, and whitecaps.
    pub wind_speed_mps: f32,
    /// Continuous wrapped phase clock in seconds for this wave train.
    pub phase_time_s: f32,
    /// Cross-fade blend weight in `[0.0..=1.0]`.
    pub weight: f32,
}

impl Default for RetainedOceanWaveTrain {
    fn default() -> Self {
        Self {
            dir_en: [0.866, 0.5],
            wind_speed_mps: 8.0,
            phase_time_s: 0.0,
            weight: 1.0,
        }
    }
}

/// GPU-native per-pixel ocean wave spectrum & optional coastal shoreline shoaling descriptor.
///
/// Shaded directly in the terrain water pass with zero floating CPU polygons, Schlick Fresnel
/// reflections of the physical 2.5D sky, GGX solar/lunar glitter, and optional coastal SDF surf.
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedOceanSurface {
    pub enabled: bool,
    /// RTE anchor origin in ECEF / morphed world metres (quantized near camera focus).
    pub origin_ecef: [f64; 3],
    /// Local orthonormal unit East vector at `origin_ecef`.
    pub basis_east: [f32; 3],
    /// Local orthonormal unit North vector at `origin_ecef`.
    pub basis_north: [f32; 3],
    /// Local orthonormal unit Up vector at `origin_ecef`.
    pub basis_up: [f32; 3],
    /// Primary (outgoing or steady-state) directional wave train.
    pub train_a: RetainedOceanWaveTrain,
    /// Secondary (incoming during wind direction/speed transition) wave train.
    pub train_b: RetainedOceanWaveTrain,
    /// Overall wave slope / height strength multiplier (`1.0` default).
    pub wave_strength: f32,
    /// Spatial frequency multiplier (`1.0` default).
    pub wave_scale: f32,
    /// Solar/lunar specular glitter intensity multiplier (`1.0` default).
    pub glint_intensity: f32,
    /// Surface shading blend opacity over underlying water imagery (`0.82` default).
    pub opacity: f32,
    /// Altitude visibility fade in `[0.0..=1.0]`.
    pub alt_fade: f32,
    /// Enables optional coastal shoreline refraction, breaking surf lines, and periodic swash.
    pub coastal_shoaling: bool,
    /// Distance in metres from shoreline over which shoaling & periodic surf occur (`360.0` default).
    pub shoaling_range_m: f32,
    /// World half-span in metres covered by `coastal_sdf` around `sdf_center_en_m`.
    pub sdf_half_span_m: f32,
    /// Offset `[east_m, north_m]` of the coastal SDF texture center relative to `origin_ecef`.
    pub sdf_center_en_m: [f32; 2],
    /// Optional `256x256` RGBA8 shoreline SDF texture (`R=water_mask, G=shore_dist_norm, BA=shore_dir_en`).
    pub coastal_sdf: Option<std::sync::Arc<RetainedTileTexture>>,
    /// World-fixed conformal Mercator metres `[wx_m, wy_m]` at `origin_ecef` so wave phases &
    /// procedural noise stay 100% deterministic across camera pan, zoom, and origin snapping.
    pub world_origin_merc_m: [f64; 2],
    /// Origin latitude in radians (`0.0` when unset / flat local test plane).
    pub origin_lat_rad: f32,
    /// East metric cosine scale in 2.5D tangent mode (`1.0` when unset / equatorial).
    pub east_scale: f32,
}

impl Default for RetainedOceanSurface {
    fn default() -> Self {
        Self {
            enabled: false,
            origin_ecef: [0.0; 3],
            basis_east: [1.0, 0.0, 0.0],
            basis_north: [0.0, 1.0, 0.0],
            basis_up: [0.0, 0.0, 1.0],
            train_a: RetainedOceanWaveTrain::default(),
            train_b: RetainedOceanWaveTrain {
                weight: 0.0,
                ..RetainedOceanWaveTrain::default()
            },
            wave_strength: 1.0,
            wave_scale: 1.0,
            glint_intensity: 1.0,
            opacity: 0.82,
            alt_fade: 1.0,
            coastal_shoaling: false,
            shoaling_range_m: 360.0,
            sdf_half_span_m: 1_500.0,
            sdf_center_en_m: [0.0, 0.0],
            coastal_sdf: None,
            world_origin_merc_m: [0.0, 0.0],
            origin_lat_rad: 0.0,
            east_scale: 1.0,
        }
    }
}

/// One real catalog star in J2000 ICRF celestial coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetainedStar {
    /// Unit direction vector in J2000 ICRF equatorial coordinates.
    pub icrf_dir: [f32; 3],
    /// Apparent visual magnitude (Vmag; lower = brighter).
    pub vmag: f32,
    /// Linear sRGB Planck blackbody color `(r, g, b)` + `1.0` alpha.
    pub color: [f32; 4],
}

/// 6-face RGBA8 cubemap texture uploadable to `wgpu` (`TextureViewDimension::Cube`).
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedCubemapTexture {
    pub id: u64,
    pub revision: u64,
    /// Width and height of each square cubemap face in texels.
    pub face_size: u32,
    /// 6 faces in WebGPU/Vulkan array-layer order: `[+X, -X, +Y, -Y, +Z, -Z]`.
    pub faces_rgba8: [std::sync::Arc<Vec<u8>>; 6],
}

/// Persistent GPU-uploadable planetary & space environment assets (land mask, cloud map, Moon, star catalog, space skybox).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RetainedEnvironmentAssets {
    pub revision: u64,
    /// Equirectangular land mask (land=255, ocean=0 in red/alpha channels) for deterministic land-only city lights.
    pub land_mask: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Global 3D equirectangular cloud map texture (alpha or luminance channel).
    pub cloud_map: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Equirectangular Moon surface albedo texture (NASA LRO).
    pub moon_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Real bright star catalog (e.g. Yale BSC5 in J2000 ICRF).
    pub stars: Option<std::sync::Arc<Vec<RetainedStar>>>,
    /// J2000 ICRF telescope space skybox cubemap (`[+X, -X, +Y, -Y, +Z, -Z]`).
    pub skybox_cubemap: Option<std::sync::Arc<RetainedCubemapTexture>>,
}

/// Camera and lighting uniforms needed for O(1) RTE GPU frame presentation without scene rebuilds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetainedCameraUniforms {
    /// Column-major projection matrix.
    pub proj: [[f32; 4]; 4],
    /// Column-major camera rotation matrix with camera positioned at world origin `[0, 0, 0]`.
    pub view_rot: [[f32; 4]; 4],
    /// Pre-multiplied column-major `proj * view_rot` matrix.
    pub view_proj_rte: [[f32; 4]; 4],
    /// High-precision eye position in world / ECEF coordinates.
    pub eye_ecef: [f64; 3],
    /// World-space directional sun direction (pointing from surface toward light).
    pub sun_dir: [f32; 3],
    pub sun_color: [f32; 3],
    pub ambient_color: [f32; 3],
    pub background: Background3D,
    pub near: f32,
    pub far: f32,
    /// Column-major J2000 ICRF -> ECEF rotation matrix (GMST sidereal rotation).
    pub ecef_from_icrf: [[f32; 4]; 4],
    /// Normalized ECEF direction toward the Moon.
    pub moon_dir: [f32; 3],
    /// Physical day/night terminator strength (`0.0` = flat daylight, `1.0` = full terminator, fades to 0 in 2.5D).
    pub day_night_strength: f32,
    /// Deterministic land-masked night city-lights intensity (`0.0` = off, auto-fades out in 2.5D).
    pub city_lights_intensity: f32,
    /// Seamless 3D -> 2.5D ground morph factor (`0.0` = 3D space globe, `1.0` = 2.5D local ground).
    pub local_25d_blend: f32,
    /// Render physical limb-darkened Sun disc & corona (`true` by default).
    pub sun_visible: bool,
    /// Visual Sun angular radius in radians (default ~`0.018` rad).
    pub sun_angular_radius_rad: f32,
    /// Render NASA textured Moon with real orbital lunar phase (`true` by default).
    pub moon_visible: bool,
    /// Visual Moon angular radius in radians (default ~`0.022` rad).
    pub moon_angular_radius_rad: f32,
    /// Render scientific deep-space starfield skybox (`true` by default).
    pub stars_visible: bool,
    /// Brightness multiplier for starfield & Milky Way band.
    pub stars_intensity: f32,
    /// Brightness multiplier for real telescope skybox cubemap (`1.0` default).
    pub skybox_intensity: f32,
    /// Opacity of global 3D cloud-map shell (`0.0` = off; auto-fades out in 2.5D).
    pub cloud_layer_opacity: f32,
    /// Opacity of local cropped satellite overhead cloud canopy in low-altitude / 2.5D view.
    pub local_cloud_opacity: f32,
    /// Global cloud-map longitudinal scroll offset in radians.
    pub cloud_lon_offset_rad: f32,
    /// Simulation / animation time in seconds.
    pub time_s: f32,
    /// Opt-in physical Rayleigh/Mie 2.5D sky scattering weight (`0.0` = classic flat blue 2.5D sky, `1.0` = full physical sky).
    pub realistic_25d_sky: f32,
    /// Opt-in 2.5D night-sky star & Milky Way visibility sync (`0.0` = off, `1.0` = stars appear at night above horizon).
    pub night_stars_25d: f32,
    /// Opt-in physical 2.5D directional sun & DEM relief hillshading weight (`0.0` = flat 2.5D terrain, `1.0` = lit).
    pub terrain_25d_lighting: f32,
    /// Opt-in hardware directional shadow-map pass & 9-tap PCF mountain/object shadow strength (`0.0` = disabled).
    pub terrain_25d_shadows: f32,
    /// Directional shadow map resolution in pixels (`2048` default; lazily allocated only when shadows > 0).
    pub shadow_map_size: u32,
    /// Unified weather optical storm/overcast darkness (`0.0` = clear sky, `1.0` = brooding storm overcast).
    pub weather_darkness: f32,
    /// Unified weather cloud cover fraction (`0.0..=1.0`, attenuating sun glare & night stars).
    pub weather_cloud_cover: f32,
    /// Unified weather / precipitation atmospheric visibility haze (`0.0..=1.0`).
    pub weather_haze: f32,
    /// Weather-modulated cloud RGB tint multiplier (`[1.0, 1.0, 1.0]` neutral).
    pub cloud_tint_rgb: [f32; 3],
    /// Weather-driven overhead 2.5D cloud coverage boost (`0.0..=1.0`).
    pub cloud_25d_cover_boost: f32,
    /// Flat 2D map morph factor (`0.0` = 3D/2.5D perspective scene, `1.0` = flat 2D map imagery).
    pub map_2d_morph: f32,
    /// Optional explicit directional shadow orthographic half-extent in metres (`0.0` = automatic).
    /// When `> 0.0`, overrides the camera-altitude-derived shadow radius so local CAD/robotics
    /// scenes maintain crisp shadow texel density regardless of world position.
    pub shadow_radius_override_m: f32,
}

impl Default for RetainedCameraUniforms {
    fn default() -> Self {
        let ident = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        Self {
            proj: ident,
            view_rot: ident,
            view_proj_rte: ident,
            eye_ecef: [0.0, 0.0, 5.0],
            sun_dir: [0.577_350_26, 0.577_350_26, 0.577_350_26],
            sun_color: [1.0, 0.98, 0.95],
            ambient_color: [0.22, 0.24, 0.28],
            background: Background3D::Transparent,
            near: 0.1,
            far: 100_000_000.0,
            ecef_from_icrf: ident,
            moon_dir: [-0.577_350_26, 0.577_350_26, 0.577_350_26],
            day_night_strength: 1.0,
            city_lights_intensity: 0.0,
            local_25d_blend: 0.0,
            sun_visible: false,
            sun_angular_radius_rad: 0.018,
            moon_visible: false,
            moon_angular_radius_rad: 0.022,
            stars_visible: false,
            stars_intensity: 1.0,
            skybox_intensity: 1.0,
            cloud_layer_opacity: 0.0,
            local_cloud_opacity: 0.0,
            cloud_lon_offset_rad: 0.0,
            time_s: 0.0,
            realistic_25d_sky: 0.0,
            night_stars_25d: 0.0,
            terrain_25d_lighting: 0.0,
            terrain_25d_shadows: 0.0,
            shadow_map_size: 2048,
            weather_darkness: 0.0,
            weather_cloud_cover: 0.0,
            weather_haze: 0.0,
            cloud_tint_rgb: [1.0, 1.0, 1.0],
            cloud_25d_cover_boost: 0.0,
            map_2d_morph: 0.0,
            shadow_radius_override_m: 0.0,
        }
    }
}

/// Vertex for native hardware `PrimitiveTopology::LineList` retained batches.
///
/// `pos_rel` is relative to [`RetainedLineBatch::anchor_ecef`] in metres (`f32`), while
/// `color` is straight RGBA `[r, g, b, a]` in `0.0..=1.0`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "wgpu-backend", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct RetainedLineVertex {
    pub pos_rel: [f32; 3],
    pub color: [f32; 4],
}

impl RetainedLineVertex {
    #[inline]
    pub const fn new(pos_rel: [f32; 3], color: [f32; 4]) -> Self {
        Self { pos_rel, color }
    }
}

/// First-class retained `PrimitiveTopology::LineList` batch uploaded to GPU VRAM and cached by
/// `(id, revision)` alongside [`RetainedMeshAsset`].
///
/// Every consecutive pair of vertices `(vertices[2*i], vertices[2*i + 1])` renders one hardware
/// line segment anchored at `anchor_ecef` with double-precision RTE subtraction against `eye_ecef`.
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedLineBatch {
    pub id: u64,
    pub revision: u64,
    pub anchor_ecef: [f64; 3],
    pub vertices: std::sync::Arc<Vec<RetainedLineVertex>>,
    /// When `true` (default), tests against the scene depth buffer; when `false`, draws on top
    /// (useful for gizmos, wireframes, and selection overlays).
    pub depth_test: bool,
    /// When `true`, draws during the opaque pass (writing depth if `depth_test` is enabled);
    /// when `false` (default), draws alpha-blended during the transparent pass.
    pub opaque: bool,
}

impl Default for RetainedLineBatch {
    fn default() -> Self {
        Self {
            id: 0,
            revision: 0,
            anchor_ecef: [0.0; 3],
            vertices: std::sync::Arc::default(),
            depth_test: true,
            opaque: false,
        }
    }
}

/// Snapshot of retained terrain tiles, textures, dynamic meshes, instanced geo objects,
/// GPU-instanced 2D camera-local particle volumes, GPU ocean surface, retained line batches,
/// and camera parameters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RetainedTerrainFrame {
    pub camera: RetainedCameraUniforms,
    pub geometry_revision: u64,
    /// Monotonic revision of `geo_mesh_assets` / `geo_instances`, used to prevent stale background
    /// tile worker snapshots from overwriting newer main-thread `EarthWorld` updates.
    pub geo_revision: u64,
    pub meshes: Vec<std::sync::Arc<RetainedTileMesh>>,
    pub instances: Vec<RetainedTileInstance>,
    pub textures: Vec<std::sync::Arc<RetainedTileTexture>>,
    pub dynamic_meshes: Vec<RetainedDynamicMesh>,
    pub geo_mesh_assets: std::sync::Arc<Vec<std::sync::Arc<RetainedMeshAsset>>>,
    pub geo_instances: std::sync::Arc<Vec<RetainedGeoInstance>>,
    pub line_batches: std::sync::Arc<Vec<RetainedLineBatch>>,
    pub particle_layers: std::sync::Arc<Vec<RetainedParticleLayer>>,
    pub particle_textures: std::sync::Arc<Vec<std::sync::Arc<RetainedTileTexture>>>,
    pub ocean: Option<std::sync::Arc<RetainedOceanSurface>>,
    pub environment: Option<std::sync::Arc<RetainedEnvironmentAssets>>,
}

/// Configuration for offscreen RenderToTexture / high-DPI RGBA snapshot capture of a [`RetainedScene3D`].
#[derive(Debug, Clone, PartialEq)]
pub struct OffscreenRenderOptions {
    /// Final output width in pixels (`>= 1`).
    pub width: u32,
    /// Final output height in pixels (`>= 1`).
    pub height: u32,
    /// Supersampling scale factor (`1` = native, `2` = 2×2 SSAA, `4` = 4×4 SSAA; clamped to
    /// `1..=4` and automatically bounded by the GPU adapter's `max_texture_dimension_2d`).
    pub supersample: u32,
    /// MSAA sample count (`1` or `4`; defaults to `4` and gracefully falls back to `1` when the
    /// adapter does not support 4× MSAA).
    pub msaa_samples: u32,
    /// When `true`, clears the render target to transparent `(0, 0, 0, 0)`, suppresses sky,
    /// starfield, and gradient backdrop passes, and unpremultiplies anti-aliased silhouette edges
    /// into straight RGBA8 suitable for direct PNG export or compositing.
    pub transparent_background: bool,
    /// Optional explicit background override for this snapshot (ignored when
    /// `transparent_background == true`). When `None`, preserves the scene's active background.
    pub background_override: Option<Background3D>,
    /// Optional one-shot camera override for this snapshot without mutating the live
    /// [`RetainedScene3D`].
    pub camera_override: Option<RetainedCameraUniforms>,
    /// When `true` (default), lifts per-frame upload budgets so all visible meshes and textures
    /// finish uploading on the snapshot frame.
    pub unlimited_upload_budget: bool,
}

impl Default for OffscreenRenderOptions {
    fn default() -> Self {
        Self {
            width: 1024,
            height: 1024,
            supersample: 1,
            msaa_samples: 4,
            transparent_background: false,
            background_override: None,
            camera_override: None,
            unlimited_upload_budget: true,
        }
    }
}

impl OffscreenRenderOptions {
    /// Creates offscreen capture options for the requested output dimensions in pixels.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
            ..Self::default()
        }
    }

    /// Sets the supersampling scale factor (`1..=4`, e.g. `2` for 2×2 high-DPI SSAA).
    pub fn with_supersample(mut self, factor: u32) -> Self {
        self.supersample = factor.clamp(1, 4);
        self
    }

    /// Sets the MSAA sample count (`1` or `4`).
    pub fn with_msaa_samples(mut self, samples: u32) -> Self {
        self.msaa_samples = if samples >= 4 { 4 } else { 1 };
        self
    }

    /// Enables or disables transparent background capture (`(0, 0, 0, 0)` clear + straight RGBA8).
    pub fn with_transparent_background(mut self, transparent: bool) -> Self {
        self.transparent_background = transparent;
        self
    }

    /// Overrides the backdrop fill for this snapshot (ignored if `transparent_background` is true).
    pub fn with_background(mut self, background: Background3D) -> Self {
        self.background_override = Some(background);
        self
    }

    /// Overrides the camera for this snapshot without mutating the live [`RetainedScene3D`].
    pub fn with_camera(mut self, camera: RetainedCameraUniforms) -> Self {
        self.camera_override = Some(camera);
        self
    }

    /// Controls whether per-frame mesh/texture upload budgets are lifted for this snapshot.
    pub fn with_unlimited_upload_budget(mut self, unlimited: bool) -> Self {
        self.unlimited_upload_budget = unlimited;
        self
    }
}

/// Straight-alpha RGBA8 rasterization snapshot returned by [`RetainedScene3D::render_to_rgba8`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffscreenRgbaImage {
    /// Final output width in pixels.
    pub width: u32,
    /// Final output height in pixels.
    pub height: u32,
    /// Effective supersampling factor applied during rasterization (`1..=4`).
    pub effective_supersample: u32,
    /// Effective MSAA sample count applied during rasterization (`1` or `4`).
    pub effective_msaa_samples: u32,
    /// Straight-alpha RGBA8 pixel buffer in top-to-bottom row-major order (`width * height * 4`).
    pub rgba8: Vec<u8>,
}

/// Pluggable host callback registered on a [`RetainedScene3D`] via
/// [`RetainedScene3D::set_offscreen_rasterizer_hook`] so a live GPU presenter can service
/// [`RetainedScene3D::render_to_rgba8`] directly on its warm device without duplicating pipelines.
pub type OffscreenRasterizerHook = std::sync::Arc<
    dyn Fn(&RetainedScene3D, &OffscreenRenderOptions) -> Result<OffscreenRgbaImage, String>
        + Send
        + Sync,
>;
