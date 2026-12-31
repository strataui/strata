use super::{
    measure_canvas_text_metrics, parse_canvas_font, rasterize_canvas_commands,
    CanvasCommand, CanvasLineCap, CanvasLineJoin, CanvasLinearGradient, CanvasPathVerb,
    CanvasTextAlign, CanvasTextBaseline, CanvasTextMetrics, IntoRoundRectRadii, Transform2D,
};
use crate::rasterizer::FrameBuffer;
use strata_layout::Rect;
use strata_style::types::Color;

#[derive(Debug, Clone, PartialEq)]
struct CanvasState {
    transform: Transform2D,
    fill_style: Color,
    stroke_style: Color,
    line_width: f32,
    line_cap: CanvasLineCap,
    line_join: CanvasLineJoin,
    global_alpha: f32,
    line_dash: Vec<f32>,
    line_dash_offset: f32,
    font: String,
    font_size: f32,
    font_family: String,
    font_weight: u16,
    font_italic: bool,
    text_align: CanvasTextAlign,
    text_baseline: CanvasTextBaseline,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            transform: Transform2D::IDENTITY,
            fill_style: Color::BLACK,
            stroke_style: Color::BLACK,
            line_width: 1.0,
            line_cap: CanvasLineCap::Butt,
            line_join: CanvasLineJoin::Miter,
            global_alpha: 1.0,
            line_dash: Vec::new(),
            line_dash_offset: 0.0,
            font: "12px sans-serif".to_string(),
            font_size: 12.0,
            font_family: "sans-serif".to_string(),
            font_weight: 400,
            font_italic: false,
            text_align: CanvasTextAlign::Left,
            text_baseline: CanvasTextBaseline::Alphabetic,
        }
    }
}

/// W3C-Compatible 2D Immediate-Mode Canvas Rendering Context.
#[derive(Debug, Clone)]
pub struct Canvas2DContext {
    pub width: f32,
    pub height: f32,
    current_state: CanvasState,
    state_stack: Vec<CanvasState>,
    current_path: Vec<CanvasPathVerb>,
    commands: Vec<CanvasCommand>,
    css_vars: std::collections::HashMap<String, String>,
}

