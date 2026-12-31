use super::*;

/// Compact, backend-agnostic identifier for a terrain tile in a quadtree or flat-patch pyramid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TileKeyId {
    pub level: u8,
    pub col: u32,
    pub row: u32,
    pub face: u8,
}

impl TileKeyId {
    #[inline]
    pub const fn new(level: u8, col: u32, row: u32, face: u8) -> Self {
        Self {
            level,
            col,
            row,
            face,
        }
    }

    #[inline]
    pub const fn quadtree(level: u8, col: u32, row: u32) -> Self {
        Self::new(level, col, row, 0)
    }
}

/// Tile-local RTC terrain vertex packed into two `vec4<f32>`s for GPU vertex pulling.
///
/// `pos_u = [local_x, local_y, local_z, u]` relative to the tile's `center_ecef`,
/// `norm_v = [nx, ny, nz, v]`. Using two 16-byte vectors eliminates WGSL `vec3` alignment padding.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "wgpu-backend", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct RteTileVertex {
    pub pos_u: [f32; 4],
    pub norm_v: [f32; 4],
}

impl RteTileVertex {
    #[inline]
    pub const fn new(pos: [f32; 3], normal: [f32; 3], uv: [f32; 2]) -> Self {
        Self {
            pos_u: [pos[0], pos[1], pos[2], uv[0]],
            norm_v: [normal[0], normal[1], normal[2], uv[1]],
        }
    }

    #[inline]
    pub const fn position(self) -> [f32; 3] {
        [self.pos_u[0], self.pos_u[1], self.pos_u[2]]
    }

    #[inline]
    pub const fn normal(self) -> [f32; 3] {
        [self.norm_v[0], self.norm_v[1], self.norm_v[2]]
    }

    #[inline]
    pub const fn uv(self) -> [f32; 2] {
        [self.pos_u[3], self.norm_v[3]]
    }
}

/// Persistent GPU-ready tile geometry computed once per `(TileKeyId, revision)`.
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedTileMesh {
    pub key: TileKeyId,
    pub revision: u64,
    pub center_ecef: [f64; 3],
    pub grid_res: u32,
    pub has_skirts: bool,
    pub vertices: std::sync::Arc<Vec<RteTileVertex>>,
    pub bounding_radius: f32,
}

/// Persistent GPU-ready tile imagery payload computed once per `(id, revision)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedTileTexture {
    pub id: u64,
    pub revision: u64,
    pub width: u32,
    pub height: u32,
    pub rgba8: std::sync::Arc<Vec<u8>>,
}

/// Lightweight per-frame tile draw instance referencing cached geometry and imagery.
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedTileInstance {
    pub key: TileKeyId,
    pub mesh_revision: u64,
    pub center_ecef: [f64; 3],
    pub texture_id: Option<u64>,
    pub texture_revision: u64,
    pub uv_rect: [f32; 4],
    pub tint: [f32; 4],
    pub unlit: bool,
    pub night_texture_id: Option<u64>,
    pub night_texture_revision: u64,
    pub night_uv_rect: [f32; 4],
    /// Optional parent/previous tile texture ID in `terrain_atlas` for smooth GPU crossfade.
    pub blend_texture_id: Option<u64>,
    /// Revision of [`Self::blend_texture_id`].
    pub blend_texture_revision: u64,
    /// Sub-UV rect `[u0, v0, u1, v1]` sampling [`Self::blend_texture_id`] over this tile's footprint.
    pub blend_uv_rect: [f32; 4],
    /// Crossfade progress in `[0.0, 1.0]` (`0.0` = 100% parent/blend texture, `1.0` = 100% primary texture).
    pub blend_alpha: f32,
}

