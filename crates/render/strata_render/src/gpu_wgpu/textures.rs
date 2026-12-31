use super::*;

struct SrgbDownsampleLuts {
    to_lin_div4_scaled: [f32; 256],
    to_srgb: [u8; 16384],
}

fn srgb_downsample_luts() -> &'static SrgbDownsampleLuts {
    static LUTS: std::sync::OnceLock<SrgbDownsampleLuts> = std::sync::OnceLock::new();
    LUTS.get_or_init(|| {
        const MAX_IDX: f32 = 16383.0;
        let mut to_lin_div4_scaled = [0.0f32; 256];
        for (i, slot) in to_lin_div4_scaled.iter_mut().enumerate() {
            let x = i as f32 / 255.0;
            let lin = if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            };
            *slot = lin * (0.25 * MAX_IDX);
        }
        let mut to_srgb = [0u8; 16384];
        for (i, slot) in to_srgb.iter_mut().enumerate() {
            let x = (i as f32 / MAX_IDX).clamp(0.0, 1.0);
            let s = if x <= 0.0031308 {
                x * 12.92
            } else {
                1.055 * x.powf(1.0 / 2.4) - 0.055
            };
            *slot = (s * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        SrgbDownsampleLuts {
            to_lin_div4_scaled,
            to_srgb,
        }
    })
}

fn downsample_srgb_rows(
    src: &[u8],
    w: u32,
    h: u32,
    nw: u32,
    y_start: u32,
    out_slice: &mut [u8],
    luts: &SrgbDownsampleLuts,
) {
    let w_usize = w as usize;
    let nw_usize = nw as usize;
    let row_stride = w_usize * 4;
    let lin = &luts.to_lin_div4_scaled;
    let srgb = &luts.to_srgb;
    let fast_x = w >= nw * 2;
    let y_count = out_slice.len() / (nw_usize * 4);

    for dy in 0..y_count {
        let y = y_start + dy as u32;
        let sy0 = (y * 2).min(h - 1) as usize;
        let sy1 = (y * 2 + 1).min(h - 1) as usize;
        let row0 = &src[sy0 * row_stride..(sy0 + 1) * row_stride];
        let row1 = &src[sy1 * row_stride..(sy1 + 1) * row_stride];
        let out_row = &mut out_slice[dy * nw_usize * 4..(dy + 1) * nw_usize * 4];

        if fast_x {
            for x in 0..nw_usize {
                let s = x * 8;
                let a = &row0[s..s + 8];
                let b = &row1[s..s + 8];
                let ir = (lin[a[0] as usize]
                    + lin[a[4] as usize]
                    + lin[b[0] as usize]
                    + lin[b[4] as usize]
                    + 0.5) as usize;
                let ig = (lin[a[1] as usize]
                    + lin[a[5] as usize]
                    + lin[b[1] as usize]
                    + lin[b[5] as usize]
                    + 0.5) as usize;
                let ib = (lin[a[2] as usize]
                    + lin[a[6] as usize]
                    + lin[b[2] as usize]
                    + lin[b[6] as usize]
                    + 0.5) as usize;
                let alpha = (a[3] as u32 + a[7] as u32 + b[3] as u32 + b[7] as u32 + 2) >> 2;
                let d = x * 4;
                out_row[d] = srgb[ir.min(16383)];
                out_row[d + 1] = srgb[ig.min(16383)];
                out_row[d + 2] = srgb[ib.min(16383)];
                out_row[d + 3] = alpha as u8;
            }
        } else {
            for x in 0..nw_usize {
                let sx0 = ((x * 2) as u32).min(w - 1) as usize * 4;
                let sx1 = ((x * 2 + 1) as u32).min(w - 1) as usize * 4;
                let ir = (lin[row0[sx0] as usize]
                    + lin[row0[sx1] as usize]
                    + lin[row1[sx0] as usize]
                    + lin[row1[sx1] as usize]
                    + 0.5) as usize;
                let ig = (lin[row0[sx0 + 1] as usize]
                    + lin[row0[sx1 + 1] as usize]
                    + lin[row1[sx0 + 1] as usize]
                    + lin[row1[sx1 + 1] as usize]
                    + 0.5) as usize;
                let ib = (lin[row0[sx0 + 2] as usize]
                    + lin[row0[sx1 + 2] as usize]
                    + lin[row1[sx0 + 2] as usize]
                    + lin[row1[sx1 + 2] as usize]
                    + 0.5) as usize;
                let alpha = (row0[sx0 + 3] as u32
                    + row0[sx1 + 3] as u32
                    + row1[sx0 + 3] as u32
                    + row1[sx1 + 3] as u32
                    + 2)
                    >> 2;
                let d = x * 4;
                out_row[d] = srgb[ir.min(16383)];
                out_row[d + 1] = srgb[ig.min(16383)];
                out_row[d + 2] = srgb[ib.min(16383)];
                out_row[d + 3] = alpha as u8;
            }
        }
    }
}

