//! Pure Rust OpenType / TrueType font parser, metrics extractor, and font database.
//!
//! Parses sfnt container tables: `head`, `hhea`, `maxp`, `OS/2`, `hmtx`, `cmap` (Formats 4 & 12),
//! and `kern` (Format 0) directly from binary font data without external dependencies.
//! Provides authentic font face metrics, glyph advance widths, and optical pair kerning.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use strata_primitives::geom::LayoutUnit;
use strata_primitives::AtomId;
use strata_style::types::{FontStyle, FontWeight};

use super::font_metrics::FontMetrics;

/// Errors that can occur when parsing OpenType / TrueType font files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenTypeParseError {
    UnexpectedEof,
    InvalidSignature(u32),
    TableNotFound(&'static str),
    InvalidTableData(&'static str),
}

impl std::fmt::Display for OpenTypeParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnexpectedEof => write!(f, "Unexpected EOF while parsing font binary"),
            Self::InvalidSignature(sig) => write!(f, "Invalid sfnt signature: 0x{:08X}", sig),
            Self::TableNotFound(tag) => write!(f, "Required font table not found: {}", tag),
            Self::InvalidTableData(msg) => write!(f, "Invalid table data: {}", msg),
        }
    }
}

impl std::error::Error for OpenTypeParseError {}

#[inline(always)]
fn read_u16_be(data: &[u8], offset: usize) -> Option<u16> {
    if offset + 2 <= data.len() {
        Some(u16::from_be_bytes([data[offset], data[offset + 1]]))
    } else {
        None
    }
}

#[inline(always)]
fn read_i16_be(data: &[u8], offset: usize) -> Option<i16> {
    if offset + 2 <= data.len() {
        Some(i16::from_be_bytes([data[offset], data[offset + 1]]))
    } else {
        None
    }
}

#[inline(always)]
fn read_u32_be(data: &[u8], offset: usize) -> Option<u32> {
    if offset + 4 <= data.len() {
        Some(u32::from_be_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]))
    } else {
        None
    }
}

/// Parsed OpenType / TrueType font face.
#[derive(Clone)]
pub struct OpenTypeFont {
    data: Arc<[u8]>,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub typo_ascender: i16,
    pub typo_descender: i16,
    pub typo_line_gap: i16,
    pub x_height: Option<i16>,
    pub cap_height: Option<i16>,
    pub weight_class: u16,
    pub is_italic: bool,
    pub is_monospace: bool,
    pub num_glyphs: u16,
    pub number_of_h_metrics: u16,
    hmtx_offset: usize,
    cmap_subtable_offset: usize,
    cmap_format: u16,
    kern_subtable_offset: Option<usize>,
    loca_offset: Option<usize>,
    glyf_offset: Option<usize>,
    index_to_loc_format: i16,
    pub gsub_offset: Option<usize>,
    pub supported_features: Vec<[u8; 4]>,
}

impl std::fmt::Debug for OpenTypeFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenTypeFont")
            .field("units_per_em", &self.units_per_em)
            .field("ascender", &self.ascender)
            .field("descender", &self.descender)
            .field("line_gap", &self.line_gap)
            .field("weight_class", &self.weight_class)
            .field("is_italic", &self.is_italic)
            .field("is_monospace", &self.is_monospace)
            .field("num_glyphs", &self.num_glyphs)
            .finish()
    }
}

