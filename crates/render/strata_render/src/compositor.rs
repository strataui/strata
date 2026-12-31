//! CSS 2.1 Appendix E 7-Layer Stacking Context Compositor & Display List Generator.

use crate::scene3d::Scene3D;
use strata_layout::{LayoutNode, Rect};
use strata_primitives::geom::EdgeInsets;
use strata_style::effects::{BackdropFilter, ClipPath};
use strata_style::types::{
    BlendMode, BorderCollapse, BorderRadius, BorderStyle, BoxShadow, Color, ColorStop, Display,
    FontWeight, Isolation, Overflow, Position,
};

/// Low-level drawing primitives emitted to GPU command buffers.
#[derive(Debug, Clone, PartialEq)]
pub enum DrawCommand {
    DrawRect {
        bounds: Rect,
        color: Color,
    },
    DrawRoundedRect {
        bounds: Rect,
        color: Color,
        border_radius: BorderRadius,
        border_width: EdgeInsets<f32>,
        border_color: Option<Color>,
    },
    DrawShadow {
        bounds: Rect,
        shadow: BoxShadow,
        border_radius: BorderRadius,
    },
    DrawInsetShadow {
        bounds: Rect,
        shadow: BoxShadow,
        border_radius: BorderRadius,
    },
    DrawLinearGradient {
        bounds: Rect,
        angle_deg: f32,
        stops: Vec<ColorStop>,
        border_radius: BorderRadius,
    },
    DrawRadialGradient {
        bounds: Rect,
        center: (f32, f32),
        stops: Vec<ColorStop>,
        border_radius: BorderRadius,
    },
    PushBackdropFilter {
        bounds: Rect,
        radius: BorderRadius,
        filter: BackdropFilter,
    },
    PopBackdropFilter,
    PushFilter {
        bounds: Rect,
        filter: BackdropFilter,
    },
    PopFilter,
    PushClipPath {
        bounds: Rect,
        clip_path: ClipPath,
    },
    PopClipPath,
    PushBlendMode {
        mode: BlendMode,
    },
    PopBlendMode,
    PushIsolation {
        isolate: bool,
    },
    PopIsolation,
    PushOpacity {
        alpha: f32,
    },
    PopOpacity,
    DrawBorder {
        bounds: Rect,
        widths: EdgeInsets<f32>,
        color: Color,
        border_radius: BorderRadius,
        style: BorderStyle,
    },
    DrawText {
        origin: (f32, f32),
        bounds_width: Option<f32>,
        bounds_height: Option<f32>,
        text_align: strata_style::TextAlign,
        text: String,
        font_size: f32,
        line_height: f32,
        font_weight: FontWeight,
        color: Color,
        is_monospace: bool,
        font_family: strata_primitives::AtomId,
    },
    DrawTextFragments {
        fragments: Vec<strata_layout::TextFragment>,
    },
    DrawViewport3D {
        bounds: Rect,
        scene: std::sync::Arc<Scene3D>,
    },
    DrawCanvas2D {
        bounds: Rect,
        commands: Vec<crate::canvas2d::CanvasCommand>,
    },
    DrawGpuSurface {
        bounds: Rect,
        callback: crate::custom_shader::GpuSurfaceCallback,
    },
    DrawSvgPath {
        bounds: Rect,
        path_data: String,
        stroke_color: Option<Color>,
        fill_color: Option<Color>,
        fill_gradient: Option<strata_layout::SvgLinearGradient>,
        stroke_gradient: Option<strata_layout::SvgLinearGradient>,
        stroke_width: f32,
        stroke_linecap: strata_layout::StrokeLineCap,
        stroke_linejoin: strata_layout::StrokeLineJoin,
        stroke_dasharray: Vec<f32>,
        fill_rule: strata_layout::FillRule,
        view_box: (f32, f32),
    },
    DrawGpuPath {
        bounds: Rect,
        path: strata_gpu_path::Path,
        stroke: Option<strata_gpu_path::StrokeOptions>,
        fill_color: Option<Color>,
        stroke_color: Option<Color>,
        transform: Option<strata_primitives::geom::Matrix4x4>,
    },
    DrawImage {
        bounds: Rect,
        image: strata_layout::ImageResource,
        object_fit: strata_style::types::ObjectFit,
    },
    PushClip {
        bounds: Rect,
        radius: BorderRadius,
    },
    PopClip,
    PushTransform {
        matrix: strata_primitives::geom::Matrix4x4,
    },
    PopTransform,
}

/// Computes the destination rectangle for rendering an image with natural pixel
/// dimensions `(natural_w, natural_h)` inside `container` using CSS `object-fit`.
///
/// For `Cover` or oversized `None`, the returned rectangle may extend beyond
/// `container`, so renderers must clip drawing to `container`.
#[inline]
pub fn compute_object_fit_rect(
    container: Rect,
    natural_w: u32,
    natural_h: u32,
    fit: strata_style::types::ObjectFit,
) -> Rect {
    if container.width <= 0.0 || container.height <= 0.0 || natural_w == 0 || natural_h == 0 {
        return container;
    }
    let nw = natural_w as f32;
    let nh = natural_h as f32;
    let scale = match fit {
        strata_style::types::ObjectFit::Fill => return container,
        strata_style::types::ObjectFit::Contain => {
            (container.width / nw).min(container.height / nh)
        }
        strata_style::types::ObjectFit::Cover => (container.width / nw).max(container.height / nh),
        strata_style::types::ObjectFit::None => 1.0,
        strata_style::types::ObjectFit::ScaleDown => {
            1.0_f32.min((container.width / nw).min(container.height / nh))
        }
    };
    let dw = nw * scale;
    let dh = nh * scale;
    let dx = container.x + (container.width - dw) * 0.5;
    let dy = container.y + (container.height - dh) * 0.5;
    Rect::new(dx, dy, dw, dh)
}

impl DrawCommand {
    /// Returns true if this command is a clipping push or pop instruction.
    #[inline]
    pub fn is_clip(&self) -> bool {
        matches!(
            self,
            Self::PushClip { .. }
                | Self::PopClip
                | Self::PushBackdropFilter { .. }
                | Self::PopBackdropFilter
                | Self::PushClipPath { .. }
                | Self::PopClipPath
        )
    }

    /// Returns true if this command mutates the render stack (push or pop).
    ///
    /// Stack commands must never be spatially culled, otherwise a pop would be
    /// executed without its matching push (for example a Cairo group pop with
    /// no group to pop).
    #[inline]
    pub fn is_state_command(&self) -> bool {
        matches!(
            self,
            Self::PushClip { .. }
                | Self::PopClip
                | Self::PushBackdropFilter { .. }
                | Self::PopBackdropFilter
                | Self::PushClipPath { .. }
                | Self::PopClipPath
                | Self::PushFilter { .. }
                | Self::PopFilter
                | Self::PushBlendMode { .. }
                | Self::PopBlendMode
                | Self::PushIsolation { .. }
                | Self::PopIsolation
                | Self::PushOpacity { .. }
                | Self::PopOpacity
                | Self::PushTransform { .. }
                | Self::PopTransform
        )
    }

    /// Returns the bounding rectangle for this drawing command, if applicable.
    pub fn bounds(&self) -> Option<Rect> {
        match self {
            Self::DrawRect { bounds, .. } => Some(*bounds),
            Self::DrawRoundedRect { bounds, .. } => Some(*bounds),
            Self::DrawShadow { bounds, shadow, .. } => {
                let spread = shadow.spread_radius + shadow.blur_radius;
                Some(Rect::new(
                    bounds.x + shadow.offset_x - spread,
                    bounds.y + shadow.offset_y - spread,
                    bounds.width + spread * 2.0,
                    bounds.height + spread * 2.0,
                ))
            }
            Self::DrawInsetShadow { bounds, .. } => Some(*bounds),
            Self::DrawLinearGradient { bounds, .. } => Some(*bounds),
            Self::DrawRadialGradient { bounds, .. } => Some(*bounds),
            Self::PushBackdropFilter { bounds, .. } => Some(*bounds),
            Self::PopBackdropFilter => None,
            Self::PushFilter { bounds, .. } => Some(*bounds),
            Self::PopFilter => None,
            Self::PushClipPath { bounds, .. } => Some(*bounds),
            Self::PopClipPath => None,
            Self::PushBlendMode { .. } | Self::PopBlendMode => None,
            Self::PushIsolation { .. } | Self::PopIsolation => None,
            Self::PushOpacity { .. } | Self::PopOpacity => None,
            Self::DrawBorder { bounds, .. } => Some(*bounds),
            Self::DrawText {
                origin,
                bounds_width,
                bounds_height,
                text,
                font_size,
                line_height,
                is_monospace,
                ..
            } => {
                let (w, h) = draw_text_paint_size(
                    text,
                    *bounds_width,
                    *bounds_height,
                    *font_size,
                    *line_height,
                    *is_monospace,
                );
                Some(Rect::new(origin.0, origin.1, w, h))
            }
            Self::DrawTextFragments { fragments } => {
                if fragments.is_empty() {
                    None
                } else {
                    let mut min_x = f32::MAX;
                    let mut min_y = f32::MAX;
                    let mut max_x = f32::MIN;
                    let mut max_y = f32::MIN;
                    for f in fragments {
                        min_x = min_x.min(f.bounds.x);
                        min_y = min_y.min(f.bounds.y);
                        max_x = max_x.max(f.bounds.x + f.bounds.width);
                        max_y = max_y.max(f.bounds.y + f.bounds.height);
                    }
                    Some(Rect::new(
                        min_x,
                        min_y,
                        (max_x - min_x).max(0.0),
                        (max_y - min_y).max(0.0),
                    ))
                }
            }
            Self::DrawViewport3D { bounds, .. } => Some(*bounds),
            Self::DrawCanvas2D { bounds, .. } => Some(*bounds),
            Self::DrawGpuSurface { bounds, .. } => Some(*bounds),
            Self::DrawSvgPath { bounds, .. } => Some(*bounds),
            Self::DrawGpuPath { bounds, .. } => Some(*bounds),
            Self::DrawImage { bounds, .. } => Some(*bounds),
            Self::PushClip { bounds, .. } => Some(*bounds),
            Self::PopClip => None,
            Self::PushTransform { .. } | Self::PopTransform => None,
        }
    }
}

