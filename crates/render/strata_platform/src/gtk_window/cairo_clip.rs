use super::{
    render_display_list_to_cairo_impl, DisplayList, DrawCommand,
};

/// Executes a Strata DisplayList into a Cairo graphics context with full typography and vector support.
pub fn render_display_list_to_cairo(cr: &cairo::Context, list: &DisplayList) {
    render_display_list_to_cairo_impl(cr, list, false);
}

pub(super) fn compute_opacity_group_clip(rest: &[DrawCommand]) -> Option<(f64, f64, f64, f64)> {
    let mut depth = 1usize;
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for cmd in rest {
        match cmd {
            DrawCommand::PushOpacity { .. } => depth += 1,
            DrawCommand::PopOpacity => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            DrawCommand::PushTransform { .. } | DrawCommand::DrawViewport3D { .. } => {
                return None;
            }
            _ => {
                if let Some((bx1, by1, bx2, by2)) = command_paint_rect(cmd) {
                    if bx2 > bx1 && by2 > by1 {
                        min_x = min_x.min(bx1 as f32);
                        min_y = min_y.min(by1 as f32);
                        max_x = max_x.max(bx2 as f32);
                        max_y = max_y.max(by2 as f32);
                    }
                }
            }
        }
    }
    if min_x < max_x && min_y < max_y {
        let pad = 8.0f64;
        let x = (min_x as f64 - pad).floor();
        let y = (min_y as f64 - pad).floor();
        let w = ((max_x as f64 + pad).ceil() - x).max(1.0);
        let h = ((max_y as f64 + pad).ceil() - y).max(1.0);
        Some((x, y, w, h))
    } else {
        None
    }
}

/// Computes `(pad_left, pad_top, pad_right, pad_bottom)` inflation required for a CSS filter
/// chain (`blur(r)` inflates by `r * 3.0` for 3-sigma Gaussian support; `drop-shadow` inflates
/// by offset + `blur_radius * 3.0`).
pub(crate) fn filter_padding_insets(
    filter: &strata_style::effects::BackdropFilter,
) -> (f64, f64, f64, f64) {
    let mut left = 0.0f64;
    let mut top = 0.0f64;
    let mut right = 0.0f64;
    let mut bottom = 0.0f64;
    for op in &filter.operations {
        match *op {
            strata_style::effects::FilterOp::Blur(radius) => {
                let spread = (radius.max(0.0) as f64) * 3.0;
                left += spread;
                top += spread;
                right += spread;
                bottom += spread;
            }
            strata_style::effects::FilterOp::DropShadow {
                offset_x,
                offset_y,
                blur_radius,
                ..
            } => {
                let spread = (blur_radius.max(0.0) as f64) * 3.0;
                let ox = offset_x as f64;
                let oy = offset_y as f64;
                left = left.max(spread - ox.min(0.0));
                right = right.max(spread + ox.max(0.0));
                top = top.max(spread - oy.min(0.0));
                bottom = bottom.max(spread + oy.max(0.0));
            }
            _ => {}
        }
    }
    (left, top, right, bottom)
}

pub(super) fn compute_isolation_group_clip(rest: &[DrawCommand]) -> Option<(f64, f64, f64, f64)> {
    let mut depth = 1usize;
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for cmd in rest {
        match cmd {
            DrawCommand::PushIsolation { .. } => depth += 1,
            DrawCommand::PopIsolation => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            DrawCommand::PushTransform { .. } | DrawCommand::DrawViewport3D { .. } => {
                return None;
            }
            DrawCommand::PushFilter { bounds, filter } => {
                let (pl, pt, pr, pb) = filter_padding_insets(filter);
                min_x = min_x.min(bounds.x - pl as f32);
                min_y = min_y.min(bounds.y - pt as f32);
                max_x = max_x.max(bounds.x + bounds.width + pr as f32);
                max_y = max_y.max(bounds.y + bounds.height + pb as f32);
            }
            _ => {
                if let Some((bx1, by1, bx2, by2)) = command_paint_rect(cmd) {
                    if bx2 > bx1 && by2 > by1 {
                        min_x = min_x.min(bx1 as f32);
                        min_y = min_y.min(by1 as f32);
                        max_x = max_x.max(bx2 as f32);
                        max_y = max_y.max(by2 as f32);
                    }
                }
            }
        }
    }
    if min_x < max_x && min_y < max_y {
        let pad = 8.0f64;
        let x = (min_x as f64 - pad).floor();
        let y = (min_y as f64 - pad).floor();
        let w = ((max_x as f64 + pad).ceil() - x).max(1.0);
        let h = ((max_y as f64 + pad).ceil() - y).max(1.0);
        Some((x, y, w, h))
    } else {
        None
    }
}

