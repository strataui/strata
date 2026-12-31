//! OpenType text shaper: GSUB ligatures, GPOS pair kerning, and glyph placement.
//!
//! Evaluates code ligatures (e.g., `===`, `!=`, `=>`), typographic ligatures (`fi`, `fl`),
//! optical pair kerning adjustments, and subpixel glyph advance positioning.


mod arabic;
mod indic;
mod tables;

pub use arabic::{ArabicForm, ArabicJoiningType};
pub use indic::{is_indic_char, is_indic_consonant, is_indic_pre_base_vowel, is_indic_virama};

use super::font_metrics::FontMetrics;
use strata_primitives::geom::LayoutUnit;
use tables::{KNOWN_KERNING_PAIRS, KNOWN_LIGATURES};

/// Single positioned glyph resulting from text shaping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapedGlyph {
    /// Glyph identifier (index in font face or unicode scalar).
    pub glyph_id: u32,
    /// UTF-8 byte offset in original text corresponding to this glyph cluster.
    pub cluster: u32,
    /// Number of UTF-8 bytes consumed in original source text by this cluster.
    pub source_bytes: u16,
    /// Horizontal advance width to the next glyph origin.
    pub x_advance: LayoutUnit,
    /// Vertical advance (0 in horizontal writing mode).
    pub y_advance: LayoutUnit,
    /// Horizontal subpixel offset relative to glyph origin.
    pub x_offset: LayoutUnit,
    /// Vertical subpixel offset relative to baseline.
    pub y_offset: LayoutUnit,
    /// Whether this glyph was produced by a multi-character ligature substitution.
    pub is_ligature: bool,
    /// Whether this glyph represents a space or non-breaking whitespace.
    pub is_space: bool,
    /// Whether this glyph represents a nonspacing combining mark (zero advance, anchors to base).
    pub is_mark: bool,
}

/// Classification of OpenType ligature rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LigatureKind {
    /// Standard typographic ligatures (`liga`).
    Standard,
    /// Contextual programming ligatures (`calt`).
    Contextual,
    /// Discretionary ligatures (`dlig`).
    Discretionary,
    /// Complex Indic script conjuncts.
    Indic,
}

/// OpenType GSUB/GPOS feature tags configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenTypeFeatures {
    /// Standard ligatures (`liga`, `clig`).
    pub ligatures: bool,
    /// Contextual alternates and programming code ligatures (`calt`).
    pub contextual: bool,
    /// Discretionary typographic ligatures (`dlig`, e.g. `st`, `ct`).
    pub discretionary: bool,
    /// Small capitals (`smcp`).
    pub small_caps: bool,
}

impl Default for OpenTypeFeatures {
    fn default() -> Self {
        Self {
            ligatures: true,
            contextual: true,
            discretionary: false,
            small_caps: false,
        }
    }
}

/// Maps ASCII lowercase characters to Unicode small-cap equivalents for `smcp` OpenType feature.
pub fn apply_small_caps(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'a' => '\u{1D00}',
            'b' => '\u{1D04}',
            'c' => '\u{1D05}',
            'd' => '\u{1D07}',
            'e' => '\u{1D08}',
            'f' => '\u{A730}',
            'g' => '\u{0262}',
            'h' => '\u{029C}',
            'i' => '\u{026A}',
            'j' => '\u{1D0A}',
            'k' => '\u{1D0B}',
            'l' => '\u{029F}',
            'm' => '\u{1D0D}',
            'n' => '\u{0274}',
            'o' => '\u{1D0F}',
            'p' => '\u{1D18}',
            'q' => '\u{01EB}',
            'r' => '\u{0280}',
            's' => '\u{A731}',
            't' => '\u{1D1B}',
            'u' => '\u{1D1C}',
            'v' => '\u{1D20}',
            'w' => '\u{1D21}',
            'x' => 'x',
            'y' => '\u{028F}',
            'z' => '\u{1D22}',
            _ => c,
        })
        .collect()
}

/// Pure-Rust OpenType text shaping engine.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextShaper;

