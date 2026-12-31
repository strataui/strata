//! 3D Software Rasterizer & 2D/3D Viewport Compositing Bridge.

mod cloud_shell;
mod geometry;
mod raster;

use crate::geometry3d::{
    generate_box, generate_custom, generate_custom_textured, generate_cylinder, generate_plane,
    generate_sphere,
};
use crate::math3d::{Mat4, Vec3, Vec4};
use crate::rasterizer::FrameBuffer;
use crate::scene3d::{
    Background3D, Camera3D, Geometry3D, Light3D, Material3D, Scene3D, TexturedMaterial3D,
};
use crate::texture3d::TextureStore;
use strata_layout::Rect;
use strata_style::types::Color;

use cloud_shell::render_cloud_shell;
use geometry::{
    clip_polygon_near, project_screen_triangle, ClipVertex, PreparedDraw, ScreenTriangle,
};
use raster::{rasterize_geometry_parallel, RealDepthBuffer};

/// Renders a Scene3D directly into a FrameBuffer viewport region with Z-buffering,
/// automatically resolving any [`TextureStore`] attached to `scene`.
pub fn render_scene_3d(
    frame_buffer: &mut FrameBuffer,
    viewport: Rect,
    scene: &Scene3D,
    clip: Option<Rect>,
) {
    render_scene_3d_with_textures(frame_buffer, viewport, scene, clip, scene.textures_deref());
}