impl OpenTypeFont {
    /// Parses an OpenType or TrueType font from memory.
    pub fn parse(bytes: &[u8]) -> Result<Self, OpenTypeParseError> {
        if bytes.len() < 12 {
            return Err(OpenTypeParseError::UnexpectedEof);
        }

        let sfnt_version = read_u32_be(bytes, 0).ok_or(OpenTypeParseError::UnexpectedEof)?;
        // TrueType 1.0 (0x00010000), OpenType CFF (0x4F54544F 'OTTO'), Apple TrueType (0x74727565 'true'), typ1 (0x74797031)
        if sfnt_version != 0x00010000
            && sfnt_version != 0x4F54544F
            && sfnt_version != 0x74727565
            && sfnt_version != 0x74797031
        {
            return Err(OpenTypeParseError::InvalidSignature(sfnt_version));
        }

        let num_tables = read_u16_be(bytes, 4).ok_or(OpenTypeParseError::UnexpectedEof)? as usize;
        if bytes.len() < 12 + num_tables * 16 {
            return Err(OpenTypeParseError::UnexpectedEof);
        }

        let mut head_offset = None;
        let mut hhea_offset = None;
        let mut maxp_offset = None;
        let mut os2_offset = None;
        let mut hmtx_offset = None;
        let mut cmap_offset = None;
        let mut kern_offset = None;
        let mut loca_offset = None;
        let mut glyf_offset = None;
        let mut gsub_offset = None;

        for i in 0..num_tables {
            let entry_offset = 12 + i * 16;
            let tag = &bytes[entry_offset..entry_offset + 4];
            let offset = read_u32_be(bytes, entry_offset + 8).unwrap() as usize;

            match tag {
                b"head" => head_offset = Some(offset),
                b"hhea" => hhea_offset = Some(offset),
                b"maxp" => maxp_offset = Some(offset),
                b"OS/2" => os2_offset = Some(offset),
                b"hmtx" => hmtx_offset = Some(offset),
                b"cmap" => cmap_offset = Some(offset),
                b"kern" => kern_offset = Some(offset),
                b"loca" => loca_offset = Some(offset),
                b"glyf" => glyf_offset = Some(offset),
                b"GSUB" => gsub_offset = Some(offset),
                _ => {}
            }
        }

        let head_off = head_offset.ok_or(OpenTypeParseError::TableNotFound("head"))?;
        let hhea_off = hhea_offset.ok_or(OpenTypeParseError::TableNotFound("hhea"))?;
        let hmtx_off = hmtx_offset.ok_or(OpenTypeParseError::TableNotFound("hmtx"))?;
        let cmap_off = cmap_offset.ok_or(OpenTypeParseError::TableNotFound("cmap"))?;

        // 1. Read 'head'
        let units_per_em = read_u16_be(bytes, head_off + 18).unwrap_or(1000).max(16);
        let mac_style = read_u16_be(bytes, head_off + 44).unwrap_or(0);
        let head_bold = (mac_style & 1) != 0;
        let head_italic = (mac_style & 2) != 0;
        let index_to_loc_format = read_i16_be(bytes, head_off + 50).unwrap_or(0);

        // 2. Read 'hhea'
        let ascender = read_i16_be(bytes, hhea_off + 4).unwrap_or(units_per_em as i16 * 4 / 5);
        let descender = read_i16_be(bytes, hhea_off + 6).unwrap_or(-(units_per_em as i16 / 5));
        let line_gap = read_i16_be(bytes, hhea_off + 8).unwrap_or(0);
        let number_of_h_metrics = read_u16_be(bytes, hhea_off + 34).unwrap_or(1);

        // 3. Read 'maxp'
        let num_glyphs = if let Some(off) = maxp_offset {
            read_u16_be(bytes, off + 4).unwrap_or(1)
        } else {
            number_of_h_metrics
        };

        // 4. Read 'OS/2' (if present)
        let mut weight_class = if head_bold { 700 } else { 400 };
        let mut is_italic = head_italic;
        let mut is_monospace = false;
        let mut typo_ascender = ascender;
        let mut typo_descender = descender;
        let mut typo_line_gap = line_gap;
        let mut x_height = None;
        let mut cap_height = None;

        if let Some(off) = os2_offset {
            if let Some(version) = read_u16_be(bytes, off) {
                if let Some(w) = read_u16_be(bytes, off + 4) {
                    if w > 0 {
                        weight_class = w;
                    }
                }
                if let Some(panose4) = bytes.get(off + 35) {
                    if *panose4 == 9 {
                        is_monospace = true;
                    }
                }
                let use_typo_metrics = if let Some(sel) = read_u16_be(bytes, off + 62) {
                    if (sel & 1) != 0 {
                        is_italic = true;
                    }
                    (sel & 0x0080) != 0
                } else {
                    false
                };
                if let Some(t_asc) = read_i16_be(bytes, off + 68) {
                    if (use_typo_metrics || typo_ascender == 0) && t_asc != 0 {
                        typo_ascender = t_asc;
                    }
                }
                if let Some(t_desc) = read_i16_be(bytes, off + 70) {
                    if (use_typo_metrics || typo_descender == 0) && t_desc != 0 {
                        typo_descender = t_desc;
                    }
                }
                if let Some(t_gap) = read_i16_be(bytes, off + 72) {
                    if use_typo_metrics || typo_line_gap == 0 {
                        typo_line_gap = t_gap;
                    }
                }
                if version >= 2 {
                    if let Some(xh) = read_i16_be(bytes, off + 86) {
                        if xh > 0 {
                            x_height = Some(xh);
                        }
                    }
                    if let Some(ch) = read_i16_be(bytes, off + 88) {
                        if ch > 0 {
                            cap_height = Some(ch);
                        }
                    }
                }
            }
        }

        // 5. Read 'cmap'
        let num_cmap_subtables =
            read_u16_be(bytes, cmap_off + 2).ok_or(OpenTypeParseError::UnexpectedEof)? as usize;
        let mut chosen_subtable = None;
        let mut chosen_format = 0;

        for s in 0..num_cmap_subtables {
            let record_off = cmap_off + 4 + s * 8;
            let platform_id = read_u16_be(bytes, record_off).unwrap_or(0);
            let encoding_id = read_u16_be(bytes, record_off + 2).unwrap_or(0);
            let sub_off = cmap_off + read_u32_be(bytes, record_off + 4).unwrap_or(0) as usize;

            let format = read_u16_be(bytes, sub_off).unwrap_or(0);
            // Format 12 (Unicode 32-bit UCS-4) is preferred
            if format == 12 && (platform_id == 0 || (platform_id == 3 && encoding_id == 10)) {
                chosen_subtable = Some(sub_off);
                chosen_format = 12;
                break;
            }
            // Format 4 (Unicode 16-bit BMP)
            if format == 4
                && (platform_id == 0
                    || (platform_id == 3 && (encoding_id == 1 || encoding_id == 0)))
                && chosen_format != 12
            {
                chosen_subtable = Some(sub_off);
                chosen_format = 4;
            }
        }

        let (cmap_subtable_offset, cmap_format) = match chosen_subtable {
            Some(off) => (off, chosen_format),
            None => return Err(OpenTypeParseError::TableNotFound("cmap Unicode subtable")),
        };

        // 6. Read 'kern' table (Format 0 pair kerning)
        let mut kern_subtable_offset = None;
        if let Some(k_off) = kern_offset {
            let version = read_u16_be(bytes, k_off).unwrap_or(1);
            let n_tables = read_u16_be(bytes, k_off + 2).unwrap_or(0);
            if version == 0 && n_tables > 0 {
                let sub_off = k_off + 4;
                let sub_version = read_u16_be(bytes, sub_off).unwrap_or(0);
                let coverage = read_u16_be(bytes, sub_off + 4).unwrap_or(0);
                // Format 0 (horizontal, kerning)
                if sub_version == 0 && (coverage & 1) != 0 && (coverage >> 8) == 0 {
                    kern_subtable_offset = Some(sub_off + 6);
                }
            }
        }

        // 7. Read 'GSUB' table (Glyph Substitution features: liga, calt, dlig, smcp)
        let mut supported_features = Vec::new();
        if let Some(gsub_off) = gsub_offset {
            if let Some(feature_list_rel) = read_u16_be(bytes, gsub_off + 6) {
                let feature_list_off = gsub_off + feature_list_rel as usize;
                if let Some(feature_count) = read_u16_be(bytes, feature_list_off) {
                    for fi in 0..feature_count as usize {
                        let rec_off = feature_list_off + 2 + fi * 6;
                        if rec_off + 4 <= bytes.len() {
                            let tag: [u8; 4] = [
                                bytes[rec_off],
                                bytes[rec_off + 1],
                                bytes[rec_off + 2],
                                bytes[rec_off + 3],
                            ];
                            if !supported_features.contains(&tag) {
                                supported_features.push(tag);
                            }
                        }
                    }
                }
            }
        }

        Ok(Self {
            data: Arc::from(bytes.to_vec()),
            units_per_em,
            ascender,
            descender,
            line_gap,
            typo_ascender,
            typo_descender,
            typo_line_gap,
            x_height,
            cap_height,
            weight_class,
            is_italic,
            is_monospace,
            num_glyphs,
            number_of_h_metrics,
            hmtx_offset: hmtx_off,
            cmap_subtable_offset,
            cmap_format,
            kern_subtable_offset,
            loca_offset,
            glyf_offset,
            index_to_loc_format,
            gsub_offset,
            supported_features,
        })
    }

