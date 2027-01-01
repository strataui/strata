use super::clip::{
    apply_color_opacity, rect_relation_to_clip_polys, resolve_or_push_clip_mask,
    rounded_rect_subpath, ClipContainment,
};
use super::collector::{
    GpuImageDraw, Hardware2DFrame, HardwareDrawOp, HardwareDrawOpKind, HardwareRenderItem,
};
use super::gradient::GpuGradientInstance;
use super::path_geom::{
    cached_svg_geometry, flatten_quad_subpaths, layout_cap_to_gpu, layout_join_to_gpu,
    poly_layers_bbox, subpaths_from_path_verbs, translate_polys, translate_subpaths,
};
use super::quad::GpuQuadInstance;
use super::slug_text::SlugFaceKey;
use crate::compositor::{DisplayList, DrawCommand};
use strata_layout::Rect;
use strata_style::types::Color;

pub(super) struct HardwareFrameBuilder<'a> {
    pub(super) frame: &'a mut Hardware2DFrame,
    pub(super) viewport_rect: Rect,
    pub(super) default_clip: Rect,
    pub(super) clip_stack: Vec<(Rect, bool)>,
    pub(super) poly_clip_stack: Vec<Vec<Vec<(f32, f32)>>>,
    pub(super) poly_mask_id: Option<usize>,
    pub(super) transform_stack: Vec<strata_primitives::geom::Matrix4x4>,
    pub(super) opacity_stack: Vec<f32>,
    pub(super) cur_alpha: f32,
}

impl<'a> HardwareFrameBuilder<'a> {
    #[inline]
    fn current_clip(&self) -> Option<Rect> {
        match self.clip_stack.last() {
            Some((r, _)) => r.intersect(self.default_clip),
            None => Some(self.default_clip),
        }
    }

    #[inline]
    pub(super) fn transform_rect(&self, r: Rect) -> Rect {
        if let Some(mat) = self.transform_stack.last() {
            if !mat.is_identity() {
                let (x, y, w, h) = mat.transform_bounds(r.x, r.y, r.width, r.height);
                return Rect::new(x, y, w, h);
            }
        }
        r
    }

    pub(super) fn transform_subpaths(&self, subs: Vec<Vec<(f32, f32)>>) -> Vec<Vec<(f32, f32)>> {
        if let Some(mat) = self.transform_stack.last() {
            if !mat.is_identity() {
                return subs
                    .into_iter()
                    .map(|sub| {
                        sub.into_iter()
                            .map(|(x, y)| mat.transform_point(x, y))
                            .collect()
                    })
                    .collect();
            }
        }
        subs
    }

    pub(super) fn record_op(
        &mut self,
        kind: HardwareDrawOpKind,
        start: usize,
        end: usize,
        clip_mask: Option<usize>,
        scissor_rect: Option<Rect>,
    ) {
        if end <= start {
            return;
        }
        if let Some(HardwareRenderItem::Batch(prev)) = self.frame.items.last_mut() {
            if prev.kind == kind
                && prev.clip_mask == clip_mask
                && prev.scissor_rect == scissor_rect
                && prev.end == start
            {
                prev.end = end;
                return;
            }
        }
        self.frame
            .items
            .push(HardwareRenderItem::Batch(HardwareDrawOp {
                kind,
                start,
                end,
                clip_mask,
                scissor_rect,
            }));
    }

    #[inline]
    fn scissor_for(&self, clip: Rect) -> Option<Rect> {
        if clip == self.viewport_rect {
            None
        } else {
            Some(clip)
        }
    }

    pub(super) fn push_clipped_gradient(
        &mut self,
        instance: GpuGradientInstance,
        rect: Rect,
        clip_polys: &[Vec<Vec<(f32, f32)>>],
        clip_mask_id: Option<usize>,
    ) {
        let mask = if clip_polys.is_empty() {
            None
        } else {
            match rect_relation_to_clip_polys(rect, clip_polys) {
                ClipContainment::Outside => return,
                ClipContainment::Inside => None,
                ClipContainment::Partial => clip_mask_id,
            }
        };
        let start = self.frame.gradients.len();
        self.frame.gradients.push(instance);
        let end = self.frame.gradients.len();
        self.record_op(HardwareDrawOpKind::Gradients, start, end, mask, None);
    }