impl Canvas2DContext {
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            current_state: CanvasState::default(),
            state_stack: Vec::new(),
            current_path: Vec::new(),
            commands: Vec::new(),
            css_vars: std::collections::HashMap::new(),
        }
    }

    // --- CSS Custom Properties & String Color Resolution ---

    /// Registers or overrides a CSS custom property (e.g. `"--accent"`, `"#38bdf8"`) used by
    /// [`Self::resolve_css_color`], [`Self::set_fill_style_str`], and [`Self::set_stroke_style_str`].
    pub fn set_css_var(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.css_vars.insert(name.into(), value.into());
    }

    /// Bulk-populates CSS custom properties on this canvas context.
    pub fn set_css_vars(&mut self, vars: impl IntoIterator<Item = (String, String)>) {
        self.css_vars.extend(vars);
    }

    /// Populates CSS custom properties from a cascaded [`strata_style::ComputedStyle`].
    pub fn set_css_vars_from_style(&mut self, style: &strata_style::ComputedStyle) {
        if let Some(ref map) = style.custom_properties {
            for &(k_atom, v_atom) in map.iter() {
                if let (Some(k), Some(v)) = (
                    strata_primitives::atom::resolve(k_atom),
                    strata_primitives::atom::resolve(v_atom),
                ) {
                    self.css_vars.insert(k, v);
                }
            }
        }
    }

    /// Looks up a raw CSS custom property value by name (e.g. `"--accent"`).
    pub fn get_css_var(&self, name: &str) -> Option<&str> {
        self.css_vars.get(name.trim()).map(String::as_str)
    }

    /// Resolves `var(--name)` and `var(--name, fallback)` expressions (including nested
    /// parentheses and chained variables) against this context's CSS custom-property map.
    pub fn resolve_css_value(&self, raw: &str) -> String {
        if !raw.contains("var(") {
            return raw.trim().to_string();
        }
        let mut resolved = raw.to_string();
        for _ in 0..16 {
            let Some(start) = resolved.find("var(") else {
                break;
            };
            let after_open = start + 4;
            let mut depth = 1usize;
            let mut end_idx = None;
            let mut first_comma = None;
            for (rel_i, ch) in resolved[after_open..].char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end_idx = Some(after_open + rel_i);
                            break;
                        }
                    }
                    ',' if depth == 1 && first_comma.is_none() => {
                        first_comma = Some(after_open + rel_i);
                    }
                    _ => {}
                }
            }
            let Some(end) = end_idx else {
                break;
            };
            let (name, fallback) = match first_comma {
                Some(comma) => (
                    resolved[after_open..comma].trim().to_string(),
                    resolved[comma + 1..end].trim().to_string(),
                ),
                None => (resolved[after_open..end].trim().to_string(), String::new()),
            };
            let replacement = self.css_vars.get(&name).cloned().unwrap_or(fallback);
            resolved.replace_range(start..=end, &replacement);
        }
        resolved.trim().to_string()
    }

    /// Parses a CSS color string (hex, `rgb()`, `rgba()`, `hsl()`, named colors, or
    /// `var(--token, fallback)` expressions) into a [`Color`].
    pub fn resolve_css_color(&self, spec: &str) -> Option<Color> {
        let resolved = self.resolve_css_value(spec);
        if resolved.is_empty() {
            return None;
        }
        strata_style::parser::parse_color(&resolved)
    }

    // --- State Stack ---

    pub fn save(&mut self) {
        self.state_stack.push(self.current_state.clone());
        self.commands.push(CanvasCommand::Save);
    }

    pub fn restore(&mut self) {
        if let Some(state) = self.state_stack.pop() {
            self.current_state = state;
            self.commands.push(CanvasCommand::Restore);
        }
    }

    // --- Transformations ---

    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.current_state.transform.translate(dx, dy);
    }

    pub fn scale(&mut self, sx: f32, sy: f32) {
        self.current_state.transform.scale_mut(sx, sy);
    }

    pub fn rotate(&mut self, radians: f32) {
        self.current_state.transform.rotate_mut(radians);
    }

    pub fn transform(&mut self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
        let other = Transform2D::from_w3c(a, b, c, d, e, f);
        self.current_state.transform = self.current_state.transform.multiply(other);
    }

    pub fn set_transform(&mut self, transform: Transform2D) {
        self.current_state.transform = transform;
    }

    pub fn get_transform(&self) -> Transform2D {
        self.current_state.transform
    }

    pub fn reset_transform(&mut self) {
        self.current_state.transform = Transform2D::IDENTITY;
    }

    // --- Styles ---

    pub fn set_fill_style(&mut self, color: Color) {
        self.current_state.fill_style = color;
    }

    /// Sets the fill color from a CSS color or `var(--name, fallback)` string.
    /// Returns `true` if the color parsed successfully; leaves the previous fill unchanged otherwise.
    pub fn set_fill_style_str(&mut self, color_spec: &str) -> bool {
        if let Some(c) = self.resolve_css_color(color_spec) {
            self.current_state.fill_style = c;
            true
        } else {
            false
        }
    }

    pub fn set_stroke_style(&mut self, color: Color) {
        self.current_state.stroke_style = color;
    }

    /// Sets the stroke color from a CSS color or `var(--name, fallback)` string.
    /// Returns `true` if the color parsed successfully; leaves the previous stroke unchanged otherwise.
    pub fn set_stroke_style_str(&mut self, color_spec: &str) -> bool {
        if let Some(c) = self.resolve_css_color(color_spec) {
            self.current_state.stroke_style = c;
            true
        } else {
            false
        }
    }

    pub fn set_line_width(&mut self, width: f32) {
        self.current_state.line_width = width.max(0.1);
    }

    /// Sets the stroke line termination cap style (`Butt`, `Round`, or `Square`).
    pub fn set_line_cap(&mut self, cap: CanvasLineCap) {
        self.current_state.line_cap = cap;
        self.commands.push(CanvasCommand::SetLineCap(cap));
    }

    /// Returns the currently active stroke line cap style.
    pub fn line_cap(&self) -> CanvasLineCap {
        self.current_state.line_cap
    }

    /// Sets the stroke corner join style (`Miter`, `Round`, or `Bevel`).
    pub fn set_line_join(&mut self, join: CanvasLineJoin) {
        self.current_state.line_join = join;
        self.commands.push(CanvasCommand::SetLineJoin(join));
    }

    /// Returns the currently active stroke corner join style.
    pub fn line_join(&self) -> CanvasLineJoin {
        self.current_state.line_join
    }

    pub fn set_global_alpha(&mut self, alpha: f32) {
        self.current_state.global_alpha = alpha.clamp(0.0, 1.0);
    }

    /// Sets the stroke dash pattern (HTML5 `ctx.setLineDash(segments)`).
    ///
    /// Negative or non-finite values cause the call to be ignored per the HTML5 Canvas 2D spec;
    /// an odd-length pattern is automatically concatenated with itself so dash/gap pairs repeat
    /// cleanly; an empty slice restores solid strokes.
    pub fn set_line_dash(&mut self, segments: &[f32]) {
        if segments.iter().any(|&v| !v.is_finite() || v < 0.0) {
            return;
        }
        let mut normalized = Vec::with_capacity(if segments.len() % 2 == 1 {
            segments.len() * 2
        } else {
            segments.len()
        });
        normalized.extend_from_slice(segments);
        if segments.len() % 2 == 1 {
            normalized.extend_from_slice(segments);
        }
        self.current_state.line_dash = normalized.clone();
        self.commands.push(CanvasCommand::SetLineDash {
            segments: normalized,
            offset: self.current_state.line_dash_offset,
        });
    }

    /// Returns the currently active stroke dash pattern.
    pub fn get_line_dash(&self) -> &[f32] {
        &self.current_state.line_dash
    }

    /// Sets the stroke dash phase offset (`ctx.lineDashOffset`).
    pub fn set_line_dash_offset(&mut self, offset: f32) {
        if !offset.is_finite() {
            return;
        }
        self.current_state.line_dash_offset = offset;
        self.commands.push(CanvasCommand::SetLineDash {
            segments: self.current_state.line_dash.clone(),
            offset,
        });
    }

    /// Returns the current stroke dash phase offset.
    pub fn line_dash_offset(&self) -> f32 {
        self.current_state.line_dash_offset
    }

    /// Sets the active CSS font shorthand (e.g. `"bold 12px monospace"`).
    pub fn set_font(&mut self, font: impl Into<String>) {
        let raw = font.into();
        let (size, family, weight, italic) = parse_canvas_font(&raw);
        self.current_state.font = raw;
        self.current_state.font_size = size;
        self.current_state.font_family = family;
        self.current_state.font_weight = weight;
        self.current_state.font_italic = italic;
    }

    /// Returns the active CSS font string.
    pub fn font(&self) -> &str {
        &self.current_state.font
    }

    /// Sets horizontal text alignment (`Left`, `Center`, `Right`, `Start`, `End`).
    pub fn set_text_align(&mut self, align: CanvasTextAlign) {
        self.current_state.text_align = align;
    }

    /// Sets vertical text baseline (`Alphabetic`, `Top`, `Middle`, `Bottom`, `Hanging`, `Ideographic`).
    pub fn set_text_baseline(&mut self, baseline: CanvasTextBaseline) {
        self.current_state.text_baseline = baseline;
    }

    /// Measures `text` using the active [`Self::set_font`] styling and registered platform
    /// text measurer (PangoCairo when available, OpenType/inline shaping fallback headlessly).
    pub fn measure_text(&self, text: &str) -> CanvasTextMetrics {
        measure_canvas_text_metrics(
            text,
            self.current_state.font_size,
            &self.current_state.font_family,
            self.current_state.font_weight,
            self.current_state.font_italic,
        )
    }

    /// Convenience helper returning `(width, height)` in CSS pixels for `text` under the active
    /// [`Self::set_font`] configuration.
    pub fn measure_text_size(&self, text: &str) -> (f32, f32) {
        self.measure_text(text).size()
    }

    /// Measures `text` at an explicit `font_size` (in CSS pixels) using the active font family,
    /// weight, and italic style, returning `(width, height)`.
    pub fn measure_text_at_size(&self, text: &str, font_size: f32) -> (f32, f32) {
        measure_canvas_text_metrics(
            text,
            font_size,
            &self.current_state.font_family,
            self.current_state.font_weight,
            self.current_state.font_italic,
        )
        .size()
    }

    fn apply_alpha(&self, color: Color) -> Color {
        if (self.current_state.global_alpha - 1.0).abs() < 1e-4 {
            color
        } else {
            let (r, g, b, a) = color.to_f32();
            Color::from_f32(r, g, b, a * self.current_state.global_alpha)
        }
    }

    fn transform_scale(&self) -> f32 {
        (self.current_state.transform.a.powi(2) + self.current_state.transform.b.powi(2)).sqrt()
    }

    // --- Path Construction ---

    pub fn begin_path(&mut self) {
        self.current_path.clear();
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        let (tx, ty) = self.current_state.transform.transform_xy(x, y);
        self.current_path.push(CanvasPathVerb::MoveTo(tx, ty));
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        let (tx, ty) = self.current_state.transform.transform_xy(x, y);
        self.current_path.push(CanvasPathVerb::LineTo(tx, ty));
    }

    /// Appends a quadratic Bézier curve from the current point to `(x, y)` using control point `(cpx, cpy)`.
    pub fn quadratic_curve_to(&mut self, cpx: f32, cpy: f32, x: f32, y: f32) {
        let (tcpx, tcpy) = self.current_state.transform.transform_xy(cpx, cpy);
        let (tx, ty) = self.current_state.transform.transform_xy(x, y);
        self.current_path.push(CanvasPathVerb::QuadraticCurveTo {
            cpx: tcpx,
            cpy: tcpy,
            x: tx,
            y: ty,
        });
    }

    /// Appends a cubic Bézier curve from the current point to `(x, y)` using control points
    /// `(cp1x, cp1y)` and `(cp2x, cp2y)`.
    pub fn bezier_curve_to(&mut self, cp1x: f32, cp1y: f32, cp2x: f32, cp2y: f32, x: f32, y: f32) {
        let (tcp1x, tcp1y) = self.current_state.transform.transform_xy(cp1x, cp1y);
        let (tcp2x, tcp2y) = self.current_state.transform.transform_xy(cp2x, cp2y);
        let (tx, ty) = self.current_state.transform.transform_xy(x, y);
        self.current_path.push(CanvasPathVerb::BezierCurveTo {
            cp1x: tcp1x,
            cp1y: tcp1y,
            cp2x: tcp2x,
            cp2y: tcp2y,
            x: tx,
            y: ty,
        });
    }

    pub fn arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        start_angle: f32,
        end_angle: f32,
        ccw: bool,
    ) {
        let (tcx, tcy) = self.current_state.transform.transform_xy(cx, cy);
        let scale_x = self.transform_scale();
        self.current_path.push(CanvasPathVerb::Arc {
            cx: tcx,
            cy: tcy,
            radius: radius * scale_x,
            start_angle,
            end_angle,
            counter_clockwise: ccw,
        });
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.move_to(x, y);
        self.line_to(x + w, y);
        self.line_to(x + w, y + h);
        self.line_to(x, y + h);
        self.close_path();
    }

    /// Adds a rounded rectangle subpath `(x, y, w, h)` with corner `radii` (uniform `f32`,
    /// 1–4 element slice/array `[tl, tr, br, bl]`, or `BorderRadius`) per the HTML5 Canvas 2D
    /// `roundRect` specification.
    pub fn round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, radii: impl IntoRoundRectRadii) {
        let mut r = radii.into_round_rect_radii();
        for v in &mut r {
            *v = if v.is_finite() { (*v).max(0.0) } else { 0.0 };
        }
        let aw = w.abs();
        let ah = h.abs();
        if aw <= 1e-6 || ah <= 1e-6 {
            self.rect(x, y, w, h);
            return;
        }
        let mut scale = 1.0_f32;
        let top = r[0] + r[1];
        let right = r[1] + r[2];
        let bottom = r[2] + r[3];
        let left = r[3] + r[0];
        if top > aw {
            scale = scale.min(aw / top);
        }
        if bottom > aw {
            scale = scale.min(aw / bottom);
        }
        if left > ah {
            scale = scale.min(ah / left);
        }
        if right > ah {
            scale = scale.min(ah / right);
        }
        let [tl, tr, br, bl] = [r[0] * scale, r[1] * scale, r[2] * scale, r[3] * scale];

        let (x0, x1) = if w >= 0.0 { (x, x + w) } else { (x + w, x) };
        let (y0, y1) = if h >= 0.0 { (y, y + h) } else { (y + h, y) };
        const KAPPA: f32 = 0.552_284_8;

        self.move_to(x0 + tl, y0);
        self.line_to(x1 - tr, y0);
        if tr > 0.0 {
            let k = tr * KAPPA;
            self.bezier_curve_to(x1 - tr + k, y0, x1, y0 + tr - k, x1, y0 + tr);
        }
        self.line_to(x1, y1 - br);
        if br > 0.0 {
            let k = br * KAPPA;
            self.bezier_curve_to(x1, y1 - br + k, x1 - br + k, y1, x1 - br, y1);
        }
        self.line_to(x0 + bl, y1);
        if bl > 0.0 {
            let k = bl * KAPPA;
            self.bezier_curve_to(x0 + bl - k, y1, x0, y1 - bl + k, x0, y1 - bl);
        }
        self.line_to(x0, y0 + tl);
        if tl > 0.0 {
            let k = tl * KAPPA;
            self.bezier_curve_to(x0, y0 + tl - k, x0 + tl - k, y0, x0 + tl, y0);
        }
        self.close_path();
    }

    pub fn close_path(&mut self) {
        self.current_path.push(CanvasPathVerb::Close);
    }

    /// Intersects the current clipping region with the current path.
    ///
    /// Wrap with [`Self::save`] and [`Self::restore`] to scope the clip region.
    pub fn clip(&mut self) {
        if self.current_path.is_empty() {
            return;
        }
        self.commands.push(CanvasCommand::ClipPath {
            verbs: self.current_path.clone(),
        });
    }

    // --- Drawing Operations ---

    /// Creates a linear gradient spanning `(x0, y0) -> (x1, y1)` in current canvas coordinates.
    pub fn create_linear_gradient(
        &self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    ) -> CanvasLinearGradient {
        CanvasLinearGradient::new(x0, y0, x1, y1)
    }

    /// Fills a rectangle with a linear gradient as a single GPU/CPU command (avoiding per-slice
    /// `fill_rect` command explosions on spectrums and color pickers).
    pub fn fill_gradient_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        gradient: &CanvasLinearGradient,
    ) {
        if gradient.stops.is_empty() || w <= 0.0 || h <= 0.0 {
            return;
        }
        let (rx0, ry0) = self.current_state.transform.transform_xy(x, y);
        let (rx1, ry1) = self.current_state.transform.transform_xy(x + w, y + h);
        let min_x = rx0.min(rx1);
        let max_x = rx0.max(rx1);
        let min_y = ry0.min(ry1);
        let max_y = ry0.max(ry1);
        let (gx0, gy0) = self
            .current_state
            .transform
            .transform_xy(gradient.x0, gradient.y0);
        let (gx1, gy1) = self
            .current_state
            .transform
            .transform_xy(gradient.x1, gradient.y1);
        let stops = gradient
            .stops
            .iter()
            .map(|&(off, col)| (off, self.apply_alpha(col)))
            .collect();
        self.commands.push(CanvasCommand::FillGradientRect {
            bounds: Rect::new(min_x, min_y, max_x - min_x, max_y - min_y),
            x0: gx0,
            y0: gy0,
            x1: gx1,
            y1: gy1,
            stops,
        });
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let (x0, y0) = self.current_state.transform.transform_xy(x, y);
        let (x1, y1) = self.current_state.transform.transform_xy(x + w, y + h);
        let min_x = x0.min(x1);
        let max_x = x0.max(x1);
        let min_y = y0.min(y1);
        let max_y = y0.max(y1);

        let color = self.apply_alpha(self.current_state.fill_style);
        self.commands.push(CanvasCommand::FillRect {
            bounds: Rect::new(min_x, min_y, max_x - min_x, max_y - min_y),
            color,
        });
    }

    pub fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let (x0, y0) = self.current_state.transform.transform_xy(x, y);
        let (x1, y1) = self.current_state.transform.transform_xy(x + w, y + h);
        let min_x = x0.min(x1);
        let max_x = x0.max(x1);
        let min_y = y0.min(y1);
        let max_y = y0.max(y1);

        let color = self.apply_alpha(self.current_state.stroke_style);
        self.commands.push(CanvasCommand::StrokeRect {
            bounds: Rect::new(min_x, min_y, max_x - min_x, max_y - min_y),
            color,
            line_width: self.current_state.line_width,
        });
    }

    pub fn clear_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let (x0, y0) = self.current_state.transform.transform_xy(x, y);
        let (x1, y1) = self.current_state.transform.transform_xy(x + w, y + h);
        let min_x = x0.min(x1);
        let max_x = x0.max(x1);
        let min_y = y0.min(y1);
        let max_y = y0.max(y1);

        self.commands.push(CanvasCommand::ClearRect {
            bounds: Rect::new(min_x, min_y, max_x - min_x, max_y - min_y),
        });
    }

    pub fn stroke(&mut self) {
        if self.current_path.is_empty() {
            return;
        }
        let color = self.apply_alpha(self.current_state.stroke_style);
        self.commands.push(CanvasCommand::DrawPath {
            verbs: self.current_path.clone(),
            fill_color: None,
            stroke_color: Some(color),
            line_width: self.current_state.line_width,
        });
    }

    pub fn fill(&mut self) {
        if self.current_path.is_empty() {
            return;
        }
        let color = self.apply_alpha(self.current_state.fill_style);
        self.commands.push(CanvasCommand::DrawPath {
            verbs: self.current_path.clone(),
            fill_color: Some(color),
            stroke_color: None,
            line_width: self.current_state.line_width,
        });
    }

    /// Renders filled text at `(x, y)` using the active `font`, `fill_style`, `text_align`, and `text_baseline`.
    pub fn fill_text(&mut self, text: impl Into<String>, x: f32, y: f32) {
        self.push_fill_text(text.into(), x, y, None);
    }

    /// Renders filled text at `(x, y)`, horizontally constrained to `max_width` pixels.
    pub fn fill_text_with_max_width(
        &mut self,
        text: impl Into<String>,
        x: f32,
        y: f32,
        max_width: f32,
    ) {
        self.push_fill_text(text.into(), x, y, Some(max_width.max(1.0)));
    }

    fn push_fill_text(&mut self, text: String, x: f32, y: f32, max_width: Option<f32>) {
        if text.is_empty() {
            return;
        }
        let (tx, ty) = self.current_state.transform.transform_xy(x, y);
        let scale = self.transform_scale().max(1e-3);
        let color = self.apply_alpha(self.current_state.fill_style);
        self.commands.push(CanvasCommand::FillText {
            text,
            x: tx,
            y: ty,
            color,
            font: self.current_state.font.clone(),
            font_size: self.current_state.font_size * scale,
            font_family: self.current_state.font_family.clone(),
            font_weight: self.current_state.font_weight,
            italic: self.current_state.font_italic,
            text_align: self.current_state.text_align,
            text_baseline: self.current_state.text_baseline,
            max_width: max_width.map(|mw| mw * scale),
        });
    }

    /// Renders stroked/outlined text at `(x, y)` using the active `font`, `stroke_style`, and `line_width`.
    pub fn stroke_text(&mut self, text: impl Into<String>, x: f32, y: f32) {
        self.push_stroke_text(text.into(), x, y, None);
    }

    /// Renders stroked/outlined text at `(x, y)`, horizontally constrained to `max_width` pixels.
    pub fn stroke_text_with_max_width(
        &mut self,
        text: impl Into<String>,
        x: f32,
        y: f32,
        max_width: f32,
    ) {
        self.push_stroke_text(text.into(), x, y, Some(max_width.max(1.0)));
    }

    fn push_stroke_text(&mut self, text: String, x: f32, y: f32, max_width: Option<f32>) {
        if text.is_empty() {
            return;
        }
        let (tx, ty) = self.current_state.transform.transform_xy(x, y);
        let scale = self.transform_scale().max(1e-3);
        let color = self.apply_alpha(self.current_state.stroke_style);
        self.commands.push(CanvasCommand::StrokeText {
            text,
            x: tx,
            y: ty,
            color,
            line_width: self.current_state.line_width,
            font: self.current_state.font.clone(),
            font_size: self.current_state.font_size * scale,
            font_family: self.current_state.font_family.clone(),
            font_weight: self.current_state.font_weight,
            italic: self.current_state.font_italic,
            text_align: self.current_state.text_align,
            text_baseline: self.current_state.text_baseline,
            max_width: max_width.map(|mw| mw * scale),
        });
    }

    /// Emits all recorded canvas commands.
    pub fn finish(self) -> Vec<CanvasCommand> {
        self.commands
    }

    pub fn commands(&self) -> &[CanvasCommand] {
        &self.commands
    }

    /// Software analytical anti-aliased rasterization directly onto a FrameBuffer.
    pub fn rasterize(
        &self,
        fb: &mut FrameBuffer,
        origin_x: f32,
        origin_y: f32,
        clip: Option<Rect>,
    ) {
        rasterize_canvas_commands(fb, &self.commands, origin_x, origin_y, clip);
    }
}