pub(super) fn compute_filter_group_clip(
    bounds: strata_layout::Rect,
    filter: &strata_style::effects::BackdropFilter,
    rest: &[DrawCommand],
) -> Option<(f64, f64, f64, f64)> {
    let (pl, pt, pr, pb) = filter_padding_insets(filter);
    let mut min_x = bounds.x as f64;
    let mut min_y = bounds.y as f64;
    let mut max_x = (bounds.x + bounds.width) as f64;
    let mut max_y = (bounds.y + bounds.height) as f64;
    let mut depth = 1usize;
    for cmd in rest {
        match cmd {
            DrawCommand::PushFilter { .. } => depth += 1,
            DrawCommand::PopFilter => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            DrawCommand::PushTransform { .. } | DrawCommand::DrawViewport3D { .. } => {
                return None;
            }
            _ => {
                if let Some((bx1, by1, bx2, by2)) = command_paint_rect(cmd) {
                    if bx2 > bx1 && by2 > by1 {
                        min_x = min_x.min(bx1);
                        min_y = min_y.min(by1);
                        max_x = max_x.max(bx2);
                        max_y = max_y.max(by2);
                    }
                }
            }
        }
    }
    if min_x < max_x && min_y < max_y {
        let pad = 4.0f64;
        let x = (min_x - pl - pad).floor();
        let y = (min_y - pt - pad).floor();
        let w = ((max_x + pr + pad).ceil() - x).max(1.0);
        let h = ((max_y + pb + pad).ceil() - y).max(1.0);
        Some((x, y, w, h))
    } else {
        None
    }
}

#[inline]
pub(super) fn rect_overlaps_dirty_tiles(
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    bits: &[u64],
    cols: usize,
    rows: usize,
) -> bool {
    if cols == 0 || rows == 0 || x2 <= 0.0 || y2 <= 0.0 || x2 <= x1 || y2 <= y1 {
        return false;
    }
    let c0 = ((x1.floor().max(0.0) as usize) >> 6).min(cols - 1);
    let r0 = ((y1.floor().max(0.0) as usize) >> 6).min(rows - 1);
    let c1 = (((x2.ceil().max(1.0) as usize) - 1) >> 6).min(cols - 1);
    let r1 = (((y2.ceil().max(1.0) as usize) - 1) >> 6).min(rows - 1);
    if c0 > c1 || r0 > r1 {
        return false;
    }
    for r in r0..=r1 {
        let row_base = r * cols;
        for c in c0..=c1 {
            let idx = row_base + c;
            if (bits[idx >> 6] & (1u64 << (idx & 63))) != 0 {
                return true;
            }
        }
    }
    false
}

#[inline]
pub(super) fn command_paint_rect(cmd: &DrawCommand) -> Option<(f64, f64, f64, f64)> {
    match cmd {
        DrawCommand::DrawShadow { bounds, shadow, .. } => {
            let ext =
                (shadow.blur_radius.max(0.0) * 2.5 + shadow.spread_radius.max(0.0) + 12.0) as f64;
            let sx1 = bounds.x as f64 + shadow.offset_x.min(0.0) as f64 - ext;
            let sy1 = bounds.y as f64 + shadow.offset_y.min(0.0) as f64 - ext;
            let sx2 = (bounds.x + bounds.width) as f64 + shadow.offset_x.max(0.0) as f64 + ext;
            let sy2 = (bounds.y + bounds.height) as f64 + shadow.offset_y.max(0.0) as f64 + ext;
            Some((sx1, sy1, sx2, sy2))
        }
        DrawCommand::DrawText {
            origin,
            bounds_width,
            bounds_height,
            text,
            font_size,
            line_height,
            is_monospace,
            ..
        } => {
            let (est_w, est_h) = strata_render::compositor::draw_text_paint_size(
                text,
                *bounds_width,
                *bounds_height,
                *font_size,
                *line_height,
                *is_monospace,
            );
            let w = est_w as f64;
            let h = est_h as f64;
            let pad = 16.0f64;
            Some((
                origin.0 as f64 - pad,
                origin.1 as f64 - pad,
                origin.0 as f64 + w + pad,
                origin.1 as f64 + h + pad,
            ))
        }
        _ => cmd.bounds().map(|b| {
            let pad = 12.0f64;
            (
                b.x as f64 - pad,
                b.y as f64 - pad,
                (b.x + b.width) as f64 + pad,
                (b.y + b.height) as f64 + pad,
            )
        }),
    }
}

