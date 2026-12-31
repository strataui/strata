//! Unified 3D Engine: High-level Three.js ergonomics paired seamlessly with low-level Vulkan/OpenGL hardware pipelines.

#![allow(unused_variables)]

use crate::overlay3d::Overlay3D;
use std::collections::BTreeMap;
use strata_style::Color;

pub use crate::texture3d::{
    SamplerDesc, TextureData, TextureDesc, TextureId, TextureStore, UvTransform,
};

/// 3D Spatial Transformation
#[derive(Debug, Clone, PartialEq)]
pub struct Transform3D {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
}

impl Default for Transform3D {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
        }
    }
}

impl Transform3D {
    pub const fn from_position(position: [f32; 3]) -> Self {
        Self {
            position,
            rotation: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
        }
    }
}

/// 3D Camera Abstractions
#[derive(Debug, Clone, PartialEq)]
pub enum Camera3D {
    Perspective {
        /// Horizontal field of view in degrees. The projection matrix derives
        /// the vertical field of view from the viewport's aspect ratio.
        fov_horizontal_deg: f32,
        near: f32,
        far: f32,
        position: [f32; 3],
        target: [f32; 3],
    },
    Orthographic {
        left: f32,
        right: f32,
        top: f32,
        bottom: f32,
        near: f32,
        far: f32,
        position: [f32; 3],
        target: [f32; 3],
    },
}

impl Default for Camera3D {
    fn default() -> Self {
        Self::Perspective {
            fov_horizontal_deg: 60.0,
            near: 0.1,
            far: 1000.0,
            position: [0.0, 2.0, 5.0],
            target: [0.0, 0.0, 0.0],
        }
    }
}

/// 3D Lighting
#[derive(Debug, Clone, PartialEq)]
pub enum Light3D {
    Ambient {
        color: Color,
        intensity: f32,
    },
    Directional {
        position: [f32; 3],
        color: Color,
        intensity: f32,
        cast_shadow: bool,
    },
    Point {
        position: [f32; 3],
        color: Color,
        intensity: f32,
        distance: f32,
    },
}

/// 3D Geometry: Supports both parametric Three.js-style primitives and low-level custom vertex buffers.
#[derive(Debug, Clone, PartialEq)]
pub enum Geometry3D {
    Box {
        width: f32,
        height: f32,
        depth: f32,
    },
    Sphere {
        radius: f32,
        width_segments: u32,
        height_segments: u32,
    },
    Plane {
        width: f32,
        height: f32,
    },
    Cylinder {
        radius_top: f32,
        radius_bottom: f32,
        height: f32,
        radial_segments: u32,
    },
    Custom {
        vertices: Vec<f32>,
        indices: Vec<u32>,
    },
    /// Custom vertex buffer with explicit texture coordinates.
    ///
    /// `vertices` is an eight-float stride: `x, y, z, nx, ny, nz, u, v`. Use this
    /// for tile quads, relief walls, and building prisms whose UVs are authored
    /// per corner rather than derived from the primitive generator.
    CustomTextured {
        vertices: Vec<f32>,
        indices: Vec<u32>,
    },
}

/// Textured surface material.
#[derive(Debug, Clone, PartialEq)]
pub struct TexturedMaterial3D {
    /// Texture sampled per fragment.
    pub texture: TextureId,
    /// Multiplied with the sampled RGBA before lighting.
    pub tint: Color,
    /// Sub-rect of the texture addressed by the mesh UVs.
    pub uv_transform: UvTransform,
    /// Whether the surface receives scene lighting. Tiles are usually unlit
    /// because the imagery already carries shading.
    pub lit: bool,
    /// How much of the sampled alpha to honour, 0..=1.
    pub opacity: f32,
}

/// One index range of a batched textured mesh, with its own material.
#[derive(Debug, Clone, PartialEq)]
pub struct TexturedDraw3D {
    pub material: TexturedMaterial3D,
    /// First index in the shared index buffer.
    pub index_start: u32,
    /// Number of indices, a multiple of three.
    pub index_count: u32,
}

impl TexturedDraw3D {
    pub fn new(material: TexturedMaterial3D, index_start: u32, index_count: u32) -> Self {
        Self {
            material,
            index_start,
            index_count,
        }
    }
}

/// A textured mesh with several texture draws sharing one vertex and index
/// buffer.
///
/// Terrain patches each need their own image, but setting up one mesh per patch
/// repeats the vertex transform for every patch. A batch transforms the shared
/// buffer once and switches textures per index range.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TexturedBatchMaterial3D {
    pub draws: Vec<TexturedDraw3D>,
}

impl TexturedBatchMaterial3D {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, draw: TexturedDraw3D) -> &mut Self {
        self.draws.push(draw);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.draws.is_empty()
    }
}

impl TexturedMaterial3D {
    pub fn new(texture: TextureId) -> Self {
        Self {
            texture,
            tint: Color::rgba(255, 255, 255, 255),
            uv_transform: UvTransform::IDENTITY,
            lit: false,
            opacity: 1.0,
        }
    }

    pub fn with_uv_transform(mut self, transform: UvTransform) -> Self {
        self.uv_transform = transform;
        self
    }

    pub fn with_tint(mut self, tint: Color) -> Self {
        self.tint = tint;
        self
    }
}

/// Low-Level Hardware Shader Source
#[derive(Debug, Clone, PartialEq)]
pub enum ShaderSource {
    SpirV(Vec<u32>),
    Glsl(String),
    Wgsl(String),
    Msl(String),
}

/// Alpha compositing mode for 3D PBR materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AlphaMode3D {
    /// Fully opaque surface (`alpha` ignored for blending unless translucent/transmissive; writes depth).
    #[default]
    Opaque,
    /// Alpha-tested cutout (`if alpha < alpha_cutoff { discard; }`; writes depth).
    Mask,
    /// Alpha-blended translucent surface (sorted back-to-front; depth write disabled).
    Blend,
}

/// 3D Material: Unifies high-level PBR workflows with low-level custom hardware shaders.
#[derive(Debug, Clone, PartialEq)]
pub enum Material3D {
    /// High-Level Physically Based Rendering (PBR) Metallic-Roughness workflow
    Standard {
        color: Color,
        roughness: f32,
        metalness: f32,
        emissive: Option<Color>,
    },
    /// High-Level Full Physically Based Material (Cook-Torrance GGX, clearcoat, anisotropy,
    /// Charlie sheen, transmission, subsurface scattering, thin-film iridescence, parallax height,
    /// HDR emission, and full PBR texture slots).
    Physical {
        color: Color,
        roughness: f32,
        metalness: f32,
        emissive_color: [f32; 3],
        emissive_intensity: f32,
        alpha_mode: AlphaMode3D,
        alpha_cutoff: f32,
        ao_strength: f32,
        normal_scale: f32,
        ior: f32,
        specular_factor: f32,
        specular_color: [f32; 3],
        clearcoat: f32,
        clearcoat_roughness: f32,
        clearcoat_normal_scale: f32,
        anisotropy: f32,
        anisotropy_rotation_rad: f32,
        sheen_color: [f32; 3],
        sheen_roughness: f32,
        transmission: f32,
        thickness: f32,
        attenuation_color: [f32; 3],
        attenuation_distance: f32,
        subsurface: f32,
        subsurface_color: [f32; 3],
        subsurface_radius: f32,
        iridescence: f32,
        iridescence_ior: f32,
        iridescence_thickness_nm: f32,
        height_scale: f32,
        uv_offset: [f32; 2],
        uv_scale: [f32; 2],
        uv_rotation_rad: f32,
        double_sided: bool,
        wireframe: bool,
        cast_shadows: bool,
        receive_shadows: bool,
        albedo_texture: Option<std::sync::Arc<RetainedTileTexture>>,
        normal_texture: Option<std::sync::Arc<RetainedTileTexture>>,
        metallic_roughness_texture: Option<std::sync::Arc<RetainedTileTexture>>,
        ao_texture: Option<std::sync::Arc<RetainedTileTexture>>,
        emissive_texture: Option<std::sync::Arc<RetainedTileTexture>>,
        clearcoat_texture: Option<std::sync::Arc<RetainedTileTexture>>,
        anisotropy_texture: Option<std::sync::Arc<RetainedTileTexture>>,
        sheen_texture: Option<std::sync::Arc<RetainedTileTexture>>,
        transmission_texture: Option<std::sync::Arc<RetainedTileTexture>>,
        height_texture: Option<std::sync::Arc<RetainedTileTexture>>,
    },
    /// High-Level Unlit flat material
    Basic { color: Color },
    /// Low-Level Custom Hardware Shader Material
    Shader {
        vertex_shader: Option<ShaderSource>,
        fragment_shader: Option<ShaderSource>,
        glsl_fragment: Option<String>,
        uniforms: BTreeMap<String, f32>,
    },
    /// Textured surface sampled from a [`TextureId`].
    Textured(TexturedMaterial3D),
    /// Several textured index ranges sharing one vertex buffer.
    TexturedBatch(TexturedBatchMaterial3D),
}

impl Material3D {
    /// Creates a [`Material3D::Physical`] descriptor with physically plausible defaults.
    pub fn physical(color: Color) -> Self {
        Self::Physical {
            color,
            roughness: 0.45,
            metalness: 0.0,
            emissive_color: [0.0, 0.0, 0.0],
            emissive_intensity: 1.0,
            alpha_mode: AlphaMode3D::Opaque,
            alpha_cutoff: 0.5,
            ao_strength: 1.0,
            normal_scale: 1.0,
            ior: 1.5,
            specular_factor: 1.0,
            specular_color: [1.0, 1.0, 1.0],
            clearcoat: 0.0,
            clearcoat_roughness: 0.1,
            clearcoat_normal_scale: 1.0,
            anisotropy: 0.0,
            anisotropy_rotation_rad: 0.0,
            sheen_color: [0.0, 0.0, 0.0],
            sheen_roughness: 0.5,
            transmission: 0.0,
            thickness: 0.0,
            attenuation_color: [1.0, 1.0, 1.0],
            attenuation_distance: 1.0,
            subsurface: 0.0,
            subsurface_color: [1.0, 1.0, 1.0],
            subsurface_radius: 0.5,
            iridescence: 0.0,
            iridescence_ior: 1.3,
            iridescence_thickness_nm: 400.0,
            height_scale: 0.0,
            uv_offset: [0.0, 0.0],
            uv_scale: [1.0, 1.0],
            uv_rotation_rad: 0.0,
            double_sided: true,
            wireframe: false,
            cast_shadows: true,
            receive_shadows: true,
            albedo_texture: None,
            normal_texture: None,
            metallic_roughness_texture: None,
            ao_texture: None,
            emissive_texture: None,
            clearcoat_texture: None,
            anisotropy_texture: None,
            sheen_texture: None,
            transmission_texture: None,
            height_texture: None,
        }
    }

    /// Converts `Standard` or `Basic` variants into `Physical` so PBR builder methods work seamlessly.
    fn into_physical_mut(self) -> Self {
        match self {
            phys @ Self::Physical { .. } => phys,
            Self::Standard {
                color,
                roughness,
                metalness,
                emissive,
            } => {
                let mut m = Self::physical(color);
                if let Self::Physical {
                    roughness: r,
                    metalness: met,
                    emissive_color,
                    ..
                } = &mut m
                {
                    *r = roughness.clamp(0.04, 1.0);
                    *met = metalness.clamp(0.0, 1.0);
                    if let Some(em) = emissive {
                        *emissive_color = [em.r(), em.g(), em.b()];
                    }
                }
                m
            }
            Self::Basic { color } => Self::physical(color),
            other => other,
        }
    }

