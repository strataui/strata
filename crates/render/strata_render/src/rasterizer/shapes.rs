use super::{sd_rounded_rect, sdf_coverage, FrameBuffer};
use strata_layout::Rect;
use strata_style::types::{BoxShadow, Color, ColorStop};

impl FrameBuffer {
    /// Renders an axis-aligned solid rectangle.
    pub fn draw_rect(&mut self, bounds: Rect, color: Color, clip: Option<Rect>) {
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);

        for y in min_y..max_y {
            for x in min_x..max_x {
                self.set_pixel(x, y, color);
            }
        }
    }

    /// Renders an anti-aliased rounded rectangle via Signed Distance Fields.
    pub fn draw_rounded_rect(
        &mut self,
        bounds: Rect,
        color: Color,
        radius: f32,
        border_width: f32,
        border_color: Option<Color>,
        clip: Option<Rect>,
    ) {
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);
        let center_x = bounds.x + bounds.width * 0.5;
        let center_y = bounds.y + bounds.height * 0.5;
        let half_w = bounds.width * 0.5;
        let half_h = bounds.height * 0.5;

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - center_y;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - center_x;

                let d = sd_rounded_rect(px, py, half_w, half_h, radius);
                let alpha = sdf_coverage(d);

                if alpha > 0.0 {
                    if let Some(b_color) = border_color.filter(|_| border_width > 0.0) {
                        let inner_d = d + border_width;
                        let inner_alpha = sdf_coverage(inner_d);

                        // Blend border with inner fill
                        let effective_color = Color::rgba(
                            (b_color.r() * 255.0) as u8,
                            (b_color.g() * 255.0) as u8,
                            (b_color.b() * 255.0) as u8,
                            (b_color.a() * alpha * (1.0 - inner_alpha) * 255.0) as u8,
                        );
                        self.set_pixel(x, y, effective_color);

                        let fill_color = Color::rgba(
                            (color.r() * 255.0) as u8,
                            (color.g() * 255.0) as u8,
                            (color.b() * 255.0) as u8,
                            (color.a() * inner_alpha * 255.0) as u8,
                        );
                        self.set_pixel(x, y, fill_color);
                    } else {
                        let blended = Color::rgba(
                            (color.r() * 255.0) as u8,
                            (color.g() * 255.0) as u8,
                            (color.b() * 255.0) as u8,
                            (color.a() * alpha * 255.0) as u8,
                        );
                        self.set_pixel(x, y, blended);
                    }
                }
            }
        }
    }

    /// Renders a CSS box-shadow using smoothed SDF drop shadow approximation.
    pub fn draw_shadow(&mut self, bounds: Rect, shadow: &BoxShadow, clip: Option<Rect>) {
        if shadow.color.a() <= 0.001 {
            return;
        }

        let shadow_bounds = Rect::new(
            bounds.x + shadow.offset_x - shadow.spread_radius - shadow.blur_radius,
            bounds.y + shadow.offset_y - shadow.spread_radius - shadow.blur_radius,
            bounds.width + (shadow.spread_radius + shadow.blur_radius) * 2.0,
            bounds.height + (shadow.spread_radius + shadow.blur_radius) * 2.0,
        );

        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(shadow_bounds, clip);
        if min_x >= max_x || min_y >= max_y {
            return;
        }
        let center_x = bounds.x + shadow.offset_x + bounds.width * 0.5;
        let center_y = bounds.y + shadow.offset_y + bounds.height * 0.5;
        let half_w = bounds.width * 0.5 + shadow.spread_radius;
        let half_h = bounds.height * 0.5 + shadow.spread_radius;

        let blur = shadow.blur_radius.max(1.0);
        let inv_neg_blur = -1.0 / blur;
        let sr = (shadow.color.r() * 255.0) as u8;
        let sg = (shadow.color.g() * 255.0) as u8;
        let sb = (shadow.color.b() * 255.0) as u8;
        let sa = shadow.color.a();

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - center_y;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - center_x;

                let d = sd_rounded_rect(px, py, half_w, half_h, 0.0);
                // Gaussian blur roll-off approximation:
                let alpha = (d * inv_neg_blur).exp().clamp(0.0, 1.0) * sa;

                if alpha > 0.005 {
                    let c = Color::rgba(sr, sg, sb, (alpha * 255.0) as u8);
                    self.set_pixel(x, y, c);
                }
            }
        }
    }

    /// Renders text using the embedded 8x16 bitmap font with proportional horizontal metrics.
    pub fn draw_text(
        &mut self,
        origin: (f32, f32),
        text: &str,
        font_size: f32,
        color: Color,
        clip: Option<Rect>,
    ) {
        self.draw_text_with_spacing(origin, text, font_size, color, clip, false);
    }

    /// Renders text using either proportional metrics (`monospace == false`) or fixed 8px cell spacing.
    pub fn draw_text_with_spacing(
        &mut self,
        origin: (f32, f32),
        text: &str,
        font_size: f32,
        color: Color,
        clip: Option<Rect>,
        monospace: bool,
    ) {
        if color.a() <= 0.001 {
            return;
        }

        let scale = (font_size / 16.0).max(0.65);
        let char_w = 8.0 * scale;
        let char_h = 16.0 * scale;

        let mut cursor_x = origin.0;
        let mut cursor_y = origin.1;

        for ch in text.chars() {
            if ch == '\n' {
                cursor_y += char_h * 1.25;
                cursor_x = origin.0;
                continue;
            }

            let glyph = crate::font::get_glyph_or_fallback(ch);
            let (advance, draw_x) = if monospace {
                (char_w, cursor_x)
            } else {
                let adv = crate::font::proportional_glyph_advance(ch, scale);
                let lsb = crate::font::glyph_ink_x_range_for_char(ch)
                    .map(|(min_c, _)| min_c as f32)
                    .unwrap_or(0.0);
                (adv, cursor_x - lsb * scale + 0.5 * scale)
            };
            if (scale - 1.0).abs() < 1e-4
                && draw_x.fract().abs() < 1e-4
                && cursor_y.fract().abs() < 1e-4
            {
                let base_x = draw_x.round() as isize;
                let base_y = cursor_y.round() as usize;
                for (row_idx, &row) in glyph.iter().enumerate() {
                    if row == 0 {
                        continue;
                    }
                    let y = base_y + row_idx;
                    if y >= self.height {
                        continue;
                    }
                    for col_idx in 0..8 {
                        if (row & (1 << (7 - col_idx))) != 0 {
                            let xi = base_x + col_idx as isize;
                            if xi < 0 || xi >= self.width as isize {
                                continue;
                            }
                            let x = xi as usize;
                            if let Some(c) = clip {
                                if !c.contains_point(x as f32 + 0.5, y as f32 + 0.5) {
                                    continue;
                                }
                            }
                            self.blend_glyph_coverage(x, y, color, 1.0);
                        }
                    }
                }
            } else {
                let min_x = (draw_x.floor() as isize).max(0).min(self.width as isize) as usize;
                let max_x = ((draw_x + char_w).ceil() as isize)
                    .max(0)
                    .min(self.width as isize) as usize;
                let min_y = (cursor_y.floor() as isize).max(0).min(self.height as isize) as usize;
                let max_y = ((cursor_y + char_h).ceil() as isize)
                    .max(0)
                    .min(self.height as isize) as usize;

                for y in min_y..max_y {
                    let py = y as f32 + 0.5;
                    let gy = (py - cursor_y) / scale;
                    if gy < 0.0 || gy >= 16.0 {
                        continue;
                    }
                    let row_f = gy.clamp(0.0, 15.99);
                    let r0 = row_f.floor() as usize;
                    let r1 = (r0 + 1).min(15);
                    let fr = row_f - r0 as f32;

                    for x in min_x..max_x {
                        let px = x as f32 + 0.5;
                        let gx = (px - draw_x) / scale;
                        if gx < 0.0 || gx >= 8.0 {
                            continue;
                        }
                        if let Some(c) = clip {
                            if !c.contains_point(px, py) {
                                continue;
                            }
                        }

                        let col_f = gx.clamp(0.0, 7.99);
                        let c0 = col_f.floor() as usize;
                        let c1 = (c0 + 1).min(7);
                        let fc = col_f - c0 as f32;

                        let b00 = if (glyph[r0] & (1 << (7 - c0))) != 0 {
                            1.0f32
                        } else {
                            0.0f32
                        };
                        let b10 = if (glyph[r0] & (1 << (7 - c1))) != 0 {
                            1.0f32
                        } else {
                            0.0f32
                        };
                        let b01 = if (glyph[r1] & (1 << (7 - c0))) != 0 {
                            1.0f32
                        } else {
                            0.0f32
                        };
                        let b11 = if (glyph[r1] & (1 << (7 - c1))) != 0 {
                            1.0f32
                        } else {
                            0.0f32
                        };

                        let top = b00 * (1.0 - fc) + b10 * fc;
                        let bot = b01 * (1.0 - fc) + b11 * fc;
                        let cov = top * (1.0 - fr) + bot * fr;

                        if cov > 0.01 {
                            self.blend_glyph_coverage(x, y, color, cov);
                        }
                    }
                }
            }
            cursor_x += advance;
        }
    }

    /// Renders an anti-aliased circle.
    pub fn draw_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Color, clip: Option<Rect>) {
        if radius <= 0.0 || color.a() <= 0.001 {
            return;
        }
        let bounds = Rect::new(cx - radius, cy - radius, radius * 2.0, radius * 2.0);
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - cy;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - cx;
                let d = (px * px + py * py).sqrt() - radius;
                let cov = sdf_coverage(d);
                if cov > 0.001 {
                    let mut blended = color;
                    let out_a = blended.a() * cov;
                    blended = Color::from_f32(blended.r(), blended.g(), blended.b(), out_a);
                    self.set_pixel(x, y, blended);
                }
            }
        }
    }

    /// Renders a multi-stop linear gradient with analytical corner clipping.
    pub fn draw_linear_gradient(
        &mut self,
        bounds: Rect,
        angle_deg: f32,
        stops: &[ColorStop],
        radius: f32,
        clip: Option<Rect>,
    ) {
        if stops.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);
        if min_x >= max_x || min_y >= max_y {
            return;
        }
        let norm_stops = normalize_color_stops(stops);
        let center_x = bounds.x + bounds.width * 0.5;
        let center_y = bounds.y + bounds.height * 0.5;
        let half_w = bounds.width * 0.5;
        let half_h = bounds.height * 0.5;

        let rad = angle_deg.to_radians();
        let dx = rad.sin();
        let dy = -rad.cos();
        let length = (bounds.width * dx.abs() + bounds.height * dy.abs()).max(1e-4);

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - center_y;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - center_x;

                let d = sd_rounded_rect(px, py, half_w, half_h, radius);
                let cov = sdf_coverage(d);
                if cov <= 0.001 {
                    continue;
                }

                let proj = px * dx + py * dy;
                let t = (proj + length * 0.5) / length;
                let col = sample_gradient(&norm_stops, t);

                if cov >= 0.999 {
                    self.set_pixel(x, y, col);
                } else {
                    let mut blended = col;
                    let out_a = blended.a() * cov;
                    blended = Color::from_f32(blended.r(), blended.g(), blended.b(), out_a);
                    self.set_pixel(x, y, blended);
                }
            }
        }
    }

    /// Renders a multi-stop radial gradient with analytical corner clipping.
    pub fn draw_radial_gradient(
        &mut self,
        bounds: Rect,
        center: (f32, f32),
        stops: &[ColorStop],
        radius: f32,
        clip: Option<Rect>,
    ) {
        if stops.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);
        if min_x >= max_x || min_y >= max_y {
            return;
        }
        let norm_stops = normalize_color_stops(stops);
        let center_x = bounds.x + bounds.width * 0.5;
        let center_y = bounds.y + bounds.height * 0.5;
        let half_w = bounds.width * 0.5;
        let half_h = bounds.height * 0.5;

        let focal_x = if center.0 <= 1.0 {
            bounds.x + bounds.width * center.0
        } else {
            center.0
        };
        let focal_y = if center.1 <= 1.0 {
            bounds.y + bounds.height * center.1
        } else {
            center.1
        };
        let rx = half_w.max(1e-4);
        let ry = half_h.max(1e-4);

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - center_y;
            let actual_y = y as f32 + 0.5;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - center_x;
                let actual_x = x as f32 + 0.5;

                let d = sd_rounded_rect(px, py, half_w, half_h, radius);
                let cov = sdf_coverage(d);
                if cov <= 0.001 {
                    continue;
                }

                let ndx = (actual_x - focal_x) / rx;
                let ndy = (actual_y - focal_y) / ry;
                let t = (ndx * ndx + ndy * ndy).sqrt();
                let col = sample_gradient(&norm_stops, t);

                if cov >= 0.999 {
                    self.set_pixel(x, y, col);
                } else {
                    let mut blended = col;
                    let out_a = blended.a() * cov;
                    blended = Color::from_f32(blended.r(), blended.g(), blended.b(), out_a);
                    self.set_pixel(x, y, blended);
                }
            }
        }
    }
}

