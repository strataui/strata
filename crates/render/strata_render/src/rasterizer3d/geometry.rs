use crate::math3d::{Mat4, Vec3, Vec4};
use crate::scene3d::TexturedMaterial3D;
use crate::texture3d::{AddressMode, FilterMode, TextureStore};
use strata_layout::Rect;
use strata_style::types::Color;

/// A vertex with everything needed to rasterize and clip a triangle.
///
/// Positions are view space, relative to the camera eye: that is the small
/// coordinate space where f32 still has sub-metre detail at Earth scale, and it
/// is what keeps near-plane clipping numerically stable.
#[derive(Clone, Copy)]
pub(super) struct ClipVertex {
    pub(super) position: Vec3,
    pub(super) uv: (f32, f32),
    pub(super) world_normal: Vec3,
}

impl ClipVertex {
    fn lerp(&self, other: &Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            position: Vec3::new(
                mix(self.position.x, other.position.x),
                mix(self.position.y, other.position.y),
                mix(self.position.z, other.position.z),
            ),
            uv: (mix(self.uv.0, other.uv.0), mix(self.uv.1, other.uv.1)),
            world_normal: self.world_normal * (1.0 - t) + other.world_normal * t,
        }
    }
}

/// Clips a view-space polygon against the near plane `-z >= near`.
///
/// The common case is taken first: a polygon fully in front is returned as is,
/// and a polygon fully behind is dropped. Only a polygon that straddles the
/// plane is interpolated, so any numerical slip in the crossing test cannot
/// shrink geometry that is fully in front of the camera.
pub(super) fn clip_polygon_near(polygon: &[ClipVertex], near: f32) -> Vec<ClipVertex> {
    if polygon.is_empty() {
        return Vec::new();
    }
    // An entirely front-facing polygon needs no interpolation at all.
    if polygon.iter().all(|v| -v.position.z >= near) {
        return polygon.to_vec();
    }

    let mut out: Vec<ClipVertex> = Vec::with_capacity(polygon.len() + 2);
    for index in 0..polygon.len() {
        let current = &polygon[index];
        let next = &polygon[(index + 1) % polygon.len()];
        let current_in = -current.position.z >= near;
        let next_in = -next.position.z >= near;
        if current_in {
            out.push(*current);
        }
        if current_in != next_in {
            let denominator = current.position.z - next.position.z;
            if denominator.abs() > 1e-12 {
                let t = (-near - current.position.z) / denominator;
                out.push(current.lerp(next, t.clamp(0.0, 1.0)));
            }
        }
    }
    out
}

/// A projected vertex with screen-space attributes that interpolate linearly.
///
/// `u_over_w` and `v_over_w` are the perspective-correct quantities: they are
/// affine across a triangle in screen space, unlike raw UVs.
#[derive(Clone, Copy)]
pub(super) struct ScreenVertex {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) z: f32,
    pub(super) inv_w: f32,
    pub(super) u_over_w: f32,
    pub(super) v_over_w: f32,
    pub(super) world_normal: Vec3,
}

impl ScreenVertex {
    fn lerp(&self, other: &Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            x: mix(self.x, other.x),
            y: mix(self.y, other.y),
            z: mix(self.z, other.z),
            inv_w: mix(self.inv_w, other.inv_w),
            u_over_w: mix(self.u_over_w, other.u_over_w),
            v_over_w: mix(self.v_over_w, other.v_over_w),
            world_normal: self.world_normal * (1.0 - t) + other.world_normal * t,
        }
    }
}

/// One triangle after near-plane and screen-space clipping.
pub(super) struct ScreenTriangle {
    pub(super) vertices: [ScreenVertex; 3],
    pub(super) draw: usize,
}

/// Per-draw state hoisted out of the pixel loop.
pub(super) struct PreparedDraw<'a> {
    pub(super) material: Option<&'a TexturedMaterial3D>,
    pub(super) texture: Option<&'a crate::texture3d::Texture>,
    pub(super) fast_bilinear: bool,
    pub(super) base: [f32; 4],
    pub(super) uv_scale: [f32; 2],
    pub(super) uv_offset: [f32; 2],
    pub(super) opacity: f32,
}