    /// Checks whether this font supports a specific OpenType feature tag (e.g. `*b"liga"`, `*b"calt"`, `*b"dlig"`, `*b"smcp"`).
    #[inline]
    pub fn has_feature(&self, tag: &[u8; 4]) -> bool {
        self.supported_features.contains(tag)
    }

    /// Resolves character to glyph ID via cmap subtable.
    pub fn glyph_id(&self, c: char) -> u16 {
        let cp = c as u32;
        if self.cmap_format == 12 {
            // Format 12: 32-bit sequential groups
            let num_groups =
                read_u32_be(&self.data, self.cmap_subtable_offset + 12).unwrap_or(0) as usize;
            let groups_start = self.cmap_subtable_offset + 16;

            let mut low = 0;
            let mut high = num_groups;
            while low < high {
                let mid = (low + high) / 2;
                let entry_off = groups_start + mid * 12;
                let start_char = read_u32_be(&self.data, entry_off).unwrap_or(u32::MAX);
                let end_char = read_u32_be(&self.data, entry_off + 4).unwrap_or(0);
                let start_glyph = read_u32_be(&self.data, entry_off + 8).unwrap_or(0);

                if cp < start_char {
                    high = mid;
                } else if cp > end_char {
                    low = mid + 1;
                } else {
                    return (start_glyph + (cp - start_char)) as u16;
                }
            }
            0
        } else if self.cmap_format == 4 {
            if cp > 0xFFFF {
                return 0;
            }
            let seg_count =
                (read_u16_be(&self.data, self.cmap_subtable_offset + 6).unwrap_or(0) / 2) as usize;
            if seg_count == 0 {
                return 0;
            }

            let end_codes_start = self.cmap_subtable_offset + 14;
            let start_codes_start = end_codes_start + seg_count * 2 + 2;
            let id_deltas_start = start_codes_start + seg_count * 2;
            let id_range_offsets_start = id_deltas_start + seg_count * 2;

            for i in 0..seg_count {
                let end_code = read_u16_be(&self.data, end_codes_start + i * 2).unwrap_or(0) as u32;
                if end_code >= cp {
                    let start_code =
                        read_u16_be(&self.data, start_codes_start + i * 2).unwrap_or(0) as u32;
                    if start_code <= cp {
                        let id_delta =
                            read_i16_be(&self.data, id_deltas_start + i * 2).unwrap_or(0) as i32;
                        let id_range_offset =
                            read_u16_be(&self.data, id_range_offsets_start + i * 2).unwrap_or(0)
                                as usize;

                        if id_range_offset == 0 {
                            return ((cp as i32 + id_delta) & 0xFFFF) as u16;
                        } else {
                            let glyph_offset = id_range_offsets_start
                                + i * 2
                                + id_range_offset
                                + (cp - start_code) as usize * 2;
                            if let Some(glyph_id) = read_u16_be(&self.data, glyph_offset) {
                                if glyph_id != 0 {
                                    return ((glyph_id as i32 + id_delta) & 0xFFFF) as u16;
                                }
                            }
                        }
                    }
                    break;
                }
            }
            0
        } else {
            0
        }
    }