fn normalize_color_stops(stops: &[ColorStop]) -> Vec<(f32, Color)> {
    if stops.is_empty() {
        return Vec::new();
    }
    if stops.len() == 1 {
        return vec![(0.0, stops[0].color), (1.0, stops[0].color)];
    }

    let mut result: Vec<(f32, Color)> = stops
        .iter()
        .map(|s| (s.position.unwrap_or(-1.0), s.color))
        .collect();

    // 1. First stop default is 0.0
    if result[0].0 < 0.0 {
        result[0].0 = 0.0;
    }
    // 2. Last stop default is 1.0
    let last_idx = result.len() - 1;
    if result[last_idx].0 < 0.0 {
        result[last_idx].0 = 1.0;
    }

    // 3. Interpolate missing intermediate positions
    let mut i = 0;
    while i < result.len() {
        if result[i].0 < 0.0 {
            let start_idx = i - 1;
            let start_pos = result[start_idx].0;
            let mut end_idx = i;
            while end_idx < result.len() && result[end_idx].0 < 0.0 {
                end_idx += 1;
            }
            let end_pos = if end_idx < result.len() {
                result[end_idx].0
            } else {
                1.0
            };
            let count = (end_idx - start_idx) as f32;
            let step = (end_pos - start_pos) / count;
            for (k, entry) in result[(start_idx + 1)..end_idx].iter_mut().enumerate() {
                entry.0 = start_pos + step * (k + 1) as f32;
            }
            i = end_idx;
        } else {
            i += 1;
        }
    }

    // 4. Ensure monotonicity
    let mut current_max = 0.0f32;
    for entry in &mut result {
        if entry.0 < current_max {
            entry.0 = current_max;
        } else {
            current_max = entry.0;
        }
    }

    result
}

fn sample_gradient(stops: &[(f32, Color)], t: f32) -> Color {
    if stops.is_empty() {
        return Color::TRANSPARENT;
    }
    let t = t.clamp(0.0, 1.0);
    if t <= stops[0].0 {
        return stops[0].1;
    }
    if t >= stops.last().unwrap().0 {
        return stops.last().unwrap().1;
    }

    for i in 0..stops.len() - 1 {
        let (p0, c0) = stops[i];
        let (p1, c1) = stops[i + 1];
        if t >= p0 && t <= p1 {
            let factor = if p1 > p0 { (t - p0) / (p1 - p0) } else { 0.0 };
            let r = c0.r() + (c1.r() - c0.r()) * factor;
            let g = c0.g() + (c1.g() - c0.g()) * factor;
            let b = c0.b() + (c1.b() - c0.b()) * factor;
            let a = c0.a() + (c1.a() - c0.a()) * factor;
            return Color::from_f32(r, g, b, a);
        }
    }

    stops.last().unwrap().1
}