impl Default for RetainedTileInstance {
    fn default() -> Self {
        Self {
            key: TileKeyId::quadtree(0, 0, 0),
            mesh_revision: 0,
            center_ecef: [0.0; 3],
            texture_id: None,
            texture_revision: 0,
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0, 1.0, 1.0, 1.0],
            unlit: false,
            night_texture_id: None,
            night_texture_revision: 0,
            night_uv_rect: [0.0, 0.0, 1.0, 1.0],
            blend_texture_id: None,
            blend_texture_revision: 0,
            blend_uv_rect: [0.0, 0.0, 1.0, 1.0],
            blend_alpha: 1.0,
        }
    }
}

/// Dynamic or non-grid RTC geometry (buildings, vector ribbons, trajectories) anchored in ECEF.
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedDynamicMesh {
    pub id: u64,
    pub revision: u64,
    pub anchor_ecef: [f64; 3],
    pub vertices: std::sync::Arc<Vec<RteTileVertex>>,
    pub indices: std::sync::Arc<Vec<u32>>,
    pub color: [f32; 4],
    pub unlit: bool,
}

/// Canonical local-space 3D mesh asset uploaded once to GPU VRAM and shared across any number of
/// [`RetainedGeoInstance`]s.
///
/// Vertex coordinates are authored in local model metres (`+X` East, `+Y` North, `+Z` Up).
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedMeshAsset {
    pub id: u64,
    pub revision: u64,
    pub vertices: std::sync::Arc<Vec<RteTileVertex>>,
    pub indices: std::sync::Arc<Vec<u32>>,
    /// Optional per-vertex RGBA colors (`len == vertices.len()`); `None` defaults to white `[1,1,1,1]`.
    pub vertex_colors: Option<std::sync::Arc<Vec<[f32; 4]>>>,
    /// Optional default base-color albedo texture bound when an instance does not specify its own.
    pub albedo_texture: Option<std::sync::Arc<RetainedTileTexture>>,
}