/// Breaks and aligns [`DrawCommand::DrawText`] slices to fit `bounds_width` using `char_advance`,
/// returning `(x_offset, line_slice)` entries and the starting `y_offset` for vertical centering.
pub fn layout_draw_text_lines<'a>(
    text: &'a str,
    bounds_width: Option<f32>,
    bounds_height: Option<f32>,
    font_size: f32,
    line_height: f32,
    text_align: strata_style::TextAlign,
    mut char_advance: impl FnMut(char) -> f32,
) -> (Vec<(f32, &'a str)>, f32) {
    let max_w = bounds_width.filter(|w| w.is_finite() && *w > 0.0);
    let mut raw_lines: Vec<(&'a str, f32)> = Vec::new();
    for para in text.split('\n') {
        if let Some(limit) = max_w {
            let mut line_start = 0usize;
            let mut cur_w = 0.0f32;
            let mut last_break: Option<(usize, usize, f32)> = None;
            let mut in_ws = false;
            let mut ws_end_prev = 0usize;
            let mut ws_w_prev = 0.0f32;
            for (idx, ch) in para.char_indices() {
                let ch_end = idx + ch.len_utf8();
                let cw = char_advance(ch);
                if ch.is_whitespace() {
                    if !in_ws {
                        ws_end_prev = idx;
                        ws_w_prev = cur_w;
                        in_ws = true;
                    }
                    last_break = Some((ws_end_prev, ch_end, ws_w_prev));
                    cur_w += cw;
                } else {
                    in_ws = false;
                    if cur_w + cw > limit + 0.01 && idx > line_start {
                        if let Some((end_b, next_b, bw)) =
                            last_break.filter(|(eb, _, _)| *eb > line_start)
                        {
                            raw_lines.push((&para[line_start..end_b], bw));
                            line_start = next_b;
                            cur_w = para[line_start..ch_end]
                                .chars()
                                .map(&mut char_advance)
                                .sum();
                            last_break = None;
                        } else {
                            raw_lines.push((&para[line_start..idx], cur_w));
                            line_start = idx;
                            cur_w = cw;
                            last_break = None;
                        }
                    } else {
                        cur_w += cw;
                    }
                }
            }
            raw_lines.push((&para[line_start..], cur_w));
        } else {
            let w: f32 = para.chars().map(&mut char_advance).sum();
            raw_lines.push((para, w));
        }
    }

    let aligned: Vec<(f32, &'a str)> = raw_lines
        .into_iter()
        .map(|(line, lw)| {
            let ox = match (max_w, text_align) {
                (Some(limit), strata_style::TextAlign::Center) => ((limit - lw) * 0.5).max(0.0),
                (Some(limit), strata_style::TextAlign::Right) => (limit - lw).max(0.0),
                _ => 0.0,
            };
            (ox, line)
        })
        .collect();

    let single_line_h = effective_draw_text_line_height(font_size, line_height);
    let total_text_h = aligned.len().max(1) as f32 * single_line_h;
    let start_y_offset = bounds_height
        .map(|bh| ((bh.max(single_line_h) - total_text_h) * 0.5).max(0.0))
        .unwrap_or(0.0);

    (aligned, start_y_offset)
}

/// Resolves a `DrawText` `line_height` field (multiplier if `<= 4.0`, pixel distance if `> 4.0`).
#[inline]
pub fn effective_draw_text_line_height(font_size: f32, line_height: f32) -> f32 {
    if line_height <= 0.0 || !line_height.is_finite() {
        font_size * 1.2
    } else if line_height <= 4.0 {
        font_size * line_height
    } else {
        line_height
    }
}

/// Computes a conservative `(width, height)` bounding size for a [`DrawCommand::DrawText`]
/// command, accounting for explicit newlines and word-wrapping within `bounds_width` so
/// 64x64 dirty-tile hashing, tile culling, and clip culling never underestimate multiline text.
pub fn draw_text_paint_size(
    text: &str,
    bounds_width: Option<f32>,
    bounds_height: Option<f32>,
    font_size: f32,
    line_height: f32,
    is_monospace: bool,
) -> (f32, f32) {
    let fs = if font_size.is_finite() && font_size > 0.0 {
        font_size
    } else {
        14.0
    };
    let line_step = effective_draw_text_line_height(fs, line_height).max(fs);
    let max_w = bounds_width.filter(|w| w.is_finite() && *w > 0.0);

    let ascii_w = if is_monospace { fs * 0.65 } else { fs * 0.64 };
    let wide_ascii_w = if is_monospace { fs * 0.65 } else { fs * 0.85 };
    let non_ascii_w = fs * 1.05;

    let mut total_lines = 0usize;
    let mut max_line_w = 0.0f32;
    let mut max_para_chars = 0usize;
    let mut para_count = 0usize;

    for para in text.split('\n') {
        para_count += 1;
        let mut para_chars = 0usize;
        let mut para_w = 0.0f32;
        for ch in para.chars() {
            para_chars += 1;
            para_w += if ch == '\t' {
                ascii_w * 4.0
            } else if ch.is_ascii_uppercase() || matches!(ch, 'm' | 'w' | '@' | '%' | '&') {
                wide_ascii_w
            } else if ch.is_ascii() {
                ascii_w
            } else {
                non_ascii_w
            };
        }
        max_para_chars = max_para_chars.max(para_chars);

        if let Some(limit) = max_w {
            max_line_w = max_line_w.max(limit);
            if para.is_empty() {
                total_lines += 1;
            } else {
                // Account for word-wrap slack (~22%) where Pango breaks at whitespace
                // before reaching `limit`, ensuring estimated wrapped lines >= actual lines.
                let eff_limit = (limit * 0.78).max(ascii_w);
                let wrapped = ((para_w / eff_limit).ceil() as usize).max(1);
                total_lines += wrapped;
            }
        } else {
            max_line_w = max_line_w.max(para_w);
            total_lines += 1;
        }
    }

    let line_count = total_lines.max(para_count).max(1);
    let est_w = if let Some(limit) = max_w {
        limit.max(max_line_w)
    } else {
        max_line_w.max(max_para_chars as f32 * fs * 0.72)
    };
    let est_h = (line_count as f32 * line_step) + (line_step * 0.5);
    let final_h = bounds_height
        .filter(|bh| bh.is_finite() && *bh > 0.0)
        .map_or(est_h, |bh| bh.max(est_h));
    (est_w, final_h)
}

/// A serialized sequence of render instructions for a single frame.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DisplayList {
    pub commands: Vec<DrawCommand>,
}

impl DisplayList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, cmd: DrawCommand) {
        self.commands.push(cmd);
    }

    pub fn commands(&self) -> &[DrawCommand] {
        &self.commands
    }

    pub fn clear(&mut self) {
        self.commands.clear();
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Removes redundant `PushClip`/`PopClip` and `PushTransform`/`PopTransform` pairs:
    /// 1. Empty clips (`PushClip` immediately followed by `PopClip`).
    /// 2. Superset nested clips (`inner` has zero border radius and contains the outer clip rect).
    /// 3. Contained-content clips (zero border radius, every command inside is bounded and fits within `bounds`).
    /// 4. Adjacent identical `PopClip`/`PushClip` and `PopTransform`/`PushTransform` pairs.
    ///
    /// Must not be used on display lists whose command indices are recorded in paint slots; use
    /// [`Self::coalesce_redundant_clips_with_slots`] when slot indices must remain valid.
    pub fn coalesce_redundant_clips(&mut self) {
        let mut no_iso = [];
        let mut no_scroll = [];
        let mut no_c2d = [];
        self.coalesce_redundant_clips_with_slots(&mut no_iso, &mut no_scroll, &mut no_c2d);
    }

    /// Runs redundant clip/transform elision while remapping all paint slot indices and preventing
    /// contained-content clip elision across `ScrollPaintSlot` / `IsolatedPaintSlot` boundaries.
    pub fn coalesce_redundant_clips_with_slots(
        &mut self,
        isolated: &mut [IsolatedPaintSlot],
        scroll: &mut [ScrollPaintSlot],
        canvas2d: &mut [Canvas2DPaintSlot],
    ) {
        let mut no_nodes = [];
        self.coalesce_redundant_clips_with_all_slots(isolated, scroll, canvas2d, &mut no_nodes);
    }

    /// Runs redundant clip/transform elision while remapping isolated, scroll, Canvas2D, and
    /// per-node paint slot indices and keeping every recorded slot clip/transform-balanced.
    pub fn coalesce_redundant_clips_with_all_slots(
        &mut self,
        isolated: &mut [IsolatedPaintSlot],
        scroll: &mut [ScrollPaintSlot],
        canvas2d: &mut [Canvas2DPaintSlot],
        nodes: &mut [NodePaintSlot],
    ) {
        self.coalesce_redundant_clips_inner(isolated, scroll, canvas2d, nodes, &[]);
    }

    pub(crate) fn coalesce_redundant_clips_inner(
        &mut self,
        isolated: &mut [IsolatedPaintSlot],
        scroll: &mut [ScrollPaintSlot],
        canvas2d: &mut [Canvas2DPaintSlot],
        nodes: &mut [NodePaintSlot],
        scrollbars: &[ScrollbarOverlay],
    ) {
        #[inline]
        fn is_zero_radius(r: strata_style::types::BorderRadius) -> bool {
            r.top_left <= 0.001
                && r.top_right <= 0.001
                && r.bottom_right <= 0.001
                && r.bottom_left <= 0.001
        }
        #[inline]
        fn rect_contains(outer: Rect, inner: Rect) -> bool {
            const EPS: f32 = 0.01;
            inner.x >= outer.x - EPS
                && inner.y >= outer.y - EPS
                && inner.x + inner.width <= outer.x + outer.width + EPS
                && inner.y + inner.height <= outer.y + outer.height + EPS
        }

        // Collect dynamic-layout slot ranges (isolated/scroll + in-place mutated scrollbar thumbs)
        // whose contents may shift/overflow on future ticks so contained-content elision never
        // removes a clip wrapping them.
        let mut slot_ranges: Vec<(usize, usize)> = Vec::with_capacity(isolated.len() + scroll.len() * 2);
        for s in isolated.iter() {
            slot_ranges.push((s.start, s.end));
        }
        for s in scroll.iter() {
            slot_ranges.push((s.start, s.end));
            if let Some(ti) = s.thumb_cmd_idx {
                slot_ranges.push((ti, ti + 1));
            }
        }
        // Also collect all splittable slot ranges (including NodePaintSlot) so we never elide a
        // clip pair whose open and close straddle a slot edge.
        let mut all_slot_ranges: Vec<(usize, usize)> =
            Vec::with_capacity(slot_ranges.len() + nodes.len());
        all_slot_ranges.extend_from_slice(&slot_ranges);
        for s in nodes.iter() {
            all_slot_ranges.push((s.start, s.end));
        }
        let spans_any_slot = |open: usize, close: usize| -> bool {
            slot_ranges
                .iter()
                .any(|&(s, e)| s > open && s <= close || e > open && e <= close)
        };

        // Pass 1: Elide empty, superset-nested, and contained-content PushClip/PopClip pairs.
        // Never elide clips around transformed geometry, SVG/GPU paths, shadows, text, layers,
        // scrollbar overlay thumbs, or any command whose post-transform paint AABB is not
        // strictly proven inside the clip.
        let n = self.commands.len();
        let mut keep = vec![true; n];
        let mut pinned_scrollbar_ranges: Vec<(usize, usize)> = Vec::new();
        struct ClipFrame {
            idx: usize,
            bounds: Rect,
            zero_radius: bool,
            transform_depth: usize,
            all_children_contained: bool,
            elided_as_superset_or_empty: bool,
            pinned_scrollbar: bool,
        }
        let mut stack: Vec<ClipFrame> = Vec::new();
        let mut transform_depth = 0usize;
        for i in 0..n {
            match &self.commands[i] {
                DrawCommand::PushClip { bounds, radius } => {
                    let is_scrollbar_clip = !scrollbars.is_empty()
                        && i + 2 < n
                        && matches!(self.commands[i + 2], DrawCommand::PopClip)
                        && match &self.commands[i + 1] {
                            DrawCommand::DrawRoundedRect { bounds: tb, .. } => scrollbars
                                .iter()
                                .any(|b| b.clip_bounds == *bounds && b.thumb_bounds == *tb),
                            _ => false,
                        };
                    if is_scrollbar_clip {
                        pinned_scrollbar_ranges.push((i, i + 3));
                    }
                    let zero_r = is_zero_radius(*radius);
                    let superset = !is_scrollbar_clip
                        && zero_r
                        && transform_depth == 0
                        && stack
                            .iter()
                            .rev()
                            .find(|f| !f.elided_as_superset_or_empty)
                            .is_some_and(|outer| {
                                // Only elide when the inner zero-radius clip is a superset of an
                                // enclosing clip (i.e., `*bounds` completely contains `outer.bounds`).
                                outer.transform_depth == 0 && rect_contains(*bounds, outer.bounds)
                            });
                    stack.push(ClipFrame {
                        idx: i,
                        bounds: *bounds,
                        zero_radius: zero_r,
                        transform_depth,
                        all_children_contained: !is_scrollbar_clip && zero_r && transform_depth == 0,
                        elided_as_superset_or_empty: superset,
                        pinned_scrollbar: is_scrollbar_clip,
                    });
                }
                DrawCommand::PopClip => {
                    if let Some(frame) = stack.pop() {
                        let is_empty = frame.idx + 1 == i;
                        let contained_ok = !frame.pinned_scrollbar
                            && frame.zero_radius
                            && frame.transform_depth == 0
                            && frame.all_children_contained
                            && !spans_any_slot(frame.idx, i);
                        if !frame.pinned_scrollbar
                            && (is_empty || frame.elided_as_superset_or_empty || contained_ok)
                        {
                            // Only drop if it does not split a slot across one endpoint.
                            let crosses_slot = all_slot_ranges.iter().any(|&(s, e)| {
                                (frame.idx < s && s <= i && e > i + 1)
                                    || (frame.idx >= s && frame.idx < e && i >= e)
                            });
                            if !crosses_slot {
                                keep[frame.idx] = false;
                                keep[i] = false;
                            }
                        }
                        // Propagate containment conservatism up to parent clip frames.
                        if let Some(parent) = stack.last_mut() {
                            if !frame.all_children_contained
                                && !rect_contains(parent.bounds, frame.bounds)
                            {
                                parent.all_children_contained = false;
                            }
                        }
                    }
                }
                DrawCommand::PushTransform { .. } => {
                    transform_depth += 1;
                    for f in &mut stack {
                        f.all_children_contained = false;
                    }
                }
                DrawCommand::PopTransform => {
                    transform_depth = transform_depth.saturating_sub(1);
                    for f in &mut stack {
                        f.all_children_contained = false;
                    }
                }
                DrawCommand::DrawRect { bounds, .. }
                | DrawCommand::DrawRoundedRect { bounds, .. }
                | DrawCommand::DrawBorder { bounds, .. }
                | DrawCommand::DrawLinearGradient { bounds, .. }
                | DrawCommand::DrawRadialGradient { bounds, .. }
                | DrawCommand::DrawImage { bounds, .. } => {
                    for f in &mut stack {
                        if !f.all_children_contained {
                            continue;
                        }
                        if transform_depth > 0 || !rect_contains(f.bounds, *bounds) {
                            f.all_children_contained = false;
                        }
                    }
                }
                // Conservatively preserve clips around SVG/GPU paths, shadows, text, layers,
                // filters, clip-paths, Canvas2D, GPU surfaces, 3D viewports, and anything else.
                _ => {
                    for f in &mut stack {
                        f.all_children_contained = false;
                    }
                }
            }
        }

        // Rebuild command vec and build old->new index map (prefix sum of kept items).
        let old_cmds = std::mem::take(&mut self.commands);
        let mut remap = vec![0usize; n + 1];
        let mut mid: Vec<DrawCommand> = Vec::with_capacity(n);
        for (i, cmd) in old_cmds.into_iter().enumerate() {
            remap[i] = mid.len();
            if keep[i] {
                mid.push(cmd);
            }
        }
        remap[n] = mid.len();

        // Remap slot indices after Pass 1.
        for s in isolated.iter_mut() {
            s.start = remap[s.start.min(n)];
            s.end = remap[s.end.min(n)];
        }
        for s in scroll.iter_mut() {
            s.start = remap[s.start.min(n)];
            s.end = remap[s.end.min(n)];
            if let Some(ref mut ti) = s.thumb_cmd_idx {
                *ti = remap[(*ti).min(n)];
            }
        }
        for c in canvas2d.iter_mut() {
            c.cmd_idx = remap[c.cmd_idx.min(n)];
        }
        for ns in nodes.iter_mut() {
            ns.start = remap[ns.start.min(n)];
            ns.end = remap[ns.end.min(n)];
        }

        // Pass 2: Adjacent identical PopClip/PushClip and PopTransform/PushTransform coalescing.
        // Recompute slot boundaries in post-Pass-1 coordinates (including NodePaintSlot edges so
        // splicing any recorded node slice remains strictly clip/transform-balanced).
        let mut mid_boundaries: Vec<usize> =
            Vec::with_capacity(isolated.len() * 2 + scroll.len() * 2 + nodes.len() * 2);
        for s in isolated.iter() {
            mid_boundaries.push(s.start);
            mid_boundaries.push(s.end);
        }
        for s in scroll.iter() {
            mid_boundaries.push(s.start);
            mid_boundaries.push(s.end);
        }
        for ns in nodes.iter() {
            mid_boundaries.push(ns.start);
            mid_boundaries.push(ns.end);
        }
        for &(ps, pe) in &pinned_scrollbar_ranges {
            mid_boundaries.push(remap[ps.min(n)]);
            mid_boundaries.push(remap[pe.min(n)]);
        }
        for s in scroll.iter() {
            if let Some(ti) = s.thumb_cmd_idx {
                if ti > 0 {
                    mid_boundaries.push(ti - 1);
                }
                mid_boundaries.push(ti + 2);
            }
        }
        mid_boundaries.sort_unstable();
        mid_boundaries.dedup();
        let at_mid_boundary = |idx: usize| mid_boundaries.binary_search(&idx).is_ok();

        let mn = mid.len();
        let mut keep2 = vec![true; mn];
        let mut out: Vec<DrawCommand> = Vec::with_capacity(mn);
        let mut out_old_idx: Vec<usize> = Vec::with_capacity(mn);
        let mut open_clips: Vec<DrawCommand> = Vec::new();
        let mut open_txs: Vec<DrawCommand> = Vec::new();
        let mut popped: Vec<(DrawCommand, usize)> = Vec::new();

        for (i, cmd) in mid.into_iter().enumerate() {
            match cmd {
                DrawCommand::PushClip { .. } => {
                    if !at_mid_boundary(i)
                        && matches!(out.last(), Some(DrawCommand::PopClip))
                        && popped.last().is_some_and(|(p, _)| p == &cmd)
                    {
                        let (_, pop_i) = popped.pop().unwrap();
                        keep2[pop_i] = false;
                        keep2[i] = false;
                        out.pop();
                        out_old_idx.pop();
                        open_clips.push(cmd);
                    } else {
                        popped.clear();
                        open_clips.push(cmd.clone());
                        out.push(cmd);
                        out_old_idx.push(i);
                    }
                }
                DrawCommand::PushTransform { .. } => {
                    if !at_mid_boundary(i)
                        && matches!(out.last(), Some(DrawCommand::PopTransform))
                        && popped.last().is_some_and(|(p, _)| p == &cmd)
                    {
                        let (_, pop_i) = popped.pop().unwrap();
                        keep2[pop_i] = false;
                        keep2[i] = false;
                        out.pop();
                        out_old_idx.pop();
                        open_txs.push(cmd);
                    } else {
                        popped.clear();
                        open_txs.push(cmd.clone());
                        out.push(cmd);
                        out_old_idx.push(i);
                    }
                }
                DrawCommand::PopClip => {
                    if !at_mid_boundary(i) {
                        match open_clips.pop() {
                            Some(push) => popped.push((push, i)),
                            None => popped.clear(),
                        }
                    } else {
                        open_clips.pop();
                        popped.clear();
                    }
                    out.push(cmd);
                    out_old_idx.push(i);
                }
                DrawCommand::PopTransform => {
                    if !at_mid_boundary(i) {
                        match open_txs.pop() {
                            Some(push) => popped.push((push, i)),
                            None => popped.clear(),
                        }
                    } else {
                        open_txs.pop();
                        popped.clear();
                    }
                    out.push(cmd);
                    out_old_idx.push(i);
                }
                other => {
                    popped.clear();
                    out.push(other);
                    out_old_idx.push(i);
                }
            }
        }

        let mut remap2 = vec![0usize; mn + 1];
        let mut cursor = 0usize;
        for i in 0..mn {
            remap2[i] = cursor;
            if keep2[i] {
                cursor += 1;
            }
        }
        remap2[mn] = cursor;
        for s in isolated.iter_mut() {
            s.start = remap2[s.start.min(mn)];
            s.end = remap2[s.end.min(mn)];
        }
        for s in scroll.iter_mut() {
            s.start = remap2[s.start.min(mn)];
            s.end = remap2[s.end.min(mn)];
            if let Some(ref mut ti) = s.thumb_cmd_idx {
                *ti = remap2[(*ti).min(mn)];
            }
        }
        for c in canvas2d.iter_mut() {
            c.cmd_idx = remap2[c.cmd_idx.min(mn)];
        }
        for ns in nodes.iter_mut() {
            ns.start = remap2[ns.start.min(mn)];
            ns.end = remap2[ns.end.min(mn)];
        }

        self.commands = out;
    }
}

/// Tracks damaged (dirty) screen regions across frames to minimize redraw overhead.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DamageTracker {
    pub dirty_rects: Vec<Rect>,
}

impl DamageTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_damage(&mut self, rect: Rect) {
        if rect.width > 0.0 && rect.height > 0.0 {
            self.dirty_rects.push(rect);
        }
    }

    /// Computes the minimal bounding rectangle covering all dirty regions.
    pub fn bounding_damage(&self) -> Option<Rect> {
        if self.dirty_rects.is_empty() {
            return None;
        }

        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;

        for r in &self.dirty_rects {
            min_x = min_x.min(r.x);
            min_y = min_y.min(r.y);
            max_x = max_x.max(r.max_x());
            max_y = max_y.max(r.max_y());
        }

        Some(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
    }

    /// Hierarchically clusters dirty rects into isolated non-overlapping bounding regions.
    ///
    /// Prevents disjoint localized damage (e.g., caret blink at top-left, button ripple at bottom-right)
    /// from inflating into a catastrophic full-canvas bounding box.
    pub fn cluster_damage_rects(&self) -> Vec<Rect> {
        if self.dirty_rects.is_empty() {
            return Vec::new();
        }

        let mut clusters: Vec<Rect> = Vec::new();
        for &r in &self.dirty_rects {
            let mut merged = false;
            for cluster in &mut clusters {
                // If rects intersect or are within a close margin (16px), merge them
                let expanded = Rect::new(
                    cluster.x - 16.0,
                    cluster.y - 16.0,
                    cluster.width + 32.0,
                    cluster.height + 32.0,
                );
                if expanded.intersect(r).is_some() {
                    let min_x = cluster.x.min(r.x);
                    let min_y = cluster.y.min(r.y);
                    let max_x = cluster.max_x().max(r.max_x());
                    let max_y = cluster.max_y().max(r.max_y());
                    *cluster = Rect::new(min_x, min_y, max_x - min_x, max_y - min_y);
                    merged = true;
                    break;
                }
            }
            if !merged {
                clusters.push(r);
            }
        }
        clusters
    }

    pub fn reset(&mut self) {
        self.dirty_rects.clear();
    }
}

