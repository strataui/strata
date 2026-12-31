use crate::compositor::{DisplayList, DrawCommand};
use strata_layout::Rect;
use strata_style::types::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum SlugFaceKey {
    SansRegular,
    SansBold,
    MonoRegular,
    MonoBold,
    SerifRegular,
    SerifBold,
}

impl SlugFaceKey {
    #[inline]
    pub(super) fn from_style(
        family: strata_primitives::AtomId,
        weight: strata_style::FontWeight,
        is_monospace: bool,
    ) -> Self {
        let is_bold = matches!(
            weight,
            strata_style::FontWeight::SemiBold
                | strata_style::FontWeight::Bold
                | strata_style::FontWeight::ExtraBold
                | strata_style::FontWeight::Black
        );
        if is_monospace || family == strata_primitives::AtomId::FONT_MONO {
            if is_bold {
                Self::MonoBold
            } else {
                Self::MonoRegular
            }
        } else if family == strata_primitives::AtomId::FONT_SERIF {
            if is_bold {
                Self::SerifBold
            } else {
                Self::SerifRegular
            }
        } else if is_bold {
            Self::SansBold
        } else {
            Self::SansRegular
        }
    }

    #[inline]
    fn query_params(self) -> (strata_primitives::AtomId, strata_style::FontWeight) {
        match self {
            Self::SansRegular => (
                strata_primitives::AtomId::FONT_SANS,
                strata_style::FontWeight::Normal,
            ),
            Self::SansBold => (
                strata_primitives::AtomId::FONT_SANS,
                strata_style::FontWeight::Bold,
            ),
            Self::MonoRegular => (
                strata_primitives::AtomId::FONT_MONO,
                strata_style::FontWeight::Normal,
            ),
            Self::MonoBold => (
                strata_primitives::AtomId::FONT_MONO,
                strata_style::FontWeight::Bold,
            ),
            Self::SerifRegular => (
                strata_primitives::AtomId::FONT_SERIF,
                strata_style::FontWeight::Normal,
            ),
            Self::SerifBold => (
                strata_primitives::AtomId::FONT_SERIF,
                strata_style::FontWeight::Bold,
            ),
        }
    }
}

type GlobalSlugGlyphMap = std::collections::HashMap<
    (SlugFaceKey, char),
    Option<std::sync::Arc<strata_gpu_path::AnalyticGlyph>>,
>;

static GLOBAL_SLUG_TTF_CACHE: std::sync::OnceLock<std::sync::RwLock<GlobalSlugGlyphMap>> =
    std::sync::OnceLock::new();

fn resolve_ttf_analytic_glyph(
    face: SlugFaceKey,
    ch: char,
) -> Option<std::sync::Arc<strata_gpu_path::AnalyticGlyph>> {
    if ch.is_ascii() {
        thread_local! {
            static ASCII_SLUG_CACHE: std::cell::RefCell<
                [[Option<Option<std::sync::Arc<strata_gpu_path::AnalyticGlyph>>>; 128]; 6]
            > = std::cell::RefCell::new(std::array::from_fn(|_| std::array::from_fn(|_| None)));
        }
        let f_idx = face as usize;
        let c_idx = ch as usize;
        if let Some(hit) = ASCII_SLUG_CACHE.with(|c| c.borrow()[f_idx][c_idx].clone()) {
            return hit;
        }
        let resolved = resolve_ttf_analytic_glyph_slow(face, ch);
        ASCII_SLUG_CACHE.with(|c| {
            c.borrow_mut()[f_idx][c_idx] = Some(resolved.clone());
        });
        return resolved;
    }
    resolve_ttf_analytic_glyph_slow(face, ch)
}