/// Renders a Scene3D, resolving textured materials against `textures` (or `scene.textures_deref()`
/// when `textures` is `None`), then draws the scene overlay pass on top.
///
/// When neither `textures` nor `scene.textures()` is populated, textured meshes fall back to
/// their tint colour so a scene that references a missing texture is still
/// visible instead of silently disappearing.
///
/// Overlay text uses the rasterizer installed with
/// [`crate::scene3d::register_overlay_text_rasterizer`]; without one, labels
/// are skipped and the geometric overlay still draws.
pub fn render_scene_3d_with_textures(
    frame_buffer: &mut FrameBuffer,
    viewport: Rect,
    scene: &Scene3D,
    clip: Option<Rect>,
    textures: Option<&TextureStore>,
) {
    let textures = textures.or_else(|| scene.textures_deref());
    if viewport.width <= 1.0 || viewport.height <= 1.0 {
        return;
    }

    // Background fill happens before any depth-tested geometry. Pixels are
    // written directly, so a translucent clear colour still replaces the
    // previous frame instead of being alpha-blended over it.
    match scene.background() {
        Background3D::Transparent => {}
        Background3D::Solid(color) => fill_viewport(frame_buffer, viewport, |_| color),
        Background3D::VerticalGradient { .. } => {
            let height = viewport.height.max(1.0);
            let background = scene.background();
            fill_viewport(frame_buffer, viewport, |row| {
                background
                    .color_at(row as f32 / height)
                    .unwrap_or(Color::TRANSPARENT)
            });
        }
    }

    let aspect = viewport.width / viewport.height;

    // 1. Compute Projection and View Matrices. The near plane is needed by the
    // clipping stage, and the combined matrix is only used by the overlay.
    let (proj_mat, view_mat, near_plane) = match &scene.camera {
        Camera3D::Perspective {
            fov_horizontal_deg,
            near,
            far,
            position,
            target,
        } => {
            // The scene camera declares a horizontal field of view; the
            // projection matrix takes a vertical one.
            let fov_x = fov_horizontal_deg.to_radians();
            let fov_y = 2.0 * ((fov_x * 0.5).tan() / aspect).atan();
            let p = Mat4::perspective(fov_y, aspect, *near, *far);
            let eye = Vec3::new(position[0], position[1], position[2]);
            let tgt = Vec3::new(target[0], target[1], target[2]);
            let v = Mat4::look_at(eye, tgt, camera_up_hint(scene, eye, tgt));
            (p, v, *near)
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
            let p = Mat4::orthographic(*left, *right, *bottom, *top, *near, *far);
            let eye = Vec3::new(position[0], position[1], position[2]);
            let tgt = Vec3::new(target[0], target[1], target[2]);
            let v = Mat4::look_at(eye, tgt, camera_up_hint(scene, eye, tgt));
            (p, v, *near)
        }
    };

    let projection = proj_mat;

    // 2. Collect Scene Lights
    let mut ambient_intensity = 0.2f32;
    let mut ambient_color = Color::WHITE;
    let mut dir_light_dir = Vec3::new(0.5, 1.0, 0.7).normalize();
    let mut dir_light_color = Color::WHITE;
    let mut dir_light_intensity = 0.8f32;

    for light in &scene.lights {
        match light {
            Light3D::Ambient { color, intensity } => {
                ambient_color = *color;
                ambient_intensity = *intensity;
            }
            Light3D::Directional {
                position,
                color,
                intensity,
                ..
            } => {
                dir_light_dir = Vec3::new(position[0], position[1], position[2]).normalize();
                dir_light_color = *color;
                dir_light_intensity = *intensity;
            }
            Light3D::Point { .. } => {}
        }
    }

    // 3. Viewport Z-Buffer
    let vp_w = viewport.width.ceil() as usize;
    let vp_h = viewport.height.ceil() as usize;
    let background_filled = !matches!(scene.background(), Background3D::Transparent);
    let mut depth = RealDepthBuffer {
        rows: vec![1.0f32; vp_w * vp_h],
    };

    // 4. Prepare draws and project every visible triangle. Geometry is
    // collected once, then rasterized in screen-space rows: projection is
    // cheap, and the pixel loop is what dominates a full-screen terrain frame.
    let mut prepared: Vec<PreparedDraw> = Vec::new();
    let mut triangles: Vec<ScreenTriangle> = Vec::new();

    for mesh in &scene.meshes {
        let buffers = match &mesh.geometry {
            Geometry3D::Box {
                width,
                height,
                depth,
            } => generate_box(*width, *height, *depth),
            Geometry3D::Sphere {
                radius,
                width_segments,
                height_segments,
            } => generate_sphere(*radius, *width_segments, *height_segments),
            Geometry3D::Plane { width, height } => generate_plane(*width, *height, 1, 1),
            Geometry3D::Cylinder {
                radius_top,
                radius_bottom,
                height,
                radial_segments,
            } => generate_cylinder(*radius_top, *radius_bottom, *height, *radial_segments),
            Geometry3D::Custom { vertices, indices } => generate_custom(vertices, indices),
            Geometry3D::CustomTextured { vertices, indices } => {
                generate_custom_textured(vertices, indices)
            }
        };

        let t = Vec3::new(
            mesh.transform.position[0],
            mesh.transform.position[1],
            mesh.transform.position[2],
        );
        let r = Vec3::new(
            mesh.transform.rotation[0],
            mesh.transform.rotation[1],
            mesh.transform.rotation[2],
        );
        let scale = Vec3::new(
            mesh.transform.scale[0],
            mesh.transform.scale[1],
            mesh.transform.scale[2],
        );

        let model_mat = Mat4::from_trs(t, r, scale);
        let normal_mat = model_mat.inverse().unwrap_or(Mat4::IDENTITY).transpose();
        let view_model = view_mat.multiply(&model_mat);

        let base_color = match &mesh.material {
            Material3D::Standard { color, .. } => *color,
            Material3D::Physical { color, .. } => *color,
            Material3D::Basic { color } => *color,
            Material3D::Shader { .. } => Color::rgba(180, 180, 220, 255),
            Material3D::Textured(material) => material.tint,
            Material3D::TexturedBatch(_) => Color::rgba(255, 255, 255, 255),
        };

        // One draw for an untextured or single-texture mesh, one per index
        // range for a batch.
        struct DrawRange<'a> {
            material: Option<&'a TexturedMaterial3D>,
            start: usize,
            end: usize,
            color: Color,
        }
        let mut draw_ranges: Vec<DrawRange> = Vec::new();
        match &mesh.material {
            Material3D::TexturedBatch(batch) => {
                for draw in &batch.draws {
                    let start = draw.index_start as usize;
                    let end = (start + draw.index_count as usize).min(buffers.indices.len());
                    draw_ranges.push(DrawRange {
                        material: Some(&draw.material),
                        start,
                        end,
                        color: draw.material.tint,
                    });
                }
            }
            Material3D::Textured(material) => draw_ranges.push(DrawRange {
                material: Some(material),
                start: 0,
                end: buffers.indices.len(),
                color: material.tint,
            }),
            _ => draw_ranges.push(DrawRange {
                material: None,
                start: 0,
                end: buffers.indices.len(),
                color: base_color,
            }),
        }

        // Transform every vertex into view space first: that is where the
        // near-plane clipping runs, so `w` never has to be trusted here.
        let mut view_vertices = Vec::with_capacity(buffers.vertices.len());
        for v in &buffers.vertices {
            let position = view_model.transform_point(v.position);
            let norm = normal_mat.transform_vector(v.normal).normalize();
            view_vertices.push(ClipVertex {
                position,
                uv: v.uv,
                world_normal: norm,
            });
        }

        for draw in &draw_ranges {
            if draw.start >= draw.end {
                continue;
            }
            let draw_index = prepared.len();
            prepared.push(PreparedDraw::new(draw.material, textures, draw.color));
            for tri in buffers.indices[draw.start..draw.end].chunks_exact(3) {
                let polygon = [
                    view_vertices[tri[0] as usize],
                    view_vertices[tri[1] as usize],
                    view_vertices[tri[2] as usize],
                ];
                let clipped = clip_polygon_near(&polygon, near_plane.max(1e-3));
                if clipped.len() < 3 {
                    continue;
                }
                for fan in 1..clipped.len() - 1 {
                    project_screen_triangle(
                        &clipped[0],
                        &clipped[fan],
                        &clipped[fan + 1],
                        &projection,
                        viewport,
                        draw_index,
                        &mut triangles,
                    );
                }
            }
        }
    }

    rasterize_geometry_parallel(
        frame_buffer,
        viewport,
        clip,
        &mut depth,
        background_filled,
        &triangles,
        &prepared,
        ambient_color,
        ambient_intensity,
        dir_light_color,
        dir_light_dir,
        dir_light_intensity,
        vp_w,
        vp_h,
    );

    // 4.5. Cloud shells pass: translucent atmospheric shells drawn over geometry
    // when coverage and opacity are nonzero.
    for shell in scene.cloud_shells() {
        if shell.effective_opacity() > 0.0 {
            render_cloud_shell(frame_buffer, viewport, clip, &depth.rows, scene, shell);
        }
    }

    // 5. Overlay pass: 2D primitives projected with the same camera basis,
    // drawn after depth-tested geometry.
    if let Some(overlay) = scene.overlay() {
        if !overlay.is_empty() {
            let frame = overlay_frame(scene, viewport);
            if let Some(rasterizer) = crate::scene3d::overlay_text_rasterizer() {
                overlay.render_with(frame_buffer, viewport, &frame, rasterizer);
            } else {
                overlay.render_geometry_only(frame_buffer, viewport, &frame);
            }
        }
    }
}