fn parallel_downsample_rgba8<F>(w: u32, h: u32, row_fn: F) -> (u32, u32, Vec<u8>)
where
    F: Fn(u32, &mut [u8]) + Sync,
{
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    if nw * nh >= 262_144 && nh >= 64 {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 6);
        let rows_per_chunk = (nh as usize).div_ceil(workers);
        let chunk_bytes = rows_per_chunk * (nw as usize) * 4;
        std::thread::scope(|s| {
            for (chunk_idx, chunk) in out.chunks_mut(chunk_bytes).enumerate() {
                let y_start = (chunk_idx * rows_per_chunk) as u32;
                let rf = &row_fn;
                s.spawn(move || rf(y_start, chunk));
            }
        });
    } else {
        row_fn(0, &mut out);
    }
    (nw, nh, out)
}

fn downsample_srgb_rgba8_half(src: &[u8], w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let luts = srgb_downsample_luts();
    let nw = (w / 2).max(1);
    parallel_downsample_rgba8(w, h, |y_start, chunk| {
        downsample_srgb_rows(src, w, h, nw, y_start, chunk, luts);
    })
}

fn downsample_linear_rows(src: &[u8], w: u32, h: u32, nw: u32, y_start: u32, out_slice: &mut [u8]) {
    let w_usize = w as usize;
    let nw_usize = nw as usize;
    let row_stride = w_usize * 4;
    let fast_x = w >= nw * 2;
    let y_count = out_slice.len() / (nw_usize * 4);

    for dy in 0..y_count {
        let y = y_start + dy as u32;
        let sy0 = (y * 2).min(h - 1) as usize;
        let sy1 = (y * 2 + 1).min(h - 1) as usize;
        let row0 = &src[sy0 * row_stride..(sy0 + 1) * row_stride];
        let row1 = &src[sy1 * row_stride..(sy1 + 1) * row_stride];
        let out_row = &mut out_slice[dy * nw_usize * 4..(dy + 1) * nw_usize * 4];
        if fast_x {
            for x in 0..nw_usize {
                let s = x * 8;
                let a = &row0[s..s + 8];
                let b = &row1[s..s + 8];
                let d = x * 4;
                for c in 0..4 {
                    out_row[d + c] =
                        ((a[c] as u32 + a[4 + c] as u32 + b[c] as u32 + b[4 + c] as u32 + 2) >> 2)
                            as u8;
                }
            }
        } else {
            for x in 0..nw_usize {
                let sx0 = ((x * 2) as u32).min(w - 1) as usize * 4;
                let sx1 = ((x * 2 + 1) as u32).min(w - 1) as usize * 4;
                let d = x * 4;
                for c in 0..4 {
                    out_row[d + c] = ((row0[sx0 + c] as u32
                        + row0[sx1 + c] as u32
                        + row1[sx0 + c] as u32
                        + row1[sx1 + c] as u32
                        + 2)
                        >> 2) as u8;
                }
            }
        }
    }
}