fn resolve_ttf_analytic_glyph_slow(
    face: SlugFaceKey,
    ch: char,
) -> Option<std::sync::Arc<strata_gpu_path::AnalyticGlyph>> {
    let cache =
        GLOBAL_SLUG_TTF_CACHE.get_or_init(|| std::sync::RwLock::new(std::collections::HashMap::new()));
    if let Ok(read) = cache.read() {
        if let Some(entry) = read.get(&(face, ch)) {
            return entry.clone();
        }
    }

    let (family, weight) = face.query_params();
    let extracted = strata_layout::typography::opentype::lookup_font_for_style(
        family,
        weight,
        strata_style::FontStyle::Normal,
    )
    .and_then(|font| font.extract_glyph_outline(ch))
    .map(|outline| {
        let curves = outline
            .curves
            .into_iter()
            .map(|(p0, p1, p2)| {
                strata_gpu_path::QuadraticBezier::new(
                    strata_gpu_path::Point2D::new(p0[0], p0[1]),
                    strata_gpu_path::Point2D::new(p1[0], p1[1]),
                    strata_gpu_path::Point2D::new(p2[0], p2[1]),
                )
            })
            .collect();
        std::sync::Arc::new(strata_gpu_path::AnalyticGlyph {
            char_code: ch,
            advance_width: outline.advance_width,
            bounds: strata_gpu_path::Rect2D::new(
                outline.bounds[0],
                outline.bounds[1],
                outline.bounds[2],
                outline.bounds[3],
            ),
            curves,
        })
    });

    if let Ok(mut write) = cache.write() {
        write.insert((face, ch), extracted.clone());
    }
    extracted
}

/// Slug-tier analytical GPU text compilation pipeline.
///
/// Compiles DisplayList text commands (`DrawText`, `DrawTextFragments`) into analytical
/// quadratic Bézier glyph instances and curve contours for hardware shader evaluation.
#[derive(Debug, Clone)]
pub struct GpuSlugTextPipeline {
    pub glyph_cache: strata_gpu_path::AnalyticGlyphCache,
    pub buffer: strata_gpu_path::SlugGlyphBuffer,
    pub total_glyphs: usize,
    pub total_curves: usize,
}

impl Default for GpuSlugTextPipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuSlugTextPipeline {
    pub fn new() -> Self {
        Self {
            glyph_cache: strata_gpu_path::AnalyticGlyphCache::with_standard_ascii(),
            buffer: strata_gpu_path::SlugGlyphBuffer::new(),
            total_glyphs: 0,
            total_curves: 0,
        }
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
        self.total_glyphs = 0;
        self.total_curves = 0;
    }

    /// Advances and returns the hardware synchronization fence.
    pub fn sync_barrier(&self) -> u64 {
        self.buffer.sync_barrier()
    }

    /// Checks if a hardware synchronization fence has been signaled.
    pub fn is_fence_synchronized(&self, fence: u64) -> bool {
        self.buffer.is_fence_synchronized(fence)
    }