    pub fn with_roughness(mut self, value: f32) -> Self {
        match &mut self {
            Self::Standard { roughness, .. } | Self::Physical { roughness, .. } => {
                *roughness = value.clamp(0.04, 1.0);
            }
            _ => {}
        }
        self
    }

    pub fn with_metalness(mut self, value: f32) -> Self {
        match &mut self {
            Self::Standard { metalness, .. } | Self::Physical { metalness, .. } => {
                *metalness = value.clamp(0.0, 1.0);
            }
            _ => {}
        }
        self
    }

    pub fn with_alpha_mode(self, mode: AlphaMode3D, cutoff: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            alpha_mode,
            alpha_cutoff,
            ..
        } = &mut s
        {
            *alpha_mode = mode;
            *alpha_cutoff = cutoff.clamp(0.0, 1.0);
        }
        s
    }

    pub fn with_ao_strength(self, strength: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { ao_strength, .. } = &mut s {
            *ao_strength = strength.clamp(0.0, 1.0);
        }
        s
    }

    pub fn with_normal_scale(self, scale: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { normal_scale, .. } = &mut s {
            *normal_scale = scale.clamp(0.0, 4.0);
        }
        s
    }

    pub fn with_ior(self, value: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { ior, .. } = &mut s {
            *ior = value.clamp(1.0, 2.5);
        }
        s
    }

    pub fn with_specular(self, factor: f32, color: [f32; 3]) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            specular_factor,
            specular_color,
            ..
        } = &mut s
        {
            *specular_factor = factor.clamp(0.0, 1.0);
            *specular_color = [
                color[0].clamp(0.0, 1.0),
                color[1].clamp(0.0, 1.0),
                color[2].clamp(0.0, 1.0),
            ];
        }
        s
    }

    pub fn with_emissive_hdr(self, color: [f32; 3], intensity: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            emissive_color,
            emissive_intensity,
            ..
        } = &mut s
        {
            *emissive_color = [color[0].max(0.0), color[1].max(0.0), color[2].max(0.0)];
            *emissive_intensity = intensity.clamp(0.0, 50.0);
        }
        s
    }

    pub fn with_clearcoat(self, value: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { clearcoat, .. } = &mut s {
            *clearcoat = value.clamp(0.0, 1.0);
        }
        s
    }

    pub fn with_clearcoat_roughness(self, roughness: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            clearcoat_roughness,
            ..
        } = &mut s
        {
            *clearcoat_roughness = roughness.clamp(0.04, 1.0);
        }
        s
    }

    pub fn with_clearcoat_normal_scale(self, scale: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            clearcoat_normal_scale,
            ..
        } = &mut s
        {
            *clearcoat_normal_scale = scale.clamp(0.0, 4.0);
        }
        s
    }

    pub fn with_clearcoat_texture(self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            clearcoat_texture, ..
        } = &mut s
        {
            *clearcoat_texture = Some(tex);
        }
        s
    }

    pub fn with_anisotropy(self, value: f32, rotation_rad: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            anisotropy,
            anisotropy_rotation_rad,
            ..
        } = &mut s
        {
            *anisotropy = value.clamp(-1.0, 1.0);
            *anisotropy_rotation_rad = rotation_rad;
        }
        s
    }

    pub fn with_anisotropy_texture(self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            anisotropy_texture, ..
        } = &mut s
        {
            *anisotropy_texture = Some(tex);
        }
        s
    }

    pub fn with_sheen(self, color: [f32; 3], roughness: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            sheen_color,
            sheen_roughness,
            ..
        } = &mut s
        {
            *sheen_color = [
                color[0].clamp(0.0, 1.0),
                color[1].clamp(0.0, 1.0),
                color[2].clamp(0.0, 1.0),
            ];
            *sheen_roughness = roughness.clamp(0.04, 1.0);
        }
        s
    }

    pub fn with_sheen_texture(self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { sheen_texture, .. } = &mut s {
            *sheen_texture = Some(tex);
        }
        s
    }

    pub fn with_transmission(
        self,
        value: f32,
        thickness_val: f32,
        atten_color: [f32; 3],
        atten_distance: f32,
    ) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            transmission,
            thickness,
            attenuation_color,
            attenuation_distance,
            ..
        } = &mut s
        {
            *transmission = value.clamp(0.0, 1.0);
            *thickness = thickness_val.clamp(0.0, 10.0);
            *attenuation_color = [
                atten_color[0].clamp(0.0, 1.0),
                atten_color[1].clamp(0.0, 1.0),
                atten_color[2].clamp(0.0, 1.0),
            ];
            *attenuation_distance = atten_distance.max(1e-4);
        }
        s
    }

    pub fn with_transmission_texture(self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            transmission_texture,
            ..
        } = &mut s
        {
            *transmission_texture = Some(tex);
        }
        s
    }

    pub fn with_subsurface(self, value: f32, color: [f32; 3], radius: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            subsurface,
            subsurface_color,
            subsurface_radius,
            ..
        } = &mut s
        {
            *subsurface = value.clamp(0.0, 1.0);
            *subsurface_color = [
                color[0].clamp(0.0, 1.0),
                color[1].clamp(0.0, 1.0),
                color[2].clamp(0.0, 1.0),
            ];
            *subsurface_radius = radius.max(0.0);
        }
        s
    }

    pub fn with_iridescence(self, value: f32, ior_val: f32, thickness_nm: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            iridescence,
            iridescence_ior,
            iridescence_thickness_nm,
            ..
        } = &mut s
        {
            *iridescence = value.clamp(0.0, 1.0);
            *iridescence_ior = ior_val.clamp(1.0, 2.5);
            *iridescence_thickness_nm = thickness_nm.clamp(100.0, 1200.0);
        }
        s
    }

    pub fn with_height_texture(self, tex: std::sync::Arc<RetainedTileTexture>, scale: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            height_texture,
            height_scale,
            ..
        } = &mut s
        {
            *height_texture = Some(tex);
            *height_scale = scale.max(0.0);
        }
        s
    }

    pub fn with_height_scale(self, scale: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { height_scale, .. } = &mut s {
            *height_scale = scale.max(0.0);
        }
        s
    }

    pub fn with_uv_transform(self, offset: [f32; 2], scale: [f32; 2], rotation_rad: f32) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            uv_offset,
            uv_scale,
            uv_rotation_rad,
            ..
        } = &mut s
        {
            *uv_offset = offset;
            *uv_scale = scale;
            *uv_rotation_rad = rotation_rad;
        }
        s
    }

    pub fn with_albedo_texture(self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { albedo_texture, .. } = &mut s {
            *albedo_texture = Some(tex);
        }
        s
    }

    pub fn with_normal_texture(self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { normal_texture, .. } = &mut s {
            *normal_texture = Some(tex);
        }
        s
    }

    pub fn with_metallic_roughness_texture(self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            metallic_roughness_texture,
            ..
        } = &mut s
        {
            *metallic_roughness_texture = Some(tex);
        }
        s
    }

    pub fn with_ao_texture(self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { ao_texture, .. } = &mut s {
            *ao_texture = Some(tex);
        }
        s
    }

    pub fn with_emissive_texture(self, tex: std::sync::Arc<RetainedTileTexture>) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            emissive_texture, ..
        } = &mut s
        {
            *emissive_texture = Some(tex);
        }
        s
    }

    pub fn with_double_sided(self, value: bool) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { double_sided, .. } = &mut s {
            *double_sided = value;
        }
        s
    }

    pub fn with_wireframe(self, value: bool) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { wireframe, .. } = &mut s {
            *wireframe = value;
        }
        s
    }

    pub fn with_cast_shadows(self, value: bool) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical { cast_shadows, .. } = &mut s {
            *cast_shadows = value;
        }
        s
    }

    pub fn with_receive_shadows(self, value: bool) -> Self {
        let mut s = self.into_physical_mut();
        if let Self::Physical {
            receive_shadows, ..
        } = &mut s
        {
            *receive_shadows = value;
        }
        s
    }
}

impl Default for Material3D {
    fn default() -> Self {
        Self::Standard {
            color: Color::rgba(255, 255, 255, 255),
            roughness: 0.5,
            metalness: 0.0,
            emissive: None,
        }
    }
}

/// A 3D Mesh in the Scene Graph: Seamlessly pairs high-level or low-level geometry with materials.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh3D {
    pub geometry: Geometry3D,
    pub material: Material3D,
    pub transform: Transform3D,
}

impl Mesh3D {
    pub fn new(geometry: Geometry3D, material: Material3D) -> Self {
        Self {
            geometry,
            material,
            transform: Transform3D::default(),
        }
    }

    pub fn with_transform(mut self, transform: Transform3D) -> Self {
        self.transform = transform;
        self
    }
}

/// What the rasterizer fills before any geometry is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Background3D {
    /// Leave the existing framebuffer contents untouched.
    #[default]
    Transparent,
    /// A single colour.
    Solid(Color),
    /// A vertical gradient from `top` to `bottom` over the viewport.
    VerticalGradient { top: Color, bottom: Color },
}

impl Background3D {
    /// Returns the colour at a normalized vertical position `t` (0 = top).
    pub fn color_at(self, t: f32) -> Option<Color> {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Transparent => None,
            Self::Solid(color) => Some(color),
            Self::VerticalGradient { top, bottom } => {
                let mix = |a: f32, b: f32| -> u8 {
                    ((a * (1.0 - t) + b * t) * 255.0).round().clamp(0.0, 255.0) as u8
                };
                Some(Color::rgba(
                    mix(top.r(), bottom.r()),
                    mix(top.g(), bottom.g()),
                    mix(top.b(), bottom.b()),
                    mix(top.a(), bottom.a()),
                ))
            }
        }
    }
}

/// An emissive celestial body drawn as a billboard: the sun, the moon, or a
/// sensor anomaly marker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CelestialBody3D {
    /// Scene-space position of the body centre.
    pub position: [f64; 3],
    /// Apparent radius in scene units.
    pub radius: f64,
    pub color: Color,
    /// Soft edge width in pixels; 0 draws a hard disc.
    pub glow: f32,
    /// Whether the body participates in depth testing. The sun and stars
    /// usually do not.
    pub depth_test: bool,
}

/// A translucent spherical shell drawn over the surface: clouds, a night arc,
/// or a coverage wash.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudShell3D {
    /// Scene-space centre of the shell.
    pub centre: [f64; 3],
    /// Radius of the shell in scene units.
    pub radius: f64,
    pub color: Color,
    /// Fraction of the shell that is cloud, 0..=1.
    pub coverage: f32,
    /// Shell opacity at full coverage, 0..=1.
    pub opacity: f32,
}