impl TextShaper {
    pub fn new() -> Self {
        Self
    }

    /// Shapes text using authentic OpenType glyph advances, kerning, and configured feature tags from an OpenTypeFont.
    pub fn shape_with_font_and_features(
        &self,
        text: &str,
        font: &super::opentype::OpenTypeFont,
        font_size: f32,
        features: OpenTypeFeatures,
    ) -> Vec<ShapedGlyph> {
        if text.is_empty() {
            return Vec::new();
        }

        let metrics = font.font_metrics(font_size);

        // Complex script pass: Contextual Arabic cursive joining & multi-glyph ligatures
        if text.chars().any(|c| {
            ('\u{0600}'..='\u{06FF}').contains(&c) || ('\u{0750}'..='\u{077F}').contains(&c)
        }) {
            let mut arabic_glyphs = self.shape_arabic_run(text, &metrics);
            for g in &mut arabic_glyphs {
                if let Some(ch) = char::from_u32(g.glyph_id) {
                    let gid = font.glyph_id(ch);
                    if gid > 0 {
                        g.glyph_id = gid as u32;
                        let adv = font.glyph_advance(gid, font_size);
                        if adv > 0.0 && !g.is_mark {
                            g.x_advance = LayoutUnit::from_f32(adv);
                        }
                    }
                }
            }
            return arabic_glyphs;
        }

        // Complex script pass: Indic Universal Shaping Engine (USE) conjuncts & pre-base vowel reordering
        if text.chars().any(is_indic_char) {
            let mut indic_glyphs = self.shape_indic_run(text, &metrics);
            for g in &mut indic_glyphs {
                if let Some(ch) = char::from_u32(g.glyph_id) {
                    let gid = font.glyph_id(ch);
                    if gid > 0 {
                        g.glyph_id = gid as u32;
                        let adv = font.glyph_advance(gid, font_size);
                        if adv > 0.0 && !g.is_mark {
                            g.x_advance = LayoutUnit::from_f32(adv);
                        }
                    }
                }
            }
            return indic_glyphs;
        }

        let transformed_text: std::borrow::Cow<'_, str> = if features.small_caps {
            std::borrow::Cow::Owned(apply_small_caps(text))
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        let input_text = transformed_text.as_ref();

        let bytes = input_text.as_bytes();
        let mut glyphs = Vec::with_capacity(input_text.len());
        let mut byte_idx = 0;

        while byte_idx < bytes.len() {
            let slice = &input_text[byte_idx..];

            // 1. Check for multi-character ligatures based on active OpenType features
            let mut matched_ligature = None;
            for lig in KNOWN_LIGATURES {
                let is_active = match lig.kind {
                    LigatureKind::Standard => features.ligatures,
                    LigatureKind::Contextual => features.contextual,
                    LigatureKind::Discretionary => features.discretionary,
                    LigatureKind::Indic => true,
                };
                if is_active && slice.starts_with(lig.pattern) {
                    matched_ligature = Some(lig);
                    break;
                }
            }

            if let Some(lig) = matched_ligature {
                let advance = if let Some(first_ch) = char::from_u32(lig.glyph_id) {
                    let gid = font.glyph_id(first_ch);
                    if gid > 0 {
                        font.glyph_advance(gid, font_size)
                    } else {
                        font_size * lig.advance_factor
                    }
                } else {
                    font_size * lig.advance_factor
                };

                glyphs.push(ShapedGlyph {
                    glyph_id: lig.glyph_id,
                    cluster: byte_idx as u32,
                    source_bytes: lig.pattern.len() as u16,
                    x_advance: LayoutUnit::from_f32(advance),
                    y_advance: LayoutUnit::ZERO,
                    x_offset: LayoutUnit::ZERO,
                    y_offset: LayoutUnit::ZERO,
                    is_ligature: true,
                    is_space: false,
                    is_mark: false,
                });
                byte_idx += lig.pattern.len();
                continue;
            }

            let ch = match slice.chars().next() {
                Some(c) => c,
                None => break,
            };
            let char_len = ch.len_utf8();

            if is_combining_mark(ch) {
                let y_offset = compute_mark_offset(ch, font_size);
                glyphs.push(ShapedGlyph {
                    glyph_id: ch as u32,
                    cluster: byte_idx as u32,
                    source_bytes: char_len as u16,
                    x_advance: LayoutUnit::ZERO,
                    y_advance: LayoutUnit::ZERO,
                    x_offset: LayoutUnit::ZERO,
                    y_offset,
                    is_ligature: false,
                    is_space: false,
                    is_mark: true,
                });
                byte_idx += char_len;
                continue;
            }

            let gid = font.glyph_id(ch);
            let advance = font.glyph_advance(gid, font_size);
            let is_space = ch == ' ' || ch == '\t' || ch == '\u{00A0}';

            glyphs.push(ShapedGlyph {
                glyph_id: gid as u32,
                cluster: byte_idx as u32,
                source_bytes: char_len as u16,
                x_advance: LayoutUnit::from_f32(advance),
                y_advance: LayoutUnit::ZERO,
                x_offset: LayoutUnit::ZERO,
                y_offset: LayoutUnit::ZERO,
                is_ligature: false,
                is_space,
                is_mark: false,
            });

            byte_idx += char_len;
        }

        if glyphs.len() > 1 {
            for i in 0..glyphs.len() - 1 {
                let g1 = glyphs[i].glyph_id as u16;
                let g2 = glyphs[i + 1].glyph_id as u16;
                let kern_delta = font.pair_kerning(g1, g2, font_size);
                if kern_delta != 0.0 {
                    glyphs[i].x_advance = glyphs[i].x_advance + LayoutUnit::from_f32(kern_delta);
                }
            }
        }

        glyphs
    }

