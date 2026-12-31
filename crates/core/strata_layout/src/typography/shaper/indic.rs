//! Indic Universal Shaping Engine (USE) conjuncts, Reph, and pre-base vowel reordering.

use super::super::font_metrics::FontMetrics;
use super::tables::KNOWN_LIGATURES;
use super::{compute_mark_offset, is_combining_mark, LigatureKind, ShapedGlyph, TextShaper};
use strata_primitives::geom::LayoutUnit;

impl TextShaper {
    /// Shapes an Indic script text run according to Universal Shaping Engine (USE) rules:
    /// akhand conjuncts, half-forms, Reph handling, and pre-base vowel reordering.
    pub(super) fn shape_indic_run(&self, text: &str, metrics: &FontMetrics) -> Vec<ShapedGlyph> {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let n = chars.len();
        let mut glyphs = Vec::with_capacity(n);
        let mut i = 0;

        while i < n {
            let (byte_idx, c) = chars[i];

            // 1. Check for known Indic conjunct ligatures starting at current position (e.g. क्ष, त्र, ज्ञ, श्र, त्त, द्व, etc.)
            let slice = &text[byte_idx..];
            let mut matched_conjunct = None;
            for lig in KNOWN_LIGATURES {
                if lig.kind == LigatureKind::Indic && slice.starts_with(lig.pattern) {
                    matched_conjunct = Some(lig);
                    break;
                }
            }

            if let Some(lig) = matched_conjunct {
                let lig_char_count = lig.pattern.chars().count();
                let next_idx = i + lig_char_count;

                // Check if followed by a pre-base vowel sign that must reorder before this conjunct
                if next_idx < n && is_indic_pre_base_vowel(chars[next_idx].1) {
                    let (v_byte_idx, v_c) = chars[next_idx];
                    let v_len = v_c.len_utf8();
                    // Reorder pre-base vowel: emit pre-base vowel first
                    glyphs.push(ShapedGlyph {
                        glyph_id: v_c as u32,
                        cluster: v_byte_idx as u32,
                        source_bytes: v_len as u16,
                        x_advance: LayoutUnit::from_f32(metrics.font_size * 0.25),
                        y_advance: LayoutUnit::ZERO,
                        x_offset: LayoutUnit::ZERO,
                        y_offset: LayoutUnit::ZERO,
                        is_ligature: false,
                        is_space: false,
                        is_mark: true,
                    });

                    // Then emit the conjunct
                    glyphs.push(ShapedGlyph {
                        glyph_id: lig.glyph_id,
                        cluster: byte_idx as u32,
                        source_bytes: lig.pattern.len() as u16,
                        x_advance: LayoutUnit::from_f32(metrics.font_size * lig.advance_factor),
                        y_advance: LayoutUnit::ZERO,
                        x_offset: LayoutUnit::ZERO,
                        y_offset: LayoutUnit::ZERO,
                        is_ligature: true,
                        is_space: false,
                        is_mark: false,
                    });

                    i = next_idx + 1;
                    continue;
                } else {
                    glyphs.push(ShapedGlyph {
                        glyph_id: lig.glyph_id,
                        cluster: byte_idx as u32,
                        source_bytes: lig.pattern.len() as u16,
                        x_advance: LayoutUnit::from_f32(metrics.font_size * lig.advance_factor),
                        y_advance: LayoutUnit::ZERO,
                        x_offset: LayoutUnit::ZERO,
                        y_offset: LayoutUnit::ZERO,
                        is_ligature: true,
                        is_space: false,
                        is_mark: false,
                    });
                    i = next_idx;
                    continue;
                }
            }

            // 2. Check for Reph: Ra + Virama followed by a base consonant
            // In Devanagari: 'र' (U+0930) + Virama (U+094D) + Consonant
            if (c == '\u{0930}' || c == '\u{09B0}' || c == '\u{0A30}' || c == '\u{0AB0}')
                && i + 1 < n
                && is_indic_virama(chars[i + 1].1)
                && i + 2 < n
                && is_indic_consonant(chars[i + 2].1)
            {
                let base_consonant_idx = i + 2;
                let (base_byte_idx, base_c) = chars[base_consonant_idx];
                let base_len = base_c.len_utf8();
                let next_after_base = base_consonant_idx + 1;

                // Check if base consonant is followed by a pre-base vowel sign
                if next_after_base < n && is_indic_pre_base_vowel(chars[next_after_base].1) {
                    let (v_byte, v_c) = chars[next_after_base];
                    // Emit pre-base vowel
                    glyphs.push(ShapedGlyph {
                        glyph_id: v_c as u32,
                        cluster: v_byte as u32,
                        source_bytes: v_c.len_utf8() as u16,
                        x_advance: LayoutUnit::from_f32(metrics.font_size * 0.25),
                        y_advance: LayoutUnit::ZERO,
                        x_offset: LayoutUnit::ZERO,
                        y_offset: LayoutUnit::ZERO,
                        is_ligature: false,
                        is_space: false,
                        is_mark: true,
                    });
                }

                // Emit base consonant
                let base_advance = Self::character_advance(base_c, metrics.font_size);
                glyphs.push(ShapedGlyph {
                    glyph_id: base_c as u32,
                    cluster: base_byte_idx as u32,
                    source_bytes: base_len as u16,
                    x_advance: LayoutUnit::from_f32(base_advance),
                    y_advance: LayoutUnit::ZERO,
                    x_offset: LayoutUnit::ZERO,
                    y_offset: LayoutUnit::ZERO,
                    is_ligature: false,
                    is_space: false,
                    is_mark: false,
                });

                // Emit Reph mark above base consonant
                glyphs.push(ShapedGlyph {
                    glyph_id: 0x094D, // Virama / Reph mark
                    cluster: byte_idx as u32,
                    source_bytes: (chars[i + 1].0 + chars[i + 1].1.len_utf8() - byte_idx) as u16,
                    x_advance: LayoutUnit::ZERO,
                    y_advance: LayoutUnit::ZERO,
                    x_offset: LayoutUnit::ZERO,
                    y_offset: LayoutUnit::from_f32(metrics.font_size * 0.40),
                    is_ligature: true,
                    is_space: false,
                    is_mark: true,
                });

                if next_after_base < n && is_indic_pre_base_vowel(chars[next_after_base].1) {
                    i = next_after_base + 1;
                } else {
                    i = base_consonant_idx + 1;
                }
                continue;
            }

            // 3. Check for standard Consonant + Pre-Base Vowel Sign Reordering
            if is_indic_consonant(c) {
                // Look ahead for pre-base vowel sign
                let mut pre_base_idx = None;
                if i + 1 < n && is_indic_pre_base_vowel(chars[i + 1].1) {
                    pre_base_idx = Some(i + 1);
                } else if i + 2 < n
                    && is_indic_virama(chars[i + 1].1)
                    && is_indic_consonant(chars[i + 2].1)
                {
                    // Consonant + Virama + Consonant (half form + base)
                    if i + 3 < n && is_indic_pre_base_vowel(chars[i + 3].1) {
                        pre_base_idx = Some(i + 3);
                    }
                }

                if let Some(pb_idx) = pre_base_idx {
                    let (pb_byte, pb_c) = chars[pb_idx];
                    // USE rule: Pre-base vowel sign is reordered to precede the consonant cluster visually
                    glyphs.push(ShapedGlyph {
                        glyph_id: pb_c as u32,
                        cluster: pb_byte as u32,
                        source_bytes: pb_c.len_utf8() as u16,
                        x_advance: LayoutUnit::from_f32(metrics.font_size * 0.25),
                        y_advance: LayoutUnit::ZERO,
                        x_offset: LayoutUnit::ZERO,
                        y_offset: LayoutUnit::ZERO,
                        is_ligature: false,
                        is_space: false,
                        is_mark: true,
                    });

                    // Emit consonant cluster up to pb_idx
                    for &(k_byte, k_c) in &chars[i..pb_idx] {
                        let is_v = is_indic_virama(k_c);
                        let adv = if is_v {
                            LayoutUnit::ZERO
                        } else {
                            LayoutUnit::from_f32(Self::character_advance(k_c, metrics.font_size))
                        };
                        glyphs.push(ShapedGlyph {
                            glyph_id: k_c as u32,
                            cluster: k_byte as u32,
                            source_bytes: k_c.len_utf8() as u16,
                            x_advance: adv,
                            y_advance: LayoutUnit::ZERO,
                            x_offset: LayoutUnit::ZERO,
                            y_offset: LayoutUnit::ZERO,
                            is_ligature: false,
                            is_space: false,
                            is_mark: is_v,
                        });
                    }

                    i = pb_idx + 1;
                    continue;
                }
            }

            // 4. Combining marks and generic characters
            let c_len = c.len_utf8();
            if is_combining_mark(c) {
                let y_offset = compute_mark_offset(c, metrics.font_size);
                glyphs.push(ShapedGlyph {
                    glyph_id: c as u32,
                    cluster: byte_idx as u32,
                    source_bytes: c_len as u16,
                    x_advance: LayoutUnit::ZERO,
                    y_advance: LayoutUnit::ZERO,
                    x_offset: LayoutUnit::ZERO,
                    y_offset,
                    is_ligature: false,
                    is_space: false,
                    is_mark: true,
                });
                i += 1;
                continue;
            }

            let base_advance = Self::character_advance(c, metrics.font_size);
            let is_space = c == ' ' || c == '\t' || c == '\u{00A0}';
            glyphs.push(ShapedGlyph {
                glyph_id: c as u32,
                cluster: byte_idx as u32,
                source_bytes: c_len as u16,
                x_advance: LayoutUnit::from_f32(base_advance),
                y_advance: LayoutUnit::ZERO,
                x_offset: LayoutUnit::ZERO,
                y_offset: LayoutUnit::ZERO,
                is_ligature: false,
                is_space,
                is_mark: false,
            });
            i += 1;
        }

        glyphs
    }
}