    /// Retrieves glyph advance width in font design units from `hmtx`.
    #[inline]
    pub fn glyph_advance_units(&self, gid: u16) -> u16 {
        if self.number_of_h_metrics == 0 {
            return self.units_per_em;
        }
        if gid < self.number_of_h_metrics {
            let offset = self.hmtx_offset + (gid as usize) * 4;
            read_u16_be(&self.data, offset).unwrap_or(self.units_per_em)
        } else {
            let offset = self.hmtx_offset + (self.number_of_h_metrics as usize - 1) * 4;
            read_u16_be(&self.data, offset).unwrap_or(self.units_per_em)
        }
    }

    /// Advance width in ems (fraction of font size).
    #[inline]
    pub fn glyph_advance_em(&self, gid: u16) -> f32 {
        self.glyph_advance_units(gid) as f32 / self.units_per_em.max(1) as f32
    }

    /// Advance width in CSS pixels for a given font size.
    #[inline]
    pub fn glyph_advance(&self, gid: u16, font_size: f32) -> f32 {
        self.glyph_advance_em(gid) * font_size
    }

    /// Physical right-most glyph outline bound (`xMax`) in ems from the `glyf` header, if present.
    ///
    /// Returns `None` for empty glyphs (e.g. spaces) or non-TrueType fonts.
    #[inline]
    pub fn glyph_x_max_em(&self, gid: u16) -> Option<f32> {
        let (start, end) = self.glyf_byte_range(gid)?;
        if end.saturating_sub(start) < 10 {
            return None;
        }
        let x_max = read_i16_be(&self.data, start + 6)?;
        Some(x_max as f32 / self.units_per_em.max(1) as f32)
    }