/// Precomputed scrollbar thumb overlay bound to a specific scroll container [`LayoutNode`]
/// so [`Compositor`] emits it inline inside that container's stacking context and clip bounds.
#[derive(Debug, Clone, Copy)]
pub struct ScrollbarOverlay {
    /// Pointer identity (`node as *const LayoutNode as usize`) of the owning scroll container.
    pub node_ptr: usize,
    /// Clip bounds in the owning container's coordinate space.
    pub clip_bounds: Rect,
    /// Clip corner radius.
    pub clip_radius: BorderRadius,
    /// Thumb rectangle in the owning container's coordinate space.
    pub thumb_bounds: Rect,
    /// Thumb fill color (including hover/active alpha).
    pub color: Color,
    /// Thumb corner radius.
    pub thumb_radius: BorderRadius,
}

/// Compiles a `LayoutNode` tree into a `DisplayList` following CSS 2.1 Appendix E.
pub struct Compositor;

impl Compositor {
    /// Compiles a layout tree root into an ordered DisplayList.
    pub fn build_display_list(root: &LayoutNode) -> DisplayList {
        Self::build_display_list_with_viewport(root, None)
    }

    #[inline]
    fn cull_rect_for_viewport(viewport: Option<Rect>) -> Option<Rect> {
        viewport.map(|vp| {
            let buffer_y = 1200.0;
            let buffer_x = 300.0;
            Rect::new(
                vp.x - buffer_x,
                vp.y - buffer_y,
                vp.width + buffer_x * 2.0,
                vp.height + buffer_y * 2.0,
            )
        })
    }

    #[inline]
    fn has_scrollbar(node: &LayoutNode, scrollbars: &[ScrollbarOverlay]) -> bool {
        if scrollbars.is_empty() {
            return false;
        }
        let ptr = node as *const LayoutNode as usize;
        scrollbars.iter().any(|bar| bar.node_ptr == ptr)
    }

    #[inline]
    fn emit_node_scrollbar(
        node: &LayoutNode,
        list: &mut DisplayList,
        scrollbars: &[ScrollbarOverlay],
    ) {
        if scrollbars.is_empty() {
            return;
        }
        let ptr = node as *const LayoutNode as usize;
        for bar in scrollbars {
            if bar.node_ptr == ptr {
                list.push(DrawCommand::PushClip {
                    bounds: bar.clip_bounds,
                    radius: bar.clip_radius,
                });
                list.push(DrawCommand::DrawRoundedRect {
                    bounds: bar.thumb_bounds,
                    color: bar.color,
                    border_radius: bar.thumb_radius,
                    border_width: EdgeInsets::all(0.0),
                    border_color: None,
                });
                list.push(DrawCommand::PopClip);
                break;
            }
        }
    }

    /// Compiles a layout tree root into an ordered DisplayList with spatial viewport culling.
    /// Elements outside the active viewport buffer zone are culled from command emission.
    pub fn build_display_list_with_viewport(
        root: &LayoutNode,
        viewport: Option<Rect>,
    ) -> DisplayList {
        Self::build_display_list_with_scrollbars(root, viewport, &[])
    }

