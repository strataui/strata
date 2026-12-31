use super::cairo_rounded_rect_radii;

fn box_blur_horizontal(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    let diam = (2 * radius + 1) as u32;
    let half = diam / 2;
    for y in 0..h {
        let row = y * w * 4;
        let mut sum_b = src[row] as u32 * (radius as u32 + 1);
        let mut sum_g = src[row + 1] as u32 * (radius as u32 + 1);
        let mut sum_r = src[row + 2] as u32 * (radius as u32 + 1);
        let mut sum_a = src[row + 3] as u32 * (radius as u32 + 1);
        for ix in 1..=radius {
            let p = row + ix.min(w - 1) * 4;
            sum_b += src[p] as u32;
            sum_g += src[p + 1] as u32;
            sum_r += src[p + 2] as u32;
            sum_a += src[p + 3] as u32;
        }
        for x in 0..w {
            let out = row + x * 4;
            dst[out] = ((sum_b + half) / diam) as u8;
            dst[out + 1] = ((sum_g + half) / diam) as u8;
            dst[out + 2] = ((sum_r + half) / diam) as u8;
            dst[out + 3] = ((sum_a + half) / diam) as u8;

            let left = row + x.saturating_sub(radius) * 4;
            let right = row + (x + radius + 1).min(w - 1) * 4;
            sum_b = sum_b + src[right] as u32 - src[left] as u32;
            sum_g = sum_g + src[right + 1] as u32 - src[left + 1] as u32;
            sum_r = sum_r + src[right + 2] as u32 - src[left + 2] as u32;
            sum_a = sum_a + src[right + 3] as u32 - src[left + 3] as u32;
        }
    }
}

fn box_blur_vertical(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    let diam = (2 * radius + 1) as u32;
    let half = diam / 2;
    for x in 0..w {
        let col0 = x * 4;
        let mut sum_b = src[col0] as u32 * (radius as u32 + 1);
        let mut sum_g = src[col0 + 1] as u32 * (radius as u32 + 1);
        let mut sum_r = src[col0 + 2] as u32 * (radius as u32 + 1);
        let mut sum_a = src[col0 + 3] as u32 * (radius as u32 + 1);
        for iy in 1..=radius {
            let p = iy.min(h - 1) * w * 4 + col0;
            sum_b += src[p] as u32;
            sum_g += src[p + 1] as u32;
            sum_r += src[p + 2] as u32;
            sum_a += src[p + 3] as u32;
        }
        for y in 0..h {
            let out = y * w * 4 + col0;
            dst[out] = ((sum_b + half) / diam) as u8;
            dst[out + 1] = ((sum_g + half) / diam) as u8;
            dst[out + 2] = ((sum_r + half) / diam) as u8;
            dst[out + 3] = ((sum_a + half) / diam) as u8;

            let top = y.saturating_sub(radius) * w * 4 + col0;
            let bot = (y + radius + 1).min(h - 1) * w * 4 + col0;
            sum_b = sum_b + src[bot] as u32 - src[top] as u32;
            sum_g = sum_g + src[bot + 1] as u32 - src[top + 1] as u32;
            sum_r = sum_r + src[bot + 2] as u32 - src[top + 2] as u32;
            sum_a = sum_a + src[bot + 3] as u32 - src[top + 3] as u32;
        }
    }
}

fn box_blur_3pass(buf: &mut [u8], w: usize, h: usize, radius: usize) {
    if radius == 0 || w == 0 || h == 0 {
        return;
    }
    let mut tmp = vec![0u8; buf.len()];
    for _ in 0..3 {
        box_blur_horizontal(buf, &mut tmp, w, h, radius);
        box_blur_vertical(&tmp, buf, w, h, radius);
    }
}