    /// Physical right-most glyph outline bound (`xMax`) in CSS pixels for a given font size.
    #[inline]
    pub fn glyph_x_max(&self, gid: u16, font_size: f32) -> Option<f32> {
        self.glyph_x_max_em(gid).map(|em| em * font_size)
    }

    /// Computes advance width in CSS pixels for a character.
    #[inline]
    pub fn char_advance(&self, c: char, font_size: f32) -> f32 {
        let gid = self.glyph_id(c);
        self.glyph_advance(gid, font_size)
    }

    /// Retrieves pair kerning adjustment between two glyphs in font design units.
    pub fn pair_kerning_units(&self, left_gid: u16, right_gid: u16) -> i16 {
        let sub_off = match self.kern_subtable_offset {
            Some(off) => off,
            None => return 0,
        };

        let n_pairs = read_u16_be(&self.data, sub_off).unwrap_or(0) as usize;
        let pairs_start = sub_off + 8;
        let target_pair = ((left_gid as u32) << 16) | (right_gid as u32);

        let mut low = 0;
        let mut high = n_pairs;
        while low < high {
            let mid = (low + high) / 2;
            let pair_off = pairs_start + mid * 6;
            let pair = read_u32_be(&self.data, pair_off).unwrap_or(u32::MAX);
            if pair < target_pair {
                low = mid + 1;
            } else if pair > target_pair {
                high = mid;
            } else {
                return read_i16_be(&self.data, pair_off + 4).unwrap_or(0);
            }
        }
        0
    }

    /// Pair kerning adjustment in ems.
    #[inline]
    pub fn pair_kerning_em(&self, left_gid: u16, right_gid: u16) -> f32 {
        self.pair_kerning_units(left_gid, right_gid) as f32 / self.units_per_em.max(1) as f32
    }

    /// Pair kerning adjustment in CSS pixels for a given font size.
    #[inline]
    pub fn pair_kerning(&self, left_gid: u16, right_gid: u16, font_size: f32) -> f32 {
        self.pair_kerning_em(left_gid, right_gid) * font_size
    }

    /// Generates exact `FontMetrics` scaled to CSS pixels.
    pub fn font_metrics(&self, font_size: f32) -> FontMetrics {
        let scale = font_size / self.units_per_em.max(1) as f32;
        let ascent = ((self.typo_ascender as f32 * scale).max(0.0) * LayoutUnit::SCALE).round()
            / LayoutUnit::SCALE;
        let descent = (((-self.typo_descender).max(0) as f32 * scale) * LayoutUnit::SCALE).round()
            / LayoutUnit::SCALE;
        let line_gap = ((self.typo_line_gap.max(0) as f32 * scale) * LayoutUnit::SCALE).round()
            / LayoutUnit::SCALE;

        let x_height = match self.x_height {
            Some(xh) if xh > 0 => {
                ((xh as f32 * scale) * LayoutUnit::SCALE).round() / LayoutUnit::SCALE
            }
            _ => (ascent * 0.52 * LayoutUnit::SCALE).round() / LayoutUnit::SCALE,
        };

        let cap_height = match self.cap_height {
            Some(ch) if ch > 0 => {
                ((ch as f32 * scale) * LayoutUnit::SCALE).round() / LayoutUnit::SCALE
            }
            _ => (ascent * 0.72 * LayoutUnit::SCALE).round() / LayoutUnit::SCALE,
        };

        FontMetrics {
            ascent: LayoutUnit::from_f32(ascent),
            descent: LayoutUnit::from_f32(descent),
            line_gap: LayoutUnit::from_f32(line_gap),
            x_height: LayoutUnit::from_f32(x_height),
            cap_height: LayoutUnit::from_f32(cap_height),
            units_per_em: self.units_per_em,
            font_size,
        }
    }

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

