//! Native hover tooltip resolution, dwell timers, and overlay display-list rendering.

use super::super::*;

impl AppRuntime {
    /// Resolves the nearest native tooltip text along `path` (deepest hovered element up to root).
    /// Prefers non-empty `title` attributes, falling back to non-empty `alt` attributes on
    /// `<button>` and `<img>` elements when no `title` is present along the hovered chain.
    pub(crate) fn resolve_hover_tooltip(
        blueprint: &NodeBlueprint,
        path: &[usize],
    ) -> Option<(Vec<usize>, String)> {
        let mut chain: Vec<(Vec<usize>, &NodeBlueprint)> = Vec::with_capacity(path.len() + 1);
        let mut current = blueprint;
        let mut prefix = Vec::with_capacity(path.len());
        chain.push((prefix.clone(), current));
        for &idx in path {
            let mut flat = Vec::new();
            match current {
                NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                    for child in children {
                        Self::flatten_blueprints(child, &mut flat);
                    }
                }
                _ => break,
            }
            if idx >= flat.len() {
                break;
            }
            current = flat[idx];
            prefix.push(idx);
            chain.push((prefix.clone(), current));
        }

        // Pass 1: explicit non-empty `title` attribute (deepest wins).
        for (node_path, node) in chain.iter().rev() {
            if let NodeBlueprint::Element { attributes, .. } = node {
                for attr in attributes {
                    if let strata_dom::Attribute::Property { key, value } = attr {
                        if key.eq_ignore_ascii_case("title") {
                            let trimmed = value.trim();
                            if !trimmed.is_empty() {
                                return Some((node_path.clone(), trimmed.to_string()));
                            }
                        }
                    }
                }
            }
        }

        // Pass 2: fallback to non-empty `alt` attribute on `<button>` or `<img>`.
        for (node_path, node) in chain.iter().rev() {
            if let NodeBlueprint::Element {
                tag, attributes, ..
            } = node
            {
                let supports_alt_tooltip = match tag {
                    strata_dom::Tag::Img | strata_dom::Tag::Button => true,
                    strata_dom::Tag::Custom(name) => {
                        name.eq_ignore_ascii_case("img") || name.eq_ignore_ascii_case("button")
                    }
                    _ => false,
                };
                if !supports_alt_tooltip {
                    continue;
                }
                for attr in attributes {
                    if let strata_dom::Attribute::Property { key, value } = attr {
                        if key.eq_ignore_ascii_case("alt") {
                            let trimmed = value.trim();
                            if !trimmed.is_empty() {
                                return Some((node_path.clone(), trimmed.to_string()));
                            }
                        }
                    }
                }
            }
        }

