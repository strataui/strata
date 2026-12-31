use super::FrameBuffer;
use crate::compositor::{DisplayList, DrawCommand};
use strata_layout::Rect;
use strata_style::types::{BlendMode, Color};

impl FrameBuffer {
    /// Convenience alias for execute_display_list.
    pub fn render_display_list(&mut self, list: &DisplayList) {
        self.execute_display_list(list);
    }

    /// Executes an entire DisplayList onto this FrameBuffer.
    pub fn execute_display_list(&mut self, list: &DisplayList) {
        let full_bounds = Rect::new(0.0, 0.0, self.width as f32, self.height as f32);
        self.execute_display_list_damaged(list, full_bounds);
    }

    /// Executes a display list scissored strictly to the clustered damage regions tracked by the DamageTracker.
    pub fn rasterize_damaged(
        &mut self,
        list: &DisplayList,
        damage: &crate::compositor::DamageTracker,
    ) {
        let clusters = damage.cluster_damage_rects();
        if clusters.is_empty() {
            return;
        }

        for damage_rect in clusters {
            self.execute_display_list_damaged(list, damage_rect);
        }
    }

    /// Executes drawing commands strictly scissored to the specified damage rectangle.
    /// Commands that do not intersect damage are skipped in O(1).
    pub fn execute_display_list_damaged(&mut self, list: &DisplayList, damage: Rect) {
        if damage.width <= 0.0 || damage.height <= 0.0 {
            return;
        }

        let mut clip_stack: Vec<Rect> = Vec::new();
        let mut transform_stack: Vec<strata_primitives::geom::Matrix4x4> = Vec::new();
        let mut filter_stack: Vec<(Rect, strata_style::effects::BackdropFilter)> = Vec::new();
        let mut layer_stack: Vec<LayerState> = Vec::new();
        let mut layer_pool: Vec<FrameBuffer> = Vec::new();

        let alloc_layer = |pool: &mut Vec<FrameBuffer>, w: usize, h: usize| -> FrameBuffer {
            if let Some(pos) = pool.iter().position(|b| b.width == w && b.height == h) {
                let mut fb = pool.swap_remove(pos);
                fb.pixels.fill(0);
                fb.clip_mask_stack.clear();
                fb
            } else {
                FrameBuffer::new(w, h)
            }
        };
        let layer_rect_for = |clip_stack: &[Rect], damage: Rect, fb_w: usize, fb_h: usize| -> (isize, isize, usize, usize) {
            let eff = match clip_stack.last() {
                Some(prev) => prev.intersect(damage),
                None => Some(damage),
            };
            let Some(r) = eff else {
                return (0, 0, 0, 0);
            };
            let x0 = (r.x.floor() as isize).clamp(0, fb_w as isize);
            let y0 = (r.y.floor() as isize).clamp(0, fb_h as isize);
            let x1 = (r.max_x().ceil() as isize).clamp(0, fb_w as isize);
            let y1 = (r.max_y().ceil() as isize).clamp(0, fb_h as isize);
            if x1 <= x0 || y1 <= y0 {
                (0, 0, 0, 0)
            } else {
                (x0, y0, (x1 - x0) as usize, (y1 - y0) as usize)
            }
        };
        let active_layer_offset = |layers: &[LayerState]| -> (isize, isize) {
            layers
                .iter()
                .rev()
                .find(|l| !l.passthrough)
                .map(|l| (l.offset_x, l.offset_y))
                .unwrap_or((0, 0))
        };
        let pop_and_composite = |layers: &mut Vec<LayerState>,
                                 pool: &mut Vec<FrameBuffer>,
                                 root: &mut FrameBuffer,
                                 clip_stack: &[Rect],
                                 damage: Rect| {
            let Some(popped) = layers.pop() else {
                return;
            };
            if popped.passthrough {
                return;
            }
            if popped.buffer.width > 0 && popped.buffer.height > 0 {
                let effective_clip = match clip_stack.last() {
                    Some(prev) => prev.intersect(damage),
                    None => Some(damage),
                };
                if let Some(top_idx) = layers.iter().rposition(|l| !l.passthrough) {
                    let (dst_ox, dst_oy) = (layers[top_idx].offset_x, layers[top_idx].offset_y);
                    composite_layer_offset(
                        &mut layers[top_idx].buffer,
                        dst_ox,
                        dst_oy,
                        &popped.buffer,
                        popped.offset_x,
                        popped.offset_y,
                        popped.opacity,
                        popped.blend_mode,
                        effective_clip,
                    );
                } else {
                    composite_layer_offset(
                        root,
                        0,
                        0,
                        &popped.buffer,
                        popped.offset_x,
                        popped.offset_y,
                        popped.opacity,
                        popped.blend_mode,
                        effective_clip,
                    );
                }
                if pool.len() < 8 {
                    pool.push(popped.buffer);
                }
            }
        };

        for cmd in list.commands() {
            // 1. Process state stack push/pop operations
            match cmd {
                DrawCommand::PushClip { bounds, .. } => {
                    let combined = match clip_stack.last() {
                        Some(prev) => prev
                            .intersect(*bounds)
                            .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0)),
                        None => *bounds,
                    };
                    clip_stack.push(combined);
                    continue;
                }
                DrawCommand::PopClip => {
                    clip_stack.pop();
                    continue;
                }
                DrawCommand::PushTransform { matrix } => {
                    let combined = match transform_stack.last() {
                        Some(prev) => prev.multiply(matrix),
                        None => *matrix,
                    };
                    transform_stack.push(combined);
                    continue;
                }
                DrawCommand::PopTransform => {
                    transform_stack.pop();
                    continue;
                }
                DrawCommand::PushFilter { bounds, filter } => {
                    filter_stack.push((*bounds, filter.clone()));
                    continue;
                }
                DrawCommand::PopFilter => {
                    if let Some((bounds, filter)) = filter_stack.pop() {
                        let active_matrix = transform_stack.last();
                        let tb = if let Some(mat) = active_matrix {
                            if !mat.is_identity() {
                                let (x, y, w, h) = mat.transform_bounds(
                                    bounds.x,
                                    bounds.y,
                                    bounds.width,
                                    bounds.height,
                                );
                                Rect::new(x, y, w, h)
                            } else {
                                bounds
                            }
                        } else {
                            bounds
                        };
                        let (lox, loy) = active_layer_offset(&layer_stack);
                        let local_tb = Rect::new(tb.x - lox as f32, tb.y - loy as f32, tb.width, tb.height);
                        let target = match layer_stack.iter_mut().rev().find(|l| !l.passthrough) {
                            Some(top) => &mut top.buffer,
                            None => &mut *self,
                        };
                        target.apply_filter(local_tb, &filter);
                    }
                    continue;
                }
                DrawCommand::PushBackdropFilter {
                    bounds,
                    radius,
                    filter,
                } => {
                    if !filter.is_empty() && bounds.width > 0.0 && bounds.height > 0.0 {
                        let tb = if let Some(mat) = transform_stack.last() {
                            if *mat != strata_primitives::geom::Matrix4x4::identity() {
                                let (x, y, w, h) = mat.transform_bounds(
                                    bounds.x,
                                    bounds.y,
                                    bounds.width,
                                    bounds.height,
                                );
                                Rect::new(x, y, w, h)
                            } else {
                                *bounds
                            }
                        } else {
                            *bounds
                        };
                        let effective_clip = match clip_stack.last() {
                            Some(prev) => prev.intersect(damage),
                            None => Some(damage),
                        };
                        if let Some(clip_r) = effective_clip {
                            let (lox, loy) = active_layer_offset(&layer_stack);
                            let local_tb = Rect::new(tb.x - lox as f32, tb.y - loy as f32, tb.width, tb.height);
                            let local_clip = Rect::new(
                                clip_r.x - lox as f32,
                                clip_r.y - loy as f32,
                                clip_r.width,
                                clip_r.height,
                            );
                            let target = match layer_stack.iter_mut().rev().find(|l| !l.passthrough) {
                                Some(top) => &mut top.buffer,
                                None => &mut *self,
                            };
                            target.apply_backdrop_filter(local_tb, *radius, filter, Some(local_clip));
                        }
                    }
                    continue;
                }
                DrawCommand::PopBackdropFilter => {
                    continue;
                }
                DrawCommand::PushOpacity { alpha } => {
                    if *alpha >= 0.999 {
                        layer_stack.push(LayerState {
                            buffer: FrameBuffer::new(0, 0),
                            opacity: 1.0,
                            blend_mode: BlendMode::Normal,
                            offset_x: 0,
                            offset_y: 0,
                            passthrough: true,
                        });
                    } else {
                        let (lx0, ly0, lw, lh) =
                            layer_rect_for(&clip_stack, damage, self.width, self.height);
                        let buffer = if lw == 0 || lh == 0 {
                            FrameBuffer::new(0, 0)
                        } else {
                            alloc_layer(&mut layer_pool, lw, lh)
                        };
                        layer_stack.push(LayerState {
                            buffer,
                            opacity: *alpha,
                            blend_mode: BlendMode::Normal,
                            offset_x: lx0,
                            offset_y: ly0,
                            passthrough: false,
                        });
                    }
                    continue;
                }
                DrawCommand::PopOpacity => {
                    pop_and_composite(&mut layer_stack, &mut layer_pool, self, &clip_stack, damage);
                    continue;
                }
                DrawCommand::PushBlendMode { mode } => {
                    let (lx0, ly0, lw, lh) =
                        layer_rect_for(&clip_stack, damage, self.width, self.height);
                    let buffer = if lw == 0 || lh == 0 {
                        FrameBuffer::new(0, 0)
                    } else {
                        alloc_layer(&mut layer_pool, lw, lh)
                    };
                    layer_stack.push(LayerState {
                        buffer,
                        opacity: 1.0,
                        blend_mode: *mode,
                        offset_x: lx0,
                        offset_y: ly0,
                        passthrough: false,
                    });
                    continue;
                }
                DrawCommand::PopBlendMode => {
                    pop_and_composite(&mut layer_stack, &mut layer_pool, self, &clip_stack, damage);
                    continue;
                }
                DrawCommand::PushIsolation { .. } => {
                    let (lx0, ly0, lw, lh) =
                        layer_rect_for(&clip_stack, damage, self.width, self.height);
                    let buffer = if lw == 0 || lh == 0 {
                        FrameBuffer::new(0, 0)
                    } else {
                        alloc_layer(&mut layer_pool, lw, lh)
                    };
                    layer_stack.push(LayerState {
                        buffer,
                        opacity: 1.0,
                        blend_mode: BlendMode::Normal,
                        offset_x: lx0,
                        offset_y: ly0,
                        passthrough: false,
                    });
                    continue;
                }
                DrawCommand::PopIsolation => {
                    pop_and_composite(&mut layer_stack, &mut layer_pool, self, &clip_stack, damage);
                    continue;
                }
                DrawCommand::PushClipPath { bounds, clip_path } => {
                    let active_matrix = transform_stack.last();
                    let tb = if let Some(mat) = active_matrix {
                        if !mat.is_identity() {
                            let (x, y, w, h) = mat.transform_bounds(
                                bounds.x,
                                bounds.y,
                                bounds.width,
                                bounds.height,
                            );
                            Rect::new(x, y, w, h)
                        } else {
                            *bounds
                        }
                    } else {
                        *bounds
                    };
                    let (lox, loy) = active_layer_offset(&layer_stack);
                    let local_tb = Rect::new(tb.x - lox as f32, tb.y - loy as f32, tb.width, tb.height);
                    let target = match layer_stack.iter_mut().rev().find(|l| !l.passthrough) {
                        Some(top) => &mut top.buffer,
                        None => &mut *self,
                    };
                    target.push_clip_path(local_tb, clip_path);
                    continue;
                }
                DrawCommand::PopClipPath => {
                    let target = match layer_stack.iter_mut().rev().find(|l| !l.passthrough) {
                        Some(top) => &mut top.buffer,
                        None => &mut *self,
                    };
                    target.pop_clip_path();
                    continue;
                }
                _ => {}
            }

