use super::{
    hash_bytes_fnv, hash_f32_slice, sd_rounded_rect, sdf_coverage, FrameBuffer,
    SvgMaskCacheKey, SvgRasterizedMask, SVG_MASK_CACHE_MAX_DIM, SVG_MASK_CACHE_MAX_ENTRIES,
};
use strata_layout::Rect;
use strata_style::effects::ClipPath;
use strata_style::types::Color;

#[inline]
fn is_straight_quadratic(q: &strata_gpu_path::QuadraticBezier) -> bool {
    let mid_x = (q.p0.x + q.p2.x) * 0.5;
    let mid_y = (q.p0.y + q.p2.y) * 0.5;
    (mid_x - q.p1.x).hypot(mid_y - q.p1.y) <= 1e-3
}

impl FrameBuffer {
    /// Renders an SVG vector path with solid fill and stroke.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_svg_path(
        &mut self,
        bounds: Rect,
        path_data: &str,
        stroke_color: Option<Color>,
        fill_color: Option<Color>,
        stroke_width: f32,
        stroke_linecap: strata_layout::StrokeLineCap,
        stroke_linejoin: strata_layout::StrokeLineJoin,
        stroke_dasharray: &[f32],
        fill_rule: strata_layout::FillRule,
        view_box: (f32, f32),
        clip: Option<Rect>,
    ) {
        self.draw_svg_path_with_gradients(
            bounds,
            path_data,
            stroke_color,
            fill_color,
            None,
            None,
            stroke_width,
            stroke_linecap,
            stroke_linejoin,
            stroke_dasharray,
            fill_rule,
            view_box,
            clip,
        );
    }

    /// Renders an SVG vector path with optional `<linearGradient>` fill and/or stroke.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_svg_path_with_gradients(
        &mut self,
        bounds: Rect,
        path_data: &str,
        stroke_color: Option<Color>,
        fill_color: Option<Color>,
        fill_gradient: Option<&strata_layout::SvgLinearGradient>,
        stroke_gradient: Option<&strata_layout::SvgLinearGradient>,
        stroke_width: f32,
        stroke_linecap: strata_layout::StrokeLineCap,
        stroke_linejoin: strata_layout::StrokeLineJoin,
        stroke_dasharray: &[f32],
        fill_rule: strata_layout::FillRule,
        view_box: (f32, f32),
        clip: Option<Rect>,
    ) {
        let want_solid_fill = fill_gradient.is_none() && fill_color.is_some_and(|fc| fc.a() > 0.001);
        let want_solid_stroke = stroke_gradient.is_none()
            && stroke_color.is_some_and(|sc| sc.a() > 0.001)
            && stroke_width > 0.0;
        let has_grad = fill_gradient.is_some_and(|g| !g.stops.is_empty())
            || stroke_gradient.is_some_and(|g| !g.stops.is_empty());

        let origin_x = bounds.x.floor();
        let origin_y = bounds.y.floor();
        let frac_x_bucket = ((bounds.x - origin_x) * 4.0).round().clamp(0.0, 4.0) as u8;
        let frac_y_bucket = ((bounds.y - origin_y) * 4.0).round().clamp(0.0, 4.0) as u8;
        let path_hash = hash_bytes_fnv(path_data.as_bytes());
        let width_q = (bounds.width * 4.0).round().max(0.0) as u32;
        let height_q = (bounds.height * 4.0).round().max(0.0) as u32;
        let dash_hash = hash_f32_slice(stroke_dasharray);
        let cap_code = match stroke_linecap {
            strata_layout::StrokeLineCap::Round => 1u8,
            strata_layout::StrokeLineCap::Square => 2u8,
            _ => 0u8,
        };
        let join_code = match stroke_linejoin {
            strata_layout::StrokeLineJoin::Round => 1u8,
            strata_layout::StrokeLineJoin::Bevel => 2u8,
            _ => 0u8,
        };
        let fill_rule_code = match fill_rule {
            strata_layout::FillRule::NonZero => 0u8,
            strata_layout::FillRule::EvenOdd => 1u8,
        };
        let fill_key = SvgMaskCacheKey {
            path_hash,
            width_q,
            height_q,
            vb_w_bits: view_box.0.to_bits(),
            vb_h_bits: view_box.1.to_bits(),
            is_stroke: false,
            stroke_w_bits: 0,
            linecap: 0,
            linejoin: 0,
            dash_hash: 0,
            fill_rule: fill_rule_code,
            frac_x_bucket,
            frac_y_bucket,
        };
        let stroke_key = SvgMaskCacheKey {
            path_hash,
            width_q,
            height_q,
            vb_w_bits: view_box.0.to_bits(),
            vb_h_bits: view_box.1.to_bits(),
            is_stroke: true,
            stroke_w_bits: stroke_width.to_bits(),
            linecap: cap_code,
            linejoin: join_code,
            dash_hash,
            fill_rule: 0,
            frac_x_bucket,
            frac_y_bucket,
        };

        // Fast path: composite directly from cached alpha masks when no gradients are needed.
        if !has_grad && (want_solid_fill || want_solid_stroke) {
            let fill_hit = !want_solid_fill || self.svg_mask_cache.contains_key(&fill_key);
            let stroke_hit = !want_solid_stroke || self.svg_mask_cache.contains_key(&stroke_key);
            if fill_hit && stroke_hit {
                if want_solid_fill {
                    if let Some(fc) = fill_color {
                        self.composite_cached_svg_mask(&fill_key, origin_x as isize, origin_y as isize, fc, clip);
                    }
                }
                if want_solid_stroke {
                    if let Some(sc) = stroke_color {
                        self.composite_cached_svg_mask(&stroke_key, origin_x as isize, origin_y as isize, sc, clip);
                    }
                }
                return;
            }
        }

        let path = strata_gpu_path::PathBuilder::from_svg(path_data);
        let scale_x = if view_box.0 > 0.0 {
            bounds.width / view_box.0
        } else {
            1.0
        };
        let scale_y = if view_box.1 > 0.0 {
            bounds.height / view_box.1
        } else {
            1.0
        };

        let quads = path.to_quadratics(0.25);
        if quads.is_empty() {
            return;
        }

        let transformed_quads: Vec<strata_gpu_path::QuadraticBezier> = quads
            .into_iter()
            .map(|q| {
                strata_gpu_path::QuadraticBezier::new(
                    strata_gpu_path::Point2D::new(
                        bounds.x + q.p0.x * scale_x,
                        bounds.y + q.p0.y * scale_y,
                    ),
                    strata_gpu_path::Point2D::new(
                        bounds.x + q.p1.x * scale_x,
                        bounds.y + q.p1.y * scale_y,
                    ),
                    strata_gpu_path::Point2D::new(
                        bounds.x + q.p2.x * scale_x,
                        bounds.y + q.p2.y * scale_y,
                    ),
                )
            })
            .collect();

        // Precompute exact transformed path object bounding box for ObjectBoundingBox gradients.
        let path_bbox = Self::curves_bounding_rect(&transformed_quads).unwrap_or(bounds);

        let gpu_fill_rule = match fill_rule {
            strata_layout::FillRule::NonZero => strata_gpu_path::FillRule::NonZero,
            strata_layout::FillRule::EvenOdd => strata_gpu_path::FillRule::EvenOdd,
        };

        if let Some(grad) = fill_gradient {
            if !grad.stops.is_empty() {
                self.rasterize_curves_fill_gradient(
                    &transformed_quads,
                    bounds,
                    path_bbox,
                    scale_x,
                    scale_y,
                    grad,
                    gpu_fill_rule,
                    clip,
                );
            }
        } else if let Some(fc) = fill_color {
            if fc.a() > 0.001 {
                if !self.rasterize_and_cache_svg_mask(
                    fill_key,
                    &transformed_quads,
                    bounds,
                    origin_x,
                    origin_y,
                    fc,
                    gpu_fill_rule,
                    clip,
                ) {
                    self.rasterize_curves_fill(&transformed_quads, bounds, fc, gpu_fill_rule, clip);
                }
            }
        }

        let has_stroke_grad = stroke_gradient.is_some_and(|g| !g.stops.is_empty());
        let has_stroke_solid = stroke_color.is_some_and(|sc| sc.a() > 0.001);
        if (has_stroke_grad || has_stroke_solid) && stroke_width > 0.0 {
            let cap = match stroke_linecap {
                strata_layout::StrokeLineCap::Round => strata_gpu_path::LineCap::Round,
                strata_layout::StrokeLineCap::Square => strata_gpu_path::LineCap::Square,
                _ => strata_gpu_path::LineCap::Butt,
            };
            let join = match stroke_linejoin {
                strata_layout::StrokeLineJoin::Round => strata_gpu_path::LineJoin::Round,
                strata_layout::StrokeLineJoin::Bevel => strata_gpu_path::LineJoin::Bevel,
                _ => strata_gpu_path::LineJoin::Miter,
            };
            let avg_scale = ((scale_x + scale_y) * 0.5).max(0.001);
            let stroke_opts = strata_gpu_path::StrokeOptions {
                width: stroke_width * avg_scale,
                miter_limit: 4.0,
                cap,
                join,
            };
            let inflated = Rect::new(
                bounds.x - stroke_width * avg_scale,
                bounds.y - stroke_width * avg_scale,
                bounds.width + stroke_width * avg_scale * 2.0,
                bounds.height + stroke_width * avg_scale * 2.0,
            );
            let has_dashes = stroke_dasharray.iter().any(|&d| d > 0.0);
            if has_dashes {
                let scaled_dashes: Vec<f32> =
                    stroke_dasharray.iter().map(|&d| d * avg_scale).collect();
                if stroke_gradient.is_none()
                    && transformed_quads.iter().all(is_straight_quadratic)
                {
                    if let Some(sc) = stroke_color {
                        self.rasterize_dashed_straight_stroke(
                            &transformed_quads,
                            &scaled_dashes,
                            stroke_width * avg_scale,
                            cap,
                            sc,
                            clip,
                        );
                    }
                } else {
                    let will_try_cache = stroke_gradient.is_none()
                        && (inflated.width.ceil() as usize) <= SVG_MASK_CACHE_MAX_DIM
                        && (inflated.height.ceil() as usize) <= SVG_MASK_CACHE_MAX_DIM;
                    let mut combined_stroked = Vec::new();
                    for dash_subpath in
                        strata_gpu_path::dash_quadratics(&transformed_quads, &scaled_dashes)
                    {
                        let stroked_quads =
                            strata_gpu_path::expand_stroke_quadratics(&dash_subpath, &stroke_opts);
                        if let Some(grad) = stroke_gradient.filter(|g| !g.stops.is_empty()) {
                            let dash_bbox =
                                Self::curves_bounding_rect(&stroked_quads).unwrap_or(inflated);
                            self.rasterize_curves_fill_gradient(
                                &stroked_quads,
                                dash_bbox,
                                path_bbox,
                                scale_x,
                                scale_y,
                                grad,
                                strata_gpu_path::FillRule::NonZero,
                                clip,
                            );
                        } else if will_try_cache {
                            combined_stroked.extend(stroked_quads);
                        } else if let Some(sc) = stroke_color {
                            let dash_bbox =
                                Self::curves_bounding_rect(&stroked_quads).unwrap_or(inflated);
                            self.rasterize_curves_fill(
                                &stroked_quads,
                                dash_bbox,
                                sc,
                                strata_gpu_path::FillRule::NonZero,
                                clip,
                            );
                        }
                    }
                    if !combined_stroked.is_empty() {
                        if let Some(sc) = stroke_color {
                            if !self.rasterize_and_cache_svg_mask(
                                stroke_key,
                                &combined_stroked,
                                inflated,
                                origin_x,
                                origin_y,
                                sc,
                                strata_gpu_path::FillRule::NonZero,
                                clip,
                            ) {
                                self.rasterize_curves_fill(
                                    &combined_stroked,
                                    inflated,
                                    sc,
                                    strata_gpu_path::FillRule::NonZero,
                                    clip,
                                );
                            }
                        }
                    }
                }
            } else {
                let stroked_quads =
                    strata_gpu_path::expand_stroke_quadratics(&transformed_quads, &stroke_opts);
                if let Some(grad) = stroke_gradient.filter(|g| !g.stops.is_empty()) {
                    self.rasterize_curves_fill_gradient(
                        &stroked_quads,
                        inflated,
                        path_bbox,
                        scale_x,
                        scale_y,
                        grad,
                        strata_gpu_path::FillRule::NonZero,
                        clip,
                    );
                } else if let Some(sc) = stroke_color {
                    if !self.rasterize_and_cache_svg_mask(
                        stroke_key,
                        &stroked_quads,
                        inflated,
                        origin_x,
                        origin_y,
                        sc,
                        strata_gpu_path::FillRule::NonZero,
                        clip,
                    ) {
                        self.rasterize_curves_fill(
                            &stroked_quads,
                            inflated,
                            sc,
                            strata_gpu_path::FillRule::NonZero,
                            clip,
                        );
                    }
                }
            }
        }
    }

    fn composite_cached_svg_mask(
        &mut self,
        key: &SvgMaskCacheKey,
        origin_x: isize,
        origin_y: isize,
        color: Color,
        clip: Option<Rect>,
    ) {
        let Some(mask) = self.svg_mask_cache.get(key) else {
            return;
        };
        let mw = mask.width;
        let mh = mask.height;
        let base_x = origin_x + mask.offset_x as isize;
        let base_y = origin_y + mask.offset_y as isize;
        let cr = color.r();
        let cg = color.g();
        let cb = color.b();
        let ca = color.a();
        let alpha_buf = mask.alpha.clone();
        for my in 0..mh {
            let yi = base_y + my as isize;
            if yi < 0 || yi >= self.height as isize {
                continue;
            }
            let y = yi as usize;
            let row = my * mw;
            for mx in 0..mw {
                let a8 = alpha_buf[row + mx];
                if a8 == 0 {
                    continue;
                }
                let xi = base_x + mx as isize;
                if xi < 0 || xi >= self.width as isize {
                    continue;
                }
                let x = xi as usize;
                if let Some(c) = clip {
                    if !c.contains_point(x as f32 + 0.5, y as f32 + 0.5) {
                        continue;
                    }
                }
                let cov = a8 as f32 / 255.0;
                self.set_pixel(x, y, Color::from_f32(cr, cg, cb, ca * cov));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rasterize_and_cache_svg_mask(
        &mut self,
        key: SvgMaskCacheKey,
        curves: &[strata_gpu_path::QuadraticBezier],
        bounds: Rect,
        origin_x: f32,
        origin_y: f32,
        color: Color,
        fill_rule: strata_gpu_path::FillRule,
        clip: Option<Rect>,
    ) -> bool {
        if curves.is_empty() || color.a() <= 0.001 {
            return true;
        }
        let mut min_x_f = bounds.x;
        let mut min_y_f = bounds.y;
        let mut max_x_f = bounds.max_x();
        let mut max_y_f = bounds.max_y();
        for q in curves {
            let bb = q.bounding_box();
            min_x_f = min_x_f.min(bb.min_x);
            min_y_f = min_y_f.min(bb.min_y);
            max_x_f = max_x_f.max(bb.max_x);
            max_y_f = max_y_f.max(bb.max_y);
        }
        let min_x = min_x_f.floor() as isize;
        let min_y = min_y_f.floor() as isize;
        let max_x = max_x_f.ceil() as isize;
        let max_y = max_y_f.ceil() as isize;
        let mw = (max_x - min_x).max(0) as usize;
        let mh = (max_y - min_y).max(0) as usize;
        if mw == 0 || mh == 0 || mw > SVG_MASK_CACHE_MAX_DIM || mh > SVG_MASK_CACHE_MAX_DIM {
            return false;
        }

        let mut alpha = vec![0u8; mw * mh];
        let sub_offsets = [(0.25f32, 0.25f32), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
        for my in 0..mh {
            let py = (min_y + my as isize) as f32;
            let row = my * mw;
            for mx in 0..mw {
                let px = (min_x + mx as isize) as f32;
                let mut hits = 0u8;
                for (ox, oy) in sub_offsets {
                    let pt = strata_gpu_path::Point2D::new(px + ox, py + oy);
                    if strata_gpu_path::is_point_inside_closed_path_rule(pt, curves, fill_rule) {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    alpha[row + mx] = hits.saturating_mul(64).min(255);
                }
            }
        }
        if self.svg_mask_cache.len() >= SVG_MASK_CACHE_MAX_ENTRIES {
            self.svg_mask_cache.clear();
        }
        self.svg_mask_cache.insert(
            key,
            SvgRasterizedMask {
                offset_x: (min_x - origin_x as isize) as i32,
                offset_y: (min_y - origin_y as isize) as i32,
                width: mw,
                height: mh,
                alpha,
            },
        );
        self.composite_cached_svg_mask(&key, origin_x as isize, origin_y as isize, color, clip);
        true
    }

    /// Renders a GPU vector path with fill and stroke.
    pub fn draw_gpu_path(
        &mut self,
        bounds: Rect,
        path: &strata_gpu_path::Path,
        stroke: Option<strata_gpu_path::StrokeOptions>,
        fill_color: Option<Color>,
        stroke_color: Option<Color>,
        transform: Option<strata_primitives::geom::Matrix4x4>,
        clip: Option<Rect>,
    ) {
        let quads = path.to_quadratics(0.25);
        if quads.is_empty() {
            return;
        }

        let transformed_quads: Vec<strata_gpu_path::QuadraticBezier> = quads
            .into_iter()
            .map(|q| {
                let p0 = if let Some(ref m) = transform {
                    let (tx, ty) = m.transform_point(q.p0.x, q.p0.y);
                    strata_gpu_path::Point2D::new(bounds.x + tx, bounds.y + ty)
                } else {
                    strata_gpu_path::Point2D::new(bounds.x + q.p0.x, bounds.y + q.p0.y)
                };
                let p1 = if let Some(ref m) = transform {
                    let (tx, ty) = m.transform_point(q.p1.x, q.p1.y);
                    strata_gpu_path::Point2D::new(bounds.x + tx, bounds.y + ty)
                } else {
                    strata_gpu_path::Point2D::new(bounds.x + q.p1.x, bounds.y + q.p1.y)
                };
                let p2 = if let Some(ref m) = transform {
                    let (tx, ty) = m.transform_point(q.p2.x, q.p2.y);
                    strata_gpu_path::Point2D::new(bounds.x + tx, bounds.y + ty)
                } else {
                    strata_gpu_path::Point2D::new(bounds.x + q.p2.x, bounds.y + q.p2.y)
                };
                strata_gpu_path::QuadraticBezier::new(p0, p1, p2)
            })
            .collect();

        let path_fill_rule = path.fill_rule.unwrap_or(strata_gpu_path::FillRule::NonZero);
        if let Some(fc) = fill_color {
            if fc.a() > 0.001 {
                self.rasterize_curves_fill(&transformed_quads, bounds, fc, path_fill_rule, clip);
            }
        }

        if let Some(sc) = stroke_color {
            if sc.a() > 0.001 {
                let opts = stroke.unwrap_or_else(|| strata_gpu_path::StrokeOptions::new(1.0));
                let stroked_quads =
                    strata_gpu_path::expand_stroke_quadratics(&transformed_quads, &opts);
                let inflated = Rect::new(
                    bounds.x - opts.width,
                    bounds.y - opts.width,
                    bounds.width + opts.width * 2.0,
                    bounds.height + opts.width * 2.0,
                );
                self.rasterize_curves_fill(
                    &stroked_quads,
                    inflated,
                    sc,
                    strata_gpu_path::FillRule::NonZero,
                    clip,
                );
            }
        }
    }

    fn rasterize_dashed_straight_stroke(
        &mut self,
        quads: &[strata_gpu_path::QuadraticBezier],
        dasharray: &[f32],
        stroke_width: f32,
        cap: strata_gpu_path::LineCap,
        color: Color,
        clip: Option<Rect>,
    ) {
        if quads.is_empty() || stroke_width <= 0.0 || color.a() <= 0.001 {
            return;
        }
        let mut pattern: Vec<f32> = dasharray
            .iter()
            .copied()
            .filter(|&d| d >= 0.0 && d.is_finite())
            .collect();
        let raw_period: f32 = pattern.iter().copied().sum();
        if pattern.is_empty() || raw_period <= 1e-4 {
            return;
        }
        if pattern.len() % 2 == 1 {
            let copy = pattern.clone();
            pattern.extend(copy);
        }

        let half_w = stroke_width * 0.5;
        let mut dash_idx = 0usize;
        let mut dash_remaining = pattern[0];
        let mut is_draw = true;
        let mut prev_end: Option<strata_gpu_path::Point2D> = None;

        for q in quads {
            if let Some(pe) = prev_end {
                if pe.distance_squared(q.p0) > 1e-3 {
                    dash_idx = 0;
                    dash_remaining = pattern[0];
                    is_draw = true;
                }
            }
            prev_end = Some(q.p2);

            let dx = q.p2.x - q.p0.x;
            let dy = q.p2.y - q.p0.y;
            let seg_len = dx.hypot(dy);
            if seg_len <= 1e-4 {
                continue;
            }
            let inv_len = 1.0 / seg_len;
            let mut dist = 0.0f32;
            while dist < seg_len - 1e-4 {
                if dash_remaining <= 1e-4 {
                    dash_idx = (dash_idx + 1) % pattern.len();
                    dash_remaining = pattern[dash_idx];
                    is_draw = dash_idx.is_multiple_of(2);
                    if dash_remaining <= 1e-4 {
                        break;
                    }
                }
                let take = (seg_len - dist).min(dash_remaining);
                let d_end = (dist + take).min(seg_len);
                if is_draw && d_end > dist + 1e-4 {
                    let t0 = dist * inv_len;
                    let t1 = d_end * inv_len;
                    let ax = q.p0.x + dx * t0;
                    let ay = q.p0.y + dy * t0;
                    let bx = q.p0.x + dx * t1;
                    let by = q.p0.y + dy * t1;
                    self.rasterize_stroke_segment_aa(ax, ay, bx, by, half_w, cap, color, clip);
                }
                dist = d_end;
                dash_remaining -= take;
                if dash_remaining <= 1e-4 {
                    dash_idx = (dash_idx + 1) % pattern.len();
                    dash_remaining = pattern[dash_idx];
                    is_draw = dash_idx.is_multiple_of(2);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rasterize_stroke_segment_aa(
        &mut self,
        ax: f32,
        ay: f32,
        bx: f32,
        by: f32,
        half_w: f32,
        cap: strata_gpu_path::LineCap,
        color: Color,
        clip: Option<Rect>,
    ) {
        let pad_cap = if matches!(cap, strata_gpu_path::LineCap::Butt) {
            0.0
        } else {
            half_w
        };
        let is_horiz = (ay - by).abs() <= 1e-3;
        let is_vert = (ax - bx).abs() <= 1e-3;
        if (is_horiz || is_vert) && !matches!(cap, strata_gpu_path::LineCap::Round) {
            let (rx0, ry0, rx1, ry1) = if is_horiz {
                (
                    ax.min(bx) - pad_cap,
                    (ay + by) * 0.5 - half_w,
                    ax.max(bx) + pad_cap,
                    (ay + by) * 0.5 + half_w,
                )
            } else {
                (
                    (ax + bx) * 0.5 - half_w,
                    ay.min(by) - pad_cap,
                    (ax + bx) * 0.5 + half_w,
                    ay.max(by) + pad_cap,
                )
            };
            let bounds = Rect::new(rx0, ry0, rx1 - rx0, ry1 - ry0);
            let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);
            let base_a = color.a();
            for y in min_y..max_y {
                let py = y as f32 + 0.5;
                let cy = (py - ry0).min(ry1 - py).min(0.5).max(-0.5) + 0.5;
                if cy <= 0.0 {
                    continue;
                }
                for x in min_x..max_x {
                    let px = x as f32 + 0.5;
                    let cx = (px - rx0).min(rx1 - px).min(0.5).max(-0.5) + 0.5;
                    let cov = (cx * cy).clamp(0.0, 1.0);
                    if cov > 0.001 {
                        self.set_pixel(
                            x,
                            y,
                            Color::from_f32(color.r(), color.g(), color.b(), base_a * cov),
                        );
                    }
                }
            }
            return;
        }

        let dx = bx - ax;
        let dy = by - ay;
        let len_sq = dx * dx + dy * dy;
        let pad = half_w + 1.0;
        let bounds = Rect::new(
            ax.min(bx) - pad,
            ay.min(by) - pad,
            (ax.max(bx) - ax.min(bx)) + pad * 2.0,
            (ay.max(by) - ay.min(by)) + pad * 2.0,
        );
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);
        let seg_len = len_sq.sqrt().max(1e-6);
        let tx = dx / seg_len;
        let ty = dy / seg_len;
        let base_a = color.a();
        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let rx = px - ax;
                let ry = py - ay;
                let along = rx * tx + ry * ty;
                let perp = (rx * -ty + ry * tx).abs();
                let dist = match cap {
                    strata_gpu_path::LineCap::Round => {
                        let clamped = along.clamp(0.0, seg_len);
                        let qx = ax + tx * clamped;
                        let qy = ay + ty * clamped;
                        (px - qx).hypot(py - qy) - half_w
                    }
                    strata_gpu_path::LineCap::Square => {
                        let dx_cap = (-along - half_w).max(along - seg_len - half_w);
                        let dy_cap = perp - half_w;
                        dx_cap.max(0.0).hypot(dy_cap.max(0.0)) + dx_cap.max(dy_cap).min(0.0)
                    }
                    strata_gpu_path::LineCap::Butt => {
                        let dx_cap = (-along).max(along - seg_len);
                        let dy_cap = perp - half_w;
                        dx_cap.max(0.0).hypot(dy_cap.max(0.0)) + dx_cap.max(dy_cap).min(0.0)
                    }
                };
                let cov = sdf_coverage(dist);
                if cov > 0.001 {
                    self.set_pixel(
                        x,
                        y,
                        Color::from_f32(color.r(), color.g(), color.b(), base_a * cov),
                    );
                }
            }
        }
    }

    fn rasterize_curves_fill(
        &mut self,
        curves: &[strata_gpu_path::QuadraticBezier],
        bounds: Rect,
        color: Color,
        fill_rule: strata_gpu_path::FillRule,
        clip: Option<Rect>,
    ) {
        if curves.is_empty() || color.a() <= 0.001 {
            return;
        }

        let mut min_x_f = bounds.x;
        let mut min_y_f = bounds.y;
        let mut max_x_f = bounds.max_x();
        let mut max_y_f = bounds.max_y();

        let mut curve_bboxes = Vec::with_capacity(curves.len());
        for q in curves {
            let bb = q.bounding_box();
            min_x_f = min_x_f.min(bb.min_x);
            min_y_f = min_y_f.min(bb.min_y);
            max_x_f = max_x_f.max(bb.max_x);
            max_y_f = max_y_f.max(bb.max_y);
            curve_bboxes.push((bb.min_y, bb.max_y, bb.max_x, *q));
        }

        let effective_bounds = Rect::new(min_x_f, min_y_f, max_x_f - min_x_f, max_y_f - min_y_f);
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(effective_bounds, clip);
        let min_x_f_clamped = min_x as f32;
        let sub_offsets = [(0.25f32, 0.25f32), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
        let mut active_curves: Vec<strata_gpu_path::QuadraticBezier> = Vec::new();

        for y in min_y..max_y {
            let py = y as f32;
            let py_hi = py + 1.0;
            active_curves.clear();
            for &(c_min_y, c_max_y, c_max_x, q) in &curve_bboxes {
                if c_max_y >= py && c_min_y <= py_hi && c_max_x >= min_x_f_clamped {
                    active_curves.push(q);
                }
            }
            if active_curves.is_empty() {
                continue;
            }
            for x in min_x..max_x {
                let px = x as f32;
                let mut hits = 0;
                for (ox, oy) in sub_offsets {
                    let pt = strata_gpu_path::Point2D::new(px + ox, py + oy);
                    if strata_gpu_path::is_point_inside_closed_path_rule(
                        pt,
                        &active_curves,
                        fill_rule,
                    ) {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    let cov = hits as f32 / 4.0;
                    let blended = Color::from_f32(color.r(), color.g(), color.b(), color.a() * cov);
                    self.set_pixel(x, y, blended);
                }
            }
        }
    }

    fn curves_bounding_rect(curves: &[strata_gpu_path::QuadraticBezier]) -> Option<Rect> {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for q in curves {
            let bb = q.bounding_box();
            min_x = min_x.min(bb.min_x);
            min_y = min_y.min(bb.min_y);
            max_x = max_x.max(bb.max_x);
            max_y = max_y.max(bb.max_y);
        }
        if min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite() {
            Some(Rect::new(
                min_x,
                min_y,
                (max_x - min_x).max(0.0),
                (max_y - min_y).max(0.0),
            ))
        } else {
            None
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rasterize_curves_fill_gradient(
        &mut self,
        curves: &[strata_gpu_path::QuadraticBezier],
        bounds: Rect,
        object_bbox: Rect,
        scale_x: f32,
        scale_y: f32,
        gradient: &strata_layout::SvgLinearGradient,
        fill_rule: strata_gpu_path::FillRule,
        clip: Option<Rect>,
    ) {
        if curves.is_empty() || gradient.stops.is_empty() {
            return;
        }

        let mut min_x_f = bounds.x;
        let mut min_y_f = bounds.y;
        let mut max_x_f = bounds.max_x();
        let mut max_y_f = bounds.max_y();

        for q in curves {
            let bb = q.bounding_box();
            min_x_f = min_x_f.min(bb.min_x);
            min_y_f = min_y_f.min(bb.min_y);
            max_x_f = max_x_f.max(bb.max_x);
            max_y_f = max_y_f.max(bb.max_y);
        }

        let effective_bounds = Rect::new(min_x_f, min_y_f, max_x_f - min_x_f, max_y_f - min_y_f);
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(effective_bounds, clip);

        let (gx1, gy1, gx2, gy2) = match gradient.units {
            strata_layout::SvgGradientUnits::ObjectBoundingBox => {
                let bw = object_bbox.width.max(1e-6);
                let bh = object_bbox.height.max(1e-6);
                (
                    object_bbox.x + gradient.x1 * bw,
                    object_bbox.y + gradient.y1 * bh,
                    object_bbox.x + gradient.x2 * bw,
                    object_bbox.y + gradient.y2 * bh,
                )
            }
            strata_layout::SvgGradientUnits::UserSpaceOnUse => (
                bounds.x + gradient.x1 * scale_x,
                bounds.y + gradient.y1 * scale_y,
                bounds.x + gradient.x2 * scale_x,
                bounds.y + gradient.y2 * scale_y,
            ),
        };
        let dx = gx2 - gx1;
        let dy = gy2 - gy1;
        let len_sq = dx * dx + dy * dy;

        for y in min_y..max_y {
            let py = y as f32;
            for x in min_x..max_x {
                let px = x as f32;
                let mut hits = 0;
                let sub_offsets = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
                for (ox, oy) in sub_offsets {
                    let pt = strata_gpu_path::Point2D::new(px + ox, py + oy);
                    if strata_gpu_path::is_point_inside_closed_path_rule(pt, curves, fill_rule) {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    let cov = hits as f32 / 4.0;
                    let t = if len_sq > 1e-8 {
                        ((px + 0.5 - gx1) * dx + (py + 0.5 - gy1) * dy) / len_sq
                    } else {
                        0.0
                    };
                    let color = gradient.sample(t);
                    let out_a = color.a() * cov;
                    if out_a > 0.001 {
                        self.set_pixel(x, y, Color::from_f32(color.r(), color.g(), color.b(), out_a));
                    }
                }
            }
        }
    }

    /// Pushes an arbitrary geometric clip mask.
    pub fn push_clip_path(&mut self, bounds: Rect, clip_path: &ClipPath) {
        let mut mask = vec![0u8; self.width * self.height];

        match clip_path {
            ClipPath::None => {
                mask.fill(255);
            }
            ClipPath::Circle {
                radius,
                center_x,
                center_y,
            } => {
                let cx = bounds.x + center_x;
                let cy = bounds.y + center_y;
                let r = *radius;
                for y in 0..self.height {
                    let py = y as f32 + 0.5 - cy;
                    for x in 0..self.width {
                        let px = x as f32 + 0.5 - cx;
                        let d = (px * px + py * py).sqrt() - r;
                        let cov = sdf_coverage(d);
                        mask[y * self.width + x] = (cov * 255.0).round() as u8;
                    }
                }
            }
            ClipPath::Ellipse {
                radius_x,
                radius_y,
                center_x,
                center_y,
            } => {
                let cx = bounds.x + center_x;
                let cy = bounds.y + center_y;
                let rx = (*radius_x).max(1e-4);
                let ry = (*radius_y).max(1e-4);
                for y in 0..self.height {
                    let py = (y as f32 + 0.5 - cy) / ry;
                    for x in 0..self.width {
                        let px = (x as f32 + 0.5 - cx) / rx;
                        let d = (px * px + py * py).sqrt() - 1.0;
                        let cov = (0.5 - d * rx.min(ry)).clamp(0.0, 1.0);
                        mask[y * self.width + x] = (cov * 255.0).round() as u8;
                    }
                }
            }
            ClipPath::Inset {
                top,
                right,
                bottom,
                left,
                border_radius,
            } => {
                let ix = bounds.x + left;
                let iy = bounds.y + top;
                let iw = (bounds.width - left - right).max(0.0);
                let ih = (bounds.height - top - bottom).max(0.0);
                let half_w = iw * 0.5;
                let half_h = ih * 0.5;
                let cx = ix + half_w;
                let cy = iy + half_h;
                for y in 0..self.height {
                    let py = y as f32 + 0.5 - cy;
                    for x in 0..self.width {
                        let px = x as f32 + 0.5 - cx;
                        let d = sd_rounded_rect(px, py, half_w, half_h, *border_radius);
                        let cov = sdf_coverage(d);
                        mask[y * self.width + x] = (cov * 255.0).round() as u8;
                    }
                }
            }
            ClipPath::Polygon(pts) => {
                if pts.len() >= 3 {
                    let poly_pts: Vec<(f32, f32)> = pts
                        .iter()
                        .map(|p| (bounds.x + p.x, bounds.y + p.y))
                        .collect();
                    for y in 0..self.height {
                        let py = y as f32 + 0.5;
                        for x in 0..self.width {
                            let px = x as f32 + 0.5;
                            let mut inside = false;
                            let n = poly_pts.len();
                            let mut j = n - 1;
                            for i in 0..n {
                                let (xi, yi) = poly_pts[i];
                                let (xj, yj) = poly_pts[j];
                                if ((yi > py) != (yj > py))
                                    && (px < (xj - xi) * (py - yi) / (yj - yi) + xi)
                                {
                                    inside = !inside;
                                }
                                j = i;
                            }
                            if inside {
                                mask[y * self.width + x] = 255;
                            }
                        }
                    }
                }
            }
            ClipPath::Path(svg_data) => {
                let path = strata_gpu_path::PathBuilder::from_svg(svg_data);
                let curves = path.to_quadratics(0.2);
                let offset_curves: Vec<strata_gpu_path::QuadraticBezier> = curves
                    .into_iter()
                    .map(|q| {
                        strata_gpu_path::QuadraticBezier::new(
                            strata_gpu_path::Point2D::new(q.p0.x + bounds.x, q.p0.y + bounds.y),
                            strata_gpu_path::Point2D::new(q.p1.x + bounds.x, q.p1.y + bounds.y),
                            strata_gpu_path::Point2D::new(q.p2.x + bounds.x, q.p2.y + bounds.y),
                        )
                    })
                    .collect();

                for y in 0..self.height {
                    let py = y as f32 + 0.5;
                    for x in 0..self.width {
                        let pt = strata_gpu_path::Point2D::new(x as f32 + 0.5, py);
                        if strata_gpu_path::is_point_inside_closed_path(pt, &offset_curves) {
                            mask[y * self.width + x] = 255;
                        }
                    }
                }
            }
        }

        if let Some(parent) = self.clip_mask_stack.last() {
            for i in 0..mask.len() {
                mask[i] = ((mask[i] as u16 * parent[i] as u16) / 255) as u8;
            }
        }

        self.clip_mask_stack.push(mask);
    }

    /// Pops the active geometric clip mask.
    pub fn pop_clip_path(&mut self) {
        self.clip_mask_stack.pop();
    }
}
