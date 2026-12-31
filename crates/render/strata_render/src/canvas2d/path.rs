use super::{CanvasPathVerb, CanvasTextMetrics};
use strata_layout::Rect;

/// Flattens a slice of [`CanvasPathVerb`]s (including cubic/quadratic Bézier curves and arcs)
/// into translated polyline subpaths `Vec<Vec<(f32, f32)>>`.
pub fn flatten_canvas_verbs(
    verbs: &[CanvasPathVerb],
    origin_x: f32,
    origin_y: f32,
) -> Vec<Vec<(f32, f32)>> {
    let mut subpaths: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut cur_sub: Vec<(f32, f32)> = Vec::new();
    let mut current = (origin_x, origin_y);
    let mut start = (origin_x, origin_y);

    for verb in verbs {
        match *verb {
            CanvasPathVerb::MoveTo(x, y) => {
                if cur_sub.len() >= 2 {
                    subpaths.push(std::mem::take(&mut cur_sub));
                } else {
                    cur_sub.clear();
                }
                current = (x + origin_x, y + origin_y);
                start = current;
                cur_sub.push(current);
            }
            CanvasPathVerb::LineTo(x, y) => {
                let next = (x + origin_x, y + origin_y);
                if cur_sub.is_empty() {
                    cur_sub.push(current);
                }
                cur_sub.push(next);
                current = next;
            }
            CanvasPathVerb::QuadraticCurveTo { cpx, cpy, x, y } => {
                let p0 = current;
                let p1 = (cpx + origin_x, cpy + origin_y);
                let p2 = (x + origin_x, y + origin_y);
                if cur_sub.is_empty() {
                    cur_sub.push(p0);
                }
                let approx_len =
                    ((p1.0 - p0.0).hypot(p1.1 - p0.1) + (p2.0 - p1.0).hypot(p2.1 - p1.1)).max(1.0);
                let steps = ((approx_len / 4.0).ceil() as usize).clamp(12, 64);
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let mt = 1.0 - t;
                    let px = mt * mt * p0.0 + 2.0 * mt * t * p1.0 + t * t * p2.0;
                    let py = mt * mt * p0.1 + 2.0 * mt * t * p1.1 + t * t * p2.1;
                    cur_sub.push((px, py));
                }
                current = p2;
            }
            CanvasPathVerb::BezierCurveTo {
                cp1x,
                cp1y,
                cp2x,
                cp2y,
                x,
                y,
            } => {
                let p0 = current;
                let p1 = (cp1x + origin_x, cp1y + origin_y);
                let p2 = (cp2x + origin_x, cp2y + origin_y);
                let p3 = (x + origin_x, y + origin_y);
                if cur_sub.is_empty() {
                    cur_sub.push(p0);
                }
                let approx_len = ((p1.0 - p0.0).hypot(p1.1 - p0.1)
                    + (p2.0 - p1.0).hypot(p2.1 - p1.1)
                    + (p3.0 - p2.0).hypot(p3.1 - p2.1))
                .max(1.0);
                let steps = ((approx_len / 4.0).ceil() as usize).clamp(16, 80);
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let mt = 1.0 - t;
                    let mt2 = mt * mt;
                    let t2 = t * t;
                    let px = mt2 * mt * p0.0
                        + 3.0 * mt2 * t * p1.0
                        + 3.0 * mt * t2 * p2.0
                        + t2 * t * p3.0;
                    let py = mt2 * mt * p0.1
                        + 3.0 * mt2 * t * p1.1
                        + 3.0 * mt * t2 * p2.1
                        + t2 * t * p3.1;
                    cur_sub.push((px, py));
                }
                current = p3;
            }
            CanvasPathVerb::Arc {
                cx,
                cy,
                radius,
                start_angle,
                end_angle,
                counter_clockwise,
            } => {
                let acx = cx + origin_x;
                let acy = cy + origin_y;
                let mut sweep = end_angle - start_angle;
                if counter_clockwise {
                    if sweep >= 0.0 {
                        sweep -= std::f32::consts::TAU;
                    }
                } else if sweep <= 0.0 && (end_angle - start_angle).abs() > 1e-5 {
                    sweep += std::f32::consts::TAU;
                }
                let steps = ((radius.abs() * sweep.abs() / 3.0).ceil() as usize).clamp(16, 96);
                for i in 0..=steps {
                    let a = start_angle + sweep * (i as f32 / steps as f32);
                    let pt = (acx + radius * a.cos(), acy + radius * a.sin());
                    if i == 0 && cur_sub.is_empty() {
                        start = pt;
                    }
                    cur_sub.push(pt);
                    current = pt;
                }
            }
            CanvasPathVerb::Close => {
                if !cur_sub.is_empty() && current != start {
                    cur_sub.push(start);
                    current = start;
                }
                if cur_sub.len() >= 2 {
                    subpaths.push(std::mem::take(&mut cur_sub));
                } else {
                    cur_sub.clear();
                }
            }
        }
    }

    if cur_sub.len() >= 2 {
        subpaths.push(cur_sub);
    }
    subpaths
}