impl CloudShell3D {
    /// Opacity after applying the coverage ramp.
    ///
    /// The reference ramps cloud opacity from clear to full as density rises;
    /// clamping here keeps every consumer on the same curve.
    pub fn effective_opacity(&self) -> f32 {
        (self.coverage.clamp(0.0, 1.0) * self.opacity.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    }
}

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

struct RetainedSceneState {
    camera: RetainedCameraUniforms,
    terrain: Option<std::sync::Arc<RetainedTerrainFrame>>,
    fallback_scene: Option<std::sync::Arc<Scene3D>>,
    /// Weak cached wrapper `Arc<Scene3D>` handed out by `Canvas3DBuilder::build()` under
    /// `.retained(handle)` so repeated view renders reuse the exact same `Arc` pointer (and
    /// never leak via an `Arc` cycle once unmounted).
    cached_canvas_scene: Option<std::sync::Weak<Scene3D>>,
    /// Optional host-registered offscreen rasterizer hook (e.g. a live window's GPU presenter).
    offscreen_hook: Option<OffscreenRasterizerHook>,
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
struct RetainedScene3DInner {
    camera_generation: std::sync::atomic::AtomicU64,
    geometry_generation: std::sync::atomic::AtomicU64,
    overlay_generation: std::sync::atomic::AtomicU64,
    geo_revision: std::sync::atomic::AtomicU64,
    state: std::sync::RwLock<RetainedSceneState>,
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
    inner: std::sync::Arc<RetainedScene3DInner>,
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

    pub fn set_fallback_scene(&self, scene: std::sync::Arc<Scene3D>) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.fallback_scene = Some(scene);
            guard.cached_canvas_scene = None;
        }
        self.inner
            .overlay_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    #[inline]
    pub fn camera_generation(&self) -> u64 {
        self.inner
            .camera_generation
            .load(std::sync::atomic::Ordering::Acquire)
    }

    #[inline]
    pub fn geometry_generation(&self) -> u64 {
        self.inner
            .geometry_generation
            .load(std::sync::atomic::Ordering::Acquire)
    }

    #[inline]
    pub fn overlay_generation(&self) -> u64 {
        self.inner
            .overlay_generation
            .load(std::sync::atomic::Ordering::Acquire)
    }

    #[inline]
    pub fn generations(&self) -> (u64, u64, u64) {
        (
            self.camera_generation(),
            self.geometry_generation(),
            self.overlay_generation(),
        )
    }

    pub fn camera(&self) -> RetainedCameraUniforms {
        self.inner
            .state
            .read()
            .map(|g| g.camera)
            .unwrap_or_default()
    }

    pub fn snapshot_terrain(&self) -> Option<std::sync::Arc<RetainedTerrainFrame>> {
        self.inner.state.read().ok().and_then(|g| g.terrain.clone())
    }

    pub fn fallback_scene(&self) -> Option<std::sync::Arc<Scene3D>> {
        self.inner
            .state
            .read()
            .ok()
            .and_then(|g| g.fallback_scene.clone())
    }

    /// Returns a cached `Arc<Scene3D>` wrapper bound to this retained handle, reusing the exact
    /// same `Arc` pointer across consecutive `Canvas3DBuilder::build()` calls while live in the
    /// blueprint/layout tree (avoiding per-render allocations and preserving `Arc::ptr_eq`
    /// reconciliation stability without creating a strong reference cycle).
    pub fn canvas_scene_arc(&self) -> std::sync::Arc<Scene3D> {
        if let Ok(guard) = self.inner.state.read() {
            if let Some(existing) = guard.cached_canvas_scene.as_ref().and_then(|w| w.upgrade()) {
                return existing;
            }
        }
        if let Ok(mut guard) = self.inner.state.write() {
            if let Some(existing) = guard.cached_canvas_scene.as_ref().and_then(|w| w.upgrade()) {
                return existing;
            }
            let mut scene = guard
                .fallback_scene
                .as_ref()
                .map(|s| (**s).clone())
                .unwrap_or_default();
            scene.set_retained_handle(Some(self.clone()));
            let arc = std::sync::Arc::new(scene);
            guard.cached_canvas_scene = Some(std::sync::Arc::downgrade(&arc));
            return arc;
        }
        let mut scene = Scene3D::default();
        scene.set_retained_handle(Some(self.clone()));
        std::sync::Arc::new(scene)
    }

    /// Returns `true` if `self` and `other` point to the exact same retained 3D scene allocation.
    #[inline]
    pub fn ptr_eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Stable process-unique pointer identity of this retained scene handle.
    #[inline]
    pub fn identity_id(&self) -> usize {
        std::sync::Arc::as_ptr(&self.inner) as usize
    }

    /// Registers (or clears) a host-provided offscreen rasterization hook used by
    /// [`Self::render_to_rgba8`].
    ///
    /// Window presenters or custom GPU hosts can register a hook backed by their active
    /// [`crate::gpu_wgpu::Wgpu3DRenderer`] so high-DPI snapshots reuse live GPU pipelines,
    /// meshes, and texture atlases without spinning up a secondary device.
    pub fn set_offscreen_rasterizer_hook(&self, hook: Option<OffscreenRasterizerHook>) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.offscreen_hook = hook;
        }
    }

    /// Returns `true` when an explicit [`OffscreenRasterizerHook`] is registered on this scene.
    pub fn has_offscreen_rasterizer_hook(&self) -> bool {
        self.inner
            .state
            .read()
            .ok()
            .is_some_and(|g| g.offscreen_hook.is_some())
    }

    /// Captures a straight-alpha RGBA8 snapshot directly from this active [`RetainedScene3D`]
    /// with configurable supersampling (`1..=4`), MSAA (`1` or `4`), and optional transparent
    /// background, without mutating live scene state or duplicating pipeline setup.
    ///
    /// If a host [`OffscreenRasterizerHook`] was registered via
    /// [`Self::set_offscreen_rasterizer_hook`], that hook services the capture directly; otherwise,
    /// when `wgpu-backend` is enabled, a shared headless [`crate::gpu_wgpu::Wgpu3DRenderer`]
    /// renders and downsamples the scene on the GPU.
    pub fn render_to_rgba8(
        &self,
        options: &OffscreenRenderOptions,
    ) -> Result<OffscreenRgbaImage, String> {
        let hook = self
            .inner
            .state
            .read()
            .ok()
            .and_then(|g| g.offscreen_hook.clone());
        if let Some(hook) = hook {
            return hook(self, options);
        }
        #[cfg(feature = "wgpu-backend")]
        {
            crate::gpu_wgpu::Wgpu3DRenderer::render_retained_rgba8_shared(self, options)
        }
        #[cfg(not(feature = "wgpu-backend"))]
        {
            Err("RetainedScene3D::render_to_rgba8 requires the `wgpu-backend` feature or a registered OffscreenRasterizerHook".to_string())
        }
    }

    /// Renders this active [`RetainedScene3D`] into a straight-alpha RGBA8 snapshot on an existing
    /// [`crate::gpu_wgpu::Wgpu3DRenderer`], reusing its GPU device, pipelines, and uploaded mesh /
    /// texture caches without mutating the live scene or perturbing the renderer's MSAA setting.
    #[cfg(feature = "wgpu-backend")]
    pub fn render_to_rgba8_with_renderer(
        &self,
        renderer: &mut crate::gpu_wgpu::Wgpu3DRenderer,
        options: &OffscreenRenderOptions,
    ) -> Result<OffscreenRgbaImage, String> {
        renderer.render_retained_rgba8(self, options)
    }

    /// Renders this active [`RetainedScene3D`] into a GPU-resident [`crate::gpu_wgpu::OffscreenRenderTexture`]
    /// (`wgpu::Texture` + `wgpu::TextureView`) on an existing [`crate::gpu_wgpu::Wgpu3DRenderer`]
    /// without performing a CPU readback.
    #[cfg(feature = "wgpu-backend")]
    pub fn render_to_texture_with_renderer(
        &self,
        renderer: &mut crate::gpu_wgpu::Wgpu3DRenderer,
        options: &OffscreenRenderOptions,
    ) -> Result<crate::gpu_wgpu::OffscreenRenderTexture, String> {
        renderer.render_retained_to_texture(self, options)
    }

    /// Releases the shared headless [`crate::gpu_wgpu::Wgpu3DRenderer`] cached for
    /// [`Self::render_to_rgba8`] calls, immediately freeing its GPU resources.
    #[cfg(feature = "wgpu-backend")]
    pub fn release_shared_offscreen_renderer() {
        crate::gpu_wgpu::Wgpu3DRenderer::release_shared_offscreen_renderer();
    }
}

/// Top-Level 3D Scene representation embedded in a Strata Viewport.
///
/// The background, celestial, cloud, overlay, and texture store state are private so adding
/// them does not break struct literals written by existing callers. Use the
/// `with_*` builders; the accessors below read them back.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Scene3D {
    pub camera: Camera3D,
    pub lights: Vec<Light3D>,
    pub meshes: Vec<Mesh3D>,
    background: Background3D,
    celestial: Vec<CelestialBody3D>,
    cloud_shells: Vec<CloudShell3D>,
    overlay: Option<Overlay3D>,
    /// Camera up hint in world space. `None` uses the renderer's fallback.
    camera_up: Option<[f64; 3]>,
    /// Optional shared texture registry resolved automatically by software, Cairo, and GPU viewport rasterizers.
    textures: Option<std::sync::Arc<crate::texture3d::TextureStore>>,
    /// Optional retained terrain snapshot attached for zero-rebuild GPU vertex pulling.
    retained_terrain: Option<std::sync::Arc<RetainedTerrainFrame>>,
    /// Optional retained scene handle allowing out-of-band O(1) camera/worker updates.
    retained_handle: Option<RetainedScene3D>,
    /// Requested MSAA sample count for hardware wgpu rendering (`0` = inherit renderer default, `1` = off, `4` = 4x MSAA).
    msaa_samples: u32,
}

impl Scene3D {
    pub fn new() -> Self {
        Self::default()
    }

    /// Requests a specific MSAA sample count (`1` or `4`) when rendered via `Wgpu3DRenderer`.
    /// Passing `0` inherits the renderer's configured sample count.
    pub fn with_msaa_samples(mut self, samples: u32) -> Self {
        self.msaa_samples = match samples {
            0 => 0,
            1..=3 => 1,
            _ => 4,
        };
        self
    }

    pub fn set_msaa_samples(&mut self, samples: u32) {
        self.msaa_samples = match samples {
            0 => 0,
            1..=3 => 1,
            _ => 4,
        };
    }

    /// Returns the requested MSAA sample count (`0` = inherit renderer setting, `1` or `4`).
    #[inline]
    pub fn msaa_samples(&self) -> u32 {
        self.msaa_samples
    }

    pub fn with_retained_terrain(mut self, terrain: std::sync::Arc<RetainedTerrainFrame>) -> Self {
        self.retained_terrain = Some(terrain);
        self
    }

    pub fn set_retained_terrain(&mut self, terrain: Option<std::sync::Arc<RetainedTerrainFrame>>) {
        self.retained_terrain = terrain;
    }

    pub fn retained_terrain(&self) -> Option<&std::sync::Arc<RetainedTerrainFrame>> {
        self.retained_terrain.as_ref()
    }

    pub fn with_retained_handle(mut self, handle: RetainedScene3D) -> Self {
        self.retained_handle = Some(handle);
        self
    }

    pub fn set_retained_handle(&mut self, handle: Option<RetainedScene3D>) {
        self.retained_handle = handle;
    }

    pub fn retained_handle(&self) -> Option<&RetainedScene3D> {
        self.retained_handle.as_ref()
    }

