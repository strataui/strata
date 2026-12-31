use super::{
    apply_cairo_scroll_blit, compute_overlay_tile_hashes,
    expand_dirty_tiles_for_backdrop_filters, mark_damage_rects_in_tile_grid,
    validate_scroll_blit_in_display_list, DisplayList, GtkGpuSurfaceState, OVERLAY_TILE_PX,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn rasterize_and_upload_overlay(
    state: &mut GtkGpuSurfaceState,
    list: &DisplayList,
    w: u32,
    h: u32,
    transparent_bg: bool,
    cursor_overlay: crate::CursorOverlay<'_>,
    punch_viewport_hole: bool,
    damage_rects: Option<&[strata_layout::Rect]>,
) -> bool {
    let scroll_blit_hint = super::super::PENDING_SCROLL_BLIT.with(|b| b.take());
    state.last_transparent_bg = transparent_bg;
    let needs_new_surf = state
        .overlay_surface
        .as_ref()
        .map(|(sw, sh, _)| *sw != w || *sh != h)
        .unwrap_or(true);
    if needs_new_surf {
        let Ok(surf) = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32)
        else {
            return false;
        };
        state.overlay_surface = Some((w, h, surf));
        state.tile_cols = 0;
        state.tile_rows = 0;
        state.last_tile_hashes.clear();
        state.last_mcp_cursor_rect = None;
    }

    let cols = (w as usize).div_ceil(OVERLAY_TILE_PX).max(1);
    let rows = (h as usize).div_ceil(OVERLAY_TILE_PX).max(1);
    let total_tiles = cols * rows;

    // R6: Keep 64x64 incremental dirty tiling active even under `PushBackdropFilter` by
    // expanding dirty regions overlapping a backdrop filter by `3 * blur_radius` so hovers
    // outside blurred panels skip blur completely while overlapping regions sample exact pixels.
    let allow_tile_cache = true;
    let can_incremental = allow_tile_cache
        && state.last_punch_viewport_hole == punch_viewport_hole
        && !needs_new_surf
        && state.overlay_uploaded
        && state.tile_cols == cols
        && state.tile_rows == rows
        && state.last_tile_hashes.len() == total_tiles;

    // R3: Compute the MCP cursor damage rect (old + new) so incremental 64x64 tiling stays
    // active when an MCP cursor is visible instead of forcing full-window rasterization.
    #[cfg(feature = "mcp")]
    let cur_mcp_rect = cursor_overlay.and_then(|(mc, _)| {
        (mc.fade_opacity > 0.001).then(|| {
            strata_layout::Rect::new(
                (mc.current_x - 32.0).max(0.0),
                (mc.current_y - 32.0).max(0.0),
                64.0,
                64.0,
            )
        })
    });
    #[cfg(not(feature = "mcp"))]
    let cur_mcp_rect: Option<strata_layout::Rect> = None;

    // Ultra-fast localized damage path (e.g., hover/transition, portal, or MCP cursor updates):
    // rasterize and upload ONLY the 64x64 tiles overlapping the mutated elements (+ old/new
    // MCP cursor bounds, expanded by `3 * blur_radius` if overlapping a `PushBackdropFilter`).
    if can_incremental && scroll_blit_hint.is_none() {
        if let Some(rects) = damage_rects {
            let mut merged_rects: Vec<strata_layout::Rect> =
                Vec::with_capacity(rects.len() + 2);
            merged_rects.extend_from_slice(rects);
            if let Some(prev_mc) = state.last_mcp_cursor_rect {
                merged_rects.push(prev_mc);
            }
            if let Some(cur_mc) = cur_mcp_rect {
                merged_rects.push(cur_mc);
            }
            if !merged_rects.is_empty() {
                let initial_dirty = mark_damage_rects_in_tile_grid(
                    &merged_rects,
                    w,
                    h,
                    cols,
                    rows,
                    &mut state.dirty_tile_bits,
                    &mut state.dirty_upload_rects,
                );
                let dirty_tiles_count = expand_dirty_tiles_for_backdrop_filters(
                    list,
                    punch_viewport_hole,
                    w,
                    h,
                    cols,
                    rows,
                    &mut state.dirty_tile_bits,
                    &mut state.dirty_upload_rects,
                    initial_dirty,
                );
                if dirty_tiles_count == 0 {
                    super::super::record_tile_cache_stats(0, total_tiles as u32);
                    state.last_mcp_cursor_rect = cur_mcp_rect;
                    return true;
                }
                if dirty_tiles_count * 4 <= total_tiles * 3 {
                    super::super::record_tile_cache_stats(
                        dirty_tiles_count as u32,
                        total_tiles as u32,
                    );
                    let Some((_, _, ref mut surf)) = state.overlay_surface else {
                        return false;
                    };
                    {
                        let Ok(cr) = cairo::Context::new(&*surf) else {
                            return false;
                        };
                        cr.set_font_options(&super::super::parity_font_options());
                        for &(rx, ry, rw, rh) in &state.dirty_upload_rects {
                            cr.rectangle(rx as f64, ry as f64, rw as f64, rh as f64);
                        }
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
                        super::super::render_display_list_to_cairo_with_dirty_tiles(
                            &cr,
                            list,
                            punch_viewport_hole,
                            Some((&state.dirty_tile_bits, cols, rows)),
                        );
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
                    }
                    surf.flush();
                    let stride = surf.stride() as usize;
                    let Ok(data) = surf.data() else {
                        return false;
                    };
                    state.presenter.upload_ui_overlay_bgra_rects(
                        w,
                        h,
                        stride,
                        &data,
                        &state.dirty_upload_rects,
                        &mut state.upload_scratch,
                    );
                    // Invalidate only the patched tile hashes so a subsequent full tile-hash
                    // pass stays 100% consistent without re-hashing clean tiles now.
                    for (idx, h_slot) in state.last_tile_hashes.iter_mut().enumerate() {
                        if (state.dirty_tile_bits[idx >> 6] & (1u64 << (idx & 63))) != 0 {
                            *h_slot = h_slot.wrapping_add(0x9e37_79b9_7f4a_7c15) ^ 1;
                        }
                    }
                    state.last_overlay_hash = None;
                    state.last_mcp_cursor_rect = cur_mcp_rect;
                    return true;
                }
            }
        }
    }

    if can_incremental {
        compute_overlay_tile_hashes(
            list,
            w,
            h,
            transparent_bg,
            cursor_overlay,
            cols,
            rows,
            &mut state.new_tile_hashes,
        );
        state.dirty_tile_bits.clear();
        state.dirty_tile_bits.resize(total_tiles.div_ceil(64), 0);
        state.dirty_upload_rects.clear();
        let mut dirty_tiles_count = 0usize;
        for r in 0..rows {
            let row_off = r * cols;
            let mut c = 0usize;
            while c < cols {
                let idx = row_off + c;
                if state.new_tile_hashes[idx] == state.last_tile_hashes[idx] {
                    c += 1;
                    continue;
                }
                let c_start = c;
                while c < cols
                    && state.new_tile_hashes[row_off + c] != state.last_tile_hashes[row_off + c]
                {
                    let bit_idx = row_off + c;
                    state.dirty_tile_bits[bit_idx >> 6] |= 1u64 << (bit_idx & 63);
                    dirty_tiles_count += 1;
                    c += 1;
                }
                let rx = (c_start * OVERLAY_TILE_PX) as u32;
                let ry = (r * OVERLAY_TILE_PX) as u32;
                let rw = ((c * OVERLAY_TILE_PX) as u32).min(w) - rx;
                let rh = (((r + 1) * OVERLAY_TILE_PX) as u32).min(h) - ry;
                if let Some(prev) = state.dirty_upload_rects.last_mut() {
                    if prev.0 == rx && prev.2 == rw && prev.1 + prev.3 == ry {
                        prev.3 += rh;
                        continue;
                    }
                }
                state.dirty_upload_rects.push((rx, ry, rw, rh));
            }
        }

        dirty_tiles_count = expand_dirty_tiles_for_backdrop_filters(
            list,
            punch_viewport_hole,
            w,
            h,
            cols,
            rows,
            &mut state.dirty_tile_bits,
            &mut state.dirty_upload_rects,
            dirty_tiles_count,
        );

        super::super::record_tile_cache_stats(dirty_tiles_count as u32, total_tiles as u32);
        if dirty_tiles_count == 0 {
            state.last_mcp_cursor_rect = cur_mcp_rect;
            return true;
        }

        // Fast scroll-blit path: shift intact scrolled interior pixels in-place and rasterize
        // only the tiny newly exposed edge strip + scrollbar thumb (+ any unrelated dirty tiles).
        if let Some(hint) = scroll_blit_hint {
            if validate_scroll_blit_in_display_list(list, &hint, w, h, cursor_overlay) {
                let cb = hint.clip_bounds;
                let sx1 = cb.x.max(0.0).floor() as u32;
                let sy1 = cb.y.max(0.0).floor() as u32;
                let sx2 = (cb.x + cb.width).min(w as f32).ceil() as u32;
                let sy2 = (cb.y + cb.height).min(h as f32).ceil() as u32;
                let mut extra_outside: Vec<(u32, u32, u32, u32)> = Vec::new();
                let mut partial_border_conflict = false;
                for r in 0..rows {
                    let ty1 = (r * OVERLAY_TILE_PX) as u32;
                    let ty2 = (((r + 1) * OVERLAY_TILE_PX) as u32).min(h);
                    let row_off = r * cols;
                    for c in 0..cols {
                        let idx = row_off + c;
                        if state.new_tile_hashes[idx] == state.last_tile_hashes[idx] {
                            continue;
                        }
                        let tx1 = (c * OVERLAY_TILE_PX) as u32;
                        let tx2 = (((c + 1) * OVERLAY_TILE_PX) as u32).min(w);
                        let overlaps_scroll = tx1 < sx2 && tx2 > sx1 && ty1 < sy2 && ty2 > sy1;
                        if !overlaps_scroll {
                            extra_outside.push((tx1, ty1, tx2 - tx1, ty2 - ty1));
                        } else if extra_outside.len() > 32 {
                            partial_border_conflict = true;
                            break;
                        }
                    }
                    if partial_border_conflict {
                        break;
                    }
                }
                if !partial_border_conflict {
                    if let Some((_, _, ref mut surf)) = state.overlay_surface {
                        if let Some(upload_rects) = apply_cairo_scroll_blit(
                            surf,
                            w,
                            h,
                            transparent_bg,
                            list,
                            &hint,
                            &extra_outside,
                            cursor_overlay,
                        ) {
                            surf.flush();
                            let stride = surf.stride() as usize;
                            if let Ok(data) = surf.data() {
                                state.presenter.upload_ui_overlay_bgra_rects(
                                    w,
                                    h,
                                    stride,
                                    &data,
                                    &upload_rects,
                                    &mut state.upload_scratch,
                                );
                                std::mem::swap(
                                    &mut state.last_tile_hashes,
                                    &mut state.new_tile_hashes,
                                );
                                state.last_overlay_hash = None;
                                state.last_mcp_cursor_rect = cur_mcp_rect;
                                return true;
                            }
                        }
                    }
                }
            }
        }

        if dirty_tiles_count * 4 <= total_tiles * 3 {
            let Some((_, _, ref mut surf)) = state.overlay_surface else {
                return false;
            };
            {
                let Ok(cr) = cairo::Context::new(&*surf) else {
                    return false;
                };
                cr.set_font_options(&super::super::parity_font_options());
                for &(rx, ry, rw, rh) in &state.dirty_upload_rects {
                    cr.rectangle(rx as f64, ry as f64, rw as f64, rh as f64);
                }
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
                super::super::render_display_list_to_cairo_with_dirty_tiles(
                    &cr,
                    list,
                    punch_viewport_hole,
                    Some((&state.dirty_tile_bits, cols, rows)),
                );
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
            }
            surf.flush();
            let stride = surf.stride() as usize;
            let Ok(data) = surf.data() else {
                return false;
            };
            state.presenter.upload_ui_overlay_bgra_rects(
                w,
                h,
                stride,
                &data,
                &state.dirty_upload_rects,
                &mut state.upload_scratch,
            );
            std::mem::swap(&mut state.last_tile_hashes, &mut state.new_tile_hashes);
            state.last_overlay_hash = None;
            state.last_mcp_cursor_rect = cur_mcp_rect;
            return true;
        }
        // Full-frame fallback after >75% of tiles were dirty: report 0% tile cache hit accurately (R7).
        super::super::record_tile_cache_stats(total_tiles as u32, total_tiles as u32);
    } else if allow_tile_cache {
        compute_overlay_tile_hashes(
            list,
            w,
            h,
            transparent_bg,
            cursor_overlay,
            cols,
            rows,
            &mut state.new_tile_hashes,
        );
        super::super::record_tile_cache_stats(total_tiles as u32, total_tiles as u32);
    } else {
        super::super::record_tile_cache_stats(total_tiles as u32, total_tiles as u32);
    }

    let Some((_, _, ref mut surf)) = state.overlay_surface else {
        return false;
    };
    {
        let Ok(cr) = cairo::Context::new(&*surf) else {
            return false;
        };
        cr.set_font_options(&super::super::parity_font_options());
        if transparent_bg {
            cr.set_operator(cairo::Operator::Clear);
            let _ = cr.paint();
        } else {
            cr.set_operator(cairo::Operator::Source);
            cr.set_source_rgb(0.035, 0.035, 0.043);
            let _ = cr.paint();
        }
        cr.set_operator(cairo::Operator::Over);
        super::super::render_display_list_to_cairo_impl(&cr, list, punch_viewport_hole);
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
    }
    surf.flush();
    let stride = surf.stride() as usize;
    let row_bytes = (w as usize) * 4;
    let Ok(data) = surf.data() else {
        return false;
    };
    if stride == row_bytes {
        state
            .presenter
            .upload_ui_overlay_bgra(w, h, &data[..row_bytes * (h as usize)]);
    } else {
        state.upload_scratch.resize(row_bytes * (h as usize), 0);
        for row in 0..(h as usize) {
            let src_off = row * stride;
            let dst_off = row * row_bytes;
            state.upload_scratch[dst_off..dst_off + row_bytes]
                .copy_from_slice(&data[src_off..src_off + row_bytes]);
        }
        state
            .presenter
            .upload_ui_overlay_bgra(w, h, &state.upload_scratch);
    }
    if allow_tile_cache {
        state.tile_cols = cols;
        state.tile_rows = rows;
        std::mem::swap(&mut state.last_tile_hashes, &mut state.new_tile_hashes);
    } else {
        state.tile_cols = 0;
        state.tile_rows = 0;
        state.last_tile_hashes.clear();
    }
    state.last_punch_viewport_hole = punch_viewport_hole;
    state.last_overlay_hash = None;
    state.last_mcp_cursor_rect = cur_mcp_rect;
    true
}