    pub(super) fn push_clipped_quad(
        &mut self,
        instance: GpuQuadInstance,
        rect: Rect,
        clip_polys: &[Vec<Vec<(f32, f32)>>],
        clip_mask_id: Option<usize>,
    ) {
        let mask = if clip_polys.is_empty() {
            None
        } else {
            match rect_relation_to_clip_polys(rect, clip_polys) {
                ClipContainment::Outside => return,
                ClipContainment::Inside => None,
                ClipContainment::Partial => clip_mask_id,
            }
        };
        let start = self.frame.quads.len();
        self.frame.quads.push_with_clip(instance, mask);
        let end = self.frame.quads.len();
        self.record_op(HardwareDrawOpKind::Quads, start, end, mask, None);
    }

    pub(super) fn emit_stencil_fill(
        &mut self,
        fill_polys: Vec<Vec<(f32, f32)>>,
        fill_color: Color,
        active_clip: Rect,
        parent_clip_polys: &[Vec<Vec<(f32, f32)>>],
    ) {
        let Some(poly_bbox) = poly_layers_bbox(&fill_polys) else {
            return;
        };
        let Some(clipped_bbox) = poly_bbox.intersect(active_clip) else {
            return;
        };
        if !parent_clip_polys.is_empty()
            && rect_relation_to_clip_polys(clipped_bbox, parent_clip_polys)
                == ClipContainment::Outside
        {
            return;
        }
        let mut layers = Vec::with_capacity(parent_clip_polys.len() + 1);
        layers.extend_from_slice(parent_clip_polys);
        layers.push(fill_polys);
        let Some(mask_id) =
            resolve_or_push_clip_mask(&mut self.frame.clip_masks, Some(clipped_bbox), &layers)
        else {
            return;
        };
        let col = apply_color_opacity(fill_color, self.cur_alpha);
        let start = self.frame.quads.len();
        self.frame.quads.push_with_clip(
            GpuQuadInstance::from_rect(clipped_bbox, col, active_clip),
            Some(mask_id),
        );
        let end = self.frame.quads.len();
        self.record_op(HardwareDrawOpKind::Quads, start, end, Some(mask_id), None);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_paths_with_op(
        &mut self,
        quads: &[strata_gpu_path::QuadraticBezier],
        closed: bool,
        sw: f32,
        color: Color,
        cap: strata_gpu_path::LineCap,
        join: strata_gpu_path::LineJoin,
        miter_limit: f32,
        dashes: &[f32],
        dash_offset: f32,
        extra_flags: u32,
        active_clip: Rect,
        clip_polys: &[Vec<Vec<(f32, f32)>>],
        clip_mask_id: Option<usize>,
    ) {
        let start = self.frame.paths.len();
        let before_spans = self.frame.paths.clip_spans.len();
        let col = apply_color_opacity(color, self.cur_alpha);
        self.frame.paths.emit_subpath_strokes(
            quads,
            closed,
            sw,
            col,
            cap,
            join,
            miter_limit,
            dashes,
            dash_offset,
            extra_flags,
            Some(active_clip),
            clip_polys,
            clip_mask_id,
        );
        let end = self.frame.paths.len();
        if end <= start {
            return;
        }
        let scissor = self.scissor_for(active_clip);
        let spans = &self.frame.paths.clip_spans;
        if !spans.is_empty() {
            let scan_from = before_spans.saturating_sub(1);
            let mut local_ops: Vec<(usize, usize, Option<usize>)> = Vec::new();
            for span in &spans[scan_from..] {
                if span.end <= start || span.start >= end {
                    continue;
                }
                local_ops.push((span.start.max(start), span.end.min(end), span.clip_mask));
            }
            for (s0, s1, mask) in local_ops {
                self.record_op(HardwareDrawOpKind::Paths, s0, s1, mask, scissor);
            }
        } else {
            self.record_op(HardwareDrawOpKind::Paths, start, end, None, scissor);
        }
    }

    pub(super) fn emit_text_with_clip(
        &mut self,
        start: usize,
        end: usize,
        run_bounds: Rect,
        active_clip: Rect,
        clip_polys: &[Vec<Vec<(f32, f32)>>],
        clip_mask_id: Option<usize>,
    ) {
        if end <= start {
            return;
        }
        let mask = if clip_polys.is_empty() {
            None
        } else {
            match rect_relation_to_clip_polys(run_bounds, clip_polys) {
                ClipContainment::Outside => {
                    self.frame.text.buffer.instances.truncate(start);
                    self.frame.text.total_glyphs = self.frame.text.buffer.instances.len();
                    return;
                }
                ClipContainment::Inside => None,
                ClipContainment::Partial => clip_mask_id,
            }
        };
        let scissor = self.scissor_for(active_clip);
        self.record_op(HardwareDrawOpKind::Text, start, end, mask, scissor);
    }

    pub(super) fn compile_list(&mut self, list: &DisplayList) {
        for cmd in list.commands() {
            match cmd {
                DrawCommand::PushClip { bounds, radius } => {
                    let tb = self.transform_rect(*bounds);
                    let combined = match self.clip_stack.last() {
                        Some((prev, _)) => prev.intersect(tb).unwrap_or(Rect::zero()),
                        None => tb,
                    };
                    let has_radius = radius.top_left > 0.5
                        || radius.top_right > 0.5
                        || radius.bottom_right > 0.5
                        || radius.bottom_left > 0.5;
                    if has_radius && tb.width > 0.0 && tb.height > 0.0 {
                        self.poly_clip_stack
                            .push(vec![rounded_rect_subpath(tb, *radius)]);
                        self.poly_mask_id = resolve_or_push_clip_mask(
                            &mut self.frame.clip_masks,
                            combined.intersect(self.default_clip),
                            &self.poly_clip_stack,
                        );
                    }
                    self.clip_stack.push((combined, has_radius));
                    continue;
                }
                DrawCommand::PopClip => {
                    if let Some((_, had_poly)) = self.clip_stack.pop() {
                        if had_poly {
                            self.poly_clip_stack.pop();
                            let active = self.current_clip();
                            self.poly_mask_id = resolve_or_push_clip_mask(
                                &mut self.frame.clip_masks,
                                active,
                                &self.poly_clip_stack,
                            );
                        }
                    }
                    continue;
                }
                DrawCommand::PushTransform { matrix } => {
                    let combined = match self.transform_stack.last() {
                        Some(prev) => prev.multiply(matrix),
                        None => *matrix,
                    };
                    self.transform_stack.push(combined);
                    continue;
                }
                DrawCommand::PopTransform => {
                    self.transform_stack.pop();
                    continue;
                }
                DrawCommand::PushOpacity { alpha } => {
                    self.opacity_stack.push(self.cur_alpha);
                    self.cur_alpha = (self.cur_alpha * alpha).clamp(0.0, 1.0);
                    continue;
                }
                DrawCommand::PopOpacity => {
                    if let Some(prev) = self.opacity_stack.pop() {
                        self.cur_alpha = prev;
                    }
                    continue;
                }
                DrawCommand::DrawViewport3D { bounds, scene } => {
                    if bounds.width > 0.0 && bounds.height > 0.0 {
                        self.frame.items.push(HardwareRenderItem::Viewport3D {
                            bounds: self.transform_rect(*bounds),
                            scene: std::sync::Arc::clone(scene),
                        });
                    }
                    continue;
                }
                DrawCommand::DrawGpuSurface { bounds, callback } => {
                    if bounds.width > 0.0 && bounds.height > 0.0 {
                        self.frame.items.push(HardwareRenderItem::GpuSurface {
                            bounds: self.transform_rect(*bounds),
                            callback: callback.clone(),
                        });
                    }
                    continue;
                }
                DrawCommand::PushBackdropFilter {
                    bounds,
                    radius,
                    filter,
                } => {
                    if !filter.is_empty() && bounds.width > 0.0 && bounds.height > 0.0 {
                        if let Some(current_clip) = self.current_clip() {
                            let tr = self.transform_rect(*bounds);
                            if tr.intersect(current_clip).is_some() {
                                self.frame.items.push(HardwareRenderItem::BackdropFilter {
                                    bounds: tr,
                                    radius: *radius,
                                    filter: filter.clone(),
                                    clip_rect: current_clip,
                                });
                            }
                        }
                    }
                    continue;
                }
                DrawCommand::PopBackdropFilter => {
                    continue;
                }
                _ => {}
            }

            let Some(current_clip) = self.current_clip() else {
                continue;
            };
            if let Some(b) = cmd.bounds() {
                if self.transform_rect(b).intersect(current_clip).is_none() {
                    continue;
                }
            }

            let root_polys = if self.poly_clip_stack.is_empty() {
                Vec::new()
            } else {
                self.poly_clip_stack.clone()
            };
            let root_mask = self.poly_mask_id;
            match cmd {
                DrawCommand::DrawLinearGradient {
                    bounds,
                    angle_deg,
                    stops,
                    border_radius,
                } => {
                    let tr = self.transform_rect(*bounds);
                    if tr.width > 0.0 && tr.height > 0.0 && !stops.is_empty() {
                        let rad = angle_deg.to_radians();
                        let dx = rad.sin();
                        let dy = -rad.cos();
                        let len = (tr.width * dx.abs() + tr.height * dy.abs()).max(1e-4);
                        let cx = tr.x + tr.width * 0.5;
                        let cy = tr.y + tr.height * 0.5;
                        let last = stops.len().saturating_sub(1).max(1) as f32;
                        let raw_stops: Vec<(f32, Color)> = stops
                            .iter()
                            .enumerate()
                            .map(|(i, s)| (s.position.unwrap_or(i as f32 / last), s.color))
                            .collect();
                        if let Some(inst) = GpuGradientInstance::linear(
                            tr,
                            cx - dx * len * 0.5,
                            cy - dy * len * 0.5,
                            cx + dx * len * 0.5,
                            cy + dy * len * 0.5,
                            &raw_stops,
                            *border_radius,
                            current_clip,
                            self.cur_alpha,
                        ) {
                            self.push_clipped_gradient(inst, tr, &root_polys, root_mask);
                        }
                    }
                }
                DrawCommand::DrawRadialGradient {
                    bounds,
                    center,
                    stops,
                    border_radius,
                } => {
                    let tr = self.transform_rect(*bounds);
                    if tr.width > 0.0 && tr.height > 0.0 && !stops.is_empty() {
                        let fx = if center.0 <= 1.0 {
                            tr.x + tr.width * center.0
                        } else {
                            center.0
                        };
                        let fy = if center.1 <= 1.0 {
                            tr.y + tr.height * center.1
                        } else {
                            center.1
                        };
                        let last = stops.len().saturating_sub(1).max(1) as f32;
                        let raw_stops: Vec<(f32, Color)> = stops
                            .iter()
                            .enumerate()
                            .map(|(i, s)| (s.position.unwrap_or(i as f32 / last), s.color))
                            .collect();
                        if let Some(inst) = GpuGradientInstance::radial(
                            tr,
                            fx,
                            fy,
                            tr.width * 0.5,
                            tr.height * 0.5,
                            &raw_stops,
                            *border_radius,
                            current_clip,
                            self.cur_alpha,
                        ) {
                            self.push_clipped_gradient(inst, tr, &root_polys, root_mask);
                        }
                    }
                }
                DrawCommand::DrawRect { bounds, color } => {
                    let tr = self.transform_rect(*bounds);
                    let col = apply_color_opacity(*color, self.cur_alpha);
                    self.push_clipped_quad(
                        GpuQuadInstance::from_rect(tr, col, current_clip),
                        tr,
                        &root_polys,
                        root_mask,
                    );
                }
                DrawCommand::DrawRoundedRect {
                    bounds,
                    color,
                    border_radius,
                    border_width,
                    border_color,
                } => {
                    let tr = self.transform_rect(*bounds);
                    let col = apply_color_opacity(*color, self.cur_alpha);
                    let bcol = border_color.map(|c| apply_color_opacity(c, self.cur_alpha));
                    self.push_clipped_quad(
                        GpuQuadInstance::from_rounded_rect(
                            tr,
                            col,
                            *border_radius,
                            *border_width,
                            bcol,
                            current_clip,
                        ),
                        tr,
                        &root_polys,
                        root_mask,
                    );
                }
                DrawCommand::DrawBorder {
                    bounds,
                    widths,
                    color,
                    border_radius,
                    ..
                } => {
                    let tr = self.transform_rect(*bounds);
                    let bcol = apply_color_opacity(*color, self.cur_alpha);
                    self.push_clipped_quad(
                        GpuQuadInstance::from_rounded_rect(
                            tr,
                            Color::TRANSPARENT,
                            *border_radius,
                            *widths,
                            Some(bcol),
                            current_clip,
                        ),
                        tr,
                        &root_polys,
                        root_mask,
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
                    font_weight,
                    color,
                    is_monospace,
                    font_family,
                } => {
                    let clip_r = current_clip.x + current_clip.width;
                    let clip_b = current_clip.y + current_clip.height;
                    let line_h = crate::compositor::effective_draw_text_line_height(
                        *font_size,
                        *line_height,
                    );
                    if let (Some(bw), Some(bh)) = (*bounds_width, *bounds_height) {
                        let est = Rect::new(origin.0 - 4.0, origin.1 - 4.0, bw + 8.0, bh + 8.0);
                        if self.transform_rect(est).intersect(current_clip).is_none() {
                            continue;
                        }
                    } else if *text_align == strata_style::TextAlign::Left
                        && self.transform_stack.last().is_none_or(|m| m.is_identity())
                    {
                        if origin.0 > clip_r + 4.0
                            || origin.1 > clip_b + 4.0
                            || (!text.contains('\n')
                                && bounds_width.is_none()
                                && origin.1 + line_h < current_clip.y - 4.0)
                        {
                            continue;
                        }
                    }
                    let face = SlugFaceKey::from_style(*font_family, *font_weight, *is_monospace);
                    let col = apply_color_opacity(*color, self.cur_alpha);
                    let start = self.frame.text.buffer.instances.len();
                    let (_, run_rect) = self.frame.text.push_text_run_with_bounds(
                        text,
                        origin.0,
                        origin.1,
                        *bounds_width,
                        *bounds_height,
                        *font_size,
                        *line_height,
                        *text_align,
                        1.0,
                        col,
                        current_clip,
                        face,
                    );
                    let end = self.frame.text.buffer.instances.len();
                    self.emit_text_with_clip(
                        start,
                        end,
                        run_rect,
                        current_clip,
                        &root_polys,
                        root_mask,
                    );
                }
                DrawCommand::DrawTextFragments { fragments } => {
                    for frag in fragments {
                        let frag_padded = Rect::new(
                            frag.bounds.x - 4.0,
                            frag.bounds.y - 4.0,
                            frag.bounds.width + 8.0,
                            frag.bounds.height + 8.0,
                        );
                        if self
                            .transform_rect(frag_padded)
                            .intersect(current_clip)
                            .is_none()
                        {
                            continue;
                        }
                        let face = SlugFaceKey::from_style(
                            frag.style.font_family,
                            frag.style.font_weight,
                            frag.style.font_family == strata_primitives::AtomId::FONT_MONO,
                        );
                        let col = apply_color_opacity(frag.style.color, self.cur_alpha);
                        let start = self.frame.text.buffer.instances.len();
                        self.frame.text.push_text_run(
                            &frag.text,
                            frag.bounds.x,
                            frag.bounds.y,
                            frag.style.font_size,
                            1.0,
                            col,
                            current_clip,
                            face,
                        );
                        let end = self.frame.text.buffer.instances.len();
                        self.emit_text_with_clip(
                            start,
                            end,
                            frag.bounds,
                            current_clip,
                            &root_polys,
                            root_mask,
                        );
                    }
                }
                DrawCommand::DrawGpuPath {
                    path,
                    stroke,
                    fill_color,
                    stroke_color,
                    ..
                } => {
                    let subpaths = subpaths_from_path_verbs(&path.verbs, 0.0, 0.0, 1.0, 1.0, 0.25);
                    if let Some(fc) = fill_color {
                        let polys = flatten_quad_subpaths(&subpaths, 6);
                        self.emit_stencil_fill(polys, *fc, current_clip, &root_polys);
                    }
                    if let Some(sc) = stroke_color {
                        let sw = stroke.map(|s| s.width).unwrap_or(1.0);
                        let cap = stroke.map(|s| s.cap).unwrap_or_default();
                        let join = stroke.map(|s| s.join).unwrap_or_default();
                        let miter = stroke.map(|s| s.miter_limit).unwrap_or(4.0);
                        let even_odd = if path.fill_rule == Some(strata_gpu_path::FillRule::EvenOdd)
                        {
                            strata_gpu_path::FLAG_EVEN_ODD
                        } else {
                            0
                        };
                        for (sub, closed) in &subpaths {
                            self.emit_paths_with_op(
                                sub,
                                *closed,
                                sw,
                                *sc,
                                cap,
                                join,
                                miter,
                                &[],
                                0.0,
                                even_odd,
                                current_clip,
                                &root_polys,
                                root_mask,
                            );
                        }
                    }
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
                    let pad = (*stroke_width).max(1.0);
                    let svg_est = Rect::new(
                        bounds.x - pad,
                        bounds.y - pad,
                        bounds.width + pad * 2.0,
                        bounds.height + pad * 2.0,
                    );
                    if self
                        .transform_rect(svg_est)
                        .intersect(current_clip)
                        .is_none()
                    {
                        continue;
                    }
                    let sx = if view_box.0 > 0.0 {
                        bounds.width / view_box.0
                    } else {
                        1.0
                    };
                    let sy = if view_box.1 > 0.0 {
                        bounds.height / view_box.1
                    } else {
                        1.0
                    };
                    let avg_scale = ((sx + sy) * 0.5).max(0.001);
                    let geom = cached_svg_geometry(path_data, sx, sy);
                    let effective_fill = (*fill_color)
                        .or_else(|| fill_gradient.as_ref().and_then(|g| g.fallback_color()));
                    if let Some(fc) = effective_fill {
                        let polys = translate_polys(&geom.fill_polys, bounds.x, bounds.y);
                        self.emit_stencil_fill(polys, fc, current_clip, &root_polys);
                    }
                    let effective_stroke = (*stroke_color)
                        .or_else(|| stroke_gradient.as_ref().and_then(|g| g.fallback_color()));
                    if let Some(sc) = effective_stroke {
                        let subpaths = translate_subpaths(&geom.subpaths, bounds.x, bounds.y);
                        let sw = *stroke_width * avg_scale;
                        let cap = layout_cap_to_gpu(*stroke_linecap);
                        let join = layout_join_to_gpu(*stroke_linejoin);
                        let even_odd = if *fill_rule == strata_layout::FillRule::EvenOdd {
                            strata_gpu_path::FLAG_EVEN_ODD
                        } else {
                            0
                        };
                        let scaled_dashes: Vec<f32> =
                            stroke_dasharray.iter().map(|&d| d * avg_scale).collect();
                        for (sub, closed) in &subpaths {
                            self.emit_paths_with_op(
                                sub,
                                *closed,
                                sw,
                                sc,
                                cap,
                                join,
                                4.0,
                                &scaled_dashes,
                                0.0,
                                even_odd,
                                current_clip,
                                &root_polys,
                                root_mask,
                            );
                        }
                    }
                }
                DrawCommand::DrawImage {
                    bounds,
                    image,
                    object_fit,
                } => {
                    let tr_bounds = self.transform_rect(*bounds);
                    if tr_bounds.width <= 0.0
                        || tr_bounds.height <= 0.0
                        || image.width == 0
                        || image.height == 0
                        || image.data.is_empty()
                        || self.cur_alpha <= 0.0
                    {
                        continue;
                    }
                    let Some(container_clip) = tr_bounds.intersect(current_clip) else {
                        continue;
                    };
                    let dest_rect = crate::compositor::compute_object_fit_rect(
                        tr_bounds,
                        image.width,
                        image.height,
                        *object_fit,
                    );
                    if dest_rect.width <= 0.0 || dest_rect.height <= 0.0 {
                        continue;
                    }
                    let mask = if root_polys.is_empty() {
                        None
                    } else {
                        match rect_relation_to_clip_polys(container_clip, &root_polys) {
                            ClipContainment::Outside => continue,
                            ClipContainment::Inside => None,
                            ClipContainment::Partial => root_mask,
                        }
                    };
                    let idx = self.frame.images.len();
                    self.frame.images.push(GpuImageDraw {
                        dest_rect,
                        clip_rect: container_clip,
                        alpha: self.cur_alpha,
                        image: image.clone(),
                    });
                    self.record_op(
                        HardwareDrawOpKind::Images,
                        idx,
                        idx + 1,
                        mask,
                        Some(container_clip),
                    );
                }
                DrawCommand::DrawCanvas2D { bounds, commands } => {
                    if let Some(base_clip) = self.transform_rect(*bounds).intersect(current_clip) {
                        self.compile_canvas_commands(bounds, commands, base_clip);
                    }
                }
                _ => {}
            }
        }
    }
}