#[inline]
pub(super) fn transform_paint_rect(
    mat: &strata_primitives::geom::Matrix4x4,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
) -> (f64, f64, f64, f64) {
    let m = &mat.m;
    let corners = [(x1, y1), (x2, y1), (x1, y2), (x2, y2)];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (x, y) in corners {
        let tx = (m[0] as f64) * x + (m[4] as f64) * y + (m[12] as f64);
        let ty = (m[1] as f64) * x + (m[5] as f64) * y + (m[13] as f64);
        min_x = min_x.min(tx);
        min_y = min_y.min(ty);
        max_x = max_x.max(tx);
        max_y = max_y.max(ty);
    }
    (min_x, min_y, max_x, max_y)
}

pub(super) fn cached_png_cairo_surface(image: &strata_layout::ImageResource) -> Option<cairo::ImageSurface> {
    struct CachedPngEntry {
        arc: std::sync::Arc<Vec<u8>>,
        surface: cairo::ImageSurface,
    }
    thread_local! {
        static PNG_DECODE_CACHE: std::cell::RefCell<Vec<CachedPngEntry>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    const MAX_CACHED_PNGS: usize = 64;
    if image.data.is_empty() {
        return None;
    }
    if let Some(hit) = PNG_DECODE_CACHE.with(|cache| {
        let cache = cache.borrow();
        cache
            .iter()
            .find(|entry| std::sync::Arc::ptr_eq(&entry.arc, &image.data))
            .map(|entry| entry.surface.clone())
    }) {
        return Some(hit);
    }
    let surface = match cairo::ImageSurface::create_from_png(&mut std::io::Cursor::new(&image.data[..])) {
        Ok(s) => s,
        Err(_) => {
            let (w, h, rgba) =
                strata_render::decode_image_to_rgba8(&image.data, image.width, image.height)?;
            let mut s = cairo::ImageSurface::create(
                cairo::Format::ARgb32,
                i32::try_from(w).ok()?,
                i32::try_from(h).ok()?,
            )
            .ok()?;
            let stride = s.stride() as usize;
            {
                let mut data = s.data().ok()?;
                let w_usize = w as usize;
                let h_usize = h as usize;
                for y in 0..h_usize {
                    let dst_row = &mut data[y * stride..y * stride + w_usize * 4];
                    let src_row = &rgba[y * w_usize * 4..(y + 1) * w_usize * 4];
                    for x in 0..w_usize {
                        let si = x * 4;
                        let r = src_row[si] as u32;
                        let g = src_row[si + 1] as u32;
                        let b = src_row[si + 2] as u32;
                        let a = src_row[si + 3] as u32;
                        // Premultiply RGB by alpha for Cairo ARGB32 (native-endian 0xAARRGGBB).
                        let pr = (r * a + 127) / 255;
                        let pg = (g * a + 127) / 255;
                        let pb = (b * a + 127) / 255;
                        let px = (a << 24) | (pr << 16) | (pg << 8) | pb;
                        dst_row[si..si + 4].copy_from_slice(&px.to_ne_bytes());
                    }
                }
            }
            s
        }
    };
    if image.data.len() <= 16 * 1024 * 1024 {
        PNG_DECODE_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() >= MAX_CACHED_PNGS {
                cache.remove(0);
            }
            cache.push(CachedPngEntry {
                arc: std::sync::Arc::clone(&image.data),
                surface: surface.clone(),
            });
        });
    }
    Some(surface)
}
