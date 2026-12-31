//! Inline stream tokenization, shaping, UAX #14 break rules, and continuous width measurement.

use super::super::font_metrics::FontMetrics;
use super::cache::metrics_for_style;
use super::{
    InlineFormattingContext, InlineItem, InlineLayoutOptions, InlineTextStyle,
    VerticalAlignment,
};
use super::super::shaper::ShapedGlyph;
use strata_primitives::geom::LayoutUnit;

/// Returns true if a token cannot begin a new line per Unicode UAX #14 (Japanese Kinsoku Shori Gyoto Kinsoku).
#[inline]
pub fn is_prohibited_line_start(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(c) => super::super::line_breaker::is_prohibited_start(c),
        None => false,
    }
}

/// Returns true if a token cannot end a line per Unicode UAX #14 (Japanese Kinsoku Shori Gyomatsu Kinsoku).
#[inline]
pub fn is_prohibited_line_end(text: &str) -> bool {
    let trimmed = text.trim_end_matches([' ', '\t']);
    if trimmed.len() != text.len() {
        return false;
    }
    match trimmed.chars().last() {
        Some(c) => super::super::line_breaker::is_prohibited_end(c),
        None => false,
    }
}

/// Returns true if a soft line break is permitted between two adjacent inline tokens per UAX #14.
#[inline]
pub(super) fn can_break_between(prev: &InlineToken, next: &InlineToken) -> bool {
    if prev.is_hard_break || next.is_hard_break {
        return true;
    }
    if is_prohibited_line_start(&next.text) || is_prohibited_line_end(&prev.text) {
        return false;
    }
    if let (Some(p_ch), Some(n_ch)) = (prev.text.chars().last(), next.text.chars().next()) {
        if super::super::line_breaker::can_break_between_chars(p_ch, n_ch) {
            return true;
        }
    }
    prev.can_break_after || next.atomic.is_some()
}

/// Internal intermediate token for breaking and measuring the inline stream.
#[derive(Debug, Clone)]
pub(super) struct InlineToken {
    pub(super) item_index: usize,
    pub(super) text: String,
    pub(super) style: InlineTextStyle,
    pub(super) glyphs: Vec<ShapedGlyph>,
    pub(super) width: f32,
    pub(super) can_break_after: bool,
    pub(super) is_hard_break: bool,
    pub(super) is_whitespace_only: bool,
    pub(super) atomic: Option<AtomicInlineData>,
}

#[derive(Debug, Clone)]
pub(super) struct AtomicInlineData {
    pub(super) node_index: usize,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) margin_left: f32,
    pub(super) margin_right: f32,
    #[allow(dead_code)]
    pub(super) vertical_align: VerticalAlignment,
}

impl InlineFormattingContext {
    /// Helper to emit a shaped text token.
    pub(super) fn make_text_token(
        &self,
        item_index: usize,
        text: String,
        style: &InlineTextStyle,
        font_metrics: &FontMetrics,
        can_break_after: bool,
    ) -> InlineToken {
        let is_whitespace_only = text.chars().all(|c| c.is_whitespace() || c == '\u{00A0}');
        let bidi_runs = self.bidi.resolve_runs(&text);
        let mut shaped = Vec::new();

        let opt_font = super::super::opentype::lookup_font_for_style(
            style.font_family,
            style.font_weight,
            style.font_style,
        );

        for run in bidi_runs {
            let run_slice = &text[run.start..run.end];
            let mut run_glyphs = if let Some(ref font) = opt_font {
                self.shaper
                    .shape_with_font(run_slice, font, style.font_size)
            } else {
                self.shaper
                    .shape(run_slice, font_metrics, style.is_monospace)
            };
            if run.is_rtl {
                run_glyphs.reverse();
            }
            shaped.extend(run_glyphs);
        }

        let mut token_width = 0.0f32;
        for g in &shaped {
            token_width += g.x_advance.to_f32();
        }

        if crate::text::get_family_styled_text_measurer().is_some() {
            let (meas_w, _) = crate::text::measure_text_bounds_styled_with_family(
                &text,
                style.font_size,
                1.0,
                None,
                style.is_monospace,
                style.font_family,
                style.font_weight,
                style.font_style,
            );
            if token_width > 0.0 && meas_w > 0.0 {
                let scale = meas_w / token_width;
                for g in &mut shaped {
                    g.x_advance = LayoutUnit::from_f32(g.x_advance.to_f32() * scale);
                }
                token_width = meas_w;
            } else if meas_w > 0.0 {
                token_width = meas_w;
            }
        } else if crate::text::get_family_text_measurer().is_some() {
            let (meas_w, _) = crate::text::measure_text_bounds_with_family(
                &text,
                style.font_size,
                1.0,
                None,
                style.is_monospace,
                style.font_family,
            );
            if token_width > 0.0 && meas_w > 0.0 {
                let scale = meas_w / token_width;
                for g in &mut shaped {
                    g.x_advance = LayoutUnit::from_f32(g.x_advance.to_f32() * scale);
                }
                token_width = meas_w;
            } else if meas_w > 0.0 {
                token_width = meas_w;
            }
        } else if let Some(styled_measurer) = crate::text::get_styled_text_measurer() {
            let (meas_w, _) = styled_measurer(
                &text,
                style.font_size,
                1.0,
                None,
                style.is_monospace,
                style.font_weight,
                style.font_style,
            );
            if token_width > 0.0 && meas_w > 0.0 {
                let scale = meas_w / token_width;
                for g in &mut shaped {
                    g.x_advance = LayoutUnit::from_f32(g.x_advance.to_f32() * scale);
                }
                token_width = meas_w;
            } else if meas_w > 0.0 {
                token_width = meas_w;
            }
        } else if crate::text::get_text_measurer().is_some() {
            let (meas_w, _) = crate::text::measure_text_bounds_ext(
                &text,
                style.font_size,
                1.0,
                None,
                style.is_monospace,
            );
            if token_width > 0.0 && meas_w > 0.0 {
                let scale = meas_w / token_width;
                for g in &mut shaped {
                    g.x_advance = LayoutUnit::from_f32(g.x_advance.to_f32() * scale);
                }
                token_width = meas_w;
            } else if meas_w > 0.0 {
                token_width = meas_w;
            }
        }

        InlineToken {
            item_index,
            text,
            style: style.clone(),
            glyphs: shaped,
            width: token_width,
            can_break_after,
            is_hard_break: false,
            is_whitespace_only,
            atomic: None,
        }
    }

