//! TrueType `loca`/`glyf` quadratic Bezier outline extraction.

use super::{read_i16_be, read_u16_be, read_u32_be, OpenTypeFont};

impl OpenTypeFont {
    /// Returns `true` if this font contains TrueType `loca` and `glyf` outline tables.
    #[inline]
    pub fn has_truetype_outlines(&self) -> bool {
        self.loca_offset.is_some() && self.glyf_offset.is_some()
    }

    /// Extracts the TrueType quadratic Bézier outline for a Unicode character in em units (Y-down).
    ///
    /// Coordinates are normalized by `units_per_em` with `y = 0.0` at the font's ascender line
    /// and positive Y pointing downward (baseline at `ascender / units_per_em`).
    /// Returns `None` if this font has no `loca`/`glyf` tables or the glyph data is malformed.
    pub fn extract_glyph_outline(&self, ch: char) -> Option<GlyphOutline> {
        let gid = self.glyph_id(ch);
        if gid == 0 && !ch.is_whitespace() {
            return None;
        }
        self.extract_glyph_outline_by_gid(gid)
    }

    /// Extracts the TrueType quadratic Bézier outline for a glyph ID in em units (Y-down).
    pub fn extract_glyph_outline_by_gid(&self, gid: u16) -> Option<GlyphOutline> {
        if !self.has_truetype_outlines() || gid >= self.num_glyphs {
            return None;
        }

        let em = self.units_per_em.max(1) as f32;
        let asc_units = self.ascender.max(self.typo_ascender).max(1) as f32;
        let desc_units = (-self.descender).max(-self.typo_descender).max(0) as f32;
        let ascender = asc_units / em;
        let descender = desc_units / em;
        let advance_width = self.glyph_advance_em(gid);

        let mut curves = Vec::new();
        let identity = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
        if !self.extract_glyf_contours_recursive(gid, identity, asc_units, em, 0, &mut curves) {
            return None;
        }

        let bounds = if curves.is_empty() {
            [0.0, 0.0, advance_width, 0.0]
        } else {
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for (p0, p1, p2) in &curves {
                for p in [p0, p1, p2] {
                    min_x = min_x.min(p[0]);
                    min_y = min_y.min(p[1]);
                    max_x = max_x.max(p[0]);
                    max_y = max_y.max(p[1]);
                }
            }
            [min_x, min_y, max_x, max_y]
        };

        Some(GlyphOutline {
            advance_width,
            ascender,
            descender,
            bounds,
            curves,
        })
    }

    pub(super) fn glyf_byte_range(&self, gid: u16) -> Option<(usize, usize)> {
        let loca_off = self.loca_offset?;
        let glyf_off = self.glyf_offset?;
        let gid_idx = gid as usize;
        if gid_idx >= self.num_glyphs as usize {
            return None;
        }
        let (start_rel, end_rel) = if self.index_to_loc_format == 0 {
            let s = read_u16_be(&self.data, loca_off + gid_idx * 2)? as usize * 2;
            let e = read_u16_be(&self.data, loca_off + (gid_idx + 1) * 2)? as usize * 2;
            (s, e)
        } else {
            let s = read_u32_be(&self.data, loca_off + gid_idx * 4)? as usize;
            let e = read_u32_be(&self.data, loca_off + (gid_idx + 1) * 4)? as usize;
            (s, e)
        };
        if start_rel > end_rel {
            return None;
        }
        let start = glyf_off.checked_add(start_rel)?;
        let end = glyf_off.checked_add(end_rel)?;
        if end > self.data.len() {
            return None;
        }
        Some((start, end))
    }