    fn glyf_byte_range(&self, gid: u16) -> Option<(usize, usize)> {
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

/// Global Thread-Safe Font Database managing OpenType font faces.
pub struct FontDatabase {
    fonts: RwLock<HashMap<(String, u16, bool), Arc<OpenTypeFont>>>,
}

impl Default for FontDatabase {
    fn default() -> Self {
        Self::new()
    }
}

impl FontDatabase {
    pub fn new() -> Self {
        let db = Self {
            fonts: RwLock::new(HashMap::new()),
        };
        db.load_standard_system_fonts();
        db
    }

    /// Registers font data for a specific family name.
    pub fn register_font_data(
        &self,
        family: &str,
        data: &[u8],
    ) -> Result<Arc<OpenTypeFont>, OpenTypeParseError> {
        let font = Arc::new(OpenTypeFont::parse(data)?);
        let key = (family.to_lowercase(), font.weight_class, font.is_italic);
        if let Ok(mut lock) = self.fonts.write() {
            lock.insert(key, font.clone());
        }
        Ok(font)
    }

    /// Queries the best matching OpenType font face for family, weight, and style.
    pub fn query_font(
        &self,
        family_name: &str,
        weight: FontWeight,
        style: FontStyle,
    ) -> Option<Arc<OpenTypeFont>> {
        let target_weight = match weight {
            FontWeight::Thin => 100,
            FontWeight::ExtraLight => 200,
            FontWeight::Light => 300,
            FontWeight::Normal => 400,
            FontWeight::Medium => 500,
            FontWeight::SemiBold => 600,
            FontWeight::Bold => 700,
            FontWeight::ExtraBold => 800,
            FontWeight::Black => 900,
        };
        let is_italic = matches!(style, FontStyle::Italic | FontStyle::Oblique);
        let family_lower = family_name.to_lowercase();

        if let Ok(lock) = self.fonts.read() {
            // Exact match
            if let Some(font) = lock.get(&(family_lower.clone(), target_weight, is_italic)) {
                return Some(font.clone());
            }

            // Closest weight match with same italic
            let mut best_match: Option<(u16, Arc<OpenTypeFont>)> = None;
            for ((fam, w, it), font) in lock.iter() {
                if fam == &family_lower && *it == is_italic {
                    let diff = (*w as i32 - target_weight as i32).unsigned_abs() as u16;
                    match best_match {
                        Some((best_diff, _)) if diff < best_diff => {
                            best_match = Some((diff, font.clone()));
                        }
                        None => {
                            best_match = Some((diff, font.clone()));
                        }
                        _ => {}
                    }
                }
            }
            if let Some((_, font)) = best_match {
                return Some(font);
            }

            // Fallback: any font for family
            for ((fam, _, _), font) in lock.iter() {
                if fam == &family_lower {
                    return Some(font.clone());
                }
            }
        }

        // Try dynamically loading from disk
        if let Some(font) = self.try_load_system_font(&family_lower, target_weight, is_italic) {
            return Some(font);
        }

        None
    }

    fn try_load_system_font(
        &self,
        family: &str,
        target_weight: u16,
        is_italic: bool,
    ) -> Option<Arc<OpenTypeFont>> {
        let is_bold = target_weight >= 600;
        let candidates = match family {
            "dejavu sans" | "sans-serif" | "sans" => {
                if is_bold && is_italic {
                    vec!["/usr/share/fonts/truetype/dejavu/DejaVuSans-BoldOblique.ttf"]
                } else if is_bold {
                    vec!["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]
                } else if is_italic {
                    vec!["/usr/share/fonts/truetype/dejavu/DejaVuSans-Oblique.ttf"]
                } else {
                    vec!["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"]
                }
            }
            "dejavu sans mono" | "monospace" | "mono" => {
                if is_bold {
                    vec!["/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf"]
                } else {
                    vec!["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"]
                }
            }
            "dejavu serif" | "serif" => {
                if is_bold {
                    vec!["/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf"]
                } else {
                    vec!["/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"]
                }
            }
            _ => vec![],
        };

        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(font) = self.register_font_data(family, &bytes) {
                    return Some(font);
                }
            }
        }
        None
    }

    fn load_standard_system_fonts(&self) {
        let slots: &[(&str, &[&str])] = &[
            (
                "dejavu sans",
                &[
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                    "/usr/share/fonts/TTF/DejaVuSans.ttf",
                    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                    "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf",
                    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                    "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
                    "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
                    "/System/Library/Fonts/Supplemental/Arial.ttf",
                    "C:\\Windows\\Fonts\\segoeui.ttf",
                    "C:\\Windows\\Fonts\\arial.ttf",
                ],
            ),
            (
                "dejavu sans",
                &[
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
                    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                    "/usr/share/fonts/truetype/liberation2/LiberationSans-Bold.ttf",
                    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
                    "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
                    "/usr/share/fonts/truetype/freefont/FreeSansBold.ttf",
                    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                    "C:\\Windows\\Fonts\\segoeuib.ttf",
                    "C:\\Windows\\Fonts\\arialbd.ttf",
                ],
            ),
            (
                "dejavu sans mono",
                &[
                    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                    "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
                    "/usr/share/fonts/dejavu-sans-mono-fonts/DejaVuSansMono.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
                    "/usr/share/fonts/truetype/liberation2/LiberationMono-Regular.ttf",
                    "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf",
                    "/usr/share/fonts/truetype/freefont/FreeMono.ttf",
                    "/System/Library/Fonts/Supplemental/Courier New.ttf",
                    "C:\\Windows\\Fonts\\consola.ttf",
                ],
            ),
            (
                "dejavu sans mono",
                &[
                    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
                    "/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf",
                    "/usr/share/fonts/dejavu-sans-mono-fonts/DejaVuSansMono-Bold.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf",
                    "/usr/share/fonts/truetype/liberation2/LiberationMono-Bold.ttf",
                    "/usr/share/fonts/truetype/ubuntu/UbuntuMono-B.ttf",
                    "/usr/share/fonts/truetype/freefont/FreeMonoBold.ttf",
                    "/System/Library/Fonts/Supplemental/Courier New Bold.ttf",
                    "C:\\Windows\\Fonts\\consolab.ttf",
                ],
            ),
            (
                "dejavu serif",
                &[
                    "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
                    "/usr/share/fonts/TTF/DejaVuSerif.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
                    "/usr/share/fonts/truetype/freefont/FreeSerif.ttf",
                    "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
                    "C:\\Windows\\Fonts\\times.ttf",
                ],
            ),
            (
                "dejavu serif",
                &[
                    "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
                    "/usr/share/fonts/TTF/DejaVuSerif-Bold.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
                    "/usr/share/fonts/truetype/freefont/FreeSerifBold.ttf",
                    "/System/Library/Fonts/Supplemental/Times New Roman Bold.ttf",
                    "C:\\Windows\\Fonts\\timesbd.ttf",
                ],
            ),
        ];

        for (family, paths) in slots {
            for path in *paths {
                if let Ok(bytes) = std::fs::read(path) {
                    if self.register_font_data(family, &bytes).is_ok() {
                        break;
                    }
                }
            }
        }
    }
}

/// Global shared font database instance.
static GLOBAL_FONT_DATABASE: OnceLock<FontDatabase> = OnceLock::new();

/// Returns reference to the global font database.
pub fn font_database() -> &'static FontDatabase {
    GLOBAL_FONT_DATABASE.get_or_init(FontDatabase::new)
}

/// Helper to lookup an OpenType font for an AtomId font family.
pub fn lookup_font_for_style(
    family: AtomId,
    weight: FontWeight,
    style: FontStyle,
) -> Option<Arc<OpenTypeFont>> {
    let db = font_database();
    if let Some(family_name) = strata_primitives::atom::resolve(family) {
        if let Some(font) = db.query_font(&family_name, weight, style) {
            return Some(font);
        }
    }

    if family == AtomId::FONT_MONO {
        if let Some(font) = db.query_font("dejavu sans mono", weight, style) {
            return Some(font);
        }
    }

    db.query_font("dejavu sans", weight, style)
}
