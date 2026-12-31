use super::{rect_overlaps_f64, rects_approx_eq, DisplayList, DrawCommand, OVERLAY_TILE_PX};

/// Verifies that a [`strata_render::compositor::ScrollBlitHint`] is 100% pixel-safe against
/// `list` (no non-flat background underneath a transparent scroller, no backdrop-filter/3D
/// viewport inside the scroller, and no stationary higher-z overlay painted on top).
pub(in crate::gtk_window) fn validate_scroll_blit_in_display_list(
    list: &DisplayList,
    hint: &strata_render::compositor::ScrollBlitHint,
    w: u32,
    h: u32,
    cursor_overlay: crate::CursorOverlay<'_>,
) -> bool {
    if hint.dx_px != 0 || hint.dy_px == 0 {
        return false;
    }
    let cb = hint.clip_bounds;
    if cb.width <= 4.0 || cb.height <= 4.0 {
        return false;
    }
    let cx1 = (cb.x as f64).max(0.0);
    let cy1 = (cb.y as f64).max(0.0);
    let cx2 = ((cb.x + cb.width) as f64).min(w as f64);
    let cy2 = ((cb.y + cb.height) as f64).min(h as f64);
    if cx2 <= cx1 + 4.0 || cy2 <= cy1 + 4.0 {
        return false;
    }
    #[cfg(feature = "mcp")]
    if let Some((mc, _)) = cursor_overlay {
        if mc.fade_opacity > 0.001
            && rect_overlaps_f64(
                (mc.current_x as f64) - 32.0,
                (mc.current_y as f64) - 32.0,
                (mc.current_x as f64) + 32.0,
                (mc.current_y as f64) + 32.0,
                cx1,
                cy1,
                cx2,
                cy2,
            )
        {
            return false;
        }
    }
    #[cfg(not(feature = "mcp"))]
    let _ = cursor_overlay;

    let mut clip_stack: Vec<bool> = Vec::new();
    let mut transform_depth = 0usize;
    let mut scroll_clip_depth = 0usize;
    let mut saw_scroll_clip = false;

    for cmd in list.commands() {
        match cmd {
            DrawCommand::PushTransform { .. } => {
                transform_depth += 1;
            }
            DrawCommand::PopTransform => {
                transform_depth = transform_depth.saturating_sub(1);
            }
            DrawCommand::PushClip { bounds, .. } => {
                let is_match = if scroll_clip_depth > 0 {
                    true
                } else if transform_depth == 0 && rects_approx_eq(*bounds, cb) {
                    saw_scroll_clip = true;
                    true
                } else {
                    false
                };
                if is_match {
                    scroll_clip_depth += 1;
                }
                clip_stack.push(is_match);
            }
            DrawCommand::PushClipPath { .. } => {
                let is_match = scroll_clip_depth > 0;
                if is_match {
                    scroll_clip_depth += 1;
                }
                clip_stack.push(is_match);
            }
            DrawCommand::PopClip | DrawCommand::PopClipPath => {
                if let Some(was_match) = clip_stack.pop() {
                    if was_match {
                        scroll_clip_depth = scroll_clip_depth.saturating_sub(1);
                    }
                }
            }
            DrawCommand::PushOpacity { .. }
            | DrawCommand::PopOpacity
            | DrawCommand::PushBlendMode { .. }
            | DrawCommand::PopBlendMode
            | DrawCommand::PushIsolation { .. }
            | DrawCommand::PopIsolation
            | DrawCommand::PopFilter
            | DrawCommand::PopBackdropFilter => {}
            DrawCommand::PushBackdropFilter { bounds, .. } => {
                if scroll_clip_depth > 0 {
                    return false;
                }
                if rect_overlaps_f64(
                    bounds.x as f64,
                    bounds.y as f64,
                    (bounds.x + bounds.width) as f64,
                    (bounds.y + bounds.height) as f64,
                    cx1,
                    cy1,
                    cx2,
                    cy2,
                ) {
                    return false;
                }
            }
            DrawCommand::PushFilter { bounds, .. } => {
                if scroll_clip_depth == 0
                    && rect_overlaps_f64(
                        bounds.x as f64 - 8.0,
                        bounds.y as f64 - 8.0,
                        (bounds.x + bounds.width) as f64 + 8.0,
                        (bounds.y + bounds.height) as f64 + 8.0,
                        cx1,
                        cy1,
                        cx2,
                        cy2,
                    )
                {
                    return false;
                }
            }
            DrawCommand::DrawViewport3D { bounds, .. } => {
                if scroll_clip_depth > 0
                    || rect_overlaps_f64(
                        bounds.x as f64,
                        bounds.y as f64,
                        (bounds.x + bounds.width) as f64,
                        (bounds.y + bounds.height) as f64,
                        cx1,
                        cy1,
                        cx2,
                        cy2,
                    )
                {
                    return false;
                }
            }
            _ => {
                if scroll_clip_depth > 0 {
                    continue;
                }
                if transform_depth > 0 {
                    return false;
                }
                let Some((rx1, ry1, rx2, ry2)) = super::super::command_paint_rect(cmd) else {
                    return false;
                };
                if !rect_overlaps_f64(rx1, ry1, rx2, ry2, cx1, cy1, cx2, cy2) {
                    continue;
                }
                if saw_scroll_clip {
                    // A stationary command outside the scroll clip paints ON TOP of the scroller.
                    return false;
                }
                if !hint.opaque_background {
                    // Beneath a non-opaque scroller, only flat shift-invariant solid fills covering
                    // the full interior are safe to memmove.
                    match cmd {
                        DrawCommand::DrawRect { bounds, .. } => {
                            if (bounds.x as f64) > cx1 + 0.5
                                || (bounds.y as f64) > cy1 + 0.5
                                || ((bounds.x + bounds.width) as f64) < cx2 - 0.5
                                || ((bounds.y + bounds.height) as f64) < cy2 - 0.5
                            {
                                return false;
                            }
                        }
                        DrawCommand::DrawRoundedRect {
                            bounds,
                            border_width,
                            ..
                        } => {
                            let in_x1 = (bounds.x + border_width.left) as f64;
                            let in_y1 = (bounds.y + border_width.top) as f64;
                            let in_x2 = (bounds.x + bounds.width - border_width.right) as f64;
                            let in_y2 = (bounds.y + bounds.height - border_width.bottom) as f64;
                            if in_x1 > cx1 + 0.5
                                || in_y1 > cy1 + 0.5
                                || in_x2 < cx2 - 0.5
                                || in_y2 < cy2 - 0.5
                            {
                                return false;
                            }
                        }
                        _ => return false,
                    }
                }
            }
        }
    }

    saw_scroll_clip
}