    /// Computes a deterministic 64-bit fingerprint capturing scene generation, camera state,
    /// terrain/mesh geometry revisions, background, lighting, and atmosphere settings so GPU
    /// presenters can reuse a cached offscreen 3D color attachment whenever only the 2D UI changes.
    pub fn cache_fingerprint(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mix_u64 = |acc: &mut u64, v: u64| {
            *acc ^= v;
            *acc = acc.wrapping_mul(0x100_0000_01b3);
        };
        let mix_f32 = |acc: &mut u64, v: f32| mix_u64(acc, v.to_bits() as u64);
        let mix_f64 = |acc: &mut u64, v: f64| mix_u64(acc, v.to_bits());
        let mix_color = |acc: &mut u64, c: Color| {
            mix_u64(acc, u32::from_le_bytes([c.r, c.g, c.b, c.a]) as u64);
        };
        mix_u64(&mut h, self.msaa_samples as u64);

        if let Some(ref handle) = self.retained_handle {
            mix_u64(&mut h, 0x5245_5441_494e_4544);
            mix_u64(&mut h, handle.identity_id() as u64);
            let (cam_gen, geom_gen, ov_gen) = handle.generations();
            mix_u64(&mut h, cam_gen);
            mix_u64(&mut h, geom_gen);
            mix_u64(&mut h, ov_gen);
            let cam = handle.camera();
            for row in cam.view_proj_rte {
                for v in row {
                    mix_f32(&mut h, v);
                }
            }
            for v in cam.eye_ecef {
                mix_f64(&mut h, v);
            }
            for v in cam.sun_dir {
                mix_f32(&mut h, v);
            }
            mix_f32(&mut h, cam.near);
            mix_f32(&mut h, cam.far);
            mix_f32(&mut h, cam.day_night_strength);
            mix_f32(&mut h, cam.city_lights_intensity);
            mix_f32(&mut h, cam.local_25d_blend);
            mix_f32(&mut h, cam.cloud_layer_opacity);
            mix_f32(&mut h, cam.local_cloud_opacity);
            mix_f32(&mut h, cam.time_s);
            mix_f32(&mut h, cam.realistic_25d_sky);
            mix_f32(&mut h, cam.shadow_radius_override_m);
            mix_u64(&mut h, cam.stars_visible as u64);
            mix_u64(&mut h, cam.sun_visible as u64);
            mix_u64(&mut h, cam.moon_visible as u64);
            if let Some(ref ov) = self.overlay {
                mix_u64(&mut h, ov.primitives.len() as u64);
            }
            return h;
        }

        mix_u64(&mut h, 0x4445_434c_4152_4154);
        match self.camera {
            Camera3D::Perspective {
                fov_horizontal_deg,
                near,
                far,
                position,
                target,
            } => {
                mix_u64(&mut h, 1);
                mix_f32(&mut h, fov_horizontal_deg);
                mix_f32(&mut h, near);
                mix_f32(&mut h, far);
                for v in position {
                    mix_f32(&mut h, v);
                }
                for v in target {
                    mix_f32(&mut h, v);
                }
            }
            Camera3D::Orthographic {
                left,
                right,
                top,
                bottom,
                near,
                far,
                position,
                target,
            } => {
                mix_u64(&mut h, 2);
                for v in [left, right, top, bottom, near, far] {
                    mix_f32(&mut h, v);
                }
                for v in position {
                    mix_f32(&mut h, v);
                }
                for v in target {
                    mix_f32(&mut h, v);
                }
            }
        }
        if let Some(up) = self.camera_up {
            for v in up {
                mix_f64(&mut h, v);
            }
        }
        match self.background {
            Background3D::Transparent => mix_u64(&mut h, 1),
            Background3D::Solid(c) => {
                mix_u64(&mut h, 2);
                mix_color(&mut h, c);
            }
            Background3D::VerticalGradient { top, bottom } => {
                mix_u64(&mut h, 3);
                mix_color(&mut h, top);
                mix_color(&mut h, bottom);
            }
        }
        if let Some(ref terrain) = self.retained_terrain {
            mix_u64(&mut h, std::sync::Arc::as_ptr(terrain) as usize as u64);
            mix_u64(&mut h, terrain.geometry_revision);
            mix_u64(&mut h, terrain.geo_revision);
            mix_u64(&mut h, terrain.instances.len() as u64);
            mix_u64(&mut h, terrain.line_batches.len() as u64);
            mix_f32(&mut h, terrain.camera.time_s);
            mix_f32(&mut h, terrain.camera.shadow_radius_override_m);
        }
        if let Some(ref tex) = self.textures {
            mix_u64(&mut h, std::sync::Arc::as_ptr(tex) as usize as u64);
        }
        mix_u64(&mut h, self.lights.len() as u64);
        for l in &self.lights {
            match *l {
                Light3D::Ambient { color, intensity } => {
                    mix_u64(&mut h, 1);
                    mix_color(&mut h, color);
                    mix_f32(&mut h, intensity);
                }
                Light3D::Directional {
                    position,
                    color,
                    intensity,
                    cast_shadow,
                } => {
                    mix_u64(&mut h, 2);
                    for v in position {
                        mix_f32(&mut h, v);
                    }
                    mix_color(&mut h, color);
                    mix_f32(&mut h, intensity);
                    mix_u64(&mut h, cast_shadow as u64);
                }
                Light3D::Point {
                    position,
                    color,
                    intensity,
                    distance,
                } => {
                    mix_u64(&mut h, 3);
                    for v in position {
                        mix_f32(&mut h, v);
                    }
                    mix_color(&mut h, color);
                    mix_f32(&mut h, intensity);
                    mix_f32(&mut h, distance);
                }
            }
        }
        mix_u64(&mut h, self.meshes.len() as u64);
        for m in &self.meshes {
            for v in m.transform.position {
                mix_f32(&mut h, v);
            }
            for v in m.transform.rotation {
                mix_f32(&mut h, v);
            }
            for v in m.transform.scale {
                mix_f32(&mut h, v);
            }
            match &m.geometry {
                Geometry3D::Box {
                    width,
                    height,
                    depth,
                } => {
                    mix_u64(&mut h, 1);
                    mix_f32(&mut h, *width);
                    mix_f32(&mut h, *height);
                    mix_f32(&mut h, *depth);
                }
                Geometry3D::Sphere {
                    radius,
                    width_segments,
                    height_segments,
                } => {
                    mix_u64(&mut h, 2);
                    mix_f32(&mut h, *radius);
                    mix_u64(&mut h, *width_segments as u64);
                    mix_u64(&mut h, *height_segments as u64);
                }
                Geometry3D::Plane { width, height } => {
                    mix_u64(&mut h, 3);
                    mix_f32(&mut h, *width);
                    mix_f32(&mut h, *height);
                }
                Geometry3D::Cylinder {
                    radius_top,
                    radius_bottom,
                    height,
                    radial_segments,
                } => {
                    mix_u64(&mut h, 4);
                    mix_f32(&mut h, *radius_top);
                    mix_f32(&mut h, *radius_bottom);
                    mix_f32(&mut h, *height);
                    mix_u64(&mut h, *radial_segments as u64);
                }
                Geometry3D::Custom { vertices, indices }
                | Geometry3D::CustomTextured { vertices, indices } => {
                    mix_u64(&mut h, 5);
                    mix_u64(&mut h, vertices.len() as u64);
                    mix_u64(&mut h, indices.len() as u64);
                    for &v in vertices.iter().take(6) {
                        mix_f32(&mut h, v);
                    }
                    if let Some(&v) = vertices.last() {
                        mix_f32(&mut h, v);
                    }
                }
            }
            match &m.material {
                Material3D::Standard {
                    color,
                    roughness,
                    metalness,
                    emissive,
                } => {
                    mix_u64(&mut h, 101);
                    mix_color(&mut h, *color);
                    mix_f32(&mut h, *roughness);
                    mix_f32(&mut h, *metalness);
                    if let Some(em) = emissive {
                        mix_u64(&mut h, 1);
                        mix_color(&mut h, *em);
                    } else {
                        mix_u64(&mut h, 0);
                    }
                }
                Material3D::Physical {
                    color,
                    roughness,
                    metalness,
                    emissive_color,
                    emissive_intensity,
                    alpha_mode,
                    alpha_cutoff,
                    ao_strength,
                    normal_scale,
                    ior,
                    specular_factor,
                    specular_color,
                    clearcoat,
                    clearcoat_roughness,
                    clearcoat_normal_scale,
                    anisotropy,
                    anisotropy_rotation_rad,
                    sheen_color,
                    sheen_roughness,
                    transmission,
                    thickness,
                    attenuation_color,
                    attenuation_distance,
                    subsurface,
                    subsurface_color,
                    subsurface_radius,
                    iridescence,
                    iridescence_ior,
                    iridescence_thickness_nm,
                    height_scale,
                    uv_offset,
                    uv_scale,
                    uv_rotation_rad,
                    double_sided,
                    wireframe,
                    cast_shadows,
                    receive_shadows,
                    albedo_texture,
                    normal_texture,
                    metallic_roughness_texture,
                    ao_texture,
                    emissive_texture,
                    clearcoat_texture,
                    anisotropy_texture,
                    sheen_texture,
                    transmission_texture,
                    height_texture,
                } => {
                    mix_u64(&mut h, 102);
                    mix_color(&mut h, *color);
                    mix_f32(&mut h, *roughness);
                    mix_f32(&mut h, *metalness);
                    for &c in emissive_color {
                        mix_f32(&mut h, c);
                    }
                    mix_f32(&mut h, *emissive_intensity);
                    mix_u64(&mut h, *alpha_mode as u64);
                    mix_f32(&mut h, *alpha_cutoff);
                    mix_f32(&mut h, *ao_strength);
                    mix_f32(&mut h, *normal_scale);
                    mix_f32(&mut h, *ior);
                    mix_f32(&mut h, *specular_factor);
                    for &c in specular_color {
                        mix_f32(&mut h, c);
                    }
                    mix_f32(&mut h, *clearcoat);
                    mix_f32(&mut h, *clearcoat_roughness);
                    mix_f32(&mut h, *clearcoat_normal_scale);
                    mix_f32(&mut h, *anisotropy);
                    mix_f32(&mut h, *anisotropy_rotation_rad);
                    for &c in sheen_color {
                        mix_f32(&mut h, c);
                    }
                    mix_f32(&mut h, *sheen_roughness);
                    mix_f32(&mut h, *transmission);
                    mix_f32(&mut h, *thickness);
                    for &c in attenuation_color {
                        mix_f32(&mut h, c);
                    }
                    mix_f32(&mut h, *attenuation_distance);
                    mix_f32(&mut h, *subsurface);
                    for &c in subsurface_color {
                        mix_f32(&mut h, c);
                    }
                    mix_f32(&mut h, *subsurface_radius);
                    mix_f32(&mut h, *iridescence);
                    mix_f32(&mut h, *iridescence_ior);
                    mix_f32(&mut h, *iridescence_thickness_nm);
                    mix_f32(&mut h, *height_scale);
                    mix_f32(&mut h, uv_offset[0]);
                    mix_f32(&mut h, uv_offset[1]);
                    mix_f32(&mut h, uv_scale[0]);
                    mix_f32(&mut h, uv_scale[1]);
                    mix_f32(&mut h, *uv_rotation_rad);
                    mix_u64(
                        &mut h,
                        u64::from(*double_sided)
                            | (u64::from(*wireframe) << 1)
                            | (u64::from(*cast_shadows) << 2)
                            | (u64::from(*receive_shadows) << 3),
                    );
                    for tex in [
                        albedo_texture,
                        normal_texture,
                        metallic_roughness_texture,
                        ao_texture,
                        emissive_texture,
                        clearcoat_texture,
                        anisotropy_texture,
                        sheen_texture,
                        transmission_texture,
                        height_texture,
                    ] {
                        if let Some(t) = tex {
                            mix_u64(&mut h, t.id);
                            mix_u64(&mut h, t.revision);
                        } else {
                            mix_u64(&mut h, 0);
                        }
                    }
                }
                Material3D::Basic { color } => {
                    mix_u64(&mut h, 103);
                    mix_color(&mut h, *color);
                }
                Material3D::Textured(tm) => {
                    mix_u64(&mut h, 104);
                    mix_u64(&mut h, tm.texture.0 as u64);
                    mix_color(&mut h, tm.tint);
                    mix_f32(&mut h, tm.uv_transform.scale[0]);
                    mix_f32(&mut h, tm.uv_transform.scale[1]);
                    mix_f32(&mut h, tm.uv_transform.offset[0]);
                    mix_f32(&mut h, tm.uv_transform.offset[1]);
                    mix_u64(&mut h, u64::from(tm.lit));
                    mix_f32(&mut h, tm.opacity);
                }
                Material3D::TexturedBatch(tb) => {
                    mix_u64(&mut h, 105);
                    mix_u64(&mut h, tb.draws.len() as u64);
                    for d in &tb.draws {
                        mix_u64(&mut h, d.index_start as u64);
                        mix_u64(&mut h, d.index_count as u64);
                        mix_u64(&mut h, d.material.texture.0 as u64);
                        mix_color(&mut h, d.material.tint);
                        mix_f32(&mut h, d.material.uv_transform.scale[0]);
                        mix_f32(&mut h, d.material.uv_transform.scale[1]);
                        mix_f32(&mut h, d.material.uv_transform.offset[0]);
                        mix_f32(&mut h, d.material.uv_transform.offset[1]);
                        mix_u64(&mut h, u64::from(d.material.lit));
                        mix_f32(&mut h, d.material.opacity);
                    }
                }
                Material3D::Shader {
                    vertex_shader,
                    fragment_shader,
                    glsl_fragment,
                    uniforms,
                } => {
                    mix_u64(&mut h, 106);
                    for src in [vertex_shader.as_ref(), fragment_shader.as_ref()]
                        .into_iter()
                        .flatten()
                    {
                        match src {
                            ShaderSource::Wgsl(s)
                            | ShaderSource::Glsl(s)
                            | ShaderSource::Msl(s) => {
                                mix_u64(&mut h, s.len() as u64);
                                for b in s.as_bytes() {
                                    mix_u64(&mut h, *b as u64);
                                }
                            }
                            ShaderSource::SpirV(words) => {
                                mix_u64(&mut h, words.len() as u64);
                                for &w in words {
                                    mix_u64(&mut h, w as u64);
                                }
                            }
                        }
                    }
                    if let Some(g) = glsl_fragment {
                        mix_u64(&mut h, g.len() as u64);
                        for b in g.as_bytes() {
                            mix_u64(&mut h, *b as u64);
                        }
                    }
                    mix_u64(&mut h, uniforms.len() as u64);
                    for (k, &v) in uniforms {
                        for b in k.as_bytes() {
                            mix_u64(&mut h, *b as u64);
                        }
                        mix_f32(&mut h, v);
                    }
                }
            }
        }
        if let Some(ref store) = self.textures {
            mix_u64(&mut h, 1);
            mix_u64(&mut h, store.generation());
            mix_u64(&mut h, store.len() as u64);
        } else {
            mix_u64(&mut h, 0);
        }
        mix_u64(&mut h, self.celestial.len() as u64);
        mix_u64(&mut h, self.cloud_shells.len() as u64);
        if let Some(ref ov) = self.overlay {
            mix_u64(&mut h, 1);
            mix_u64(&mut h, ov.primitives.len() as u64);
            for p in &ov.primitives {
                match p {
                    crate::overlay3d::OverlayPrimitive::Polyline {
                        points,
                        color,
                        width,
                    } => {
                        mix_u64(&mut h, 1);
                        mix_u64(&mut h, points.len() as u64);
                        mix_color(&mut h, *color);
                        mix_f32(&mut h, *width);
                        for pt in points.iter().take(4) {
                            mix_f64(&mut h, pt.x);
                            mix_f64(&mut h, pt.y);
                            mix_f64(&mut h, pt.z);
                        }
                    }
                    crate::overlay3d::OverlayPrimitive::Circle {
                        centre,
                        radius,
                        color,
                        width,
                    } => {
                        mix_u64(&mut h, 2);
                        mix_f64(&mut h, centre.x);
                        mix_f64(&mut h, centre.y);
                        mix_f64(&mut h, centre.z);
                        mix_f64(&mut h, *radius);
                        mix_color(&mut h, *color);
                        mix_f32(&mut h, *width);
                    }
                    crate::overlay3d::OverlayPrimitive::Marker {
                        anchor,
                        color,
                        size,
                        ..
                    } => {
                        mix_u64(&mut h, 3);
                        mix_f64(&mut h, anchor.x);
                        mix_f64(&mut h, anchor.y);
                        mix_f64(&mut h, anchor.z);
                        mix_color(&mut h, *color);
                        mix_f32(&mut h, *size);
                    }
                    crate::overlay3d::OverlayPrimitive::Label {
                        anchor,
                        text,
                        style,
                        leader,
                        ..
                    } => {
                        mix_u64(&mut h, 4);
                        mix_f64(&mut h, anchor.x);
                        mix_f64(&mut h, anchor.y);
                        mix_f64(&mut h, anchor.z);
                        mix_color(&mut h, style.color);
                        mix_u64(&mut h, style.scale as u64);
                        mix_u64(&mut h, u64::from(*leader));
                        for b in text.as_bytes() {
                            mix_u64(&mut h, *b as u64);
                        }
                    }
                    crate::overlay3d::OverlayPrimitive::Line { a, b, color, width } => {
                        mix_u64(&mut h, 5);
                        for v in [a[0], a[1], b[0], b[1], *width] {
                            mix_f32(&mut h, v);
                        }
                        mix_color(&mut h, *color);
                    }
                }
            }
        } else {
            mix_u64(&mut h, 0);
        }
        h
    }

