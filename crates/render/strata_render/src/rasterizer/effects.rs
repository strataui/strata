use super::{sd_rounded_rect, sdf_coverage, FrameBuffer};
use strata_layout::Rect;

/// Computes 3 box-blur half-radii approximating a Gaussian with standard deviation `sigma`.
fn fill_gaussian_kernel(kernel: &mut Vec<f32>, radius: f32) -> isize {
    let radius_clamped = radius.min(64.0);
    let sigma = (radius_clamped * 0.5).max(0.5);
    let n = 3.0f32;
    let w_ideal = ((12.0 * sigma * sigma / n) + 1.0).sqrt();
    let mut wl = (w_ideal.floor() as usize).max(1);
    if wl % 2 == 0 {
        wl = wl.saturating_sub(1).max(1);
    }
    let wu = wl + 2;
    let m_ideal =
        (12.0 * sigma * sigma - n * (wl * wl) as f32 - 4.0 * n * wl as f32 - 3.0 * n)
            / (-4.0 * wl as f32 - 4.0);
    let m = m_ideal.round().clamp(0.0, n) as usize;
    let r0 = (if 0 < m { wl } else { wu } / 2) as f32;
    let r1 = (if 1 < m { wl } else { wu } / 2) as f32;
    let r2 = (if 2 < m { wl } else { wu } / 2) as f32;
    kernel.clear();
    if kernel.capacity() < 3 {
        kernel.reserve(3 - kernel.capacity());
    }
    kernel.push(r0);
    kernel.push(r1);
    kernel.push(r2);
    r2.max(1.0) as isize
}

/// Runs a single O(rw * rh) horizontal sliding-window box blur (`src -> dst`) with edge clamping.
#[inline]
fn box_blur_h_rgba(src: &[f32], dst: &mut [f32], rw: usize, rh: usize, radius: usize) {
    if radius == 0 || rw == 0 || rh == 0 {
        dst[..rw * rh * 4].copy_from_slice(&src[..rw * rh * 4]);
        return;
    }
    let r = radius.min(rw.saturating_sub(1).max(1));
    let inv = 1.0 / (2 * r + 1) as f32;
    let max_x = rw - 1;
    for y in 0..rh {
        let row = y * rw * 4;
        let first_i = row;
        let last_i = row + max_x * 4;
        let mut acc0 = src[first_i] * (r + 1) as f32;
        let mut acc1 = src[first_i + 1] * (r + 1) as f32;
        let mut acc2 = src[first_i + 2] * (r + 1) as f32;
        let mut acc3 = src[first_i + 3] * (r + 1) as f32;
        for j in 1..=r {
            let si = row + j.min(max_x) * 4;
            acc0 += src[si];
            acc1 += src[si + 1];
            acc2 += src[si + 2];
            acc3 += src[si + 3];
        }
        for x in 0..rw {
            let di = row + x * 4;
            dst[di] = acc0 * inv;
            dst[di + 1] = acc1 * inv;
            dst[di + 2] = acc2 * inv;
            dst[di + 3] = acc3 * inv;

            let rem_i = if x >= r { row + (x - r) * 4 } else { first_i };
            let add_x = x + r + 1;
            let add_i = if add_x <= max_x {
                row + add_x * 4
            } else {
                last_i
            };
            acc0 += src[add_i] - src[rem_i];
            acc1 += src[add_i + 1] - src[rem_i + 1];
            acc2 += src[add_i + 2] - src[rem_i + 2];
            acc3 += src[add_i + 3] - src[rem_i + 3];
        }
    }
}