/// Thread-safe payload handle wrapping a UI-thread post-layout `on_paint` callback
/// (`Rc<dyn Fn(&mut Canvas2DContext, f32, f32)>`).
///
/// Storing the `!Send` closure in a thread-local table keyed by an `Arc` drop-guard token allows
/// callers to capture reactive [`Signal`](strata_dom::reactive::Signal)s and `Rc` handles freely
/// while keeping `LayoutNode: Send + Sync` for parallel layout passes.
#[derive(Debug)]
pub struct Canvas2DPaintCallback {
    token: u64,
    origin_thread: std::thread::ThreadId,
}

type Canvas2DPaintFn = std::rc::Rc<dyn Fn(&mut Canvas2DContext, f32, f32)>;

thread_local! {
    static CANVAS2D_PAINT_HOOKS: std::cell::RefCell<std::collections::HashMap<u64, Canvas2DPaintFn>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

static NEXT_CANVAS2D_PAINT_TOKEN: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

impl Canvas2DPaintCallback {
    /// Registers a post-layout `on_paint` closure on the current thread and returns an `Arc`
    /// handle suitable for `Attribute::scene_payload_arc` / `ViewportSceneHandle`.
    pub fn new(cb: Canvas2DPaintFn) -> std::sync::Arc<Self> {
        let token = NEXT_CANVAS2D_PAINT_TOKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let origin_thread = std::thread::current().id();
        CANVAS2D_PAINT_HOOKS.with(|hooks| {
            hooks.borrow_mut().insert(token, cb);
        });
        std::sync::Arc::new(Self {
            token,
            origin_thread,
        })
    }

    /// Invokes the registered paint closure with the resolved post-layout `(width, height)`
    /// dimensions and returns the recorded [`CanvasCommand`] list.
    pub fn paint(&self, width: f32, height: f32) -> Vec<CanvasCommand> {
        let mut ctx = Canvas2DContext::new(width.max(0.0), height.max(0.0));
        self.invoke_with_ctx(&mut ctx, width, height);
        ctx.finish()
    }

    /// Invokes the registered paint closure with the resolved post-layout `(width, height)`
    /// dimensions and CSS custom properties seeded from `style`.
    pub fn paint_with_style(
        &self,
        width: f32,
        height: f32,
        style: &strata_style::ComputedStyle,
    ) -> Vec<CanvasCommand> {
        let mut ctx = Canvas2DContext::new(width.max(0.0), height.max(0.0));
        ctx.set_css_vars_from_style(style);
        self.invoke_with_ctx(&mut ctx, width, height);
        ctx.finish()
    }

    /// Invokes the registered paint closure with the resolved post-layout `(width, height)`
    /// dimensions and explicit `(name, value)` CSS custom-property pairs.
    pub fn paint_with_css_vars(
        &self,
        width: f32,
        height: f32,
        css_vars: &[(String, String)],
    ) -> Vec<CanvasCommand> {
        let mut ctx = Canvas2DContext::new(width.max(0.0), height.max(0.0));
        if !css_vars.is_empty() {
            ctx.set_css_vars(css_vars.iter().cloned());
        }
        self.invoke_with_ctx(&mut ctx, width, height);
        ctx.finish()
    }

    fn invoke_with_ctx(&self, ctx: &mut Canvas2DContext, width: f32, height: f32) {
        if std::thread::current().id() == self.origin_thread {
            let cb_opt =
                CANVAS2D_PAINT_HOOKS.with(|hooks| hooks.borrow().get(&self.token).cloned());
            if let Some(cb) = cb_opt {
                cb(ctx, width, height);
            }
        }
    }
}

impl Drop for Canvas2DPaintCallback {
    fn drop(&mut self) {
        if std::thread::current().id() == self.origin_thread {
            let _ = CANVAS2D_PAINT_HOOKS.try_with(|hooks| {
                if let Ok(mut map) = hooks.try_borrow_mut() {
                    map.remove(&self.token);
                }
            });
        }
    }
}