            // 2. Compute effective damage / clip rectangle
            let world_clip = match clip_stack.last() {
                Some(prev) => match prev.intersect(damage) {
                    Some(c) => c,
                    None => continue,
                },
                None => damage,
            };

            let active_matrix = transform_stack.last();
            let world_transform_rect = |r: Rect| -> Rect {
                if let Some(mat) = active_matrix {
                    if !mat.is_identity() {
                        let (x, y, w, h) = mat.transform_bounds(r.x, r.y, r.width, r.height);
                        return Rect::new(x, y, w, h);
                    }
                }
                r
            };

            // 3. Skip drawing commands whose bounds do not intersect effective clip
            let transformed_cmd_bounds = cmd.bounds().map(world_transform_rect);
            if let Some(cmd_bounds) = transformed_cmd_bounds {
                if cmd_bounds.intersect(world_clip).is_none() {
                    continue;
                }
            }

            // Translate into active offscreen layer's local coordinate space (if any).
            let (lox_i, loy_i) = active_layer_offset(&layer_stack);
            let (lox, loy) = (lox_i as f32, loy_i as f32);
            let effective_clip = Rect::new(
                world_clip.x - lox,
                world_clip.y - loy,
                world_clip.width,
                world_clip.height,
            );
            let transform_rect_fn = |r: Rect| -> Rect {
                let tr = world_transform_rect(r);
                Rect::new(tr.x - lox, tr.y - loy, tr.width, tr.height)
            };

