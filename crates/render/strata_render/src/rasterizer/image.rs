use super::FrameBuffer;
use strata_layout::Rect;
use strata_style::types::Color;

impl FrameBuffer {
    /// Renders an image with bilinear scaling and alpha blending (`object-fit: fill`).
    pub fn draw_image(
        &mut self,
        bounds: Rect,
        image: &strata_layout::ImageResource,
        clip: Option<Rect>,
    ) {
        self.draw_image_with_fit(bounds, image, strata_style::types::ObjectFit::Fill, clip);
    }

    /// Renders an image with bilinear scaling, alpha blending, and CSS `object-fit` sizing.
    pub fn draw_image_with_fit(
        &mut self,
        bounds: Rect,
        image: &strata_layout::ImageResource,
        object_fit: strata_style::types::ObjectFit,
        clip: Option<Rect>,
    ) {
        if bounds.width <= 0.0 || bounds.height <= 0.0 || image.width == 0 || image.height == 0 {
            return;
        }

        let Some((src_w_u32, src_h_u32, raw_pixels)) =
            decode_image_to_rgba8(&image.data, image.width, image.height)
        else {
            return;
        };
        let src_w = src_w_u32 as usize;
        let src_h = src_h_u32 as usize;
        if raw_pixels.len() < src_w * src_h * 4 {
            return;
        }

        let dest = crate::compositor::compute_object_fit_rect(
            bounds,
            src_w_u32,
            src_h_u32,
            object_fit,
        );
        if dest.width <= 0.0 || dest.height <= 0.0 {
            return;
        }

        // Always clip to the container `bounds` (intersected with any ancestor `clip`),
        // and iterate only over pixels covered by `dest`.
        let container_clip = match clip {
            Some(c) => {
                let x0 = c.x.max(bounds.x);
                let y0 = c.y.max(bounds.y);
                let x1 = (c.x + c.width).min(bounds.x + bounds.width);
                let y1 = (c.y + c.height).min(bounds.y + bounds.height);
                if x1 <= x0 || y1 <= y0 {
                    return;
                }
                Rect::new(x0, y0, x1 - x0, y1 - y0)
            }
            None => bounds,
        };
        let (min_x, max_x, min_y, max_y) = self.compute_clamped_bounds(dest, Some(container_clip));

        for y in min_y..max_y {
            let v = ((y as f32 + 0.5 - dest.y) / dest.height * src_h as f32 - 0.5)
                .clamp(0.0, (src_h - 1) as f32);
            let y_low = v.floor() as usize;
            let y_high = (y_low + 1).min(src_h - 1);
            let fy = v - v.floor();

            for x in min_x..max_x {
                let u = ((x as f32 + 0.5 - dest.x) / dest.width * src_w as f32 - 0.5)
                    .clamp(0.0, (src_w - 1) as f32);
                let x_low = u.floor() as usize;
                let x_high = (x_low + 1).min(src_w - 1);
                let fx = u - u.floor();

                let idx_tl = (y_low * src_w + x_low) * 4;
                let idx_tr = (y_low * src_w + x_high) * 4;
                let idx_bl = (y_high * src_w + x_low) * 4;
                let idx_br = (y_high * src_w + x_high) * 4;

                let r_t = (raw_pixels[idx_tl] as f32 * (1.0 - fx) + raw_pixels[idx_tr] as f32 * fx)
                    / 255.0;
                let g_t = (raw_pixels[idx_tl + 1] as f32 * (1.0 - fx)
                    + raw_pixels[idx_tr + 1] as f32 * fx)
                    / 255.0;
                let b_t = (raw_pixels[idx_tl + 2] as f32 * (1.0 - fx)
                    + raw_pixels[idx_tr + 2] as f32 * fx)
                    / 255.0;
                let a_t = (raw_pixels[idx_tl + 3] as f32 * (1.0 - fx)
                    + raw_pixels[idx_tr + 3] as f32 * fx)
                    / 255.0;

                let r_b = (raw_pixels[idx_bl] as f32 * (1.0 - fx) + raw_pixels[idx_br] as f32 * fx)
                    / 255.0;
                let g_b = (raw_pixels[idx_bl + 1] as f32 * (1.0 - fx)
                    + raw_pixels[idx_br + 1] as f32 * fx)
                    / 255.0;
                let b_b = (raw_pixels[idx_bl + 2] as f32 * (1.0 - fx)
                    + raw_pixels[idx_br + 2] as f32 * fx)
                    / 255.0;
                let a_b = (raw_pixels[idx_bl + 3] as f32 * (1.0 - fx)
                    + raw_pixels[idx_br + 3] as f32 * fx)
                    / 255.0;

                let r = r_t * (1.0 - fy) + r_b * fy;
                let g = g_t * (1.0 - fy) + g_b * fy;
                let b = b_t * (1.0 - fy) + b_b * fy;
                let a = a_t * (1.0 - fy) + a_b * fy;

                self.set_pixel(x, y, Color::from_f32(r, g, b, a));
            }
        }
    }
}

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