/// Shifts intact pixels inside `hint.clip_bounds` of `surf` vertically by `hint.dy_px` in-place
/// and rasterizes ONLY the newly exposed strip, corner/fractional edge bands, scrollbar thumb
/// repair region, and any `extra_dirty_rects` strictly outside the scrolled container.
///
/// Returns the list of damaged upload rectangles on success, or `None` if the shift cannot be
/// applied cleanly (caller falls back to normal tiled rasterization).
pub(in crate::gtk_window) fn apply_cairo_scroll_blit(
    surf: &mut cairo::ImageSurface,
    w: u32,
    h: u32,
    transparent_bg: bool,
    list: &DisplayList,
    hint: &strata_render::compositor::ScrollBlitHint,
    extra_dirty_rects: &[(u32, u32, u32, u32)],
    cursor_overlay: crate::CursorOverlay<'_>,
) -> Option<Vec<(u32, u32, u32, u32)>> {
    if hint.dx_px != 0 || hint.dy_px == 0 {
        return None;
    }
    let cb = hint.clip_bounds;
    let cx1_f = (cb.x.max(0.0).floor() as i32).clamp(0, w as i32);
    let cy1_f = (cb.y.max(0.0).floor() as i32).clamp(0, h as i32);
    let cx2_c = ((cb.x + cb.width).min(w as f32).ceil() as i32).clamp(0, w as i32);
    let cy2_c = ((cb.y + cb.height).min(h as f32).ceil() as i32).clamp(0, h as i32);

    let top_r = hint
        .clip_radius
        .top_left
        .max(hint.clip_radius.top_right)
        .max(0.0);
    let bot_r = hint
        .clip_radius
        .bottom_left
        .max(hint.clip_radius.bottom_right)
        .max(0.0);
    let bx1 = (cb.x.max(0.0).ceil() as i32).clamp(0, w as i32);
    let bx2 = ((cb.x + cb.width).min(w as f32).floor() as i32).clamp(0, w as i32);
    let by1 = ((cb.y + top_r).max(0.0).ceil() as i32).clamp(0, h as i32);
    let by2 = ((cb.y + cb.height - bot_r).min(h as f32).floor() as i32).clamp(0, h as i32);

    let shift_abs = hint.dy_px.abs();
    if bx2 <= bx1 || by2 <= by1 || shift_abs >= (by2 - by1) {
        return None;
    }

    // 1. Shift intact BGRA rows inside (bx1..bx2, by1..by2) in-place with zero Cairo/Pango work.
    surf.flush();
    let stride = surf.stride() as usize;
    {
        let Ok(mut data) = surf.data() else {
            return None;
        };
        let x_byte_start = (bx1 as usize) * 4;
        let row_copy_bytes = ((bx2 - bx1) as usize) * 4;
        let s = shift_abs as usize;
        let copy_h = (by2 - by1) as usize - s;
        if hint.dy_px < 0 {
            // Content shifted UP by `s` rows: copy top-to-bottom.
            for r in 0..copy_h {
                let src_off = ((by1 as usize) + s + r) * stride + x_byte_start;
                let dst_off = ((by1 as usize) + r) * stride + x_byte_start;
                data.copy_within(src_off..src_off + row_copy_bytes, dst_off);
            }
        } else {
            // Content shifted DOWN by `s` rows: copy bottom-to-top.
            for r in (0..copy_h).rev() {
                let src_off = ((by1 as usize) + r) * stride + x_byte_start;
                let dst_off = ((by1 as usize) + s + r) * stride + x_byte_start;
                data.copy_within(src_off..src_off + row_copy_bytes, dst_off);
            }
        }
    }
    surf.mark_dirty();

    // 2. Collect tight repaint rects: exposed strip + edge/corner bands + scrollbar thumb + outside tiles.
    let mut repaint_rects: Vec<(u32, u32, u32, u32)> =
        Vec::with_capacity(8 + extra_dirty_rects.len());
    let mut push_rect = |x1: i32, y1: i32, x2: i32, y2: i32| {
        let rx1 = x1.clamp(0, w as i32);
        let ry1 = y1.clamp(0, h as i32);
        let rx2 = x2.clamp(0, w as i32);
        let ry2 = y2.clamp(0, h as i32);
        if rx2 > rx1 && ry2 > ry1 {
            repaint_rects.push((
                rx1 as u32,
                ry1 as u32,
                (rx2 - rx1) as u32,
                (ry2 - ry1) as u32,
            ));
        }
    };

    if hint.dy_px < 0 {
        push_rect(bx1, by2 - shift_abs, bx2, by2);
    } else {
        push_rect(bx1, by1, bx2, by1 + shift_abs);
    }
    // Fractional/rounded edge bands around the interior blit box.
    if by1 > cy1_f {
        push_rect(cx1_f, cy1_f, cx2_c, by1);
    }
    if cy2_c > by2 {
        push_rect(cx1_f, by2, cx2_c, cy2_c);
    }
    if bx1 > cx1_f {
        push_rect(cx1_f, by1, bx1, by2);
    }
    if cx2_c > bx2 {
        push_rect(bx2, by1, cx2_c, by2);
    }

    // Scrollbar thumb repair rects: old thumb (both shifted ghost & original) + new thumb.
    let mut thumb_union: Option<(i32, i32, i32, i32)> = None;
    let mut include_thumb = |r: strata_layout::Rect, y_offset: i32| {
        let tx1 = (r.x.floor() as i32 - 6).max(cx1_f);
        let ty1 = ((r.y.floor() as i32) + y_offset - 2).max(cy1_f);
        let tx2 = ((r.x + r.width).ceil() as i32 + 4).min(cx2_c);
        let ty2 = (((r.y + r.height).ceil() as i32) + y_offset + 2).min(cy2_c);
        if tx2 > tx1 && ty2 > ty1 {
            thumb_union = Some(match thumb_union {
                Some((ux1, uy1, ux2, uy2)) => {
                    (ux1.min(tx1), uy1.min(ty1), ux2.max(tx2), uy2.max(ty2))
                }
                None => (tx1, ty1, tx2, ty2),
            });
        }
    };
    if let Some(old_tb) = hint.old_thumb_bounds {
        include_thumb(old_tb, hint.dy_px);
        include_thumb(old_tb, 0);
    }
    if let Some(new_tb) = hint.new_thumb_bounds {
        include_thumb(new_tb, 0);
    }
    if let Some((tx1, ty1, tx2, ty2)) = thumb_union {
        push_rect(tx1, ty1, tx2, ty2);
    }
    repaint_rects.extend_from_slice(extra_dirty_rects);

    // 3. Rasterize each tiny dirty rect with its OWN tight clip so Pango/Cairo culls 99% of commands.
    {
        let Ok(cr) = cairo::Context::new(&*surf) else {
            return None;
        };
        cr.set_font_options(&super::super::parity_font_options());
        for &(rx, ry, rw, rh) in &repaint_rects {
            let _ = cr.save();
            cr.rectangle(rx as f64, ry as f64, rw as f64, rh as f64);
            cr.clip();
            if transparent_bg {
                cr.set_operator(cairo::Operator::Clear);
                let _ = cr.paint();
            } else {
                cr.set_operator(cairo::Operator::Source);
                cr.set_source_rgb(0.035, 0.035, 0.043);
                let _ = cr.paint();
            }
            cr.set_operator(cairo::Operator::Over);
            super::super::render_display_list_to_cairo_with_dirty_tiles(&cr, list, true, None);
            #[cfg(feature = "mcp")]
            if let Some((mcp_cursor, theme)) = cursor_overlay {
                if mcp_cursor.fade_opacity > 0.001 {
                    theme.render_cairo(
                        &cr,
                        mcp_cursor.cursor_icon,
                        mcp_cursor.current_x,
                        mcp_cursor.current_y,
                        mcp_cursor.fade_opacity,
                        mcp_cursor.is_down,
                    );
                }
            }
            #[cfg(not(feature = "mcp"))]
            let _ = cursor_overlay;
            let _ = cr.restore();
        }
    }

    let mut upload_rects = Vec::with_capacity(1 + extra_dirty_rects.len());
    if cx2_c > cx1_f && cy2_c > cy1_f {
        upload_rects.push((
            cx1_f as u32,
            cy1_f as u32,
            (cx2_c - cx1_f) as u32,
            (cy2_c - cy1_f) as u32,
        ));
    }
    upload_rects.extend_from_slice(extra_dirty_rects);
    Some(upload_rects)
}

