use super::raster::{point_passes_clip, RasterState};
use super::{CanvasLineCap, CanvasLineJoin};
use crate::rasterizer::FrameBuffer;
use strata_style::types::Color;

#[derive(Clone, Copy)]
struct StrokeSeg {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    tx: f32,
    ty: f32,
    nx: f32,
    ny: f32,
    len: f32,
    cap0: CanvasLineCap,
    cap1: CanvasLineCap,
}

impl StrokeSeg {
    fn from_pts(p0: (f32, f32), p1: (f32, f32), cap0: CanvasLineCap, cap1: CanvasLineCap) -> Self {
        let vx = p1.0 - p0.0;
        let vy = p1.1 - p0.1;
        let len = vx.hypot(vy);
        let (tx, ty) = if len > 1e-6 {
            (vx / len, vy / len)
        } else {
            (1.0, 0.0)
        };
        Self {
            x0: p0.0,
            y0: p0.1,
            x1: p1.0,
            y1: p1.1,
            tx,
            ty,
            nx: -ty,
            ny: tx,
            len,
            cap0,
            cap1,
        }
    }

    #[inline]
    fn signed_dist(&self, px: f32, py: f32, half_lw: f32) -> f32 {
        let wx = px - self.x0;
        let wy = py - self.y0;
        if self.len <= 1e-6 {
            return if self.cap0 == CanvasLineCap::Round || self.cap1 == CanvasLineCap::Round {
                wx.hypot(wy) - half_lw
            } else if self.cap0 == CanvasLineCap::Square || self.cap1 == CanvasLineCap::Square {
                let dx = wx.abs() - half_lw;
                let dy = wy.abs() - half_lw;
                dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0)
            } else {
                f32::INFINITY
            };
        }

        let s = wx * self.tx + wy * self.ty;
        let u = (wx * self.nx + wy * self.ny).abs();
        let s0 = if self.cap0 == CanvasLineCap::Square {
            -half_lw
        } else {
            0.0
        };
        let s1 = if self.cap1 == CanvasLineCap::Square {
            self.len + half_lw
        } else {
            self.len
        };
        let dx = (s0 - s).max(s - s1);
        let dy = u - half_lw;
        let mut sd = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0);
        if self.cap0 == CanvasLineCap::Round {
            sd = sd.min(s.hypot(u) - half_lw);
        }
        if self.cap1 == CanvasLineCap::Round {
            sd = sd.min((s - self.len).hypot(u) - half_lw);
        }
        sd
    }

    #[inline]
    fn bounds_px(&self, half_lw: f32, fb_w: usize, fb_h: usize) -> (usize, usize, usize, usize) {
        let pad = half_lw * 1.5 + 2.0;
        let x0 = ((self.x0.min(self.x1) - pad).floor() as isize).max(0) as usize;
        let x1 = ((self.x0.max(self.x1) + pad).ceil() as usize).min(fb_w);
        let y0 = ((self.y0.min(self.y1) - pad).floor() as isize).max(0) as usize;
        let y1 = ((self.y0.max(self.y1) + pad).ceil() as usize).min(fb_h);
        (x0, y0, x1, y1)
    }
}

#[derive(Clone, Copy)]
struct StrokeJoin {
    jx: f32,
    jy: f32,
    t0x: f32,
    t0y: f32,
    t1x: f32,
    t1y: f32,
}

impl StrokeJoin {
    #[inline]
    fn signed_dist(&self, px: f32, py: f32, half_lw: f32, join: CanvasLineJoin) -> f32 {
        let dpx = px - self.jx;
        let dpy = py - self.jy;
        let dot_t = self.t0x * self.t1x + self.t0y * self.t1y;
        if dot_t > 0.9999 {
            return f32::INFINITY;
        }
        let cross = self.t0x * self.t1y - self.t0y * self.t1x;
        let sd_disk = dpx.hypot(dpy) - half_lw;
        if cross.abs() < 1e-4 && dot_t < 0.0 {
            return if join == CanvasLineJoin::Round {
                sd_disk
            } else {
                f32::INFINITY
            };
        }
        if join == CanvasLineJoin::Round {
            return sd_disk;
        }

        let sign = if cross > 0.0 { -1.0 } else { 1.0 };
        let n0x = sign * (-self.t0y);
        let n0y = sign * self.t0x;
        let n1x = sign * (-self.t1y);
        let n1y = sign * self.t1x;

        let sum_x = n0x + n1x;
        let sum_y = n0y + n1y;
        let sum_len = sum_x.hypot(sum_y);
        if sum_len <= 1e-5 {
            return f32::INFINITY;
        }
        let bis_x = sum_x / sum_len;
        let bis_y = sum_y / sum_len;

        let miter_ratio = 2.0 / sum_len;
        let use_bevel = join == CanvasLineJoin::Bevel || miter_ratio > 10.0;
        if use_bevel {
            let d_bevel = half_lw * sum_len * 0.5;
            let sd_bevel = dpx * bis_x + dpy * bis_y - d_bevel;
            sd_disk.max(sd_bevel)
        } else {
            let sd0 = dpx * n0x + dpy * n0y - half_lw;
            let sd1 = dpx * n1x + dpy * n1y - half_lw;
            let sd_back0 = -(dpx * self.t0x + dpy * self.t0y);
            let sd_back1 = dpx * self.t1x + dpy * self.t1y;
            let sd_wedge = sd0.max(sd1).max(sd_back0).max(sd_back1);
            sd_disk.min(sd_wedge)
        }
    }

