use crate::math3d::Vec3;
use crate::rasterizer::FrameBuffer;
use crate::texture3d::{sample_bilinear_clamped, sample_texture};
use strata_layout::Rect;
use strata_style::types::Color;

use super::geometry::{PreparedDraw, ScreenTriangle, ScreenVertex};

/// Depth buffer for one frame.
pub(super) struct RealDepthBuffer {
    pub(super) rows: Vec<f32>,
}

/// Rasterizes every prepared triangle, splitting the viewport into horizontal
/// bands so all available cores work on disjoint rows.
#[allow(clippy::too_many_arguments)]
pub(super) fn rasterize_geometry_parallel(
    frame_buffer: &mut FrameBuffer,
    viewport: Rect,
    clip: Option<Rect>,
    depth: &mut RealDepthBuffer,
    translucent_over_background: bool,
    triangles: &[ScreenTriangle],
    draws: &[PreparedDraw],
    ambient_color: Color,
    ambient_intensity: f32,
    dir_light_color: Color,
    dir_light_dir: Vec3,
    dir_light_intensity: f32,
    vp_w: usize,
    vp_h: usize,
) {
    if triangles.is_empty() {
        return;
    }
    let full_width = frame_buffer.width;
    let y_origin = viewport.y.max(0.0) as usize;
    // Bands cover framebuffer rows `y_origin .. y_origin + rows`. The pixel
    // slice must start at the viewport origin, not at row zero, or a panel
    // inset in the window paints shifted upward.
    let available_rows = frame_buffer.height.saturating_sub(y_origin).min(vp_h);
    if available_rows == 0 || vp_w == 0 {
        return;
    }
    let row_bytes = full_width * 4;
    let pixel_start = (y_origin * row_bytes).min(frame_buffer.pixels.len());

    // Spawning threads costs more than it saves for a small preview widget, so
    // tiny viewports and tiny triangle lists stay serial.
    const PARALLEL_AREA: usize = 8_192;
    let area = vp_w.saturating_mul(available_rows);
    let max_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 16);
    let threads = if area < PARALLEL_AREA { 1 } else { max_threads };
    let band_rows = available_rows.div_ceil(threads).max(1);

    let pixels = &mut frame_buffer.pixels[pixel_start..];
    let depth_rows = &mut depth.rows[..available_rows * vp_w];
    std::thread::scope(|scope| {
        let mut pixel_rest = pixels;
        let mut depth_rest = depth_rows;
        let mut py_start = 0usize;
        while py_start < available_rows {
            // The last band is clamped so the pixel and depth slices always
            // describe the same rows.
            let rows = band_rows.min(available_rows - py_start);
            let pixel_split = (rows * row_bytes).min(pixel_rest.len());
            let depth_split = (rows * vp_w).min(depth_rest.len());
            let (pixel_band, pixel_tail) = pixel_rest.split_at_mut(pixel_split);
            let (depth_band, depth_tail) = depth_rest.split_at_mut(depth_split);
            pixel_rest = pixel_tail;
            depth_rest = depth_tail;

            if threads == 1 {
                rasterize_band(
                    pixel_band,
                    full_width,
                    rows,
                    depth_band,
                    viewport,
                    clip,
                    translucent_over_background,
                    triangles,
                    draws,
                    ambient_color,
                    ambient_intensity,
                    dir_light_color,
                    dir_light_dir,
                    dir_light_intensity,
                    vp_w,
                    py_start,
                );
            } else {
                scope.spawn(move || {
                    rasterize_band(
                        pixel_band,
                        full_width,
                        rows,
                        depth_band,
                        viewport,
                        clip,
                        translucent_over_background,
                        triangles,
                        draws,
                        ambient_color,
                        ambient_intensity,
                        dir_light_color,
                        dir_light_dir,
                        dir_light_intensity,
                        vp_w,
                        py_start,
                    );
                });
            }
            py_start += rows;
        }
    });
}