    pub fn add_mesh(&mut self, mesh: Mesh3D) {
        self.meshes.push(mesh);
    }

    pub fn add_light(&mut self, light: Light3D) {
        self.lights.push(light);
    }

    /// Replaces the background fill used before geometry is drawn.
    pub fn with_background(mut self, background: Background3D) -> Self {
        self.background = background;
        self
    }

    /// Adds an emissive celestial body.
    pub fn with_celestial(mut self, body: CelestialBody3D) -> Self {
        self.celestial.push(body);
        self
    }

    /// Adds a translucent cloud shell.
    pub fn with_cloud_shell(mut self, shell: CloudShell3D) -> Self {
        self.cloud_shells.push(shell);
        self
    }

    /// Attaches the overlay pass drawn after geometry.
    pub fn with_overlay(mut self, overlay: Overlay3D) -> Self {
        self.overlay = Some(overlay);
        self
    }

    pub fn overlay(&self) -> Option<&Overlay3D> {
        self.overlay.as_ref()
    }

    /// Returns a mutable reference to the scene's 3D overlay pass, initializing an empty
    /// [`Overlay3D`] if none is attached yet.
    pub fn overlay_mut(&mut self) -> &mut Overlay3D {
        self.overlay.get_or_insert_with(Overlay3D::new)
    }

    /// Attaches a shared [`crate::texture3d::TextureStore`] carried with the scene through
    /// `DrawCommand::DrawViewport3D` into live window and offscreen rasterizers.
    pub fn with_textures(
        mut self,
        textures: std::sync::Arc<crate::texture3d::TextureStore>,
    ) -> Self {
        self.textures = Some(textures);
        self
    }

    /// Sets or clears the shared [`crate::texture3d::TextureStore`] attached to this scene.
    pub fn set_textures(
        &mut self,
        textures: Option<std::sync::Arc<crate::texture3d::TextureStore>>,
    ) {
        self.textures = textures;
    }

    /// Borrows the shared [`crate::texture3d::TextureStore`] handle attached to this scene, if any.
    pub fn textures(&self) -> Option<&std::sync::Arc<crate::texture3d::TextureStore>> {
        self.textures.as_ref()
    }

    /// Borrows the underlying [`crate::texture3d::TextureStore`] attached to this scene, if any.
    pub fn textures_deref(&self) -> Option<&crate::texture3d::TextureStore> {
        self.textures.as_deref()
    }

    /// Sets the camera's up direction. A downward-looking camera has no unique
    /// screen up from the world Y axis, so scenes that care about roll should
    /// declare it, for example the local east-north-up frame at a ground focus.
    pub fn with_camera_up(mut self, up: [f64; 3]) -> Self {
        self.camera_up = Some(up);
        self
    }

    /// Mutably sets or clears the camera's world up hint.
    pub fn set_camera_up(&mut self, up: Option<[f64; 3]>) {
        self.camera_up = up;
    }

    pub fn camera_up(&self) -> Option<[f64; 3]> {
        self.camera_up
    }

    pub fn background(&self) -> Background3D {
        self.background
    }

    pub fn celestial(&self) -> &[CelestialBody3D] {
        &self.celestial
    }

    pub fn cloud_shells(&self) -> &[CloudShell3D] {
        &self.cloud_shells
    }
}

/// Callback that rasterizes a text run into the framebuffer.
///
/// The 3D overlay pass needs text, but `strata_render` must not depend on the
/// platform text backend. Consumers install a rasterizer, exactly like the
/// layout crate installs a text measurer.
pub type TextRasterizer = crate::overlay3d::TextRasterizer;

thread_local! {
    static TEXT_RASTERIZER: std::cell::Cell<Option<TextRasterizer>> = const { std::cell::Cell::new(None) };
}

/// Installs the overlay text rasterizer for this thread.
pub fn register_overlay_text_rasterizer(rasterizer: TextRasterizer) {
    TEXT_RASTERIZER.with(|slot| slot.set(Some(rasterizer)));
}

/// Returns the installed overlay text rasterizer, if any.
pub fn overlay_text_rasterizer() -> Option<TextRasterizer> {
    TEXT_RASTERIZER.with(|slot| slot.get())
}

// ---------------------------------------------------------------------------
// Declarative & Programmatic 3D RSX Viewport Components
// ---------------------------------------------------------------------------

use strata_dom::{Attribute, NodeBlueprint, Tag, View};
use strata_macro::component;

/// Conversion trait allowing RSX `<Canvas3D scene={...}>` and `<SceneViewport scene={...}>`
/// props to accept owned [`Scene3D`], `Option<Scene3D>`, or zero-copy `Arc<Scene3D>` handles.
pub trait IntoScene3DProp {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>>;
}

impl IntoScene3DProp for Scene3D {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        Some(std::sync::Arc::new(self))
    }
}

impl IntoScene3DProp for Option<Scene3D> {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        self.map(std::sync::Arc::new)
    }
}

impl IntoScene3DProp for std::sync::Arc<Scene3D> {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        Some(self)
    }
}

impl IntoScene3DProp for &std::sync::Arc<Scene3D> {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        Some(std::sync::Arc::clone(self))
    }
}

impl IntoScene3DProp for Option<std::sync::Arc<Scene3D>> {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        self
    }
}

impl IntoScene3DProp for Option<&std::sync::Arc<Scene3D>> {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        self.map(std::sync::Arc::clone)
    }
}

#[allow(non_snake_case)]
pub fn Canvas3D(class: Option<&'static str>, children: Option<Vec<NodeBlueprint>>) -> View {
    let mut builder = Canvas3D::builder();
    if let Some(c) = class {
        builder = builder.class(c);
    }
    if let Some(ch) = children {
        builder = builder.children(ch);
    }
    builder.build()
}