/// Uses the scene's declared up vector when it is usable, otherwise falls back
/// to an axis that is not parallel to the view direction.
fn camera_up_hint(scene: &Scene3D, eye: Vec3, target: Vec3) -> Vec3 {
    let forward = (target - eye).normalize();
    if let Some(up) = scene.camera_up() {
        let hint = Vec3::new(up[0] as f32, up[1] as f32, up[2] as f32);
        if hint.length() > 1e-6 && forward.cross(hint).length() > 1e-4 {
            return hint;
        }
    }
    scene_up(eye, target)
}

/// Picks an up hint that is not parallel to the view direction.
///
/// A straight-down view has no unique right vector from the default world up,
/// so the hint falls back to a second axis; without this, the view basis
/// degenerates and the near plane sits at the world origin instead of the eye.
fn scene_up(eye: Vec3, target: Vec3) -> Vec3 {
    let forward = (target - eye).normalize();
    if forward.cross(Vec3::UP).length() > 1e-4 {
        Vec3::UP
    } else if forward.cross(Vec3::new(0.0, 0.0, 1.0)).length() > 1e-4 {
        Vec3::new(0.0, 0.0, 1.0)
    } else {
        Vec3::new(1.0, 0.0, 0.0)
    }
}

/// Writes a fill colour into the viewport without alpha blending.
fn fill_viewport(frame_buffer: &mut FrameBuffer, viewport: Rect, colour: impl Fn(usize) -> Color) {
    let width = frame_buffer.width;
    let x0 = viewport.x.max(0.0) as usize;
    let y0 = viewport.y.max(0.0) as usize;
    let x1 = (viewport.max_x().max(0.0) as usize).min(width);
    let y1 = (viewport.max_y().max(0.0) as usize).min(frame_buffer.height);
    for y in y0..y1 {
        let color = colour(y - y0);
        let (r, g, b, a) = color.to_rgba8();
        let row_start = (y * width + x0) * 4;
        let row_end = (y * width + x1) * 4;
        for chunk in frame_buffer.pixels[row_start..row_end].chunks_exact_mut(4) {
            chunk[0] = r;
            chunk[1] = g;
            chunk[2] = b;
            chunk[3] = a;
        }
    }
}