/// Hardware-instanced 3D object anchored in double-precision ECEF / morphed planetary space.
///
/// `model_cols` is a column-major 3x3 linear transform mapping local model coordinates (`+X`, `+Y`, `+Z`)
/// to world relative metres (combining scale, local heading/pitch/roll, local ENU basis, and 2D/2.5D
/// surface morphing).
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedGeoInstance {
    pub mesh_id: u64,
    pub anchor_ecef: [f64; 3],
    pub model_cols: [[f32; 3]; 3],
    pub base_color: [f32; 4],
    /// Linear HDR emissive RGB radiance (values > 1.0 are preserved through ACES Filmic tone mapping).
    pub emissive_rgb: [f32; 3],
    pub roughness: f32,
    pub metalness: f32,
    pub unlit: bool,
    /// Optional white-core accent mix (`0.0` default; multiplied by vertex `uv.y` in shader).
    pub accent_mix: f32,
    /// Alpha compositing mode (`Opaque`, `Mask`, or `Blend`).
    pub alpha_mode: AlphaMode3D,
    /// Alpha threshold in `[0.0, 1.0]` used when `alpha_mode == AlphaMode3D::Mask` (default `0.5`).
    pub alpha_cutoff: f32,
    /// Ambient occlusion strength in `[0.0, 1.0]` modulating `ao_texture` (default `1.0`).
    pub ao_strength: f32,
    /// Tangent-space normal perturbation scale in `[0.0, 4.0]` (default `1.0`).
    pub normal_scale: f32,
    /// Dielectric index of refraction in `[1.0, 2.5]` (default `1.5`, yielding `F0 = 0.04`).
    pub ior: f32,
    /// Dielectric specular reflectance factor in `[0.0, 1.0]` (default `1.0`).
    pub specular_factor: f32,
    /// Dielectric specular RGB tint color (default `[1.0, 1.0, 1.0]`).
    pub specular_color: [f32; 3],
    /// Optional per-instance albedo RGBA8 texture overriding [`RetainedMeshAsset::albedo_texture`].
    pub albedo_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Optional per-instance tangent-space normal map RGBA8 texture.
    pub normal_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Optional per-instance metallic-roughness RGBA8 texture (glTF 2.0: G = roughness, B = metalness).
    pub metallic_roughness_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Optional per-instance ambient occlusion RGBA8 texture (R channel).
    pub ao_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Optional per-instance emissive RGBA8 texture (RGB).
    pub emissive_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Clearcoat specular layer intensity in `[0.0, 1.0]`.
    pub clearcoat: f32,
    /// Clearcoat GGX roughness in `[0.04, 1.0]` (default `0.1`).
    pub clearcoat_roughness: f32,
    /// Normal map scale applied to the clearcoat layer in `[0.0, 4.0]` (default `1.0`).
    pub clearcoat_normal_scale: f32,
    /// Optional per-instance clearcoat intensity mask texture (R channel).
    pub clearcoat_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Anisotropic GGX roughness stretch in `[-1.0, 1.0]` (default `0.0`).
    pub anisotropy: f32,
    /// Tangent-frame rotation angle in radians for anisotropy direction (default `0.0`).
    pub anisotropy_rotation_rad: f32,
    /// Optional per-instance anisotropy direction/strength texture (RG = 2D tangent dir, B = strength).
    pub anisotropy_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Charlie sheen grazing retro-reflection color (default `[0.0, 0.0, 0.0]`).
    pub sheen_color: [f32; 3],
    /// Charlie sheen roughness in `[0.04, 1.0]` (default `0.5`).
    pub sheen_roughness: f32,
    /// Optional per-instance sheen color texture (RGB).
    pub sheen_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Optical transmission factor in `[0.0, 1.0]` for glass/optics (default `0.0`).
    pub transmission: f32,
    /// Optical volume thickness in `[0.0, 10.0]` for Beer-Lambert attenuation (default `0.0`).
    pub thickness: f32,
    /// Beer-Lambert volume absorption tint color (default `[1.0, 1.0, 1.0]`).
    pub attenuation_color: [f32; 3],
    /// Beer-Lambert attenuation distance in world units (`> 0.0`, default `1.0`).
    pub attenuation_distance: f32,
    /// Optional per-instance transmission factor texture (R channel).
    pub transmission_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Subsurface scattering blend weight in `[0.0, 1.0]` (default `0.0`).
    pub subsurface: f32,
    /// Subsurface scattering tint color (default `[1.0, 1.0, 1.0]`).
    pub subsurface_color: [f32; 3],
    /// Subsurface scattering wrap/backlit radius (default `0.5`).
    pub subsurface_radius: f32,
    /// Thin-film iridescence blend weight in `[0.0, 1.0]` (default `0.0`).
    pub iridescence: f32,
    /// Thin-film refractive index in `[1.0, 2.5]` (default `1.3`).
    pub iridescence_ior: f32,
    /// Thin-film thickness in nanometres in `[100.0, 1200.0]` (default `400.0`).
    pub iridescence_thickness_nm: f32,
    /// Parallax height displacement depth scale (default `0.0`).
    pub height_scale: f32,
    /// Optional per-instance height/bump map texture (R channel) for parallax offset mapping.
    pub height_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    /// Affine UV translation offset `[u, v]` (default `[0.0, 0.0]`).
    pub uv_offset: [f32; 2],
    /// Affine UV scale `[su, sv]` (default `[1.0, 1.0]`).
    pub uv_scale: [f32; 2],
    /// Affine UV rotation angle in radians (default `0.0`).
    pub uv_rotation_rad: f32,
    /// Renders in `PolygonMode::Line` wireframe mode when supported by the active adapter.
    pub wireframe: bool,
    /// When `true` (default), disables backface culling (`cull_mode: None`); when `false`, culls back faces.
    pub double_sided: bool,
    /// When `true` (default), casts directional shadows into the shadow map pass.
    pub cast_shadows: bool,
    /// When `true` (default), receives directional shadow darkening from the shadow map.
    pub receive_shadows: bool,
}