    /// Computes the continuous width of a candidate line (`line_tokens` followed by `candidate`),
    /// measuring contiguous same-item, same-style text runs as single strings so per-token
    /// rounding (`ceil()` / ink bounds) never causes a line to wrap narrower than intrinsic
    /// `max-content` sizing.
    pub(super) fn measure_continuous_line_width(
        line_tokens: &[InlineToken],
        candidate: &[InlineToken],
    ) -> f32 {
        let mut total = 0.0f32;
        let all_len = line_tokens.len() + candidate.len();
        let token_at = |i: usize| -> &InlineToken {
            if i < line_tokens.len() {
                &line_tokens[i]
            } else {
                &candidate[i - line_tokens.len()]
            }
        };

        let mut i = 0;
        while i < all_len {
            let tok = token_at(i);
            if tok.atomic.is_some() {
                total += tok.width;
                i += 1;
                continue;
            }
            let target_item = tok.item_index;
            let target_style = &tok.style;
            let run_start = i;
            let mut sum_width = tok.width;
            i += 1;
            while i < all_len {
                let next = token_at(i);
                if next.atomic.is_some()
                    || next.item_index != target_item
                    || next.style != *target_style
                {
                    break;
                }
                sum_width += next.width;
                i += 1;
            }
            if i - run_start == 1 {
                total += sum_width;
                continue;
            }
            let mut merged = String::new();
            for j in run_start..i {
                merged.push_str(&token_at(j).text);
            }
            let measured = if crate::text::get_family_styled_text_measurer().is_some() {
                crate::text::measure_text_bounds_styled_with_family(
                    &merged,
                    target_style.font_size,
                    1.0,
                    None,
                    target_style.is_monospace,
                    target_style.font_family,
                    target_style.font_weight,
                    target_style.font_style,
                )
                .0
            } else if crate::text::get_family_text_measurer().is_some() {
                crate::text::measure_text_bounds_with_family(
                    &merged,
                    target_style.font_size,
                    1.0,
                    None,
                    target_style.is_monospace,
                    target_style.font_family,
                )
                .0
            } else if let Some(styled_measurer) = crate::text::get_styled_text_measurer() {
                styled_measurer(
                    &merged,
                    target_style.font_size,
                    1.0,
                    None,
                    target_style.is_monospace,
                    target_style.font_weight,
                    target_style.font_style,
                )
                .0
            } else if crate::text::get_text_measurer().is_some() {
                crate::text::measure_text_bounds_ext(
                    &merged,
                    target_style.font_size,
                    1.0,
                    None,
                    target_style.is_monospace,
                )
                .0
            } else {
                sum_width
            };
            total += if measured > 0.0 { measured } else { sum_width };
        }
        total
    }

