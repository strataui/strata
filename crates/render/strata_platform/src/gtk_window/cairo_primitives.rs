use super::*;

#[inline]
pub(super) fn gtk_perf_logging_enabled() -> bool {
    static PERF_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PERF_ENABLED.get_or_init(|| std::env::var_os("STRATA_PERF_LOG").is_some())
}

/// Draws a rounded rectangle path into a Cairo graphics context.
pub fn cairo_rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    if r <= 0.001 {
        cr.rectangle(x, y, w, h);
        return;
    }
    let degrees = std::f64::consts::PI / 180.0;

    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -90.0 * degrees, 0.0 * degrees);
    cr.arc(x + w - r, y + h - r, r, 0.0 * degrees, 90.0 * degrees);
    cr.arc(x + r, y + h - r, r, 90.0 * degrees, 180.0 * degrees);
    cr.arc(x + r, y + r, r, 180.0 * degrees, 270.0 * degrees);
    cr.close_path();
}

/// Draws a per-corner CSS rounded rectangle path into a Cairo graphics context.
pub fn cairo_rounded_rect_radii(
    cr: &cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: strata_style::types::BorderRadius,
) {
    let w = w.max(0.0);
    let h = h.max(0.0);
    let mut tl = (radius.top_left as f64).max(0.0);
    let mut tr = (radius.top_right as f64).max(0.0);
    let mut br = (radius.bottom_right as f64).max(0.0);
    let mut bl = (radius.bottom_left as f64).max(0.0);

    if tl <= 0.001 && tr <= 0.001 && br <= 0.001 && bl <= 0.001 {
        cr.rectangle(x, y, w, h);
        return;
    }

    // CSS Backgrounds and Borders Level 3 proportional corner clamping
    let mut scale = 1.0_f64;
    if tl + tr > w && tl + tr > 0.0 {
        scale = scale.min(w / (tl + tr));
    }
    if bl + br > w && bl + br > 0.0 {
        scale = scale.min(w / (bl + br));
    }
    if tl + bl > h && tl + bl > 0.0 {
        scale = scale.min(h / (tl + bl));
    }
    if tr + br > h && tr + br > 0.0 {
        scale = scale.min(h / (tr + br));
    }
    tl *= scale;
    tr *= scale;
    br *= scale;
    bl *= scale;

    let half_pi = std::f64::consts::FRAC_PI_2;
    let pi = std::f64::consts::PI;

    cr.new_sub_path();
    cr.move_to(x + tl, y);
    if tr > 0.001 {
        cr.arc(x + w - tr, y + tr, tr, -half_pi, 0.0);
    } else {
        cr.line_to(x + w, y);
    }
    if br > 0.001 {
        cr.arc(x + w - br, y + h - br, br, 0.0, half_pi);
    } else {
        cr.line_to(x + w, y + h);
    }
    if bl > 0.001 {
        cr.arc(x + bl, y + h - bl, bl, half_pi, pi);
    } else {
        cr.line_to(x, y + h);
    }
    if tl > 0.001 {
        cr.arc(x + tl, y + tl, tl, pi, 3.0 * half_pi);
    } else {
        cr.line_to(x, y);
    }
    cr.close_path();
}

#[inline]
pub(super) fn inset_border_radius(
    radius: strata_style::types::BorderRadius,
    inset: f32,
) -> strata_style::types::BorderRadius {
    strata_style::types::BorderRadius::new(
        (radius.top_left - inset).max(0.0),
        (radius.top_right - inset).max(0.0),
        (radius.bottom_right - inset).max(0.0),
        (radius.bottom_left - inset).max(0.0),
    )
}