fn downsample_linear_rgba8_half(src: &[u8], w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let nw = (w / 2).max(1);
    parallel_downsample_rgba8(w, h, |y_start, chunk| {
        downsample_linear_rows(src, w, h, nw, y_start, chunk);
    })
}

fn downsample_srgb_rgba8_half_single(src: &[u8], w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let luts = srgb_downsample_luts();
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    downsample_srgb_rows(src, w, h, nw, 0, &mut out, luts);
    (nw, nh, out)
}

pub(super) fn create_rgba8_cube_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    face_size: u32,
    faces: &[std::sync::Arc<Vec<u8>>; 6],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    let max_dim = device.limits().max_texture_dimension_2d.max(1);
    let mut size = face_size.max(1);
    let mut base_override: Option<[Vec<u8>; 6]> = None;

    if size > max_dim && size > 1 {
        let mut owned: [Vec<u8>; 6] = std::array::from_fn(|i| {
            let expected = (size as usize) * (size as usize) * 4;
            if faces[i].len() >= expected {
                faces[i][..expected].to_vec()
            } else {
                vec![0u8; expected]
            }
        });
        while size > max_dim && size > 1 {
            let cur_size = size;
            let mut next_size = size;
            let next_owned: [Vec<u8>; 6] = std::thread::scope(|s| {
                let handles: [_; 6] = std::array::from_fn(|i| {
                    let buf = owned[i].as_slice();
                    s.spawn(move || downsample_srgb_rgba8_half_single(buf, cur_size, cur_size))
                });
                handles.map(|h| {
                    let (nw, _, down) = h.join().expect("cube downsample thread panicked");
                    next_size = nw;
                    down
                })
            });
            owned = next_owned;
            size = next_size;
        }
        base_override = Some(owned);
    }

    let mip_level_count = if size > 1 {
        32 - size.leading_zeros()
    } else {
        1
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let build_face_mips = |base: &[u8]| -> Vec<(u32, Vec<u8>)> {
        let mut mips = Vec::with_capacity((mip_level_count.saturating_sub(1)) as usize);
        if mip_level_count <= 1 {
            return mips;
        }
        let expected0 = (size as usize) * (size as usize) * 4;
        if base.len() < expected0 {
            return mips;
        }
        let (mut cur_w, _, cur_buf) =
            downsample_srgb_rgba8_half_single(&base[..expected0], size, size);
        mips.push((cur_w, cur_buf));
        for _ in 2..mip_level_count {
            let prev = &mips.last().expect("pushed mip").1;
            let (nw, _, next) = downsample_srgb_rgba8_half_single(prev, cur_w, cur_w);
            cur_w = nw;
            mips.push((cur_w, next));
        }
        mips
    };

    // Generate mip levels 1..N across all 6 cube faces in parallel without copying mip 0.
    let base_refs: [&[u8]; 6] = match &base_override {
        Some(owned) => std::array::from_fn(|i| owned[i].as_slice()),
        None => std::array::from_fn(|i| faces[i].as_slice()),
    };
    let extra_mips: [Vec<(u32, Vec<u8>)>; 6] = if mip_level_count > 1 && size >= 64 {
        let _ = srgb_downsample_luts();
        std::thread::scope(|s| {
            let handles: [_; 6] = std::array::from_fn(|i| {
                let base = base_refs[i];
                s.spawn(move || build_face_mips(base))
            });
            handles.map(|h| h.join().expect("cube mip thread panicked"))
        })
    } else {
        std::array::from_fn(|i| build_face_mips(base_refs[i]))
    };

    for layer in 0..6u32 {
        let expected0 = (size as usize) * (size as usize) * 4;
        if base_refs[layer as usize].len() >= expected0 {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &base_refs[layer as usize][..expected0],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size * 4),
                    rows_per_image: Some(size),
                },
                wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
            );
        }
        for (idx, (mip_w, buf)) in extra_mips[layer as usize].iter().enumerate() {
            let mip = (idx + 1) as u32;
            let expected = (*mip_w as usize) * (*mip_w as usize) * 4;
            if buf.len() >= expected {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &tex,
                        mip_level: mip,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: layer,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    &buf[..expected],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(*mip_w * 4),
                        rows_per_image: Some(*mip_w),
                    },
                    wgpu::Extent3d {
                        width: *mip_w,
                        height: *mip_w,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
    }

    tex.create_view(&wgpu::TextureViewDescriptor {
        label: Some(label),
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    })
}