    #[inline]
    fn bounds_px(
        &self,
        half_lw: f32,
        join: CanvasLineJoin,
        fb_w: usize,
        fb_h: usize,
    ) -> (usize, usize, usize, usize) {
        let pad = match join {
            CanvasLineJoin::Miter => half_lw * 10.0 + 2.0,
            CanvasLineJoin::Round | CanvasLineJoin::Bevel => half_lw + 2.0,
        };
        let x0 = ((self.jx - pad).floor() as isize).max(0) as usize;
        let x1 = ((self.jx + pad).ceil() as usize).min(fb_w);
        let y0 = ((self.jy - pad).floor() as isize).max(0) as usize;
        let y1 = ((self.jy + pad).ceil() as usize).min(fb_h);
        (x0, y0, x1, y1)
    }
}

pub(super) fn rasterize_stroke_run(
    fb: &mut FrameBuffer,
    pts: &[(f32, f32)],
    closed: bool,
    color: Color,
    line_width: f32,
    state: &RasterState,
) {
    if pts.len() < 2 {
        return;
    }

    let mut clean: Vec<(f32, f32)> = Vec::with_capacity(pts.len());
    for &p in pts {
        if clean
            .last()
            .is_none_or(|&prev| (p.0 - prev.0).hypot(p.1 - prev.1) > 1e-4)
        {
            clean.push(p);
        }
    }
    if closed && clean.len() >= 2 {
        let first = clean[0];
        let last = *clean.last().unwrap();
        if (first.0 - last.0).hypot(first.1 - last.1) > 1e-4 {
            clean.push(first);
        }
    }
    if clean.len() < 2 {
        let seg = StrokeSeg::from_pts(pts[0], pts[0], state.line_cap, state.line_cap);
        rasterize_stroke_primitives(fb, &[seg], &[], color, line_width, state);
        return;
    }

    let seg_count = clean.len() - 1;
    let is_loop = closed && seg_count >= 2;
    let mut segs = Vec::with_capacity(seg_count);
    for (i, w) in clean.windows(2).enumerate() {
        let cap0 = if i == 0 && !is_loop {
            state.line_cap
        } else {
            CanvasLineCap::Butt
        };
        let cap1 = if i + 1 == seg_count && !is_loop {
            state.line_cap
        } else {
            CanvasLineCap::Butt
        };
        segs.push(StrokeSeg::from_pts(w[0], w[1], cap0, cap1));
    }

    let mut joins = Vec::with_capacity(if is_loop { seg_count } else { seg_count - 1 });
    for i in 1..seg_count {
        joins.push(StrokeJoin {
            jx: segs[i].x0,
            jy: segs[i].y0,
            t0x: segs[i - 1].tx,
            t0y: segs[i - 1].ty,
            t1x: segs[i].tx,
            t1y: segs[i].ty,
        });
    }
    if is_loop {
        let last = segs[seg_count - 1];
        joins.push(StrokeJoin {
            jx: segs[0].x0,
            jy: segs[0].y0,
            t0x: last.tx,
            t0y: last.ty,
            t1x: segs[0].tx,
            t1y: segs[0].ty,
        });
    }

    rasterize_stroke_primitives(fb, &segs, &joins, color, line_width, state);
}

