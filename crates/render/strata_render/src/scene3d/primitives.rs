use super::*;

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