/// Marks all 64x64 overlay tiles intersecting `rects` into `dirty_tile_bits` and coalesces
/// contiguous runs into minimal `dirty_upload_rects`, returning the count of dirty tiles.
pub(in crate::gtk_window) fn mark_damage_rects_in_tile_grid(
    rects: &[strata_layout::Rect],
    w: u32,
    h: u32,
    cols: usize,
    rows: usize,
    dirty_tile_bits: &mut Vec<u64>,
    dirty_upload_rects: &mut Vec<(u32, u32, u32, u32)>,
) -> usize {
    let total_tiles = cols * rows;
    dirty_tile_bits.clear();
    dirty_tile_bits.resize(total_tiles.div_ceil(64), 0);
    dirty_upload_rects.clear();
    if w == 0 || h == 0 || cols == 0 || rows == 0 || rects.is_empty() {
        return 0;
    }
    let wf = w as f32;
    let hf = h as f32;
    for rect in rects {
        let rx1 = rect.x.max(0.0);
        let ry1 = rect.y.max(0.0);
        let rx2 = (rect.x + rect.width).min(wf);
        let ry2 = (rect.y + rect.height).min(hf);
        if rx2 <= rx1 || ry2 <= ry1 {
            continue;
        }
        let c0 = ((rx1.floor() as usize) >> 6).min(cols - 1);
        let r0 = ((ry1.floor() as usize) >> 6).min(rows - 1);
        let c1 = (((rx2.ceil().max(1.0) as usize) - 1) >> 6).min(cols - 1);
        let r1 = (((ry2.ceil().max(1.0) as usize) - 1) >> 6).min(rows - 1);
        for r in r0..=r1 {
            let row_off = r * cols;
            for c in c0..=c1 {
                let bit_idx = row_off + c;
                dirty_tile_bits[bit_idx >> 6] |= 1u64 << (bit_idx & 63);
            }
        }
    }
    let mut dirty_tiles_count = 0usize;
    for r in 0..rows {
        let row_off = r * cols;
        let mut c = 0usize;
        while c < cols {
            let idx = row_off + c;
            if (dirty_tile_bits[idx >> 6] & (1u64 << (idx & 63))) == 0 {
                c += 1;
                continue;
            }
            let c_start = c;
            while c < cols {
                let bit_idx = row_off + c;
                if (dirty_tile_bits[bit_idx >> 6] & (1u64 << (bit_idx & 63))) == 0 {
                    break;
                }
                dirty_tiles_count += 1;
                c += 1;
            }
            let rx = (c_start * OVERLAY_TILE_PX) as u32;
            let ry = (r * OVERLAY_TILE_PX) as u32;
            let rw = ((c * OVERLAY_TILE_PX) as u32).min(w) - rx;
            let rh = (((r + 1) * OVERLAY_TILE_PX) as u32).min(h) - ry;
            if let Some(prev) = dirty_upload_rects.last_mut() {
                if prev.0 == rx && prev.2 == rw && prev.1 + prev.3 == ry {
                    prev.3 += rh;
                    continue;
                }
            }
            dirty_upload_rects.push((rx, ry, rw, rh));
        }
    }
    dirty_tiles_count
}