/// Builds the f64 overlay frame that shares the scene camera's eye, target, and
/// field of view, so overlay anchors land on the geometry they annotate.
///
/// This is the same frame the overlay pass rasterizes with; callers that need
/// to project their own anchors should use it rather than rebuilding a camera.
pub fn overlay_frame(scene: &Scene3D, viewport: Rect) -> crate::camera64::RenderFrame64 {
    use crate::camera64::{Camera64, DVec3, RenderFrame64};
    let camera = match &scene.camera {
        Camera3D::Perspective {
            fov_horizontal_deg,
            near,
            far,
            position,
            target,
        } => Camera64 {
            eye: DVec3::new(position[0] as f64, position[1] as f64, position[2] as f64),
            target: DVec3::new(target[0] as f64, target[1] as f64, target[2] as f64),
            up: scene
                .camera_up()
                .map(|u| DVec3::new(u[0], u[1], u[2]))
                .unwrap_or(DVec3::UP),
            fov_horizontal_deg: *fov_horizontal_deg as f64,
            near: *near as f64,
            far: *far as f64,
        },
        Camera3D::Orthographic {
            near,
            far,
            position,
            target,
            ..
        } => Camera64 {
            eye: DVec3::new(position[0] as f64, position[1] as f64, position[2] as f64),
            target: DVec3::new(target[0] as f64, target[1] as f64, target[2] as f64),
            up: scene
                .camera_up()
                .map(|u| DVec3::new(u[0], u[1], u[2]))
                .unwrap_or(DVec3::UP),
            fov_horizontal_deg: 60.0,
            near: *near as f64,
            far: *far as f64,
        },
    };
    RenderFrame64::from_camera(&camera, viewport.width as f64, viewport.height as f64)
}

/// Evaluates the GPU Relative-To-Eye (RTE) double-single vertex shader transformation in software.
///
/// Computes `(pos_high - eye_high) + (pos_low - eye_low)` and projects via `view_proj_rel`.
pub fn evaluate_gpu_rte_vertex(
    pos_high: [f32; 3],
    pos_low: [f32; 3],
    eye_high: [f32; 3],
    eye_low: [f32; 3],
    view_proj_rel: &Mat4,
) -> Vec4 {
    let rel_x = (pos_high[0] - eye_high[0]) + (pos_low[0] - eye_low[0]);
    let rel_y = (pos_high[1] - eye_high[1]) + (pos_low[1] - eye_low[1]);
    let rel_z = (pos_high[2] - eye_high[2]) + (pos_low[2] - eye_low[2]);
    view_proj_rel.transform_vec4(Vec4::from_vec3(Vec3::new(rel_x, rel_y, rel_z), 1.0))
}