    #[inline]
    fn char_advance_px(&self, face: SlugFaceKey, ch: char, font_size: f32, x_squeeze: f32) -> f32 {
        if let Some(glyph) = resolve_ttf_analytic_glyph(face, ch) {
            return glyph.advance_width * font_size * x_squeeze;
        }
        self.glyph_cache
            .get(ch)
            .map(|glyph| glyph.advance_width * font_size * x_squeeze)
            .unwrap_or(font_size * 0.5 * x_squeeze)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_text_run(
        &mut self,
        text: &str,
        start_x: f32,
        start_y: f32,
        font_size: f32,
        x_squeeze: f32,
        color: Color,
        clip_rect: Rect,
        face: SlugFaceKey,
    ) -> usize {
        self.push_text_run_with_bounds(
            text,
            start_x,
            start_y,
            None,
            None,
            font_size,
            1.2,
            strata_style::TextAlign::Left,
            x_squeeze,
            color,
            clip_rect,
            face,
        )
        .0
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_text_run_with_bounds(
        &mut self,
        text: &str,
        start_x: f32,
        start_y: f32,
        bounds_width: Option<f32>,
        bounds_height: Option<f32>,
        font_size: f32,
        line_height: f32,
        text_align: strata_style::TextAlign,
        x_squeeze: f32,
        color: Color,
        clip_rect: Rect,
        face: SlugFaceKey,
    ) -> (usize, Rect) {
        let (r, g, b, a) = color.to_f32();
        let color_f32 = [r, g, b, a];
        let clip_r = strata_gpu_path::Rect2D::new(
            clip_rect.x,
            clip_rect.y,
            clip_rect.x + clip_rect.width,
            clip_rect.y + clip_rect.height,
        );
        let step_y = crate::compositor::effective_draw_text_line_height(font_size, line_height);
        let (lines, start_y_off) = crate::compositor::layout_draw_text_lines(
            text,
            bounds_width,
            bounds_height,
            font_size,
            line_height,
            text_align,
            |ch| self.char_advance_px(face, ch, font_size, x_squeeze),
        );
        let mut pushed = 0usize;
        let mut max_end_x = start_x;
        let mut min_start_x = start_x;
        let base_y = start_y + start_y_off;
        let sx = (font_size * x_squeeze).max(1.0);
        let sy = font_size.max(1.0);
        let pad_px = 1.0f32;
        let pad_x = pad_px / sx;
        let pad_y = pad_px / sy;

        for (line_idx, (line_ox, line_str)) in lines.iter().enumerate() {
            let mut cursor_x = start_x + line_ox;
            min_start_x = min_start_x.min(cursor_x);
            let cursor_y = base_y + line_idx as f32 * step_y;
            for ch in line_str.chars() {
                let ttf_glyph = resolve_ttf_analytic_glyph(face, ch);
                let glyph_opt: Option<&strata_gpu_path::AnalyticGlyph> = match ttf_glyph.as_deref()
                {
                    Some(g) => Some(g),
                    None => self.glyph_cache.get(ch),
                };

                if let Some(glyph) = glyph_opt {
                    let advance_px = glyph.advance_width * font_size * x_squeeze;
                    let (screen_min_x, screen_min_y, screen_w, screen_h, padded_glyph_bounds) =
                        if !glyph.curves.is_empty() {
                            let smin_x = cursor_x + glyph.bounds.min_x * sx - pad_px;
                            let smin_y = cursor_y + glyph.bounds.min_y * sy - pad_px;
                            let smax_x = cursor_x + glyph.bounds.max_x * sx + pad_px;
                            let smax_y = cursor_y + glyph.bounds.max_y * sy + pad_px;
                            (
                                smin_x,
                                smin_y,
                                (smax_x - smin_x).max(1.0),
                                (smax_y - smin_y).max(1.0),
                                strata_gpu_path::Rect2D::new(
                                    glyph.bounds.min_x - pad_x,
                                    glyph.bounds.min_y - pad_y,
                                    glyph.bounds.max_x + pad_x,
                                    glyph.bounds.max_y + pad_y,
                                ),
                            )
                        } else {
                            (
                                cursor_x,
                                cursor_y,
                                advance_px.max(1.0),
                                font_size.max(1.0),
                                glyph.bounds,
                            )
                        };
                    let screen_bounds = strata_gpu_path::Rect2D::new(
                        screen_min_x,
                        screen_min_y,
                        screen_min_x + screen_w,
                        screen_min_y + screen_h,
                    );
                    if clip_rect
                        .intersect(Rect::new(screen_min_x, screen_min_y, screen_w, screen_h))
                        .is_some()
                        && self.buffer.push_glyph_with_bounds(
                            glyph,
                            screen_bounds,
                            padded_glyph_bounds,
                            color_f32,
                            clip_r,
                        )
                    {
                        self.total_glyphs += 1;
                        self.total_curves += glyph.curves.len();
                        pushed += 1;
                    }
                    cursor_x += advance_px;
                } else {
                    cursor_x += font_size * 0.5 * x_squeeze;
                }
            }
            max_end_x = max_end_x.max(cursor_x);
        }
        let total_h = (lines.len().max(1) as f32 * step_y).max(font_size).max(1.0);
        let run_rect = Rect::new(
            min_start_x,
            base_y,
            (max_end_x - min_start_x).max(1.0),
            total_h,
        );
        (pushed, run_rect)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_canvas_text(
        &mut self,
        bounds: Rect,
        text: &str,
        x: f32,
        y: f32,
        color: Color,
        font_size: f32,
        text_align: crate::canvas2d::CanvasTextAlign,
        text_baseline: crate::canvas2d::CanvasTextBaseline,
        max_width: Option<f32>,
        canvas_clip: Rect,
    ) -> (usize, Rect) {
        let face = SlugFaceKey::SansRegular;
        let scale = font_size;
        let raw_w: f32 = text
            .chars()
            .map(|ch| self.char_advance_px(face, ch, scale, 1.0))
            .sum();
        let x_squeeze = match max_width {
            Some(mw) if mw > 0.0 && raw_w > mw => mw / raw_w,
            _ => 1.0,
        };
        let total_w = raw_w * x_squeeze;
        let cursor_x = bounds.x
            + match text_align {
                crate::canvas2d::CanvasTextAlign::Left
                | crate::canvas2d::CanvasTextAlign::Start => x,
                crate::canvas2d::CanvasTextAlign::Center => x - total_w * 0.5,
                crate::canvas2d::CanvasTextAlign::Right | crate::canvas2d::CanvasTextAlign::End => {
                    x - total_w
                }
            };
        let cursor_y = bounds.y
            + match text_baseline {
                crate::canvas2d::CanvasTextBaseline::Top
                | crate::canvas2d::CanvasTextBaseline::Hanging => y,
                crate::canvas2d::CanvasTextBaseline::Middle => y - scale * 0.5,
                crate::canvas2d::CanvasTextBaseline::Bottom
                | crate::canvas2d::CanvasTextBaseline::Ideographic => y - scale,
                crate::canvas2d::CanvasTextBaseline::Alphabetic => y - scale * 0.8,
            };
        let run_rect = Rect::new(cursor_x, cursor_y, total_w.max(1.0), scale.max(1.0));
        let pushed = self.push_text_run(
            text,
            cursor_x,
            cursor_y,
            scale,
            x_squeeze,
            color,
            canvas_clip,
            face,
        );
        (pushed, run_rect)
    }

    /// Compiles all DrawText commands in a DisplayList into the Slug GPU buffer.
    pub fn compile_display_list(
        &mut self,
        list: &DisplayList,
        viewport_width: f32,
        viewport_height: f32,
        damage: Option<Rect>,
    ) -> usize {
        self.clear();
        let default_clip = damage.unwrap_or(Rect::new(0.0, 0.0, viewport_width, viewport_height));

        for cmd in list.commands() {
            match cmd {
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
                    let face = SlugFaceKey::from_style(*font_family, *font_weight, *is_monospace);
                    self.push_text_run_with_bounds(
                        text,
                        origin.0,
                        origin.1,
                        *bounds_width,
                        *bounds_height,
                        *font_size,
                        *line_height,
                        *text_align,
                        1.0,
                        *color,
                        default_clip,
                        face,
                    );
                }
                DrawCommand::DrawTextFragments { fragments } => {
                    for frag in fragments {
                        let face = SlugFaceKey::from_style(
                            frag.style.font_family,
                            frag.style.font_weight,
                            frag.style.font_family == strata_primitives::AtomId::FONT_MONO,
                        );
                        self.push_text_run(
                            &frag.text,
                            frag.bounds.x,
                            frag.bounds.y,
                            frag.style.font_size,
                            1.0,
                            frag.style.color,
                            default_clip,
                            face,
                        );
                    }
                }
                DrawCommand::DrawCanvas2D { bounds, commands } => {
                    let Some(base_clip) = bounds.intersect(default_clip) else {
                        continue;
                    };
                    let mut active_clip = Some(base_clip);
                    let mut clip_stack: Vec<Option<Rect>> = Vec::new();

                    for ccmd in commands {
                        match ccmd {
                            crate::canvas2d::CanvasCommand::Save => {
                                clip_stack.push(active_clip);
                            }
                            crate::canvas2d::CanvasCommand::Restore => {
                                if let Some(prev) = clip_stack.pop() {
                                    active_clip = prev;
                                }
                            }
                            crate::canvas2d::CanvasCommand::ClipPath { verbs } => {
                                if let Some(vbbox) =
                                    crate::canvas2d::canvas_verbs_bounds(verbs, bounds.x, bounds.y)
                                {
                                    active_clip = active_clip.and_then(|c| c.intersect(vbbox));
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
                                self.push_canvas_text(
                                    *bounds,
                                    text,
                                    *x,
                                    *y,
                                    *color,
                                    *font_size,
                                    *text_align,
                                    *text_baseline,
                                    *max_width,
                                    canvas_clip,
                                );
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }

        self.total_curves = self.buffer.curves.len();
        self.total_glyphs
    }

    #[inline]
    pub fn instance_bytes(&self) -> &[u8] {
        self.buffer.instances_as_bytes()
    }

    #[inline]
    pub fn curve_bytes(&self) -> &[u8] {
        self.buffer.curves_as_bytes()
    }
}