/// Returns true if a character belongs to an Indic script block.
pub fn is_indic_char(c: char) -> bool {
    matches!(
        c,
        '\u{0900}'..='\u{097F}' // Devanagari
        | '\u{0980}'..='\u{09FF}' // Bengali
        | '\u{0A00}'..='\u{0A7F}' // Gurmukhi
        | '\u{0A80}'..='\u{0AFF}' // Gujarati
        | '\u{0B00}'..='\u{0B7F}' // Oriya
        | '\u{0B80}'..='\u{0BFF}' // Tamil
        | '\u{0C00}'..='\u{0C7F}' // Telugu
        | '\u{0C80}'..='\u{0CFF}' // Kannada
        | '\u{0D00}'..='\u{0D7F}' // Malayalam
    )
}

/// Returns true if a character is an Indic Virama (Halant) explicit vowel suppressor.
pub fn is_indic_virama(c: char) -> bool {
    matches!(
        c,
        '\u{094D}' // Devanagari Virama
        | '\u{09CD}' // Bengali Virama
        | '\u{0A4D}' // Gurmukhi Virama
        | '\u{0ACD}' // Gujarati Virama
        | '\u{0B4D}' // Oriya Virama
        | '\u{0BCD}' // Tamil Virama
        | '\u{0C4D}' // Telugu Virama
        | '\u{0CCD}' // Kannada Virama
        | '\u{0D4D}' // Malayalam Virama
    )
}