    /// Shapes text using authentic OpenType glyph advances and kerning from an OpenTypeFont using default features.
    #[inline]
    pub fn shape_with_font(
        &self,
        text: &str,
        font: &super::opentype::OpenTypeFont,
        font_size: f32,
    ) -> Vec<ShapedGlyph> {
        self.shape_with_font_and_features(text, font, font_size, OpenTypeFeatures::default())
    }

    /// Shapes a text run into positioned glyphs, applying ligatures and pair kerning.
    pub fn shape(&self, text: &str, metrics: &FontMetrics, is_monospace: bool) -> Vec<ShapedGlyph> {
        if text.is_empty() {
            return Vec::new();
        }

        // Complex script pass: Contextual Arabic cursive shaping & multi-glyph ligatures
        if !is_monospace
            && text.chars().any(|c| {
                ('\u{0600}'..='\u{06FF}').contains(&c) || ('\u{0750}'..='\u{077F}').contains(&c)
            })
        {
            return self.shape_arabic_run(text, metrics);
        }

        // Complex script pass: Indic Universal Shaping Engine (USE) conjuncts & pre-base vowel reordering
        if !is_monospace && text.chars().any(is_indic_char) {
            return self.shape_indic_run(text, metrics);
        }

        let mut glyphs = Vec::with_capacity(text.len());
        let bytes = text.as_bytes();
        let mut byte_idx = 0;

        while byte_idx < bytes.len() {
            let slice = &text[byte_idx..];

            // 1. Check for multi-character ligatures if not monospace
            let mut matched_ligature = None;
            if !is_monospace {
                for lig in KNOWN_LIGATURES {
                    if slice.starts_with(lig.pattern) {
                        matched_ligature = Some(lig);
                        break;
                    }
                }
            }

            if let Some(lig) = matched_ligature {
                let x_advance = LayoutUnit::from_f32(metrics.font_size * lig.advance_factor);
                glyphs.push(ShapedGlyph {
                    glyph_id: lig.glyph_id,
                    cluster: byte_idx as u32,
                    source_bytes: lig.pattern.len() as u16,
                    x_advance,
                    y_advance: LayoutUnit::ZERO,
                    x_offset: LayoutUnit::ZERO,
                    y_offset: LayoutUnit::ZERO,
                    is_ligature: true,
                    is_space: false,
                    is_mark: false,
                });
                byte_idx += lig.pattern.len();
                continue;
            }

            // 2. Extract next Unicode character
            let ch = match slice.chars().next() {
                Some(c) => c,
                None => break,
            };
            let char_len = ch.len_utf8();

            // 3. Handle nonspacing combining marks (diacritics, vowels, tone marks)
            if is_combining_mark(ch) {
                let y_offset = compute_mark_offset(ch, metrics.font_size);
                glyphs.push(ShapedGlyph {
                    glyph_id: ch as u32,
                    cluster: byte_idx as u32,
                    source_bytes: char_len as u16,
                    x_advance: LayoutUnit::ZERO,
                    y_advance: LayoutUnit::ZERO,
                    x_offset: LayoutUnit::ZERO,
                    y_offset,
                    is_ligature: false,
                    is_space: false,
                    is_mark: true,
                });
                byte_idx += char_len;
                continue;
            }

            // 4. Determine base glyph advance
            let base_advance = if is_monospace {
                metrics.font_size * 0.60
            } else {
                Self::character_advance(ch, metrics.font_size)
            };

            let is_space = ch == ' ' || ch == '\t' || ch == '\u{00A0}';
            let glyph_id = ch as u32;

            glyphs.push(ShapedGlyph {
                glyph_id,
                cluster: byte_idx as u32,
                source_bytes: char_len as u16,
                x_advance: LayoutUnit::from_f32(base_advance),
                y_advance: LayoutUnit::ZERO,
                x_offset: LayoutUnit::ZERO,
                y_offset: LayoutUnit::ZERO,
                is_ligature: false,
                is_space,
                is_mark: false,
            });

            byte_idx += char_len;
        }

        // 5. Apply GPOS optical pair kerning if proportional
        if !is_monospace && glyphs.len() > 1 {
            for i in 0..glyphs.len() - 1 {
                let id1 = glyphs[i].glyph_id;
                let id2 = glyphs[i + 1].glyph_id;

                if let (Some(c1), Some(c2)) = (char::from_u32(id1), char::from_u32(id2)) {
                    if let Some(delta) = Self::lookup_kerning(c1, c2) {
                        let adjustment = LayoutUnit::from_f32(metrics.font_size * delta);
                        glyphs[i].x_advance = glyphs[i].x_advance + adjustment;
                    }
                }
            }
        }

        glyphs
    }