impl<'a> PreparedDraw<'a> {
    pub(super) fn new(
        material: Option<&'a TexturedMaterial3D>,
        textures: Option<&'a TextureStore>,
        color: Color,
    ) -> Self {
        let texture =
            material.and_then(|material| textures.and_then(|store| store.get(material.texture)));
        let fast_bilinear = texture
            .map(|texture| {
                texture.sampler.filter == FilterMode::Bilinear
                    && texture.sampler.address_u == AddressMode::ClampToEdge
                    && texture.sampler.address_v == AddressMode::ClampToEdge
            })
            .unwrap_or(false);
        let (uv_scale, uv_offset, opacity) = match material {
            Some(material) => (
                material.uv_transform.scale,
                material.uv_transform.offset,
                material.opacity,
            ),
            None => ([1.0, 1.0], [0.0, 0.0], 1.0),
        };
        Self {
            material,
            texture,
            fast_bilinear,
            base: [color.r(), color.g(), color.b(), color.a()],
            uv_scale,
            uv_offset,
            opacity,
        }
    }
}

fn project_view_vertex(
    vertex: &ClipVertex,
    projection: &Mat4,
    viewport: Rect,
) -> Option<ScreenVertex> {
    let clip = projection.transform_vec4(Vec4::from_vec3(vertex.position, 1.0));
    if clip.w <= 1e-6 {
        return None;
    }
    let inv_w = 1.0 / clip.w;
    Some(ScreenVertex {
        x: (clip.x * inv_w + 1.0) * 0.5 * viewport.width,
        y: (1.0 - clip.y * inv_w) * 0.5 * viewport.height,
        z: clip.z * inv_w,
        inv_w,
        u_over_w: vertex.uv.0 * inv_w,
        v_over_w: vertex.uv.1 * inv_w,
        world_normal: vertex.world_normal,
    })
}

fn clip_screen_axis(
    polygon: &[ScreenVertex],
    horizontal: bool,
    bound: f32,
    keep_greater: bool,
) -> Vec<ScreenVertex> {
    if polygon.is_empty() {
        return Vec::new();
    }
    let distance = |v: &ScreenVertex| {
        let value = if horizontal { v.x } else { v.y };
        if keep_greater {
            value - bound
        } else {
            bound - value
        }
    };
    if polygon.iter().all(|v| distance(v) >= 0.0) {
        return polygon.to_vec();
    }
    let mut out = Vec::with_capacity(polygon.len() + 2);
    for index in 0..polygon.len() {
        let current = &polygon[index];
        let next = &polygon[(index + 1) % polygon.len()];
        let d_current = distance(current);
        let d_next = distance(next);
        if d_current >= 0.0 {
            out.push(*current);
        }
        if (d_current >= 0.0) != (d_next >= 0.0) {
            let denominator = d_current - d_next;
            if denominator.abs() > 1e-12 {
                let t = (d_current / denominator).clamp(0.0, 1.0);
                out.push(current.lerp(next, t));
            }
        }
    }
    out
}

/// Projects a view-space triangle, clips it to the viewport, and appends the
/// resulting fan. Clipping in screen space keeps the raster bounding boxes
/// bounded; a triangle whose corners are far outside the frame otherwise has a
/// box covering the whole frame while covering only a sliver.
pub(super) fn project_screen_triangle(
    v0: &ClipVertex,
    v1: &ClipVertex,
    v2: &ClipVertex,
    projection: &Mat4,
    viewport: Rect,
    draw: usize,
    out: &mut Vec<ScreenTriangle>,
) {
    let (Some(s0), Some(s1), Some(s2)) = (
        project_view_vertex(v0, projection, viewport),
        project_view_vertex(v1, projection, viewport),
        project_view_vertex(v2, projection, viewport),
    ) else {
        return;
    };

    let w = viewport.width;
    let h = viewport.height;
    let mut polygon = vec![s0, s1, s2];
    for (horizontal, bound, greater) in [
        (true, 0.0, true),
        (true, w, false),
        (false, 0.0, true),
        (false, h, false),
    ] {
        polygon = clip_screen_axis(&polygon, horizontal, bound, greater);
        if polygon.len() < 3 {
            return;
        }
    }

    for fan in 1..polygon.len() - 1 {
        out.push(ScreenTriangle {
            vertices: [polygon[0], polygon[fan], polygon[fan + 1]],
            draw,
        });
    }
}
