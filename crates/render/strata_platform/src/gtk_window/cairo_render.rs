use super::*;

pub(super) fn render_display_list_to_cairo_impl(
    cr: &cairo::Context,
    list: &DisplayList,
    punch_viewport_hole: bool,
) {
    render_display_list_to_cairo_with_dirty_tiles(cr, list, punch_viewport_hole, None);
}

pub(super) fn render_display_list_to_cairo_with_dirty_tiles(
    cr: &cairo::Context,
    list: &DisplayList,
    punch_viewport_hole: bool,
    dirty_tiles: Option<(&[u64], usize, usize)>,
) {
    let perf_start = std::time::Instant::now();
    let mut current_clip = cr
        .clip_extents()
        .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
    let mut operator_stack: Vec<cairo::Operator> = Vec::new();
    let mut opacity_stack: Vec<Option<f64>> = Vec::new();
    let mut isolation_stack: Vec<Option<bool>> = Vec::new();
    let mut filter_stack: Vec<bool> = Vec::new();
    let mut filter_pad_stack: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mut transform_stack: Vec<strata_primitives::geom::Matrix4x4> =
        vec![strata_primitives::geom::Matrix4x4::identity()];
    let mut shared_layout: Option<pango::Layout> = None;
    let cmds = list.commands();

    for (cmd_idx, cmd) in cmds.iter().enumerate() {
        if !cmd.is_clip() && !cmd.is_state_command() {
            let (cx1, cy1, cx2, cy2) = current_clip;
            if let Some((mut bx1, mut by1, mut bx2, mut by2)) = command_paint_rect(cmd) {
                if !filter_pad_stack.is_empty() {
                    let (mut pl, mut pt, mut pr, mut pb) = (0.0, 0.0, 0.0, 0.0);
                    for &(fl, ft, fr, fb) in &filter_pad_stack {
                        pl += fl;
                        pt += ft;
                        pr += fr;
                        pb += fb;
                    }
                    bx1 -= pl;
                    by1 -= pt;
                    bx2 += pr;
                    by2 += pb;
                }
                if bx2 < cx1 || bx1 > cx2 || by2 < cy1 || by1 > cy2 {
                    continue;
                }
                if let Some((bits, cols, rows)) = dirty_tiles {
                    let (sx1, sy1, sx2, sy2) = if transform_stack.len() > 1 {
                        transform_paint_rect(transform_stack.last().unwrap(), bx1, by1, bx2, by2)
                    } else {
                        (bx1, by1, bx2, by2)
                    };
                    if !rect_overlaps_dirty_tiles(sx1, sy1, sx2, sy2, bits, cols, rows) {
                        continue;
                    }
                }
            }
        }
        match cmd {
            DrawCommand::DrawRect { bounds, color } => {
                cr.set_source_rgba(
                    color.r() as f64,
                    color.g() as f64,
                    color.b() as f64,
                    color.a() as f64,
                );
                cr.rectangle(
                    bounds.x as f64,
                    bounds.y as f64,
                    bounds.width as f64,
                    bounds.height as f64,
                );
                let _ = cr.fill();
            }
            DrawCommand::DrawRoundedRect {
                bounds,
                color,
                border_radius,
                border_width,
                border_color,
            } => {
                cairo_rounded_rect_radii(
                    cr,
                    bounds.x as f64,
                    bounds.y as f64,
                    bounds.width as f64,
                    bounds.height as f64,
                    *border_radius,
                );
                cr.set_source_rgba(
                    color.r() as f64,
                    color.g() as f64,
                    color.b() as f64,
                    color.a() as f64,
                );
                let _ = cr.fill();

                if let Some(bc) = border_color {
                    let w = border_width.top as f64;
                    if w > 0.0 {
                        let half_w = w / 2.0;
                        let r = inset_border_radius(*border_radius, half_w as f32);
                        cairo_rounded_rect_radii(
                            cr,
                            bounds.x as f64 + half_w,
                            bounds.y as f64 + half_w,
                            bounds.width as f64 - w,
                            bounds.height as f64 - w,
                            r,
                        );
                        cr.set_source_rgba(
                            bc.r() as f64,
                            bc.g() as f64,
                            bc.b() as f64,
                            bc.a() as f64,
                        );
                        cr.set_line_width(w);
                        let _ = cr.stroke();
                    }
                }
            }
            DrawCommand::DrawShadow {
                bounds,
                shadow,
                border_radius,
            } => {
                cairo_draw_shadow(cr, bounds, shadow, *border_radius);
            }
            DrawCommand::DrawInsetShadow {
                bounds,
                shadow,
                border_radius,
            } => {
                cairo_draw_inset_shadow(cr, bounds, shadow, *border_radius);
            }
            DrawCommand::DrawLinearGradient {
                bounds,
                angle_deg,
                stops,
                border_radius,
            } => {
                cairo_draw_linear_gradient(cr, bounds, *angle_deg, stops, *border_radius);
            }
            DrawCommand::DrawRadialGradient {
                bounds,
                center,
                stops,
                border_radius,
            } => {
                cairo_draw_radial_gradient(cr, bounds, *center, stops, *border_radius);
            }
            DrawCommand::PushBackdropFilter {
                bounds,
                radius,
                filter,
            } => {
                if !punch_viewport_hole {
                    let should_run = match dirty_tiles {
                        Some((bits, cols, rows)) => {
                            let (sx1, sy1, sx2, sy2) = if transform_stack.len() > 1 {
                                transform_paint_rect(
                                    transform_stack.last().unwrap(),
                                    bounds.x as f64,
                                    bounds.y as f64,
                                    (bounds.x + bounds.width) as f64,
                                    (bounds.y + bounds.height) as f64,
                                )
                            } else {
                                (
                                    bounds.x as f64,
                                    bounds.y as f64,
                                    (bounds.x + bounds.width) as f64,
                                    (bounds.y + bounds.height) as f64,
                                )
                            };
                            rect_overlaps_dirty_tiles(sx1, sy1, sx2, sy2, bits, cols, rows)
                        }
                        None => true,
                    };
                    if should_run {
                        cairo_apply_backdrop_filter(cr, bounds, *radius, filter);
                    }
                }
            }
            DrawCommand::PopBackdropFilter => {}
            DrawCommand::DrawBorder {
                bounds,
                widths,
                color,
                border_radius,
                style,
            } => {
                cr.set_source_rgba(
                    color.r() as f64,
                    color.g() as f64,
                    color.b() as f64,
                    color.a() as f64,
                );

                let is_uniform = (widths.top - widths.bottom).abs() < 1e-4
                    && (widths.top - widths.left).abs() < 1e-4
                    && (widths.top - widths.right).abs() < 1e-4;

                if is_uniform && widths.top > 0.0 {
                    stroke_uniform_border(
                        cr,
                        bounds.x as f64,
                        bounds.y as f64,
                        bounds.width as f64,
                        bounds.height as f64,
                        *border_radius,
                        widths.top as f64,
                        *style,
                    );
                } else {
                    if widths.top > 0.0 {
                        stroke_border_side(
                            cr,
                            *style,
                            widths.top as f64,
                            bounds.x as f64,
                            bounds.y as f64 + widths.top as f64 / 2.0,
                            (bounds.x + bounds.width) as f64,
                            bounds.y as f64 + widths.top as f64 / 2.0,
                        );
                    }
                    if widths.bottom > 0.0 {
                        stroke_border_side(
                            cr,
                            *style,
                            widths.bottom as f64,
                            bounds.x as f64,
                            (bounds.y + bounds.height) as f64 - widths.bottom as f64 / 2.0,
                            (bounds.x + bounds.width) as f64,
                            (bounds.y + bounds.height) as f64 - widths.bottom as f64 / 2.0,
                        );
                    }
                    if widths.left > 0.0 {
                        stroke_border_side(
                            cr,
                            *style,
                            widths.left as f64,
                            bounds.x as f64 + widths.left as f64 / 2.0,
                            bounds.y as f64,
                            bounds.x as f64 + widths.left as f64 / 2.0,
                            (bounds.y + bounds.height) as f64,
                        );
                    }
                    if widths.right > 0.0 {
                        stroke_border_side(
                            cr,
                            *style,
                            widths.right as f64,
                            (bounds.x + bounds.width) as f64 - widths.right as f64 / 2.0,
                            bounds.y as f64,
                            (bounds.x + bounds.width) as f64 - widths.right as f64 / 2.0,
                            (bounds.y + bounds.height) as f64,
                        );
                    }
                }
            }
            DrawCommand::DrawText {
                origin,
                bounds_width,
                bounds_height,
                text_align,
                text,
                font_size,
                line_height,
                font_weight,
                color,
                is_monospace,
                font_family,
            } => {
                let layout = shared_layout.get_or_insert_with(|| create_parity_layout(cr));
                layout.set_width(-1);
                layout.set_wrap(pango::WrapMode::Word);
                layout.set_alignment(pango::Alignment::Left);
                layout.set_justify(false);
                layout.set_spacing(0);
                let mut font_desc = pango::FontDescription::new();
                let family = resolved_font_family(*font_family, *is_monospace);
                font_desc.set_family(&family);
                font_desc.set_absolute_size(*font_size as f64 * pango::SCALE as f64);
                font_desc.set_weight(pango_weight(*font_weight));
                layout.set_font_description(Some(&font_desc));
                layout.set_text(text);

                if let Some(w) = bounds_width {
                    let (unwrapped_w, _) = layout.size();
                    let unwrapped_px = unwrapped_w as f32 / pango::SCALE as f32;
                    if *w > 0.0 && unwrapped_px > *w {
                        layout.set_width((*w * pango::SCALE as f32) as i32);
                        layout.set_wrap(pango::WrapMode::WordChar);
                    } else if *w > 0.0 && *text_align != strata_style::TextAlign::Left {
                        layout.set_width((*w * pango::SCALE as f32) as i32);
                    }
                    match text_align {
                        strata_style::TextAlign::Left => {
                            layout.set_alignment(pango::Alignment::Left)
                        }
                        strata_style::TextAlign::Center => {
                            layout.set_alignment(pango::Alignment::Center)
                        }
                        strata_style::TextAlign::Right => {
                            layout.set_alignment(pango::Alignment::Right)
                        }
                        strata_style::TextAlign::Justify => layout.set_justify(true),
                    }
                }

                // Apply CSS `line-height` inter-line spacing so painted line baselines match
                // `effective_draw_text_line_height(font_size, line_height)` (used by caret,
                // selection, and click hit-testing) with zero vertical drift.
                let target_line_step = strata_render::compositor::effective_draw_text_line_height(
                    *font_size,
                    *line_height,
                ) as f64;
                let natural_line_h_px = layout
                    .line_readonly(0)
                    .map(|line| {
                        let (_, logical) = line.extents();
                        logical.height() as f64 / pango::SCALE as f64
                    })
                    .filter(|h| h.is_finite() && *h > 0.5)
                    .unwrap_or((*font_size as f64) * 1.2);
                let extra_spacing_px =
                    (target_line_step - natural_line_h_px).max(-natural_line_h_px * 0.35);
                if extra_spacing_px.abs() > 0.01 {
                    layout.set_spacing((extra_spacing_px * pango::SCALE as f64).round() as i32);
                }

                cr.set_source_rgba(
                    color.r() as f64,
                    color.g() as f64,
                    color.b() as f64,
                    color.a() as f64,
                );
                let (_, pango_h) = layout.size();
                let pango_h_px = pango_h as f64 / pango::SCALE as f64;
                let vert_offset = if let Some(bh) = bounds_height {
                    let target_h = (*bh as f64).max(target_line_step);
                    ((target_h - pango_h_px) * 0.5).max(0.0)
                } else {
                    // Top-aligned multiline text (e.g. `<textarea>`): apply CSS half-leading so
                    // line `i` occupies `[i * target_line_step, (i + 1) * target_line_step]`.
                    ((target_line_step - natural_line_h_px) * 0.5).max(0.0)
                };
                cr.move_to(origin.0 as f64, origin.1 as f64 + vert_offset);
                pangocairo::functions::show_layout(cr, layout);
            }
            DrawCommand::DrawTextFragments { fragments } => {
                let clip_opt = cr.clip_extents().ok();
                let layout = shared_layout.get_or_insert_with(|| create_parity_layout(cr));
                layout.set_width(-1);
                layout.set_wrap(pango::WrapMode::Word);
                layout.set_alignment(pango::Alignment::Left);
                layout.set_justify(false);
                layout.set_spacing(0);
                for frag in fragments {
                    if frag.text.is_empty() && frag.style.background_color.is_none() {
                        continue;
                    }

                    let fx1 = (frag.bounds.x - 12.0) as f64;
                    let fy1 = (frag.bounds.y - 12.0) as f64;
                    let fx2 = (frag.bounds.x + frag.bounds.width + 12.0) as f64;
                    let fy2 = (frag.bounds.y + frag.bounds.height + 12.0) as f64;
                    if let Some((cx1, cy1, cx2, cy2)) = clip_opt {
                        if fx2 < cx1 || fx1 > cx2 || fy2 < cy1 || fy1 > cy2 {
                            continue;
                        }
                    }
                    if let Some((bits, cols, rows)) = dirty_tiles {
                        let (sx1, sy1, sx2, sy2) = if transform_stack.len() > 1 {
                            transform_paint_rect(
                                transform_stack.last().unwrap(),
                                fx1,
                                fy1,
                                fx2,
                                fy2,
                            )
                        } else {
                            (fx1, fy1, fx2, fy2)
                        };
                        if !rect_overlaps_dirty_tiles(sx1, sy1, sx2, sy2, bits, cols, rows) {
                            continue;
                        }
                    }

                    // 1. Span background rectangle (e.g. <code> badge)
                    if let Some(bg_color) = frag.style.background_color {
                        cr.set_source_rgba(
                            bg_color.r() as f64,
                            bg_color.g() as f64,
                            bg_color.b() as f64,
                            bg_color.a() as f64,
                        );
                        let bg_x = frag.bounds.x as f64 - 2.0;
                        let bg_y = frag.bounds.y as f64 - 1.0;
                        let bg_w = frag.bounds.width as f64 + 4.0;
                        let bg_h = frag.bounds.height as f64 + 2.0;
                        cairo_rounded_rect(cr, bg_x, bg_y, bg_w, bg_h, 3.0);
                        let _ = cr.fill();
                    }

                    // 2. Fragment text rendering with exact font weight and style
                    if !frag.text.is_empty() {
                        let mut font_desc = pango::FontDescription::new();
                        let family =
                            resolved_font_family(frag.font_family, frag.style.is_monospace);
                        font_desc.set_family(&family);
                        font_desc
                            .set_absolute_size(frag.style.font_size as f64 * pango::SCALE as f64);

                        font_desc.set_weight(pango_weight(frag.style.font_weight));

                        if frag.style.font_style == FontStyle::Italic {
                            font_desc.set_style(pango::Style::Italic);
                        } else if frag.style.font_style == FontStyle::Oblique {
                            font_desc.set_style(pango::Style::Oblique);
                        }

                        layout.set_font_description(Some(&font_desc));
                        layout.set_text(&frag.text);

                        cr.set_source_rgba(
                            frag.style.color.r() as f64,
                            frag.style.color.g() as f64,
                            frag.style.color.b() as f64,
                            frag.style.color.a() as f64,
                        );

                        cr.move_to(frag.bounds.x as f64, frag.bounds.y as f64);
                        pangocairo::functions::show_layout(cr, layout);

                        // 3. Text decorations (Underline, LineThrough)
                        let pango_baseline = {
                            let bl = layout.baseline() as f64 / pango::SCALE as f64;
                            if bl > 0.0 {
                                bl
                            } else {
                                frag.style.font_size as f64 * 0.82
                            }
                        };
                        match frag.style.text_decoration {
                            TextDecoration::Underline => {
                                cr.set_line_width(1.0);
                                let underline_y =
                                    (frag.bounds.y as f64 + pango_baseline + 1.5).round();
                                cr.move_to(frag.bounds.x as f64, underline_y);
                                cr.line_to((frag.bounds.x + frag.bounds.width) as f64, underline_y);
                                let _ = cr.stroke();
                            }
                            TextDecoration::LineThrough => {
                                cr.set_line_width(1.0);
                                let strike_y = (frag.bounds.y as f64 + pango_baseline
                                    - (frag.style.font_size as f64 * 0.28))
                                    .round();
                                cr.move_to(frag.bounds.x as f64, strike_y);
                                cr.line_to((frag.bounds.x + frag.bounds.width) as f64, strike_y);
                                let _ = cr.stroke();
                            }
                            _ => {}
                        }
                    }
                }
            }
            DrawCommand::DrawCanvas2D { bounds, commands } => {
                if bounds.width > 0.0 && bounds.height > 0.0 && !commands.is_empty() {
                    let _ = cr.save();
                    cr.rectangle(
                        bounds.x as f64,
                        bounds.y as f64,
                        bounds.width as f64,
                        bounds.height as f64,
                    );
                    cr.clip();
                    cr.translate(bounds.x as f64, bounds.y as f64);
                    cr.set_dash(&[], 0.0);
                    cr.set_line_cap(cairo::LineCap::Butt);
                    cr.set_line_join(cairo::LineJoin::Miter);
                    let mut save_depth = 0usize;

                    let emit_canvas_verbs =
                        |cr: &cairo::Context, verbs: &[strata_render::canvas2d::CanvasPathVerb]| {
                            cr.new_path();
                            let mut cur = (0.0_f64, 0.0_f64);
                            let mut start = (0.0_f64, 0.0_f64);
                            for v in verbs {
                                match *v {
                                    strata_render::canvas2d::CanvasPathVerb::MoveTo(x, y) => {
                                        cur = (x as f64, y as f64);
                                        start = cur;
                                        cr.move_to(cur.0, cur.1);
                                    }
                                    strata_render::canvas2d::CanvasPathVerb::LineTo(x, y) => {
                                        cur = (x as f64, y as f64);
                                        cr.line_to(cur.0, cur.1);
                                    }
                                    strata_render::canvas2d::CanvasPathVerb::QuadraticCurveTo {
                                        cpx,
                                        cpy,
                                        x,
                                        y,
                                    } => {
                                        // Exact degree elevation from quadratic (cur, cp, p2) to cubic
                                        let qx = cpx as f64;
                                        let qy = cpy as f64;
                                        let ex = x as f64;
                                        let ey = y as f64;
                                        let cp1x = cur.0 + (2.0 / 3.0) * (qx - cur.0);
                                        let cp1y = cur.1 + (2.0 / 3.0) * (qy - cur.1);
                                        let cp2x = ex + (2.0 / 3.0) * (qx - ex);
                                        let cp2y = ey + (2.0 / 3.0) * (qy - ey);
                                        cr.curve_to(cp1x, cp1y, cp2x, cp2y, ex, ey);
                                        cur = (ex, ey);
                                    }
                                    strata_render::canvas2d::CanvasPathVerb::BezierCurveTo {
                                        cp1x,
                                        cp1y,
                                        cp2x,
                                        cp2y,
                                        x,
                                        y,
                                    } => {
                                        let ex = x as f64;
                                        let ey = y as f64;
                                        cr.curve_to(
                                            cp1x as f64,
                                            cp1y as f64,
                                            cp2x as f64,
                                            cp2y as f64,
                                            ex,
                                            ey,
                                        );
                                        cur = (ex, ey);
                                    }
                                    strata_render::canvas2d::CanvasPathVerb::Arc {
                                        cx,
                                        cy,
                                        radius,
                                        start_angle,
                                        end_angle,
                                        counter_clockwise,
                                    } => {
                                        if counter_clockwise {
                                            cr.arc_negative(
                                                cx as f64,
                                                cy as f64,
                                                radius as f64,
                                                start_angle as f64,
                                                end_angle as f64,
                                            );
                                        } else {
                                            cr.arc(
                                                cx as f64,
                                                cy as f64,
                                                radius as f64,
                                                start_angle as f64,
                                                end_angle as f64,
                                            );
                                        }
                                        cur = (
                                            cx as f64 + radius as f64 * (end_angle as f64).cos(),
                                            cy as f64 + radius as f64 * (end_angle as f64).sin(),
                                        );
                                    }
                                    strata_render::canvas2d::CanvasPathVerb::Close => {
                                        cr.close_path();
                                        cur = start;
                                    }
                                }
                            }
                        };

                    for ccmd in commands {
                        match ccmd {
                            strata_render::canvas2d::CanvasCommand::Save => {
                                let _ = cr.save();
                                save_depth += 1;
                            }
                            strata_render::canvas2d::CanvasCommand::Restore => {
                                if save_depth > 0 {
                                    let _ = cr.restore();
                                    save_depth -= 1;
                                }
                            }
                            strata_render::canvas2d::CanvasCommand::SetLineDash {
                                segments,
                                offset,
                            } => {
                                if segments.is_empty() {
                                    cr.set_dash(&[], 0.0);
                                } else {
                                    let dashes: Vec<f64> =
                                        segments.iter().map(|&d| d as f64).collect();
                                    cr.set_dash(&dashes, *offset as f64);
                                }
                            }
                            strata_render::canvas2d::CanvasCommand::SetLineCap(cap) => {
                                cr.set_line_cap(match cap {
                                    strata_render::canvas2d::CanvasLineCap::Butt => {
                                        cairo::LineCap::Butt
                                    }
                                    strata_render::canvas2d::CanvasLineCap::Round => {
                                        cairo::LineCap::Round
                                    }
                                    strata_render::canvas2d::CanvasLineCap::Square => {
                                        cairo::LineCap::Square
                                    }
                                });
                            }
                            strata_render::canvas2d::CanvasCommand::SetLineJoin(join) => {
                                cr.set_line_join(match join {
                                    strata_render::canvas2d::CanvasLineJoin::Miter => {
                                        cairo::LineJoin::Miter
                                    }
                                    strata_render::canvas2d::CanvasLineJoin::Round => {
                                        cairo::LineJoin::Round
                                    }
                                    strata_render::canvas2d::CanvasLineJoin::Bevel => {
                                        cairo::LineJoin::Bevel
                                    }
                                });
                            }
                            strata_render::canvas2d::CanvasCommand::ClipPath { verbs } => {
                                emit_canvas_verbs(cr, verbs);
                                cr.clip();
                            }
                            strata_render::canvas2d::CanvasCommand::FillGradientRect {
                                bounds: rb,
                                x0,
                                y0,
                                x1,
                                y1,
                                stops,
                            } => {
                                if !stops.is_empty() && rb.width > 0.0 && rb.height > 0.0 {
                                    let grad = cairo::LinearGradient::new(
                                        *x0 as f64,
                                        *y0 as f64,
                                        *x1 as f64,
                                        *y1 as f64,
                                    );
                                    for &(off, col) in stops {
                                        grad.add_color_stop_rgba(
                                            off.clamp(0.0, 1.0) as f64,
                                            col.r() as f64,
                                            col.g() as f64,
                                            col.b() as f64,
                                            col.a() as f64,
                                        );
                                    }
                                    let _ = cr.set_source(&grad);
                                    cr.rectangle(
                                        rb.x as f64,
                                        rb.y as f64,
                                        rb.width as f64,
                                        rb.height as f64,
                                    );
                                    let _ = cr.fill();
                                }
                            }
                            strata_render::canvas2d::CanvasCommand::FillRect {
                                bounds: rb,
                                color,
                            } => {
                                cr.set_source_rgba(
                                    color.r() as f64,
                                    color.g() as f64,
                                    color.b() as f64,
                                    color.a() as f64,
                                );
                                cr.rectangle(
                                    rb.x as f64,
                                    rb.y as f64,
                                    rb.width as f64,
                                    rb.height as f64,
                                );
                                let _ = cr.fill();
                            }
                            strata_render::canvas2d::CanvasCommand::StrokeRect {
                                bounds: rb,
                                color,
                                line_width,
                            } => {
                                cr.set_source_rgba(
                                    color.r() as f64,
                                    color.g() as f64,
                                    color.b() as f64,
                                    color.a() as f64,
                                );
                                cr.set_line_width(*line_width as f64);
                                cr.rectangle(
                                    rb.x as f64,
                                    rb.y as f64,
                                    rb.width as f64,
                                    rb.height as f64,
                                );
                                let _ = cr.stroke();
                            }
                            strata_render::canvas2d::CanvasCommand::ClearRect { bounds: rb } => {
                                let _ = cr.save();
                                cr.set_operator(cairo::Operator::Clear);
                                cr.rectangle(
                                    rb.x as f64,
                                    rb.y as f64,
                                    rb.width as f64,
                                    rb.height as f64,
                                );
                                let _ = cr.fill();
                                let _ = cr.restore();
                            }
                            strata_render::canvas2d::CanvasCommand::DrawLine {
                                p0,
                                p1,
                                color,
                                line_width,
                            } => {
                                cr.set_source_rgba(
                                    color.r() as f64,
                                    color.g() as f64,
                                    color.b() as f64,
                                    color.a() as f64,
                                );
                                cr.set_line_width(*line_width as f64);
                                cr.new_path();
                                cr.move_to(p0.0 as f64, p0.1 as f64);
                                cr.line_to(p1.0 as f64, p1.1 as f64);
                                let _ = cr.stroke();
                            }
                            strata_render::canvas2d::CanvasCommand::DrawCircle {
                                center,
                                radius,
                                fill_color,
                                stroke_color,
                                line_width,
                            } => {
                                cr.new_path();
                                cr.arc(
                                    center.0 as f64,
                                    center.1 as f64,
                                    *radius as f64,
                                    0.0,
                                    std::f64::consts::TAU,
                                );
                                if let Some(fc) = fill_color {
                                    cr.set_source_rgba(
                                        fc.r() as f64,
                                        fc.g() as f64,
                                        fc.b() as f64,
                                        fc.a() as f64,
                                    );
                                    if stroke_color.is_some() {
                                        let _ = cr.fill_preserve();
                                    } else {
                                        let _ = cr.fill();
                                    }
                                }
                                if let Some(sc) = stroke_color {
                                    cr.set_source_rgba(
                                        sc.r() as f64,
                                        sc.g() as f64,
                                        sc.b() as f64,
                                        sc.a() as f64,
                                    );
                                    cr.set_line_width(*line_width as f64);
                                    let _ = cr.stroke();
                                }
                            }
                            strata_render::canvas2d::CanvasCommand::DrawPath {
                                verbs,
                                fill_color,
                                stroke_color,
                                line_width,
                            } => {
                                emit_canvas_verbs(cr, verbs);
                                if let Some(fc) = fill_color {
                                    cr.set_source_rgba(
                                        fc.r() as f64,
                                        fc.g() as f64,
                                        fc.b() as f64,
                                        fc.a() as f64,
                                    );
                                    if stroke_color.is_some() {
                                        let _ = cr.fill_preserve();
                                    } else {
                                        let _ = cr.fill();
                                    }
                                }
                                if let Some(sc) = stroke_color {
                                    cr.set_source_rgba(
                                        sc.r() as f64,
                                        sc.g() as f64,
                                        sc.b() as f64,
                                        sc.a() as f64,
                                    );
                                    cr.set_line_width(*line_width as f64);
                                    let _ = cr.stroke();
                                }
                            }
                            strata_render::canvas2d::CanvasCommand::FillText {
                                text,
                                x,
                                y,
                                color,
                                font_size,
                                font_family,
                                font_weight,
                                italic,
                                text_align,
                                text_baseline,
                                max_width,
                                ..
                            }
                            | strata_render::canvas2d::CanvasCommand::StrokeText {
                                text,
                                x,
                                y,
                                color,
                                font_size,
                                font_family,
                                font_weight,
                                italic,
                                text_align,
                                text_baseline,
                                max_width,
                                ..
                            } => {
                                let stroke_lw = match ccmd {
                                    strata_render::canvas2d::CanvasCommand::StrokeText {
                                        line_width,
                                        ..
                                    } => Some(*line_width as f64),
                                    _ => None,
                                };
                                let layout =
                                    shared_layout.get_or_insert_with(|| create_parity_layout(cr));
                                layout.set_width(-1);
                                layout.set_alignment(pango::Alignment::Left);
                                layout.set_justify(false);
                                layout.set_spacing(0);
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
                                let mut font_desc = pango::FontDescription::new();
                                let resolved_family = resolved_font_family(family_atom, mono);
                                font_desc.set_family(&resolved_family);
                                font_desc.set_absolute_size(
                                    (*font_size as f64).max(1.0) * pango::SCALE as f64,
                                );
                                font_desc.set_weight(pango_weight(
                                    strata_style::types::FontWeight::from_u16(*font_weight),
                                ));
                                font_desc.set_style(if *italic {
                                    pango::Style::Italic
                                } else {
                                    pango::Style::Normal
                                });
                                layout.set_font_description(Some(&font_desc));
                                layout.set_text(text);

                                let (pw, ph) = layout.size();
                                let w_px = pw as f64 / pango::SCALE as f64;
                                let h_px = ph as f64 / pango::SCALE as f64;
                                let baseline_px = layout.baseline() as f64 / pango::SCALE as f64;

                                let scale_x = match max_width {
                                    Some(mw) if w_px > (*mw as f64) && w_px > 0.0 => {
                                        (*mw as f64) / w_px
                                    }
                                    _ => 1.0,
                                };
                                let eff_w = w_px * scale_x;

                                let tx = match text_align {
                                    strata_render::canvas2d::CanvasTextAlign::Left
                                    | strata_render::canvas2d::CanvasTextAlign::Start => *x as f64,
                                    strata_render::canvas2d::CanvasTextAlign::Center => {
                                        *x as f64 - eff_w * 0.5
                                    }
                                    strata_render::canvas2d::CanvasTextAlign::Right
                                    | strata_render::canvas2d::CanvasTextAlign::End => {
                                        *x as f64 - eff_w
                                    }
                                };
                                let ty = match text_baseline {
                                    strata_render::canvas2d::CanvasTextBaseline::Top
                                    | strata_render::canvas2d::CanvasTextBaseline::Hanging => {
                                        *y as f64
                                    }
                                    strata_render::canvas2d::CanvasTextBaseline::Middle => {
                                        *y as f64 - h_px * 0.5
                                    }
                                    strata_render::canvas2d::CanvasTextBaseline::Bottom
                                    | strata_render::canvas2d::CanvasTextBaseline::Ideographic => {
                                        *y as f64 - h_px
                                    }
                                    strata_render::canvas2d::CanvasTextBaseline::Alphabetic => {
                                        *y as f64 - baseline_px
                                    }
                                };

                                let _ = cr.save();
                                cr.set_source_rgba(
                                    color.r() as f64,
                                    color.g() as f64,
                                    color.b() as f64,
                                    color.a() as f64,
                                );
                                cr.translate(tx, ty);
                                if (scale_x - 1.0).abs() > 1e-4 {
                                    cr.scale(scale_x, 1.0);
                                }
                                if let Some(lw) = stroke_lw {
                                    cr.new_path();
                                    pangocairo::functions::layout_path(cr, layout);
                                    cr.set_line_width(lw);
                                    let _ = cr.stroke();
                                } else {
                                    pangocairo::functions::show_layout(cr, layout);
                                }
                                let _ = cr.restore();
                            }
                        }
                    }
                    while save_depth > 0 {
                        let _ = cr.restore();
                        save_depth -= 1;
                    }
                    let _ = cr.restore();
                }
            }
            DrawCommand::DrawSvgPath {
                bounds,
                path_data,
                stroke_color,
                fill_color,
                fill_gradient,
                stroke_gradient,
                stroke_width,
                stroke_linecap,
                stroke_linejoin,
                stroke_dasharray,
                fill_rule,
                view_box,
            } => {
                if bounds.width > 0.0 && bounds.height > 0.0 && view_box.0 > 0.0 && view_box.1 > 0.0
                {
                    let _ = cr.save();
                    let scale_x = bounds.width as f64 / view_box.0 as f64;
                    let scale_y = bounds.height as f64 / view_box.1 as f64;
                    cr.translate(bounds.x as f64, bounds.y as f64);
                    cr.scale(scale_x, scale_y);

                    cr.new_path();
                    match fill_rule {
                        FillRule::NonZero => cr.set_fill_rule(cairo::FillRule::Winding),
                        FillRule::EvenOdd => cr.set_fill_rule(cairo::FillRule::EvenOdd),
                    }
                    cairo_interpret_svg_path(cr, path_data);

                    let build_svg_grad = |grad: &strata_render::SvgLinearGradient| -> Option<cairo::LinearGradient> {
                        if grad.stops.is_empty() {
                            return None;
                        }
                        let (gx1, gy1, gx2, gy2) = match grad.units {
                            strata_render::SvgGradientUnits::ObjectBoundingBox => {
                                let (px0, py0, px1, py1) = cr
                                    .path_extents()
                                    .unwrap_or((0.0, 0.0, view_box.0 as f64, view_box.1 as f64));
                                let pw = (px1 - px0).max(1e-6);
                                let ph = (py1 - py0).max(1e-6);
                                (
                                    px0 + grad.x1 as f64 * pw,
                                    py0 + grad.y1 as f64 * ph,
                                    px0 + grad.x2 as f64 * pw,
                                    py0 + grad.y2 as f64 * ph,
                                )
                            }
                            strata_render::SvgGradientUnits::UserSpaceOnUse => (
                                grad.x1 as f64,
                                grad.y1 as f64,
                                grad.x2 as f64,
                                grad.y2 as f64,
                            ),
                        };
                        let pat = cairo::LinearGradient::new(gx1, gy1, gx2, gy2);
                        pat.set_extend(match grad.spread {
                            strata_render::SvgSpreadMethod::Pad => cairo::Extend::Pad,
                            strata_render::SvgSpreadMethod::Reflect => cairo::Extend::Reflect,
                            strata_render::SvgSpreadMethod::Repeat => cairo::Extend::Repeat,
                        });
                        for stop in &grad.stops {
                            pat.add_color_stop_rgba(
                                stop.offset as f64,
                                stop.color.r() as f64,
                                stop.color.g() as f64,
                                stop.color.b() as f64,
                                stop.color.a() as f64,
                            );
                        }
                        Some(pat)
                    };

                    let has_stroke = stroke_color.is_some()
                        || stroke_gradient.as_ref().is_some_and(|g| !g.stops.is_empty());

                    if let Some(grad) = fill_gradient {
                        if let Some(pat) = build_svg_grad(grad) {
                            let _ = cr.set_source(&pat);
                            if has_stroke {
                                let _ = cr.fill_preserve();
                            } else {
                                let _ = cr.fill();
                            }
                        }
                    } else if let Some(fill) = fill_color {
                        cr.set_source_rgba(
                            fill.r() as f64,
                            fill.g() as f64,
                            fill.b() as f64,
                            fill.a() as f64,
                        );
                        if has_stroke {
                            let _ = cr.fill_preserve();
                        } else {
                            let _ = cr.fill();
                        }
                    }
                    if has_stroke {
                        let mut stroke_source_ready = false;
                        if let Some(grad) = stroke_gradient {
                            if let Some(pat) = build_svg_grad(grad) {
                                let _ = cr.set_source(&pat);
                                stroke_source_ready = true;
                            }
                        } else if let Some(stroke) = stroke_color {
                            cr.set_source_rgba(
                                stroke.r() as f64,
                                stroke.g() as f64,
                                stroke.b() as f64,
                                stroke.a() as f64,
                            );
                            stroke_source_ready = true;
                        }
                        if stroke_source_ready {
                            cr.set_line_width(*stroke_width as f64);

                            match stroke_linecap {
                                StrokeLineCap::Butt => cr.set_line_cap(cairo::LineCap::Butt),
                                StrokeLineCap::Round => cr.set_line_cap(cairo::LineCap::Round),
                                StrokeLineCap::Square => cr.set_line_cap(cairo::LineCap::Square),
                            }

                            match stroke_linejoin {
                                StrokeLineJoin::Miter => cr.set_line_join(cairo::LineJoin::Miter),
                                StrokeLineJoin::Round => cr.set_line_join(cairo::LineJoin::Round),
                                StrokeLineJoin::Bevel => cr.set_line_join(cairo::LineJoin::Bevel),
                            }

                            if !stroke_dasharray.is_empty() {
                                let dashes: Vec<f64> =
                                    stroke_dasharray.iter().map(|&d| d as f64).collect();
                                cr.set_dash(&dashes, 0.0);
                            } else {
                                cr.set_dash(&[], 0.0);
                            }

                            let _ = cr.stroke();
                        }
                    }
                    let _ = cr.restore();
                }
            }
            DrawCommand::DrawGpuPath {
                bounds,
                path,
                stroke,
                fill_color,
                stroke_color,
                transform: _,
            } => {
                if bounds.width > 0.0 && bounds.height > 0.0 {
                    let _ = cr.save();
                    cr.new_path();
                    if let Some(fill_rule) = path.fill_rule {
                        match fill_rule {
                            strata_render::gpu_path::FillRule::NonZero => {
                                cr.set_fill_rule(cairo::FillRule::Winding)
                            }
                            strata_render::gpu_path::FillRule::EvenOdd => {
                                cr.set_fill_rule(cairo::FillRule::EvenOdd)
                            }
                        }
                    }
                    for verb in &path.verbs {
                        match verb {
                            strata_render::gpu_path::PathVerb::MoveTo(p) => {
                                cr.move_to(p.x as f64, p.y as f64)
                            }
                            strata_render::gpu_path::PathVerb::LineTo(p) => {
                                cr.line_to(p.x as f64, p.y as f64)
                            }
                            strata_render::gpu_path::PathVerb::QuadTo(p1, p2) => {
                                let (x0, y0) =
                                    cr.current_point().unwrap_or((p1.x as f64, p1.y as f64));
                                let cp1_x = x0 + 2.0 / 3.0 * (p1.x as f64 - x0);
                                let cp1_y = y0 + 2.0 / 3.0 * (p1.y as f64 - y0);
                                let cp2_x = p2.x as f64 + 2.0 / 3.0 * (p1.x as f64 - p2.x as f64);
                                let cp2_y = p2.y as f64 + 2.0 / 3.0 * (p1.y as f64 - p2.y as f64);
                                cr.curve_to(cp1_x, cp1_y, cp2_x, cp2_y, p2.x as f64, p2.y as f64);
                            }
                            strata_render::gpu_path::PathVerb::CubicTo(p1, p2, p3) => {
                                cr.curve_to(
                                    p1.x as f64,
                                    p1.y as f64,
                                    p2.x as f64,
                                    p2.y as f64,
                                    p3.x as f64,
                                    p3.y as f64,
                                );
                            }
                            strata_render::gpu_path::PathVerb::Close => cr.close_path(),
                        }
                    }
                    if let Some(fill) = fill_color {
                        cr.set_source_rgba(
                            fill.r() as f64,
                            fill.g() as f64,
                            fill.b() as f64,
                            fill.a() as f64,
                        );
                        if stroke_color.is_some() {
                            let _ = cr.fill_preserve();
                        } else {
                            let _ = cr.fill();
                        }
                    }
                    if let Some(stroke_col) = stroke_color {
                        if let Some(s) = stroke {
                            cr.set_line_width(s.width as f64);
                            cr.set_miter_limit(s.miter_limit as f64);
                            match s.cap {
                                strata_render::gpu_path::LineCap::Butt => {
                                    cr.set_line_cap(cairo::LineCap::Butt)
                                }
                                strata_render::gpu_path::LineCap::Round => {
                                    cr.set_line_cap(cairo::LineCap::Round)
                                }
                                strata_render::gpu_path::LineCap::Square => {
                                    cr.set_line_cap(cairo::LineCap::Square)
                                }
                            }
                            match s.join {
                                strata_render::gpu_path::LineJoin::Miter => {
                                    cr.set_line_join(cairo::LineJoin::Miter)
                                }
                                strata_render::gpu_path::LineJoin::Round => {
                                    cr.set_line_join(cairo::LineJoin::Round)
                                }
                                strata_render::gpu_path::LineJoin::Bevel => {
                                    cr.set_line_join(cairo::LineJoin::Bevel)
                                }
                            }
                        }
                        cr.set_source_rgba(
                            stroke_col.r() as f64,
                            stroke_col.g() as f64,
                            stroke_col.b() as f64,
                            stroke_col.a() as f64,
                        );
                        let _ = cr.stroke();
                    }
                    let _ = cr.restore();
                }
            }
            DrawCommand::PushClip { bounds, radius } => {
                let _ = cr.save();
                cairo_rounded_rect_radii(
                    cr,
                    bounds.x as f64,
                    bounds.y as f64,
                    bounds.width as f64,
                    bounds.height as f64,
                    *radius,
                );
                cr.clip();
                current_clip = cr
                    .clip_extents()
                    .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
            }
            DrawCommand::PopClip => {
                let _ = cr.restore();
                current_clip = cr
                    .clip_extents()
                    .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
            }
            DrawCommand::PushBlendMode { mode } => {
                operator_stack.push(cr.operator());
                cr.set_operator(blend_mode_to_cairo_operator(*mode));
            }
            DrawCommand::PopBlendMode => {
                if let Some(op) = operator_stack.pop() {
                    cr.set_operator(op);
                }
            }
            DrawCommand::PushIsolation { isolate } => {
                if !*isolate {
                    isolation_stack.push(None);
                } else {
                    let _ = cr.save();
                    let mut skip_group = false;
                    if let Some((bx, by, bw, bh)) =
                        compute_isolation_group_clip(&cmds[cmd_idx + 1..])
                    {
                        let (cx1, cy1, cx2, cy2) = current_clip;
                        if bx + bw < cx1 || bx > cx2 || by + bh < cy1 || by > cy2 {
                            skip_group = true;
                        } else if let Some((bits, cols, rows)) = dirty_tiles {
                            let (sx1, sy1, sx2, sy2) = if transform_stack.len() > 1 {
                                transform_paint_rect(
                                    transform_stack.last().unwrap(),
                                    bx - 12.0,
                                    by - 12.0,
                                    bx + bw + 12.0,
                                    by + bh + 12.0,
                                )
                            } else {
                                (bx - 12.0, by - 12.0, bx + bw + 12.0, by + bh + 12.0)
                            };
                            if !rect_overlaps_dirty_tiles(sx1, sy1, sx2, sy2, bits, cols, rows) {
                                skip_group = true;
                            }
                        }
                        if skip_group {
                            cr.rectangle(0.0, 0.0, 0.0, 0.0);
                            cr.clip();
                            current_clip = (0.0, 0.0, 0.0, 0.0);
                        } else {
                            cr.rectangle(bx, by, bw, bh);
                            cr.clip();
                            current_clip = cr
                                .clip_extents()
                                .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
                        }
                    }
                    if skip_group {
                        isolation_stack.push(Some(false));
                    } else {
                        cr.push_group();
                        isolation_stack.push(Some(true));
                    }
                }
            }
            DrawCommand::PopIsolation => {
                if let Some(Some(pushed_group)) = isolation_stack.pop() {
                    if pushed_group {
                        let _ = cr.pop_group_to_source();
                        let _ = cr.paint();
                    }
                    let _ = cr.restore();
                    current_clip = cr
                        .clip_extents()
                        .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
                }
            }
            DrawCommand::PushOpacity { alpha } => {
                let _ = cr.save();
                let mut skip_group = false;
                if let Some((bx, by, bw, bh)) = compute_opacity_group_clip(&cmds[cmd_idx + 1..]) {
                    let (cx1, cy1, cx2, cy2) = current_clip;
                    if bx + bw < cx1 || bx > cx2 || by + bh < cy1 || by > cy2 {
                        skip_group = true;
                    } else if let Some((bits, cols, rows)) = dirty_tiles {
                        let (sx1, sy1, sx2, sy2) = if transform_stack.len() > 1 {
                            transform_paint_rect(
                                transform_stack.last().unwrap(),
                                bx - 12.0,
                                by - 12.0,
                                bx + bw + 12.0,
                                by + bh + 12.0,
                            )
                        } else {
                            (bx - 12.0, by - 12.0, bx + bw + 12.0, by + bh + 12.0)
                        };
                        if !rect_overlaps_dirty_tiles(sx1, sy1, sx2, sy2, bits, cols, rows) {
                            skip_group = true;
                        }
                    }
                    if skip_group {
                        cr.rectangle(0.0, 0.0, 0.0, 0.0);
                        cr.clip();
                        current_clip = (0.0, 0.0, 0.0, 0.0);
                    } else {
                        cr.rectangle(bx, by, bw, bh);
                        cr.clip();
                        current_clip = cr
                            .clip_extents()
                            .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
                    }
                }
                if skip_group {
                    opacity_stack.push(None);
                } else {
                    cr.push_group();
                    opacity_stack.push(Some(*alpha as f64));
                }
            }
            DrawCommand::PopOpacity => {
                if let Some(alpha_opt) = opacity_stack.pop() {
                    if let Some(alpha) = alpha_opt {
                        let _ = cr.pop_group_to_source();
                        let _ = cr.paint_with_alpha(alpha);
                    }
                    let _ = cr.restore();
                    current_clip = cr
                        .clip_extents()
                        .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
                }
            }
            DrawCommand::PushFilter { bounds, filter } => {
                let _ = cr.save();
                let pad = filter_padding_insets(filter);
                filter_pad_stack.push(pad);
                let mut skip_group = false;
                if let Some((bx, by, bw, bh)) =
                    compute_filter_group_clip(*bounds, filter, &cmds[cmd_idx + 1..])
                {
                    let (cx1, cy1, cx2, cy2) = current_clip;
                    if bx + bw < cx1 || bx > cx2 || by + bh < cy1 || by > cy2 {
                        skip_group = true;
                    } else if let Some((bits, cols, rows)) = dirty_tiles {
                        let (sx1, sy1, sx2, sy2) = if transform_stack.len() > 1 {
                            transform_paint_rect(
                                transform_stack.last().unwrap(),
                                bx,
                                by,
                                bx + bw,
                                by + bh,
                            )
                        } else {
                            (bx, by, bx + bw, by + bh)
                        };
                        if !rect_overlaps_dirty_tiles(sx1, sy1, sx2, sy2, bits, cols, rows) {
                            skip_group = true;
                        }
                    }
                    if skip_group {
                        cr.rectangle(0.0, 0.0, 0.0, 0.0);
                        cr.clip();
                        current_clip = (0.0, 0.0, 0.0, 0.0);
                    } else {
                        cr.rectangle(bx, by, bw, bh);
                        cr.clip();
                        current_clip = cr
                            .clip_extents()
                            .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
                    }
                }
                if skip_group {
                    filter_stack.push(false);
                } else {
                    cr.push_group();
                    filter_stack.push(true);
                }
            }
            DrawCommand::PopFilter => {
                filter_pad_stack.pop();
                if let Some(pushed_group) = filter_stack.pop() {
                    if pushed_group {
                        let _ = cr.pop_group_to_source();
                        let _ = cr.paint();
                    }
                    let _ = cr.restore();
                    current_clip = cr
                        .clip_extents()
                        .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
                }
            }
            DrawCommand::PushClipPath { bounds, clip_path } => {
                let _ = cr.save();
                match clip_path {
                    strata_style::effects::ClipPath::Inset {
                        top,
                        right,
                        bottom,
                        left,
                        border_radius,
                    } => {
                        let ix = bounds.x as f64 + *left as f64;
                        let iy = bounds.y as f64 + *top as f64;
                        let iw = (bounds.width as f64 - *left as f64 - *right as f64).max(0.0);
                        let ih = (bounds.height as f64 - *top as f64 - *bottom as f64).max(0.0);
                        cairo_rounded_rect(cr, ix, iy, iw, ih, *border_radius as f64);
                        cr.clip();
                    }
                    strata_style::effects::ClipPath::Circle {
                        radius,
                        center_x,
                        center_y,
                    } => {
                        let cx = bounds.x as f64 + *center_x as f64;
                        let cy = bounds.y as f64 + *center_y as f64;
                        cr.arc(cx, cy, *radius as f64, 0.0, 2.0 * std::f64::consts::PI);
                        cr.clip();
                    }
                    strata_style::effects::ClipPath::Ellipse {
                        radius_x,
                        radius_y,
                        center_x,
                        center_y,
                    } => {
                        if *radius_x > 0.0 && *radius_y > 0.0 {
                            let cx = bounds.x as f64 + *center_x as f64;
                            let cy = bounds.y as f64 + *center_y as f64;
                            let rx = *radius_x as f64;
                            let ry = *radius_y as f64;
                            let _ = cr.save();
                            cr.translate(cx, cy);
                            cr.scale(rx, ry);
                            cr.arc(0.0, 0.0, 1.0, 0.0, 2.0 * std::f64::consts::PI);
                            let _ = cr.restore();
                            cr.clip();
                        }
                    }
                    strata_style::effects::ClipPath::Polygon(vertices) => {
                        if !vertices.is_empty() {
                            cr.new_path();
                            cr.move_to(
                                bounds.x as f64 + vertices[0].x as f64,
                                bounds.y as f64 + vertices[0].y as f64,
                            );
                            for pt in &vertices[1..] {
                                cr.line_to(
                                    bounds.x as f64 + pt.x as f64,
                                    bounds.y as f64 + pt.y as f64,
                                );
                            }
                            cr.close_path();
                            cr.clip();
                        }
                    }
                    strata_style::effects::ClipPath::Path(svg_path) => {
                        let _ = cr.save();
                        cr.translate(bounds.x as f64, bounds.y as f64);
                        cairo_interpret_svg_path(cr, svg_path);
                        let _ = cr.restore();
                        cr.clip();
                    }
                    strata_style::effects::ClipPath::None => {}
                }
                current_clip = cr
                    .clip_extents()
                    .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
            }
            DrawCommand::PopClipPath => {
                let _ = cr.restore();
                current_clip = cr
                    .clip_extents()
                    .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
            }
            DrawCommand::PushTransform { matrix } => {
                let _ = cr.save();
                let cur_mat = transform_stack.last().copied().unwrap_or_default();
                transform_stack.push(cur_mat.multiply(matrix));
                let m = matrix.m;
                let cairo_mat = cairo::Matrix::new(
                    m[0] as f64,
                    m[1] as f64,
                    m[4] as f64,
                    m[5] as f64,
                    m[12] as f64,
                    m[13] as f64,
                );
                cr.transform(cairo_mat);
                current_clip = cr
                    .clip_extents()
                    .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
            }
            DrawCommand::PopTransform => {
                let _ = cr.restore();
                if transform_stack.len() > 1 {
                    transform_stack.pop();
                }
                current_clip = cr
                    .clip_extents()
                    .unwrap_or((0.0, 0.0, 100_000.0, 100_000.0));
            }
            DrawCommand::DrawImage {
                bounds,
                image,
                object_fit,
            } if bounds.width > 0.0 && bounds.height > 0.0 => {
                if let Some(surface) = cached_png_cairo_surface(image) {
                    let surface_w = surface.width() as f64;
                    let surface_h = surface.height() as f64;
                    if surface_w > 0.0 && surface_h > 0.0 {
                        let dest = strata_render::compositor::compute_object_fit_rect(
                            *bounds,
                            surface.width() as u32,
                            surface.height() as u32,
                            *object_fit,
                        );
                        if dest.width > 0.0 && dest.height > 0.0 {
                            let _ = cr.save();
                            cr.rectangle(
                                bounds.x as f64,
                                bounds.y as f64,
                                bounds.width as f64,
                                bounds.height as f64,
                            );
                            cr.clip();
                            cr.translate(dest.x as f64, dest.y as f64);
                            cr.scale(
                                dest.width as f64 / surface_w,
                                dest.height as f64 / surface_h,
                            );
                            let _ = cr.set_source_surface(&surface, 0.0, 0.0);
                            cr.source().set_filter(cairo::Filter::Good);
                            let _ = cr.paint();
                            let _ = cr.restore();
                        }
                    }
                }
            }
            DrawCommand::DrawViewport3D { bounds, scene }
                if bounds.width > 0.0 && bounds.height > 0.0 =>
            {
                if punch_viewport_hole {
                    let x0 = (bounds.x as f64).floor();
                    let y0 = (bounds.y as f64).floor();
                    let x1 = ((bounds.x + bounds.width) as f64).round().max(x0);
                    let y1 = ((bounds.y + bounds.height) as f64).round().max(y0);
                    let _ = cr.save();
                    cr.rectangle(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0));
                    cr.set_operator(cairo::Operator::Clear);
                    let _ = cr.fill();
                    let _ = cr.restore();
                } else {
                    let w = bounds.width.max(1.0).round() as usize;
                    let h = bounds.height.max(1.0).round() as usize;
                    let interactive = IN_LIVE_GTK_DRAW.with(|live| live.get());
                    if let Some(res) = viewport_3d_surface_with_fallback(scene, w, h, interactive) {
                        let _ = cr.save();
                        cr.translate(bounds.x as f64, bounds.y as f64);
                        if res.src_width != w || res.src_height != h {
                            cr.scale(
                                bounds.width as f64 / res.src_width.max(1) as f64,
                                bounds.height as f64 / res.src_height.max(1) as f64,
                            );
                        }
                        let _ = cr.set_source_surface(&res.surface, 0.0, 0.0);
                        let _ = cr.paint();
                        let _ = cr.restore();
                        if res.needs_debounced_full_res && interactive {
                            schedule_viewport_3d_debounced_redraw();
                        }
                    }
                }
            }
            DrawCommand::DrawGpuSurface { bounds, callback }
                if bounds.width > 0.0 && bounds.height > 0.0 =>
            {
                let mut ctx = strata_render::custom_shader::GpuRenderContext::new(*bounds, 0.0, 0);
                callback.invoke(&mut ctx);
            }
            _ => {}
        }
    }

    static RENDER_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if gtk_perf_logging_enabled() {
        let frame = RENDER_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if frame < 6 || frame.is_multiple_of(120) {
            let (w, h) = cr
                .clip_extents()
                .map(|e| (e.2 - e.0, e.3 - e.1))
                .unwrap_or((0.0, 0.0));
            eprintln!(
                "[perf] cairo_render: {:.3} ms (frame {} {:.0}x{:.0} {} commands)",
                perf_start.elapsed().as_secs_f64() * 1000.0,
                frame,
                w,
                h,
                list.commands().len()
            );
        }
    }
}
