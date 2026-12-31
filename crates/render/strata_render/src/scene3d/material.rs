use super::*;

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