    fn extract_glyf_contours_recursive(
        &self,
        gid: u16,
        transform: [f32; 6], // [a, b, c, d, tx, ty] in font units
        asc_units: f32,
        em: f32,
        depth: u8,
        out_curves: &mut Vec<([f32; 2], [f32; 2], [f32; 2])>,
    ) -> bool {
        if depth > 8 {
            return false;
        }
        let (g_start, g_end) = match self.glyf_byte_range(gid) {
            Some(r) => r,
            None => return false,
        };
        // Empty glyph (e.g. space, zero-width characters) has 0 bytes in glyf.
        if g_start == g_end {
            return true;
        }
        if g_end - g_start < 10 {
            return false;
        }
        let num_contours = match read_i16_be(&self.data, g_start) {
            Some(n) => n,
            None => return false,
        };

        if num_contours >= 0 {
            self.extract_simple_glyf(
                g_start,
                g_end,
                num_contours as usize,
                transform,
                asc_units,
                em,
                out_curves,
            )
        } else {
            self.extract_composite_glyf(
                g_start, g_end, transform, asc_units, em, depth, out_curves,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_simple_glyf(
        &self,
        g_start: usize,
        g_end: usize,
        num_contours: usize,
        transform: [f32; 6],
        asc_units: f32,
        em: f32,
        out_curves: &mut Vec<([f32; 2], [f32; 2], [f32; 2])>,
    ) -> bool {
        if num_contours == 0 {
            return true;
        }
        let end_pts_off = g_start + 10;
        if end_pts_off + num_contours * 2 + 2 > g_end {
            return false;
        }

        let mut end_pts = Vec::with_capacity(num_contours);
        for i in 0..num_contours {
            match read_u16_be(&self.data, end_pts_off + i * 2) {
                Some(ep) => end_pts.push(ep as usize),
                None => return false,
            }
        }
        let num_points = match end_pts.last() {
            Some(&last) => last + 1,
            None => return true,
        };
        if num_points > 16_384 {
            return false;
        }

        let instr_len = match read_u16_be(&self.data, end_pts_off + num_contours * 2) {
            Some(n) => n as usize,
            None => return false,
        };
        let mut cursor = end_pts_off + num_contours * 2 + 2 + instr_len;
        if cursor > g_end {
            return false;
        }

        // 1. Read flags (with REPEAT_FLAG = 0x08)
        let mut flags = Vec::with_capacity(num_points);
        while flags.len() < num_points {
            if cursor >= g_end {
                return false;
            }
            let flag = self.data[cursor];
            cursor += 1;
            flags.push(flag);
            if (flag & 0x08) != 0 {
                if cursor >= g_end {
                    return false;
                }
                let repeat = self.data[cursor] as usize;
                cursor += 1;
                for _ in 0..repeat {
                    if flags.len() >= num_points {
                        break;
                    }
                    flags.push(flag);
                }
            }
        }

        // 2. Read X coordinates
        let mut xs = Vec::with_capacity(num_points);
        let mut x: i32 = 0;
        for &flag in &flags {
            let x_short = (flag & 0x02) != 0;
            let x_same_or_pos = (flag & 0x10) != 0;
            if x_short {
                if cursor >= g_end {
                    return false;
                }
                let dx = self.data[cursor] as i32;
                cursor += 1;
                x += if x_same_or_pos { dx } else { -dx };
            } else if !x_same_or_pos {
                if cursor + 2 > g_end {
                    return false;
                }
                let dx = i16::from_be_bytes([self.data[cursor], self.data[cursor + 1]]) as i32;
                cursor += 2;
                x += dx;
            }
            xs.push(x);
        }

        // 3. Read Y coordinates
        let mut ys = Vec::with_capacity(num_points);
        let mut y: i32 = 0;
        for &flag in &flags {
            let y_short = (flag & 0x04) != 0;
            let y_same_or_pos = (flag & 0x20) != 0;
            if y_short {
                if cursor >= g_end {
                    return false;
                }
                let dy = self.data[cursor] as i32;
                cursor += 1;
                y += if y_same_or_pos { dy } else { -dy };
            } else if !y_same_or_pos {
                if cursor + 2 > g_end {
                    return false;
                }
                let dy = i16::from_be_bytes([self.data[cursor], self.data[cursor + 1]]) as i32;
                cursor += 2;
                y += dy;
            }
            ys.push(y);
        }

        let [a, b, c, d, tx, ty] = transform;
        let to_em_ydown = |px: i32, py: i32| -> [f32; 2] {
            let fx = a * (px as f32) + c * (py as f32) + tx;
            let fy = b * (px as f32) + d * (py as f32) + ty;
            [fx / em, (asc_units - fy) / em]
        };

        // 4. Expand each closed contour into TrueType quadratic Bézier segments
        let mut contour_start = 0usize;
        for &contour_end in &end_pts {
            if contour_end < contour_start || contour_end >= num_points {
                return false;
            }
            let count = contour_end - contour_start + 1;
            if count >= 2 {
                let pts: Vec<([f32; 2], bool)> = (contour_start..=contour_end)
                    .map(|idx| (to_em_ydown(xs[idx], ys[idx]), (flags[idx] & 0x01) != 0))
                    .collect();

                let first_on = pts.iter().position(|(_, on)| *on);
                let (start_pt, start_idx) = match first_on {
                    Some(idx) => (pts[idx].0, idx),
                    None => {
                        // All off-curve points: start at implicit midpoint between last and first
                        let last = pts[count - 1].0;
                        let first = pts[0].0;
                        ([(last[0] + first[0]) * 0.5, (last[1] + first[1]) * 0.5], 0)
                    }
                };

                let mut curr = start_pt;
                let mut step = if first_on.is_some() { 1usize } else { 0usize };
                while step < count {
                    let i1 = (start_idx + step) % count;
                    let (p1, on1) = pts[i1];
                    if on1 {
                        let mid = [(curr[0] + p1[0]) * 0.5, (curr[1] + p1[1]) * 0.5];
                        out_curves.push((curr, mid, p1));
                        curr = p1;
                        step += 1;
                    } else if step + 1 < count {
                        let i2 = (start_idx + step + 1) % count;
                        let (p2, on2) = pts[i2];
                        if on2 {
                            out_curves.push((curr, p1, p2));
                            curr = p2;
                            step += 2;
                        } else {
                            let mid = [(p1[0] + p2[0]) * 0.5, (p1[1] + p2[1]) * 0.5];
                            out_curves.push((curr, p1, mid));
                            curr = mid;
                            step += 1;
                        }
                    } else {
                        // Last point is off-curve: curve closes back to start_pt
                        out_curves.push((curr, p1, start_pt));
                        curr = start_pt;
                        step += 1;
                    }
                }
                if (curr[0] - start_pt[0]).abs() > 1e-6 || (curr[1] - start_pt[1]).abs() > 1e-6 {
                    let mid = [(curr[0] + start_pt[0]) * 0.5, (curr[1] + start_pt[1]) * 0.5];
                    out_curves.push((curr, mid, start_pt));
                }
            }
            contour_start = contour_end + 1;
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_composite_glyf(
        &self,
        g_start: usize,
        g_end: usize,
        parent: [f32; 6],
        asc_units: f32,
        em: f32,
        depth: u8,
        out_curves: &mut Vec<([f32; 2], [f32; 2], [f32; 2])>,
    ) -> bool {
        const ARG_1_AND_2_ARE_WORDS: u16 = 0x0001;
        const ARGS_ARE_XY_VALUES: u16 = 0x0002;
        const WE_HAVE_A_SCALE: u16 = 0x0008;
        const MORE_COMPONENTS: u16 = 0x0020;
        const WE_HAVE_AN_X_AND_Y_SCALE: u16 = 0x0040;
        const WE_HAVE_A_TWO_BY_TWO: u16 = 0x0080;

        let mut cursor = g_start + 10;
        loop {
            if cursor + 4 > g_end {
                return false;
            }
            let flags = read_u16_be(&self.data, cursor).unwrap();
            let comp_gid = read_u16_be(&self.data, cursor + 2).unwrap();
            cursor += 4;

            let (arg1, arg2) = if (flags & ARG_1_AND_2_ARE_WORDS) != 0 {
                if cursor + 4 > g_end {
                    return false;
                }
                let a1 = read_i16_be(&self.data, cursor).unwrap() as f32;
                let a2 = read_i16_be(&self.data, cursor + 2).unwrap() as f32;
                cursor += 4;
                (a1, a2)
            } else {
                if cursor + 2 > g_end {
                    return false;
                }
                let a1 = self.data[cursor] as i8 as f32;
                let a2 = self.data[cursor + 1] as i8 as f32;
                cursor += 2;
                (a1, a2)
            };

            let (tx, ty) = if (flags & ARGS_ARE_XY_VALUES) != 0 {
                (arg1, arg2)
            } else {
                (0.0, 0.0)
            };

            let (mut ca, mut cb, mut cc, mut cd) = (1.0f32, 0.0f32, 0.0f32, 1.0f32);
            if (flags & WE_HAVE_A_SCALE) != 0 {
                if cursor + 2 > g_end {
                    return false;
                }
                let s = read_i16_be(&self.data, cursor).unwrap() as f32 / 16384.0;
                cursor += 2;
                ca = s;
                cd = s;
            } else if (flags & WE_HAVE_AN_X_AND_Y_SCALE) != 0 {
                if cursor + 4 > g_end {
                    return false;
                }
                ca = read_i16_be(&self.data, cursor).unwrap() as f32 / 16384.0;
                cd = read_i16_be(&self.data, cursor + 2).unwrap() as f32 / 16384.0;
                cursor += 4;
            } else if (flags & WE_HAVE_A_TWO_BY_TWO) != 0 {
                if cursor + 8 > g_end {
                    return false;
                }
                ca = read_i16_be(&self.data, cursor).unwrap() as f32 / 16384.0;
                cb = read_i16_be(&self.data, cursor + 2).unwrap() as f32 / 16384.0;
                cc = read_i16_be(&self.data, cursor + 4).unwrap() as f32 / 16384.0;
                cd = read_i16_be(&self.data, cursor + 6).unwrap() as f32 / 16384.0;
                cursor += 8;
            }

            // Compose parent * child affine transforms
            let [pa, pb, pc, pd, ptx, pty] = parent;
            let composed = [
                pa * ca + pc * cb,
                pb * ca + pd * cb,
                pa * cc + pc * cd,
                pb * cc + pd * cd,
                pa * tx + pc * ty + ptx,
                pb * tx + pd * ty + pty,
            ];

            let _ = self.extract_glyf_contours_recursive(
                comp_gid,
                composed,
                asc_units,
                em,
                depth + 1,
                out_curves,
            );

            if (flags & MORE_COMPONENTS) == 0 {
                break;
            }
        }
        true
    }
}

/// Extracted TrueType quadratic Bézier glyph outline normalized to em units (Y-down).
///
/// Coordinates are expressed in em units (`units / units_per_em`) with `y = 0.0` at the
/// font's ascender line and positive Y pointing downward (baseline at `ascender`).
#[derive(Debug, Clone)]
pub struct GlyphOutline {
    pub advance_width: f32,
    pub ascender: f32,
    pub descender: f32,
    /// Tight bounding box `[min_x, min_y, max_x, max_y]` in em units (Y-down).
    pub bounds: [f32; 4],
    /// Quadratic Bézier segments `(p0, p1, p2)` in em units (Y-down).
    pub curves: Vec<([f32; 2], [f32; 2], [f32; 2])>,
}