/// Rasterizes the triangles that intersect one row band.
#[allow(clippy::too_many_arguments)]
fn rasterize_band(
    pixels: &mut [u8],
    full_width: usize,
    rows: usize,
    depth: &mut [f32],
    viewport: Rect,
    clip: Option<Rect>,
    translucent_over_background: bool,
    triangles: &[ScreenTriangle],
    draws: &[PreparedDraw],
    ambient_color: Color,
    ambient_intensity: f32,
    dir_light_color: Color,
    dir_light_dir: Vec3,
    dir_light_intensity: f32,
    vp_w: usize,
    py_start: usize,
) {
    let band_end = py_start + rows;
    for triangle in triangles {
        let bbox_min_y = triangle
            .vertices
            .iter()
            .map(|v| v.y)
            .fold(f32::INFINITY, f32::min)
            .floor() as isize;
        let bbox_max_y = triangle
            .vertices
            .iter()
            .map(|v| v.y)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil() as isize;
        if bbox_max_y < py_start as isize || bbox_min_y >= band_end as isize {
            continue;
        }
        rasterize_screen_triangle(
            pixels,
            full_width,
            py_start,
            rows,
            depth,
            viewport,
            clip,
            translucent_over_background,
            &triangle.vertices[0],
            &triangle.vertices[1],
            &triangle.vertices[2],
            &draws[triangle.draw],
            ambient_color,
            ambient_intensity,
            dir_light_color,
            dir_light_dir,
            dir_light_intensity,
            vp_w,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn rasterize_screen_triangle(
    pixels: &mut [u8],
    full_width: usize,
    py_start: usize,
    rows: usize,
    depth: &mut [f32],
    viewport: Rect,
    clip: Option<Rect>,
    translucent_over_background: bool,
    v0: &ScreenVertex,
    v1: &ScreenVertex,
    v2: &ScreenVertex,
    draw: &PreparedDraw,
    ambient_color: Color,
    ambient_intensity: f32,
    dir_light_color: Color,
    dir_light_dir: Vec3,
    dir_light_intensity: f32,
    vp_w: usize,
) {
    let (x0, y0, z0, inv0) = (v0.x, v0.y, v0.z, v0.inv_w);
    let (x1, y1, z1, inv1) = (v1.x, v1.y, v1.z, v1.inv_w);
    let (x2, y2, z2, inv2) = (v2.x, v2.y, v2.z, v2.inv_w);

    let min_x = (x0.min(x1).min(x2).floor() as isize)
        .max(0)
        .min(vp_w as isize) as usize;
    let max_x = ((x0.max(x1).max(x2).ceil() as isize) + 1)
        .max(0)
        .min(vp_w as isize) as usize;
    let min_y = (y0.min(y1).min(y2).floor() as isize)
        .max(py_start as isize)
        .min((py_start + rows) as isize) as usize;
    let max_y = ((y0.max(y1).max(y2).ceil() as isize) + 1)
        .max(py_start as isize)
        .min((py_start + rows) as isize) as usize;

    let denom = (y1 - y2) * (x0 - x2) + (x2 - x1) * (y0 - y2);
    if denom.abs() < 1e-12 {
        return;
    }
    let inv_denom = 1.0 / denom;

    let (u0, v0_uv) = (v0.u_over_w, v0.v_over_w);
    let (u1, v1_uv) = (v1.u_over_w, v1.v_over_w);
    let (u2, v2_uv) = (v2.u_over_w, v2.v_over_w);

    let needs_light = match draw.material {
        Some(material) => material.lit,
        None => true,
    };
    let (base_r, base_g, base_b, base_a) = (draw.base[0], draw.base[1], draw.base[2], draw.base[3]);

    let dw0_dx = (y1 - y2) * inv_denom;
    let dw1_dx = (y2 - y0) * inv_denom;
    let dz_dx = dw0_dx * (z0 - z2) + dw1_dx * (z1 - z2);

    for py in min_y..max_y {
        let fy = py as f32 + 0.5;
        let fx = min_x as f32 + 0.5;
        let mut w0 = ((y1 - y2) * (fx - x2) + (x2 - x1) * (fy - y2)) * inv_denom;
        let mut w1 = ((y2 - y0) * (fx - x2) + (x0 - x2) * (fy - y2)) * inv_denom;
        let mut interp_depth = w0 * z0 + w1 * z1 + (1.0 - w0 - w1) * z2;
        let depth_row = (py - py_start) * vp_w;
        let pixel_row = (py - py_start) * full_width;

        for px in min_x..max_x {
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-6 || w1 < -1e-6 || w2 < -1e-6 {
                w0 += dw0_dx;
                w1 += dw1_dx;
                interp_depth += dz_dx;
                continue;
            }

            let depth_idx = depth_row + px;
            let (r_factor, g_factor, b_factor) = if needs_light {
                let norm = (v0.world_normal * w0 + v1.world_normal * w1 + v2.world_normal * w2)
                    .normalize();
                let n_dot_l = norm.dot(dir_light_dir).max(0.0);
                let diffuse = dir_light_intensity * n_dot_l;
                (
                    (ambient_color.r() * ambient_intensity + dir_light_color.r() * diffuse)
                        .min(1.0),
                    (ambient_color.g() * ambient_intensity + dir_light_color.g() * diffuse)
                        .min(1.0),
                    (ambient_color.b() * ambient_intensity + dir_light_color.b() * diffuse)
                        .min(1.0),
                )
            } else {
                (1.0, 1.0, 1.0)
            };

            let (r, g, b, a) = match draw.material {
                Some(_) => {
                    let sampled = match draw.texture {
                        Some(texture) => {
                            let inv = w0 * inv0 + w1 * inv1 + w2 * inv2;
                            let uv = if inv.abs() > 1e-12 {
                                (
                                    (w0 * u0 + w1 * u1 + w2 * u2) / inv,
                                    (w0 * v0_uv + w1 * v1_uv + w2 * v2_uv) / inv,
                                )
                            } else {
                                (u0, v0_uv)
                            };
                            let u = uv.0 * draw.uv_scale[0] + draw.uv_offset[0];
                            let v = uv.1 * draw.uv_scale[1] + draw.uv_offset[1];
                            if draw.fast_bilinear {
                                sample_bilinear_clamped(texture, u, v)
                            } else {
                                sample_texture(texture, (u, v))
                            }
                        }
                        None => [255, 255, 255, 255],
                    };

                    let sr = sampled[0] as f32 / 255.0 * base_r;
                    let sg = sampled[1] as f32 / 255.0 * base_g;
                    let sb = sampled[2] as f32 / 255.0 * base_b;
                    let sa = sampled[3] as f32 / 255.0 * draw.opacity;

                    let lit = draw.material.map(|m| m.lit).unwrap_or(false);
                    let (lr, lg, lb) = if lit {
                        (r_factor, g_factor, b_factor)
                    } else {
                        (1.0, 1.0, 1.0)
                    };

                    (
                        ((sr * lr) * 255.0).min(255.0) as u8,
                        ((sg * lg) * 255.0).min(255.0) as u8,
                        ((sb * lb) * 255.0).min(255.0) as u8,
                        ((sa * base_a * 255.0) + 0.5).min(255.0) as u8,
                    )
                }
                None => {
                    let r = ((base_r * r_factor) * 255.0).min(255.0) as u8;
                    let g = ((base_g * g_factor) * 255.0).min(255.0) as u8;
                    let b = ((base_b * b_factor) * 255.0).min(255.0) as u8;
                    (r, g, b, (base_a * 255.0).round() as u8)
                }
            };

            let global_x = viewport.x as usize + px;
            if global_x >= full_width {
                break;
            }
            let global_y = viewport.y as usize + py;

            let inside_clip = match clip {
                Some(c) => {
                    let gx = global_x as f32;
                    let gy = global_y as f32;
                    gx >= c.x && gx < c.max_x() && gy >= c.y && gy < c.max_y()
                }
                None => true,
            };
            if !inside_clip {
                w0 += dw0_dx;
                w1 += dw1_dx;
                interp_depth += dz_dx;
                continue;
            }

            let pixel_index = pixel_row + global_x;
            if a == 255 {
                if depth[depth_idx] > interp_depth && interp_depth >= 0.0 {
                    depth[depth_idx] = interp_depth;
                    write_opaque_band(pixels, pixel_index, r, g, b);
                }
            } else if a > 0 {
                if translucent_over_background && interp_depth < depth[depth_idx] {
                    depth[depth_idx] = depth[depth_idx].min(interp_depth);
                }
                blend_band(pixels, pixel_index, r, g, b, a);
            }

            w0 += dw0_dx;
            w1 += dw1_dx;
            interp_depth += dz_dx;
        }
    }
}

#[inline(always)]
fn write_opaque_band(pixels: &mut [u8], index: usize, r: u8, g: u8, b: u8) {
    if index * 4 + 3 >= pixels.len() {
        return;
    }
    pixels[index * 4] = r;
    pixels[index * 4 + 1] = g;
    pixels[index * 4 + 2] = b;
    pixels[index * 4 + 3] = 255;
}

/// Porter-Duff over into a band slice.
#[inline]
fn blend_band(pixels: &mut [u8], index: usize, r: u8, g: u8, b: u8, a: u8) {
    if index * 4 + 3 >= pixels.len() {
        return;
    }
    let src_a = a as f32 / 255.0;
    let dst = index * 4;
    let dst_a = pixels[dst + 3] as f32 / 255.0;
    let out_a = src_a + dst_a * (1.0 - src_a);
    if out_a <= 1e-5 {
        return;
    }
    for (offset, src) in [(0, r), (1, g), (2, b)] {
        let src_f = src as f32 / 255.0;
        let dst_f = pixels[dst + offset] as f32 / 255.0;
        let out = (src_f * src_a + dst_f * dst_a * (1.0 - src_a)) / out_a;
        pixels[dst + offset] = (out * 255.0).round() as u8;
    }
    pixels[dst + 3] = (out_a * 255.0).round() as u8;
}