    pub(super) fn tokenize_stream(
        &self,
        items: &[InlineItem],
        options: &InlineLayoutOptions,
    ) -> Vec<InlineToken> {
        // 1. Tokenize stream into break units
        let mut tokens: Vec<InlineToken> = Vec::new();
        for (item_idx, item) in items.iter().enumerate() {
            match item {
                InlineItem::HardBreak => {
                    tokens.push(InlineToken {
                        item_index: item_idx,
                        text: String::new(),
                        style: InlineTextStyle::default(),
                        glyphs: Vec::new(),
                        width: 0.0,
                        can_break_after: true,
                        is_hard_break: true,
                        is_whitespace_only: false,
                        atomic: None,
                    });
                }
                InlineItem::Atomic {
                    node_index,
                    width,
                    height,
                    margin_left,
                    margin_right,
                    vertical_align,
                } => {
                    tokens.push(InlineToken {
                        item_index: item_idx,
                        text: String::new(),
                        style: InlineTextStyle::default(),
                        glyphs: Vec::new(),
                        width: margin_left + width + margin_right,
                        can_break_after: true,
                        is_hard_break: false,
                        is_whitespace_only: false,
                        atomic: Some(AtomicInlineData {
                            node_index: *node_index,
                            width: *width,
                            height: *height,
                            margin_left: *margin_left,
                            margin_right: *margin_right,
                            vertical_align: *vertical_align,
                        }),
                    });
                }
                InlineItem::Text { text, style } => {
                    if text.is_empty() {
                        continue;
                    }

                    let font_metrics =
                        metrics_for_style(style.font_family, style.font_size, style.is_monospace);

                    let mut current_word = String::new();
                    for ch in text.chars() {
                        if ch == '\n' {
                            if !current_word.is_empty() {
                                tokens.push(self.make_text_token(
                                    item_idx,
                                    std::mem::take(&mut current_word),
                                    style,
                                    &font_metrics,
                                    true,
                                ));
                            }
                            tokens.push(InlineToken {
                                item_index: item_idx,
                                text: String::new(),
                                style: style.clone(),
                                glyphs: Vec::new(),
                                width: 0.0,
                                can_break_after: true,
                                is_hard_break: true,
                                is_whitespace_only: false,
                                atomic: None,
                            });
                        } else if ch == ' ' || ch == '\t' {
                            if !current_word.is_empty() {
                                current_word.push(ch);
                                tokens.push(self.make_text_token(
                                    item_idx,
                                    std::mem::take(&mut current_word),
                                    style,
                                    &font_metrics,
                                    true,
                                ));
                            } else {
                                if !options.white_space.collapses_spaces()
                                    || tokens.is_empty()
                                    || !tokens.last().is_some_and(|t| t.text.ends_with(' '))
                                {
                                    current_word.push(ch);
                                    tokens.push(self.make_text_token(
                                        item_idx,
                                        std::mem::take(&mut current_word),
                                        style,
                                        &font_metrics,
                                        true,
                                    ));
                                }
                            }
                        } else if ch == '-' || ch == '\u{2010}' || ch == '\u{00AD}' {
                            current_word.push(ch);
                            tokens.push(self.make_text_token(
                                item_idx,
                                std::mem::take(&mut current_word),
                                style,
                                &font_metrics,
                                true,
                            ));
                        } else if ch == '\u{200B}' {
                            if !current_word.is_empty() {
                                tokens.push(self.make_text_token(
                                    item_idx,
                                    std::mem::take(&mut current_word),
                                    style,
                                    &font_metrics,
                                    true,
                                ));
                            }
                        } else if ('\u{4E00}'..='\u{9FFF}').contains(&ch)
                            || ('\u{3400}'..='\u{4DBF}').contains(&ch)
                            || ('\u{3040}'..='\u{30FF}').contains(&ch)
                            || ('\u{AC00}'..='\u{D7AF}').contains(&ch)
                            || ('\u{3000}'..='\u{303F}').contains(&ch)
                            || ('\u{FF01}'..='\u{FF60}').contains(&ch)
                        {
                            if !current_word.is_empty() {
                                tokens.push(self.make_text_token(
                                    item_idx,
                                    std::mem::take(&mut current_word),
                                    style,
                                    &font_metrics,
                                    true,
                                ));
                            }
                            let can_break_after = !super::super::line_breaker::is_prohibited_end(ch);
                            let mut cjk_str = String::new();
                            cjk_str.push(ch);
                            tokens.push(self.make_text_token(
                                item_idx,
                                cjk_str,
                                style,
                                &font_metrics,
                                can_break_after,
                            ));
                        } else {
                            current_word.push(ch);
                        }
                    }

                    if !current_word.is_empty() {
                        tokens.push(self.make_text_token(
                            item_idx,
                            current_word,
                            style,
                            &font_metrics,
                            false,
                        ));
                    }
                }
            }
        }
        tokens
    }
}