/// Runs a single O(rw * rh) vertical sliding-window box blur (`src -> dst`) with edge clamping.
#[inline]
fn box_blur_v_rgba(src: &[f32], dst: &mut [f32], rw: usize, rh: usize, radius: usize) {
    if radius == 0 || rw == 0 || rh == 0 {
        dst[..rw * rh * 4].copy_from_slice(&src[..rw * rh * 4]);
        return;
    }
    let r = radius.min(rh.saturating_sub(1).max(1));
    let inv = 1.0 / (2 * r + 1) as f32;
    let stride = rw * 4;
    let max_y = rh - 1;
    for x in 0..rw {
        let col = x * 4;
        let first_i = col;
        let last_i = max_y * stride + col;
        let mut acc0 = src[first_i] * (r + 1) as f32;
        let mut acc1 = src[first_i + 1] * (r + 1) as f32;
        let mut acc2 = src[first_i + 2] * (r + 1) as f32;
        let mut acc3 = src[first_i + 3] * (r + 1) as f32;
        for j in 1..=r {
            let si = j.min(max_y) * stride + col;
            acc0 += src[si];
            acc1 += src[si + 1];
            acc2 += src[si + 2];
            acc3 += src[si + 3];
        }
        for y in 0..rh {
            let di = y * stride + col;
            dst[di] = acc0 * inv;
            dst[di + 1] = acc1 * inv;
            dst[di + 2] = acc2 * inv;
            dst[di + 3] = acc3 * inv;

            let rem_i = if y >= r {
                (y - r) * stride + col
            } else {
                first_i
            };
            let add_y = y + r + 1;
            let add_i = if add_y <= max_y {
                add_y * stride + col
            } else {
                last_i
            };
            acc0 += src[add_i] - src[rem_i];
            acc1 += src[add_i + 1] - src[rem_i + 1];
            acc2 += src[add_i + 2] - src[rem_i + 2];
            acc3 += src[add_i + 3] - src[rem_i + 3];
        }
    }
}