#[allow(non_snake_case)]
pub struct Canvas3D {}

impl Canvas3D {
    pub fn builder() -> Canvas3DBuilder {
        Canvas3DBuilder::default()
    }
}

/// Conversion trait allowing `on_camera_change` on 3D viewports (`Canvas3D`, `SceneViewport`)
/// to accept closures, `Rc<dyn Fn(&OrbitControls)>`, or `Option<Rc<dyn Fn(&OrbitControls)>>`.
pub trait IntoCameraChangeProp {
    fn into_camera_change_prop(
        self,
    ) -> Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>>;
}

impl IntoCameraChangeProp for Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>> {
    fn into_camera_change_prop(
        self,
    ) -> Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>> {
        self
    }
}

impl IntoCameraChangeProp for std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)> {
    fn into_camera_change_prop(
        self,
    ) -> Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>> {
        Some(self)
    }
}

impl<F: Fn(&crate::orbit_controls::OrbitControls) + 'static> IntoCameraChangeProp for F {
    fn into_camera_change_prop(
        self,
    ) -> Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>> {
        Some(std::rc::Rc::new(self))
    }
}

/// Attaches built-in `OrbitControls` pointer drag (orbit/pan) and wheel (zoom) listeners
/// to a 3D canvas attribute list, invoking `cb` whenever the camera state changes.
///
/// When called inside an active Strata component render scope (such as [`Canvas3DBuilder::build`]
/// or `<SceneViewport>`), the controller is persisted via [`strata_dom::use_ref`] so sibling
/// reactive DOM rebuilds never drop active drag, pan, zoom, or damping state.
pub fn attach_orbit_controls_listeners(
    attrs: &mut Vec<Attribute>,
    scene: Option<&Scene3D>,
    width: Option<f32>,
    height: Option<f32>,
    cb: std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>,
) {
    use std::cell::RefCell;
    use std::rc::Rc;

    let slot =
        strata_dom::use_ref::<Option<Rc<RefCell<crate::orbit_controls::OrbitControls>>>>(None);
    let controls = {
        let mut guard = slot.borrow_mut();
        if let Some(existing) = guard.as_ref() {
            Rc::clone(existing)
        } else {
            let mut initial_controls = match scene {
                Some(s) => crate::orbit_controls::OrbitControls::from_scene(s),
                None => crate::orbit_controls::OrbitControls::default(),
            };
            initial_controls.enable_damping = false;
            let rc = Rc::new(RefCell::new(initial_controls));
            *guard = Some(Rc::clone(&rc));
            rc
        }
    };
    attach_orbit_controls_listeners_with(attrs, scene, width, height, controls, cb);
}

/// Attaches built-in `OrbitControls` pointer drag (orbit/pan) and wheel (zoom) listeners backed
/// by an explicit shared `Rc<RefCell<OrbitControls>>` controller.
pub fn attach_orbit_controls_listeners_with(
    attrs: &mut Vec<Attribute>,
    scene: Option<&Scene3D>,
    width: Option<f32>,
    height: Option<f32>,
    controls: std::rc::Rc<std::cell::RefCell<crate::orbit_controls::OrbitControls>>,
    cb: std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>,
) {
    use std::rc::Rc;
    use strata_dom::{Event, EventType};

    let fov_deg = match scene.map(|s| &s.camera) {
        Some(Camera3D::Perspective {
            fov_horizontal_deg, ..
        }) => *fov_horizontal_deg,
        _ => 60.0,
    };
    let fallback_vw = width.unwrap_or(800.0).max(1.0);
    let fallback_vh = height.unwrap_or(600.0).max(1.0);

    let ctrl_down = Rc::clone(&controls);
    attrs.push(Attribute::event_listener(
        EventType::PointerDown,
        move |ev: Event| {
            ev.stop_propagation();
            ev.set_pointer_capture(ev.pointer_id);
            let btn = ev.button.max(0) as u8;
            ctrl_down
                .borrow_mut()
                .on_pointer_down(ev.client_x as f32, ev.client_y as f32, btn);
        },
    ));

    let ctrl_move = Rc::clone(&controls);
    let cb_move = Rc::clone(&cb);
    attrs.push(Attribute::event_listener(
        EventType::PointerMove,
        move |ev: Event| {
            let changed = {
                let mut c = ctrl_move.borrow_mut();
                let active = c.active_mode != crate::orbit_controls::OrbitInteractionMode::None;
                if active {
                    let vw = if ev.width > 0.0 {
                        (ev.width as f32).max(1.0)
                    } else {
                        fallback_vw
                    };
                    let vh = if ev.height > 0.0 {
                        (ev.height as f32).max(1.0)
                    } else {
                        fallback_vh
                    };
                    c.on_pointer_move(ev.client_x as f32, ev.client_y as f32, vw, vh, fov_deg);
                }
                active
            };
            if changed {
                ev.stop_propagation();
                let c = ctrl_move.borrow();
                cb_move(&c);
            }
        },
    ));

    let ctrl_up = Rc::clone(&controls);
    attrs.push(Attribute::event_listener(
        EventType::PointerUp,
        move |ev: Event| {
            let was_active =
                ctrl_up.borrow().active_mode != crate::orbit_controls::OrbitInteractionMode::None;
            ctrl_up.borrow_mut().on_pointer_up();
            if was_active {
                ev.release_pointer_capture(ev.pointer_id);
                ev.stop_propagation();
            }
        },
    ));

    let ctrl_wheel = Rc::clone(&controls);
    let cb_wheel = Rc::clone(&cb);
    attrs.push(Attribute::event_listener(
        EventType::Wheel,
        move |ev: Event| {
            ev.prevent_default();
            ev.stop_propagation();
            {
                let mut c = ctrl_wheel.borrow_mut();
                c.on_wheel(ev.delta_y as f32);
            }
            let c = ctrl_wheel.borrow();
            cb_wheel(&c);
        },
    ));
}

#[derive(Default)]
pub struct Canvas3DBuilder {
    pub scene: Option<std::sync::Arc<Scene3D>>,
    pub retained: Option<RetainedScene3D>,
    pub uncapped: bool,
    pub responsive: bool,
    pub class: Option<strata_dom::ClassList>,
    pub style: Option<String>,
    pub id: Option<String>,
    pub title: Option<String>,
    pub __strata_key: Option<String>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub orbit_controls:
        Option<std::rc::Rc<std::cell::RefCell<crate::orbit_controls::OrbitControls>>>,
    pub on_camera_change: Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>>,
    pub events: Vec<Attribute>,
    pub children: Option<Vec<NodeBlueprint>>,
}

impl Canvas3DBuilder {
    pub fn scene(mut self, scene: impl IntoScene3DProp) -> Self {
        self.scene = scene.into_scene3d_prop();
        self
    }

    pub fn class(mut self, class: impl strata_dom::IntoClassList) -> Self {
        self.class = Some(class.into_class_list());
        self
    }

    pub fn style(mut self, style: impl Into<String>) -> Self {
        self.style = Some(style.into());
        self
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn title(mut self, title: impl strata_dom::IntoOptionalString) -> Self {
        self.title = title.into_optional_string();
        self
    }

    pub fn key(mut self, key: impl std::fmt::Display) -> Self {
        self.__strata_key = Some(key.to_string());
        self
    }

    pub fn width(mut self, width: impl Into<Option<f32>>) -> Self {
        self.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Option<f32>>) -> Self {
        self.height = height.into();
        self
    }

    /// When `true`, omits inline `width`/`height` attributes so CSS/flex classes
    /// (`w-full h-full`, `flex-1`, split panes) control the resolved viewport size.
    pub fn responsive(mut self, responsive: bool) -> Self {
        self.responsive = responsive;
        self
    }

    /// Supplies a caller-managed shared [`crate::orbit_controls::OrbitControls`] handle so
    /// camera interaction state is owned externally and survives arbitrary DOM rebuilds.
    pub fn orbit_controls(
        mut self,
        controls: impl Into<
            Option<std::rc::Rc<std::cell::RefCell<crate::orbit_controls::OrbitControls>>>,
        >,
    ) -> Self {
        self.orbit_controls = controls.into();
        self
    }

    pub fn on_camera_change(mut self, cb: impl IntoCameraChangeProp) -> Self {
        self.on_camera_change = cb.into_camera_change_prop();
        self
    }

    pub fn on_camera_change_fn(
        mut self,
        cb: impl Fn(&crate::orbit_controls::OrbitControls) + 'static,
    ) -> Self {
        self.on_camera_change = Some(std::rc::Rc::new(cb));
        self
    }

    fn push_event<Args>(
        mut self,
        ty: strata_dom::EventType,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.events.push(Attribute::event_listener(ty, handler));
        self
    }

    pub fn onmousedown<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::MouseDown, handler)
    }

    pub fn onmousedown_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::MouseDown, handler)
    }

    pub fn onmousemove<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::MouseMove, handler)
    }

    pub fn onmousemove_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::MouseMove, handler)
    }

    pub fn onmouseup<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::MouseUp, handler)
    }

    pub fn onmouseup_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::MouseUp, handler)
    }

    pub fn onmouseenter<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::MouseEnter, handler)
    }

    pub fn onmouseenter_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::MouseEnter, handler)
    }

    pub fn onmouseleave<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::MouseLeave, handler)
    }

    pub fn onmouseleave_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::MouseLeave, handler)
    }

    pub fn onwheel<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::Wheel, handler)
    }

    pub fn onwheel_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::Wheel, handler)
    }

    pub fn onpointerdown<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::PointerDown, handler)
    }

    pub fn onpointerdown_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::PointerDown, handler)
    }

    pub fn onpointermove<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::PointerMove, handler)
    }

    pub fn onpointermove_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::PointerMove, handler)
    }

    pub fn onpointerup<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::PointerUp, handler)
    }

    pub fn onpointerup_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::PointerUp, handler)
    }

    pub fn onclick<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::Click, handler)
    }

    pub fn onclick_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::Click, handler)
    }

    pub fn ondblclick<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::DblClick, handler)
    }

    pub fn ondblclick_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::DblClick, handler)
    }

    pub fn oncontextmenu<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::ContextMenu, handler)
    }

    pub fn oncontextmenu_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::ContextMenu, handler)
    }

    pub fn onresize<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::Resize, handler)
    }

    pub fn onresize_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::Resize, handler)
    }

    /// Binds a persistent [`RetainedScene3D`] handle for out-of-band zero-rebuild GPU updates.
    pub fn retained(mut self, handle: impl Into<Option<RetainedScene3D>>) -> Self {
        self.retained = handle.into();
        self
    }

    /// Opts this 3D canvas into uncapped vsync-off presentation when supported by the surface.
    pub fn uncapped(mut self, uncapped: bool) -> Self {
        self.uncapped = uncapped;
        self
    }

    pub fn children(mut self, children: impl strata_dom::IntoChildren<Vec<NodeBlueprint>>) -> Self {
        self.children = Some(children.into_children());
        self
    }

    pub fn build(self) -> View {
        let stable_key = self.__strata_key.clone().or_else(|| self.id.clone());
        let stable_key_for_scope = stable_key.clone();
        let render = move || {
            let _scope =
                strata_dom::ComponentScopeGuard::enter(concat!(module_path!(), "::Canvas3D"));
            // Reserve a stable hook slot unconditionally so toggling `on_camera_change`
            // never shifts subsequent hooks or resets persisted OrbitControls state.
            let persisted_controls = if let Some(ref k) = stable_key {
                strata_dom::use_keyed_ref::<
                    Option<std::rc::Rc<std::cell::RefCell<crate::orbit_controls::OrbitControls>>>,
                >(format!("strata.canvas3d.orbit:{k}"), || None)
            } else {
                strata_dom::use_ref::<
                    Option<std::rc::Rc<std::cell::RefCell<crate::orbit_controls::OrbitControls>>>,
                >(None)
            };
            let is_responsive = self.responsive || (self.width.is_none() && self.height.is_none());

            let mut attrs = Vec::with_capacity(7 + self.events.len());
            attrs.push(Attribute::property("data-strata-canvas3d", "true"));
            if self.uncapped {
                attrs.push(Attribute::property("data-strata-uncapped", "true"));
            }
            if let Some(id) = self.id {
                attrs.push(Attribute::property("id", id));
            }
            if let Some(key) = self.__strata_key {
                attrs.push(Attribute::property("key", key));
            }
            if let Some(title) = self.title {
                attrs.push(Attribute::property("title", title));
            }
            if !is_responsive {
                if let Some(w) = self.width {
                    attrs.push(Attribute::property("width", w.to_string()));
                }
                if let Some(h) = self.height {
                    attrs.push(Attribute::property("height", h.to_string()));
                }
            }
            if let Some(style) = self.style {
                attrs.push(Attribute::property("style", style));
            }
            attrs.extend(self.events);
            let effective_scene = match (self.scene, self.retained) {
                (Some(mut scene), Some(retained)) => {
                    if scene.retained_handle().is_none() {
                        let s = std::sync::Arc::make_mut(&mut scene);
                        s.set_retained_handle(Some(retained));
                    }
                    Some(scene)
                }
                (Some(scene), None) => Some(scene),
                (None, Some(retained)) => Some(retained.canvas_scene_arc()),
                (None, None) => None,
            };
            if let Some(cb) = self.on_camera_change {
                let controls = if let Some(external) = self.orbit_controls {
                    external
                } else {
                    let mut guard = persisted_controls.borrow_mut();
                    if let Some(existing) = guard.as_ref() {
                        std::rc::Rc::clone(existing)
                    } else {
                        let mut initial = match effective_scene.as_deref() {
                            Some(s) => crate::orbit_controls::OrbitControls::from_scene(s),
                            None => crate::orbit_controls::OrbitControls::default(),
                        };
                        initial.enable_damping = false;
                        let rc = std::rc::Rc::new(std::cell::RefCell::new(initial));
                        *guard = Some(std::rc::Rc::clone(&rc));
                        rc
                    }
                };
                attach_orbit_controls_listeners_with(
                    &mut attrs,
                    effective_scene.as_deref(),
                    if is_responsive { None } else { self.width },
                    if is_responsive { None } else { self.height },
                    controls,
                    cb,
                );
            }
            if let Some(scene) = effective_scene {
                let payload: std::sync::Arc<dyn std::any::Any + Send + Sync> = scene;
                attrs.push(Attribute::scene_payload_arc(payload));
            }
            View::new(NodeBlueprint::element(
                Tag::Canvas,
                self.class.unwrap_or_default(),
                attrs,
                self.children.unwrap_or_default(),
            ))
        };

        if let Some(k) = stable_key_for_scope {
            strata_dom::with_component_key(k, render)
        } else {
            render()
        }
    }
}