/// Strokes a uniform border edge using the requested CSS border style and per-corner radii.
pub(super) fn stroke_uniform_border(
    cr: &cairo::Context,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radius: strata_style::types::BorderRadius,
    border_width: f64,
    style: BorderStyle,
) {
    if border_width <= 0.0 {
        return;
    }
    match style {
        BorderStyle::None | BorderStyle::Hidden => {}
        BorderStyle::Solid => {
            let half = border_width / 2.0;
            let r = inset_border_radius(radius, half as f32);
            cairo_rounded_rect_radii(
                cr,
                x + half,
                y + half,
                width - border_width,
                height - border_width,
                r,
            );
            cr.set_line_width(border_width);
            cr.set_dash(&[], 0.0);
            cr.set_line_cap(cairo::LineCap::Butt);
            let _ = cr.stroke();
        }
        BorderStyle::Dashed => {
            let half = border_width / 2.0;
            let r = inset_border_radius(radius, half as f32);
            cairo_rounded_rect_radii(
                cr,
                x + half,
                y + half,
                width - border_width,
                height - border_width,
                r,
            );
            cr.set_line_width(border_width);
            cr.set_dash(&[3.0 * border_width, 3.0 * border_width], 0.0);
            cr.set_line_cap(cairo::LineCap::Butt);
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
        }
        BorderStyle::Dotted => {
            let half = border_width / 2.0;
            let r = inset_border_radius(radius, half as f32);
            cairo_rounded_rect_radii(
                cr,
                x + half,
                y + half,
                width - border_width,
                height - border_width,
                r,
            );
            cr.set_line_width(border_width);
            cr.set_dash(&[0.0, 2.0 * border_width], 0.0);
            cr.set_line_cap(cairo::LineCap::Round);
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
            cr.set_line_cap(cairo::LineCap::Butt);
        }
        BorderStyle::Double => {
            let stroke_width = border_width / 3.0;
            for inset in [border_width / 6.0, 5.0 * border_width / 6.0] {
                let r = inset_border_radius(radius, inset as f32);
                cairo_rounded_rect_radii(
                    cr,
                    x + inset,
                    y + inset,
                    width - 2.0 * inset,
                    height - 2.0 * inset,
                    r,
                );
                cr.set_line_width(stroke_width);
                cr.set_dash(&[], 0.0);
                cr.set_line_cap(cairo::LineCap::Butt);
                let _ = cr.stroke();
            }
        }
    }
}

/// Strokes a single non-uniform border edge with dashed, dotted, or solid pattern.
pub(super) fn stroke_border_side(
    cr: &cairo::Context,
    style: BorderStyle,
    w: f64,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
) {
    cr.set_line_width(w);
    match style {
        BorderStyle::Dashed => {
            cr.set_dash(&[3.0 * w, 3.0 * w], 0.0);
            cr.set_line_cap(cairo::LineCap::Butt);
        }
        BorderStyle::Dotted => {
            cr.set_dash(&[0.0, 2.0 * w], 0.0);
            cr.set_line_cap(cairo::LineCap::Round);
        }
        _ => {
            cr.set_dash(&[], 0.0);
            cr.set_line_cap(cairo::LineCap::Butt);
        }
    }
    cr.move_to(x1, y1);
    cr.line_to(x2, y2);
    let _ = cr.stroke();
    cr.set_dash(&[], 0.0);
    cr.set_line_cap(cairo::LineCap::Butt);
}

#[inline]
fn expand_shadow_corner(base_r: f32, spread: f64, blur_expand: f64) -> f32 {
    if base_r > 0.001 {
        (base_r as f64 + spread + blur_expand).max(0.0) as f32
    } else {
        (blur_expand * 0.5).max(0.0) as f32
    }
}