/// Expands any dirty 64x64 tiles overlapping a `PushBackdropFilter` region (within `3 * blur_radius`)
/// so blurred panels sample freshly painted unblurred source pixels with zero tile-edge seams,
/// while leaving untouched panels and off-panel hovers strictly isolated to their dirty tiles (R6).
pub(in crate::gtk_window) fn expand_dirty_tiles_for_backdrop_filters(
    list: &DisplayList,
    punch_viewport_hole: bool,
    w: u32,
    h: u32,
    cols: usize,
    rows: usize,
    dirty_tile_bits: &mut Vec<u64>,
    dirty_upload_rects: &mut Vec<(u32, u32, u32, u32)>,
    initial_dirty_count: usize,
) -> usize {
    if punch_viewport_hole || initial_dirty_count == 0 || cols == 0 || rows == 0 {
        return initial_dirty_count;
    }
    let wf = w as f32;
    let hf = h as f32;
    let mut expanded_any = false;
    let mut transform_stack: Vec<strata_primitives::geom::Matrix4x4> =
        vec![strata_primitives::geom::Matrix4x4::identity()];

    for cmd in list.commands() {
        match cmd {
            DrawCommand::PushTransform { matrix } => {
                let cur = transform_stack.last().copied().unwrap_or_default();
                transform_stack.push(cur.multiply(matrix));
            }
            DrawCommand::PopTransform => {
                if transform_stack.len() > 1 {
                    transform_stack.pop();
                }
            }
            DrawCommand::PushBackdropFilter { bounds, filter, .. } => {
                if filter.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
                    continue;
                }
                let max_blur = filter.operations.iter().fold(0.0_f32, |acc, op| match op {
                    strata_style::effects::FilterOp::Blur(r) if r.is_finite() => acc.max(*r),
                    _ => acc,
                });
                let pad = (max_blur * 3.0).ceil().clamp(4.0, 192.0);
                let (bx1, by1, bx2, by2) = if transform_stack.len() > 1 {
                    let (tx1, ty1, tx2, ty2) = super::super::transform_paint_rect(
                        transform_stack.last().unwrap(),
                        bounds.x as f64,
                        bounds.y as f64,
                        (bounds.x + bounds.width) as f64,
                        (bounds.y + bounds.height) as f64,
                    );
                    (tx1 as f32, ty1 as f32, tx2 as f32, ty2 as f32)
                } else {
                    (
                        bounds.x,
                        bounds.y,
                        bounds.x + bounds.width,
                        bounds.y + bounds.height,
                    )
                };
                let rx1 = (bx1 - pad).max(0.0);
                let ry1 = (by1 - pad).max(0.0);
                let rx2 = (bx2 + pad).min(wf);
                let ry2 = (by2 + pad).min(hf);
                if rx2 <= rx1 || ry2 <= ry1 {
                    continue;
                }
                let c0 = ((rx1.floor() as usize) >> 6).min(cols - 1);
                let r0 = ((ry1.floor() as usize) >> 6).min(rows - 1);
                let c1 = (((rx2.ceil().max(1.0) as usize) - 1) >> 6).min(cols - 1);
                let r1 = (((ry2.ceil().max(1.0) as usize) - 1) >> 6).min(rows - 1);
                let mut overlaps_dirty = false;
                'probe: for r in r0..=r1 {
                    let row_off = r * cols;
                    for c in c0..=c1 {
                        let idx = row_off + c;
                        if (dirty_tile_bits[idx >> 6] & (1u64 << (idx & 63))) != 0 {
                            overlaps_dirty = true;
                            break 'probe;
                        }
                    }
                }
                if overlaps_dirty {
                    for r in r0..=r1 {
                        let row_off = r * cols;
                        for c in c0..=c1 {
                            let idx = row_off + c;
                            let mask = 1u64 << (idx & 63);
                            if (dirty_tile_bits[idx >> 6] & mask) == 0 {
                                dirty_tile_bits[idx >> 6] |= mask;
                                expanded_any = true;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    if !expanded_any {
        return initial_dirty_count;
    }
    dirty_upload_rects.clear();
    let mut dirty_tiles_count = 0usize;
    for r in 0..rows {
        let row_off = r * cols;
        let mut c = 0usize;
        while c < cols {
            let idx = row_off + c;
            if (dirty_tile_bits[idx >> 6] & (1u64 << (idx & 63))) == 0 {
                c += 1;
                continue;
            }
            let c_start = c;
            while c < cols {
                let bit_idx = row_off + c;
                if (dirty_tile_bits[bit_idx >> 6] & (1u64 << (bit_idx & 63))) == 0 {
                    break;
                }
                dirty_tiles_count += 1;
                c += 1;
            }
            let rx = (c_start * OVERLAY_TILE_PX) as u32;
            let ry = (r * OVERLAY_TILE_PX) as u32;
            let rw = ((c * OVERLAY_TILE_PX) as u32).min(w) - rx;
            let rh = (((r + 1) * OVERLAY_TILE_PX) as u32).min(h) - ry;
            if let Some(prev) = dirty_upload_rects.last_mut() {
                if prev.0 == rx && prev.2 == rw && prev.1 + prev.3 == ry {
                    prev.3 += rh;
                    continue;
                }
            }
            dirty_upload_rects.push((rx, ry, rw, rh));
        }
    }
    dirty_tiles_count
}