    /// Compiles a layout tree root (including Top-Layer portals) into a DisplayList while emitting
    /// each scroll container's scrollbar thumb inline inside its own stacking context and clip bounds.
    pub fn build_display_list_with_scrollbars(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> DisplayList {
        let mut list = DisplayList::new();
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        Self::paint_stacking_context_guarded_with_scrollbars(
            root, &mut list, cull_rect, scrollbars, 0,
        );
        list.coalesce_redundant_clips_inner(&mut [], &mut [], &mut [], &mut [], scrollbars);
        list
    }

    /// Compiles only the document stacking contexts (excluding Top-Layer `<Portal>` overlays)
    /// so document scrollbars can be emitted before Top-Layer overlays are composited.
    pub fn build_document_display_list_with_viewport(
        root: &LayoutNode,
        viewport: Option<Rect>,
    ) -> DisplayList {
        Self::build_document_display_list_with_scrollbars(root, viewport, &[])
    }

    /// Compiles only the document stacking contexts (excluding Top-Layer `<Portal>` overlays),
    /// emitting each document scroll container's scrollbar thumb inline inside its stacking context.
    pub fn build_document_display_list_with_scrollbars(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> DisplayList {
        let mut list = DisplayList::new();
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        Self::paint_stacking_context_inner(
            root,
            &mut list,
            cull_rect,
            cull_rect,
            &[],
            true,
            scrollbars,
            0,
            None,
        );
        list.coalesce_redundant_clips_inner(&mut [], &mut [], &mut [], &mut [], scrollbars);
        list
    }

    /// Compiles the document stacking contexts and records exact command ranges for each
    /// non-top-layer isolated relayout stacking context (e.g., `position: fixed` HUD overlays)
    /// so subsequent isolated boundary updates can splice ONLY the dirty overlay's draw commands.
    pub fn build_document_display_list_with_scrollbars_and_slots(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<IsolatedPaintSlot>) {
        let (list, isolated, _scroll) =
            Self::build_document_display_list_with_scrollbars_and_all_slots(
                root, viewport, scrollbars,
            );
        (list, isolated)
    }

    /// Compiles the document stacking contexts and records exact command ranges for both
    /// isolated relayout stacking contexts (`IsolatedPaintSlot`) and eligible scroll containers
    /// (`ScrollPaintSlot`) so isolated HUD updates and scroll ticks can splice ONLY their dirty
    /// subtrees without recompiling clean siblings.
    pub fn build_document_display_list_with_scrollbars_and_all_slots(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<IsolatedPaintSlot>, Vec<ScrollPaintSlot>) {
        let (list, isolated, scroll, _canvas2d) =
            Self::build_document_display_list_with_all_slots_and_canvases(
                root, viewport, scrollbars,
            );
        (list, isolated, scroll)
    }

    /// Compiles the document stacking contexts and records command slots for isolated stacking
    /// contexts, scroll containers, and callback-driven `<Canvas2D>` elements so lightweight
    /// dirty-canvas repaints can update `DrawCommand::DrawCanvas2D` commands in place.
    pub fn build_document_display_list_with_all_slots_and_canvases(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
    ) {
        let (list, isolated, scroll, canvas2d, _nodes) =
            Self::build_document_display_list_with_all_slots_and_nodes(root, viewport, scrollbars);
        (list, isolated, scroll, canvas2d)
    }

    /// Compiles the document stacking contexts and records command slots for isolated stacking
    /// contexts, scroll containers, callback-driven `<Canvas2D>` elements, and per-node hoverable/
    /// transitionable [`NodePaintSlot`]s so hover and transition-colors updates can patch only the
    /// affected 1–2 node slices in place without recompiling the document or portals.
    pub fn build_document_display_list_with_all_slots_and_nodes(
        root: &LayoutNode,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
        Vec<NodePaintSlot>,
    ) {
        let mut list = DisplayList::new();
        let mut isolated = Vec::new();
        let mut scroll = Vec::new();
        let mut canvas2d = Vec::new();
        let mut nodes = Vec::new();
        let mut recorder = SlotRecorder {
            isolated: &mut isolated,
            scroll: &mut scroll,
            canvas2d: &mut canvas2d,
            nodes: &mut nodes,
        };
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        Self::paint_stacking_context_inner(
            root,
            &mut list,
            cull_rect,
            cull_rect,
            &[],
            true,
            scrollbars,
            0,
            Some(&mut recorder),
        );
        list.coalesce_redundant_clips_inner(
            &mut isolated,
            &mut scroll,
            &mut canvas2d,
            &mut nodes,
            scrollbars,
        );
        (list, isolated, scroll, canvas2d, nodes)
    }

    /// Re-paints a single isolated stacking context node using the exact clip/cull/depth context
    /// captured during the last full document compile.
    pub fn paint_isolated_slot(
        node: &LayoutNode,
        slot: &IsolatedPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<IsolatedPaintSlot>) {
        let (list, child_slots, _child_canvas2d) =
            Self::paint_isolated_slot_with_canvases(node, slot, scrollbars);
        (list, child_slots)
    }

    /// Re-paints a single isolated stacking context node and also returns any callback-driven
    /// [`Canvas2DPaintSlot`]s emitted inside the re-painted subtree.
    pub fn paint_isolated_slot_with_canvases(
        node: &LayoutNode,
        slot: &IsolatedPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<IsolatedPaintSlot>, Vec<Canvas2DPaintSlot>) {
        let (list, child_slots, _child_scroll, child_canvas2d, _child_nodes) =
            Self::paint_isolated_slot_with_all_slots(node, slot, scrollbars);
        (list, child_slots, child_canvas2d)
    }

    /// Re-paints a single isolated stacking context node and returns all nested isolated, scroll,
    /// Canvas2D, and per-node paint slots emitted inside the re-painted subtree.
    pub fn paint_isolated_slot_with_all_slots(
        node: &LayoutNode,
        slot: &IsolatedPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
        Vec<NodePaintSlot>,
    ) {
        let mut list = DisplayList::new();
        let mut child_slots = Vec::new();
        let mut child_scroll = Vec::new();
        let mut child_canvas2d = Vec::new();
        let mut child_nodes = Vec::new();
        let mut recorder = SlotRecorder {
            isolated: &mut child_slots,
            scroll: &mut child_scroll,
            canvas2d: &mut child_canvas2d,
            nodes: &mut child_nodes,
        };
        Self::paint_stacking_context_inner(
            node,
            &mut list,
            slot.cull,
            slot.root_cull,
            &slot.inherited_steps,
            false,
            scrollbars,
            slot.depth,
            Some(&mut recorder),
        );
        (list, child_slots, child_scroll, child_canvas2d, child_nodes)
    }

    /// Re-paints a single scrollable container slot using the exact clip/cull/depth context
    /// captured during the last full document compile.
    pub fn paint_scroll_slot(
        node: &LayoutNode,
        slot: &ScrollPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<IsolatedPaintSlot>, Vec<ScrollPaintSlot>) {
        let (list, isolated, scroll, _canvas2d) =
            Self::paint_scroll_slot_with_canvases(node, slot, scrollbars);
        (list, isolated, scroll)
    }

    /// Re-paints a single scrollable container slot and also returns any callback-driven
    /// [`Canvas2DPaintSlot`]s emitted inside the scrolled subtree.
    pub fn paint_scroll_slot_with_canvases(
        node: &LayoutNode,
        slot: &ScrollPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
    ) {
        let (list, isolated, scroll, canvas2d, _nodes) =
            Self::paint_scroll_slot_with_all_slots(node, slot, scrollbars);
        (list, isolated, scroll, canvas2d)
    }

    /// Re-paints a single scrollable container slot and returns all nested isolated, scroll,
    /// Canvas2D, and per-node paint slots emitted inside the scrolled subtree.
    pub fn paint_scroll_slot_with_all_slots(
        node: &LayoutNode,
        slot: &ScrollPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
        Vec<NodePaintSlot>,
    ) {
        let mut list = DisplayList::new();
        let mut isolated = Vec::new();
        let mut scroll = Vec::new();
        let mut canvas2d = Vec::new();
        let mut nodes = Vec::new();
        let mut recorder = SlotRecorder {
            isolated: &mut isolated,
            scroll: &mut scroll,
            canvas2d: &mut canvas2d,
            nodes: &mut nodes,
        };
        if slot.is_stacking_context {
            Self::paint_stacking_context_inner(
                node,
                &mut list,
                slot.cull,
                slot.root_cull,
                &slot.inherited_steps,
                false,
                scrollbars,
                slot.depth,
                Some(&mut recorder),
            );
        } else {
            Self::paint_node_content_inner(
                node,
                &mut list,
                slot.cull,
                slot.skip_hoisted,
                scrollbars,
                slot.depth,
                Some(&mut recorder),
            );
        }
        (list, isolated, scroll, canvas2d, nodes)
    }

    /// Re-paints a single recorded [`NodePaintSlot`] using the exact paint/cull/clip context
    /// captured during display-list compilation, returning its replacement draw commands and any
    /// nested slots emitted within the node's subtree.
    pub fn paint_node_slot_full(
        node: &LayoutNode,
        slot: &NodePaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
        Vec<NodePaintSlot>,
    ) {
        let mut list = DisplayList::new();
        let mut isolated = Vec::new();
        let mut scroll = Vec::new();
        let mut canvas2d = Vec::new();
        let mut nodes = Vec::new();
        let mut recorder = SlotRecorder {
            isolated: &mut isolated,
            scroll: &mut scroll,
            canvas2d: &mut canvas2d,
            nodes: &mut nodes,
        };
        if slot.is_stacking_context {
            Self::paint_stacking_context_inner(
                node,
                &mut list,
                slot.cull,
                slot.root_cull,
                &slot.inherited_steps,
                false,
                scrollbars,
                slot.depth,
                Some(&mut recorder),
            );
        } else {
            Self::paint_node_content_inner(
                node,
                &mut list,
                slot.cull,
                slot.skip_hoisted,
                scrollbars,
                slot.depth,
                Some(&mut recorder),
            );
        }
        list.coalesce_redundant_clips_inner(
            &mut isolated,
            &mut scroll,
            &mut canvas2d,
            &mut nodes,
            scrollbars,
        );
        (list, isolated, scroll, canvas2d, nodes)
    }

    /// Appends all Top-Layer `<Portal>` overlays to an existing DisplayList.
    pub fn append_top_layer_portals(
        root: &LayoutNode,
        list: &mut DisplayList,
        viewport: Option<Rect>,
    ) {
        Self::append_top_layer_portals_with_scrollbars(root, list, viewport, &[]);
    }

    /// Appends all Top-Layer `<Portal>` overlays to an existing DisplayList while emitting
    /// portal scroll container thumbs inline inside each portal's stacking context.
    pub fn append_top_layer_portals_with_scrollbars(
        root: &LayoutNode,
        list: &mut DisplayList,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
    ) {
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        Self::paint_top_layer_portals(root, list, cull_rect, scrollbars, None, None, None);
    }

    /// Appends all Top-Layer `<Portal>` overlays to `list` and appends any callback-driven
    /// [`Canvas2DPaintSlot`]s inside portals to `canvas2d_slots`.
    pub fn append_top_layer_portals_with_scrollbars_and_canvases(
        root: &LayoutNode,
        list: &mut DisplayList,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
        canvas2d_slots: &mut Vec<Canvas2DPaintSlot>,
    ) {
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        Self::paint_top_layer_portals(
            root,
            list,
            cull_rect,
            scrollbars,
            Some(canvas2d_slots),
            None,
            None,
        );
    }

    /// Appends all Top-Layer `<Portal>` overlays to `list`, recording exact [`PortalPaintSlot`]
    /// command ranges for each portal root alongside any callback-driven [`Canvas2DPaintSlot`]s
    /// so portal-local hover and transition updates can patch only the affected portal in place.
    pub fn append_top_layer_portals_with_slots(
        root: &LayoutNode,
        list: &mut DisplayList,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
        canvas2d_slots: &mut Vec<Canvas2DPaintSlot>,
    ) -> Vec<PortalPaintSlot> {
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        let mut portal_slots = Vec::new();
        Self::paint_top_layer_portals(
            root,
            list,
            cull_rect,
            scrollbars,
            Some(canvas2d_slots),
            Some(&mut portal_slots),
            None,
        );
        portal_slots
    }

    /// Appends all Top-Layer `<Portal>` overlays to `list`, recording [`PortalPaintSlot`]s,
    /// [`Canvas2DPaintSlot`]s, and per-node [`NodePaintSlot`]s inside portals so hovering an item
    /// inside a large `<Portal>` dropdown patches only that single item slice in place.
    pub fn append_top_layer_portals_with_all_slots(
        root: &LayoutNode,
        list: &mut DisplayList,
        viewport: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
        canvas2d_slots: &mut Vec<Canvas2DPaintSlot>,
        node_slots: &mut Vec<NodePaintSlot>,
    ) -> Vec<PortalPaintSlot> {
        let cull_rect = Self::cull_rect_for_viewport(viewport);
        let mut portal_slots = Vec::new();
        Self::paint_top_layer_portals(
            root,
            list,
            cull_rect,
            scrollbars,
            Some(canvas2d_slots),
            Some(&mut portal_slots),
            Some(node_slots),
        );
        portal_slots
    }

    /// Re-paints a single Top-Layer `<Portal>` root stacking context using the exact cull context
    /// captured during display-list compilation, returning its new draw commands and any nested
    /// isolated, scroll, and callback-driven Canvas2D slots emitted inside the portal.
    pub fn paint_portal_slot_full(
        node: &LayoutNode,
        slot: &PortalPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
    ) {
        let (list, isolated, scroll, canvas2d, _nodes) =
            Self::paint_portal_slot_full_with_nodes(node, slot, scrollbars);
        (list, isolated, scroll, canvas2d)
    }

    /// Re-paints a single Top-Layer `<Portal>` root stacking context and returns all nested
    /// isolated, scroll, Canvas2D, and per-node paint slots emitted inside the portal.
    pub fn paint_portal_slot_full_with_nodes(
        node: &LayoutNode,
        slot: &PortalPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (
        DisplayList,
        Vec<IsolatedPaintSlot>,
        Vec<ScrollPaintSlot>,
        Vec<Canvas2DPaintSlot>,
        Vec<NodePaintSlot>,
    ) {
        let mut list = DisplayList::new();
        let mut isolated = Vec::new();
        let mut scroll = Vec::new();
        let mut canvas2d = Vec::new();
        let mut nodes = Vec::new();
        let mut recorder = SlotRecorder {
            isolated: &mut isolated,
            scroll: &mut scroll,
            canvas2d: &mut canvas2d,
            nodes: &mut nodes,
        };
        Self::paint_stacking_context_inner(
            node,
            &mut list,
            slot.cull,
            slot.cull,
            &[],
            false,
            scrollbars,
            1,
            Some(&mut recorder),
        );
        list.coalesce_redundant_clips_inner(
            &mut isolated,
            &mut scroll,
            &mut canvas2d,
            &mut nodes,
            scrollbars,
        );
        (list, isolated, scroll, canvas2d, nodes)
    }

    /// Re-paints a single Top-Layer `<Portal>` root stacking context using the exact cull context
    /// captured during display-list compilation, returning its new draw commands and any
    /// callback-driven [`Canvas2DPaintSlot`]s emitted inside the portal.
    pub fn paint_portal_slot_with_canvases(
        node: &LayoutNode,
        slot: &PortalPaintSlot,
        scrollbars: &[ScrollbarOverlay],
    ) -> (DisplayList, Vec<Canvas2DPaintSlot>) {
        let (list, _, _, canvas2d) = Self::paint_portal_slot_full(node, slot, scrollbars);
        (list, canvas2d)
    }

    /// Determines if an element establishes a new Stacking Context (without parent display context).
    ///
    /// For flex/grid item `z-index` awareness, tree traversals use
    /// [`LayoutNode::establishes_stacking_context_in`].
    #[inline]
    pub fn establishes_stacking_context(node: &LayoutNode, is_root: bool) -> bool {
        node.establishes_stacking_context_in(None, is_root)
    }

    /// Collects the border boxes of every cell in a table subtree.
    fn collect_table_cells<'a>(node: &'a LayoutNode, out: &mut Vec<&'a LayoutNode>) {
        if node.style.display == Display::TableCell {
            out.push(node);
            return;
        }
        for child in &node.children {
            Self::collect_table_cells(child, out);
        }
    }

    /// Paints the shared grid of a collapsed-border table once.
    ///
    /// Each cell paints its own border box, so adjacent rows would otherwise
    /// draw the shared horizontal border twice (one row per side) and adjacent
    /// columns would draw parallel strokes. In the collapsed model every
    /// boundary is a single line snapped to whole device pixels, matching the
    /// Chromium reference. Cell borders are suppressed separately.
    fn paint_collapsed_table_grid(node: &LayoutNode, list: &mut DisplayList) {
        if node.style.display != Display::Table
            || node.style.border_collapse != BorderCollapse::Collapse
        {
            return;
        }

        if let Some(ref grid) = node.table_grid {
            // CSS 2.1 §17.6.2: Draw collapsed horizontal border segments centered on grid lines
            for r in 0..=grid.num_rows {
                let y = grid.row_positions[r];
                for c in 0..grid.num_cols {
                    let edge = &grid.horizontal_edges[r][c];
                    if edge.style == BorderStyle::Hidden
                        || edge.style == BorderStyle::None
                        || edge.width <= 0.0
                    {
                        continue;
                    }
                    let x0 = grid.col_positions[c];
                    let x1 = grid.col_positions[c + 1];
                    let w = (x1 - x0).max(1.0);
                    let color = edge.color.unwrap_or(node.style.color);
                    let thickness = edge.width.round().max(1.0);
                    let draw_y = (y - 0.5 * thickness).round();
                    list.push(DrawCommand::DrawRect {
                        bounds: Rect::new(x0.round(), draw_y, w.round(), thickness),
                        color,
                    });
                }
            }

            // CSS 2.1 §17.6.2: Draw collapsed vertical border segments centered on grid lines
            for r in 0..grid.num_rows {
                let y0 = grid.row_positions[r];
                let y1 = grid.row_positions[r + 1];
                let h = (y1 - y0).max(1.0);
                for c in 0..=grid.num_cols {
                    let edge = &grid.vertical_edges[r][c];
                    if edge.style == BorderStyle::Hidden
                        || edge.style == BorderStyle::None
                        || edge.width <= 0.0
                    {
                        continue;
                    }
                    let x = grid.col_positions[c];
                    let color = edge.color.unwrap_or(node.style.color);
                    let thickness = edge.width.round().max(1.0);
                    let draw_x = (x - 0.5 * thickness).round();
                    list.push(DrawCommand::DrawRect {
                        bounds: Rect::new(draw_x, y0.round(), thickness, h.round()),
                        color,
                    });
                }
            }
            return;
        }

        let mut cells: Vec<&LayoutNode> = Vec::new();
        Self::collect_table_cells(node, &mut cells);
        cells.retain(|cell| {
            cell.geometry.border_box.width > 0.0 && cell.geometry.border_box.height > 0.0
        });
        if cells.is_empty() {
            return;
        }

        let mut stroke_width = 0.0f32;
        let mut stroke_color: Option<Color> = None;
        for cell in &cells {
            let widths = cell.style.border_width;
            let width = widths
                .top
                .max(widths.right)
                .max(widths.bottom)
                .max(widths.left);
            if width > stroke_width {
                stroke_width = width;
                stroke_color = cell.style.border_color;
            }
        }
        if stroke_width <= 0.0 {
            return;
        }
        let color = stroke_color.unwrap_or(node.style.color);

        let mut xs: Vec<f32> = Vec::new();
        let mut ys: Vec<f32> = Vec::new();
        for cell in &cells {
            let b = cell.geometry.border_box;
            xs.push(b.x);
            xs.push(b.x + b.width);
            ys.push(b.y);
            ys.push(b.y + b.height);
        }
        let snap = |v: f32| v.round();
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        xs.dedup_by(|a, b| (*a - *b).abs() < 0.01);
        ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        ys.dedup_by(|a, b| (*a - *b).abs() < 0.01);

        let top = snap(*ys.first().unwrap_or(&0.0));
        let bottom = snap(*ys.last().unwrap_or(&0.0));
        let line_h = (bottom - top + 1.0).max(1.0);
        let left = snap(node.geometry.border_box.x);
        let right = snap(*xs.last().unwrap_or(&0.0));
        let line_w = (right - left).max(1.0);
        let thickness = stroke_width.round().max(1.0);

        for x in xs {
            let snapped = snap(x);
            // The final right edge paints inside the table's right boundary.
            let draw_x = if (snapped - right).abs() < 0.01 {
                snapped - thickness
            } else {
                snapped
            };
            list.push(DrawCommand::DrawRect {
                bounds: Rect::new(draw_x, top, thickness, line_h),
                color,
            });
        }

        for y in ys {
            let snapped = snap(y);
            list.push(DrawCommand::DrawRect {
                bounds: Rect::new(left, snapped, line_w, thickness),
                color,
            });
        }
    }

    /// Returns a small right-side visual overhang margin (`3.0 px`) for `overflow-x: hidden`
    /// text leaves whose text does not actually overflow their layout box, preventing minor
    /// right side-bearing / hinting / TrueType Slug AA overhang from clipping the closing glyph
    /// against its own shrink-wrapped scissor box while still respecting all ancestor clips.
    fn non_overflowing_text_clip_overhang_x(node: &LayoutNode) -> f32 {
        if node.style.overflow_x != Overflow::Hidden
            || node.geometry.scroll_offset.x != 0.0
            || !node.children.is_empty()
            || node.geometry.content_box.width <= 0.0
        {
            return 0.0;
        }
        let content_w = node.geometry.content_box.width;
        if !node.line_boxes.is_empty() {
            let orig_ended_with_ellipsis = node
                .text
                .as_deref()
                .is_some_and(|t| t.ends_with('\u{2026}'));
            for line in &node.line_boxes {
                if line.bounds.width > content_w + 0.5 {
                    return 0.0;
                }
                if !orig_ended_with_ellipsis
                    && line
                        .text_fragments
                        .iter()
                        .any(|f| f.text.ends_with('\u{2026}'))
                {
                    return 0.0;
                }
            }
            return 3.0;
        }
        if let Some(ref text) = node.text {
            let is_mono = strata_layout::is_monospace_family(node.style.font_family);
            let (tw, _) = strata_layout::text::measure_text_bounds_styled_with_family(
                text,
                node.style.font_size,
                node.style.line_height,
                None,
                is_mono,
                node.style.font_family,
                node.style.font_weight,
                node.style.font_style,
            );
            if tw <= content_w + 0.5 {
                return 3.0;
            }
        }
        0.0
    }

    /// Evaluates if an inline element or its descendants have paintable atomic/SVG non-text visual content.
    fn inline_has_paintable_non_text_content(node: &LayoutNode) -> bool {
        if !node.svg_items.is_empty()
            || node.svg_path.is_some()
            || node.image.is_some()
            || node.scene_3d.is_some()
        {
            return true;
        }
        for c in &node.children {
            if c.style.display != Display::Inline || Self::inline_has_paintable_non_text_content(c)
            {
                return true;
            }
        }
        false
    }

    /// Maximum allowable recursion depth for stacking context and layout node display list composition.
    pub const MAX_COMPOSITOR_DEPTH: usize = 1024;

    /// Paints a stacking context according to the 7-layer CSS 2.1 Appendix E algorithm.
    pub fn paint_stacking_context(node: &LayoutNode, list: &mut DisplayList) {
        Self::paint_stacking_context_culled(node, list, None);
    }

    /// Paints a stacking context with optional spatial viewport culling.
    pub fn paint_stacking_context_culled(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
    ) {
        Self::paint_stacking_context_guarded(node, list, cull, 0);
    }

    /// Paints a stacking context with optional spatial viewport culling and active recursion depth guard.
    pub fn paint_stacking_context_guarded(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        depth: usize,
    ) {
        Self::paint_stacking_context_guarded_with_scrollbars(node, list, cull, &[], depth);
    }

    fn paint_stacking_context_guarded_with_scrollbars(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
        depth: usize,
    ) {
        Self::paint_stacking_context_inner(
            node,
            list,
            cull,
            cull,
            &[],
            depth == 0,
            scrollbars,
            depth,
            None,
        );
        if depth == 0 {
            Self::paint_top_layer_portals(node, list, cull, scrollbars, None, None, None);
        }
    }

    fn collect_top_layer_portals<'a>(node: &'a LayoutNode, out: &mut Vec<&'a LayoutNode>) {
        let mut stack: Vec<(&'a LayoutNode, usize)> = vec![(node, 0)];
        while let Some((cur, depth)) = stack.pop() {
            if depth > 0 && cur.is_top_layer {
                out.push(cur);
            }
            if depth >= Self::MAX_COMPOSITOR_DEPTH {
                continue;
            }
            for child in cur.children.iter().rev() {
                if child.style.display == Display::None
                    || child.style.content_visibility
                        == strata_style::types::ContentVisibility::Hidden
                {
                    continue;
                }
                stack.push((child, depth + 1));
            }
        }
    }

    fn paint_top_layer_portals(
        node: &LayoutNode,
        list: &mut DisplayList,
        root_cull: Option<Rect>,
        scrollbars: &[ScrollbarOverlay],
        mut canvas2d_slots: Option<&mut Vec<Canvas2DPaintSlot>>,
        mut portal_slots: Option<&mut Vec<PortalPaintSlot>>,
        mut node_slots: Option<&mut Vec<NodePaintSlot>>,
    ) {
        let mut portals = Vec::new();
        Self::collect_top_layer_portals(node, &mut portals);
        for portal in portals {
            let base_offset = list.commands.len();
            let mut portal_list = DisplayList::new();
            let mut p_isolated = Vec::new();
            let mut p_scroll = Vec::new();
            let mut p_canvas2d = Vec::new();
            let mut p_nodes = Vec::new();
            let record_any = canvas2d_slots.is_some() || node_slots.is_some();
            if record_any {
                let mut recorder = SlotRecorder {
                    isolated: &mut p_isolated,
                    scroll: &mut p_scroll,
                    canvas2d: &mut p_canvas2d,
                    nodes: &mut p_nodes,
                };
                Self::paint_stacking_context_inner(
                    portal,
                    &mut portal_list,
                    root_cull,
                    root_cull,
                    &[],
                    false,
                    scrollbars,
                    1,
                    Some(&mut recorder),
                );
                portal_list.coalesce_redundant_clips_inner(
                    &mut p_isolated,
                    &mut p_scroll,
                    &mut p_canvas2d,
                    &mut p_nodes,
                    scrollbars,
                );
            } else {
                Self::paint_stacking_context_inner(
                    portal,
                    &mut portal_list,
                    root_cull,
                    root_cull,
                    &[],
                    false,
                    scrollbars,
                    1,
                    None,
                );
                portal_list.coalesce_redundant_clips_inner(
                    &mut [],
                    &mut [],
                    &mut [],
                    &mut [],
                    scrollbars,
                );
            }
            list.commands.extend(portal_list.commands);
            let end = list.commands.len();
            if let Some(ref mut c2d_out) = canvas2d_slots {
                for mut c in p_canvas2d {
                    c.cmd_idx += base_offset;
                    c2d_out.push(c);
                }
            }
            if let Some(ref mut nodes_out) = node_slots {
                for mut ns in p_nodes {
                    ns.start += base_offset;
                    ns.end += base_offset;
                    nodes_out.push(ns);
                }
            }
            if let Some(ref mut slots) = portal_slots {
                if portal.entity_id.is_valid() {
                    slots.push(PortalPaintSlot {
                        entity_id: portal.entity_id,
                        start: base_offset,
                        end,
                        cull: root_cull,
                    });
                }
            }
        }
    }

    fn node_clip_scroll_step(node: &LayoutNode) -> Option<ClipScrollStep> {
        let bounds = node.geometry.border_box;
        let border_radius = node.style.border_radius;
        let has_any_radius = border_radius.top_left > 0.0
            || border_radius.top_right > 0.0
            || border_radius.bottom_left > 0.0
            || border_radius.bottom_right > 0.0;
        let clips_overflow = node.style.overflow_x != Overflow::Visible
            || node.style.overflow_y != Overflow::Visible
            || node.transition_layout_width_px.is_some()
            || node.transition_layout_height_px.is_some();
        let should_clip =
            clips_overflow || (has_any_radius && (node.image.is_some() || node.scene_3d.is_some()));
        let clip = if should_clip {
            let clip_bounds = if clips_overflow
                && node.geometry.padding_box.width > 0.0
                && node.geometry.padding_box.height > 0.0
            {
                node.geometry.padding_box
            } else {
                bounds
            };
            Some((clip_bounds, border_radius))
        } else {
            None
        };
        let scroll_offset = if node.geometry.scroll_offset_applied_to_children {
            (0.0, 0.0)
        } else {
            (node.geometry.scroll_offset.x, node.geometry.scroll_offset.y)
        };
        let is_fixed_cb = node.style.establishes_fixed_containing_block();
        let is_abs_cb = node.style.position != Position::Static || is_fixed_cb;

        if clip.is_some()
            || scroll_offset.0 != 0.0
            || scroll_offset.1 != 0.0
            || is_abs_cb
            || is_fixed_cb
        {
            Some(ClipScrollStep {
                clip,
                scroll_offset,
                is_abs_cb,
                is_fixed_cb,
            })
        } else {
            None
        }
    }

    #[inline]
    fn effective_steps(position: Position, steps: &[ClipScrollStep]) -> &[ClipScrollStep] {
        match position {
            Position::Fixed => match steps.iter().rposition(|s| s.is_fixed_cb) {
                Some(idx) => &steps[..=idx],
                None => &[],
            },
            Position::Absolute => match steps.iter().rposition(|s| s.is_abs_cb) {
                Some(idx) => &steps[..=idx],
                None => &[],
            },
            Position::Static | Position::Relative | Position::Sticky => steps,
        }
    }

    fn push_clip_scroll_steps(steps: &[ClipScrollStep], list: &mut DisplayList) {
        for step in steps {
            if let Some((bounds, radius)) = step.clip {
                list.push(DrawCommand::PushClip { bounds, radius });
            }
            if step.scroll_offset.0 != 0.0 || step.scroll_offset.1 != 0.0 {
                let mat = strata_primitives::geom::Matrix4x4::translation(
                    -step.scroll_offset.0,
                    -step.scroll_offset.1,
                    0.0,
                );
                list.push(DrawCommand::PushTransform { matrix: mat });
            }
        }
    }

    fn pop_clip_scroll_steps(steps: &[ClipScrollStep], list: &mut DisplayList) {
        for step in steps.iter().rev() {
            if step.scroll_offset.0 != 0.0 || step.scroll_offset.1 != 0.0 {
                list.push(DrawCommand::PopTransform);
            }
            if step.clip.is_some() {
                list.push(DrawCommand::PopClip);
            }
        }
    }

    fn cull_with_steps(base_cull: Option<Rect>, steps: &[ClipScrollStep]) -> Option<Rect> {
        let mut current = base_cull;
        for step in steps {
            if let Some((clip_bounds, _)) = step.clip {
                if clip_bounds.width > 0.0 && clip_bounds.height > 0.0 {
                    if let Some(c) = current {
                        current = Some(
                            clip_bounds
                                .intersect(c)
                                .unwrap_or_else(|| Rect::new(0.0, 0.0, -1.0, -1.0)),
                        );
                    }
                }
            }
        }
        current
    }

    fn subtree_has_fixed_escape(node: &LayoutNode, depth: usize) -> bool {
        if depth >= Self::MAX_COMPOSITOR_DEPTH
            || node.style.display == Display::None
            || node.is_top_layer
        {
            return false;
        }
        if node.style.position == Position::Fixed {
            return true;
        }
        if node.style.establishes_fixed_containing_block() {
            return false;
        }
        node.children
            .iter()
            .any(|c| Self::subtree_has_fixed_escape(c, depth + 1))
    }

    fn collect_hoisted_participants<'a>(
        parent: &'a LayoutNode,
        current_steps: &mut Vec<ClipScrollStep>,
        negative_z: &mut Vec<HoistedParticipant<'a>>,
        auto_or_zero_z: &mut Vec<HoistedParticipant<'a>>,
        positive_z: &mut Vec<HoistedParticipant<'a>>,
        scrollbars: &[ScrollbarOverlay],
        depth: usize,
    ) {
        if depth >= Self::MAX_COMPOSITOR_DEPTH {
            return;
        }
        let has_line_boxes = !parent.line_boxes.is_empty();
        let parent_display = parent.style.display;

        for child in &parent.children {
            if child.is_top_layer
                || child.style.display == Display::None
                || child.style.content_visibility == strata_style::types::ContentVisibility::Hidden
            {
                continue;
            }
            if has_line_boxes
                && (child.text.is_some()
                    || (matches!(child.style.display, Display::Inline)
                        && !Self::inline_has_paintable_non_text_content(child)))
            {
                continue;
            }

            if child.establishes_stacking_context_in(Some(parent_display), false) {
                let z = child.style.z_index.unwrap_or(0);
                let entry = HoistedParticipant {
                    node: child,
                    kind: HoistedKind::StackingContext,
                    steps: current_steps.clone(),
                };
                if z < 0 {
                    negative_z.push(entry);
                } else if z > 0 {
                    positive_z.push(entry);
                } else {
                    auto_or_zero_z.push(entry);
                }
            } else {
                if child.style.position != Position::Static {
                    auto_or_zero_z.push(HoistedParticipant {
                        node: child,
                        kind: HoistedKind::PositionedNode,
                        steps: current_steps.clone(),
                    });
                }
                if !child.children.is_empty() {
                    let step = Self::node_clip_scroll_step(child);
                    let pushed = step.is_some();
                    if let Some(s) = step {
                        current_steps.push(s);
                    }
                    Self::collect_hoisted_participants(
                        child,
                        current_steps,
                        negative_z,
                        auto_or_zero_z,
                        positive_z,
                        scrollbars,
                        depth + 1,
                    );
                    if pushed {
                        current_steps.pop();
                    }
                }
                if Self::has_scrollbar(child, scrollbars) {
                    auto_or_zero_z.push(HoistedParticipant {
                        node: child,
                        kind: HoistedKind::Scrollbar,
                        steps: current_steps.clone(),
                    });
                }
            }
        }
    }

    fn subtree_has_hoisted_descendants(root: &LayoutNode) -> bool {
        let mut stack: Vec<(&LayoutNode, Display)> = Vec::new();
        for child in &root.children {
            stack.push((child, root.style.display));
        }
        while let Some((cur, parent_display)) = stack.pop() {
            if cur.style.display == Display::None
                || cur.style.content_visibility == strata_style::types::ContentVisibility::Hidden
            {
                continue;
            }
            if cur.is_top_layer
                || cur.scene_3d.is_some()
                || cur.style.position != Position::Static
                || cur.establishes_stacking_context_in(Some(parent_display), false)
                || matches!(cur.style.overflow_y, Overflow::Auto | Overflow::Scroll)
                || matches!(cur.style.overflow_x, Overflow::Auto | Overflow::Scroll)
            {
                return true;
            }
            for child in &cur.children {
                stack.push((child, cur.style.display));
            }
        }
        false
    }

    fn subtree_has_top_layer_or_escaping_fixed(root: &LayoutNode) -> bool {
        let root_fixed_cb = root.style.establishes_fixed_containing_block();
        let mut stack: Vec<(&LayoutNode, bool)> = Vec::new();
        for child in &root.children {
            stack.push((child, root_fixed_cb));
        }
        while let Some((cur, has_fixed_cb)) = stack.pop() {
            if cur.style.display == Display::None
                || cur.style.content_visibility == strata_style::types::ContentVisibility::Hidden
            {
                continue;
            }
            if cur.is_top_layer
                || cur.scene_3d.is_some()
                || (cur.style.position == Position::Fixed && !has_fixed_cb)
            {
                return true;
            }
            let next_fixed_cb = has_fixed_cb || cur.style.establishes_fixed_containing_block();
            for child in &cur.children {
                stack.push((child, next_fixed_cb));
            }
        }
        false
    }

    #[inline]
    fn should_record_node_paint_slot(node: &LayoutNode) -> bool {
        const NODE_PATCH_MASK: u16 = strata_layout::NODE_HAS_HOVER_EFFECT
            | strata_layout::NODE_HAS_ACTIVE_EFFECT
            | strata_layout::NODE_HAS_GROUP_MARKER
            | strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT
            | strata_layout::NODE_SELF_GROUP_HOVER
            | strata_layout::NODE_HAS_TRANSITION_OR_ANIM;
        (node.interaction_flags & NODE_PATCH_MASK) != 0
            || node.active_transitions
            || !node.style.transitions.is_empty()
            || !node.style.animations.is_empty()
            || node.style.contain.paint
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_stacking_context_inner(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        root_cull: Option<Rect>,
        inherited_steps: &[ClipScrollStep],
        is_root: bool,
        scrollbars: &[ScrollbarOverlay],
        depth: usize,
        mut slots: Option<&mut SlotRecorder<'_>>,
    ) {
        let record_isolated = !is_root
            && node.entity_id.is_valid()
            && node.is_isolated_relayout_root()
            && !node.is_top_layer;
        let record_scroll = !is_root
            && node.entity_id.is_valid()
            && !node.is_top_layer
            && Self::has_scrollbar(node, scrollbars)
            && !Self::subtree_has_top_layer_or_escaping_fixed(node);
        let record_node = !is_root
            && node.entity_id.is_valid()
            && !node.is_top_layer
            && node.scene_3d.is_none()
            && Self::should_record_node_paint_slot(node)
            && !Self::subtree_has_top_layer_or_escaping_fixed(node);
        let slot_start = if (record_isolated || record_scroll || record_node) && slots.is_some() {
            Some(list.commands.len())
        } else {
            None
        };
        Self::paint_stacking_context_body(
            node,
            list,
            cull,
            root_cull,
            inherited_steps,
            is_root,
            scrollbars,
            depth,
            slots.as_deref_mut(),
        );
        if let (Some(start), Some(recorder)) = (slot_start, slots) {
            let end = list.commands.len();
            if record_isolated {
                recorder.isolated.push(IsolatedPaintSlot {
                    entity_id: node.entity_id,
                    start,
                    end,
                    cull,
                    root_cull,
                    inherited_steps: inherited_steps.to_vec(),
                    depth,
                });
            }
            if record_scroll {
                let clip_bounds = if node.geometry.padding_box.width > 0.0
                    && node.geometry.padding_box.height > 0.0
                {
                    node.geometry.padding_box
                } else {
                    node.geometry.border_box
                };
                recorder.scroll.push(ScrollPaintSlot {
                    entity_id: node.entity_id,
                    start,
                    end,
                    thumb_cmd_idx: None,
                    clip_bounds,
                    clip_radius: node.style.border_radius,
                    is_stacking_context: true,
                    cull,
                    root_cull,
                    inherited_steps: inherited_steps.to_vec(),
                    skip_hoisted: false,
                    depth,
                });
            }
            if record_node {
                recorder.nodes.push(NodePaintSlot {
                    entity_id: node.entity_id,
                    start,
                    end,
                    is_stacking_context: true,
                    cull,
                    root_cull,
                    inherited_steps: inherited_steps.to_vec(),
                    skip_hoisted: false,
                    depth,
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_stacking_context_body(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        root_cull: Option<Rect>,
        inherited_steps: &[ClipScrollStep],
        is_root: bool,
        scrollbars: &[ScrollbarOverlay],
        depth: usize,
        mut slots: Option<&mut SlotRecorder<'_>>,
    ) {
        if depth >= Self::MAX_COMPOSITOR_DEPTH {
            return;
        }
        if node.style.display == Display::None {
            return;
        }
        if node.style.content_visibility == strata_style::types::ContentVisibility::Hidden {
            return;
        }

        let node_eff_steps = Self::effective_steps(node.style.position, inherited_steps);
        let base_cull = if node.style.position == Position::Fixed
            && !inherited_steps.iter().any(|s| s.is_fixed_cb)
        {
            root_cull
        } else {
            Self::cull_with_steps(cull, node_eff_steps)
        };

        if let Some(c) = base_cull {
            if (c.width < 0.0 || c.height < 0.0) && !Self::subtree_has_fixed_escape(node, depth) {
                return;
            }
        }

        let bounds = node.geometry.border_box;
        let border_radius = node.style.border_radius;
        let has_any_radius = border_radius.top_left > 0.0
            || border_radius.top_right > 0.0
            || border_radius.bottom_left > 0.0
            || border_radius.bottom_right > 0.0;
        let clips_overflow = node.style.overflow_x != Overflow::Visible
            || node.style.overflow_y != Overflow::Visible
            || node.transition_layout_width_px.is_some()
            || node.transition_layout_height_px.is_some();
        let should_clip =
            clips_overflow || (has_any_radius && (node.image.is_some() || node.scene_3d.is_some()));

        let mut static_cull_empty = base_cull.is_some_and(|c| c.width < 0.0 || c.height < 0.0);

        let child_cull = if clips_overflow
            && bounds.width > 0.0
            && bounds.height > 0.0
            && node.style.position != Position::Fixed
        {
            match base_cull {
                Some(c) => {
                    if c.width < 0.0 || c.height < 0.0 {
                        Some(c)
                    } else {
                        match bounds.intersect(c) {
                            Some(ic) => Some(ic),
                            None => {
                                if !Self::subtree_has_fixed_escape(node, depth) {
                                    return;
                                }
                                static_cull_empty = true;
                                Some(Rect::new(0.0, 0.0, -1.0, -1.0))
                            }
                        }
                    }
                }
                None => None,
            }
        } else {
            base_cull
        };

        let is_visible = !static_cull_empty
            && match base_cull {
                Some(c) => {
                    if node.style.position == Position::Fixed {
                        true
                    } else if bounds.width > 0.0 && bounds.height > 0.0 {
                        bounds.intersect(c).is_some()
                    } else {
                        true
                    }
                }
                None => true,
            };

        let has_isolation = node.style.isolation == Isolation::Isolate;
        let has_blend_mode = node.style.mix_blend_mode != BlendMode::Normal;
        let has_filter_cfg = node.style.filter.as_ref().is_some_and(|f| !f.is_empty());
        let has_clip_path_cfg = node
            .style
            .clip_path
            .as_ref()
            .is_some_and(|cp| !cp.is_none());
        let transform_matrix = if node.style.has_transform() {
            Some(
                node.style
                    .compute_transform_matrix(bounds.width, bounds.height),
            )
        } else {
            None
        };
        let has_opacity = node.style.opacity < 0.999;
        let has_backdrop_cfg = node
            .style
            .backdrop_filter
            .as_ref()
            .is_some_and(|bf| !bf.is_empty());

        let has_group_effect = has_isolation
            || has_blend_mode
            || has_filter_cfg
            || has_clip_path_cfg
            || transform_matrix.is_some()
            || has_opacity
            || has_backdrop_cfg;

        let wrap_inherited_outside_group = has_group_effect
            && (node.style.establishes_fixed_containing_block()
                || !Self::subtree_has_fixed_escape(node, depth));

        if wrap_inherited_outside_group {
            Self::push_clip_scroll_steps(node_eff_steps, list);
        }

        if has_isolation {
            list.push(DrawCommand::PushIsolation { isolate: true });
        }
        if has_blend_mode {
            list.push(DrawCommand::PushBlendMode {
                mode: node.style.mix_blend_mode,
            });
        }
        let has_filter = if let Some(ref f) = node.style.filter {
            if !f.is_empty() {
                list.push(DrawCommand::PushFilter {
                    bounds,
                    filter: f.clone(),
                });
                true
            } else {
                false
            }
        } else {
            false
        };
        let has_clip_path = if let Some(ref cp) = node.style.clip_path {
            if !cp.is_none() {
                list.push(DrawCommand::PushClipPath {
                    bounds,
                    clip_path: cp.clone(),
                });
                true
            } else {
                false
            }
        } else {
            false
        };
        if let Some(mat) = transform_matrix {
            list.push(DrawCommand::PushTransform { matrix: mat });
        }
        if has_opacity {
            list.push(DrawCommand::PushOpacity {
                alpha: node.style.opacity,
            });
        }
        let has_backdrop_filter = if let Some(ref bf) = node.style.backdrop_filter {
            if !bf.is_empty() {
                list.push(DrawCommand::PushBackdropFilter {
                    bounds,
                    radius: border_radius,
                    filter: bf.clone(),
                });
                true
            } else {
                false
            }
        } else {
            false
        };

        // Build base clip/scroll step chain for hoisted descendants of this stacking context.
        let mut hoisted_base_steps: Vec<ClipScrollStep> = if wrap_inherited_outside_group {
            Vec::new()
        } else {
            node_eff_steps.to_vec()
        };
        let overhang_x = Self::non_overflowing_text_clip_overhang_x(node);
        let mut own_clip_bounds = if clips_overflow
            && node.geometry.padding_box.width > 0.0
            && node.geometry.padding_box.height > 0.0
        {
            node.geometry.padding_box
        } else {
            bounds
        };
        if overhang_x > 0.0 {
            own_clip_bounds.width += overhang_x;
        }
        let own_is_fixed_cb = node.style.establishes_fixed_containing_block();
        let own_is_abs_cb = node.style.position != Position::Static || own_is_fixed_cb || is_root;
        let has_scroll_offset = !node.geometry.scroll_offset_applied_to_children
            && (node.geometry.scroll_offset.x != 0.0 || node.geometry.scroll_offset.y != 0.0);
        let own_clip_opt = if should_clip {
            Some((own_clip_bounds, border_radius))
        } else {
            None
        };
        if own_clip_opt.is_some() || has_scroll_offset || own_is_abs_cb || own_is_fixed_cb {
            let step_scroll = if has_scroll_offset {
                (node.geometry.scroll_offset.x, node.geometry.scroll_offset.y)
            } else {
                (0.0, 0.0)
            };
            hoisted_base_steps.push(ClipScrollStep {
                clip: own_clip_opt,
                scroll_offset: step_scroll,
                is_abs_cb: own_is_abs_cb,
                is_fixed_cb: own_is_fixed_cb,
            });
        }

        // Collect hoisted stacking participants across non-stacking-context descendants (CSS 2.1 Appendix E)
        let mut negative_z: Vec<HoistedParticipant<'_>> = Vec::new();
        let mut auto_or_zero_z: Vec<HoistedParticipant<'_>> = Vec::new();
        let mut positive_z: Vec<HoistedParticipant<'_>> = Vec::new();
        Self::collect_hoisted_participants(
            node,
            &mut hoisted_base_steps,
            &mut negative_z,
            &mut auto_or_zero_z,
            &mut positive_z,
            scrollbars,
            depth + 1,
        );

        // Stable ascending z-index sort preserves DOM order on ties
        negative_z.sort_by_key(|p| p.node.style.z_index.unwrap_or(0));
        positive_z.sort_by_key(|p| p.node.style.z_index.unwrap_or(0));

        // Direct in-flow static non-stacking-context children (Layers 3, 4, 5)
        let mut in_flow_blocks: Vec<&LayoutNode> = Vec::new();
        let mut floats: Vec<&LayoutNode> = Vec::new();
        let mut in_flow_inlines: Vec<&LayoutNode> = Vec::new();

        // In-flow static children are painted inside `PushTransform(-scroll_offset)` while their
        // `geometry.border_box` stays in unscrolled content space, so translate the cull rect
        // into content space before culling direct children and recursing into them.
        let scrolled_child_cull = if has_scroll_offset {
            child_cull.map(|mut c| {
                if c.width >= 0.0 && c.height >= 0.0 {
                    c.x += node.geometry.scroll_offset.x;
                    c.y += node.geometry.scroll_offset.y;
                }
                c
            })
        } else {
            child_cull
        };

        if !static_cull_empty {
            let has_line_boxes = !node.line_boxes.is_empty();
            let parent_display = node.style.display;
            for child in &node.children {
                if child.is_top_layer
                    || child.style.display == Display::None
                    || child.style.content_visibility
                        == strata_style::types::ContentVisibility::Hidden
                {
                    continue;
                }
                if has_line_boxes
                    && (child.text.is_some()
                        || (matches!(child.style.display, Display::Inline)
                            && !Self::inline_has_paintable_non_text_content(child)))
                {
                    continue;
                }
                if child.establishes_stacking_context_in(Some(parent_display), false)
                    || child.style.position != Position::Static
                {
                    continue;
                }
                if let Some(c) = scrolled_child_cull {
                    if child.geometry.border_box.y > c.y + c.height {
                        continue;
                    }
                    if child.geometry.border_box.height > 0.0
                        && child.geometry.border_box.y + child.geometry.border_box.height < c.y
                    {
                        continue;
                    }
                }
                if child.style.float != strata_style::types::Float::None {
                    floats.push(child);
                } else {
                    match child.style.display {
                        Display::Inline
                        | Display::InlineBlock
                        | Display::InlineFlex
                        | Display::InlineGrid => {
                            in_flow_inlines.push(child);
                        }
                        _ => {
                            in_flow_blocks.push(child);
                        }
                    }
                }
            }
        }

        let inner_inherited_steps: &[ClipScrollStep] = if wrap_inherited_outside_group {
            &[]
        } else {
            node_eff_steps
        };

        // Layer 1: Background and borders of the element establishing the stacking context
        if !inner_inherited_steps.is_empty() {
            Self::push_clip_scroll_steps(inner_inherited_steps, list);
        }
        if is_visible {
            Self::paint_node_box_decorations(node, list);
        }
        if !negative_z.is_empty() && !inner_inherited_steps.is_empty() {
            Self::pop_clip_scroll_steps(inner_inherited_steps, list);
        }

        // Layer 2: Child stacking contexts with negative z-index
        let child_root_cull = if own_is_fixed_cb {
            child_cull
        } else {
            root_cull
        };
        for entry in &negative_z {
            Self::paint_stacking_context_inner(
                entry.node,
                list,
                root_cull,
                child_root_cull,
                &entry.steps,
                false,
                scrollbars,
                depth + 1,
                slots.as_deref_mut(),
            );
        }

        if !negative_z.is_empty() && !inner_inherited_steps.is_empty() {
            Self::push_clip_scroll_steps(inner_inherited_steps, list);
        }

        // Own content clip + replaced/text/SVG content + Layers 3..5 (static in-flow descendants)
        if should_clip && is_visible {
            list.push(DrawCommand::PushClip {
                bounds: own_clip_bounds,
                radius: border_radius,
            });
        }
        if is_visible {
            Self::paint_node_foreground_content(node, list, base_cull, slots.as_deref_mut());
        }

        if has_scroll_offset && !static_cull_empty {
            let mat = strata_primitives::geom::Matrix4x4::translation(
                -node.geometry.scroll_offset.x,
                -node.geometry.scroll_offset.y,
                0.0,
            );
            list.push(DrawCommand::PushTransform { matrix: mat });
        }

        // Layer 3: In-flow, non-inline, non-positioned block descendants
        for child in in_flow_blocks {
            Self::paint_node_content_inner(
                child,
                list,
                scrolled_child_cull,
                true,
                scrollbars,
                depth + 1,
                slots.as_deref_mut(),
            );
        }

        // Layer 4: Non-positioned floating descendants
        for child in floats {
            Self::paint_node_content_inner(
                child,
                list,
                scrolled_child_cull,
                true,
                scrollbars,
                depth + 1,
                slots.as_deref_mut(),
            );
        }

        // Layer 5: In-flow inline-level descendants
        for child in in_flow_inlines {
            Self::paint_node_content_inner(
                child,
                list,
                scrolled_child_cull,
                true,
                scrollbars,
                depth + 1,
                slots.as_deref_mut(),
            );
        }

        // Collapsed table boundaries paint once above cell content.
        if !static_cull_empty {
            Self::paint_collapsed_table_grid(node, list);
        }

        if has_scroll_offset && !static_cull_empty {
            list.push(DrawCommand::PopTransform);
        }
        if should_clip && is_visible {
            list.push(DrawCommand::PopClip);
        }
        if !inner_inherited_steps.is_empty() {
            Self::pop_clip_scroll_steps(inner_inherited_steps, list);
        }

        // Layer 6: Positioned descendants with z-index: auto, child stacking contexts with z-index: 0,
        // and inline scrollbars for non-stacking-context scroll containers within this context.
        for entry in &auto_or_zero_z {
            match entry.kind {
                HoistedKind::StackingContext => {
                    Self::paint_stacking_context_inner(
                        entry.node,
                        list,
                        root_cull,
                        child_root_cull,
                        &entry.steps,
                        false,
                        scrollbars,
                        depth + 1,
                        slots.as_deref_mut(),
                    );
                }
                HoistedKind::PositionedNode => {
                    let eff = Self::effective_steps(entry.node.style.position, &entry.steps);
                    let entry_cull = Self::cull_with_steps(child_root_cull, eff);
                    if entry_cull.is_none_or(|c| c.width >= 0.0 && c.height >= 0.0) {
                        Self::push_clip_scroll_steps(eff, list);
                        Self::paint_node_content_inner(
                            entry.node,
                            list,
                            entry_cull,
                            true,
                            scrollbars,
                            depth + 1,
                            slots.as_deref_mut(),
                        );
                        Self::pop_clip_scroll_steps(eff, list);
                    }
                }
                HoistedKind::Scrollbar => {
                    let eff = Self::effective_steps(entry.node.style.position, &entry.steps);
                    let entry_cull = Self::cull_with_steps(child_root_cull, eff);
                    if entry_cull.is_none_or(|c| c.width >= 0.0 && c.height >= 0.0) {
                        Self::push_clip_scroll_steps(eff, list);
                        let before_len = list.commands.len();
                        Self::emit_node_scrollbar(entry.node, list, scrollbars);
                        if list.commands.len() >= before_len + 3 && entry.node.entity_id.is_valid()
                        {
                            let thumb_idx = list.commands.len() - 2;
                            if matches!(
                                list.commands[thumb_idx],
                                DrawCommand::DrawRoundedRect { .. }
                            ) {
                                if let Some(ref mut recorder) = slots {
                                    if let Some(slot) = recorder
                                        .scroll
                                        .iter_mut()
                                        .rev()
                                        .find(|s| s.entity_id == entry.node.entity_id)
                                    {
                                        slot.thumb_cmd_idx = Some(thumb_idx);
                                    }
                                }
                            }
                        }
                        Self::pop_clip_scroll_steps(eff, list);
                    }
                }
            }
        }

        // If this stacking context node itself is a scroll container, emit its scrollbar thumb
        // above its own in-flow/Layer-6 content and strictly below Layer-7 positive-z overlays
        // and any higher-z sibling stacking contexts.
        if is_visible && Self::has_scrollbar(node, scrollbars) {
            if !inner_inherited_steps.is_empty() {
                Self::push_clip_scroll_steps(inner_inherited_steps, list);
            }
            Self::emit_node_scrollbar(node, list, scrollbars);
            if !inner_inherited_steps.is_empty() {
                Self::pop_clip_scroll_steps(inner_inherited_steps, list);
            }
        }

        // Layer 7: Child stacking contexts with positive z-index
        for entry in &positive_z {
            Self::paint_stacking_context_inner(
                entry.node,
                list,
                root_cull,
                child_root_cull,
                &entry.steps,
                false,
                scrollbars,
                depth + 1,
                slots.as_deref_mut(),
            );
        }

        if has_backdrop_filter {
            list.push(DrawCommand::PopBackdropFilter);
        }
        if transform_matrix.is_some() {
            list.push(DrawCommand::PopTransform);
        }
        if has_clip_path {
            list.push(DrawCommand::PopClipPath);
        }
        if has_filter {
            list.push(DrawCommand::PopFilter);
        }
        if has_blend_mode {
            list.push(DrawCommand::PopBlendMode);
        }
        if has_isolation {
            list.push(DrawCommand::PopIsolation);
        }
        if has_opacity {
            list.push(DrawCommand::PopOpacity);
        }
        if wrap_inherited_outside_group {
            Self::pop_clip_scroll_steps(node_eff_steps, list);
        }
    }

    fn paint_node_box_decorations(node: &LayoutNode, list: &mut DisplayList) {
        let bounds = node.geometry.border_box;
        let border_radius = node.style.border_radius;
        let has_any_radius = border_radius.top_left > 0.0
            || border_radius.top_right > 0.0
            || border_radius.bottom_left > 0.0
            || border_radius.bottom_right > 0.0;
        let has_any_border_width = node.style.border_width.top > 0.0
            || node.style.border_width.right > 0.0
            || node.style.border_width.bottom > 0.0
            || node.style.border_width.left > 0.0;
        let draw_border_separately = node.style.border_style != BorderStyle::None
            && node.style.border_style != BorderStyle::Hidden
            && has_any_border_width
            && node.style.border_color.is_some()
            && !(node.style.display == Display::TableCell
                && node.style.border_collapse == BorderCollapse::Collapse);
        let rounded_border_color = if draw_border_separately
            || node.style.border_style == BorderStyle::None
            || node.style.border_style == BorderStyle::Hidden
        {
            None
        } else {
            node.style.border_color
        };

        // Outer Box Shadows (rendered behind background)
        for shadow in &node.style.box_shadow {
            if !shadow.inset {
                list.push(DrawCommand::DrawShadow {
                    bounds,
                    shadow: shadow.clone(),
                    border_radius,
                });
            }
        }

        // Solid / Rounded Background
        if let Some(bg_color) = node.style.background_color {
            if has_any_radius {
                list.push(DrawCommand::DrawRoundedRect {
                    bounds,
                    color: bg_color,
                    border_radius,
                    border_width: node.style.border_width,
                    border_color: rounded_border_color,
                });
            } else if bg_color.a > 0 {
                list.push(DrawCommand::DrawRect {
                    bounds,
                    color: bg_color,
                });
            }
        }

        // Gradient Background
        if let Some(ref grad) = node.style.background_gradient {
            match grad {
                strata_style::types::Gradient::Linear { angle_deg, stops } => {
                    list.push(DrawCommand::DrawLinearGradient {
                        bounds,
                        angle_deg: *angle_deg,
                        stops: stops.clone(),
                        border_radius,
                    });
                }
                strata_style::types::Gradient::Radial { center, stops } => {
                    list.push(DrawCommand::DrawRadialGradient {
                        bounds,
                        center: *center,
                        stops: stops.clone(),
                        border_radius,
                    });
                }
                strata_style::types::Gradient::Conic {
                    angle_deg,
                    center: _,
                    stops,
                } => {
                    list.push(DrawCommand::DrawLinearGradient {
                        bounds,
                        angle_deg: *angle_deg,
                        stops: stops.clone(),
                        border_radius,
                    });
                }
            }
        }

        // Inset Box Shadows (rendered over background)
        for shadow in &node.style.box_shadow {
            if shadow.inset {
                list.push(DrawCommand::DrawInsetShadow {
                    bounds,
                    shadow: shadow.clone(),
                    border_radius,
                });
            }
        }

        // Borders emitted independently so the style parser can resolve
        // solid, dashed, dotted, and double strokes.
        if draw_border_separately {
            if let Some(border_color) = node.style.border_color {
                list.push(DrawCommand::DrawBorder {
                    bounds,
                    widths: node.style.border_width,
                    color: border_color,
                    border_radius,
                    style: node.style.border_style,
                });
            }
        }

        // CSS outlines sit at the outside edge of the border box.
        if node.style.outline_width > 0.0 && node.style.outline_style != BorderStyle::None {
            if let Some(outline_color) = node.style.outline_color {
                let offset = node.style.outline_offset;
                let outline_radius = BorderRadius {
                    top_left: (border_radius.top_left + offset).max(0.0),
                    top_right: (border_radius.top_right + offset).max(0.0),
                    bottom_left: (border_radius.bottom_left + offset).max(0.0),
                    bottom_right: (border_radius.bottom_right + offset).max(0.0),
                };
                list.push(DrawCommand::DrawBorder {
                    bounds: Rect::new(
                        bounds.x - offset,
                        bounds.y - offset,
                        bounds.width + offset * 2.0,
                        bounds.height + offset * 2.0,
                    ),
                    widths: EdgeInsets::all(node.style.outline_width),
                    color: outline_color,
                    border_radius: outline_radius,
                    style: node.style.outline_style,
                });
            }
        }
    }

    fn paint_node_foreground_content(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        slots: Option<&mut SlotRecorder<'_>>,
    ) {
        let bounds = node.geometry.border_box;

        // Embedded 3D viewport paints inside the content box at this exact CSS stacking-context layer.
        if let Some(ref handle) = node.scene_3d {
            let vp_bounds = if node.geometry.content_box.width > 0.0
                && node.geometry.content_box.height > 0.0
            {
                node.geometry.content_box
            } else {
                bounds
            };
            if vp_bounds.width > 0.0 && vp_bounds.height > 0.0 {
                // The payload is normally the `Arc<Scene3D>` itself, so this
                // is a refcount bump with no mesh copy.
                if let Ok(scene) =
                    std::sync::Arc::clone(&handle.0).downcast::<crate::scene3d::Scene3D>()
                {
                    list.push(DrawCommand::DrawViewport3D {
                        bounds: vp_bounds,
                        scene,
                    });
                } else if let Some(scene_arc) = handle
                    .0
                    .downcast_ref::<std::sync::Arc<crate::scene3d::Scene3D>>()
                {
                    list.push(DrawCommand::DrawViewport3D {
                        bounds: vp_bounds,
                        scene: std::sync::Arc::clone(scene_arc),
                    });
                } else if let Some(cmds) = handle
                    .0
                    .downcast_ref::<Vec<crate::canvas2d::CanvasCommand>>()
                {
                    list.push(DrawCommand::DrawCanvas2D {
                        bounds: vp_bounds,
                        commands: cmds.clone(),
                    });
                } else if let Some(cmds_arc) = handle
                    .0
                    .downcast_ref::<std::sync::Arc<Vec<crate::canvas2d::CanvasCommand>>>()
                {
                    list.push(DrawCommand::DrawCanvas2D {
                        bounds: vp_bounds,
                        commands: (**cmds_arc).clone(),
                    });
                } else if let Ok(paint_cb) = std::sync::Arc::clone(&handle.0)
                    .downcast::<crate::canvas2d::Canvas2DPaintCallback>()
                {
                    let css_vars = collect_css_vars_from_style(&node.style);
                    let commands =
                        paint_cb.paint_with_css_vars(vp_bounds.width, vp_bounds.height, &css_vars);
                    let cmd_idx = list.commands.len();
                    list.push(DrawCommand::DrawCanvas2D {
                        bounds: vp_bounds,
                        commands,
                    });
                    if let Some(recorder) = slots {
                        recorder.canvas2d.push(Canvas2DPaintSlot {
                            cmd_idx,
                            entity_id: node.entity_id,
                            bounds: vp_bounds,
                            callback: paint_cb,
                            css_vars,
                        });
                    }
                } else if let Some(gpu_cb) = handle
                    .0
                    .downcast_ref::<crate::custom_shader::GpuSurfaceCallback>()
                {
                    list.push(DrawCommand::DrawGpuSurface {
                        bounds: vp_bounds,
                        callback: gpu_cb.clone(),
                    });
                }
            }
        }

        // Replaced raster content paints inside the content box.
        if let Some(ref image) = node.image {
            let image_bounds = if node.geometry.content_box.width > 0.0
                && node.geometry.content_box.height > 0.0
            {
                node.geometry.content_box
            } else {
                bounds
            };
            list.push(DrawCommand::DrawImage {
                bounds: image_bounds,
                image: image.clone(),
                object_fit: node.style.object_fit,
            });
        }

        // Text content on this node
        if !node.line_boxes.is_empty() {
            let mut fragments = Vec::new();
            for line in &node.line_boxes {
                if let Some(c) = cull {
                    if line.bounds.height > 0.0
                        && (line.bounds.y > c.y + c.height
                            || line.bounds.y + line.bounds.height < c.y)
                    {
                        continue;
                    }
                }
                fragments.extend(line.text_fragments.clone());
            }
            if !fragments.is_empty() {
                list.push(DrawCommand::DrawTextFragments { fragments });
            }
        } else if let Some(ref text) = node.text {
            let font_size = node.style.font_size;
            let line_height = node.style.line_height;
            let font_weight = node.style.font_weight;
            let color = node.style.color;
            let is_nowrap = matches!(
                node.style.white_space,
                strata_style::types::WhiteSpace::NoWrap | strata_style::types::WhiteSpace::Pre
            );
            let is_monospace = strata_layout::is_monospace_family(node.style.font_family);
            let text_align = node.style.text_align;
            let effective_text_w = node
                .transition_content_width()
                .map_or(node.geometry.content_box.width, |tw| {
                    node.geometry.content_box.width.max(tw)
                });
            // If layout already determined this single-paragraph text fits on one line
            // within its content box, suppress renderer-side re-wrapping so minor
            // advance deltas between the layout measurer and GPU glyph advances
            // never split an auto-sized flex/inline label onto two lines.
            let single_line_w = if !is_nowrap && effective_text_w > 0.0 && !text.contains('\n') {
                Some(
                    strata_layout::text::measure_text_bounds_styled_with_family(
                        text,
                        font_size,
                        line_height,
                        None,
                        is_monospace,
                        node.style.font_family,
                        font_weight,
                        node.style.font_style,
                    )
                    .0,
                )
            } else {
                None
            };
            let fits_single_line = single_line_w.is_some_and(|tw| tw <= effective_text_w + 0.5);
            let treat_as_single_line = is_nowrap || fits_single_line;
            let bounds_width = if effective_text_w > 0.0 && !treat_as_single_line {
                Some(effective_text_w)
            } else {
                None
            };
            let scroll_x = node.geometry.scroll_offset.x;
            let scroll_y = node.geometry.scroll_offset.y;
            let is_top_aligned = matches!(
                node.style.white_space,
                strata_style::types::WhiteSpace::PreWrap
                    | strata_style::types::WhiteSpace::PreLine
                    | strata_style::types::WhiteSpace::Pre
            ) || scroll_y != 0.0
                || text.contains('\n');
            let bounds_height = if !is_top_aligned && node.geometry.content_box.height > 0.0 {
                Some(node.geometry.content_box.height)
            } else {
                None
            };
            let align_offset = if treat_as_single_line
                && node.geometry.content_box.width > 0.0
                && scroll_x == 0.0
                && !matches!(
                    text_align,
                    strata_style::types::TextAlign::Left | strata_style::types::TextAlign::Justify
                ) {
                let tw = single_line_w.unwrap_or_else(|| {
                    strata_layout::text::measure_text_bounds_styled_with_family(
                        text,
                        font_size,
                        line_height,
                        None,
                        is_monospace,
                        node.style.font_family,
                        font_weight,
                        node.style.font_style,
                    )
                    .0
                });
                match text_align {
                    strata_style::types::TextAlign::Center => {
                        ((node.geometry.content_box.width - tw) / 2.0).max(0.0)
                    }
                    strata_style::types::TextAlign::Right => {
                        (node.geometry.content_box.width - tw).max(0.0)
                    }
                    _ => 0.0,
                }
            } else {
                0.0
            };

            let clip_rect = if node.style.overflow_x != Overflow::Visible
                || node.style.overflow_y != Overflow::Visible
                || scroll_x != 0.0
                || scroll_y != 0.0
            {
                let mut c = if node.geometry.content_box.width > 0.0
                    && node.geometry.content_box.height > 0.0
                {
                    node.geometry.content_box
                } else {
                    bounds
                };
                let overhang_x = Self::non_overflowing_text_clip_overhang_x(node);
                if overhang_x > 0.0 {
                    c.width += overhang_x;
                }
                if c.width > 0.0 && c.height > 0.0 {
                    Some(c)
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(cr) = clip_rect {
                list.push(DrawCommand::PushClip {
                    bounds: cr,
                    radius: BorderRadius::all(0.0),
                });
            }
            list.push(DrawCommand::DrawText {
                origin: (
                    node.geometry.content_box.x + align_offset - scroll_x,
                    node.geometry.content_box.y - scroll_y,
                ),
                bounds_width,
                bounds_height,
                text_align,
                text: text.clone(),
                font_size,
                line_height,
                font_weight,
                color,
                is_monospace,
                font_family: node.style.font_family,
            });
            if clip_rect.is_some() {
                list.push(DrawCommand::PopClip);
            }
        }

        // SVG Vector Path & Text content on this node
        if !node.svg_items.is_empty() {
            for item in &node.svg_items {
                let fill = if item.fill_is_current_color {
                    Some(node.style.color)
                } else {
                    item.fill_color
                };
                let stroke = if item.stroke_is_current_color {
                    Some(node.style.color)
                } else {
                    item.stroke_color.or_else(|| {
                        if fill.is_none()
                            && item.fill_gradient.is_none()
                            && item.stroke_gradient.is_none()
                        {
                            Some(node.style.color)
                        } else {
                            None
                        }
                    })
                };
                if let Some(ref svg_text) = item.text {
                    if !svg_text.content.is_empty() {
                        let scale_x = if item.view_box.0 > 0.0 {
                            bounds.width / item.view_box.0
                        } else {
                            1.0
                        };
                        let scale_y = if item.view_box.1 > 0.0 {
                            bounds.height / item.view_box.1
                        } else {
                            1.0
                        };
                        let avg_scale = ((scale_x + scale_y) * 0.5).max(0.01);
                        let font_size = (svg_text.font_size * avg_scale).max(1.0);
                        let text_color = fill
                            .or_else(|| item.fill_gradient.as_ref().and_then(|g| g.fallback_color()))
                            .or(stroke)
                            .unwrap_or(node.style.color);
                        let est_w = svg_text.content.chars().count() as f32 * font_size * 0.56;
                        let anchor_dx = match svg_text.text_anchor {
                            strata_style::TextAlign::Center => -est_w * 0.5,
                            strata_style::TextAlign::Right => -est_w,
                            _ => 0.0,
                        };
                        let px = bounds.x + svg_text.x * scale_x + anchor_dx;
                        let py = bounds.y + svg_text.y * scale_y - font_size * 0.80;
                        list.push(DrawCommand::DrawText {
                            origin: (px, py),
                            bounds_width: None,
                            bounds_height: None,
                            text_align: strata_style::TextAlign::Left,
                            text: svg_text.content.clone(),
                            font_size,
                            line_height: font_size * 1.2,
                            font_weight: svg_text.font_weight,
                            color: text_color,
                            is_monospace: strata_layout::is_monospace_family(
                                node.style.font_family,
                            ),
                            font_family: node.style.font_family,
                        });
                    }
                }
                if !item.path_data.is_empty() {
                    list.push(DrawCommand::DrawSvgPath {
                        bounds,
                        path_data: item.path_data.clone(),
                        stroke_color: stroke,
                        fill_color: fill,
                        fill_gradient: item.fill_gradient.clone(),
                        stroke_gradient: item.stroke_gradient.clone(),
                        stroke_width: item.stroke_width,
                        stroke_linecap: item.stroke_linecap,
                        stroke_linejoin: item.stroke_linejoin,
                        stroke_dasharray: item.stroke_dasharray.clone(),
                        fill_rule: item.fill_rule,
                        view_box: item.view_box,
                    });
                }
            }
        } else if let Some(ref path_data) = node.svg_path {
            list.push(DrawCommand::DrawSvgPath {
                bounds,
                path_data: path_data.clone(),
                stroke_color: Some(node.style.color),
                fill_color: None,
                fill_gradient: None,
                stroke_gradient: None,
                stroke_width: 2.0,
                stroke_linecap: strata_layout::StrokeLineCap::Round,
                stroke_linejoin: strata_layout::StrokeLineJoin::Round,
                stroke_dasharray: Vec::new(),
                fill_rule: strata_layout::FillRule::NonZero,
                view_box: (24.0, 24.0),
            });
        }
    }

    /// Paints an in-flow non-stacking-context node and its recursive children.
    pub fn paint_node_content(node: &LayoutNode, list: &mut DisplayList) {
        Self::paint_node_content_culled(node, list, None);
    }

    /// Paints an in-flow non-stacking-context node with optional spatial viewport culling.
    pub fn paint_node_content_culled(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
    ) {
        Self::paint_node_content_guarded(node, list, cull, 0);
    }

    /// Paints an in-flow non-stacking-context node with optional spatial viewport culling and active recursion depth guard.
    pub fn paint_node_content_guarded(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        depth: usize,
    ) {
        Self::paint_node_content_inner(node, list, cull, false, &[], depth, None);
    }

    fn paint_node_content_inner(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        skip_hoisted: bool,
        scrollbars: &[ScrollbarOverlay],
        depth: usize,
        mut slots: Option<&mut SlotRecorder<'_>>,
    ) {
        if depth >= Self::MAX_COMPOSITOR_DEPTH {
            return;
        }
        if node.style.display == Display::None {
            return;
        }
        if node.style.content_visibility == strata_style::types::ContentVisibility::Hidden {
            return;
        }

        let bounds = node.geometry.border_box;
        let clips_overflow = node.style.overflow_x != Overflow::Visible
            || node.style.overflow_y != Overflow::Visible
            || node.transition_layout_width_px.is_some()
            || node.transition_layout_height_px.is_some();
        let border_radius = node.style.border_radius;
        let has_any_radius = border_radius.top_left > 0.0
            || border_radius.top_right > 0.0
            || border_radius.bottom_left > 0.0
            || border_radius.bottom_right > 0.0;
        let should_clip =
            clips_overflow || (has_any_radius && (node.image.is_some() || node.scene_3d.is_some()));

        let has_scroll_offset = !node.geometry.scroll_offset_applied_to_children
            && (node.geometry.scroll_offset.x != 0.0 || node.geometry.scroll_offset.y != 0.0);
        let child_cull = if clips_overflow
            && bounds.width > 0.0
            && bounds.height > 0.0
            && node.style.position != Position::Fixed
        {
            match cull {
                Some(c) => match bounds.intersect(c) {
                    Some(ic) => Some(ic),
                    None => return,
                },
                None => None,
            }
        } else {
            cull
        };
        let child_cull = if has_scroll_offset {
            child_cull.map(|mut c| {
                c.x += node.geometry.scroll_offset.x;
                c.y += node.geometry.scroll_offset.y;
                c
            })
        } else {
            child_cull
        };

        let is_visible = match cull {
            Some(c) => {
                if node.style.position == Position::Fixed {
                    true
                } else if bounds.width > 0.0 && bounds.height > 0.0 {
                    bounds.intersect(c).is_some()
                } else {
                    true
                }
            }
            None => true,
        };

        let record_scroll = is_visible
            && slots.is_some()
            && node.entity_id.is_valid()
            && !node.is_top_layer
            && Self::has_scrollbar(node, scrollbars)
            && !Self::subtree_has_hoisted_descendants(node);
        let record_node = is_visible
            && slots.is_some()
            && node.entity_id.is_valid()
            && !node.is_top_layer
            && node.scene_3d.is_none()
            && Self::should_record_node_paint_slot(node)
            && !Self::has_scrollbar(node, scrollbars)
            && !Self::subtree_has_hoisted_descendants(node);
        let slot_start = if record_scroll || record_node {
            Some(list.commands.len())
        } else {
            None
        };

        if is_visible {
            Self::paint_node_box_decorations(node, list);

            if should_clip {
                let mut clip_bounds = if clips_overflow
                    && node.geometry.padding_box.width > 0.0
                    && node.geometry.padding_box.height > 0.0
                {
                    node.geometry.padding_box
                } else {
                    bounds
                };
                let overhang_x = Self::non_overflowing_text_clip_overhang_x(node);
                if overhang_x > 0.0 {
                    clip_bounds.width += overhang_x;
                }
                list.push(DrawCommand::PushClip {
                    bounds: clip_bounds,
                    radius: border_radius,
                });
            }

            Self::paint_node_foreground_content(node, list, cull, slots.as_deref_mut());
        }

        if has_scroll_offset {
            let mat = strata_primitives::geom::Matrix4x4::translation(
                -node.geometry.scroll_offset.x,
                -node.geometry.scroll_offset.y,
                0.0,
            );
            list.push(DrawCommand::PushTransform { matrix: mat });
        }

        let has_line_boxes = !node.line_boxes.is_empty();
        let parent_display = node.style.display;
        for child in &node.children {
            if child.is_top_layer || child.style.display == Display::None {
                continue;
            }
            if has_line_boxes
                && (child.text.is_some()
                    || (matches!(child.style.display, Display::Inline)
                        && !Self::inline_has_paintable_non_text_content(child)))
            {
                continue;
            }

            let child_is_sc = child.establishes_stacking_context_in(Some(parent_display), false);
            if skip_hoisted && (child_is_sc || child.style.position != Position::Static) {
                continue;
            }

            // In-flow child culling check: if child is strictly outside the cull rect, skip it
            if let Some(c) = child_cull {
                if child.style.position == Position::Static {
                    if child.geometry.border_box.y > c.y + c.height {
                        continue;
                    }
                    if child.geometry.border_box.height > 0.0
                        && child.geometry.border_box.y + child.geometry.border_box.height < c.y
                    {
                        continue;
                    }
                }
            }

            if child_is_sc {
                Self::paint_stacking_context_guarded_with_scrollbars(
                    child,
                    list,
                    child_cull,
                    scrollbars,
                    depth + 1,
                );
            } else {
                Self::paint_node_content_inner(
                    child,
                    list,
                    child_cull,
                    skip_hoisted,
                    scrollbars,
                    depth + 1,
                    slots.as_deref_mut(),
                );
            }
        }

        // Collapsed table boundaries paint once above cell content.
        Self::paint_collapsed_table_grid(node, list);

        if has_scroll_offset {
            list.push(DrawCommand::PopTransform);
        }

        if should_clip && is_visible {
            list.push(DrawCommand::PopClip);
        }

        if !skip_hoisted && is_visible {
            Self::emit_node_scrollbar(node, list, scrollbars);
        }

        if let (Some(start), Some(recorder)) = (slot_start, slots) {
            let end = list.commands.len();
            if record_scroll {
                let clip_bounds = if clips_overflow
                    && node.geometry.padding_box.width > 0.0
                    && node.geometry.padding_box.height > 0.0
                {
                    node.geometry.padding_box
                } else {
                    bounds
                };
                recorder.scroll.push(ScrollPaintSlot {
                    entity_id: node.entity_id,
                    start,
                    end,
                    thumb_cmd_idx: None,
                    clip_bounds,
                    clip_radius: border_radius,
                    is_stacking_context: false,
                    cull,
                    root_cull: cull,
                    inherited_steps: Vec::new(),
                    skip_hoisted,
                    depth,
                });
            }
            if record_node {
                recorder.nodes.push(NodePaintSlot {
                    entity_id: node.entity_id,
                    start,
                    end,
                    is_stacking_context: false,
                    cull,
                    root_cull: cull,
                    inherited_steps: Vec::new(),
                    skip_hoisted,
                    depth,
                });
            }
        }
    }
}

fn collect_css_vars_from_style(style: &strata_style::ComputedStyle) -> Vec<(String, String)> {
    let Some(ref map) = style.custom_properties else {
        return Vec::new();
    };
    let mut vars = Vec::with_capacity(map.len());
    for &(k_atom, v_atom) in map.iter() {
        if let (Some(k), Some(v)) = (
            strata_primitives::atom::resolve(k_atom),
            strata_primitives::atom::resolve(v_atom),
        ) {
            vars.push((k, v));
        }
    }
    vars
}

struct SlotRecorder<'a> {
    isolated: &'a mut Vec<IsolatedPaintSlot>,
    scroll: &'a mut Vec<ScrollPaintSlot>,
    canvas2d: &'a mut Vec<Canvas2DPaintSlot>,
    nodes: &'a mut Vec<NodePaintSlot>,
}

/// Command range and paint context recorded for a single hoverable, active-styled, transitionable,
/// or paint-contained node during display-list compilation so hover and transition-colors updates
/// can patch only the affected 1–2 node slices in place (< 50 us) without recompiling a full
/// `<Portal>` or document display list.
#[derive(Debug, Clone)]
pub struct NodePaintSlot {
    /// `EntityId` of the recorded layout node.
    pub entity_id: strata_primitives::EntityId,
    /// Inclusive start index into `DisplayList::commands`.
    pub start: usize,
    /// Exclusive end index into `DisplayList::commands`.
    pub end: usize,
    /// True when the slot covers a stacking context (`paint_stacking_context_inner`),
    /// false when it covers a normal-flow `paint_node_content_inner` subtree.
    pub is_stacking_context: bool,
    pub(crate) cull: Option<Rect>,
    pub(crate) root_cull: Option<Rect>,
    pub(crate) inherited_steps: Vec<ClipScrollStep>,
    pub skip_hoisted: bool,
    pub(crate) depth: usize,
}

/// Recorded command index and paint callback handle for a callback-driven `<Canvas2D>` element
/// emitted into a [`DisplayList`], enabling lightweight in-place re-rasterization without DOM
/// reconciliation or flex layout recalculation.
#[derive(Debug, Clone)]
pub struct Canvas2DPaintSlot {
    /// Exact index of the `DrawCommand::DrawCanvas2D` entry in `DisplayList::commands`.
    pub cmd_idx: usize,
    /// `EntityId` of the `<canvas>` layout node.
    pub entity_id: strata_primitives::EntityId,
    /// Resolved post-layout bounds of the canvas drawing area.
    pub bounds: Rect,
    /// Thread-safe drop-guard handle referencing the UI-thread paint closure.
    pub callback: std::sync::Arc<crate::canvas2d::Canvas2DPaintCallback>,
    /// Cascaded CSS custom properties resolved on the `<canvas>` node during layout.
    pub css_vars: Vec<(String, String)>,
}

/// Command range and inherited paint context recorded for a single isolated stacking context
/// (such as a `position: fixed` HUD overlay) during a full document display-list compile.
#[derive(Debug, Clone)]
pub struct IsolatedPaintSlot {
    /// `EntityId` of the isolated stacking context root node.
    pub entity_id: strata_primitives::EntityId,
    /// Inclusive start index into `DisplayList::commands`.
    pub start: usize,
    /// Exclusive end index into `DisplayList::commands`.
    pub end: usize,
    pub(crate) cull: Option<Rect>,
    pub(crate) root_cull: Option<Rect>,
    pub(crate) inherited_steps: Vec<ClipScrollStep>,
    pub(crate) depth: usize,
}

/// Command range and cull context recorded for a single Top-Layer `<Portal>` root
/// during display-list compilation so portal-local hover and transition updates can splice
/// ONLY that portal's draw commands without recompiling the document or 3D viewports.
#[derive(Debug, Clone)]
pub struct PortalPaintSlot {
    /// `EntityId` of the Top-Layer portal root node.
    pub entity_id: strata_primitives::EntityId,
    /// Inclusive start index into `DisplayList::commands`.
    pub start: usize,
    /// Exclusive end index into `DisplayList::commands`.
    pub end: usize,
    pub(crate) cull: Option<Rect>,
}

/// Command range and inherited paint context recorded for a scrollable container during a full
/// document display-list compile so scroll ticks can splice ONLY that container's commands.
#[derive(Debug, Clone)]
pub struct ScrollPaintSlot {
    /// `EntityId` of the scrollable container node.
    pub entity_id: strata_primitives::EntityId,
    /// Inclusive start index of the container's content slice in `DisplayList::commands`.
    pub start: usize,
    /// Exclusive end index of the container's content slice in `DisplayList::commands`.
    pub end: usize,
    /// Index of the container's scrollbar thumb `DrawRoundedRect` command when hoisted outside
    /// `[start..end)` into Layer 6 (`HoistedKind::Scrollbar`).
    pub thumb_cmd_idx: Option<usize>,
    /// Clip rectangle of the container's scrollable interior (`padding_box`).
    pub clip_bounds: Rect,
    /// Border radius applied to the container's overflow clip.
    pub clip_radius: BorderRadius,
    /// True when the slot covers a full stacking context (`paint_stacking_context_inner`),
    /// false when it covers a normal-flow `paint_node_content_inner` subtree.
    pub is_stacking_context: bool,
    pub(crate) cull: Option<Rect>,
    pub(crate) root_cull: Option<Rect>,
    pub(crate) inherited_steps: Vec<ClipScrollStep>,
    pub skip_hoisted: bool,
    pub(crate) depth: usize,
}

/// Pixel-exact scroll blit hint passed from the runtime to software/Cairo overlay presenters so
/// vertical scrolls can shift intact interior pixels in-place and rasterize only the newly
/// exposed edge strip and scrollbar thumb region.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollBlitHint {
    /// Clipped interior rectangle of the scrolled container in overlay pixel coordinates.
    pub clip_bounds: Rect,
    /// Border radius of the scroll container's overflow clip.
    pub clip_radius: BorderRadius,
    /// Pixel shift applied to content along X (positive moves pixels right).
    pub dx_px: i32,
    /// Pixel shift applied to content along Y (negative moves pixels up when scrolling down).
    pub dy_px: i32,
    /// Previous scrollbar thumb rect before this scroll step, if any.
    pub old_thumb_bounds: Option<Rect>,
    /// Updated scrollbar thumb rect after this scroll step, if any.
    pub new_thumb_bounds: Option<Rect>,
    /// True when the container paints a solid opaque background fill covering `clip_bounds`.
    pub opaque_background: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ClipScrollStep {
    clip: Option<(Rect, BorderRadius)>,
    scroll_offset: (f32, f32),
    is_abs_cb: bool,
    is_fixed_cb: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoistedKind {
    StackingContext,
    PositionedNode,
    Scrollbar,
}

struct HoistedParticipant<'a> {
    node: &'a LayoutNode,
    kind: HoistedKind,
    steps: Vec<ClipScrollStep>,
}

#[cfg(test)]
mod scroll_cull_tests {
    use super::*;
    use strata_layout::LayoutNode;
    use strata_style::types::{Color, ComputedStyle, Overflow};

    fn make_rect_node(y: f32, height: f32, color: Color) -> LayoutNode {
        let mut style = ComputedStyle::default();
        style.background_color = Some(color);
        let mut node = LayoutNode::new(style);
        node.geometry.border_box = Rect::new(0.0, y, 100.0, height);
        node.geometry.padding_box = node.geometry.border_box;
        node.geometry.content_box = node.geometry.border_box;
        node
    }

    #[test]
    fn test_scrolled_container_translates_cull_rect_into_unscrolled_content_space() {
        let top_color = Color::rgb(255, 0, 0);
        let visible_scrolled_color = Color::rgb(0, 255, 0);
        let far_below_color = Color::rgb(0, 0, 255);

        for is_stacking_context in [false, true] {
            let mut scroller_style = ComputedStyle::default();
            scroller_style.overflow_y = Overflow::Auto;
            if is_stacking_context {
                scroller_style.isolation = Isolation::Isolate;
            }
            let mut scroller = LayoutNode::new(scroller_style);
            scroller.geometry.border_box = Rect::new(0.0, 0.0, 100.0, 200.0);
            scroller.geometry.padding_box = scroller.geometry.border_box;
            scroller.geometry.content_box = scroller.geometry.border_box;
            scroller.geometry.scroll_offset.y = 150.0;
            // Children remain in unscrolled content space:
            // - top (y=0..40) is scrolled above the visible window [150..350]
            // - mid (y=250..290) is scrolled into view at viewport y=100..140
            // - far (y=500..540) is below the visible window [150..350]
            scroller.children = vec![
                make_rect_node(0.0, 40.0, top_color),
                make_rect_node(250.0, 40.0, visible_scrolled_color),
                make_rect_node(500.0, 40.0, far_below_color),
            ];

            let mut root = LayoutNode::new(ComputedStyle::default());
            root.geometry.border_box = Rect::new(0.0, 0.0, 100.0, 200.0);
            root.geometry.padding_box = root.geometry.border_box;
            root.geometry.content_box = root.geometry.border_box;
            root.children = vec![scroller];

            let list = Compositor::build_display_list_with_viewport(
                &root,
                Some(Rect::new(0.0, 0.0, 100.0, 200.0)),
            );
            let painted_colors: Vec<Color> = list
                .commands
                .iter()
                .filter_map(|cmd| match cmd {
                    DrawCommand::DrawRect { color, .. }
                    | DrawCommand::DrawRoundedRect { color, .. } => Some(*color),
                    _ => None,
                })
                .collect();

            assert!(
                painted_colors.contains(&visible_scrolled_color),
                "is_stacking_context={is_stacking_context}: scrolled-into-view child (y=250..290 with scroll_y=150) must be painted, got {:?}",
                painted_colors
            );
            assert!(
                !painted_colors.contains(&top_color),
                "is_stacking_context={is_stacking_context}: child scrolled above viewport (y=0..40 with scroll_y=150) must be culled"
            );
            assert!(
                !painted_colors.contains(&far_below_color),
                "is_stacking_context={is_stacking_context}: child far below viewport (y=500..540 with scroll_y=150) must be culled"
            );
        }
    }
}

#[cfg(test)]
mod coalesce_clip_tests {
    use super::*;

    fn clip(x: f32) -> DrawCommand {
        DrawCommand::PushClip {
            bounds: Rect::new(x, 0.0, 10.0, 10.0),
            radius: BorderRadius::default(),
        }
    }

    fn draw(x: f32) -> DrawCommand {
        DrawCommand::DrawRect {
            bounds: Rect::new(x, 0.0, 20.0, 20.0),
            color: Color::default(),
        }
    }

    #[test]
    fn nested_identical_clip_runs_are_coalesced() {
        let mut list = DisplayList::new();
        for c in [
            clip(1.0),
            clip(2.0),
            draw(1.0),
            DrawCommand::PopClip,
            DrawCommand::PopClip,
            clip(1.0),
            clip(2.0),
            draw(2.0),
            DrawCommand::PopClip,
            DrawCommand::PopClip,
        ] {
            list.push(c);
        }
        list.coalesce_redundant_clips();
        assert_eq!(
            list.commands,
            vec![
                clip(1.0),
                clip(2.0),
                draw(1.0),
                draw(2.0),
                DrawCommand::PopClip,
                DrawCommand::PopClip
            ]
        );
    }

    #[test]
    fn different_clips_are_not_merged() {
        let mut list = DisplayList::new();
        for c in [clip(1.0), draw(1.0), DrawCommand::PopClip, clip(2.0), draw(2.0), DrawCommand::PopClip] {
            list.push(c);
        }
        let before = list.commands.clone();
        list.coalesce_redundant_clips();
        assert_eq!(list.commands, before);
    }

    #[test]
    fn elides_empty_superset_and_contained_clips_and_remaps_slots() {
        let mut list = DisplayList::new();
        // 0..2: empty clip
        list.push(DrawCommand::PushClip { bounds: Rect::new(0.0, 0.0, 50.0, 50.0), radius: BorderRadius::default() });
        list.push(DrawCommand::PopClip);
        // 2..7: outer clip (10,10,40,40) containing superset inner clip (0,0,100,100) with overflowing child
        list.push(DrawCommand::PushClip { bounds: Rect::new(10.0, 10.0, 40.0, 40.0), radius: BorderRadius::default() });
        list.push(DrawCommand::PushClip { bounds: Rect::new(0.0, 0.0, 100.0, 100.0), radius: BorderRadius::default() });
        list.push(DrawCommand::DrawRect { bounds: Rect::new(5.0, 5.0, 80.0, 80.0), color: Color::rgb(255, 0, 0) });
        list.push(DrawCommand::PopClip);
        list.push(DrawCommand::PopClip);
        // 7..10: contained-content clip (0,0,50,50) with child inside (10,10,10,10)
        list.push(DrawCommand::PushClip { bounds: Rect::new(0.0, 0.0, 50.0, 50.0), radius: BorderRadius::default() });
        let target_draw_idx = list.commands.len();
        list.push(DrawCommand::DrawRect { bounds: Rect::new(10.0, 10.0, 10.0, 10.0), color: Color::rgb(0, 255, 0) });
        list.push(DrawCommand::PopClip);

        let mut c2d = vec![Canvas2DPaintSlot {
            cmd_idx: target_draw_idx,
            entity_id: strata_primitives::EntityId(1),
            bounds: Rect::new(10.0, 10.0, 10.0, 10.0),
            callback: crate::canvas2d::Canvas2DPaintCallback::new(std::rc::Rc::new(|_, _, _| {})),
            css_vars: Vec::new(),
        }];
        let mut iso = [];
        let mut scroll = [];
        list.coalesce_redundant_clips_with_slots(&mut iso, &mut scroll, &mut c2d);

        // Expected: outer PushClip, red DrawRect, outer PopClip, green DrawRect (4 commands total).
        assert_eq!(list.commands.len(), 4, "got {:?}", list.commands);
        assert!(matches!(list.commands[c2d[0].cmd_idx], DrawCommand::DrawRect { color, .. } if color == Color::rgb(0, 255, 0)));
    }

    #[test]
    fn preserves_clip_around_transformed_geometry_and_svg_paths() {
        // 1. PushClip wrapping PushTransform + rotated DrawRect whose pre-transform rect fits inside clip.
        let mut list = DisplayList::new();
        list.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 0.0, 100.0, 100.0),
            radius: BorderRadius::default(),
        });
        list.push(DrawCommand::PushTransform {
            matrix: strata_primitives::geom::Matrix4x4::rotation_z(0.785),
        });
        list.push(DrawCommand::DrawRect {
            bounds: Rect::new(10.0, 10.0, 60.0, 60.0),
            color: Color::rgb(0, 128, 255),
        });
        list.push(DrawCommand::PopTransform);
        list.push(DrawCommand::PopClip);
        list.coalesce_redundant_clips();
        assert!(
            matches!(list.commands.first(), Some(DrawCommand::PushClip { .. }))
                && matches!(list.commands.last(), Some(DrawCommand::PopClip)),
            "clip around transformed draw must never be elided: {:?}",
            list.commands
        );

        // 2. PushClip wrapping DrawSvgPath whose un-inflated bounds fit inside clip.
        let mut svg_list = DisplayList::new();
        svg_list.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 0.0, 100.0, 100.0),
            radius: BorderRadius::default(),
        });
        svg_list.push(DrawCommand::DrawSvgPath {
            bounds: Rect::new(10.0, 10.0, 40.0, 40.0),
            path_data: "M 0 0 L 40 40".to_string(),
            stroke_color: Some(Color::rgb(255, 255, 255)),
            fill_color: None,
            fill_gradient: None,
            stroke_gradient: None,
            stroke_width: 4.0,
            stroke_linecap: strata_layout::StrokeLineCap::Round,
            stroke_linejoin: strata_layout::StrokeLineJoin::Round,
            stroke_dasharray: Vec::new(),
            fill_rule: strata_layout::FillRule::NonZero,
            view_box: (40.0, 40.0),
        });
        svg_list.push(DrawCommand::PopClip);
        svg_list.coalesce_redundant_clips();
        assert!(
            matches!(svg_list.commands.first(), Some(DrawCommand::PushClip { .. }))
                && matches!(svg_list.commands.last(), Some(DrawCommand::PopClip)),
            "clip around DrawSvgPath must never be elided: {:?}",
            svg_list.commands
        );
    }

    #[test]
    fn preserves_smaller_nested_scroll_clip_around_transformed_content() {
        let outer_bounds = Rect::new(0.0, 0.0, 400.0, 600.0);
        let inner_bounds = Rect::new(0.0, 80.0, 400.0, 520.0);
        let mut list = DisplayList::new();
        list.push(DrawCommand::PushClip {
            bounds: outer_bounds,
            radius: BorderRadius::default(),
        });
        list.push(DrawCommand::PushClip {
            bounds: inner_bounds,
            radius: BorderRadius::default(),
        });
        list.push(DrawCommand::PushTransform {
            matrix: strata_primitives::geom::Matrix4x4::translation(0.0, -60.0, 0.0),
        });
        list.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 80.0, 400.0, 800.0),
            color: Color::rgb(64, 128, 255),
        });
        list.push(DrawCommand::PopTransform);
        list.push(DrawCommand::PopClip);
        list.push(DrawCommand::PopClip);