#[inline]
fn has_encoded_image_signature(bytes: &[u8]) -> bool {
    (bytes.len() >= 8 && bytes[..8] == PNG_SIGNATURE)
        || (bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF])
        || (bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

/// Reads the intrinsic `(width, height)` of an encoded PNG, JPEG, or WebP image.
///
/// Uses a zero-allocation header fast path for PNG `IHDR` chunks and falls back to
/// `image::ImageReader` format sniffing for JPEG, WebP, and non-standard PNGs.
pub fn decode_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() >= 24 && bytes[..8] == PNG_SIGNATURE && &bytes[12..16] == b"IHDR" {
        let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if width > 0 && height > 0 {
            return Some((width, height));
        }
        return None;
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

/// Decodes raw RGBA8/RGB8 buffers or encoded PNG/JPEG/WebP bytes into `(width, height, rgba8)`.
pub fn decode_image_to_rgba8(
    data: &[u8],
    expected_w: u32,
    expected_h: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    if data.is_empty() {
        return None;
    }

    let expected_pixels = (expected_w as usize).checked_mul(expected_h as usize);
    let is_encoded = has_encoded_image_signature(data);

    if !is_encoded {
        if let Some(px_count) = expected_pixels.filter(|&n| n > 0) {
            if px_count.checked_mul(4) == Some(data.len()) {
                return Some((expected_w, expected_h, data.to_vec()));
            }
            if px_count.checked_mul(3) == Some(data.len()) {
                let mut out = Vec::with_capacity(px_count * 4);
                for chunk in data.chunks_exact(3) {
                    out.push(chunk[0]);
                    out.push(chunk[1]);
                    out.push(chunk[2]);
                    out.push(255);
                }
                return Some((expected_w, expected_h, out));
            }
        }
    }

    if let Ok(reader) = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format() {
        if let Ok(img) = reader.decode() {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            if w > 0 && h > 0 {
                return Some((w, h, rgba.into_raw()));
            }
        }
    }

    if data.len() >= 8 && data[0..8] == PNG_SIGNATURE {
        if let Ok(decoded) = decode_png_to_rgba(data, expected_w as usize, expected_h as usize) {
            if expected_w > 0 && expected_h > 0 {
                return Some((expected_w, expected_h, decoded));
            }
        }
    }

    None
}

pub(super) fn decode_png_to_rgba(
    data: &[u8],
    expected_w: usize,
    expected_h: usize,
) -> Result<Vec<u8>, String> {
    if data.len() < 8 || data[0..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Err("Invalid PNG signature".to_string());
    }

    let mut cursor = 8;
    let mut width = 0usize;
    let mut height = 0usize;
    let mut color_type = 6u8;
    let mut idat_data = Vec::new();

    while cursor + 12 <= data.len() {
        let chunk_len = u32::from_be_bytes(data[cursor..cursor + 4].try_into().unwrap()) as usize;
        let chunk_type = &data[cursor + 4..cursor + 8];
        let chunk_payload = &data[cursor + 8..cursor + 8 + chunk_len];
        cursor += 12 + chunk_len;

        if chunk_type == b"IHDR" {
            if chunk_len < 13 {
                return Err("IHDR chunk too short".to_string());
            }
            width = u32::from_be_bytes(chunk_payload[0..4].try_into().unwrap()) as usize;
            height = u32::from_be_bytes(chunk_payload[4..8].try_into().unwrap()) as usize;
            color_type = chunk_payload[9];
        } else if chunk_type == b"IDAT" {
            idat_data.extend_from_slice(chunk_payload);
        } else if chunk_type == b"IEND" {
            break;
        }
    }

    if width == 0 || height == 0 {
        width = expected_w;
        height = expected_h;
    }

    let decompressed = miniz_oxide::inflate::decompress_to_vec_zlib(&idat_data)
        .map_err(|e| format!("PNG zlib inflation failed: {e:?}"))?;

    let bpp: usize = match color_type {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => 4,
    };

    let stride = 1 + width * bpp;
    if decompressed.len() < height * stride {
        return Err("Decompressed PNG data truncated".to_string());
    }

    let mut uncompressed_rows: Vec<u8> = vec![0u8; height * width * bpp];
    let mut prev_row: Vec<u8> = vec![0u8; width * bpp];

    for y in 0..height {
        let filter_type = decompressed[y * stride];
        let raw_row = &decompressed[y * stride + 1..y * stride + stride];
        let row_out_start = y * width * bpp;
        let row_out = &mut uncompressed_rows[row_out_start..row_out_start + width * bpp];

        match filter_type {
            0 => {
                row_out.copy_from_slice(raw_row);
            }
            1 => {
                for x in 0..raw_row.len() {
                    let a = if x >= bpp { row_out[x - bpp] } else { 0 };
                    row_out[x] = raw_row[x].wrapping_add(a);
                }
            }
            2 => {
                for x in 0..raw_row.len() {
                    let b = prev_row[x];
                    row_out[x] = raw_row[x].wrapping_add(b);
                }
            }
            3 => {
                for x in 0..raw_row.len() {
                    let a = if x >= bpp { row_out[x - bpp] as u16 } else { 0 };
                    let b = prev_row[x] as u16;
                    row_out[x] = raw_row[x].wrapping_add(((a + b) / 2) as u8);
                }
            }
            4 => {
                for x in 0..raw_row.len() {
                    let a = if x >= bpp { row_out[x - bpp] as i32 } else { 0 };
                    let b = prev_row[x] as i32;
                    let c = if x >= bpp {
                        prev_row[x - bpp] as i32
                    } else {
                        0
                    };
                    let p = a + b - c;
                    let pa = (p - a).abs();
                    let pb = (p - b).abs();
                    let pc = (p - c).abs();
                    let pr = if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    };
                    row_out[x] = raw_row[x].wrapping_add(pr as u8);
                }
            }
            _ => {
                row_out.copy_from_slice(raw_row);
            }
        }

        prev_row.copy_from_slice(row_out);
    }

    let mut rgba_out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let row_start = y * width * bpp;
        for x in 0..width {
            let px_start = row_start + x * bpp;
            match color_type {
                6 => {
                    rgba_out.extend_from_slice(&uncompressed_rows[px_start..px_start + 4]);
                }
                2 => {
                    rgba_out.push(uncompressed_rows[px_start]);
                    rgba_out.push(uncompressed_rows[px_start + 1]);
                    rgba_out.push(uncompressed_rows[px_start + 2]);
                    rgba_out.push(255);
                }
                0 => {
                    let g = uncompressed_rows[px_start];
                    rgba_out.push(g);
                    rgba_out.push(g);
                    rgba_out.push(g);
                    rgba_out.push(255);
                }
                4 => {
                    let g = uncompressed_rows[px_start];
                    let a = uncompressed_rows[px_start + 1];
                    rgba_out.push(g);
                    rgba_out.push(g);
                    rgba_out.push(g);
                    rgba_out.push(a);
                }
                _ => {
                    rgba_out.extend_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
    }

    Ok(rgba_out)
}