fn apply_color_filter_op_premul(buf: &mut [u8], op: strata_style::effects::FilterOp) {
    use strata_style::effects::FilterOp;
    match op {
        FilterOp::Blur(_) | FilterOp::DropShadow { .. } => {}
        FilterOp::Brightness(amount) => {
            let f = amount.max(0.0);
            for px in buf.chunks_exact_mut(4) {
                let a = px[3] as f32;
                px[0] = (px[0] as f32 * f).round().clamp(0.0, a) as u8;
                px[1] = (px[1] as f32 * f).round().clamp(0.0, a) as u8;
                px[2] = (px[2] as f32 * f).round().clamp(0.0, a) as u8;
            }
        }
        FilterOp::Contrast(amount) => {
            let f = amount.max(0.0);
            for px in buf.chunks_exact_mut(4) {
                let a = px[3] as f32;
                let mid = 0.5 * a;
                px[0] = ((px[0] as f32 - mid) * f + mid).round().clamp(0.0, a) as u8;
                px[1] = ((px[1] as f32 - mid) * f + mid).round().clamp(0.0, a) as u8;
                px[2] = ((px[2] as f32 - mid) * f + mid).round().clamp(0.0, a) as u8;
            }
        }
        FilterOp::Saturate(amount) => {
            let s = amount.max(0.0);
            for px in buf.chunks_exact_mut(4) {
                let a = px[3] as f32;
                let b = px[0] as f32;
                let g = px[1] as f32;
                let r = px[2] as f32;
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                px[0] = (lum + (b - lum) * s).round().clamp(0.0, a) as u8;
                px[1] = (lum + (g - lum) * s).round().clamp(0.0, a) as u8;
                px[2] = (lum + (r - lum) * s).round().clamp(0.0, a) as u8;
            }
        }
        FilterOp::Grayscale(amount) => {
            let t = amount.clamp(0.0, 1.0);
            for px in buf.chunks_exact_mut(4) {
                let a = px[3] as f32;
                let b = px[0] as f32;
                let g = px[1] as f32;
                let r = px[2] as f32;
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                px[0] = (b + (lum - b) * t).round().clamp(0.0, a) as u8;
                px[1] = (g + (lum - g) * t).round().clamp(0.0, a) as u8;
                px[2] = (r + (lum - r) * t).round().clamp(0.0, a) as u8;
            }
        }
        FilterOp::Invert(amount) => {
            let t = amount.clamp(0.0, 1.0);
            for px in buf.chunks_exact_mut(4) {
                let a = px[3] as f32;
                px[0] = (px[0] as f32 + (a - 2.0 * px[0] as f32) * t)
                    .round()
                    .clamp(0.0, a) as u8;
                px[1] = (px[1] as f32 + (a - 2.0 * px[1] as f32) * t)
                    .round()
                    .clamp(0.0, a) as u8;
                px[2] = (px[2] as f32 + (a - 2.0 * px[2] as f32) * t)
                    .round()
                    .clamp(0.0, a) as u8;
            }
        }
        FilterOp::Sepia(amount) => {
            let t = amount.clamp(0.0, 1.0);
            for px in buf.chunks_exact_mut(4) {
                let a = px[3] as f32;
                let b = px[0] as f32;
                let g = px[1] as f32;
                let r = px[2] as f32;
                let sr = (0.393 * r + 0.769 * g + 0.189 * b).min(a);
                let sg = (0.349 * r + 0.686 * g + 0.168 * b).min(a);
                let sb = (0.272 * r + 0.534 * g + 0.131 * b).min(a);
                px[0] = (b + (sb - b) * t).round().clamp(0.0, a) as u8;
                px[1] = (g + (sg - g) * t).round().clamp(0.0, a) as u8;
                px[2] = (r + (sr - r) * t).round().clamp(0.0, a) as u8;
            }
        }
        FilterOp::Opacity(amount) => {
            let f = amount.clamp(0.0, 1.0);
            for px in buf.chunks_exact_mut(4) {
                px[0] = (px[0] as f32 * f).round() as u8;
                px[1] = (px[1] as f32 * f).round() as u8;
                px[2] = (px[2] as f32 * f).round() as u8;
                px[3] = (px[3] as f32 * f).round() as u8;
            }
        }
        FilterOp::HueRotate(deg) => {
            let rad = deg.to_radians();
            let cos_a = rad.cos();
            let sin_a = rad.sin();
            let m00 = 0.213 + cos_a * 0.787 - sin_a * 0.213;
            let m01 = 0.715 - cos_a * 0.715 - sin_a * 0.715;
            let m02 = 0.072 - cos_a * 0.072 + sin_a * 0.928;
            let m10 = 0.213 - cos_a * 0.213 + sin_a * 0.143;
            let m11 = 0.715 + cos_a * 0.285 + sin_a * 0.140;
            let m12 = 0.072 - cos_a * 0.072 - sin_a * 0.283;
            let m20 = 0.213 - cos_a * 0.213 - sin_a * 0.787;
            let m21 = 0.715 - cos_a * 0.715 + sin_a * 0.715;
            let m22 = 0.072 + cos_a * 0.928 + sin_a * 0.072;
            for px in buf.chunks_exact_mut(4) {
                let a = px[3] as f32;
                let b = px[0] as f32;
                let g = px[1] as f32;
                let r = px[2] as f32;
                px[2] = (r * m00 + g * m01 + b * m02).round().clamp(0.0, a) as u8;
                px[1] = (r * m10 + g * m11 + b * m12).round().clamp(0.0, a) as u8;
                px[0] = (r * m20 + g * m21 + b * m22).round().clamp(0.0, a) as u8;
            }
        }
    }
}

