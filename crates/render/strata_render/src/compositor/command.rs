use crate::scene3d::Scene3D;
use strata_layout::Rect;
use strata_primitives::geom::EdgeInsets;
use strata_style::effects::{BackdropFilter, ClipPath};
use strata_style::types::{BlendMode, BorderRadius, BorderStyle, BoxShadow, Color, ColorStop, FontWeight};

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
