use super::super::*;

impl AppRuntime {
    /// Computes caret rectangle and optional scroll update / selection rects for the active input.
    fn compute_active_caret_and_selection(
        &self,
        active: &ActiveInput,
        layout: &LayoutNode,
        include_selection: bool,
    ) -> Option<(strata_layout::Rect, Vec<strata_layout::Rect>, f32, f32)> {
        let content_box = layout.geometry.content_box;
        if content_box.width <= 0.0 || content_box.height <= 0.0 {
            return None;
        }

        let font_size = layout.style.font_size;
        let line_height = layout.style.line_height;
        let is_mono = strata_layout::is_monospace_family(layout.style.font_family);
        let font_family = layout.style.font_family;
        let is_password = !active.is_multiline
            && self.input_is_password(
                active.input_index,
                active.input_id.as_deref(),
                active.entity_id,
            );
        let raw_text = active.state.text.get();
        let text = if is_password {
            Self::mask_password_text(&raw_text)
        } else {
            raw_text
        };
        let chars: Vec<char> = text.chars().collect();
        let total_chars = chars.len();
        let cursor_idx = active.state.cursor_index.get().min(total_chars);
        let caret_w = 2.0f32;

        if active.is_multiline {
            let (lines, line_step) = Self::layout_visual_lines(
                &text,
                content_box.width,
                font_size,
                line_height,
                is_mono,
                font_family,
            );
            let (line_idx, caret_rel_x) = Self::visual_cursor_location(
                &chars,
                &lines,
                cursor_idx,
                font_size,
                line_height,
                is_mono,
                font_family,
            );
            let line_y = lines.get(line_idx).map(|l| l.y).unwrap_or(0.0);
            let total_h = lines.len().max(1) as f32 * line_step;
            let max_scroll = (total_h - content_box.height).max(0.0);
            let scroll_y = active.state.scroll_y.get().clamp(0.0, max_scroll);
            let caret_h = line_step.min(content_box.height).max(12.0);
            let caret_x = (content_box.x + caret_rel_x).clamp(
                content_box.x,
                content_box.x + (content_box.width - caret_w).max(0.0),
            );
            let caret_y = content_box.y + line_y - scroll_y;
            let caret_rect = strata_layout::Rect::new(caret_x, caret_y, caret_w, caret_h);

            let mut sel_rects = Vec::new();
            if include_selection {
                if let Some((start, end)) = active.state.selection_range() {
                    let s = start.min(total_chars);
                    let e = end.min(total_chars);
                    if s < e {
                        let sel_h = line_step.min(content_box.height);
                        for line in &lines {
                            let line_span_end = line.next_start.max(line.end_char);
                            if e <= line.start_char && s != e {
                                continue;
                            }
                            if s >= line_span_end
                                && !(s == line.start_char && line.start_char == line.end_char)
                            {
                                continue;
                            }
                            let seg_start = s.max(line.start_char).min(line.end_char);
                            let seg_end = e.min(line.end_char).max(seg_start);
                            let start_x = Self::measure_char_slice_width(
                                &chars,
                                line.start_char,
                                seg_start,
                                font_size,
                                line_height,
                                is_mono,
                                font_family,
                            );
                            let mut sel_w = Self::measure_char_slice_width(
                                &chars,
                                seg_start,
                                seg_end,
                                font_size,
                                line_height,
                                is_mono,
                                font_family,
                            );
                            if e > line.end_char {
                                sel_w += font_size * 0.3;
                            }
                            if sel_w > 0.0 {
                                sel_rects.push(strata_layout::Rect::new(
                                    content_box.x + start_x,
                                    content_box.y + line.y - scroll_y,
                                    sel_w,
                                    sel_h,
                                ));
                            }
                        }
                    }
                }
            }

            return Some((caret_rect, sel_rects, 0.0, scroll_y));
        }

        let (align_offset, scroll_x, cursor_w) = Self::compute_input_text_metrics(
            &text,
            cursor_idx,
            active.state.scroll_x.get(),
            content_box.width,
            layout.style.text_align,
            font_size,
            line_height,
            is_mono,
            font_family,
        );

        let caret_h = (font_size * 1.2).min(content_box.height).max(14.0);
        let caret_y = content_box.y + ((content_box.height - caret_h) / 2.0).max(0.0);
        let max_caret_x = content_box.x + (content_box.width - caret_w).max(0.0);
        let caret_x =
            (content_box.x + align_offset + cursor_w - scroll_x).clamp(content_box.x, max_caret_x);
        let caret_rect = strata_layout::Rect::new(caret_x, caret_y, caret_w, caret_h);

        let mut sel_rects = Vec::new();
        if include_selection {
            if let Some((start, end)) = active.state.selection_range() {
                let start_clamped = start.min(total_chars);
                let end_clamped = end.min(total_chars);
                if start_clamped < end_clamped {
                    let start_w = Self::measure_char_slice_width(
                        &chars,
                        0,
                        start_clamped,
                        font_size,
                        line_height,
                        is_mono,
                        font_family,
                    );
                    let sel_w = Self::measure_char_slice_width(
                        &chars,
                        start_clamped,
                        end_clamped,
                        font_size,
                        line_height,
                        is_mono,
                        font_family,
                    );
                    let sel_h = (font_size * 1.25).min(content_box.height);
                    let sel_y = content_box.y + ((content_box.height - sel_h) / 2.0).max(0.0);
                    let sel_x = content_box.x + align_offset + start_w - scroll_x;
                    sel_rects.push(strata_layout::Rect::new(sel_x, sel_y, sel_w, sel_h));
                }
            }
        }

        Some((caret_rect, sel_rects, scroll_x, 0.0))
    }