#[component]
pub fn PerspectiveCamera(
    fov: Option<f32>,
    aspect: Option<f32>,
    near: Option<f32>,
    far: Option<f32>,
    position: Option<[f32; 3]>,
    target: Option<[f32; 3]>,
) -> View {
    let mut attrs = Vec::new();
    if let Some(f) = fov {
        attrs.push(Attribute::property("data-fov", f.to_string()));
    }
    if let Some(a) = aspect {
        attrs.push(Attribute::property("data-aspect", a.to_string()));
    }
    if let Some(n) = near {
        attrs.push(Attribute::property("data-near", n.to_string()));
    }
    if let Some(fa) = far {
        attrs.push(Attribute::property("data-far", fa.to_string()));
    }
    if let Some(p) = position {
        attrs.push(Attribute::property(
            "data-position",
            format!("{},{},{}", p[0], p[1], p[2]),
        ));
    }
    if let Some(t) = target {
        attrs.push(Attribute::property(
            "data-target",
            format!("{},{},{}", t[0], t[1], t[2]),
        ));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("PerspectiveCamera"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

#[component]
pub fn OrthographicCamera(
    left: Option<f32>,
    right: Option<f32>,
    top: Option<f32>,
    bottom: Option<f32>,
    near: Option<f32>,
    far: Option<f32>,
    position: Option<[f32; 3]>,
    target: Option<[f32; 3]>,
) -> View {
    let mut attrs = Vec::new();
    if let Some(v) = left {
        attrs.push(Attribute::property("data-left", v.to_string()));
    }
    if let Some(v) = right {
        attrs.push(Attribute::property("data-right", v.to_string()));
    }
    if let Some(v) = top {
        attrs.push(Attribute::property("data-top", v.to_string()));
    }
    if let Some(v) = bottom {
        attrs.push(Attribute::property("data-bottom", v.to_string()));
    }
    if let Some(v) = near {
        attrs.push(Attribute::property("data-near", v.to_string()));
    }
    if let Some(v) = far {
        attrs.push(Attribute::property("data-far", v.to_string()));
    }
    if let Some(p) = position {
        attrs.push(Attribute::property(
            "data-position",
            format!("{},{},{}", p[0], p[1], p[2]),
        ));
    }
    if let Some(t) = target {
        attrs.push(Attribute::property(
            "data-target",
            format!("{},{},{}", t[0], t[1], t[2]),
        ));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("OrthographicCamera"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

#[component]
pub fn AmbientLight(color: Option<&'static str>, intensity: Option<f32>) -> View {
    let mut attrs = Vec::new();
    if let Some(c) = color {
        attrs.push(Attribute::property("data-color", c));
    }
    if let Some(i) = intensity {
        attrs.push(Attribute::property("data-intensity", i.to_string()));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("AmbientLight"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

#[component]
pub fn DirectionalLight(
    position: Option<[f32; 3]>,
    color: Option<&'static str>,
    intensity: Option<f32>,
    cast_shadow: Option<bool>,
) -> View {
    let mut attrs = Vec::new();
    if let Some(p) = position {
        attrs.push(Attribute::property(
            "data-position",
            format!("{},{},{}", p[0], p[1], p[2]),
        ));
    }
    if let Some(c) = color {
        attrs.push(Attribute::property("data-color", c));
    }
    if let Some(i) = intensity {
        attrs.push(Attribute::property("data-intensity", i.to_string()));
    }
    if let Some(s) = cast_shadow {
        attrs.push(Attribute::property("data-cast-shadow", s.to_string()));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("DirectionalLight"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

#[component]
pub fn PointLight(
    position: Option<[f32; 3]>,
    color: Option<&'static str>,
    intensity: Option<f32>,
    distance: Option<f32>,
) -> View {
    let mut attrs = Vec::new();
    if let Some(p) = position {
        attrs.push(Attribute::property(
            "data-position",
            format!("{},{},{}", p[0], p[1], p[2]),
        ));
    }
    if let Some(c) = color {
        attrs.push(Attribute::property("data-color", c));
    }
    if let Some(i) = intensity {
        attrs.push(Attribute::property("data-intensity", i.to_string()));
    }
    if let Some(d) = distance {
        attrs.push(Attribute::property("data-distance", d.to_string()));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("PointLight"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

#[component]
pub fn Mesh(
    position: Option<[f32; 3]>,
    rotation: Option<[f32; 3]>,
    scale: Option<[f32; 3]>,
    children: Option<Vec<NodeBlueprint>>,
) -> View {
    let mut attrs = Vec::new();
    if let Some(p) = position {
        attrs.push(Attribute::property(
            "data-position",
            format!("{},{},{}", p[0], p[1], p[2]),
        ));
    }
    if let Some(r) = rotation {
        attrs.push(Attribute::property(
            "data-rotation",
            format!("{},{},{}", r[0], r[1], r[2]),
        ));
    }
    if let Some(s) = scale {
        attrs.push(Attribute::property(
            "data-scale",
            format!("{},{},{}", s[0], s[1], s[2]),
        ));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("Mesh"),
        strata_dom::ClassList::default(),
        attrs,
        children.unwrap_or_default(),
    ))
}

#[component]
pub fn BoxGeometry(width: Option<f32>, height: Option<f32>, depth: Option<f32>) -> View {
    let mut attrs = Vec::new();
    if let Some(w) = width {
        attrs.push(Attribute::property("data-width", w.to_string()));
    }
    if let Some(h) = height {
        attrs.push(Attribute::property("data-height", h.to_string()));
    }
    if let Some(d) = depth {
        attrs.push(Attribute::property("data-depth", d.to_string()));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("BoxGeometry"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

#[component]
pub fn SphereGeometry(
    radius: Option<f32>,
    width_segments: Option<u32>,
    height_segments: Option<u32>,
) -> View {
    let mut attrs = Vec::new();
    if let Some(r) = radius {
        attrs.push(Attribute::property("data-radius", r.to_string()));
    }
    if let Some(w) = width_segments {
        attrs.push(Attribute::property("data-width-segments", w.to_string()));
    }
    if let Some(h) = height_segments {
        attrs.push(Attribute::property("data-height-segments", h.to_string()));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("SphereGeometry"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

#[component]
pub fn PlaneGeometry(width: Option<f32>, height: Option<f32>) -> View {
    let mut attrs = Vec::new();
    if let Some(w) = width {
        attrs.push(Attribute::property("data-width", w.to_string()));
    }
    if let Some(h) = height {
        attrs.push(Attribute::property("data-height", h.to_string()));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("PlaneGeometry"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

#[component]
pub fn CylinderGeometry(
    radius_top: Option<f32>,
    radius_bottom: Option<f32>,
    height: Option<f32>,
    radial_segments: Option<u32>,
) -> View {
    let mut attrs = Vec::new();
    if let Some(rt) = radius_top {
        attrs.push(Attribute::property("data-radius-top", rt.to_string()));
    }
    if let Some(rb) = radius_bottom {
        attrs.push(Attribute::property("data-radius-bottom", rb.to_string()));
    }
    if let Some(h) = height {
        attrs.push(Attribute::property("data-height", h.to_string()));
    }
    if let Some(rs) = radial_segments {
        attrs.push(Attribute::property("data-radial-segments", rs.to_string()));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("CylinderGeometry"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

#[component]
pub fn StandardMaterial(
    color: Option<&'static str>,
    roughness: Option<f32>,
    metalness: Option<f32>,
) -> View {
    let mut attrs = Vec::new();
    if let Some(c) = color {
        attrs.push(Attribute::property("data-color", c));
    }
    if let Some(r) = roughness {
        attrs.push(Attribute::property("data-roughness", r.to_string()));
    }
    if let Some(m) = metalness {
        attrs.push(Attribute::property("data-metalness", m.to_string()));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("StandardMaterial"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

#[component]
pub fn ShaderMaterial(
    glsl_fragment: Option<&'static str>,
    uniform_time: Option<f32>,
    uniforms: Option<Vec<(String, f32)>>,
) -> View {
    let mut attrs = Vec::new();
    if let Some(g) = glsl_fragment {
        attrs.push(Attribute::property("data-glsl", g));
    }
    if let Some(t) = uniform_time {
        attrs.push(Attribute::property("data-time", t.to_string()));
    }
    if let Some(u) = uniforms {
        let encoded = u
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(";");
        attrs.push(Attribute::property("data-uniforms", encoded));
    }
    View::new(NodeBlueprint::element(
        Tag::Custom("ShaderMaterial"),
        strata_dom::ClassList::default(),
        attrs,
        Vec::new(),
    ))
}

fn get_3d_attr<'a>(attrs: &'a [strata_dom::Attribute], key: &str) -> Option<&'a str> {
    attrs.iter().find_map(|attr| {
        if let strata_dom::Attribute::Property { key: k, value: v } = attr {
            if k == key {
                return Some(v.as_str());
            }
        }
        None
    })
}

fn parse_3d_vec3(s: &str) -> Option<[f32; 3]> {
    let mut parts = s.split(',');
    let x = parts.next()?.trim().parse::<f32>().ok()?;
    let y = parts.next()?.trim().parse::<f32>().ok()?;
    let z = parts.next()?.trim().parse::<f32>().ok()?;
    Some([x, y, z])
}

/// Extracts an `Arc<Scene3D>` from a `<Canvas3D>` or viewport [`NodeBlueprint`]:
/// returns a zero-copy `Arc::clone` when an explicit `Attribute::ScenePayload` is attached
/// with no declarative child overrides, or compiles declarative children when present.
pub fn extract_scene3d_arc_from_blueprint(
    canvas_node: &NodeBlueprint,
) -> Option<std::sync::Arc<Scene3D>> {
    let NodeBlueprint::Element {
        attributes,
        children,
        ..
    } = canvas_node
    else {
        return None;
    };

    let mut payload_scene: Option<std::sync::Arc<Scene3D>> = None;
    for attr in attributes {
        if let strata_dom::Attribute::ScenePayload(any) = attr {
            if let Ok(arc_scene) = any.clone().downcast::<Scene3D>() {
                payload_scene = Some(arc_scene);
                break;
            }
            if let Some(nested_arc) = any.downcast_ref::<std::sync::Arc<Scene3D>>() {
                payload_scene = Some(std::sync::Arc::clone(nested_arc));
                break;
            }
        }
    }

    if let Some(arc_scene) = payload_scene {
        if children.is_empty() {
            return Some(arc_scene);
        }
        return Some(std::sync::Arc::new(compile_scene3d_from_blueprint(
            canvas_node,
        )));
    }

    Some(std::sync::Arc::new(compile_scene3d_from_blueprint(
        canvas_node,
    )))
}

/// Compiles a `<Canvas3D>` blueprint subtree (including any attached programmatic `ScenePayload`)
/// into a populated [`Scene3D`] instance.
pub fn compile_scene3d_from_blueprint(canvas_node: &NodeBlueprint) -> Scene3D {
    let (attributes, children) = match canvas_node {
        NodeBlueprint::Element {
            attributes,
            children,
            ..
        } => (attributes, children),
        _ => return Scene3D::new(),
    };

    let mut scene = attributes
        .iter()
        .find_map(|attr| match attr {
            strata_dom::Attribute::ScenePayload(any) => {
                any.downcast_ref::<Scene3D>().cloned().or_else(|| {
                    any.downcast_ref::<std::sync::Arc<Scene3D>>()
                        .map(|a| (**a).clone())
                })
            }
            _ => None,
        })
        .unwrap_or_default();

    for child in children {
        if let NodeBlueprint::Element {
            tag,
            attributes,
            children: mesh_children,
            ..
        } = child
        {
            match tag {
                Tag::Custom("PerspectiveCamera") => {
                    let fov = get_3d_attr(attributes, "data-fov")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(60.0);
                    let near = get_3d_attr(attributes, "data-near")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0.1);
                    let far = get_3d_attr(attributes, "data-far")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1000.0);
                    let position = get_3d_attr(attributes, "data-position")
                        .and_then(parse_3d_vec3)
                        .unwrap_or([0.0, 2.0, 5.0]);
                    let target = get_3d_attr(attributes, "data-target")
                        .and_then(parse_3d_vec3)
                        .unwrap_or([0.0, 0.0, 0.0]);
                    scene.camera = Camera3D::Perspective {
                        fov_horizontal_deg: fov,
                        near,
                        far,
                        position,
                        target,
                    };
                }
                Tag::Custom("OrthographicCamera") => {
                    let left = get_3d_attr(attributes, "data-left")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(-5.0);
                    let right = get_3d_attr(attributes, "data-right")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(5.0);
                    let top = get_3d_attr(attributes, "data-top")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(5.0);
                    let bottom = get_3d_attr(attributes, "data-bottom")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(-5.0);
                    let near = get_3d_attr(attributes, "data-near")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0.1);
                    let far = get_3d_attr(attributes, "data-far")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1000.0);
                    let position = get_3d_attr(attributes, "data-position")
                        .and_then(parse_3d_vec3)
                        .unwrap_or([0.0, 2.0, 5.0]);
                    let target = get_3d_attr(attributes, "data-target")
                        .and_then(parse_3d_vec3)
                        .unwrap_or([0.0, 0.0, 0.0]);
                    scene.camera = Camera3D::Orthographic {
                        left,
                        right,
                        top,
                        bottom,
                        near,
                        far,
                        position,
                        target,
                    };
                }
                Tag::Custom("AmbientLight") => {
                    let color_str = get_3d_attr(attributes, "data-color").unwrap_or("#ffffff");
                    let color = strata_style::parse_color(color_str).unwrap_or(Color::WHITE);
                    let intensity = get_3d_attr(attributes, "data-intensity")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1.0);
                    scene.add_light(Light3D::Ambient { color, intensity });
                }
                Tag::Custom("DirectionalLight") => {
                    let pos = get_3d_attr(attributes, "data-position")
                        .and_then(parse_3d_vec3)
                        .unwrap_or([5.0, 10.0, 7.0]);
                    let color_str = get_3d_attr(attributes, "data-color").unwrap_or("#ffffff");
                    let color = strata_style::parse_color(color_str).unwrap_or(Color::WHITE);
                    let intensity = get_3d_attr(attributes, "data-intensity")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1.0);
                    let cast_shadow = get_3d_attr(attributes, "data-cast-shadow")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(false);
                    scene.add_light(Light3D::Directional {
                        position: pos,
                        color,
                        intensity,
                        cast_shadow,
                    });
                }
                Tag::Custom("PointLight") => {
                    let pos = get_3d_attr(attributes, "data-position")
                        .and_then(parse_3d_vec3)
                        .unwrap_or([0.0, 2.0, 0.0]);
                    let color_str = get_3d_attr(attributes, "data-color").unwrap_or("#ffffff");
                    let color = strata_style::parse_color(color_str).unwrap_or(Color::WHITE);
                    let intensity = get_3d_attr(attributes, "data-intensity")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1.0);
                    let distance = get_3d_attr(attributes, "data-distance")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(10.0);
                    scene.add_light(Light3D::Point {
                        position: pos,
                        color,
                        intensity,
                        distance,
                    });
                }
                Tag::Custom("Mesh") => {
                    let position = get_3d_attr(attributes, "data-position")
                        .and_then(parse_3d_vec3)
                        .unwrap_or([0.0, 0.0, 0.0]);
                    let rotation = get_3d_attr(attributes, "data-rotation")
                        .and_then(parse_3d_vec3)
                        .unwrap_or([0.0, 0.0, 0.0]);
                    let scale = get_3d_attr(attributes, "data-scale")
                        .and_then(parse_3d_vec3)
                        .unwrap_or([1.0, 1.0, 1.0]);
                    let transform = Transform3D {
                        position,
                        rotation,
                        scale,
                    };

                    let mut geometry = Geometry3D::Box {
                        width: 1.0,
                        height: 1.0,
                        depth: 1.0,
                    };
                    let mut material = Material3D::default();

                    for sub in mesh_children {
                        if let NodeBlueprint::Element {
                            tag: sub_tag,
                            attributes: sub_attrs,
                            ..
                        } = sub
                        {
                            match sub_tag {
                                Tag::Custom("BoxGeometry") => {
                                    let width = get_3d_attr(sub_attrs, "data-width")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(1.0);
                                    let height = get_3d_attr(sub_attrs, "data-height")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(1.0);
                                    let depth = get_3d_attr(sub_attrs, "data-depth")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(1.0);
                                    geometry = Geometry3D::Box {
                                        width,
                                        height,
                                        depth,
                                    };
                                }
                                Tag::Custom("SphereGeometry") => {
                                    let radius = get_3d_attr(sub_attrs, "data-radius")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(1.0);
                                    let width_segments =
                                        get_3d_attr(sub_attrs, "data-width-segments")
                                            .and_then(|v| v.parse().ok())
                                            .unwrap_or(16);
                                    let height_segments =
                                        get_3d_attr(sub_attrs, "data-height-segments")
                                            .and_then(|v| v.parse().ok())
                                            .unwrap_or(16);
                                    geometry = Geometry3D::Sphere {
                                        radius,
                                        width_segments,
                                        height_segments,
                                    };
                                }
                                Tag::Custom("PlaneGeometry") => {
                                    let width = get_3d_attr(sub_attrs, "data-width")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(1.0);
                                    let height = get_3d_attr(sub_attrs, "data-height")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(1.0);
                                    geometry = Geometry3D::Plane { width, height };
                                }
                                Tag::Custom("CylinderGeometry") => {
                                    let radius_top = get_3d_attr(sub_attrs, "data-radius-top")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(1.0);
                                    let radius_bottom =
                                        get_3d_attr(sub_attrs, "data-radius-bottom")
                                            .and_then(|v| v.parse().ok())
                                            .unwrap_or(1.0);
                                    let height = get_3d_attr(sub_attrs, "data-height")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(1.0);
                                    let radial_segments =
                                        get_3d_attr(sub_attrs, "data-radial-segments")
                                            .and_then(|v| v.parse().ok())
                                            .unwrap_or(16);
                                    geometry = Geometry3D::Cylinder {
                                        radius_top,
                                        radius_bottom,
                                        height,
                                        radial_segments,
                                    };
                                }
                                Tag::Custom("StandardMaterial") => {
                                    let color_str =
                                        get_3d_attr(sub_attrs, "data-color").unwrap_or("#ffffff");
                                    let color = strata_style::parse_color(color_str)
                                        .unwrap_or(Color::WHITE);
                                    let roughness = get_3d_attr(sub_attrs, "data-roughness")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(0.5);
                                    let metalness = get_3d_attr(sub_attrs, "data-metalness")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(0.0);
                                    material = Material3D::Standard {
                                        color,
                                        roughness,
                                        metalness,
                                        emissive: None,
                                    };
                                }
                                Tag::Custom("ShaderMaterial") => {
                                    let glsl =
                                        get_3d_attr(sub_attrs, "data-glsl").map(|s| s.to_string());
                                    let time = get_3d_attr(sub_attrs, "data-time")
                                        .and_then(|v| v.parse().ok())
                                        .unwrap_or(0.0);
                                    let mut uniforms = BTreeMap::new();
                                    uniforms.insert("u_time".to_string(), time);
                                    material = Material3D::Shader {
                                        vertex_shader: None,
                                        fragment_shader: None,
                                        glsl_fragment: glsl,
                                        uniforms,
                                    };
                                }
                                _ => {}
                            }
                        }
                    }

                    scene.add_mesh(Mesh3D {
                        geometry,
                        material,
                        transform,
                    });
                }
                _ => {}
            }
        }
    }

    scene
}