        None
    }

    /// Synchronizes hover tooltip state with `self.current_hover_path`.
    /// Returns `true` when an active visible tooltip was hidden or changed and requires repainting.
    pub(crate) fn sync_hover_tooltip(&mut self, px: f32, py: f32) -> bool {
        let resolved = self
            .current_hover_path
            .as_deref()
            .and_then(|p| Self::resolve_hover_tooltip(&self.root_blueprint, p));

        match resolved {
            Some((owner_path, text)) => {
                if self.hover_tooltip_path.as_ref() == Some(&owner_path)
                    && self.hover_tooltip_text.as_deref() == Some(text.as_str())
                {
                    if self.hover_tooltip_since.is_some() && !self.hover_tooltip_visible {
                        self.hover_tooltip_anchor = (px, py);
                    }
                    false
                } else {
                    let was_visible = self.hover_tooltip_visible;
                    self.hover_tooltip_path = Some(owner_path);
                    self.hover_tooltip_text = Some(text);
                    self.hover_tooltip_anchor = (px, py);
                    self.hover_tooltip_since = if self.is_mouse_down {
                        None
                    } else {
                        Some(self.now())
                    };
                    self.hover_tooltip_visible = false;
                    was_visible
                }
            }
            None => self.dismiss_hover_tooltip(),
        }
    }

    /// Re-validates the active hover tooltip after `root_blueprint` is replaced by `update_view`.
    pub(crate) fn refresh_hover_tooltip_after_view_update(&mut self) {
        let Some(ref path) = self.current_hover_path else {
            self.dismiss_hover_tooltip();
            return;
        };
        match Self::resolve_hover_tooltip(&self.root_blueprint, path) {
            Some((owner_path, text)) => {
                if self.hover_tooltip_path.as_ref() == Some(&owner_path) {
                    self.hover_tooltip_text = Some(text);
                } else {
                    self.hover_tooltip_path = Some(owner_path);
                    self.hover_tooltip_text = Some(text);
                    self.hover_tooltip_anchor = self.last_mouse_pos;
                    self.hover_tooltip_since = if self.is_mouse_down {
                        None
                    } else {
                        Some(self.now())
                    };
                    self.hover_tooltip_visible = false;
                }
            }
            None => {
                self.dismiss_hover_tooltip();
            }
        }
    }

    /// Clears all pending/visible native hover tooltip state.
    /// Returns `true` if a visible tooltip was dismissed.
    pub fn dismiss_hover_tooltip(&mut self) -> bool {
        let was_visible = self.hover_tooltip_visible;
        self.hover_tooltip_text = None;
        self.hover_tooltip_path = None;
        self.hover_tooltip_since = None;
        self.hover_tooltip_visible = false;
        was_visible
    }

    /// Dismisses any visible or pending native hover tooltip and recompiles the display list if
    /// the tooltip was visible on screen.
    pub fn dismiss_hover_tooltip_and_repaint(&mut self) -> bool {
        let was_visible = self.hover_tooltip_visible;
        self.hover_tooltip_since = None;
        self.hover_tooltip_visible = false;
        if was_visible {
            if !self.refresh_display_list_overlay_tail_and_bump() {
                self.paint_dirty = true;
                self.compile_display_list();
            }
        }
        was_visible
    }

    /// Returns the remaining duration until a pending native hover tooltip should appear.
    pub fn next_hover_tooltip_due_in(&self) -> Option<std::time::Duration> {
        if self.hover_tooltip_visible || self.is_mouse_down {
            return None;
        }
        let (_, Some(since)) = (&self.hover_tooltip_text, self.hover_tooltip_since) else {
            return None;
        };
        Some(
            self.hover_tooltip_delay
                .saturating_sub(self.elapsed_since(since)),
        )
    }

    /// Advances the native hover tooltip dwell timer at the current runtime clock.
    /// Returns `true` when the tooltip transitions to visible and updates the display list.
    #[inline]
    pub fn poll_hover_tooltip(&mut self) -> bool {
        let now = self.now();
        self.poll_hover_tooltip_at(now)
    }

    /// Advances the native hover tooltip dwell timer at an explicit monotonic `Instant`.
    /// Returns `true` when the tooltip transitions to visible and updates the display list.
    pub fn poll_hover_tooltip_at(&mut self, now: std::time::Instant) -> bool {
        if self.hover_tooltip_visible || self.is_mouse_down {
            return false;
        }
        let (Some(_), Some(since)) = (&self.hover_tooltip_text, self.hover_tooltip_since) else {
            return false;
        };
        if now.saturating_duration_since(since) < self.hover_tooltip_delay {
            return false;
        }
        self.hover_tooltip_visible = true;
        if !self.refresh_display_list_overlay_tail_and_bump() {
            self.paint_dirty = true;
            self.compile_display_list();
        }
        true
    }

    /// Appends native hover tooltip draw commands on top of the compiled display list when active.
    pub fn render_hover_tooltip(&mut self) {
        self.last_hover_tooltip_bounds = None;
        if !self.hover_tooltip_visible {
            return;
        }
        let Some(ref text) = self.hover_tooltip_text else {
            return;
        };
        if text.is_empty() || self.viewport_width <= 0.0 || self.viewport_height <= 0.0 {
            return;
        }

        let style = self.hover_tooltip_style;
        let font_size = style.font_size.max(6.0);
        let line_height = style.line_height.max(1.0);
        let font_family = strata_primitives::AtomId::FONT_SANS;
        let font_weight = strata_style::types::FontWeight::Normal;
        let pad_x = style.padding_x.max(0.0);
        let pad_y = style.padding_y.max(0.0);
        let margin = 6.0_f32;
        let max_allowed_w = style.max_width.max(24.0);
        let max_text_w = (self.viewport_width - pad_x * 2.0 - margin * 2.0)
            .clamp(24.0_f32.min(max_allowed_w), max_allowed_w);

        // Use generous width slack and check natural unwrapped width against both the styled
        // family measurer and the CPU proportional glyph advance so short single-line tooltips
        // never spuriously wrap their trailing token onto a second line.
        const WIDTH_SLACK: f32 = 6.0;
        let single_line_h =
            strata_render::compositor::effective_draw_text_line_height(font_size, line_height);
        let scale = (font_size / 16.0).max(0.65);
        let (unwrapped_tw, unwrapped_th) = strata_layout::measure_text_bounds_styled_with_family(
            text,
            font_size,
            line_height,
            None,
            false,
            font_family,
            font_weight,
            strata_style::types::FontStyle::Normal,
        );
        let cpu_single_w: f32 = text
            .chars()
            .map(|ch| strata_render::font::proportional_glyph_advance(ch, scale))
            .sum();
        let natural_w = unwrapped_tw.max(cpu_single_w);
        let is_single_line = !text.contains('\n') && natural_w + WIDTH_SLACK <= max_text_w;

        let (box_w, draw_bounds_w, text_h) = if is_single_line {
            let text_w = (natural_w.max(12.0) + WIDTH_SLACK).min(max_text_w);
            let bw = (text_w + pad_x * 2.0)
                .ceil()
                .min((self.viewport_width - margin * 2.0).max(24.0));
            // Left-aligned DrawText uses bounds_width purely as a wrap threshold, so passing
            // `max_text_w` prevents measurer-vs-renderer advance differences from wrapping.
            (bw, max_text_w, unwrapped_th.max(single_line_h))
        } else {
            let (tw, th) = strata_layout::measure_text_bounds_styled_with_family(
                text,
                font_size,
                line_height,
                Some(max_text_w),
                false,
                font_family,
                font_weight,
                strata_style::types::FontStyle::Normal,
            );
            let text_w = (tw + WIDTH_SLACK).max(12.0).min(max_text_w);
            let bw = (text_w + pad_x * 2.0)
                .ceil()
                .min((self.viewport_width - margin * 2.0).max(24.0));
            let inner_w = (bw - pad_x * 2.0).max(1.0);
            let wrapped_h = strata_layout::measure_text_bounds_styled_with_family(
                text,
                font_size,
                line_height,
                Some(inner_w),
                false,
                font_family,
                font_weight,
                strata_style::types::FontStyle::Normal,
            )
            .1;
            let (cpu_lines, _) = strata_render::compositor::layout_draw_text_lines(
                text,
                Some(inner_w),
                None,
                font_size,
                line_height,
                strata_style::TextAlign::Left,
                |ch| strata_render::font::proportional_glyph_advance(ch, scale),
            );
            let final_h = th
                .max(wrapped_h)
                .max(cpu_lines.len() as f32 * single_line_h)
                .max(single_line_h);
            (bw, inner_w, final_h)
        };
        let box_h = (text_h + pad_y * 2.0)
            .ceil()
            .min((self.viewport_height - margin * 2.0).max(22.0));

        let (ax, ay) = self.hover_tooltip_anchor;
        let mut x = ax + style.cursor_offset_x;
        let mut y = ay + style.cursor_offset_y;
        if x + box_w > self.viewport_width - margin {
            x = (self.viewport_width - margin - box_w).max(margin);
        }
        if y + box_h > self.viewport_height - margin {
            y = (ay - box_h - 10.0).max(margin);
        }
        x = x.max(margin);
        y = y.max(margin);

        let bounds = strata_layout::Rect::new(x, y, box_w, box_h);
        self.last_hover_tooltip_bounds = Some(bounds);
        let radius = strata_style::types::BorderRadius::all(style.corner_radius.max(0.0));

        if style.shadow_color.a > 0 {
            self.display_list
                .push(strata_render::compositor::DrawCommand::DrawShadow {
                    bounds,
                    shadow: strata_style::types::BoxShadow {
                        offset_x: 0.0,
                        offset_y: 4.0,
                        blur_radius: 12.0,
                        spread_radius: 0.0,
                        color: style.shadow_color,
                        inset: false,
                    },
                    border_radius: radius,
                });
        }
        let border_w = style.border_width.max(0.0);
        self.display_list
            .push(strata_render::compositor::DrawCommand::DrawRoundedRect {
                bounds,
                color: style.background_color,
                border_radius: radius,
                border_width: strata_primitives::geom::EdgeInsets::all(border_w),
                border_color: if border_w > 0.0 {
                    Some(style.border_color)
                } else {
                    None
                },
            });
        self.display_list
            .push(strata_render::compositor::DrawCommand::DrawText {
                origin: (x + pad_x, y + pad_y),
                bounds_width: Some(draw_bounds_w),
                bounds_height: Some((box_h - pad_y * 2.0).max(1.0)),
                text_align: strata_style::TextAlign::Left,
                text: text.clone(),
                font_size,
                line_height,
                font_weight,
                color: style.text_color,
                is_monospace: false,
                font_family,
            });
    }
}