        let before = list.commands.clone();
        let mut iso = [];
        let mut scroll = [];
        let mut c2d = [];
        list.coalesce_redundant_clips_with_slots(&mut iso, &mut scroll, &mut c2d);

        assert_eq!(
            list.commands, before,
            "smaller nested scroll PushClip must not be elided as a superset of outer clip"
        );
        assert!(
            list.commands.iter().any(|cmd| matches!(
                cmd,
                DrawCommand::PushClip { bounds, .. } if *bounds == inner_bounds
            )),
            "inner scroll clip {:?} must be preserved: {:?}",
            inner_bounds,
            list.commands
        );
    }

    #[test]
    fn preserves_smaller_nested_clip_with_overflowing_child_and_elides_true_superset() {
        // 1. Smaller nested clip around an overflowing untransformed DrawRect must be preserved.
        let mut nested = DisplayList::new();
        nested.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 0.0, 400.0, 600.0),
            radius: BorderRadius::default(),
        });
        nested.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 80.0, 400.0, 520.0),
            radius: BorderRadius::default(),
        });
        nested.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 20.0, 400.0, 700.0),
            color: Color::rgb(255, 128, 0),
        });
        nested.push(DrawCommand::PopClip);
        nested.push(DrawCommand::PopClip);

        let nested_before = nested.commands.clone();
        nested.coalesce_redundant_clips();
        assert_eq!(
            nested.commands, nested_before,
            "smaller nested clip around overflowing content must be preserved"
        );

        // 2. True zero-radius superset inner clip (strictly larger than outer) IS elided,
        // even when its child overflows the inner clip itself.
        let mut superset = DisplayList::new();
        superset.push(DrawCommand::PushClip {
            bounds: Rect::new(50.0, 50.0, 100.0, 100.0),
            radius: BorderRadius::default(),
        });
        superset.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 0.0, 200.0, 200.0),
            radius: BorderRadius::default(),
        });
        superset.push(DrawCommand::DrawRect {
            bounds: Rect::new(-50.0, -50.0, 400.0, 400.0),
            color: Color::rgb(255, 0, 0),
        });
        superset.push(DrawCommand::PopClip);
        superset.push(DrawCommand::PopClip);

        superset.coalesce_redundant_clips();
        assert_eq!(
            superset.commands.len(),
            3,
            "true zero-radius superset inner clip should be elided: {:?}",
            superset.commands
        );
        assert!(matches!(
            superset.commands[0],
            DrawCommand::PushClip { bounds, .. } if bounds == Rect::new(50.0, 50.0, 100.0, 100.0)
        ));

        // 3. Rounded superset inner clip (non-zero radius) must NOT be elided.
        let mut rounded = DisplayList::new();
        rounded.push(DrawCommand::PushClip {
            bounds: Rect::new(50.0, 50.0, 100.0, 100.0),
            radius: BorderRadius::default(),
        });
        rounded.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 0.0, 200.0, 200.0),
            radius: BorderRadius::all(12.0),
        });
        rounded.push(DrawCommand::DrawRect {
            bounds: Rect::new(-50.0, -50.0, 400.0, 400.0),
            color: Color::rgb(0, 255, 0),
        });
        rounded.push(DrawCommand::PopClip);
        rounded.push(DrawCommand::PopClip);

        let rounded_before = rounded.commands.clone();
        rounded.coalesce_redundant_clips();
        assert_eq!(
            rounded.commands, rounded_before,
            "non-zero radius inner clip must not be elided as a rectangular superset"
        );
    }
}
