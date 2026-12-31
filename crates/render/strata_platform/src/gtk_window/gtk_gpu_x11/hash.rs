use super::{Arc, DisplayList, DrawCommand};

struct FnvFmtHasher(u64);

impl std::fmt::Write for FnvFmtHasher {
    #[inline]
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for &b in s.as_bytes() {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x100_0000_01b3);
        }
        Ok(())
    }
}

impl FnvFmtHasher {
    #[inline]
    fn push_u64(&mut self, v: u64) {
        for b in v.to_le_bytes() {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x100_0000_01b3);
        }
    }
}

#[inline]
fn rgba_to_u64(c: strata_primitives::Rgba) -> u64 {
    ((c.r as u64) << 24) | ((c.g as u64) << 16) | ((c.b as u64) << 8) | (c.a as u64)
}

pub(in crate::gtk_window) fn hash_single_draw_command(cmd: &DrawCommand, seed: u64) -> u64 {
    use std::fmt::Write as _;
    let mut h_acc = FnvFmtHasher(seed);
    let push_rect = |h: &mut FnvFmtHasher, r: &strata_layout::Rect| {
        h.push_u64(r.x.to_bits() as u64);
        h.push_u64(r.y.to_bits() as u64);
        h.push_u64(r.width.to_bits() as u64);
        h.push_u64(r.height.to_bits() as u64);
    };
    let push_radius = |h: &mut FnvFmtHasher, rad: &strata_style::types::BorderRadius| {
        h.push_u64(rad.top_left.to_bits() as u64);
        h.push_u64(rad.top_right.to_bits() as u64);
        h.push_u64(rad.bottom_right.to_bits() as u64);
        h.push_u64(rad.bottom_left.to_bits() as u64);
    };
    let push_shadow = |h: &mut FnvFmtHasher, s: &strata_style::types::BoxShadow| {
        h.push_u64(s.offset_x.to_bits() as u64);
        h.push_u64(s.offset_y.to_bits() as u64);
        h.push_u64(s.blur_radius.to_bits() as u64);
        h.push_u64(s.spread_radius.to_bits() as u64);
        h.push_u64(rgba_to_u64(s.color));
        h.push_u64(s.inset as u64);
    };
    let push_stops = |h: &mut FnvFmtHasher, stops: &[strata_style::types::ColorStop]| {
        h.push_u64(stops.len() as u64);
        for st in stops {
            h.push_u64(rgba_to_u64(st.color));
            h.push_u64(st.position.unwrap_or(-1.0).to_bits() as u64);
        }
    };

    match cmd {
        DrawCommand::DrawViewport3D { bounds, .. } => {
            h_acc.push_u64(0x3D);
            push_rect(&mut h_acc, bounds);
        }
        DrawCommand::DrawRect { bounds, color } => {
            h_acc.push_u64(0x10);
            push_rect(&mut h_acc, bounds);
            h_acc.push_u64(rgba_to_u64(*color));
        }
        DrawCommand::DrawRoundedRect {
            bounds,
            color,
            border_radius,
            border_width,
            border_color,
        } => {
            h_acc.push_u64(0x11);
            push_rect(&mut h_acc, bounds);
            h_acc.push_u64(rgba_to_u64(*color));
            push_radius(&mut h_acc, border_radius);
            h_acc.push_u64(border_width.top.to_bits() as u64);
            h_acc.push_u64(border_width.right.to_bits() as u64);
            h_acc.push_u64(border_width.bottom.to_bits() as u64);
            h_acc.push_u64(border_width.left.to_bits() as u64);
            if let Some(bc) = border_color {
                h_acc.push_u64(rgba_to_u64(*bc));
            }
        }
        DrawCommand::DrawBorder {
            bounds,
            widths,
            color,
            border_radius,
            style,
        } => {
            h_acc.push_u64(0x12);
            push_rect(&mut h_acc, bounds);
            h_acc.push_u64(widths.top.to_bits() as u64);
            h_acc.push_u64(widths.right.to_bits() as u64);
            h_acc.push_u64(widths.bottom.to_bits() as u64);
            h_acc.push_u64(widths.left.to_bits() as u64);
            h_acc.push_u64(rgba_to_u64(*color));
            push_radius(&mut h_acc, border_radius);
            h_acc.push_u64(*style as u64);
        }
        DrawCommand::DrawShadow {
            bounds,
            shadow,
            border_radius,
        } => {
            h_acc.push_u64(0x13);
            push_rect(&mut h_acc, bounds);
            push_shadow(&mut h_acc, shadow);
            push_radius(&mut h_acc, border_radius);
        }
        DrawCommand::DrawInsetShadow {
            bounds,
            shadow,
            border_radius,
        } => {
            h_acc.push_u64(0x14);
            push_rect(&mut h_acc, bounds);
            push_shadow(&mut h_acc, shadow);
            push_radius(&mut h_acc, border_radius);
        }
        DrawCommand::DrawLinearGradient {
            bounds,
            angle_deg,
            stops,
            border_radius,
        } => {
            h_acc.push_u64(0x15);
            push_rect(&mut h_acc, bounds);
            h_acc.push_u64(angle_deg.to_bits() as u64);
            push_stops(&mut h_acc, stops);
            push_radius(&mut h_acc, border_radius);
        }
        DrawCommand::DrawRadialGradient {
            bounds,
            center,
            stops,
            border_radius,
        } => {
            h_acc.push_u64(0x16);
            push_rect(&mut h_acc, bounds);
            h_acc.push_u64(center.0.to_bits() as u64);
            h_acc.push_u64(center.1.to_bits() as u64);
            push_stops(&mut h_acc, stops);
            push_radius(&mut h_acc, border_radius);
        }
        DrawCommand::DrawImage {
            bounds,
            image,
            object_fit,
        } => {
            h_acc.push_u64(0x24);
            push_rect(&mut h_acc, bounds);
            h_acc.push_u64(image.width as u64);
            h_acc.push_u64(image.height as u64);
            h_acc.push_u64(image.data.len() as u64);
            h_acc.push_u64(Arc::as_ptr(&image.data) as usize as u64);
            h_acc.push_u64(*object_fit as u64);
        }
        DrawCommand::DrawTextFragments { fragments } => {
            h_acc.push_u64(0x22);
            h_acc.push_u64(fragments.len() as u64);
            for f in fragments {
                let _ = h_acc.write_str(&f.text);
                push_rect(&mut h_acc, &f.bounds);
                h_acc.push_u64(rgba_to_u64(f.style.color));
                h_acc.push_u64(
                    f.style
                        .background_color
                        .map(rgba_to_u64)
                        .unwrap_or(0xdead_beef),
                );
                h_acc.push_u64(f.style.font_size.to_bits() as u64);
                h_acc.push_u64(f.style.font_weight as u64);
                h_acc.push_u64(f.style.font_style as u64);
                h_acc.push_u64(f.style.text_decoration as u64);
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
            h_acc.push_u64(0x23);
            let _ = h_acc.write_str(text);
            h_acc.push_u64(origin.0.to_bits() as u64);
            h_acc.push_u64(origin.1.to_bits() as u64);
            h_acc.push_u64(bounds_width.unwrap_or(-1.0).to_bits() as u64);
            h_acc.push_u64(bounds_height.unwrap_or(-1.0).to_bits() as u64);
            h_acc.push_u64(*text_align as u64);
            h_acc.push_u64(font_size.to_bits() as u64);
            h_acc.push_u64(line_height.to_bits() as u64);
            h_acc.push_u64(*font_weight as u64);
            h_acc.push_u64(rgba_to_u64(*color));
            h_acc.push_u64(*is_monospace as u64);
            h_acc.push_u64(font_family.0 as u64);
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
            h_acc.push_u64(0x28);
            push_rect(&mut h_acc, bounds);
            let _ = h_acc.write_str(path_data);
            h_acc.push_u64(stroke_color.map(rgba_to_u64).unwrap_or(0xdead_0001));
            h_acc.push_u64(fill_color.map(rgba_to_u64).unwrap_or(0xdead_0002));
            let hash_svg_grad =
                |h: &mut FnvFmtHasher, g: &Option<strata_render::SvgLinearGradient>| match g {
                    None => h.push_u64(0xdead_0003),
                    Some(grad) => {
                        h.push_u64(0x1111_0003);
                        h.push_u64(grad.x1.to_bits() as u64);
                        h.push_u64(grad.y1.to_bits() as u64);
                        h.push_u64(grad.x2.to_bits() as u64);
                        h.push_u64(grad.y2.to_bits() as u64);
                        h.push_u64(grad.units as u64);
                        h.push_u64(grad.spread as u64);
                        h.push_u64(grad.stops.len() as u64);
                        for stop in &grad.stops {
                            h.push_u64(stop.offset.to_bits() as u64);
                            h.push_u64(rgba_to_u64(stop.color));
                        }
                    }
                };
            hash_svg_grad(&mut h_acc, fill_gradient);
            hash_svg_grad(&mut h_acc, stroke_gradient);
            h_acc.push_u64(stroke_width.to_bits() as u64);
            h_acc.push_u64(*stroke_linecap as u64);
            h_acc.push_u64(*stroke_linejoin as u64);
            h_acc.push_u64(stroke_dasharray.len() as u64);
            for d in stroke_dasharray {
                h_acc.push_u64(d.to_bits() as u64);
            }
            h_acc.push_u64(*fill_rule as u64);
            h_acc.push_u64(view_box.0.to_bits() as u64);
            h_acc.push_u64(view_box.1.to_bits() as u64);
        }
        DrawCommand::PushOpacity { alpha } => {
            h_acc.push_u64(0x33);
            h_acc.push_u64(alpha.to_bits() as u64);
        }
        DrawCommand::PopOpacity => h_acc.push_u64(0x34),
        DrawCommand::PushClip { bounds, radius } => {
            h_acc.push_u64(0x35);
            push_rect(&mut h_acc, bounds);
            push_radius(&mut h_acc, radius);
        }
        DrawCommand::PopClip => h_acc.push_u64(0x36),
        DrawCommand::PushTransform { matrix } => {
            h_acc.push_u64(0x37);
            for f in matrix.m {
                h_acc.push_u64(f.to_bits() as u64);
            }
        }
        DrawCommand::PopTransform => h_acc.push_u64(0x38),
        DrawCommand::PushBlendMode { mode } => {
            h_acc.push_u64(0x39);
            h_acc.push_u64(*mode as u64);
        }
        DrawCommand::PopBlendMode => h_acc.push_u64(0x3A),
        DrawCommand::PushIsolation { isolate } => {
            h_acc.push_u64(0x3B);
            h_acc.push_u64(*isolate as u64);
        }
        DrawCommand::PopIsolation => h_acc.push_u64(0x3C),
        DrawCommand::DrawCanvas2D { bounds, commands } => {
            use strata_render::canvas2d::{CanvasCommand, CanvasPathVerb};
            h_acc.push_u64(0x29);
            push_rect(&mut h_acc, bounds);
            h_acc.push_u64(commands.len() as u64);
            let hash_verbs = |h: &mut FnvFmtHasher, verbs: &[CanvasPathVerb]| {
                h.push_u64(verbs.len() as u64);
                for v in verbs {
                    match *v {
                        CanvasPathVerb::MoveTo(x, y) => {
                            h.push_u64(1);
                            h.push_u64(x.to_bits() as u64);
                            h.push_u64(y.to_bits() as u64);
                        }
                        CanvasPathVerb::LineTo(x, y) => {
                            h.push_u64(2);
                            h.push_u64(x.to_bits() as u64);
                            h.push_u64(y.to_bits() as u64);
                        }
                        CanvasPathVerb::QuadraticCurveTo { cpx, cpy, x, y } => {
                            h.push_u64(3);
                            h.push_u64(cpx.to_bits() as u64);
                            h.push_u64(cpy.to_bits() as u64);
                            h.push_u64(x.to_bits() as u64);
                            h.push_u64(y.to_bits() as u64);
                        }
                        CanvasPathVerb::BezierCurveTo {
                            cp1x,
                            cp1y,
                            cp2x,
                            cp2y,
                            x,
                            y,
                        } => {
                            h.push_u64(4);
                            h.push_u64(cp1x.to_bits() as u64);
                            h.push_u64(cp1y.to_bits() as u64);
                            h.push_u64(cp2x.to_bits() as u64);
                            h.push_u64(cp2y.to_bits() as u64);
                            h.push_u64(x.to_bits() as u64);
                            h.push_u64(y.to_bits() as u64);
                        }
                        CanvasPathVerb::Arc {
                            cx,
                            cy,
                            radius,
                            start_angle,
                            end_angle,
                            counter_clockwise,
                        } => {
                            h.push_u64(5);
                            h.push_u64(cx.to_bits() as u64);
                            h.push_u64(cy.to_bits() as u64);
                            h.push_u64(radius.to_bits() as u64);
                            h.push_u64(start_angle.to_bits() as u64);
                            h.push_u64(end_angle.to_bits() as u64);
                            h.push_u64(counter_clockwise as u64);
                        }
                        CanvasPathVerb::Close => h.push_u64(6),
                    }
                }
            };
            for c in commands {
                match c {
                    CanvasCommand::FillGradientRect {
                        bounds,
                        x0,
                        y0,
                        x1,
                        y1,
                        stops,
                    } => {
                        h_acc.push_u64(0x110);
                        push_rect(&mut h_acc, bounds);
                        h_acc.push_u64(x0.to_bits() as u64);
                        h_acc.push_u64(y0.to_bits() as u64);
                        h_acc.push_u64(x1.to_bits() as u64);
                        h_acc.push_u64(y1.to_bits() as u64);
                        h_acc.push_u64(stops.len() as u64);
                        for &(off, col) in stops {
                            h_acc.push_u64(off.to_bits() as u64);
                            h_acc.push_u64(rgba_to_u64(col));
                        }
                    }
                    CanvasCommand::FillRect { bounds, color } => {
                        h_acc.push_u64(0x101);
                        push_rect(&mut h_acc, bounds);
                        h_acc.push_u64(rgba_to_u64(*color));
                    }
                    CanvasCommand::StrokeRect {
                        bounds,
                        color,
                        line_width,
                    } => {
                        h_acc.push_u64(0x102);
                        push_rect(&mut h_acc, bounds);
                        h_acc.push_u64(rgba_to_u64(*color));
                        h_acc.push_u64(line_width.to_bits() as u64);
                    }
                    CanvasCommand::ClearRect { bounds } => {
                        h_acc.push_u64(0x103);
                        push_rect(&mut h_acc, bounds);
                    }
                    CanvasCommand::DrawLine {
                        p0,
                        p1,
                        color,
                        line_width,
                    } => {
                        h_acc.push_u64(0x104);
                        h_acc.push_u64(p0.0.to_bits() as u64);
                        h_acc.push_u64(p0.1.to_bits() as u64);
                        h_acc.push_u64(p1.0.to_bits() as u64);
                        h_acc.push_u64(p1.1.to_bits() as u64);
                        h_acc.push_u64(rgba_to_u64(*color));
                        h_acc.push_u64(line_width.to_bits() as u64);
                    }
                    CanvasCommand::DrawCircle {
                        center,
                        radius,
                        fill_color,
                        stroke_color,
                        line_width,
                    } => {
                        h_acc.push_u64(0x105);
                        h_acc.push_u64(center.0.to_bits() as u64);
                        h_acc.push_u64(center.1.to_bits() as u64);
                        h_acc.push_u64(radius.to_bits() as u64);
                        h_acc.push_u64(fill_color.map(rgba_to_u64).unwrap_or(0xdead_0003));
                        h_acc.push_u64(stroke_color.map(rgba_to_u64).unwrap_or(0xdead_0004));
                        h_acc.push_u64(line_width.to_bits() as u64);
                    }
                    CanvasCommand::DrawPath {
                        verbs,
                        fill_color,
                        stroke_color,
                        line_width,
                    } => {
                        h_acc.push_u64(0x106);
                        hash_verbs(&mut h_acc, verbs);
                        h_acc.push_u64(fill_color.map(rgba_to_u64).unwrap_or(0xdead_0005));
                        h_acc.push_u64(stroke_color.map(rgba_to_u64).unwrap_or(0xdead_0006));
                        h_acc.push_u64(line_width.to_bits() as u64);
                    }
                    CanvasCommand::Save => h_acc.push_u64(0x107),
                    CanvasCommand::Restore => h_acc.push_u64(0x108),
                    CanvasCommand::SetLineDash { segments, offset } => {
                        h_acc.push_u64(0x109);
                        h_acc.push_u64(segments.len() as u64);
                        for s in segments {
                            h_acc.push_u64(s.to_bits() as u64);
                        }
                        h_acc.push_u64(offset.to_bits() as u64);
                    }
                    CanvasCommand::SetLineCap(cap) => {
                        h_acc.push_u64(0x10A);
                        h_acc.push_u64(*cap as u64);
                    }
                    CanvasCommand::SetLineJoin(join) => {
                        h_acc.push_u64(0x10B);
                        h_acc.push_u64(*join as u64);
                    }
                    CanvasCommand::ClipPath { verbs } => {
                        h_acc.push_u64(0x10C);
                        hash_verbs(&mut h_acc, verbs);
                    }
                    CanvasCommand::FillText {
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
                        h_acc.push_u64(0x10D);
                        let _ = h_acc.write_str(text);
                        h_acc.push_u64(x.to_bits() as u64);
                        h_acc.push_u64(y.to_bits() as u64);
                        h_acc.push_u64(rgba_to_u64(*color));
                        h_acc.push_u64(font_size.to_bits() as u64);
                        let _ = h_acc.write_str(font_family);
                        h_acc.push_u64(*font_weight as u64);
                        h_acc.push_u64(*italic as u64);
                        h_acc.push_u64(*text_align as u64);
                        h_acc.push_u64(*text_baseline as u64);
                        h_acc.push_u64(max_width.map(f32::to_bits).unwrap_or(0) as u64);
                    }
                    CanvasCommand::StrokeText {
                        text,
                        x,
                        y,
                        color,
                        line_width,
                        font_size,
                        font_family,
                        font_weight,
                        italic,
                        text_align,
                        text_baseline,
                        max_width,
                        ..
                    } => {
                        h_acc.push_u64(0x10E);
                        let _ = h_acc.write_str(text);
                        h_acc.push_u64(x.to_bits() as u64);
                        h_acc.push_u64(y.to_bits() as u64);
                        h_acc.push_u64(rgba_to_u64(*color));
                        h_acc.push_u64(line_width.to_bits() as u64);
                        h_acc.push_u64(font_size.to_bits() as u64);
                        let _ = h_acc.write_str(font_family);
                        h_acc.push_u64(*font_weight as u64);
                        h_acc.push_u64(*italic as u64);
                        h_acc.push_u64(*text_align as u64);
                        h_acc.push_u64(*text_baseline as u64);
                        h_acc.push_u64(max_width.map(f32::to_bits).unwrap_or(0) as u64);
                    }
                }
            }
        }
        DrawCommand::PushBackdropFilter {
            bounds,
            radius,
            filter,
        } => {
            h_acc.push_u64(0xBF);
            push_rect(&mut h_acc, bounds);
            push_radius(&mut h_acc, radius);
            let _ = write!(h_acc, "{:?}", filter);
        }
        DrawCommand::PopBackdropFilter => {
            h_acc.push_u64(0xBF01);
        }
        other => {
            let _ = write!(h_acc, "{:?}", other);
        }
    }
    h_acc.0
}

#[allow(dead_code)]
fn compute_overlay_hash(
    list: &DisplayList,
    w: u32,
    h: u32,
    transparent_bg: bool,
    cursor_overlay: crate::CursorOverlay<'_>,
) -> u64 {
    #[cfg(feature = "mcp")]
    use std::fmt::Write as _;
    let mut h_acc = FnvFmtHasher(0xcbf2_9ce4_8422_2325);
    h_acc.push_u64(w as u64);
    h_acc.push_u64(h as u64);
    h_acc.push_u64(transparent_bg as u64);
    #[cfg(feature = "mcp")]
    if let Some((mc, _)) = cursor_overlay {
        if mc.fade_opacity > 0.001 {
            h_acc.push_u64(1);
            h_acc.push_u64(mc.current_x.to_bits() as u64);
            h_acc.push_u64(mc.current_y.to_bits() as u64);
            h_acc.push_u64(mc.fade_opacity.to_bits() as u64);
            h_acc.push_u64(mc.is_down as u64);
            let _ = write!(h_acc, "{:?}", mc.cursor_icon);
        }
    }
    #[cfg(not(feature = "mcp"))]
    let _ = cursor_overlay;
    h_acc.push_u64(list.commands().len() as u64);
    let mut acc = h_acc.0;
    for cmd in list.commands() {
        acc = hash_single_draw_command(cmd, acc);
    }
    acc
}

#[allow(clippy::too_many_arguments)]
pub(in crate::gtk_window) fn compute_overlay_tile_hashes(
    list: &DisplayList,
    w: u32,
    h: u32,
    transparent_bg: bool,
    cursor_overlay: crate::CursorOverlay<'_>,
    cols: usize,
    rows: usize,
    out_hashes: &mut Vec<u64>,
) {
    #[cfg(feature = "mcp")]
    use std::fmt::Write as _;
    out_hashes.clear();
    out_hashes.resize(
        cols * rows,
        0xcbf2_9ce4_8422_2325 ^ ((transparent_bg as u64) << 1),
    );
    let wf = w as f64;
    let hf = h as f64;
    let mut clip_stack: Vec<(f64, f64, f64, f64)> = vec![(0.0, 0.0, wf, hf)];
    let mut state_stack: Vec<u64> = vec![0x9e37_79b9_7f4a_7c15];
    let mut filter_pad_stack: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mut transform_stack: Vec<strata_primitives::geom::Matrix4x4> =
        vec![strata_primitives::geom::Matrix4x4::identity()];

    let mut mix_rect = |rx1: f64, ry1: f64, rx2: f64, ry2: f64, cmd_h: u64| {
        if rx2 <= rx1 || ry2 <= ry1 {
            return;
        }
        let c0 = ((rx1.floor().max(0.0) as usize) >> 6).min(cols - 1);
        let r0 = ((ry1.floor().max(0.0) as usize) >> 6).min(rows - 1);
        let c1 = (((rx2.ceil().max(1.0) as usize) - 1) >> 6).min(cols - 1);
        let r1 = (((ry2.ceil().max(1.0) as usize) - 1) >> 6).min(rows - 1);
        if c0 == 0 && c1 + 1 == cols && r0 == 0 && r1 + 1 == rows {
            for slot in out_hashes.iter_mut() {
                *slot = (*slot ^ cmd_h).wrapping_mul(0x100_0000_01b3);
            }
        } else {
            for r in r0..=r1 {
                let row_off = r * cols;
                for c in c0..=c1 {
                    let slot = &mut out_hashes[row_off + c];
                    *slot = (*slot ^ cmd_h).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
    };

    for cmd in list.commands() {
        let cur_state = *state_stack.last().unwrap_or(&0x9e37_79b9_7f4a_7c15);
        let (cx1, cy1, cx2, cy2) = *clip_stack.last().unwrap_or(&(0.0, 0.0, wf, hf));
        match cmd {
            DrawCommand::PushTransform { matrix } => {
                state_stack.push(hash_single_draw_command(cmd, cur_state));
                let cur_mat = transform_stack.last().copied().unwrap_or_default();
                transform_stack.push(cur_mat.multiply(matrix));
            }
            DrawCommand::PopTransform => {
                if transform_stack.len() > 1 {
                    transform_stack.pop();
                }
                if state_stack.len() > 1 {
                    state_stack.pop();
                }
            }
            DrawCommand::PushClip { bounds, .. } | DrawCommand::PushClipPath { bounds, .. } => {
                state_stack.push(hash_single_draw_command(cmd, cur_state));
                let (bx1, by1, bx2, by2) = if transform_stack.len() > 1 {
                    super::super::transform_paint_rect(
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
                clip_stack.push((cx1.max(bx1), cy1.max(by1), cx2.min(bx2), cy2.min(by2)));
            }
            DrawCommand::PopClip | DrawCommand::PopClipPath => {
                if clip_stack.len() > 1 {
                    clip_stack.pop();
                }
                if state_stack.len() > 1 {
                    state_stack.pop();
                }
            }
            DrawCommand::PushOpacity { .. }
            | DrawCommand::PushBlendMode { .. }
            | DrawCommand::PushIsolation { .. } => {
                // State-stack commands taint only the 64x64 tiles touched by child draw
                // commands inside the group, rather than invalidating the whole window.
                state_stack.push(hash_single_draw_command(cmd, cur_state));
            }
            DrawCommand::PopOpacity | DrawCommand::PopBlendMode | DrawCommand::PopIsolation => {
                if state_stack.len() > 1 {
                    state_stack.pop();
                }
            }
            DrawCommand::PushFilter { bounds, filter } => {
                let filter_h = hash_single_draw_command(cmd, cur_state);
                state_stack.push(filter_h);
                let (pl, pt, pr, pb) = super::super::filter_padding_insets(filter);
                filter_pad_stack.push((pl, pt, pr, pb));
                let (mut fx1, mut fy1, mut fx2, mut fy2) = (
                    bounds.x as f64 - pl - 4.0,
                    bounds.y as f64 - pt - 4.0,
                    (bounds.x + bounds.width) as f64 + pr + 4.0,
                    (bounds.y + bounds.height) as f64 + pb + 4.0,
                );
                if transform_stack.len() > 1 {
                    (fx1, fy1, fx2, fy2) = super::super::transform_paint_rect(
                        transform_stack.last().unwrap(),
                        fx1,
                        fy1,
                        fx2,
                        fy2,
                    );
                }
                mix_rect(
                    fx1.max(cx1).max(0.0),
                    fy1.max(cy1).max(0.0),
                    fx2.min(cx2).min(wf),
                    fy2.min(cy2).min(hf),
                    filter_h,
                );
            }
            DrawCommand::PopFilter => {
                filter_pad_stack.pop();
                if state_stack.len() > 1 {
                    state_stack.pop();
                }
            }
            DrawCommand::PushBackdropFilter { bounds, filter, .. } => {
                let bf_h = hash_single_draw_command(cmd, cur_state);
                let (pl, pt, pr, pb) = super::super::filter_padding_insets(filter);
                let (mut fx1, mut fy1, mut fx2, mut fy2) = (
                    bounds.x as f64 - pl - 4.0,
                    bounds.y as f64 - pt - 4.0,
                    (bounds.x + bounds.width) as f64 + pr + 4.0,
                    (bounds.y + bounds.height) as f64 + pb + 4.0,
                );
                if transform_stack.len() > 1 {
                    (fx1, fy1, fx2, fy2) = super::super::transform_paint_rect(
                        transform_stack.last().unwrap(),
                        fx1,
                        fy1,
                        fx2,
                        fy2,
                    );
                }
                mix_rect(
                    fx1.max(cx1).max(0.0),
                    fy1.max(cy1).max(0.0),
                    fx2.min(cx2).min(wf),
                    fy2.min(cy2).min(hf),
                    bf_h,
                );
            }
            DrawCommand::PopBackdropFilter => {}
            DrawCommand::DrawTextFragments { fragments } if fragments.is_empty() => {}
            _ => {
                let cmd_h = hash_single_draw_command(cmd, cur_state);
                let (mut bx1, mut by1, mut bx2, mut by2) = super::super::command_paint_rect(cmd)
                    .map(|(rx1, ry1, rx2, ry2)| {
                        if transform_stack.len() > 1 {
                            super::super::transform_paint_rect(
                                transform_stack.last().unwrap(),
                                rx1,
                                ry1,
                                rx2,
                                ry2,
                            )
                        } else {
                            (rx1, ry1, rx2, ry2)
                        }
                    })
                    .unwrap_or((cx1, cy1, cx2, cy2));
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
                mix_rect(
                    bx1.max(cx1).max(0.0),
                    by1.max(cy1).max(0.0),
                    bx2.min(cx2).min(wf),
                    by2.min(cy2).min(hf),
                    cmd_h,
                );
            }
        }
    }

    #[cfg(feature = "mcp")]
    if let Some((mc, _)) = cursor_overlay {
        if mc.fade_opacity > 0.001 {
            let mut ch = FnvFmtHasher(0x517c_c1b7_2722_0a95);
            ch.push_u64(mc.current_x.to_bits() as u64);
            ch.push_u64(mc.current_y.to_bits() as u64);
            ch.push_u64(mc.fade_opacity.to_bits() as u64);
            ch.push_u64(mc.is_down as u64);
            let _ = write!(ch, "{:?}", mc.cursor_icon);
            let cx = mc.current_x as f64;
            let cy = mc.current_y as f64;
            mix_rect(
                (cx - 32.0).max(0.0),
                (cy - 32.0).max(0.0),
                (cx + 32.0).min(wf),
                (cy + 32.0).min(hf),
                ch.0,
            );
        }
    }
    #[cfg(not(feature = "mcp"))]
    let _ = cursor_overlay;
}