/// Computes the axis-aligned bounding box of `verbs` shifted by `(origin_x, origin_y)`.
pub fn canvas_verbs_bounds(verbs: &[CanvasPathVerb], origin_x: f32, origin_y: f32) -> Option<Rect> {
    let subpaths = flatten_canvas_verbs(verbs, origin_x, origin_y);
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for sub in &subpaths {
        for &(x, y) in sub {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }
    if min_x.is_finite() && min_y.is_finite() && max_x >= min_x && max_y >= min_y {
        Some(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
    } else {
        None
    }
}

/// Measures `text` using the active font styling and registered platform text measurer,
/// falling back to the inline headless OpenType/glyph estimator when no platform backend is registered.
pub fn measure_canvas_text_metrics(
    text: &str,
    font_size: f32,
    font_family: &str,
    font_weight: u16,
    italic: bool,
) -> CanvasTextMetrics {
    let size = font_size.max(0.0);
    if size <= 0.0 {
        return CanvasTextMetrics::default();
    }
    let primary_family = font_family
        .split(',')
        .next()
        .map(str::trim)
        .map(|s| s.trim_matches(|c| c == '\'' || c == '"'))
        .filter(|s| !s.is_empty())
        .unwrap_or("sans-serif");
    let family_atom = strata_primitives::atom::intern(primary_family);
    let mono = strata_layout::text::is_monospace_family(family_atom)
        || font_family.to_ascii_lowercase().contains("mono");
    let weight = strata_style::types::FontWeight::from_u16(font_weight);
    let style = if italic {
        strata_style::types::FontStyle::Italic
    } else {
        strata_style::types::FontStyle::Normal
    };
    let (width, height) = if text.is_empty() {
        let h = strata_layout::text::measure_text_bounds_styled_with_family(
            " ",
            size,
            1.0,
            None,
            mono,
            family_atom,
            weight,
            style,
        )
        .1;
        (0.0, h)
    } else {
        strata_layout::text::measure_text_bounds_styled_with_family(
            text,
            size,
            1.0,
            None,
            mono,
            family_atom,
            weight,
            style,
        )
    };
    let (font_ascent, font_descent) =
        if let Some(metrics_fn) = strata_layout::text::get_font_metrics() {
            let (asc, desc, _gap) = metrics_fn(family_atom, size, mono);
            (asc.max(0.0), desc.max(0.0))
        } else {
            (size * 0.8, size * 0.2)
        };
    CanvasTextMetrics {
        width,
        height: height.max(font_ascent + font_descent),
        actual_bounding_box_ascent: font_ascent,
        actual_bounding_box_descent: font_descent,
        font_bounding_box_ascent: font_ascent,
        font_bounding_box_descent: font_descent,
    }
}