/// Renders an outer box shadow with per-corner border-radius contour and Even-Odd interior knockout.
pub fn cairo_draw_shadow(
    cr: &cairo::Context,
    bounds: &strata_layout::Rect,
    shadow: &strata_style::types::BoxShadow,
    border_radius: strata_style::types::BorderRadius,
) {
    if shadow.color.a() <= 0.001 || bounds.width <= 0.0 || bounds.height <= 0.0 {
        return;
    }
    let r = shadow.color.r() as f64;
    let g = shadow.color.g() as f64;
    let b = shadow.color.b() as f64;
    let base_a = shadow.color.a() as f64;

    let _ = cr.save();

    // CSS Backgrounds and Borders Level 3: clip out the element's own rounded border-box
    // via Even-Odd fill rule so outer drop shadows never darken translucent glass interiors.
    let max_expand =
        (shadow.spread_radius.max(0.0) + shadow.blur_radius.max(0.0) * 1.5 + 8.0) as f64;
    let bx1 = bounds.x as f64;
    let by1 = bounds.y as f64;
    let bx2 = (bounds.x + bounds.width) as f64;
    let by2 = (bounds.y + bounds.height) as f64;
    let sx1 = (bounds.x + shadow.offset_x) as f64 - max_expand;
    let sy1 = (bounds.y + shadow.offset_y) as f64 - max_expand;
    let sx2 = (bounds.x + bounds.width + shadow.offset_x) as f64 + max_expand;
    let sy2 = (bounds.y + bounds.height + shadow.offset_y) as f64 + max_expand;
    let outer_x1 = bx1.min(sx1) - 4.0;
    let outer_y1 = by1.min(sy1) - 4.0;
    let outer_x2 = bx2.max(sx2) + 4.0;
    let outer_y2 = by2.max(sy2) + 4.0;

    cr.new_path();
    cr.rectangle(
        outer_x1,
        outer_y1,
        (outer_x2 - outer_x1).max(0.0),
        (outer_y2 - outer_y1).max(0.0),
    );
    cairo_rounded_rect_radii(
        cr,
        bx1,
        by1,
        bounds.width as f64,
        bounds.height as f64,
        border_radius,
    );
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.clip();
    cr.set_fill_rule(cairo::FillRule::Winding);

    let spread = shadow.spread_radius as f64;

    if shadow.blur_radius <= 0.5 {
        let x = (bounds.x + shadow.offset_x) as f64 - spread;
        let y = (bounds.y + shadow.offset_y) as f64 - spread;
        let w = (bounds.width as f64 + spread * 2.0).max(0.0);
        let h = (bounds.height as f64 + spread * 2.0).max(0.0);
        let sharp_r = strata_style::types::BorderRadius::new(
            expand_shadow_corner(border_radius.top_left, spread, 0.0),
            expand_shadow_corner(border_radius.top_right, spread, 0.0),
            expand_shadow_corner(border_radius.bottom_right, spread, 0.0),
            expand_shadow_corner(border_radius.bottom_left, spread, 0.0),
        );
        cairo_rounded_rect_radii(cr, x, y, w, h, sharp_r);
        cr.set_source_rgba(r, g, b, base_a);
        let _ = cr.fill();
        let _ = cr.restore();
        return;
    }

    // Concentric Gaussian approximation following per-corner radii
    let steps = (shadow.blur_radius.ceil() as usize).clamp(4, 16);
    let blur = shadow.blur_radius as f64;
    let total_layers = steps as f64;

    for i in 0..steps {
        let t = (i as f64 + 0.5) / total_layers;
        let alpha = base_a * (1.0 - t * t) / (total_layers * 0.65);
        let blur_expand = t * blur;
        let current_expand = spread + blur_expand;

        let x = (bounds.x + shadow.offset_x) as f64 - current_expand;
        let y = (bounds.y + shadow.offset_y) as f64 - current_expand;
        let w = (bounds.width as f64 + current_expand * 2.0).max(0.0);
        let h = (bounds.height as f64 + current_expand * 2.0).max(0.0);

        let step_r = strata_style::types::BorderRadius::new(
            expand_shadow_corner(border_radius.top_left, spread, blur_expand),
            expand_shadow_corner(border_radius.top_right, spread, blur_expand),
            expand_shadow_corner(border_radius.bottom_right, spread, blur_expand),
            expand_shadow_corner(border_radius.bottom_left, spread, blur_expand),
        );
        cairo_rounded_rect_radii(cr, x, y, w, h, step_r);
        cr.set_source_rgba(r, g, b, alpha);
        let _ = cr.fill();
    }

    let _ = cr.restore();
}

/// Renders an inset box shadow clipped to the element's border box in Cairo.
pub fn cairo_draw_inset_shadow(
    cr: &cairo::Context,
    bounds: &strata_layout::Rect,
    shadow: &strata_style::types::BoxShadow,
    border_radius: strata_style::types::BorderRadius,
) {
    if shadow.color.a() <= 0.001 {
        return;
    }
    let _ = cr.save();
    cairo_rounded_rect_radii(
        cr,
        bounds.x as f64,
        bounds.y as f64,
        bounds.width as f64,
        bounds.height as f64,
        border_radius,
    );
    cr.clip();

    let r = shadow.color.r() as f64;
    let g = shadow.color.g() as f64;
    let b = shadow.color.b() as f64;
    let base_a = shadow.color.a() as f64;

    let blur = shadow.blur_radius.max(1.0) as f64;
    let steps = (blur.ceil() as usize).clamp(3, 10);
    let total_layers = steps as f64;

    for i in 0..steps {
        let t = (i as f64 + 0.5) / total_layers;
        let alpha = base_a * (1.0 - t * t) / (total_layers * 0.7);
        let stroke_w = (t * blur * 1.5).max(1.0);

        let inset_x = bounds.x as f64 + shadow.offset_x as f64;
        let inset_y = bounds.y as f64 + shadow.offset_y as f64;
        let inset_w = bounds.width as f64;
        let inset_h = bounds.height as f64;

        cairo_rounded_rect_radii(cr, inset_x, inset_y, inset_w, inset_h, border_radius);
        cr.set_source_rgba(r, g, b, alpha);
        cr.set_line_width(stroke_w);
        let _ = cr.stroke();
    }

    let _ = cr.restore();
}