            // 4. Dispatch drawing commands to target
            let target = match layer_stack.iter_mut().rev().find(|l| !l.passthrough) {
                Some(top) => {
                    if top.buffer.width == 0 || top.buffer.height == 0 {
                        continue;
                    }
                    &mut top.buffer
                }
                None => &mut *self,
            };

            match cmd {
                DrawCommand::DrawRect { bounds, color } => {
                    target.draw_rect(transform_rect_fn(*bounds), *color, Some(effective_clip));
                }
                DrawCommand::DrawRoundedRect {
                    bounds,
                    color,
                    border_radius,
                    border_width,
                    border_color,
                } => {
                    target.draw_rounded_rect(
                        transform_rect_fn(*bounds),
                        *color,
                        border_radius.top_left,
                        border_width.top,
                        *border_color,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawShadow { bounds, shadow, .. } => {
                    target.draw_shadow(transform_rect_fn(*bounds), shadow, Some(effective_clip));
                }
                DrawCommand::DrawBorder {
                    bounds,
                    widths,
                    color,
                    border_radius,
                    ..
                } => {
                    target.draw_rounded_rect(
                        transform_rect_fn(*bounds),
                        Color::TRANSPARENT,
                        border_radius.top_left,
                        widths.top,
                        Some(*color),
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawText {
                    origin,
                    bounds_width,
                    bounds_height,
                    text_align,
                    text,
                    font_size,
                    line_height,
                    color,
                    is_monospace,
                    font_family,
                    ..
                } => {
                    let scale = (*font_size / 16.0).max(0.65);
                    let mono = *is_monospace || *font_family == strata_primitives::AtomId::FONT_MONO;
                    let char_w = 8.0 * scale;
                    let step_y = crate::compositor::effective_draw_text_line_height(
                        *font_size,
                        *line_height,
                    );
                    let (lines, start_y_off) = crate::compositor::layout_draw_text_lines(
                        text,
                        *bounds_width,
                        *bounds_height,
                        *font_size,
                        *line_height,
                        *text_align,
                        |ch| {
                            if mono {
                                char_w
                            } else {
                                crate::font::proportional_glyph_advance(ch, scale)
                            }
                        },
                    );
                    for (line_idx, (line_ox, line_str)) in lines.into_iter().enumerate() {
                        let lx = origin.0 + line_ox;
                        let ly = origin.1 + start_y_off + line_idx as f32 * step_y;
                        let (ox, oy) = if let Some(m) = active_matrix {
                            m.transform_point(lx, ly)
                        } else {
                            (lx, ly)
                        };
                        let local_ox = ox - lox;
                        let local_oy = oy - loy;
                        if local_oy + step_y < effective_clip.y
                            || local_oy > effective_clip.max_y()
                        {
                            continue;
                        }
                        target.draw_text_with_spacing(
                            (local_ox, local_oy),
                            line_str,
                            *font_size,
                            *color,
                            Some(effective_clip),
                            mono,
                        );
                    }
                }
                DrawCommand::DrawViewport3D { bounds, scene } => {
                    crate::rasterizer3d::render_scene_3d_with_textures(
                        target,
                        transform_rect_fn(*bounds),
                        scene,
                        Some(effective_clip),
                        scene.textures_deref(),
                    );
                }
                DrawCommand::DrawCanvas2D { bounds, commands } => {
                    let tb = transform_rect_fn(*bounds);
                    crate::canvas2d::rasterize_canvas_commands(
                        target,
                        commands,
                        tb.x,
                        tb.y,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawGpuSurface { bounds, callback } => {
                    let tb = transform_rect_fn(*bounds);
                    if tb.width > 0.0 && tb.height > 0.0 {
                        let mut ctx = crate::custom_shader::GpuRenderContext::new(tb, 0.0, 0);
                        callback.invoke(&mut ctx);
                    }
                }
                DrawCommand::DrawTextFragments { fragments } => {
                    for frag in fragments {
                        if !frag.text.is_empty() {
                            let fb = transform_rect_fn(frag.bounds);
                            target.draw_text(
                                (fb.x, fb.y),
                                &frag.text,
                                frag.style.font_size,
                                frag.style.color,
                                Some(effective_clip),
                            );
                        }
                    }
                }
                DrawCommand::DrawInsetShadow { bounds, shadow, .. } => {
                    target.draw_shadow(transform_rect_fn(*bounds), shadow, Some(effective_clip));
                }
                DrawCommand::DrawLinearGradient {
                    bounds,
                    angle_deg,
                    stops,
                    border_radius,
                } => {
                    target.draw_linear_gradient(
                        transform_rect_fn(*bounds),
                        *angle_deg,
                        stops,
                        border_radius.top_left,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawRadialGradient {
                    bounds,
                    center,
                    stops,
                    border_radius,
                } => {
                    target.draw_radial_gradient(
                        transform_rect_fn(*bounds),
                        *center,
                        stops,
                        border_radius.top_left,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawImage {
                    bounds,
                    image,
                    object_fit,
                } => {
                    target.draw_image_with_fit(
                        transform_rect_fn(*bounds),
                        image,
                        *object_fit,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawSvgPath {
                    bounds,
                    path_data,
                    stroke_color,
                    fill_color,
                    fill_gradient,
                    stroke_gradient,
                    stroke_width,
                    stroke_linecap,
                    stroke_linejoin,
                    stroke_dasharray,
                    fill_rule,
                    view_box,
                } => {
                    target.draw_svg_path_with_gradients(
                        transform_rect_fn(*bounds),
                        path_data,
                        *stroke_color,
                        *fill_color,
                        fill_gradient.as_ref(),
                        stroke_gradient.as_ref(),
                        *stroke_width,
                        *stroke_linecap,
                        *stroke_linejoin,
                        stroke_dasharray,
                        *fill_rule,
                        *view_box,
                        Some(effective_clip),
                    );
                }
                DrawCommand::DrawGpuPath {
                    bounds,
                    path,
                    stroke,
                    fill_color,
                    stroke_color,
                    transform,
                } => {
                    let mut combined_transform = *transform;
                    if let Some(m) = active_matrix {
                        combined_transform = Some(match combined_transform {
                            Some(t) => m.multiply(&t),
                            None => *m,
                        });
                    }
                    target.draw_gpu_path(
                        transform_rect_fn(*bounds),
                        path,
                        *stroke,
                        *fill_color,
                        *stroke_color,
                        combined_transform,
                        Some(effective_clip),
                    );
                }
                _ => {}
            }
        }

        // Flush any remaining active layers
        while !layer_stack.is_empty() {
            pop_and_composite(&mut layer_stack, &mut layer_pool, self, &clip_stack, damage);
        }
    }
}

struct LayerState {
    buffer: FrameBuffer,
    opacity: f32,
    blend_mode: BlendMode,
    offset_x: isize,
    offset_y: isize,
    passthrough: bool,
}

#[allow(clippy::too_many_arguments)]
fn composite_layer_offset(
    dst: &mut FrameBuffer,
    dst_off_x: isize,
    dst_off_y: isize,
    src: &FrameBuffer,
    src_off_x: isize,
    src_off_y: isize,
    opacity: f32,
    blend_mode: BlendMode,
    world_clip: Option<Rect>,
) {
    if opacity <= 0.0 || src.width == 0 || src.height == 0 || dst.width == 0 || dst.height == 0 {
        return;
    }
    let opacity = opacity.clamp(0.0, 1.0);
    let mut x0 = src_off_x.max(dst_off_x);
    let mut y0 = src_off_y.max(dst_off_y);
    let mut x1 = (src_off_x + src.width as isize).min(dst_off_x + dst.width as isize);
    let mut y1 = (src_off_y + src.height as isize).min(dst_off_y + dst.height as isize);
    if let Some(c) = world_clip {
        x0 = x0.max(c.x.floor() as isize);
        y0 = y0.max(c.y.floor() as isize);
        x1 = x1.min(c.max_x().ceil() as isize);
        y1 = y1.min(c.max_y().ceil() as isize);
    }
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let has_mask = dst.clip_mask_stack.last();
    for wy in y0..y1 {
        let sy = (wy - src_off_y) as usize;
        let dy = (wy - dst_off_y) as usize;
        let src_row = sy * src.width;
        let dst_row = dy * dst.width;
        for wx in x0..x1 {
            let sx = (wx - src_off_x) as usize;
            let src_idx = (src_row + sx) * 4;
            let src_raw_a = src.pixels[src_idx + 3] as f32 / 255.0;
            if src_raw_a <= 0.001 {
                continue;
            }

            let dx = (wx - dst_off_x) as usize;
            let clip_cov = if let Some(mask) = has_mask {
                mask[dst_row + dx] as f32 / 255.0
            } else {
                1.0
            };
            if clip_cov <= 0.001 {
                continue;
            }

            let cs_r = src.pixels[src_idx] as f32 / 255.0;
            let cs_g = src.pixels[src_idx + 1] as f32 / 255.0;
            let cs_b = src.pixels[src_idx + 2] as f32 / 255.0;
            let alpha_s = (src_raw_a * opacity * clip_cov).clamp(0.0, 1.0);

            let dst_idx = (dst_row + dx) * 4;
            let cb_r = dst.pixels[dst_idx] as f32 / 255.0;
            let cb_g = dst.pixels[dst_idx + 1] as f32 / 255.0;
            let cb_b = dst.pixels[dst_idx + 2] as f32 / 255.0;
            let alpha_b = dst.pixels[dst_idx + 3] as f32 / 255.0;

            let b_r = blend_channel(cb_r, cs_r, blend_mode);
            let b_g = blend_channel(cb_g, cs_g, blend_mode);
            let b_b = blend_channel(cb_b, cs_b, blend_mode);

            let alpha_o = alpha_s + alpha_b * (1.0 - alpha_s);
            if alpha_o > 1e-5 {
                let out_r = ((1.0 - alpha_b) * alpha_s * cs_r
                    + (1.0 - alpha_s) * alpha_b * cb_r
                    + alpha_b * alpha_s * b_r)
                    / alpha_o;
                let out_g = ((1.0 - alpha_b) * alpha_s * cs_g
                    + (1.0 - alpha_s) * alpha_b * cb_g
                    + alpha_b * alpha_s * b_g)
                    / alpha_o;
                let out_b = ((1.0 - alpha_b) * alpha_s * cs_b
                    + (1.0 - alpha_s) * alpha_b * cb_b
                    + alpha_b * alpha_s * b_b)
                    / alpha_o;

                dst.pixels[dst_idx] = (out_r.clamp(0.0, 1.0) * 255.0).round() as u8;
                dst.pixels[dst_idx + 1] = (out_g.clamp(0.0, 1.0) * 255.0).round() as u8;
                dst.pixels[dst_idx + 2] = (out_b.clamp(0.0, 1.0) * 255.0).round() as u8;
                dst.pixels[dst_idx + 3] = (alpha_o.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
}

fn blend_channel(cb: f32, cs: f32, mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Normal => cs,
        BlendMode::Multiply => cb * cs,
        BlendMode::Screen => cb + cs - cb * cs,
        BlendMode::Darken => cb.min(cs),
        BlendMode::Lighten => cb.max(cs),
        BlendMode::Difference => (cb - cs).abs(),
        BlendMode::Exclusion => cb + cs - 2.0 * cb * cs,
        BlendMode::Overlay => {
            if cb <= 0.5 {
                2.0 * cb * cs
            } else {
                1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
            }
        }
        BlendMode::HardLight => {
            if cs <= 0.5 {
                2.0 * cb * cs
            } else {
                1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
            }
        }
        BlendMode::SoftLight => {
            if cs <= 0.5 {
                cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
            } else {
                let d = if cb <= 0.25 {
                    ((16.0 * cb - 12.0) * cb + 4.0) * cb
                } else {
                    cb.sqrt()
                };
                cb + (2.0 * cs - 1.0) * (d - cb)
            }
        }
        BlendMode::ColorDodge => {
            if cb == 0.0 {
                0.0
            } else if cs >= 1.0 {
                1.0
            } else {
                (cb / (1.0 - cs)).min(1.0)
            }
        }
        BlendMode::ColorBurn => {
            if cb >= 1.0 {
                1.0
            } else if cs <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - cb) / cs).min(1.0)
            }
        }
        _ => cs,
    }
}
