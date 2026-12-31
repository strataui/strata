use super::clip::{
    push_clip_span, rect_relation_to_clip_polys, resolve_or_push_clip_mask,
    subpaths_are_axis_aligned_rect, ClipContainment, GpuClipMask, GpuClipSpan,
};
use super::path_geom::{
    cached_svg_geometry, canvas_path_verbs_to_quad_subpaths, circle_to_quads,
    layout_cap_to_gpu, layout_join_to_gpu, quad_world_bounds, subpaths_from_path_verbs,
    translate_subpaths,
};
use crate::compositor::{DisplayList, DrawCommand};
use strata_layout::Rect;
use strata_style::types::Color;

/// Batch collection of GPU instanced path segments ready for upload to storage/vertex buffers.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct GpuPathBatch {
    pub segments: Vec<strata_gpu_path::GpuPathSegment>,
    /// Compiled non-rectangular/stencil clip masks referenced by [`Self::clip_spans`].
    pub clip_masks: Vec<GpuClipMask>,
    /// Contiguous segment ranges mapped to their active optional stencil clip mask index.
    pub clip_spans: Vec<GpuClipSpan>,
}

impl GpuPathBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            segments: Vec::with_capacity(capacity),
            clip_masks: Vec::new(),
            clip_spans: Vec::new(),
        }
    }

    #[inline]
    pub fn push(&mut self, segment: strata_gpu_path::GpuPathSegment) {
        self.push_with_clip(segment, None);
    }

    /// Pushes a path segment associated with an optional non-rectangular stencil clip mask index.
    #[inline]
    pub fn push_with_clip(
        &mut self,
        segment: strata_gpu_path::GpuPathSegment,
        clip_mask: Option<usize>,
    ) {
        let idx = self.segments.len();
        self.segments.push(segment);
        if clip_mask.is_some() || !self.clip_spans.is_empty() {
            push_clip_span(&mut self.clip_spans, 1, idx, clip_mask);
        }
    }

    #[inline]
    pub fn has_stencil_clips(&self) -> bool {
        !self.clip_masks.is_empty()
    }

    /// Returns the stencil clip mask governing `segment_index`, if any.
    pub fn clip_mask_for_segment(&self, segment_index: usize) -> Option<&GpuClipMask> {
        let span = self
            .clip_spans
            .iter()
            .find(|s| segment_index >= s.start && segment_index < s.end)?;
        span.clip_mask.and_then(|id| self.clip_masks.get(id))
    }

    #[inline]
    pub fn clear(&mut self) {
        self.segments.clear();
        self.clip_masks.clear();
        self.clip_spans.clear();
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.segments.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        strata_gpu_path::GpuPathSegment::slice_to_bytes(&self.segments)
    }

    pub(super) fn emit_clipped_segment(
        &mut self,
        seg: strata_gpu_path::GpuPathSegment,
        q_bbox: Rect,
        clip: Rect,
        clip_polys: &[Vec<Vec<(f32, f32)>>],
        clip_mask_id: Option<usize>,
    ) {
        if q_bbox.intersect(clip).is_none() {
            return;
        }
        let (emit, mask) = if clip_polys.is_empty() {
            (true, None)
        } else {
            match rect_relation_to_clip_polys(q_bbox, clip_polys) {
                ClipContainment::Outside => (false, None),
                ClipContainment::Inside => (true, None),
                ClipContainment::Partial => (true, clip_mask_id),
            }
        };
        if emit {
            self.push_with_clip(seg, mask);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_corner_join(
        &mut self,
        q0: &strata_gpu_path::QuadraticBezier,
        q1: &strata_gpu_path::QuadraticBezier,
        sw: f32,
        c: [f32; 4],
        join: strata_gpu_path::LineJoin,
        miter_limit: f32,
        extra_flags: u32,
        clip: Rect,
        clip_polys: &[Vec<Vec<(f32, f32)>>],
        clip_mask_id: Option<usize>,
    ) {
        let j = q0.p2;
        let raw_t0 = q0.tangent(1.0);
        let raw_t0 = if raw_t0.x * raw_t0.x + raw_t0.y * raw_t0.y > 1e-6 {
            raw_t0
        } else {
            strata_gpu_path::Point2D::new(q0.p2.x - q0.p0.x, q0.p2.y - q0.p0.y)
        };
        let len0 = (raw_t0.x * raw_t0.x + raw_t0.y * raw_t0.y).sqrt();
        let raw_t1 = q1.tangent(0.0);
        let raw_t1 = if raw_t1.x * raw_t1.x + raw_t1.y * raw_t1.y > 1e-6 {
            raw_t1
        } else {
            strata_gpu_path::Point2D::new(q1.p2.x - q1.p0.x, q1.p2.y - q1.p0.y)
        };
        let len1 = (raw_t1.x * raw_t1.x + raw_t1.y * raw_t1.y).sqrt();
        if len0 <= 1e-5 || len1 <= 1e-5 {
            return;
        }
        let t0 = strata_gpu_path::Point2D::new(raw_t0.x / len0, raw_t0.y / len0);
        let t1 = strata_gpu_path::Point2D::new(raw_t1.x / len1, raw_t1.y / len1);
        let dot_t = t0.x * t1.x + t0.y * t1.y;
        if dot_t > 0.995 {
            return;
        }

        let half_w = sw * 0.5;
        let join_bbox = Rect::new(
            j.x - half_w * miter_limit.max(1.0) - 2.0,
            j.y - half_w * miter_limit.max(1.0) - 2.0,
            (half_w * miter_limit.max(1.0) + 2.0) * 2.0,
            (half_w * miter_limit.max(1.0) + 2.0) * 2.0,
        );

        let join_flag_bit = match join {
            strata_gpu_path::LineJoin::Miter => 0,
            strata_gpu_path::LineJoin::Round => strata_gpu_path::FLAG_JOIN_ROUND,
            strata_gpu_path::LineJoin::Bevel => strata_gpu_path::FLAG_JOIN_BEVEL,
        };

        if join == strata_gpu_path::LineJoin::Round {
            let deg = strata_gpu_path::QuadraticBezier::new(j, j, j);
            let seg = strata_gpu_path::GpuPathSegment::from_quadratic(
                &deg,
                sw,
                strata_gpu_path::FLAG_STROKE
                    | strata_gpu_path::FLAG_CAP_ROUND
                    | strata_gpu_path::FLAG_START_OPEN
                    | strata_gpu_path::FLAG_END_OPEN
                    | join_flag_bit
                    | extra_flags,
                c,
                0.0,
            );
            self.emit_clipped_segment(seg, join_bbox, clip, clip_polys, clip_mask_id);
            return;
        }

        let cross = t0.x * t1.y - t0.y * t1.x;
        if cross.abs() < 1e-4 {
            return;
        }
        let sign = if cross > 0.0 { -1.0 } else { 1.0 };
        let n0x = sign * (-t0.y);
        let n0y = sign * t0.x;
        let n1x = sign * (-t1.y);
        let n1y = sign * t1.x;
        let a = strata_gpu_path::Point2D::new(j.x + n0x * half_w, j.y + n0y * half_w);
        let b = strata_gpu_path::Point2D::new(j.x + n1x * half_w, j.y + n1y * half_w);
        if a.distance_squared(b) <= 0.04 {
            return;
        }

        let sum_x = n0x + n1x;
        let sum_y = n0y + n1y;
        let sum_len = sum_x.hypot(sum_y);
        if sum_len <= 1e-5 {
            return;
        }
        let miter_ratio = 2.0 / sum_len;
        if join == strata_gpu_path::LineJoin::Miter && miter_ratio <= miter_limit.max(1.0) {
            let denom = 1.0 + n0x * n1x + n0y * n1y;
            if denom > 1e-4 {
                let m_scale = half_w / denom;
                let m = strata_gpu_path::Point2D::new(j.x + sum_x * m_scale, j.y + sum_y * m_scale);
                let q_a = strata_gpu_path::QuadraticBezier::new(j, a, m);
                let q_b = strata_gpu_path::QuadraticBezier::new(j, m, b);
                let flags =
                    strata_gpu_path::FLAG_FILL | strata_gpu_path::FLAG_TRIANGLE | extra_flags;
                self.emit_clipped_segment(
                    strata_gpu_path::GpuPathSegment::from_quadratic(&q_a, sw, flags, c, 0.0),
                    quad_world_bounds(&q_a, 2.0),
                    clip,
                    clip_polys,
                    clip_mask_id,
                );
                self.emit_clipped_segment(
                    strata_gpu_path::GpuPathSegment::from_quadratic(&q_b, sw, flags, c, 0.0),
                    quad_world_bounds(&q_b, 2.0),
                    clip,
                    clip_polys,
                    clip_mask_id,
                );
                return;
            }
        }

        let q_bev = strata_gpu_path::QuadraticBezier::new(j, a, b);
        let flags = strata_gpu_path::FLAG_FILL
            | strata_gpu_path::FLAG_JOIN_BEVEL
            | strata_gpu_path::FLAG_TRIANGLE
            | extra_flags;
        self.emit_clipped_segment(
            strata_gpu_path::GpuPathSegment::from_quadratic(&q_bev, sw, flags, c, 0.0),
            quad_world_bounds(&q_bev, 2.0),
            clip,
            clip_polys,
            clip_mask_id,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_subpath_strokes(
        &mut self,
        quads: &[strata_gpu_path::QuadraticBezier],
        closed: bool,
        sw: f32,
        col: Color,
        cap: strata_gpu_path::LineCap,
        join: strata_gpu_path::LineJoin,
        miter_limit: f32,
        dash: &[f32],
        dash_offset: f32,
        extra_flags: u32,
        clip_opt: Option<Rect>,
        clip_polys: &[Vec<Vec<(f32, f32)>>],
        clip_mask_id: Option<usize>,
    ) {
        let Some(clip) = clip_opt else {
            return;
        };
        if quads.is_empty() {
            return;
        }
        let (cr, cg, cb, ca) = col.to_f32();
        let c = [cr, cg, cb, ca];
        let pad = sw * 1.5 + 2.0;

        let dash_period: f32 = dash
            .iter()
            .copied()
            .filter(|&d| d >= 0.0 && d.is_finite())
            .sum();
        if dash.iter().any(|&d| d > 0.0) && dash_period > 1e-4 {
            for dash_sub in strata_gpu_path::dash_quadratics_with_offset(quads, dash, dash_offset) {
                let n = dash_sub.len();
                if n == 0 {
                    continue;
                }
                for (i, q) in dash_sub.iter().enumerate() {
                    let flags =
                        strata_gpu_path::stroke_style_flags(cap, join, false, i == 0, i + 1 == n)
                            | extra_flags;
                    let seg = strata_gpu_path::GpuPathSegment::from_quadratic(q, sw, flags, c, 0.0);
                    self.emit_clipped_segment(
                        seg,
                        quad_world_bounds(q, pad),
                        clip,
                        clip_polys,
                        clip_mask_id,
                    );
                }
                for i in 0..n.saturating_sub(1) {
                    self.emit_corner_join(
                        &dash_sub[i],
                        &dash_sub[i + 1],
                        sw,
                        c,
                        join,
                        miter_limit,
                        extra_flags,
                        clip,
                        clip_polys,
                        clip_mask_id,
                    );
                }
            }
            return;
        }

        // Split into connected runs cleanly in case `quads` holds multiple disconnected subpaths.
        let mut run_start = 0usize;
        for idx in 1..=quads.len() {
            let disconnected =
                idx == quads.len() || quads[idx - 1].p2.distance_squared(quads[idx].p0) > 1e-3;
            if disconnected {
                let run = &quads[run_start..idx];
                let n = run.len();
                let is_loop =
                    closed && n >= 2 && run.last().unwrap().p2.distance_squared(run[0].p0) <= 1e-3;
                for (i, q) in run.iter().enumerate() {
                    let start_open = !is_loop && i == 0;
                    let end_open = !is_loop && i + 1 == n;
                    let flags = strata_gpu_path::stroke_style_flags(
                        cap, join, is_loop, start_open, end_open,
                    ) | extra_flags;
                    let seg = strata_gpu_path::GpuPathSegment::from_quadratic(q, sw, flags, c, 0.0);
                    self.emit_clipped_segment(
                        seg,
                        quad_world_bounds(q, pad),
                        clip,
                        clip_polys,
                        clip_mask_id,
                    );
                }
                for i in 0..n.saturating_sub(1) {
                    self.emit_corner_join(
                        &run[i],
                        &run[i + 1],
                        sw,
                        c,
                        join,
                        miter_limit,
                        extra_flags,
                        clip,
                        clip_polys,
                        clip_mask_id,
                    );
                }
                if is_loop {
                    self.emit_corner_join(
                        &run[n - 1],
                        &run[0],
                        sw,
                        c,
                        join,
                        miter_limit,
                        extra_flags,
                        clip,
                        clip_polys,
                        clip_mask_id,
                    );
                }
                run_start = idx;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_fill_quads(
        &mut self,
        quads: &[strata_gpu_path::QuadraticBezier],
        sw: f32,
        col: Color,
        extra_flags: u32,
        clip_opt: Option<Rect>,
        clip_polys: &[Vec<Vec<(f32, f32)>>],
        clip_mask_id: Option<usize>,
    ) {
        let Some(clip) = clip_opt else {
            return;
        };
        let (cr, cg, cb, ca) = col.to_f32();
        let c = [cr, cg, cb, ca];
        for q in quads {
            let seg = strata_gpu_path::GpuPathSegment::from_quadratic(
                q,
                sw,
                strata_gpu_path::FLAG_FILL | extra_flags,
                c,
                0.0,
            );
            self.emit_clipped_segment(
                seg,
                quad_world_bounds(q, 2.0),
                clip,
                clip_polys,
                clip_mask_id,
            );
        }
    }

    /// Compiles vector paths from a DisplayList into GPU path segments.
    pub fn from_display_list(
        list: &DisplayList,
        viewport_width: f32,
        viewport_height: f32,
    ) -> Self {
        Self::from_display_list_damaged(list, None, viewport_width, viewport_height)
    }

    /// Compiles vector paths from a DisplayList into GPU path segments with optional damage scissoring.
    pub fn from_display_list_damaged(
        list: &DisplayList,
        damage: Option<Rect>,
        viewport_width: f32,
        viewport_height: f32,
    ) -> Self {
        let mut batch = Self::new();
        let mut clip_stack: Vec<Rect> = Vec::new();
        let default_clip = damage.unwrap_or(Rect::new(0.0, 0.0, viewport_width, viewport_height));

        for cmd in list.commands() {
            if let DrawCommand::PushClip { bounds, .. } = cmd {
                let combined = match clip_stack.last() {
                    Some(prev) => prev.intersect(*bounds).unwrap_or(Rect::zero()),
                    None => *bounds,
                };
                clip_stack.push(combined);
                continue;
            } else if let DrawCommand::PopClip = cmd {
                clip_stack.pop();
                continue;
            }

            let current_clip = match clip_stack.last() {
                Some(prev) => match prev.intersect(default_clip) {
                    Some(c) => c,
                    None => continue,
                },
                None => default_clip,
            };

            match cmd {
                DrawCommand::DrawGpuPath {
                    bounds,
                    path,
                    stroke,
                    fill_color,
                    stroke_color,
                    transform: _,
                } => {
                    if bounds.intersect(current_clip).is_none() {
                        continue;
                    }
                    let even_odd = if path.fill_rule == Some(strata_gpu_path::FillRule::EvenOdd) {
                        strata_gpu_path::FLAG_EVEN_ODD
                    } else {
                        0
                    };
                    let subpaths = subpaths_from_path_verbs(&path.verbs, 0.0, 0.0, 1.0, 1.0, 0.25);
                    let stroke_w = stroke.map(|s| s.width).unwrap_or(1.0);
                    let cap = stroke.map(|s| s.cap).unwrap_or_default();
                    let join = stroke.map(|s| s.join).unwrap_or_default();
                    let miter_limit = stroke.map(|s| s.miter_limit).unwrap_or(4.0);

                    if let Some(fc) = fill_color {
                        for (sub, closed) in &subpaths {
                            let closed_flag = if *closed {
                                strata_gpu_path::FLAG_CLOSED
                            } else {
                                0
                            };
                            batch.emit_fill_quads(
                                sub,
                                stroke_w,
                                *fc,
                                even_odd | closed_flag,
                                Some(current_clip),
                                &[],
                                None,
                            );
                        }
                    }

                    if let Some(sc) = stroke_color {
                        for (sub, closed) in &subpaths {
                            batch.emit_subpath_strokes(
                                sub,
                                *closed,
                                stroke_w,
                                *sc,
                                cap,
                                join,
                                miter_limit,
                                &[],
                                0.0,
                                even_odd,
                                Some(current_clip),
                                &[],
                                None,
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
                    if bounds.intersect(current_clip).is_none() {
                        continue;
                    }
                    let scale_x = if view_box.0 > 0.0 {
                        bounds.width / view_box.0
                    } else {
                        1.0
                    };
                    let scale_y = if view_box.1 > 0.0 {
                        bounds.height / view_box.1
                    } else {
                        1.0
                    };
                    let avg_scale = ((scale_x + scale_y) * 0.5).max(0.001);
                    let geom = cached_svg_geometry(path_data, scale_x, scale_y);
                    let subpaths = translate_subpaths(&geom.subpaths, bounds.x, bounds.y);

                    let even_odd = if *fill_rule == strata_layout::FillRule::EvenOdd {
                        strata_gpu_path::FLAG_EVEN_ODD
                    } else {
                        0
                    };
                    let sw = *stroke_width * avg_scale;
                    let cap = layout_cap_to_gpu(*stroke_linecap);
                    let join = layout_join_to_gpu(*stroke_linejoin);

                    let effective_fill = (*fill_color)
                        .or_else(|| fill_gradient.as_ref().and_then(|g| g.fallback_color()));
                    if let Some(fc) = effective_fill {
                        for (sub, closed) in &subpaths {
                            let closed_flag = if *closed {
                                strata_gpu_path::FLAG_CLOSED
                            } else {
                                0
                            };
                            batch.emit_fill_quads(
                                sub,
                                sw,
                                fc,
                                even_odd | closed_flag,
                                Some(current_clip),
                                &[],
                                None,
                            );
                        }
                    }

                    let effective_stroke = (*stroke_color)
                        .or_else(|| stroke_gradient.as_ref().and_then(|g| g.fallback_color()));
                    if let Some(sc) = effective_stroke {
                        let scaled_dashes: Vec<f32> =
                            stroke_dasharray.iter().map(|&d| d * avg_scale).collect();
                        for (sub, closed) in &subpaths {
                            batch.emit_subpath_strokes(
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
                                Some(current_clip),
                                &[],
                                None,
                            );
                        }
                    }
                }
                DrawCommand::DrawCanvas2D { bounds, commands } => {
                    let Some(base_clip) = bounds.intersect(current_clip) else {
                        continue;
                    };
                    let ox = bounds.x;
                    let oy = bounds.y;
                    let mut active_clip = Some(base_clip);
                    let mut line_dash: Vec<f32> = Vec::new();
                    let mut dash_offset: f32 = 0.0;
                    let mut line_cap = strata_gpu_path::LineCap::Butt;
                    let mut line_join = strata_gpu_path::LineJoin::Miter;
                    let mut clip_polys: Vec<Vec<Vec<(f32, f32)>>> = Vec::new();
                    let mut clip_mask_id: Option<usize> = None;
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

                    let rect_quads = |r: Rect| -> [strata_gpu_path::QuadraticBezier; 4] {
                        let p0 = strata_gpu_path::Point2D::new(ox + r.x, oy + r.y);
                        let p1 = strata_gpu_path::Point2D::new(ox + r.x + r.width, oy + r.y);
                        let p2 =
                            strata_gpu_path::Point2D::new(ox + r.x + r.width, oy + r.y + r.height);
                        let p3 = strata_gpu_path::Point2D::new(ox + r.x, oy + r.y + r.height);
                        [
                            strata_gpu_path::QuadraticBezier::new(p0, p0.lerp(p1, 0.5), p1),
                            strata_gpu_path::QuadraticBezier::new(p1, p1.lerp(p2, 0.5), p2),
                            strata_gpu_path::QuadraticBezier::new(p2, p2.lerp(p3, 0.5), p3),
                            strata_gpu_path::QuadraticBezier::new(p3, p3.lerp(p0, 0.5), p0),
                        ]
                    };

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
                                line_dash = segments.clone();
                                dash_offset = *offset;
                            }
                            crate::canvas2d::CanvasCommand::SetLineCap(cap) => {
                                line_cap = layout_cap_to_gpu(*cap);
                            }
                            crate::canvas2d::CanvasCommand::SetLineJoin(join) => {
                                line_join = layout_join_to_gpu(*join);
                            }
                            crate::canvas2d::CanvasCommand::ClipPath { verbs } => {
                                let subpaths = crate::canvas2d::flatten_canvas_verbs(verbs, ox, oy);
                                if !subpaths.is_empty() {
                                    if let Some(vbbox) =
                                        crate::canvas2d::canvas_verbs_bounds(verbs, ox, oy)
                                    {
                                        active_clip = active_clip.and_then(|c| c.intersect(vbbox));
                                    }
                                    if !subpaths_are_axis_aligned_rect(&subpaths) {
                                        clip_polys.push(subpaths);
                                        clip_mask_id = resolve_or_push_clip_mask(
                                            &mut batch.clip_masks,
                                            active_clip,
                                            &clip_polys,
                                        );
                                    }
                                }
                            }
                            crate::canvas2d::CanvasCommand::FillGradientRect { .. } => {}
                            crate::canvas2d::CanvasCommand::FillRect { bounds: rb, color } => {
                                let world_rect =
                                    Rect::new(ox + rb.x, oy + rb.y, rb.width, rb.height);
                                if active_clip.and_then(|c| c.intersect(world_rect)).is_some() {
                                    let quads = rect_quads(*rb);
                                    batch.emit_fill_quads(
                                        &quads,
                                        1.0,
                                        *color,
                                        strata_gpu_path::FLAG_CLOSED,
                                        active_clip,
                                        &clip_polys,
                                        clip_mask_id,
                                    );
                                }
                            }
                            crate::canvas2d::CanvasCommand::StrokeRect {
                                bounds: rb,
                                color,
                                line_width,
                            } => {
                                let quads = rect_quads(*rb);
                                batch.emit_subpath_strokes(
                                    &quads,
                                    true,
                                    *line_width,
                                    *color,
                                    line_cap,
                                    line_join,
                                    10.0,
                                    &line_dash,
                                    dash_offset,
                                    0,
                                    active_clip,
                                    &clip_polys,
                                    clip_mask_id,
                                );
                            }
                            crate::canvas2d::CanvasCommand::DrawLine {
                                p0,
                                p1,
                                color,
                                line_width,
                            } => {
                                let a = strata_gpu_path::Point2D::new(ox + p0.0, oy + p0.1);
                                let b = strata_gpu_path::Point2D::new(ox + p1.0, oy + p1.1);
                                let q = strata_gpu_path::QuadraticBezier::new(a, a.lerp(b, 0.5), b);
                                batch.emit_subpath_strokes(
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
                                    active_clip,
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
                                let circle_quads =
                                    circle_to_quads(ox + center.0, oy + center.1, *radius);
                                if let Some(fc) = fill_color {
                                    batch.emit_fill_quads(
                                        &circle_quads,
                                        *line_width,
                                        *fc,
                                        strata_gpu_path::FLAG_CLOSED,
                                        active_clip,
                                        &clip_polys,
                                        clip_mask_id,
                                    );
                                }
                                if let Some(sc) = stroke_color {
                                    batch.emit_subpath_strokes(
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
                                        active_clip,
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
                                let subpaths = canvas_path_verbs_to_quad_subpaths(verbs, ox, oy);

                                if let Some(fc) = fill_color {
                                    for (sub, closed) in &subpaths {
                                        let closed_flag = if *closed {
                                            strata_gpu_path::FLAG_CLOSED
                                        } else {
                                            0
                                        };
                                        batch.emit_fill_quads(
                                            sub,
                                            *line_width,
                                            *fc,
                                            closed_flag,
                                            active_clip,
                                            &clip_polys,
                                            clip_mask_id,
                                        );
                                    }
                                }
                                if let Some(sc) = stroke_color {
                                    for (sub, closed) in &subpaths {
                                        batch.emit_subpath_strokes(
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
                                            active_clip,
                                            &clip_polys,
                                            clip_mask_id,
                                        );
                                    }
                                }
                            }
                            crate::canvas2d::CanvasCommand::ClearRect { .. }
                            | crate::canvas2d::CanvasCommand::FillText { .. }
                            | crate::canvas2d::CanvasCommand::StrokeText { .. } => {}
                        }
                    }
                }
                _ => {}
            }
        }

        batch
    }
}