impl Default for RetainedGeoInstance {
    fn default() -> Self {
        Self {
            mesh_id: 0,
            anchor_ecef: [0.0; 3],
            model_cols: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            base_color: [1.0, 1.0, 1.0, 1.0],
            emissive_rgb: [0.0, 0.0, 0.0],
            roughness: 0.45,
            metalness: 0.1,
            unlit: false,
            accent_mix: 0.0,
            alpha_mode: AlphaMode3D::Opaque,
            alpha_cutoff: 0.5,
            ao_strength: 1.0,
            normal_scale: 1.0,
            ior: 1.5,
            specular_factor: 1.0,
            specular_color: [1.0, 1.0, 1.0],
            albedo_texture: None,
            normal_texture: None,
            metallic_roughness_texture: None,
            ao_texture: None,
            emissive_texture: None,
            clearcoat: 0.0,
            clearcoat_roughness: 0.1,
            clearcoat_normal_scale: 1.0,
            clearcoat_texture: None,
            anisotropy: 0.0,
            anisotropy_rotation_rad: 0.0,
            anisotropy_texture: None,
            sheen_color: [0.0, 0.0, 0.0],
            sheen_roughness: 0.5,
            sheen_texture: None,
            transmission: 0.0,
            thickness: 0.0,
            attenuation_color: [1.0, 1.0, 1.0],
            attenuation_distance: 1.0,
            transmission_texture: None,
            subsurface: 0.0,
            subsurface_color: [1.0, 1.0, 1.0],
            subsurface_radius: 0.5,
            iridescence: 0.0,
            iridescence_ior: 1.3,
            iridescence_thickness_nm: 400.0,
            height_scale: 0.0,
            height_texture: None,
            uv_offset: [0.0, 0.0],
            uv_scale: [1.0, 1.0],
            uv_rotation_rad: 0.0,
            wireframe: false,
            double_sided: true,
            cast_shadows: true,
            receive_shadows: true,
        }
    }
}

impl RetainedGeoInstance {
    pub fn with_albedo_texture(mut self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        self.albedo_texture = Some(tex);
        self
    }

    pub fn with_normal_texture(mut self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        self.normal_texture = Some(tex);
        self
    }

    pub fn with_normal_scale(mut self, scale: f32) -> Self {
        self.normal_scale = scale.clamp(0.0, 4.0);
        self
    }

    pub fn with_metallic_roughness_texture(
        mut self,
        tex: std::sync::Arc<RetainedTileTexture>,
    ) -> Self {
        self.metallic_roughness_texture = Some(tex);
        self
    }

    pub fn with_ao_texture(mut self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        self.ao_texture = Some(tex);
        self
    }

    pub fn with_ao_strength(mut self, strength: f32) -> Self {
        self.ao_strength = strength.clamp(0.0, 1.0);
        self
    }

    pub fn with_emissive_texture(mut self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        self.emissive_texture = Some(tex);
        self
    }

    pub fn with_emissive_hdr(mut self, color: [f32; 3], intensity: f32) -> Self {
        let k = intensity.clamp(0.0, 50.0);
        self.emissive_rgb = [
            color[0].max(0.0) * k,
            color[1].max(0.0) * k,
            color[2].max(0.0) * k,
        ];
        self
    }

    pub fn with_alpha_mode(mut self, mode: AlphaMode3D, cutoff: f32) -> Self {
        self.alpha_mode = mode;
        self.alpha_cutoff = cutoff.clamp(0.0, 1.0);
        self
    }

    pub fn with_ior(mut self, ior: f32) -> Self {
        self.ior = ior.clamp(1.0, 2.5);
        self
    }

    pub fn with_specular(mut self, factor: f32, color: [f32; 3]) -> Self {
        self.specular_factor = factor.clamp(0.0, 1.0);
        self.specular_color = [
            color[0].clamp(0.0, 1.0),
            color[1].clamp(0.0, 1.0),
            color[2].clamp(0.0, 1.0),
        ];
        self
    }

    pub fn with_clearcoat(mut self, clearcoat: f32) -> Self {
        self.clearcoat = clearcoat.clamp(0.0, 1.0);
        self
    }