#[derive(Clone, Copy)]
pub(super) enum MipGenMode {
    Srgb,
    LinearBox,
}

pub(super) fn create_rgba8_2d_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> wgpu::TextureView {
    create_rgba8_2d_view_opts(device, queue, label, width, height, rgba, MipGenMode::Srgb)
}

pub(super) fn create_rgba8_2d_view_opts(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
    mip_mode: MipGenMode,
) -> wgpu::TextureView {
    let max_dim = device.limits().max_texture_dimension_2d.max(1);
    let mut w = width.max(1);
    let mut h = height.max(1);
    let mut scaled: Option<Vec<u8>> = None;
    let initial_expected = (w as usize) * (h as usize) * 4;
    if rgba.len() >= initial_expected && (w > max_dim || h > max_dim) {
        let mut buf = rgba[..initial_expected].to_vec();
        while (w > max_dim || h > max_dim) && w > 1 && h > 1 {
            let (nw, nh, next) = match mip_mode {
                MipGenMode::LinearBox => downsample_linear_rgba8_half(&buf, w, h),
                MipGenMode::Srgb => downsample_srgb_rgba8_half(&buf, w, h),
            };
            w = nw;
            h = nh;
            buf = next;
        }
        scaled = Some(buf);
    }
    let data: &[u8] = scaled.as_deref().unwrap_or(rgba);

    let expected = (w as usize) * (h as usize) * 4;
    let max_mips = if matches!(mip_mode, MipGenMode::LinearBox) {
        6
    } else {
        5
    };
    let mip_level_count = if data.len() >= expected && w >= 64 && h >= 64 {
        (32 - w.min(h).leading_zeros()).min(max_mips)
    } else {
        1
    };

    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    if data.len() >= expected {
        let mut cur_w = w;
        let mut cur_h = h;
        let mut mip_owned: Option<Vec<u8>> = None;
        for mip in 0..mip_level_count {
            let mip_bytes = mip_owned.as_deref().unwrap_or(&data[..expected]);
            let mip_exp = (cur_w as usize) * (cur_h as usize) * 4;
            if mip_bytes.len() >= mip_exp {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &tex,
                        mip_level: mip,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &mip_bytes[..mip_exp],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(cur_w * 4),
                        rows_per_image: Some(cur_h),
                    },
                    wgpu::Extent3d {
                        width: cur_w,
                        height: cur_h,
                        depth_or_array_layers: 1,
                    },
                );
            }
            if mip + 1 < mip_level_count {
                let (nw, nh, next) = match mip_mode {
                    MipGenMode::LinearBox => downsample_linear_rgba8_half(mip_bytes, cur_w, cur_h),
                    MipGenMode::Srgb => downsample_srgb_rgba8_half(mip_bytes, cur_w, cur_h),
                };
                cur_w = nw;
                cur_h = nh;
                mip_owned = Some(next);
            }
        }
    }
    tex.create_view(&Default::default())
}