fn rasterize_stroke_primitives(
    fb: &mut FrameBuffer,
    segs: &[StrokeSeg],
    joins: &[StrokeJoin],
    color: Color,
    line_width: f32,
    state: &RasterState,
) {
    if segs.is_empty() || color.a == 0 {
        return;
    }
    let half_lw = line_width * 0.5;

    if segs.len() == 1 && joins.is_empty() {
        let seg = segs[0];
        let (x0, y0, x1, y1) = seg.bounds_px(half_lw, fb.width, fb.height);
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            if let Some(c) = state.clip {
                if py < c.y || py >= c.max_y() {
                    continue;
                }
            }
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                if !point_passes_clip(state, px, py) {
                    continue;
                }
                let sd = seg.signed_dist(px, py, half_lw);
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov > 0.005 {
                    fb.set_pixel(
                        x,
                        y,
                        Color::rgba(
                            color.r,
                            color.g,
                            color.b,
                            (color.a() * cov * 255.0).round() as u8,
                        ),
                    );
                }
            }
        }
        return;
    }

    let mut min_x = usize::MAX;
    let mut min_y = usize::MAX;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let seg_boxes: Vec<(usize, usize, usize, usize)> = segs
        .iter()
        .map(|s| {
            let b = s.bounds_px(half_lw, fb.width, fb.height);
            min_x = min_x.min(b.0);
            min_y = min_y.min(b.1);
            max_x = max_x.max(b.2);
            max_y = max_y.max(b.3);
            b
        })
        .collect();
    let join_boxes: Vec<(usize, usize, usize, usize)> = joins
        .iter()
        .map(|j| {
            let b = j.bounds_px(half_lw, state.line_join, fb.width, fb.height);
            min_x = min_x.min(b.0);
            min_y = min_y.min(b.1);
            max_x = max_x.max(b.2);
            max_y = max_y.max(b.3);
            b
        })
        .collect();

    if let Some(c) = state.clip {
        min_x = min_x.max((c.x.floor() as isize).max(0) as usize);
        min_y = min_y.max((c.y.floor() as isize).max(0) as usize);
        max_x = max_x.min((c.max_x().ceil() as usize).min(fb.width));
        max_y = max_y.min((c.max_y().ceil() as usize).min(fb.height));
    }
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    const TILE: usize = 256;
    let mut tile_sd: Vec<f32> = Vec::new();
    let mut ty0 = min_y;
    while ty0 < max_y {
        let ty1 = (ty0 + TILE).min(max_y);
        let th = ty1 - ty0;
        let mut tx0 = min_x;
        while tx0 < max_x {
            let tx1 = (tx0 + TILE).min(max_x);
            let tw = tx1 - tx0;
            let len = tw * th;
            tile_sd.clear();
            tile_sd.resize(len, f32::INFINITY);

            let mut touched = false;
            for (seg, &(sx0, sy0, sx1, sy1)) in segs.iter().zip(&seg_boxes) {
                let ox0 = tx0.max(sx0);
                let oy0 = ty0.max(sy0);
                let ox1 = tx1.min(sx1);
                let oy1 = ty1.min(sy1);
                if ox0 >= ox1 || oy0 >= oy1 {
                    continue;
                }
                touched = true;
                for y in oy0..oy1 {
                    let py = y as f32 + 0.5;
                    let row = (y - ty0) * tw;
                    for x in ox0..ox1 {
                        let px = x as f32 + 0.5;
                        let idx = row + (x - tx0);
                        let sd = seg.signed_dist(px, py, half_lw);
                        if sd < tile_sd[idx] {
                            tile_sd[idx] = sd;
                        }
                    }
                }
            }

            for (join, &(jx0, jy0, jx1, jy1)) in joins.iter().zip(&join_boxes) {
                let ox0 = tx0.max(jx0);
                let oy0 = ty0.max(jy0);
                let ox1 = tx1.min(jx1);
                let oy1 = ty1.min(jy1);
                if ox0 >= ox1 || oy0 >= oy1 {
                    continue;
                }
                touched = true;
                for y in oy0..oy1 {
                    let py = y as f32 + 0.5;
                    let row = (y - ty0) * tw;
                    for x in ox0..ox1 {
                        let px = x as f32 + 0.5;
                        let idx = row + (x - tx0);
                        let sd = join.signed_dist(px, py, half_lw, state.line_join);
                        if sd < tile_sd[idx] {
                            tile_sd[idx] = sd;
                        }
                    }
                }
            }

            if touched {
                for y in ty0..ty1 {
                    let py = y as f32 + 0.5;
                    let row = (y - ty0) * tw;
                    for x in tx0..tx1 {
                        let sd = tile_sd[row + (x - tx0)];
                        if sd >= 0.5 {
                            continue;
                        }
                        let px = x as f32 + 0.5;
                        if !point_passes_clip(state, px, py) {
                            continue;
                        }
                        let cov = (0.5 - sd).clamp(0.0, 1.0);
                        if cov > 0.005 {
                            fb.set_pixel(
                                x,
                                y,
                                Color::rgba(
                                    color.r,
                                    color.g,
                                    color.b,
                                    (color.a() * cov * 255.0).round() as u8,
                                ),
                            );
                        }
                    }
                }
            }

            tx0 = tx1;
        }
        ty0 = ty1;
    }
}