    pub fn with_clearcoat_roughness(mut self, roughness: f32) -> Self {
        self.clearcoat_roughness = roughness.clamp(0.04, 1.0);
        self
    }

    pub fn with_clearcoat_normal_scale(mut self, scale: f32) -> Self {
        self.clearcoat_normal_scale = scale.clamp(0.0, 4.0);
        self
    }

    pub fn with_clearcoat_texture(mut self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        self.clearcoat_texture = Some(tex);
        self
    }

    pub fn with_anisotropy(mut self, anisotropy: f32, rotation_rad: f32) -> Self {
        self.anisotropy = anisotropy.clamp(-1.0, 1.0);
        self.anisotropy_rotation_rad = rotation_rad;
        self
    }

    pub fn with_anisotropy_texture(mut self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        self.anisotropy_texture = Some(tex);
        self
    }

    pub fn with_sheen(mut self, color: [f32; 3], roughness: f32) -> Self {
        self.sheen_color = [
            color[0].clamp(0.0, 1.0),
            color[1].clamp(0.0, 1.0),
            color[2].clamp(0.0, 1.0),
        ];
        self.sheen_roughness = roughness.clamp(0.04, 1.0);
        self
    }

    pub fn with_sheen_texture(mut self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        self.sheen_texture = Some(tex);
        self
    }

    pub fn with_transmission(
        mut self,
        transmission: f32,
        thickness: f32,
        attenuation_color: [f32; 3],
        attenuation_distance: f32,
    ) -> Self {
        self.transmission = transmission.clamp(0.0, 1.0);
        self.thickness = thickness.clamp(0.0, 10.0);
        self.attenuation_color = [
            attenuation_color[0].clamp(0.0, 1.0),
            attenuation_color[1].clamp(0.0, 1.0),
            attenuation_color[2].clamp(0.0, 1.0),
        ];
        self.attenuation_distance = attenuation_distance.max(1e-4);
        self
    }

    pub fn with_transmission_texture(mut self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        self.transmission_texture = Some(tex);
        self
    }

    pub fn with_subsurface(mut self, subsurface: f32, color: [f32; 3], radius: f32) -> Self {
        self.subsurface = subsurface.clamp(0.0, 1.0);
        self.subsurface_color = [
            color[0].clamp(0.0, 1.0),
            color[1].clamp(0.0, 1.0),
            color[2].clamp(0.0, 1.0),
        ];
        self.subsurface_radius = radius.max(0.0);
        self
    }

    pub fn with_iridescence(mut self, iridescence: f32, ior: f32, thickness_nm: f32) -> Self {
        self.iridescence = iridescence.clamp(0.0, 1.0);
        self.iridescence_ior = ior.clamp(1.0, 2.5);
        self.iridescence_thickness_nm = thickness_nm.clamp(100.0, 1200.0);
        self
    }

    pub fn with_height_texture(
        mut self,
        tex: std::sync::Arc<RetainedTileTexture>,
        scale: f32,
    ) -> Self {
        self.height_texture = Some(tex);
        self.height_scale = scale.max(0.0);
        self
    }

    pub fn with_height_scale(mut self, scale: f32) -> Self {
        self.height_scale = scale.max(0.0);
        self
    }

    pub fn with_uv_transform(
        mut self,
        offset: [f32; 2],
        scale: [f32; 2],
        rotation_rad: f32,
    ) -> Self {
        self.uv_offset = offset;
        self.uv_scale = scale;
        self.uv_rotation_rad = rotation_rad;
        self
    }

    pub fn with_wireframe(mut self, wireframe: bool) -> Self {
        self.wireframe = wireframe;
        self
    }

    pub fn with_double_sided(mut self, double_sided: bool) -> Self {
        self.double_sided = double_sided;
        self
    }

    pub fn with_cast_shadows(mut self, cast_shadows: bool) -> Self {
        self.cast_shadows = cast_shadows;
        self
    }

    pub fn with_receive_shadows(mut self, receive_shadows: bool) -> Self {
        self.receive_shadows = receive_shadows;
        self
    }
}
