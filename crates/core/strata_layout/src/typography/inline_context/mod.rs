//! Inline Formatting Context (IFC), Line Boxes, and Subpixel Vertical Alignment.
//!
//! Organizes shaped glyph runs into line boxes, resolves vertical alignments,
//! and computes final subpixel layout bounds with full Blink LayoutNG parity.

mod cache;
mod tokenize;
mod types;

pub use tokenize::{is_prohibited_line_end, is_prohibited_line_start};
pub use types::{
    AtomicFragment, InlineItem, InlineLayoutOptions, InlineLayoutResult, InlineTextStyle,
    LineBox, TextFragment, VerticalAlignment,
};

use super::bidi::BidiEngine;
use super::font_metrics::{compute_half_leading, CssStrut, FontHeight};
use super::line_breaker::LineBreaker;
use super::shaper::TextShaper;
use cache::{inline_layout_cache_key, lookup_cached_layout, metrics_for_style, store_cached_layout};
use crate::exclusions::LineOpportunity;
use crate::geometry::Rect;
use strata_primitives::geom::LayoutUnit;
use tokenize::{can_break_between, InlineToken};

/// High-performance Inline Formatting Context engine.
#[derive(Debug, Clone, Default)]
pub struct InlineFormattingContext {
    bidi: BidiEngine,
    shaper: TextShaper,
    #[allow(dead_code)]
    line_breaker: LineBreaker,
}

impl InlineFormattingContext {
    pub fn new() -> Self {
        Self {
            bidi: BidiEngine::new(),
            shaper: TextShaper::new(),
            line_breaker: LineBreaker::new(),
        }
    }

    /// Lays out a heterogeneous stream of inline phrasing items (text runs, atomic boxes, hard breaks).
    pub fn layout_inline_stream(
        &self,
        items: &[InlineItem],
        options: &InlineLayoutOptions,
    ) -> InlineLayoutResult {
        let _prof = crate::prof::Scope::new(crate::prof::Slot::Inline);
        let cacheable = options.exclusion_space.is_none();
        let cache_key = if cacheable {
            Some(inline_layout_cache_key(items, options))
        } else {
            None
        };
        if let Some(key) = cache_key {
            if let Some(result) = lookup_cached_layout(key) {
                return result;
            }
        }

        let result = self.layout_inline_stream_inner(items, options);
        if let (Some(key), true) = (cache_key, cacheable) {
            store_cached_layout(key, result.clone());
        }
        result
    }