/// Returns true if an Indic vowel sign is pre-base and must reorder before the consonant cluster under USE rules.
pub fn is_indic_pre_base_vowel(c: char) -> bool {
    matches!(
        c,
        '\u{093F}' // Devanagari Vowel Sign I (ि)
        | '\u{09BF}' // Bengali Vowel Sign I (ি)
        | '\u{09C7}' // Bengali Vowel Sign E (ে)
        | '\u{09C8}' // Bengali Vowel Sign AI (ৈ)
        | '\u{0A3F}' // Gurmukhi Vowel Sign I (ਿ)
        | '\u{0ABF}' // Gujarati Vowel Sign I (િ)
        | '\u{0B3F}' // Oriya Vowel Sign I (ି)
        | '\u{0BC6}' // Tamil Vowel Sign E (ெ)
        | '\u{0BC7}' // Tamil Vowel Sign EE (ே)
        | '\u{0BC8}' // Tamil Vowel Sign AI (ை)
        | '\u{0D3F}' // Malayalam Vowel Sign I (ി)
        | '\u{0D46}' // Malayalam Vowel Sign E (െ)
        | '\u{0D47}' // Malayalam Vowel Sign EE (ே)
        | '\u{0D48}' // Malayalam Vowel Sign AI (ൈ)
    )
}

/// Returns true if a character is an Indic base consonant.
pub fn is_indic_consonant(c: char) -> bool {
    matches!(
        c,
        '\u{0915}'..='\u{0939}' | '\u{0958}'..='\u{095F}' // Devanagari
        | '\u{0995}'..='\u{09B9}' | '\u{09DC}'..='\u{09DF}' // Bengali
        | '\u{0A15}'..='\u{0A39}' // Gurmukhi
        | '\u{0A95}'..='\u{0AB9}' // Gujarati
        | '\u{0B15}'..='\u{0B39}' // Oriya
        | '\u{0B95}'..='\u{0BB9}' // Tamil
        | '\u{0C15}'..='\u{0C39}' // Telugu
        | '\u{0C95}'..='\u{0CB9}' // Kannada
        | '\u{0D15}'..='\u{0D39}' // Malayalam
    )
}
