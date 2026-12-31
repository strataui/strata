use super::clip::{
    apply_color_opacity, compute_dashed_stroke_rect_segments, resolve_or_push_clip_mask,
    subpaths_are_axis_aligned_rect,
};
use super::frame_builder::HardwareFrameBuilder;
use super::gradient::GpuGradientInstance;
use super::path_geom::{
    canvas_path_verbs_to_quad_subpaths, circle_to_quads, flatten_quad_subpaths,
    layout_cap_to_gpu, layout_join_to_gpu, poly_layers_bbox,
};
use super::quad::GpuQuadInstance;
use strata_layout::Rect;
use strata_primitives::geom::EdgeInsets;
use strata_style::types::{BorderRadius, Color};

impl<'a> HardwareFrameBuilder<'a> {
    pub(super) fn compile_canvas_commands(
        &mut self,
        bounds: &Rect,
        commands: &[crate::canvas2d::CanvasCommand],
        base_clip: Rect,
    ) {
        let ox = bounds.x;
        let oy = bounds.y;
        let mut active_clip = Some(base_clip);
        let mut line_dash: Vec<f32> = Vec::new();
        let mut dash_offset: f32 = 0.0;
        let mut line_cap = strata_gpu_path::LineCap::Butt;
        let mut line_join = strata_gpu_path::LineJoin::Miter;
        let mut clip_polys = self.poly_clip_stack.clone();
        let mut clip_mask_id =
            resolve_or_push_clip_mask(&mut self.frame.clip_masks, active_clip, &clip_polys);
        #[allow(clippy::type_complexity)]
        let mut state_stack: Vec<(
            Option<Rect>,
            Vec<f32>,
            f32,
            strata_gpu_path::LineCap,
            strata_gpu_path::LineJoin,
            Vec<Vec<Vec<(f32, f32)>>>,
            Option<usize>,
        )> = Vec::new();

        for ccmd in commands {
            match ccmd {
                crate::canvas2d::CanvasCommand::Save => {
                    state_stack.push((
                        active_clip,
                        line_dash.clone(),
                        dash_offset,
                        line_cap,
                        line_join,
                        clip_polys.clone(),
                        clip_mask_id,
                    ));
                }
                crate::canvas2d::CanvasCommand::Restore => {
                    if let Some((
                        prev_clip,
                        prev_dash,
                        prev_offset,
                        prev_cap,
                        prev_join,
                        prev_polys,
                        prev_mask,
                    )) = state_stack.pop()
                    {
                        active_clip = prev_clip;
                        line_dash = prev_dash;
                        dash_offset = prev_offset;
                        line_cap = prev_cap;
                        line_join = prev_join;
                        clip_polys = prev_polys;
                        clip_mask_id = prev_mask;
                    }
                }
                crate::canvas2d::CanvasCommand::SetLineDash { segments, offset } => {
                    line_dash = segments
                        .iter()
                        .copied()
                        .filter(|d| d.is_finite() && *d >= 0.0)
                        .collect();
                    if line_dash.len() % 2 == 1 {
                        let dup = line_dash.clone();
                        line_dash.extend(dup);
                    }
                    dash_offset = if offset.is_finite() { *offset } else { 0.0 };
                }
                crate::canvas2d::CanvasCommand::SetLineCap(cap) => {
                    line_cap = layout_cap_to_gpu(*cap);
                }
                crate::canvas2d::CanvasCommand::SetLineJoin(join) => {
                    line_join = layout_join_to_gpu(*join);
                }
                crate::canvas2d::CanvasCommand::ClipPath { verbs } => {
                    let subpaths = self
                        .transform_subpaths(crate::canvas2d::flatten_canvas_verbs(verbs, ox, oy));
                    if !subpaths.is_empty() {
                        if let Some(tb) = poly_layers_bbox(&subpaths) {
                            active_clip = active_clip.and_then(|c| c.intersect(tb));
                        }
                        if !subpaths_are_axis_aligned_rect(&subpaths) {
                            clip_polys.push(subpaths);
                            clip_mask_id = resolve_or_push_clip_mask(
                                &mut self.frame.clip_masks,
                                active_clip,
                                &clip_polys,
                            );
                        }
                    }
                }
                crate::canvas2d::CanvasCommand::FillGradientRect {
                    bounds: rb,
                    x0,
                    y0,
                    x1,
                    y1,
                    stops,
                } => {
                    let Some(canvas_clip) = active_clip else {
                        continue;
                    };
                    let tr =
                        self.transform_rect(Rect::new(ox + rb.x, oy + rb.y, rb.width, rb.height));
                    if tr.intersect(canvas_clip).is_none() {
                        continue;
                    }
                    if let Some(inst) = GpuGradientInstance::linear(
                        tr,
                        ox + x0,
                        oy + y0,
                        ox + x1,
                        oy + y1,
                        stops,
                        BorderRadius::all(0.0),
                        canvas_clip,
                        self.cur_alpha,
                    ) {
                        self.push_clipped_gradient(inst, tr, &clip_polys, clip_mask_id);
                    }
                }
                crate::canvas2d::CanvasCommand::FillRect { bounds: rb, color } => {
                    let Some(canvas_clip) = active_clip else {
                        continue;
                    };
                    let tr =
                        self.transform_rect(Rect::new(ox + rb.x, oy + rb.y, rb.width, rb.height));
                    if tr.intersect(canvas_clip).is_none() {
                        continue;
                    }
                    let col = apply_color_opacity(*color, self.cur_alpha);
                    self.push_clipped_quad(
                        GpuQuadInstance::from_rect(tr, col, canvas_clip),
                        tr,
                        &clip_polys,
                        clip_mask_id,
                    );
                }
                crate::canvas2d::CanvasCommand::StrokeRect {
                    bounds: rb,
                    color,
                    line_width,
                } => {
                    let Some(canvas_clip) = active_clip else {
                        continue;
                    };
                    let r = Rect::new(ox + rb.x, oy + rb.y, rb.width, rb.height);
                    let period: f32 = line_dash.iter().copied().sum();
                    if line_cap == strata_gpu_path::LineCap::Butt
                        && line_join == strata_gpu_path::LineJoin::Miter
                    {
                        if line_dash.is_empty() || period <= 1e-4 {
                            let tr = self.transform_rect(r);
                            if tr.intersect(canvas_clip).is_some() {
                                let col = apply_color_opacity(*color, self.cur_alpha);
                                self.push_clipped_quad(
                                    GpuQuadInstance::from_rounded_rect(
                                        tr,
                                        Color::TRANSPARENT,
                                        BorderRadius::default(),
                                        EdgeInsets::all(*line_width),
                                        Some(col),
                                        canvas_clip,
                                    ),
                                    tr,
                                    &clip_polys,
                                    clip_mask_id,
                                );
                            }
                        } else {
                            let col = apply_color_opacity(*color, self.cur_alpha);
                            for seg_rect in compute_dashed_stroke_rect_segments(
                                r,
                                *line_width,
                                &line_dash,
                                dash_offset,
                            ) {
                                let t_seg = self.transform_rect(seg_rect);
                                if t_seg.intersect(canvas_clip).is_some() {
                                    self.push_clipped_quad(
                                        GpuQuadInstance::from_rect(t_seg, col, canvas_clip),
                                        t_seg,
                                        &clip_polys,
                                        clip_mask_id,
                                    );
                                }
                            }
                        }
                    } else {
                        let p0 = strata_gpu_path::Point2D::new(r.x, r.y);
                        let p1 = strata_gpu_path::Point2D::new(r.x + r.width, r.y);
                        let p2 = strata_gpu_path::Point2D::new(r.x + r.width, r.y + r.height);
                        let p3 = strata_gpu_path::Point2D::new(r.x, r.y + r.height);
                        let rect_quads = [
                            strata_gpu_path::QuadraticBezier::new(p0, p0.lerp(p1, 0.5), p1),
                            strata_gpu_path::QuadraticBezier::new(p1, p1.lerp(p2, 0.5), p2),
                            strata_gpu_path::QuadraticBezier::new(p2, p2.lerp(p3, 0.5), p3),
                            strata_gpu_path::QuadraticBezier::new(p3, p3.lerp(p0, 0.5), p0),
                        ];
                        self.emit_paths_with_op(
                            &rect_quads,
                            true,
                            *line_width,
                            *color,
                            line_cap,
                            line_join,
                            10.0,
                            &line_dash,
                            dash_offset,
                            0,
                            canvas_clip,
                            &clip_polys,
                            clip_mask_id,
                        );
                    }
                }
                crate::canvas2d::CanvasCommand::DrawLine {
                    p0,
                    p1,
                    color,
                    line_width,
                } => {
                    let Some(canvas_clip) = active_clip else {
                        continue;
                    };
                    let a = strata_gpu_path::Point2D::new(ox + p0.0, oy + p0.1);
                    let b = strata_gpu_path::Point2D::new(ox + p1.0, oy + p1.1);
                    let q = strata_gpu_path::QuadraticBezier::new(a, a.lerp(b, 0.5), b);
                    self.emit_paths_with_op(
                        &[q],
                        false,
                        *line_width,
                        *color,
                        line_cap,
                        line_join,
                        10.0,
                        &line_dash,
                        dash_offset,
                        0,
                        canvas_clip,
                        &clip_polys,
                        clip_mask_id,
                    );
                }
                crate::canvas2d::CanvasCommand::DrawCircle {
                    center,
                    radius,
                    fill_color,
                    stroke_color,
                    line_width,
                } => {
                    let Some(canvas_clip) = active_clip else {
                        continue;
                    };
                    let circle_quads = circle_to_quads(ox + center.0, oy + center.1, *radius);
                    if let Some(fc) = fill_color {
                        let polys = flatten_quad_subpaths(&[(circle_quads.clone(), true)], 4);
                        self.emit_stencil_fill(polys, *fc, canvas_clip, &clip_polys);
                    }
                    if let Some(sc) = stroke_color {
                        self.emit_paths_with_op(
                            &circle_quads,
                            true,
                            *line_width,
                            *sc,
                            line_cap,
                            line_join,
                            10.0,
                            &line_dash,
                            dash_offset,
                            0,
                            canvas_clip,
                            &clip_polys,
                            clip_mask_id,
                        );
                    }
                }
                crate::canvas2d::CanvasCommand::DrawPath {
                    verbs,
                    fill_color,
                    stroke_color,
                    line_width,
                } => {
                    let Some(canvas_clip) = active_clip else {
                        continue;
                    };
                    let subpaths = canvas_path_verbs_to_quad_subpaths(verbs, ox, oy);
                    if let Some(fc) = fill_color {
                        let polys = flatten_quad_subpaths(&subpaths, 6);
                        self.emit_stencil_fill(polys, *fc, canvas_clip, &clip_polys);
                    }
                    if let Some(sc) = stroke_color {
                        for (sub, closed) in &subpaths {
                            self.emit_paths_with_op(
                                sub,
                                *closed,
                                *line_width,
                                *sc,
                                line_cap,
                                line_join,
                                10.0,
                                &line_dash,
                                dash_offset,
                                0,
                                canvas_clip,
                                &clip_polys,
                                clip_mask_id,
                            );
                        }
                    }
                }
                crate::canvas2d::CanvasCommand::FillText {
                    text,
                    x,
                    y,
                    color,
                    font_size,
                    text_align,
                    text_baseline,
                    max_width,
                    ..
                }
                | crate::canvas2d::CanvasCommand::StrokeText {
                    text,
                    x,
                    y,
                    color,
                    font_size,
                    text_align,
                    text_baseline,
                    max_width,
                    ..
                } => {
                    let Some(canvas_clip) = active_clip else {
                        continue;
                    };
                    let col = apply_color_opacity(*color, self.cur_alpha);
                    let start = self.frame.text.buffer.instances.len();
                    let (_, run_rect) = self.frame.text.push_canvas_text(
                        *bounds,
                        text,
                        *x,
                        *y,
                        col,
                        *font_size,
                        *text_align,
                        *text_baseline,
                        *max_width,
                        canvas_clip,
                    );
                    let end = self.frame.text.buffer.instances.len();
                    self.emit_text_with_clip(
                        start,
                        end,
                        run_rect,
                        canvas_clip,
                        &clip_polys,
                        clip_mask_id,
                    );
                }
                crate::canvas2d::CanvasCommand::ClearRect { .. } => {}
            }
        }
    }
}