    fn layout_inline_stream_inner(
        &self,
        items: &[InlineItem],
        options: &InlineLayoutOptions,
    ) -> InlineLayoutResult {
        let strut_family = items
            .iter()
            .find_map(|item| match item {
                InlineItem::Text { style, .. } => Some(style.font_family),
                _ => None,
            })
            .unwrap_or(strata_primitives::AtomId::FONT_SANS);
        let strut_metrics =
            metrics_for_style(strut_family, options.font_size, options.is_monospace);
        let strut = CssStrut::new(&strut_metrics, options.line_height);

        if items.is_empty() {
            let height = strut.line_height.to_f32();
            return InlineLayoutResult {
                lines: Vec::new(),
                total_width: 0.0,
                total_height: height,
                line_count: 0,
            };
        }

        let tokens = self.tokenize_stream(items, options);

        if tokens.is_empty() {
            let height = strut.line_height.to_f32();
            return InlineLayoutResult {
                lines: Vec::new(),
                total_width: 0.0,
                total_height: height,
                line_count: 0,
            };
        }

        // 2. Line breaking and assembly pass with dynamic exclusion opportunities
        let container_w = options.max_width.unwrap_or(f32::MAX);
        let allows_soft_wrap =
            options.white_space.allows_soft_wrap() && options.max_width.is_some();

        let mut line_boxes: Vec<LineBox> = Vec::new();
        let mut current_y = 0.0f32;
        let mut max_total_width = 0.0f32;

        let mut token_idx = 0;
        let num_tokens = tokens.len();

        while token_idx < num_tokens {
            let line_start_idx = token_idx;
            let mut line_tokens: Vec<InlineToken> = Vec::new();
            let mut line_width = 0.0f32;
            let mut is_hard_break = false;

            // Estimate line height for exclusion query
            let est_line_height = strut.line_height.to_f32();
            let bfc_y = options.bfc_offset_y + current_y;

            let opp = if let Some(es) = options.exclusion_space {
                es.line_opportunity(bfc_y, est_line_height, container_w)
            } else {
                LineOpportunity {
                    start_x: 0.0,
                    available_width: container_w,
                    left_float_edge: 0.0,
                    right_float_edge: container_w,
                }
            };

            // If available width is too narrow (< 20px) and floats exist, drop down past the float
            if opp.available_width < 20.0 && container_w > 50.0 {
                if let Some(es) = options.exclusion_space {
                    if let Some(next_bottom) = es.next_float_bottom_after(bfc_y) {
                        current_y = next_bottom - options.bfc_offset_y;
                        continue;
                    }
                }
            }

            while token_idx < num_tokens {
                let tok = &tokens[token_idx];

                if tok.is_hard_break {
                    is_hard_break = true;
                    token_idx += 1;
                    break;
                }

                // Skip leading whitespace on newly wrapped line
                if line_tokens.is_empty()
                    && tok.is_whitespace_only
                    && options.white_space.collapses_spaces()
                {
                    token_idx += 1;
                    continue;
                }

                // Group contiguous tokens without a valid break point between them (e.g. "version.[30]")
                let mut cluster_end = token_idx + 1;
                while cluster_end < num_tokens
                    && !tokens[cluster_end].is_hard_break
                    && !can_break_between(&tokens[cluster_end - 1], &tokens[cluster_end])
                {
                    cluster_end += 1;
                }
                let cluster_width: f32 =
                    tokens[token_idx..cluster_end].iter().map(|t| t.width).sum();

                let mut candidate_line_width = line_width + cluster_width;
                if allows_soft_wrap
                    && !line_tokens.is_empty()
                    && (candidate_line_width > opp.available_width + 0.5)
                    && line_tokens
                        .last()
                        .is_none_or(|prev| can_break_between(prev, tok))
                {
                    let continuous_w = Self::measure_continuous_line_width(
                        &line_tokens,
                        &tokens[token_idx..cluster_end],
                    );
                    if continuous_w > opp.available_width + 0.5 {
                        break;
                    }
                    candidate_line_width = continuous_w;
                }

                // If line is empty and unbreakable cluster exceeds available_width:
                // Check if dropping past float gives more width
                if line_tokens.is_empty()
                    && allows_soft_wrap
                    && cluster_width > opp.available_width + 0.5
                    && opp.available_width < container_w
                {
                    if let Some(es) = options.exclusion_space {
                        if let Some(next_bottom) = es.next_float_bottom_after(bfc_y) {
                            current_y = next_bottom - options.bfc_offset_y;
                            break;
                        }
                    }
                }

                line_width = candidate_line_width;
                for tok in &tokens[token_idx..cluster_end] {
                    line_tokens.push(tok.clone());
                }
                token_idx = cluster_end;
            }

            // If we broke because of float drop-down on empty line, retry
            if line_tokens.is_empty() && !is_hard_break {
                if token_idx == line_start_idx {
                    // Force consume at least one token to avoid infinite loop
                    line_tokens.push(tokens[token_idx].clone());
                    token_idx += 1;
                } else {
                    continue;
                }
            }

            // Assemble LineBox for this line
            let has_text_tokens = line_tokens
                .iter()
                .any(|tok| tok.atomic.is_none() && !tok.is_whitespace_only);
            let (mut line_max_ascent, mut line_max_descent) = if has_text_tokens {
                (
                    strut.metrics.ascent.to_f32(),
                    strut.metrics.descent.to_f32(),
                )
            } else {
                (0.0f32, 0.0f32)
            };

            for tok in &line_tokens {
                if let Some(ref at) = tok.atomic {
                    line_max_ascent = line_max_ascent.max(at.height);
                } else {
                    let tok_metrics = metrics_for_style(
                        tok.style.font_family,
                        tok.style.font_size,
                        tok.style.is_monospace,
                    );
                    let lh = tok
                        .style
                        .line_height
                        .unwrap_or_else(|| tok_metrics.default_line_height().to_f32());
                    let (la, lb) = compute_half_leading(
                        LayoutUnit::from_f32(lh),
                        tok_metrics.ascent,
                        tok_metrics.descent,
                    );
                    let a = (tok_metrics.ascent + la).to_f32();
                    let d = (tok_metrics.descent + lb).to_f32();
                    line_max_ascent = line_max_ascent.max(a);
                    line_max_descent = line_max_descent.max(d);
                }
            }

            let actual_line_height = line_max_ascent + line_max_descent;
            let base_vertical_shift = match options.vertical_align {
                VerticalAlignment::Baseline => 0.0,
                VerticalAlignment::Top => {
                    -((strut.line_height - strut_metrics.natural_height()).to_f32() / 2.0)
                }
                VerticalAlignment::Bottom => {
                    (strut.line_height - strut_metrics.natural_height()).to_f32() / 2.0
                }
                VerticalAlignment::Middle => {
                    (strut_metrics.x_height.to_f32() / 2.0) - (options.font_size * 0.25)
                }
                VerticalAlignment::Sub => options.font_size * 0.20,
                VerticalAlignment::Super => -(options.font_size * 0.35),
                VerticalAlignment::TextTop => 0.0,
                VerticalAlignment::TextBottom => 0.0,
            };
            let line_baseline = line_max_ascent + base_vertical_shift;

            let mut text_fragments = Vec::new();
            let mut atomic_fragments = Vec::new();
            let mut line_glyphs = Vec::new();
            let mut cur_x = opp.start_x;

            let mut idx = 0;
            while idx < line_tokens.len() {
                let tok = &line_tokens[idx];
                if let Some(ref at) = tok.atomic {
                    let ax = cur_x + at.margin_left;
                    let ay = current_y + (line_baseline - at.height);
                    atomic_fragments.push(AtomicFragment {
                        bounds: Rect::from_xywh(ax, ay, at.width, at.height),
                        node_index: at.node_index,
                    });
                    cur_x += at.margin_left + at.width + at.margin_right;
                    idx += 1;
                } else {
                    let target_item = tok.item_index;
                    let target_style = tok.style.clone();
                    let mut merged_text = String::new();
                    let mut merged_width = 0.0f32;
                    let start_x = cur_x;

                    while idx < line_tokens.len() {
                        let t = &line_tokens[idx];
                        if t.atomic.is_some()
                            || t.item_index != target_item
                            || t.style != target_style
                        {
                            break;
                        }
                        merged_text.push_str(&t.text);
                        merged_width += t.width;
                        line_glyphs.extend_from_slice(&t.glyphs);
                        cur_x += t.width;
                        idx += 1;
                    }

                    // Pango paints the merged fragment as one continuously shaped
                    // string, whose advance is slightly wider than the sum of the
                    // individually measured token widths. Measure the merged run so
                    // the fragment width and the cursor advance match paint.
                    let frag_width = if crate::text::get_family_styled_text_measurer().is_some() {
                        let (measured_w, _) = crate::text::measure_text_bounds_styled_with_family(
                            &merged_text,
                            target_style.font_size,
                            1.0,
                            None,
                            target_style.is_monospace,
                            target_style.font_family,
                            target_style.font_weight,
                            target_style.font_style,
                        );
                        if measured_w > 0.0 {
                            measured_w
                        } else {
                            merged_width
                        }
                    } else {
                        merged_width
                    };
                    // Replace the accumulated token-sum advance with the continuous
                    // width so the next fragment starts at the painted position.
                    cur_x += frag_width - merged_width;

                    let tok_metrics = metrics_for_style(
                        target_style.font_family,
                        target_style.font_size,
                        target_style.is_monospace,
                    );

                    let vertical_shift = match target_style.vertical_align {
                        VerticalAlignment::Baseline => 0.0,
                        VerticalAlignment::Top => -(line_max_ascent - tok_metrics.ascent.to_f32()),
                        VerticalAlignment::Bottom => {
                            line_max_descent - tok_metrics.descent.to_f32()
                        }
                        VerticalAlignment::Middle => {
                            (tok_metrics.x_height.to_f32() / 2.0) - (target_style.font_size * 0.25)
                        }
                        VerticalAlignment::Sub => target_style.font_size * 0.20,
                        VerticalAlignment::Super => -(target_style.font_size * 0.35),
                        VerticalAlignment::TextTop => 0.0,
                        VerticalAlignment::TextBottom => 0.0,
                    };

                    let frag_baseline = current_y + line_baseline + vertical_shift;
                    let frag_y = frag_baseline - tok_metrics.ascent.to_f32();
                    let frag_h = (tok_metrics.ascent + tok_metrics.descent).to_f32();

                    text_fragments.push(TextFragment {
                        bounds: Rect::from_xywh(start_x, frag_y, frag_width, frag_h),
                        text: merged_text,
                        baseline_y: frag_baseline,
                        font_family: target_style.font_family,
                        style: target_style,
                        item_index: target_item,
                    });
                }
            }

            let line_box_width = cur_x - opp.start_x;
            if cur_x > max_total_width {
                max_total_width = cur_x;
            }

            line_boxes.push(LineBox {
                bounds: Rect::from_xywh(opp.start_x, current_y, line_box_width, actual_line_height),
                baseline: line_baseline,
                metrics: FontHeight::new(
                    LayoutUnit::from_f32(line_max_ascent),
                    LayoutUnit::from_f32(line_max_descent),
                ),
                glyphs: line_glyphs,
                text_fragments,
                atomic_fragments,
                is_hard_break,
            });

            current_y += actual_line_height;
        }

        let total_lines = line_boxes.len();
        let total_height = if total_lines == 0 {
            strut.line_height.to_f32()
        } else {
            current_y
        };

        InlineLayoutResult {
            lines: line_boxes,
            total_width: max_total_width,
            total_height,
            line_count: total_lines,
        }
    }