    /// Looks up optical kerning adjustment between two characters in fraction of em.
    fn lookup_kerning(c1: char, c2: char) -> Option<f32> {
        for kp in KNOWN_KERNING_PAIRS {
            if kp.first == c1 && kp.second == c2 {
                return Some(kp.delta_em);
            }
        }
        None
    }

    /// Proportional character advance width for typical modern sans-serif typography.
    pub(super) fn character_advance(ch: char, font_size: f32) -> f32 {
        let em = font_size;

        // CJK Unified Ideographs, Hiragana, Katakana, Hangul: full-width em
        if ('\u{4E00}'..='\u{9FFF}').contains(&ch)
            || ('\u{3040}'..='\u{30FF}').contains(&ch)
            || ('\u{AC00}'..='\u{D7AF}').contains(&ch)
        {
            return em * 1.0;
        }

        // Arabic characters (~0.45 - 0.70 em)
        if ('\u{0600}'..='\u{06FF}').contains(&ch) || ('\u{0750}'..='\u{077F}').contains(&ch) {
            return em * 0.52;
        }

        // Hebrew characters (~0.50 - 0.65 em)
        if ('\u{0590}'..='\u{05FF}').contains(&ch) {
            return em * 0.54;
        }

        match ch {
            // Very narrow characters
            'i' | 'l' | 'j' => em * 0.25,
            '\'' | '`' | '\u{200B}' => em * 0.22,
            '.' | ',' | ';' | ':' | '!' | '|' => em * 0.26,
            ' ' | '\u{00A0}' => em * 0.26,

            // Moderately narrow characters
            'f' | 't' => em * 0.35,
            'r' => em * 0.41,
            'c' | 's' | 'z' => em * 0.48,
            'v' | 'y' => em * 0.50,
            'k' | 'x' => em * 0.52,

            // Average proportional lowercase
            'a' | 'e' => em * 0.56,
            'g' => em * 0.55,
            'o' => em * 0.60,
            'b' | 'd' | 'h' | 'n' | 'p' | 'q' | 'u' => em * 0.61,

            // Wide lowercase
            'w' => em * 0.78,
            'm' => em * 0.93,

            // Uppercase characters
            'I' | 'J' => em * 0.28,
            'E' | 'F' | 'K' | 'L' | 'Y' | 'Z' => em * 0.54,
            'S' | 'T' | 'X' => em * 0.56,
            'P' | 'V' => em * 0.60,
            'R' => em * 0.62,
            'A' | 'B' | 'C' => em * 0.64,
            'D' | 'G' | 'U' => em * 0.73,
            'H' | 'N' => em * 0.75,
            'O' | 'Q' => em * 0.78,
            'M' | 'W' => em * 0.92,

            // Digits (tabular modern font metrics)
            '0'..='9' => em * 0.57,

            // Punctuation and symbols
            '(' | ')' | '[' | ']' => em * 0.30,
            '{' | '}' => em * 0.35,
            '-' | '*' | '?' => em * 0.33,
            '"' => em * 0.40,
            '@' | '%' => em * 0.85,
            '—' | '–' => em * 0.70,

            // Default fallback proportional advance
            _ => em * 0.55,
        }
    }
}