/// Resolves missing and out-of-order color stop positions per CSS Images Level 3 section 3.4.3.
fn resolve_gradient_stop_positions(stops: &[strata_style::types::ColorStop]) -> Vec<f64> {
    let n = stops.len();
    if n == 0 {
        return Vec::new();
    }
    let mut positions: Vec<Option<f64>> =
        stops.iter().map(|s| s.position.map(|p| p as f64)).collect();
    if positions[0].is_none() {
        positions[0] = Some(0.0);
    }
    if positions[n - 1].is_none() {
        positions[n - 1] = Some(1.0);
    }

    let mut max_seen = positions[0].unwrap_or(0.0);
    for pos in positions.iter_mut().flatten() {
        if *pos < max_seen {
            *pos = max_seen;
        } else {
            max_seen = *pos;
        }
    }

    let mut out = vec![0.0; n];
    let mut idx = 0;
    while idx < n {
        if let Some(p) = positions[idx] {
            out[idx] = p;
            idx += 1;
        } else {
            let start_idx = idx - 1;
            let start_pos = out[start_idx];
            let mut end_idx = idx + 1;
            while end_idx < n && positions[end_idx].is_none() {
                end_idx += 1;
            }
            let end_pos = positions[end_idx.min(n - 1)].unwrap_or(1.0);
            let span = (end_idx - start_idx) as f64;
            for (k, slot) in out.iter_mut().enumerate().take(end_idx).skip(idx) {
                *slot = start_pos + (end_pos - start_pos) * ((k - start_idx) as f64 / span);
            }
            idx = end_idx;
        }
    }
    out
}

/// Renders a CSS Linear Gradient using high-precision Cairo LinearGradient patterns.
pub fn cairo_draw_linear_gradient(
    cr: &cairo::Context,
    bounds: &strata_layout::Rect,
    angle_deg: f32,
    stops: &[strata_style::types::ColorStop],
    border_radius: strata_style::types::BorderRadius,
) {
    if stops.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
        return;
    }

    let rad = (angle_deg.to_radians()) as f64;
    let w = bounds.width as f64;
    let h = bounds.height as f64;
    let cx = bounds.x as f64 + w / 2.0;
    let cy = bounds.y as f64 + h / 2.0;

    let length = (w * rad.sin().abs() + h * rad.cos().abs()) / 2.0;
    let dx = rad.sin() * length;
    let dy = -rad.cos() * length;

    let x0 = cx - dx;
    let y0 = cy - dy;
    let x1 = cx + dx;
    let y1 = cy + dy;

    let pattern = cairo::LinearGradient::new(x0, y0, x1, y1);
    let resolved_positions = resolve_gradient_stop_positions(stops);
    for (stop, pos) in stops.iter().zip(resolved_positions) {
        pattern.add_color_stop_rgba(
            pos.clamp(0.0, 1.0),
            stop.color.r() as f64,
            stop.color.g() as f64,
            stop.color.b() as f64,
            stop.color.a() as f64,
        );
    }

    cairo_rounded_rect_radii(cr, bounds.x as f64, bounds.y as f64, w, h, border_radius);

    let _ = cr.set_source(&pattern);
    let _ = cr.fill();
}

/// Renders a CSS Radial Gradient using high-precision Cairo RadialGradient patterns.
pub fn cairo_draw_radial_gradient(
    cr: &cairo::Context,
    bounds: &strata_layout::Rect,
    center: (f32, f32),
    stops: &[strata_style::types::ColorStop],
    border_radius: strata_style::types::BorderRadius,
) {
    if stops.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
        return;
    }

    let w = bounds.width as f64;
    let h = bounds.height as f64;
    let cx = bounds.x as f64 + w * center.0 as f64;
    let cy = bounds.y as f64 + h * center.1 as f64;
    let radius = (w.max(h) / 2.0).max(1.0);

    let pattern = cairo::RadialGradient::new(cx, cy, 0.0, cx, cy, radius);
    let resolved_positions = resolve_gradient_stop_positions(stops);
    for (stop, pos) in stops.iter().zip(resolved_positions) {
        pattern.add_color_stop_rgba(
            pos.clamp(0.0, 1.0),
            stop.color.r() as f64,
            stop.color.g() as f64,
            stop.color.b() as f64,
            stop.color.a() as f64,
        );
    }

    cairo_rounded_rect_radii(cr, bounds.x as f64, bounds.y as f64, w, h, border_radius);

    let _ = cr.set_source(&pattern);
    let _ = cr.fill();
}