fn downsample_cloud_r8_half(src: &[u8], w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; (nw as usize) * (nh as usize)];
    let w_usize = w as usize;
    let nw_usize = nw as usize;
    for y in 0..(nh as usize) {
        let y0 = ((y * 2) as u32).min(h - 1) as usize * w_usize;
        let y1 = ((y * 2 + 1) as u32).min(h - 1) as usize * w_usize;
        let out_row = &mut out[y * nw_usize..(y + 1) * nw_usize];
        for (x, dst) in out_row.iter_mut().enumerate() {
            let x0 = ((x * 2) as u32).min(w - 1) as usize;
            let x1 = ((x * 2 + 1) as u32).min(w - 1) as usize;
            let a = src[y0 + x0] as u32;
            let b = src[y0 + x1] as u32;
            let c = src[y1 + x0] as u32;
            let d = src[y1 + x1] as u32;
            let avg = (a + b + c + d + 2) >> 2;
            let m = a.max(b).max(c).max(d);
            *dst = ((avg * 7 + m + 4) >> 3) as u8;
        }
    }
    (nw, nh, out)
}

pub(super) fn create_cloud_density_r8_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> wgpu::TextureView {
    let max_dim = device.limits().max_texture_dimension_2d.max(1);
    let mut w = width.max(1);
    let mut h = height.max(1);
    let initial_px = (w as usize) * (h as usize);
    let mut r8 = vec![0u8; initial_px];
    if rgba.len() >= initial_px * 4 {
        for (i, px) in rgba[..initial_px * 4].chunks_exact(4).enumerate() {
            let r = px[0];
            let g = px[1];
            let b = px[2];
            let a = px[3];
            if a == 255 {
                r8[i] = ((77 * r as u32 + 150 * g as u32 + 29 * b as u32 + 128) >> 8) as u8;
            } else if a > 0 {
                let inv = 1.0 / 255.0;
                let af = a as f32 * inv;
                let luma = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) * inv;
                let t = ((af - 0.97) * (1.0 / 0.029)).clamp(0.0, 1.0);
                let sm = t * t * (3.0 - 2.0 * t);
                let d = af * (luma * sm + (1.0 - sm));
                r8[i] = (d.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    }
    while (w > max_dim || h > max_dim) && w > 1 && h > 1 {
        let (nw, nh, next) = downsample_cloud_r8_half(&r8, w, h);
        w = nw;
        h = nh;
        r8 = next;
    }

    let mip_level_count = if w >= 64 && h >= 64 {
        (32 - w.min(h).leading_zeros()).min(6)
    } else {
        1
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let mut cur_w = w;
    let mut cur_h = h;
    let mut cur_buf = r8;
    for mip in 0..mip_level_count {
        let mip_exp = (cur_w as usize) * (cur_h as usize);
        if cur_buf.len() >= mip_exp {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: mip,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &cur_buf[..mip_exp],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(cur_w),
                    rows_per_image: Some(cur_h),
                },
                wgpu::Extent3d {
                    width: cur_w,
                    height: cur_h,
                    depth_or_array_layers: 1,
                },
            );
        }
        if mip + 1 < mip_level_count {
            let (nw, nh, next) = downsample_cloud_r8_half(&cur_buf, cur_w, cur_h);
            cur_w = nw;
            cur_h = nh;
            cur_buf = next;
        }
    }
    tex.create_view(&Default::default())
}

pub(super) fn create_cloud_noise_lut_view(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    const DIM: u32 = 128;
    let hash_cell = |ix: u32, iy: u32, period: u32, seed: u32| -> f32 {
        let x = ix % period;
        let y = iy % period;
        let mut h = x
            .wrapping_mul(0x9e37_79b1)
            .wrapping_add(y.wrapping_mul(0x85eb_ca77))
            .wrapping_add(seed.wrapping_mul(0xc2b2_ae3d));
        h ^= h >> 16;
        h = h.wrapping_mul(0x27d4_eb2f);
        h ^= h >> 15;
        (h & 0xffff) as f32 * (1.0 / 65535.0)
    };
    let sample_periodic = |u: f32, v: f32, period: u32, seed: u32| -> u8 {
        let x = u * (period as f32);
        let y = v * (period as f32);
        let ix = x.floor() as u32;
        let iy = y.floor() as u32;
        let fx = x - x.floor();
        let fy = y - y.floor();
        let ux = fx * fx * (3.0 - 2.0 * fx);
        let uy = fy * fy * (3.0 - 2.0 * fy);
        let n00 = hash_cell(ix, iy, period, seed);
        let n10 = hash_cell(ix + 1, iy, period, seed);
        let n01 = hash_cell(ix, iy + 1, period, seed);
        let n11 = hash_cell(ix + 1, iy + 1, period, seed);
        let nx0 = n00 + (n10 - n00) * ux;
        let nx1 = n01 + (n11 - n01) * ux;
        let val = nx0 + (nx1 - nx0) * uy;
        (val.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };

    let mut rgba = vec![0u8; (DIM * DIM * 4) as usize];
    let inv = 1.0 / (DIM as f32);
    for y in 0..DIM {
        let v = (y as f32 + 0.5) * inv;
        for x in 0..DIM {
            let u = (x as f32 + 0.5) * inv;
            let idx = ((y * DIM + x) * 4) as usize;
            rgba[idx] = sample_periodic(u, v, 32, 1);
            rgba[idx + 1] = sample_periodic(u, v, 96, 2);
            rgba[idx + 2] = sample_periodic(u, v, 32, 3);
            rgba[idx + 3] = sample_periodic(u, v, 32, 4);
        }
    }

    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("strata_env_cloud_noise_lut"),
        size: wgpu::Extent3d {
            width: DIM,
            height: DIM,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(DIM * 4),
            rows_per_image: Some(DIM),
        },
        wgpu::Extent3d {
            width: DIM,
            height: DIM,
            depth_or_array_layers: 1,
        },
    );
    tex.create_view(&Default::default())
}

pub(super) fn build_unit_icosphere(subdivisions: u32) -> (Vec<RteTileVertex>, Vec<u32>) {
    let t = (1.0f32 + 5.0f32.sqrt()) * 0.5;
    let raw = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ];
    let norm = |p: [f32; 3]| -> [f32; 3] {
        let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-6);
        [p[0] / l, p[1] / l, p[2] / l]
    };
    let mut verts: Vec<[f32; 3]> = raw.iter().map(|p| norm(*p)).collect();
    let mut tris: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];

    for _ in 0..subdivisions {
        let mut mid_cache: HashMap<(u32, u32), u32> = HashMap::new();
        let mut get_mid = |a: u32, b: u32, vs: &mut Vec<[f32; 3]>| -> u32 {
            let key = if a < b { (a, b) } else { (b, a) };
            if let Some(&idx) = mid_cache.get(&key) {
                return idx;
            }
            let pa = vs[a as usize];
            let pb = vs[b as usize];
            let m = norm([
                (pa[0] + pb[0]) * 0.5,
                (pa[1] + pb[1]) * 0.5,
                (pa[2] + pb[2]) * 0.5,
            ]);
            let idx = vs.len() as u32;
            vs.push(m);
            mid_cache.insert(key, idx);
            idx
        };
        let mut next_tris = Vec::with_capacity(tris.len() * 4);
        for [a, b, c] in tris {
            let ab = get_mid(a, b, &mut verts);
            let bc = get_mid(b, c, &mut verts);
            let ca = get_mid(c, a, &mut verts);
            next_tris.push([a, ab, ca]);
            next_tris.push([b, bc, ab]);
            next_tris.push([c, ca, bc]);
            next_tris.push([ab, bc, ca]);
        }
        tris = next_tris;
    }

    let rte_verts: Vec<RteTileVertex> = verts
        .into_iter()
        .map(|p| RteTileVertex::new(p, p, [0.0, 0.0]))
        .collect();
    let mut indices = Vec::with_capacity(tris.len() * 3);
    for [a, b, c] in tris {
        indices.push(a);
        indices.push(b);
        indices.push(c);
    }
    (rte_verts, indices)
}