/// Applies CSS `backdrop-filter` operations (3-pass separable Gaussian-approximating box blur,
/// saturate, brightness, contrast, etc.) to the underlying Cairo surface pixels inside `bounds`
/// clipped to `radius`, restoring the Cairo clip immediately so outer shadows and children are not clipped.
pub fn cairo_apply_backdrop_filter(
    cr: &cairo::Context,
    bounds: &strata_layout::Rect,
    radius: strata_style::types::BorderRadius,
    filter: &strata_style::effects::BackdropFilter,
) {
    if filter.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
        return;
    }

    let (d0x, d0y) = cr.user_to_device(bounds.x as f64, bounds.y as f64);
    let (d1x, d1y) = cr.user_to_device(
        (bounds.x + bounds.width) as f64,
        (bounds.y + bounds.height) as f64,
    );
    let bx1 = d0x.min(d1x);
    let by1 = d0y.min(d1y);
    let bx2 = d0x.max(d1x);
    let by2 = d0y.max(d1y);

    let dev_scale = ((bx2 - bx1) / bounds.width as f64).abs().max(1.0);
    let max_blur = filter.operations.iter().fold(0.0_f64, |acc, op| match op {
        strata_style::effects::FilterOp::Blur(r) => acc.max(*r as f64),
        _ => acc,
    });
    let pad = ((max_blur * dev_scale).ceil() as i32).clamp(0, 128);

    let (cx1, cy1, cx2, cy2) = if let Ok((ux1, uy1, ux2, uy2)) = cr.clip_extents() {
        let (dc0x, dc0y) = cr.user_to_device(ux1, uy1);
        let (dc1x, dc1y) = cr.user_to_device(ux2, uy2);
        (
            dc0x.min(dc1x).floor() as i32,
            dc0y.min(dc1y).floor() as i32,
            dc0x.max(dc1x).ceil() as i32,
            dc0y.max(dc1y).ceil() as i32,
        )
    } else {
        (i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2)
    };

    let sx1 = (bx1.floor() as i32 - pad).max(cx1);
    let sy1 = (by1.floor() as i32 - pad).max(cy1);
    let sx2 = (bx2.ceil() as i32 + pad).min(cx2);
    let sy2 = (by2.ceil() as i32 + pad).min(cy2);
    let sw = sx2 - sx1;
    let sh = sy2 - sy1;
    if sw <= 0 || sh <= 0 {
        return;
    }

    let mut snapshot = match cairo::ImageSurface::create(cairo::Format::ARgb32, sw, sh) {
        Ok(s) => s,
        Err(_) => return,
    };

    {
        let target = cr.target();
        target.flush();
        if let Ok(snap_cr) = cairo::Context::new(&snapshot) {
            snap_cr.set_operator(cairo::Operator::Source);
            let _ = snap_cr.set_source_surface(&target, -sx1 as f64, -sy1 as f64);
            let _ = snap_cr.paint();
        }
    }
    snapshot.flush();

    let w_us = sw as usize;
    let h_us = sh as usize;
    let stride = snapshot.stride() as usize;
    let mut buf = vec![0u8; w_us * h_us * 4];
    if let Ok(data) = snapshot.data() {
        for row in 0..h_us {
            let src_off = row * stride;
            let dst_off = row * w_us * 4;
            buf[dst_off..dst_off + w_us * 4].copy_from_slice(&data[src_off..src_off + w_us * 4]);
        }
    } else {
        return;
    }

    let first_px = [buf[0], buf[1], buf[2], buf[3]];
    let is_uniform = buf.chunks_exact(4).all(|px| px == first_px);
    let has_color_ops = filter
        .operations
        .iter()
        .any(|op| !matches!(*op, strata_style::effects::FilterOp::Blur(_)));

    // A uniform or transparent backdrop (e.g. HUD panels floating over a cleared <Canvas3D> hole)
    // blurs identically to itself, so skip the expensive 3-pass CPU box blur cleanly.
    if is_uniform && !has_color_ops {
        return;
    }

    for op in &filter.operations {
        match *op {
            strata_style::effects::FilterOp::Blur(radius_px) => {
                if !is_uniform {
                    let blur_r = ((radius_px as f64 * dev_scale).round() as usize).min(128);
                    if blur_r >= 1 {
                        box_blur_3pass(&mut buf, w_us, h_us, blur_r);
                    }
                }
            }
            other => apply_color_filter_op_premul(&mut buf, other),
        }
    }

    if let Ok(mut data) = snapshot.data() {
        for row in 0..h_us {
            let src_off = row * w_us * 4;
            let dst_off = row * stride;
            data[dst_off..dst_off + w_us * 4].copy_from_slice(&buf[src_off..src_off + w_us * 4]);
        }
    }
    snapshot.mark_dirty();

    let _ = cr.save();
    cairo_rounded_rect_radii(
        cr,
        bounds.x as f64,
        bounds.y as f64,
        bounds.width as f64,
        bounds.height as f64,
        radius,
    );
    cr.clip();
    cr.identity_matrix();
    cr.set_operator(cairo::Operator::Source);
    let _ = cr.set_source_surface(&snapshot, sx1 as f64, sy1 as f64);
    let _ = cr.paint();
    let _ = cr.restore();
}
