use super::clip::{
    compute_dashed_stroke_rect_segments, push_clip_span, rect_relation_to_clip_polys,
    resolve_or_push_clip_mask, subpaths_are_axis_aligned_rect, ClipContainment, GpuClipMask,
    GpuClipSpan,
};
use super::quad::GpuQuadInstance;
use crate::compositor::{DisplayList, DrawCommand};
use strata_layout::Rect;
use strata_primitives::geom::EdgeInsets;
use strata_style::types::{BorderRadius, Color};

/// Batch collection of GPU instanced quads ready for upload to GPU buffers.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct GpuBatch {
    pub instances: Vec<GpuQuadInstance>,
    /// Compiled non-rectangular/stencil clip masks referenced by [`Self::clip_spans`].
    pub clip_masks: Vec<GpuClipMask>,
    /// Contiguous instance ranges mapped to their active optional stencil clip mask index.
    pub clip_spans: Vec<GpuClipSpan>,
}

impl GpuBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            instances: Vec::with_capacity(capacity),
            clip_masks: Vec::new(),
            clip_spans: Vec::new(),
        }
    }

    #[inline]
    pub fn push(&mut self, instance: GpuQuadInstance) {
        self.push_with_clip(instance, None);
    }

    /// Pushes a quad instance associated with an optional non-rectangular stencil clip mask index.
    #[inline]
    pub fn push_with_clip(&mut self, instance: GpuQuadInstance, clip_mask: Option<usize>) {
        let idx = self.instances.len();
        self.instances.push(instance);
        if clip_mask.is_some() || !self.clip_spans.is_empty() {
            push_clip_span(&mut self.clip_spans, 1, idx, clip_mask);
        }
    }

    #[inline]
    pub fn has_stencil_clips(&self) -> bool {
        !self.clip_masks.is_empty()
    }

    /// Returns the stencil clip mask governing `instance_index`, if any.
    pub fn clip_mask_for_instance(&self, instance_index: usize) -> Option<&GpuClipMask> {
        let span = self
            .clip_spans
            .iter()
            .find(|s| instance_index >= s.start && instance_index < s.end)?;
        span.clip_mask.and_then(|id| self.clip_masks.get(id))
    }

    #[inline]
    pub fn clear(&mut self) {
        self.instances.clear();
        self.clip_masks.clear();
        self.clip_spans.clear();
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.instances.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        GpuQuadInstance::slice_to_bytes(&self.instances)
    }

    /// Compiles a DisplayList into GPU quad instances for the given viewport.
    pub fn from_display_list(
        list: &DisplayList,
        viewport_width: f32,
        viewport_height: f32,
    ) -> Self {
        Self::from_display_list_damaged(list, None, viewport_width, viewport_height)
    }

    /// Compiles a DisplayList into GPU quad instances, scissoring to the optional damage rectangle.
    pub fn from_display_list_damaged(
        list: &DisplayList,
        damage: Option<Rect>,
        viewport_width: f32,
        viewport_height: f32,
    ) -> Self {
        let mut batch = Self::with_capacity(list.len());
        let mut clip_stack: Vec<Rect> = Vec::new();
        let mut transform_stack: Vec<strata_primitives::geom::Matrix4x4> = Vec::new();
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
            } else if let DrawCommand::PushTransform { matrix } = cmd {
                let combined = match transform_stack.last() {
                    Some(prev) => prev.multiply(matrix),
                    None => *matrix,
                };
                transform_stack.push(combined);
                continue;
            } else if let DrawCommand::PopTransform = cmd {
                transform_stack.pop();
                continue;
            }

            let current_clip = match clip_stack.last() {
                Some(prev) => match prev.intersect(default_clip) {
                    Some(c) => c,
                    None => continue, // Clipped away completely
                },
                None => default_clip,
            };

            let active_matrix = transform_stack.last();
            let transform_rect_fn = |r: Rect| -> Rect {
                if let Some(mat) = active_matrix {
                    if !mat.is_identity() {
                        let (x, y, w, h) = mat.transform_bounds(r.x, r.y, r.width, r.height);
                        return Rect::new(x, y, w, h);
                    }
                }
                r
            };

            // Fast AABB intersection check
            let transformed_bounds = cmd.bounds().map(transform_rect_fn);
            if let Some(cmd_bounds) = transformed_bounds {
                if cmd_bounds.intersect(current_clip).is_none() {
                    continue;
                }
            }

            match cmd {
                DrawCommand::DrawRect { bounds, color } => {
                    batch.push(GpuQuadInstance::from_rect(
                        transform_rect_fn(*bounds),
                        *color,
                        current_clip,
                    ));
                }
                DrawCommand::DrawRoundedRect {
                    bounds,
                    color,
                    border_radius,
                    border_width,
                    border_color,
                } => {
                    batch.push(GpuQuadInstance::from_rounded_rect(
                        transform_rect_fn(*bounds),
                        *color,
                        *border_radius,
                        *border_width,
                        *border_color,
                        current_clip,
                    ));
                }
                DrawCommand::DrawBorder {
                    bounds,
                    widths,
                    color,
                    border_radius,
                    ..
                } => {
                    batch.push(GpuQuadInstance::from_rounded_rect(
                        transform_rect_fn(*bounds),
                        Color::TRANSPARENT,
                        *border_radius,
                        *widths,
                        Some(*color),
                        current_clip,
                    ));
                }
                DrawCommand::DrawCanvas2D { bounds, commands } => {
                    if let Some(base_clip) = transform_rect_fn(*bounds).intersect(current_clip) {
                        let mut active_clip = Some(base_clip);
                        let mut line_dash: Vec<f32> = Vec::new();
                        let mut dash_offset: f32 = 0.0;
                        let mut clip_polys: Vec<Vec<Vec<(f32, f32)>>> = Vec::new();
                        let mut clip_mask_id: Option<usize> = None;
                        #[allow(clippy::type_complexity)]
                        let mut state_stack: Vec<(
                            Option<Rect>,
                            Vec<f32>,
                            f32,
                            Vec<Vec<Vec<(f32, f32)>>>,
                            Option<usize>,
                        )> = Vec::new();

                        let transform_subpaths =
                            |subs: Vec<Vec<(f32, f32)>>| -> Vec<Vec<(f32, f32)>> {
                                if let Some(mat) = active_matrix {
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
                            };

                        for ccmd in commands {
                            match ccmd {
                                crate::canvas2d::CanvasCommand::Save => {
                                    state_stack.push((
                                        active_clip,
                                        line_dash.clone(),
                                        dash_offset,
                                        clip_polys.clone(),
                                        clip_mask_id,
                                    ));
                                }
                                crate::canvas2d::CanvasCommand::Restore => {
                                    if let Some((
                                        prev_clip,
                                        prev_dash,
                                        prev_offset,
                                        prev_polys,
                                        prev_mask,
                                    )) = state_stack.pop()
                                    {
                                        active_clip = prev_clip;
                                        line_dash = prev_dash;
                                        dash_offset = prev_offset;
                                        clip_polys = prev_polys;
                                        clip_mask_id = prev_mask;
                                    }
                                }
                                crate::canvas2d::CanvasCommand::SetLineDash {
                                    segments,
                                    offset,
                                } => {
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
                                crate::canvas2d::CanvasCommand::ClipPath { verbs } => {
                                    let subpaths =
                                        transform_subpaths(crate::canvas2d::flatten_canvas_verbs(
                                            verbs, bounds.x, bounds.y,
                                        ));
                                    if !subpaths.is_empty() {
                                        let mut min_x = f32::INFINITY;
                                        let mut min_y = f32::INFINITY;
                                        let mut max_x = f32::NEG_INFINITY;
                                        let mut max_y = f32::NEG_INFINITY;
                                        for sub in &subpaths {
                                            for &(x, y) in sub {
                                                min_x = min_x.min(x);
                                                min_y = min_y.min(y);
                                                max_x = max_x.max(x);
                                                max_y = max_y.max(y);
                                            }
                                        }
                                        if min_x.is_finite()
                                            && min_y.is_finite()
                                            && max_x >= min_x
                                            && max_y >= min_y
                                        {
                                            let tb = Rect::new(
                                                min_x,
                                                min_y,
                                                max_x - min_x,
                                                max_y - min_y,
                                            );
                                            active_clip = active_clip.and_then(|c| c.intersect(tb));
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
                                crate::canvas2d::CanvasCommand::FillRect { bounds: rb, color } => {
                                    if let Some(canvas_clip) = active_clip {
                                        let r = transform_rect_fn(Rect::new(
                                            bounds.x + rb.x,
                                            bounds.y + rb.y,
                                            rb.width,
                                            rb.height,
                                        ));
                                        if r.intersect(canvas_clip).is_none() {
                                            continue;
                                        }
                                        let (emit, mask) = if clip_polys.is_empty() {
                                            (true, None)
                                        } else {
                                            match rect_relation_to_clip_polys(r, &clip_polys) {
                                                ClipContainment::Outside => (false, None),
                                                ClipContainment::Inside => (true, None),
                                                ClipContainment::Partial => (true, clip_mask_id),
                                            }
                                        };
                                        if emit {
                                            batch.push_with_clip(
                                                GpuQuadInstance::from_rect(r, *color, canvas_clip),
                                                mask,
                                            );
                                        }
                                    }
                                }
                                crate::canvas2d::CanvasCommand::StrokeRect {
                                    bounds: rb,
                                    color,
                                    line_width,
                                } => {
                                    if let Some(canvas_clip) = active_clip {
                                        let r = Rect::new(
                                            bounds.x + rb.x,
                                            bounds.y + rb.y,
                                            rb.width,
                                            rb.height,
                                        );
                                        let period: f32 = line_dash.iter().copied().sum();
                                        if line_dash.is_empty() || period <= 1e-4 {
                                            let tr = transform_rect_fn(r);
                                            let lw = *line_width;
                                            let (emit, mask) = if clip_polys.is_empty() {
                                                (tr.intersect(canvas_clip).is_some(), None)
                                            } else {
                                                let half = lw * 0.5;
                                                let edge_rects = [
                                                    Rect::new(tr.x, tr.y - half, tr.width, lw),
                                                    Rect::new(
                                                        tr.x + tr.width - half,
                                                        tr.y,
                                                        lw,
                                                        tr.height,
                                                    ),
                                                    Rect::new(
                                                        tr.x,
                                                        tr.y + tr.height - half,
                                                        tr.width,
                                                        lw,
                                                    ),
                                                    Rect::new(tr.x - half, tr.y, lw, tr.height),
                                                ];
                                                let mut any_in = false;
                                                let mut all_strictly_in = true;
                                                for er in edge_rects {
                                                    match rect_relation_to_clip_polys(
                                                        er,
                                                        &clip_polys,
                                                    ) {
                                                        ClipContainment::Outside => {
                                                            all_strictly_in = false;
                                                        }
                                                        ClipContainment::Inside => {
                                                            any_in = true;
                                                        }
                                                        ClipContainment::Partial => {
                                                            any_in = true;
                                                            all_strictly_in = false;
                                                        }
                                                    }
                                                }
                                                if !any_in {
                                                    (false, None)
                                                } else if all_strictly_in {
                                                    (true, None)
                                                } else {
                                                    (true, clip_mask_id)
                                                }
                                            };
                                            if emit {
                                                batch.push_with_clip(
                                                    GpuQuadInstance::from_rounded_rect(
                                                        tr,
                                                        Color::TRANSPARENT,
                                                        BorderRadius::default(),
                                                        EdgeInsets::all(lw),
                                                        Some(*color),
                                                        canvas_clip,
                                                    ),
                                                    mask,
                                                );
                                            }
                                        } else if *line_width > 0.0
                                            && r.width > 0.0
                                            && r.height > 0.0
                                        {
                                            for seg_rect in compute_dashed_stroke_rect_segments(
                                                r,
                                                *line_width,
                                                &line_dash,
                                                dash_offset,
                                            ) {
                                                let t_seg = transform_rect_fn(seg_rect);
                                                if t_seg.intersect(canvas_clip).is_some() {
                                                    let (emit, mask) = if clip_polys.is_empty() {
                                                        (true, None)
                                                    } else {
                                                        match rect_relation_to_clip_polys(
                                                            t_seg,
                                                            &clip_polys,
                                                        ) {
                                                            ClipContainment::Outside => {
                                                                (false, None)
                                                            }
                                                            ClipContainment::Inside => (true, None),
                                                            ClipContainment::Partial => {
                                                                (true, clip_mask_id)
                                                            }
                                                        }
                                                    };
                                                    if emit {
                                                        batch.push_with_clip(
                                                            GpuQuadInstance::from_rect(
                                                                t_seg,
                                                                *color,
                                                                canvas_clip,
                                                            ),
                                                            mask,
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        batch
    }
}
