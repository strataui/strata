use strata_layout::Rect;
use strata_primitives::geom::EdgeInsets;
use strata_style::types::{BorderRadius, Color};

/// 2D Vertex coordinates for rendering unit instanced quads.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuVertex {
    pub position: [f32; 2],
}

impl GpuVertex {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { position: [x, y] }
    }
}

/// Six vertices composing two triangles for a unit rectangle [0, 0] to [1, 1].
pub const QUAD_VERTICES: [GpuVertex; 6] = [
    GpuVertex::new(0.0, 0.0),
    GpuVertex::new(1.0, 0.0),
    GpuVertex::new(0.0, 1.0),
    GpuVertex::new(0.0, 1.0),
    GpuVertex::new(1.0, 0.0),
    GpuVertex::new(1.0, 1.0),
];

/// Six vertices composing two triangles for a signed unit quad `[-1, -1]` to `[1, 1]`,
/// matching [`strata_gpu_path::WGSL_ANALYTICAL_PATH_RASTER_SHADER`].
pub const SIGNED_QUAD_VERTICES: [GpuVertex; 6] = [
    GpuVertex::new(-1.0, -1.0),
    GpuVertex::new(1.0, -1.0),
    GpuVertex::new(-1.0, 1.0),
    GpuVertex::new(-1.0, 1.0),
    GpuVertex::new(1.0, -1.0),
    GpuVertex::new(1.0, 1.0),
];

/// Exact 96-byte GPU memory instance representation for an instanced quad or rounded rectangle.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuQuadInstance {
    pub bounds: [f32; 4],        // [x, y, width, height]
    pub color: [f32; 4],         // [r, g, b, a]
    pub border_radius: [f32; 4], // [top_left, top_right, bottom_right, bottom_left]
    pub border_width: [f32; 4],  // [top, right, bottom, left]
    pub border_color: [f32; 4],  // [r, g, b, a]
    pub clip_rect: [f32; 4],     // [clip_x, clip_y, clip_w, clip_h]
}

impl GpuQuadInstance {
    pub const BYTE_SIZE: usize = std::mem::size_of::<Self>();

    /// Constructs a simple solid colored quad instance.
    pub fn from_rect(bounds: Rect, color: Color, clip: Rect) -> Self {
        let (r, g, b, a) = color.to_f32();
        Self {
            bounds: [bounds.x, bounds.y, bounds.width, bounds.height],
            color: [r, g, b, a],
            border_radius: [0.0; 4],
            border_width: [0.0; 4],
            border_color: [0.0; 4],
            clip_rect: [clip.x, clip.y, clip.width, clip.height],
        }
    }

    /// Constructs a rounded rectangle with border widths and border colors.
    pub fn from_rounded_rect(
        bounds: Rect,
        color: Color,
        radius: BorderRadius,
        widths: EdgeInsets<f32>,
        border_color: Option<Color>,
        clip: Rect,
    ) -> Self {
        let (r, g, b, a) = color.to_f32();
        let (br, bg, bb, ba) = border_color
            .map(|c| c.to_f32())
            .unwrap_or((0.0, 0.0, 0.0, 0.0));

        Self {
            bounds: [bounds.x, bounds.y, bounds.width, bounds.height],
            color: [r, g, b, a],
            border_radius: [
                radius.top_left,
                radius.top_right,
                radius.bottom_right,
                radius.bottom_left,
            ],
            border_width: [widths.top, widths.right, widths.bottom, widths.left],
            border_color: [br, bg, bb, ba],
            clip_rect: [clip.x, clip.y, clip.width, clip.height],
        }
    }

    /// Safe zero-copy byte slice view of this quad instance.
    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts((self as *const Self) as *const u8, Self::BYTE_SIZE) }
    }

    /// Safe zero-copy byte slice view of a contiguous slice of quad instances.
    #[inline]
    pub fn slice_to_bytes(slice: &[Self]) -> &[u8] {
        unsafe {
            std::slice::from_raw_parts(slice.as_ptr() as *const u8, slice.len() * Self::BYTE_SIZE)
        }
    }
}

/// 16-byte aligned Uniform Buffer object for viewport projection.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuUniforms {
    pub viewport_size: [f32; 2],
    pub _padding: [f32; 2],
}

impl GpuUniforms {
    pub const BYTE_SIZE: usize = std::mem::size_of::<Self>();

    pub fn new(width: f32, height: f32) -> Self {
        Self {
            viewport_size: [width, height],
            _padding: [0.0, 0.0],
        }
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts((self as *const Self) as *const u8, Self::BYTE_SIZE) }
    }
}