/// Runs an O(rw * rh) 3-pass sliding-window box blur approximating a Gaussian in-place on `work`
/// (`rw * rh * 4` floats), reusing `temp` with zero per-call heap allocations.
/// For large radii (`r >= 8.0 && rw >= 32 && rh >= 32`), downsamples 2x into `temp` and upsamples
/// back into `work` for 4x lower CPU cost.
fn separable_gaussian_blur_rgba(
    work: &mut [f32],
    temp: &mut Vec<f32>,
    kernel: &[f32],
    _half_k: isize,
    rw: usize,
    rh: usize,
) {
    let needed = rw * rh * 4;
    if temp.len() < needed {
        temp.resize(needed, 0.0);
    }
    let r0 = kernel.first().copied().unwrap_or(1.0).max(0.0);
    let r1 = kernel.get(1).copied().unwrap_or(r0).max(0.0);
    let r2 = kernel.get(2).copied().unwrap_or(r1).max(0.0);

    // 2x downsample path fits comfortably inside `temp` (2 * dw * dh <= rw * rh / 2 <= rw * rh).
    if r2 >= 4.0 && rw >= 32 && rh >= 32 {
        let dw = (rw / 2).max(1);
        let dh = (rh / 2).max(1);
        let dlen = dw * dh * 4;
        let (da, db) = temp[..dlen * 2].split_at_mut(dlen);
        for dy in 0..dh {
            let sy0 = (dy * 2).min(rh - 1);
            let sy1 = (dy * 2 + 1).min(rh - 1);
            for dx in 0..dw {
                let sx0 = (dx * 2).min(rw - 1);
                let sx1 = (dx * 2 + 1).min(rw - 1);
                let i00 = (sy0 * rw + sx0) * 4;
                let i10 = (sy0 * rw + sx1) * 4;
                let i01 = (sy1 * rw + sx0) * 4;
                let i11 = (sy1 * rw + sx1) * 4;
                let di = (dy * dw + dx) * 4;
                for c in 0..4 {
                    da[di + c] =
                        0.25 * (work[i00 + c] + work[i10 + c] + work[i01 + c] + work[i11 + c]);
                }
            }
        }
        for r in [
            (r0 * 0.5).round() as usize,
            (r1 * 0.5).round() as usize,
            (r2 * 0.5).round() as usize,
        ] {
            if r > 0 {
                box_blur_h_rgba(da, db, dw, dh, r);
                box_blur_v_rgba(db, da, dw, dh, r);
            }
        }
        // Bilinear upsample `da` back into `work`.
        let max_dx = (dw - 1) as f32;
        let max_dy = (dh - 1) as f32;
        let sx_scale = dw as f32 / rw as f32;
        let sy_scale = dh as f32 / rh as f32;
        for y in 0..rh {
            let fy = ((y as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, max_dy);
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(dh - 1);
            let ty = fy - y0 as f32;
            let ity = 1.0 - ty;
            for x in 0..rw {
                let fx = ((x as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, max_dx);
                let x0 = fx.floor() as usize;
                let x1 = (x0 + 1).min(dw - 1);
                let tx = fx - x0 as f32;
                let itx = 1.0 - tx;
                let i00 = (y0 * dw + x0) * 4;
                let i10 = (y0 * dw + x1) * 4;
                let i01 = (y1 * dw + x0) * 4;
                let i11 = (y1 * dw + x1) * 4;
                let wi = (y * rw + x) * 4;
                for c in 0..4 {
                    let top = da[i00 + c] * itx + da[i10 + c] * tx;
                    let bot = da[i01 + c] * itx + da[i11 + c] * tx;
                    work[wi + c] = top * ity + bot * ty;
                }
            }
        }
        return;
    }

    let tmp = &mut temp[..needed];
    let src = &mut work[..needed];
    for r in [r0.round() as usize, r1.round() as usize, r2.round() as usize] {
        if r > 0 {
            box_blur_h_rgba(src, tmp, rw, rh, r);
            box_blur_v_rgba(tmp, src, rw, rh, r);
        }
    }
}

impl FrameBuffer {
    /// Applies CSS filter operations to the specified rectangle in the FrameBuffer.
    pub fn apply_filter(&mut self, bounds: Rect, filter: &strata_style::effects::BackdropFilter) {
        if filter.is_empty() {
            return;
        }
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, None);
        if min_x >= max_x || min_y >= max_y {
            return;
        }

        for op in &filter.operations {
            match *op {
                strata_style::effects::FilterOp::Brightness(factor) => {
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            chunk[0] = ((chunk[0] as f32 * factor).round() as u32).min(255) as u8;
                            chunk[1] = ((chunk[1] as f32 * factor).round() as u32).min(255) as u8;
                            chunk[2] = ((chunk[2] as f32 * factor).round() as u32).min(255) as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Contrast(factor) => {
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            for ch in &mut chunk[..3] {
                                let norm = *ch as f32 / 255.0;
                                let adjusted = ((norm - 0.5) * factor + 0.5).clamp(0.0, 1.0);
                                *ch = (adjusted * 255.0).round() as u8;
                            }
                        }
                    }
                }
                strata_style::effects::FilterOp::Grayscale(amt) => {
                    let amt = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - amt;
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            let r = chunk[0] as f32;
                            let g = chunk[1] as f32;
                            let b = chunk[2] as f32;
                            let gray = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                            chunk[0] = (r * inv + gray * amt).round() as u8;
                            chunk[1] = (g * inv + gray * amt).round() as u8;
                            chunk[2] = (b * inv + gray * amt).round() as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Invert(amt) => {
                    let amt = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - amt;
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            chunk[0] = (chunk[0] as f32 * inv + (255 - chunk[0]) as f32 * amt)
                                .round() as u8;
                            chunk[1] = (chunk[1] as f32 * inv + (255 - chunk[1]) as f32 * amt)
                                .round() as u8;
                            chunk[2] = (chunk[2] as f32 * inv + (255 - chunk[2]) as f32 * amt)
                                .round() as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Sepia(amt) => {
                    let amt = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - amt;
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            let r = chunk[0] as f32;
                            let g = chunk[1] as f32;
                            let b = chunk[2] as f32;
                            let sr = (0.393 * r + 0.769 * g + 0.189 * b).min(255.0);
                            let sg = (0.349 * r + 0.686 * g + 0.168 * b).min(255.0);
                            let sb = (0.272 * r + 0.534 * g + 0.131 * b).min(255.0);
                            chunk[0] = (r * inv + sr * amt).round() as u8;
                            chunk[1] = (g * inv + sg * amt).round() as u8;
                            chunk[2] = (b * inv + sb * amt).round() as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Saturate(factor) => {
                    let s = factor.max(0.0);
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            let r = chunk[0] as f32 / 255.0;
                            let g = chunk[1] as f32 / 255.0;
                            let b = chunk[2] as f32 / 255.0;
                            let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                            chunk[0] = ((lum + (r - lum) * s).clamp(0.0, 1.0) * 255.0).round() as u8;
                            chunk[1] = ((lum + (g - lum) * s).clamp(0.0, 1.0) * 255.0).round() as u8;
                            chunk[2] = ((lum + (b - lum) * s).clamp(0.0, 1.0) * 255.0).round() as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Opacity(amt) => {
                    let amt = amt.clamp(0.0, 1.0);
                    for y in min_y..max_y {
                        let row_start = (y * self.width + min_x) * 4;
                        let row_end = (y * self.width + max_x) * 4;
                        for chunk in self.pixels[row_start..row_end].chunks_exact_mut(4) {
                            chunk[3] = (chunk[3] as f32 * amt).round() as u8;
                        }
                    }
                }
                strata_style::effects::FilterOp::Blur(r) if r.is_finite() && r > 0.01 => {
                    let rw = max_x - min_x;
                    let rh = max_y - min_y;
                    let needed = rw * rh * 4;
                    if self.blur_work.len() < needed {
                        self.blur_work.resize(needed, 0.0);
                    }
                    let work = &mut self.blur_work[..needed];
                    for y in 0..rh {
                        let dst_row = y * rw * 4;
                        let src_row = ((min_y + y) * self.width + min_x) * 4;
                        for x in 0..rw {
                            let s = src_row + x * 4;
                            let d = dst_row + x * 4;
                            work[d] = self.pixels[s] as f32 / 255.0;
                            work[d + 1] = self.pixels[s + 1] as f32 / 255.0;
                            work[d + 2] = self.pixels[s + 2] as f32 / 255.0;
                            work[d + 3] = self.pixels[s + 3] as f32 / 255.0;
                        }
                    }
                    let half_k = fill_gaussian_kernel(&mut self.blur_kernel, r);
                    separable_gaussian_blur_rgba(
                        work,
                        &mut self.blur_temp,
                        &self.blur_kernel,
                        half_k,
                        rw,
                        rh,
                    );
                    for y in 0..rh {
                        let src_row = y * rw * 4;
                        let dst_row = ((min_y + y) * self.width + min_x) * 4;
                        for x in 0..rw {
                            let s = src_row + x * 4;
                            let d = dst_row + x * 4;
                            self.pixels[d] = (work[s] * 255.0).round().clamp(0.0, 255.0) as u8;
                            self.pixels[d + 1] =
                                (work[s + 1] * 255.0).round().clamp(0.0, 255.0) as u8;
                            self.pixels[d + 2] =
                                (work[s + 2] * 255.0).round().clamp(0.0, 255.0) as u8;
                            self.pixels[d + 3] =
                                (work[s + 3] * 255.0).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Applies CSS `backdrop-filter` operations (`blur`, `saturate`, `brightness`, `contrast`,
    /// `grayscale`, `invert`, `sepia`, `hue-rotate`, `opacity`) to the existing framebuffer
    /// pixels behind `bounds`, clipped smoothly to the element's per-corner `border_radius`.
    pub fn apply_backdrop_filter(
        &mut self,
        bounds: Rect,
        radius: strata_style::types::BorderRadius,
        filter: &strata_style::effects::BackdropFilter,
        clip: Option<Rect>,
    ) {
        if filter.is_empty() || bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(bounds, clip);
        if min_x >= max_x || min_y >= max_y {
            return;
        }

        // Compute blur padding so pixels near the edges of `bounds` sample real surrounding backdrop.
        let mut max_blur = 0.0f32;
        for op in &filter.operations {
            if let strata_style::effects::FilterOp::Blur(r) = *op {
                if r.is_finite() && r > max_blur {
                    max_blur = r;
                }
            }
        }
        let pad = (max_blur * 1.5).ceil().clamp(0.0, 64.0) as isize;

        let src_min_x = (min_x as isize - pad).max(0) as usize;
        let src_max_x = (max_x as isize + pad).min(self.width as isize) as usize;
        let src_min_y = (min_y as isize - pad).max(0) as usize;
        let src_max_y = (max_y as isize + pad).min(self.height as isize) as usize;
        let rw = src_max_x - src_min_x;
        let rh = src_max_y - src_min_y;
        if rw == 0 || rh == 0 {
            return;
        }

        // Extract working RGBA f32 buffer [0.0..=1.0] for the padded backdrop region,
        // reusing persistent scratch capacity across calls.
        let needed = rw * rh * 4;
        if self.blur_work.len() < needed {
            self.blur_work.resize(needed, 0.0);
        }
        let work = &mut self.blur_work[..needed];
        for y in 0..rh {
            let sy = src_min_y + y;
            let dst_row = y * rw * 4;
            let src_row = (sy * self.width + src_min_x) * 4;
            for x in 0..rw {
                let s = src_row + x * 4;
                let d = dst_row + x * 4;
                work[d] = self.pixels[s] as f32 / 255.0;
                work[d + 1] = self.pixels[s + 1] as f32 / 255.0;
                work[d + 2] = self.pixels[s + 2] as f32 / 255.0;
                work[d + 3] = self.pixels[s + 3] as f32 / 255.0;
            }
        }

        // Execute every filter operation in exact CSS declaration order.
        for op in &filter.operations {
            match *op {
                strata_style::effects::FilterOp::Blur(r) if r.is_finite() && r > 0.01 => {
                    let half_k = fill_gaussian_kernel(&mut self.blur_kernel, r);
                    separable_gaussian_blur_rgba(
                        work,
                        &mut self.blur_temp,
                        &self.blur_kernel,
                        half_k,
                        rw,
                        rh,
                    );
                }
                strata_style::effects::FilterOp::Saturate(factor) => {
                    let s = factor.max(0.0);
                    for px in work.chunks_exact_mut(4) {
                        let lum = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                        px[0] = (lum + (px[0] - lum) * s).clamp(0.0, 1.0);
                        px[1] = (lum + (px[1] - lum) * s).clamp(0.0, 1.0);
                        px[2] = (lum + (px[2] - lum) * s).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Brightness(factor) => {
                    let b = factor.max(0.0);
                    for px in work.chunks_exact_mut(4) {
                        px[0] = (px[0] * b).clamp(0.0, 1.0);
                        px[1] = (px[1] * b).clamp(0.0, 1.0);
                        px[2] = (px[2] * b).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Contrast(factor) => {
                    let c = factor.max(0.0);
                    for px in work.chunks_exact_mut(4) {
                        px[0] = ((px[0] - 0.5) * c + 0.5).clamp(0.0, 1.0);
                        px[1] = ((px[1] - 0.5) * c + 0.5).clamp(0.0, 1.0);
                        px[2] = ((px[2] - 0.5) * c + 0.5).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Grayscale(amt) => {
                    let a = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - a;
                    for px in work.chunks_exact_mut(4) {
                        let lum = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                        px[0] = (px[0] * inv + lum * a).clamp(0.0, 1.0);
                        px[1] = (px[1] * inv + lum * a).clamp(0.0, 1.0);
                        px[2] = (px[2] * inv + lum * a).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Invert(amt) => {
                    let a = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - a;
                    for px in work.chunks_exact_mut(4) {
                        px[0] = (px[0] * inv + (1.0 - px[0]) * a).clamp(0.0, 1.0);
                        px[1] = (px[1] * inv + (1.0 - px[1]) * a).clamp(0.0, 1.0);
                        px[2] = (px[2] * inv + (1.0 - px[2]) * a).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Sepia(amt) => {
                    let a = amt.clamp(0.0, 1.0);
                    let inv = 1.0 - a;
                    for px in work.chunks_exact_mut(4) {
                        let (r, g, b) = (px[0], px[1], px[2]);
                        let sr = (0.393 * r + 0.769 * g + 0.189 * b).min(1.0);
                        let sg = (0.349 * r + 0.686 * g + 0.168 * b).min(1.0);
                        let sb = (0.272 * r + 0.534 * g + 0.131 * b).min(1.0);
                        px[0] = (r * inv + sr * a).clamp(0.0, 1.0);
                        px[1] = (g * inv + sg * a).clamp(0.0, 1.0);
                        px[2] = (b * inv + sb * a).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::HueRotate(deg) => {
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
                    for px in work.chunks_exact_mut(4) {
                        let (r, g, b) = (px[0], px[1], px[2]);
                        px[0] = (r * m00 + g * m01 + b * m02).clamp(0.0, 1.0);
                        px[1] = (r * m10 + g * m11 + b * m12).clamp(0.0, 1.0);
                        px[2] = (r * m20 + g * m21 + b * m22).clamp(0.0, 1.0);
                    }
                }
                strata_style::effects::FilterOp::Opacity(amt) => {
                    let a = amt.clamp(0.0, 1.0);
                    for px in work.chunks_exact_mut(4) {
                        px[3] = (px[3] * a).clamp(0.0, 1.0);
                    }
                }
                _ => {}
            }
        }

        // Composite filtered backdrop back onto self.pixels with anti-aliased per-corner rounded-rect SDF.
        let half_w = bounds.width * 0.5;
        let half_h = bounds.height * 0.5;
        let cx = bounds.x + half_w;
        let cy = bounds.y + half_h;
        let has_clip_mask = !self.clip_mask_stack.is_empty();

        for y in min_y..max_y {
            let py = y as f32 + 0.5 - cy;
            let wy = y - src_min_y;
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - cx;
                let corner_r = if px < 0.0 {
                    if py < 0.0 {
                        radius.top_left
                    } else {
                        radius.bottom_left
                    }
                } else if py < 0.0 {
                    radius.top_right
                } else {
                    radius.bottom_right
                };
                let mut cov = sdf_coverage(sd_rounded_rect(px, py, half_w, half_h, corner_r));
                if has_clip_mask && cov > 0.001 {
                    let m_idx = y * self.width + x;
                    for mask in &self.clip_mask_stack {
                        cov *= mask[m_idx] as f32 / 255.0;
                    }
                }
                if cov <= 0.001 {
                    continue;
                }
                let wx = x - src_min_x;
                let wi = (wy * rw + wx) * 4;
                let di = (y * self.width + x) * 4;
                if cov >= 0.999 {
                    self.pixels[di] = (work[wi] * 255.0).round().clamp(0.0, 255.0) as u8;
                    self.pixels[di + 1] = (work[wi + 1] * 255.0).round().clamp(0.0, 255.0) as u8;
                    self.pixels[di + 2] = (work[wi + 2] * 255.0).round().clamp(0.0, 255.0) as u8;
                    self.pixels[di + 3] = (work[wi + 3] * 255.0).round().clamp(0.0, 255.0) as u8;
                } else {
                    let inv = 1.0 - cov;
                    for c in 0..4 {
                        let dst_v = self.pixels[di + c] as f32 / 255.0;
                        let out_v = dst_v * inv + work[wi + c] * cov;
                        self.pixels[di + c] = (out_v * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }
}
