use super::super::*;
use super::VisualTextLine;

impl AppRuntime {
    /// Computes `(align_offset, scroll_x, cursor_x_offset)` for a single-line input so the
    /// active caret remains visible within `content_w`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn compute_input_text_metrics(
        text: &str,
        cursor_idx: usize,
        prev_scroll_x: f32,
        content_w: f32,
        text_align: strata_style::types::TextAlign,
        font_size: f32,
        line_height: f32,
        is_mono: bool,
        font_family: strata_primitives::AtomId,
    ) -> (f32, f32, f32) {
        let total_chars = text.chars().count();
        let clamped_cursor = cursor_idx.min(total_chars);
        let (full_w, _) = strata_layout::text::measure_text_bounds_with_family(
            text,
            font_size,
            line_height,
            None,
            is_mono,
            font_family,
        );
        let prefix: String = text.chars().take(clamped_cursor).collect();
        let (cursor_w, _) = strata_layout::text::measure_text_bounds_with_family(
            &prefix,
            font_size,
            line_height,
            None,
            is_mono,
            font_family,
        );

        let caret_w = 2.0f32;
        let visible_w = (content_w - caret_w).max(0.0);
        if content_w <= 0.0 || full_w <= visible_w {
            let align_offset = match text_align {
                strata_style::types::TextAlign::Center => ((content_w - full_w) / 2.0).max(0.0),
                strata_style::types::TextAlign::Right => (content_w - full_w).max(0.0),
                _ => 0.0,
            };
            return (align_offset, 0.0, cursor_w);
        }

        let max_scroll_x = (full_w - visible_w).max(0.0);
        let mut next_scroll_x = prev_scroll_x;
        if cursor_w < next_scroll_x {
            next_scroll_x = cursor_w;
        } else if cursor_w > next_scroll_x + visible_w {
            next_scroll_x = cursor_w - visible_w;
        }
        (0.0, next_scroll_x.clamp(0.0, max_scroll_x), cursor_w)
    }

    /// Computes vertical distance between visual lines for multiline inputs/textareas,
    /// matching [`strata_render::compositor::effective_draw_text_line_height`] used by
    /// Pango Cairo, CPU rasterizer, and GPU text renderers.
    pub(crate) fn visual_line_step(
        font_size: f32,
        line_height: f32,
        _is_mono: bool,
        _font_family: strata_primitives::AtomId,
    ) -> f32 {
        strata_render::compositor::effective_draw_text_line_height(font_size, line_height).max(1.0)
    }

    #[inline]
    pub(super) fn measure_char_slice_width(
        chars: &[char],
        start: usize,
        end: usize,
        font_size: f32,
        line_height: f32,
        is_mono: bool,
        font_family: strata_primitives::AtomId,
    ) -> f32 {
        if start >= end {
            return 0.0;
        }
        let s: String = chars[start..end].iter().collect();
        strata_layout::text::measure_text_bounds_with_family(
            &s,
            font_size,
            line_height,
            None,
            is_mono,
            font_family,
        )
        .0
    }

    /// Breaks `text` into wrapped visual lines on hard newlines and `max_width` word/char boundaries.
    pub(crate) fn layout_visual_lines(
        text: &str,
        max_width: f32,
        font_size: f32,
        line_height: f32,
        is_mono: bool,
        font_family: strata_primitives::AtomId,
    ) -> (Vec<VisualTextLine>, f32) {
        let line_step = Self::visual_line_step(font_size, line_height, is_mono, font_family);
        let chars: Vec<char> = text.chars().collect();
        let total = chars.len();
        let mut lines = Vec::new();
        let mut seg_start = 0usize;

        loop {
            let mut seg_end = seg_start;
            while seg_end < total && chars[seg_end] != '\n' {
                seg_end += 1;
            }
            let has_newline = seg_end < total;

            if seg_start == seg_end {
                let y = lines.len() as f32 * line_step;
                lines.push(VisualTextLine {
                    start_char: seg_start,
                    end_char: seg_end,
                    next_start: seg_end + usize::from(has_newline),
                    y,
                    ends_hard: true,
                });
            } else {
                let mut cur = seg_start;
                while cur < seg_end {
                    let full_w = Self::measure_char_slice_width(
                        &chars,
                        cur,
                        seg_end,
                        font_size,
                        line_height,
                        is_mono,
                        font_family,
                    );
                    if max_width <= 0.0 || full_w <= max_width {
                        let y = lines.len() as f32 * line_step;
                        lines.push(VisualTextLine {
                            start_char: cur,
                            end_char: seg_end,
                            next_start: seg_end + usize::from(has_newline),
                            y,
                            ends_hard: true,
                        });
                        cur = seg_end;
                    } else {
                        let mut lo = cur + 1;
                        let mut hi = seg_end;
                        let mut best = cur + 1;
                        while lo <= hi {
                            let mid = lo + (hi - lo) / 2;
                            let w = Self::measure_char_slice_width(
                                &chars,
                                cur,
                                mid,
                                font_size,
                                line_height,
                                is_mono,
                                font_family,
                            );
                            if w <= max_width {
                                best = mid;
                                lo = mid + 1;
                            } else {
                                if mid == 0 {
                                    break;
                                }
                                hi = mid - 1;
                            }
                        }

                        let ws_pos = if best < seg_end {
                            (cur..best).rfind(|&i| matches!(chars[i], ' ' | '\t'))
                        } else {
                            None
                        };
                        let (content_end, next_cur) = if let Some(ws) = ws_pos {
                            if ws > cur {
                                (ws, ws + 1)
                            } else {
                                (cur, cur + 1)
                            }
                        } else {
                            (best, best)
                        };
                        let y = lines.len() as f32 * line_step;
                        lines.push(VisualTextLine {
                            start_char: cur,
                            end_char: content_end,
                            next_start: next_cur,
                            y,
                            ends_hard: false,
                        });
                        cur = next_cur;
                    }
                }
            }

            if !has_newline {
                break;
            }
            seg_start = seg_end + 1;
        }

        (lines, line_step)
    }

    pub(crate) fn visual_line_index_for_cursor(
        lines: &[VisualTextLine],
        cursor_idx: usize,
    ) -> usize {
        lines
            .iter()
            .position(|l| {
                if l.ends_hard {
                    cursor_idx >= l.start_char && cursor_idx <= l.end_char
                } else {
                    cursor_idx >= l.start_char && cursor_idx < l.next_start
                }
            })
            .unwrap_or_else(|| lines.len().saturating_sub(1))
    }

    pub(crate) fn visual_cursor_location(
        chars: &[char],
        lines: &[VisualTextLine],
        cursor_idx: usize,
        font_size: f32,
        line_height: f32,
        is_mono: bool,
        font_family: strata_primitives::AtomId,
    ) -> (usize, f32) {
        let line_idx = Self::visual_line_index_for_cursor(lines, cursor_idx);
        let line = &lines[line_idx];
        let clamped = cursor_idx.clamp(line.start_char, line.end_char);
        let x = Self::measure_char_slice_width(
            chars,
            line.start_char,
            clamped,
            font_size,
            line_height,
            is_mono,
            font_family,
        );
        (line_idx, x)
    }

    #[inline]
    pub(crate) fn compute_multiline_scroll_y(
        cursor_line_y: f32,
        line_step: f32,
        total_h: f32,
        viewport_h: f32,
        prev_scroll_y: f32,
    ) -> f32 {
        if viewport_h <= 0.0 || total_h <= viewport_h {
            return 0.0;
        }
        let max_scroll = (total_h - viewport_h).max(0.0);
        let mut next = prev_scroll_y.clamp(0.0, max_scroll);
        if cursor_line_y < next {
            next = cursor_line_y;
        } else if cursor_line_y + line_step > next + viewport_h {
            next = cursor_line_y + line_step - viewport_h;
        }
        next.clamp(0.0, max_scroll)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn cursor_index_at_input_point(
        text: &str,
        is_multiline: bool,
        px: f32,
        py: f32,
        content_x: f32,
        content_y: f32,
        content_w: f32,
        scroll_x: f32,
        scroll_y: f32,
        font_size: f32,
        line_height: f32,
        is_mono: bool,
        font_family: strata_primitives::AtomId,
    ) -> usize {
        if !is_multiline {
            let rel_x = if px < content_x {
                (scroll_x + (px - content_x)).max(0.0)
            } else if content_w > 0.0 && px > content_x + content_w {
                100000.0
            } else {
                (px - content_x + scroll_x).max(0.0)
            };
            return Self::calculate_exact_char_index_at_offset(
                text,
                rel_x,
                font_size,
                line_height,
                is_mono,
                font_family,
            );
        }

        let (lines, line_step) = Self::layout_visual_lines(
            text,
            content_w,
            font_size,
            line_height,
            is_mono,
            font_family,
        );
        if lines.is_empty() {
            return 0;
        }
        let rel_y = (py - content_y + scroll_y).max(0.0);
        let target_row = ((rel_y / line_step).floor() as isize)
            .clamp(0, lines.len().saturating_sub(1) as isize) as usize;
        let line = &lines[target_row];
        let rel_x = if px < content_x {
            0.0
        } else if content_w > 0.0 && px > content_x + content_w {
            100000.0
        } else {
            (px - content_x).max(0.0)
        };
        let chars: Vec<char> = text.chars().collect();
        let line_slice: String = chars[line.start_char..line.end_char].iter().collect();
        let col = Self::calculate_exact_char_index_at_offset(
            &line_slice,
            rel_x,
            font_size,
            line_height,
            is_mono,
            font_family,
        );
        line.start_char + col
    }

    pub(crate) fn move_active_input_vertical(
        &mut self,
        delta_lines: isize,
        page_jump: bool,
        shift: bool,
    ) {
        let Some(ref active) = self.active_focus else {
            return;
        };
        let layout_opt = Self::find_layout_for_focus(
            &self.root_blueprint,
            &self.layout_root,
            active.input_index,
            active.input_id.as_deref(),
            active.entity_id,
        );
        let text = active.state.text.get();
        if let Some(layout) = layout_opt {
            let content_box = layout.geometry.content_box;
            let font_size = layout.style.font_size;
            let line_height = layout.style.line_height;
            let is_mono = strata_layout::is_monospace_family(layout.style.font_family);
            let font_family = layout.style.font_family;
            let (lines, line_step) = Self::layout_visual_lines(
                &text,
                content_box.width,
                font_size,
                line_height,
                is_mono,
                font_family,
            );
            if !lines.is_empty() {
                let chars: Vec<char> = text.chars().collect();
                let cur_idx = active.state.cursor_index.get().min(chars.len());
                let (cur_line, caret_x) = Self::visual_cursor_location(
                    &chars,
                    &lines,
                    cur_idx,
                    font_size,
                    line_height,
                    is_mono,
                    font_family,
                );
                let step = if page_jump {
                    let visible_lines = (content_box.height / line_step).floor().max(1.0) as isize;
                    delta_lines.signum() * visible_lines
                } else {
                    delta_lines
                };
                let target_line = (cur_line as isize + step)
                    .clamp(0, lines.len().saturating_sub(1) as isize)
                    as usize;
                let target = &lines[target_line];
                let line_slice: String = chars[target.start_char..target.end_char].iter().collect();
                let new_col = Self::calculate_exact_char_index_at_offset(
                    &line_slice,
                    caret_x,
                    font_size,
                    line_height,
                    is_mono,
                    font_family,
                );
                let new_idx = target.start_char + new_col;
                if shift {
                    if active.state.selection_anchor.get().is_none() {
                        active.state.selection_anchor.set(Some(cur_idx));
                    }
                } else {
                    active.state.selection_anchor.set(None);
                }
                active.state.cursor_index.set(new_idx);
                return;
            }
        }
        if delta_lines < 0 {
            active.state.move_up(shift);
        } else {
            active.state.move_down(shift);
        }
    }

    pub(crate) fn move_active_input_line_edge(&mut self, to_end: bool, shift: bool) {
        let Some(ref active) = self.active_focus else {
            return;
        };
        let layout_opt = Self::find_layout_for_focus(
            &self.root_blueprint,
            &self.layout_root,
            active.input_index,
            active.input_id.as_deref(),
            active.entity_id,
        );
        if let Some(layout) = layout_opt {
            let text = active.state.text.get();
            let content_w = layout.geometry.content_box.width;
            let font_size = layout.style.font_size;
            let line_height = layout.style.line_height;
            let is_mono = strata_layout::is_monospace_family(layout.style.font_family);
            let font_family = layout.style.font_family;
            let (lines, _) = Self::layout_visual_lines(
                &text,
                content_w,
                font_size,
                line_height,
                is_mono,
                font_family,
            );
            if !lines.is_empty() {
                let total = text.chars().count();
                let cur_idx = active.state.cursor_index.get().min(total);
                let line_idx = Self::visual_line_index_for_cursor(&lines, cur_idx);
                let new_idx = if to_end {
                    lines[line_idx].end_char
                } else {
                    lines[line_idx].start_char
                };
                if shift {
                    if active.state.selection_anchor.get().is_none() {
                        active.state.selection_anchor.set(Some(cur_idx));
                    }
                } else {
                    active.state.selection_anchor.set(None);
                }
                active.state.cursor_index.set(new_idx);
                return;
            }
        }
        if to_end {
            active.state.move_line_end(shift);
        } else {
            active.state.move_line_home(shift);
        }
    }

    /// Calculates the exact character index from an x offset within a single line using active font metrics and character advances.
    pub fn calculate_exact_char_index_at_offset(
        text: &str,
        rel_x: f32,
        font_size: f32,
        line_height: f32,
        is_mono: bool,
        font_family: strata_primitives::AtomId,
    ) -> usize {
        if rel_x <= 0.0 || text.is_empty() {
            return 0;
        }
        let chars: Vec<char> = text.chars().collect();
        let total = chars.len();

        let (full_w, _) = strata_layout::text::measure_text_bounds_with_family(
            text,
            font_size,
            line_height,
            None,
            is_mono,
            font_family,
        );
        if rel_x >= full_w {
            return total;
        }

        let mut prev_w = 0.0f32;
        for i in 1..=total {
            let prefix: String = chars[..i].iter().collect();
            let (w, _) = strata_layout::text::measure_text_bounds_with_family(
                &prefix,
                font_size,
                line_height,
                None,
                is_mono,
                font_family,
            );
            let mid = (prev_w + w) / 2.0;
            if rel_x < mid {
                return i - 1;
            } else if rel_x <= w {
                return i;
            }
            prev_w = w;
        }
        total
    }
}