    /// Formats input text into positioned line boxes, honoring metrics, BiDi, and line breaks.
    pub fn layout_text(&self, text: &str, options: &InlineLayoutOptions) -> InlineLayoutResult {
        if options.exclusion_space.is_none() && text.len() >= 8192 && text.contains("\n\n") {
            let paragraphs: Vec<&str> = text.split("\n\n").collect();
            if paragraphs.len() >= 2 {
                return self.layout_text_parallel(&paragraphs, options);
            }
        }
        let style = InlineTextStyle {
            font_size: options.font_size,
            vertical_align: options.vertical_align,
            line_height: options.line_height,
            is_monospace: options.is_monospace,
            ..Default::default()
        };
        let item = InlineItem::Text {
            text: text.to_string(),
            style,
        };
        self.layout_inline_stream(&[item], options)
    }

    fn layout_text_parallel(
        &self,
        paragraphs: &[&str],
        options: &InlineLayoutOptions,
    ) -> InlineLayoutResult {
        let strut_family = strata_primitives::AtomId::FONT_SANS;
        let strut_metrics =
            metrics_for_style(strut_family, options.font_size, options.is_monospace);
        let strut = CssStrut::new(&strut_metrics, options.line_height);
        let empty_line_h = strut.line_height.to_f32();

        // Process paragraphs in parallel using std::thread::scope
        let results: Vec<InlineLayoutResult> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(paragraphs.len());
            for &para in paragraphs {
                let opts = *options;
                let h = s.spawn(move || {
                    let ifc = InlineFormattingContext::new();
                    let style = InlineTextStyle {
                        font_size: opts.font_size,
                        vertical_align: opts.vertical_align,
                        line_height: opts.line_height,
                        is_monospace: opts.is_monospace,
                        ..Default::default()
                    };
                    let item = InlineItem::Text {
                        text: para.to_string(),
                        style,
                    };
                    ifc.layout_inline_stream(&[item], &opts)
                });
                handles.push(h);
            }
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });

        // Merge results sequentially preserving correct Y coordinates and line boxes
        let mut merged_lines = Vec::new();
        let mut current_y = 0.0f32;
        let mut max_width = 0.0f32;

        for (i, mut res) in results.into_iter().enumerate() {
            max_width = max_width.max(res.total_width);
            for line in &mut res.lines {
                line.bounds.y += current_y;
                for frag in &mut line.text_fragments {
                    frag.bounds.y += current_y;
                    frag.baseline_y += current_y;
                }
                for frag in &mut line.atomic_fragments {
                    frag.bounds.y += current_y;
                }
            }
            merged_lines.extend(res.lines);
            current_y += res.total_height;

            if i + 1 < paragraphs.len() {
                merged_lines.push(LineBox {
                    bounds: Rect::from_xywh(0.0, current_y, 0.0, empty_line_h),
                    baseline: strut_metrics.ascent.to_f32(),
                    metrics: FontHeight::new(strut_metrics.ascent, strut_metrics.descent),
                    glyphs: Vec::new(),
                    text_fragments: Vec::new(),
                    atomic_fragments: Vec::new(),
                    is_hard_break: true,
                });
                current_y += empty_line_h;
            }
        }

        let total_lines = merged_lines.len();
        InlineLayoutResult {
            lines: merged_lines,
            total_width: max_width,
            total_height: current_y,
            line_count: total_lines,
        }
    }
}