    /// Renders the visible insertion caret cursor and selection highlight for the currently focused text input.
    pub fn render_active_input_caret(&mut self) {
        let Some(ref active) = self.active_focus else {
            return;
        };

        let Some(layout) = Self::find_layout_for_focus(
            &self.root_blueprint,
            &self.layout_root,
            active.input_index,
            active.input_id.as_deref(),
            active.entity_id,
        ) else {
            return;
        };

        let content_box = layout.geometry.content_box;
        let text_color = layout.style.color;
        let mut caret_color = layout.style.caret_color.unwrap_or(text_color);
        if caret_color.a == 0 {
            caret_color = strata_style::types::Color::new(236, 233, 225, 255);
        }

        let Some((caret_rect, sel_rects, scroll_x, _scroll_y)) =
            self.compute_active_caret_and_selection(active, layout, true)
        else {
            return;
        };

        if !active.is_multiline {
            active.state.scroll_x.set(scroll_x);
        }

        let has_sel = active.state.has_selection();
        let elapsed_ms = self.elapsed_since(self.caret_blink_epoch).as_millis();
        let is_blink_on = (elapsed_ms / 530).is_multiple_of(2);
        let draw_caret = !has_sel && is_blink_on;

        if sel_rects.is_empty() && !draw_caret {
            return;
        }

        self.display_list
            .push(strata_render::compositor::DrawCommand::PushClip {
                bounds: content_box,
                radius: strata_style::types::BorderRadius::all(0.0),
            });

        for sel_bounds in sel_rects {
            self.display_list
                .push(strata_render::compositor::DrawCommand::DrawRect {
                    bounds: sel_bounds,
                    color: strata_style::types::Color::rgba(59, 130, 246, 120),
                });
        }

        if draw_caret {
            self.display_list
                .push(strata_render::compositor::DrawCommand::DrawRect {
                    bounds: caret_rect,
                    color: caret_color,
                });
        }

        self.display_list
            .push(strata_render::compositor::DrawCommand::PopClip);
    }

    /// Computes the exact bounding box of the active text caret if an input is currently focused.
    pub fn active_caret_rect(&self) -> Option<strata_layout::Rect> {
        let active = self.active_focus.as_ref()?;
        let layout = Self::find_layout_for_focus(
            &self.root_blueprint,
            &self.layout_root,
            active.input_index,
            active.input_id.as_deref(),
            active.entity_id,
        )?;
        self.compute_active_caret_and_selection(active, layout, false)
            .map(|(caret_rect, _, _, _)| caret_rect)
    }

    /// Synchronizes the IME candidate window location with the active caret position.
    pub fn sync_ime_cursor_location<W: strata_platform::PlatformWindow>(&self, window: &mut W) {
        if let Some(rect) = self.active_caret_rect() {
            window.set_ime_cursor_location(
                rect.x.round() as i32,
                rect.y.round() as i32,
                rect.width.round() as i32,
                rect.height.round() as i32,
            );
            if let Some(ref active) = self.active_focus {
                if self.active_input_is_password(active) {
                    window.set_ime_surrounding_text("", 0);
                } else {
                    window.set_ime_surrounding_text(
                        &active.state.text.get(),
                        active.state.cursor_index.get() as i32,
                    );
                }
            }
        } else {
            window.reset_ime();
        }
    }

    /// Directly updates GTK IME context with current caret location if running on Linux GTK.
    pub fn update_gtk_ime_location(&self) {
        #[cfg(target_os = "linux")]
        {
            if let Some(rect) = self.active_caret_rect() {
                strata_platform::gtk_set_ime_cursor_location(
                    rect.x.round() as i32,
                    rect.y.round() as i32,
                    rect.width.round() as i32,
                    rect.height.round() as i32,
                );
                if let Some(ref active) = self.active_focus {
                    if self.active_input_is_password(active) {
                        strata_platform::gtk_set_ime_surrounding_text("", 0);
                    } else {
                        strata_platform::gtk_set_ime_surrounding_text(
                            &active.state.text.get(),
                            active.state.cursor_index.get() as i32,
                        );
                    }
                }
            } else {
                strata_platform::gtk_reset_ime();
            }
        }
    }
}