/// Identifies nonspacing combining marks (diacritics, vowels, tone marks) that stack vertically.
pub fn is_combining_mark(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036F}'
            | '\u{0483}'..='\u{0489}'
            | '\u{0591}'..='\u{05BD}'
            | '\u{05BF}'
            | '\u{05C1}'..='\u{05C2}'
            | '\u{05C4}'..='\u{05C5}'
            | '\u{05C7}'
            | '\u{0610}'..='\u{061A}'
            | '\u{064B}'..='\u{065F}'
            | '\u{0670}'
            | '\u{06D6}'..='\u{06DC}'
            | '\u{06DF}'..='\u{06E4}'
            | '\u{06E7}'..='\u{06E8}'
            | '\u{06EA}'..='\u{06ED}'
            | '\u{0901}'..='\u{0903}'
            | '\u{093A}'
            | '\u{093C}'
            | '\u{0941}'..='\u{0948}'
            | '\u{094D}'
            | '\u{0951}'..='\u{0954}'
            | '\u{0962}'..='\u{0963}'
            | '\u{0E31}'
            | '\u{0E34}'..='\u{0E3A}'
            | '\u{0E47}'..='\u{0E4E}'
    )
}

/// Computes the vertical subpixel offset for combining marks relative to the baseline.
pub fn compute_mark_offset(c: char, font_size: f32) -> LayoutUnit {
    let is_above = matches!(
        c,
        '\u{0300}'..='\u{0314}'
            | '\u{0340}'..='\u{0344}'
            | '\u{064E}'
            | '\u{064F}'
            | '\u{0651}'
            | '\u{0652}'
            | '\u{0653}'..='\u{0658}'
            | '\u{0670}'
            | '\u{0E48}'..='\u{0E4B}'
            | '\u{0E31}'
            | '\u{0E34}'..='\u{0E37}'
            | '\u{0E47}'
            | '\u{0E4C}'..='\u{0E4E}'
            | '\u{0901}'..='\u{0902}'
    );

    let is_below = matches!(
        c,
        '\u{0315}'..='\u{0333}'
            | '\u{05B0}'..='\u{05BC}'
            | '\u{0650}'
            | '\u{064D}'
            | '\u{0E38}'..='\u{0E39}'
            | '\u{0941}'..='\u{0944}'
    );

    if is_above {
        LayoutUnit::from_f32(font_size * 0.35)
    } else if is_below {
        LayoutUnit::from_f32(-font_size * 0.25)
    } else {
        LayoutUnit::ZERO
    }
}
