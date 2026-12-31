//! Contextual Arabic cursive joining, presentation forms, and Lam-Alef ligature shaping.

use super::super::font_metrics::FontMetrics;
use super::tables::ARABIC_MULTI_LIGATURES;
use super::{compute_mark_offset, is_combining_mark, ShapedGlyph, TextShaper};
use strata_primitives::geom::LayoutUnit;

impl TextShaper {
    /// Shapes an Arabic script text run with contextual cursive joining and Lam-Alef ligatures.
    pub(super) fn shape_arabic_run(&self, text: &str, metrics: &FontMetrics) -> Vec<ShapedGlyph> {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let n = chars.len();
        let mut glyphs = Vec::with_capacity(n);
        let mut i = 0;

        while i < n {
            let (byte_idx, c) = chars[i];
            let c_len = c.len_utf8();

            // Multi-glyph Arabic ligatures (e.g. Allah, Akbar, Bismillah, Muhammad)
            let slice = &text[byte_idx..];
            let mut matched_multi_lig = None;
            for lig in ARABIC_MULTI_LIGATURES {
                if slice.starts_with(lig.pattern) {
                    matched_multi_lig = Some(lig);
                    break;
                }
            }
            if let Some(lig) = matched_multi_lig {
                let advance = LayoutUnit::from_f32(metrics.font_size * lig.advance_factor);
                glyphs.push(ShapedGlyph {
                    glyph_id: lig.glyph_id,
                    cluster: byte_idx as u32,
                    source_bytes: lig.pattern.len() as u16,
                    x_advance: advance,
                    y_advance: LayoutUnit::ZERO,
                    x_offset: LayoutUnit::ZERO,
                    y_offset: LayoutUnit::ZERO,
                    is_ligature: true,
                    is_space: false,
                    is_mark: false,
                });
                let pat_chars = lig.pattern.chars().count();
                i += pat_chars;
                continue;
            }

            // Nonspacing combining vowels (Harakat/Tashkeel) stack with zero advance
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

            let join_type = arabic_joining_type(c);
            if join_type == ArabicJoiningType::NonJoining {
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
                continue;
            }

            // Inspect preceding non-transparent character
            let mut prev_joins = false;
            let mut p = i;
            while p > 0 {
                p -= 1;
                let prev_c = chars[p].1;
                let prev_jt = arabic_joining_type(prev_c);
                if prev_jt != ArabicJoiningType::Transparent {
                    if prev_jt == ArabicJoiningType::Dual || prev_jt == ArabicJoiningType::Left {
                        prev_joins = true;
                    }
                    break;
                }
            }

            // Check for Lam-Alef mandatory ligature
            if c == '\u{0644}' {
                let mut next_idx = None;
                let mut k = i + 1;
                while k < n {
                    let next_c = chars[k].1;
                    let next_jt = arabic_joining_type(next_c);
                    if next_jt != ArabicJoiningType::Transparent {
                        next_idx = Some((k, next_c));
                        break;
                    }
                    k += 1;
                }

                if let Some((k, next_c)) = next_idx {
                    if let Some(lig_glyph) = check_lam_alef_ligature(c, next_c, prev_joins) {
                        let total_bytes = (chars[k].0 + next_c.len_utf8()) - byte_idx;
                        let advance = LayoutUnit::from_f32(metrics.font_size * 0.75);
                        glyphs.push(ShapedGlyph {
                            glyph_id: lig_glyph,
                            cluster: byte_idx as u32,
                            source_bytes: total_bytes as u16,
                            x_advance: advance,
                            y_advance: LayoutUnit::ZERO,
                            x_offset: LayoutUnit::ZERO,
                            y_offset: LayoutUnit::ZERO,
                            is_ligature: true,
                            is_space: false,
                            is_mark: false,
                        });
                        i = k + 1;
                        continue;
                    }
                }
            }

            // Inspect succeeding non-transparent character
            let mut next_joins = false;
            let mut k = i + 1;
            while k < n {
                let next_c = chars[k].1;
                let next_jt = arabic_joining_type(next_c);
                if next_jt != ArabicJoiningType::Transparent {
                    if next_jt == ArabicJoiningType::Dual || next_jt == ArabicJoiningType::Right {
                        next_joins = true;
                    }
                    break;
                }
                k += 1;
            }

            let form = match (prev_joins, next_joins) {
                (true, true) if join_type == ArabicJoiningType::Dual => ArabicForm::Medial,
                (true, _) => ArabicForm::Final,
                (_, true) if join_type == ArabicJoiningType::Dual => ArabicForm::Initial,
                _ => ArabicForm::Isolated,
            };

            let glyph_id = map_arabic_form(c, form);
            let advance = LayoutUnit::from_f32(Self::character_advance(c, metrics.font_size));

            glyphs.push(ShapedGlyph {
                glyph_id,
                cluster: byte_idx as u32,
                source_bytes: c_len as u16,
                x_advance: advance,
                y_advance: LayoutUnit::ZERO,
                x_offset: LayoutUnit::ZERO,
                y_offset: LayoutUnit::ZERO,
                is_ligature: false,
                is_space: false,
                is_mark: false,
            });

            i += 1;
        }

        glyphs
    }
}

/// Unicode Arabic joining types according to Unicode Standard Section 9.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArabicJoiningType {
    Dual,
    Right,
    Left,
    NonJoining,
    Transparent,
}

/// Contextual glyph form variants for Arabic script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArabicForm {
    Isolated,
    Initial,
    Medial,
    Final,
}

fn arabic_joining_type(c: char) -> ArabicJoiningType {
    if is_combining_mark(c) {
        return ArabicJoiningType::Transparent;
    }
    match c {
        '\u{0621}' => ArabicJoiningType::NonJoining,
        '\u{0622}'
        | '\u{0623}'
        | '\u{0624}'
        | '\u{0625}'
        | '\u{0627}'
        | '\u{0629}'
        | '\u{062F}'
        | '\u{0630}'
        | '\u{0631}'
        | '\u{0632}'
        | '\u{0648}'
        | '\u{0649}'
        | '\u{0671}'..='\u{0673}'
        | '\u{0675}'..='\u{0677}'
        | '\u{0688}'..='\u{0699}'
        | '\u{06C0}'..='\u{06CB}'
        | '\u{06CD}'..='\u{06CF}' => ArabicJoiningType::Right,
        '\u{0640}' => ArabicJoiningType::Dual,
        '\u{0626}'
        | '\u{0628}'
        | '\u{062A}'
        | '\u{062B}'
        | '\u{062C}'
        | '\u{062D}'
        | '\u{062E}'
        | '\u{0633}'
        | '\u{0634}'
        | '\u{0635}'
        | '\u{0636}'
        | '\u{0637}'
        | '\u{0638}'
        | '\u{0639}'
        | '\u{063A}'
        | '\u{0641}'
        | '\u{0642}'
        | '\u{0643}'
        | '\u{0644}'
        | '\u{0645}'
        | '\u{0646}'
        | '\u{0647}'
        | '\u{064A}'
        | '\u{0678}'..='\u{0687}'
        | '\u{069A}'..='\u{06BF}'
        | '\u{06CC}'
        | '\u{06D0}'..='\u{06D3}' => ArabicJoiningType::Dual,
        _ => ArabicJoiningType::NonJoining,
    }
}

fn map_arabic_form(c: char, form: ArabicForm) -> u32 {
    match c {
        '\u{0627}' => match form {
            ArabicForm::Final => 0xFE8E,
            _ => 0xFE8D,
        },
        '\u{0622}' => match form {
            ArabicForm::Final => 0xFE82,
            _ => 0xFE81,
        },
        '\u{0623}' => match form {
            ArabicForm::Final => 0xFE84,
            _ => 0xFE83,
        },
        '\u{0624}' => match form {
            ArabicForm::Final => 0xFE86,
            _ => 0xFE85,
        },
        '\u{0625}' => match form {
            ArabicForm::Final => 0xFE88,
            _ => 0xFE87,
        },
        '\u{0626}' => match form {
            ArabicForm::Isolated => 0xFE89,
            ArabicForm::Final => 0xFE8A,
            ArabicForm::Initial => 0xFE8B,
            ArabicForm::Medial => 0xFE8C,
        },
        '\u{0628}' => match form {
            ArabicForm::Isolated => 0xFE8F,
            ArabicForm::Final => 0xFE90,
            ArabicForm::Initial => 0xFE91,
            ArabicForm::Medial => 0xFE92,
        },
        '\u{0629}' => match form {
            ArabicForm::Final => 0xFE94,
            _ => 0xFE93,
        },
        '\u{062A}' => match form {
            ArabicForm::Isolated => 0xFE95,
            ArabicForm::Final => 0xFE96,
            ArabicForm::Initial => 0xFE97,
            ArabicForm::Medial => 0xFE98,
        },
        '\u{062B}' => match form {
            ArabicForm::Isolated => 0xFE99,
            ArabicForm::Final => 0xFE9A,
            ArabicForm::Initial => 0xFE9B,
            ArabicForm::Medial => 0xFE9C,
        },
        '\u{062C}' => match form {
            ArabicForm::Isolated => 0xFE9D,
            ArabicForm::Final => 0xFE9E,
            ArabicForm::Initial => 0xFE9F,
            ArabicForm::Medial => 0xFEA0,
        },
        '\u{062D}' => match form {
            ArabicForm::Isolated => 0xFEA1,
            ArabicForm::Final => 0xFEA2,
            ArabicForm::Initial => 0xFEA3,
            ArabicForm::Medial => 0xFEA4,
        },
        '\u{062E}' => match form {
            ArabicForm::Isolated => 0xFEA5,
            ArabicForm::Final => 0xFEA6,
            ArabicForm::Initial => 0xFEA7,
            ArabicForm::Medial => 0xFEA8,
        },
        '\u{062F}' => match form {
            ArabicForm::Final => 0xFEAA,
            _ => 0xFEA9,
        },
        '\u{0630}' => match form {
            ArabicForm::Final => 0xFEAC,
            _ => 0xFEAB,
        },
        '\u{0631}' => match form {
            ArabicForm::Final => 0xFEAE,
            _ => 0xFEAD,
        },
        '\u{0632}' => match form {
            ArabicForm::Final => 0xFEB0,
            _ => 0xFEAF,
        },
        '\u{0633}' => match form {
            ArabicForm::Isolated => 0xFEB1,
            ArabicForm::Final => 0xFEB2,
            ArabicForm::Initial => 0xFEB3,
            ArabicForm::Medial => 0xFEB4,
        },
        '\u{0634}' => match form {
            ArabicForm::Isolated => 0xFEB5,
            ArabicForm::Final => 0xFEB6,
            ArabicForm::Initial => 0xFEB7,
            ArabicForm::Medial => 0xFEB8,
        },
        '\u{0635}' => match form {
            ArabicForm::Isolated => 0xFEB9,
            ArabicForm::Final => 0xFEBA,
            ArabicForm::Initial => 0xFEBB,
            ArabicForm::Medial => 0xFEBC,
        },
        '\u{0636}' => match form {
            ArabicForm::Isolated => 0xFEBD,
            ArabicForm::Final => 0xFEBE,
            ArabicForm::Initial => 0xFEBF,
            ArabicForm::Medial => 0xFEC0,
        },
        '\u{0637}' => match form {
            ArabicForm::Isolated => 0xFEC1,
            ArabicForm::Final => 0xFEC2,
            ArabicForm::Initial => 0xFEC3,
            ArabicForm::Medial => 0xFEC4,
        },
        '\u{0638}' => match form {
            ArabicForm::Isolated => 0xFEC5,
            ArabicForm::Final => 0xFEC6,
            ArabicForm::Initial => 0xFEC7,
            ArabicForm::Medial => 0xFEC8,
        },
        '\u{0639}' => match form {
            ArabicForm::Isolated => 0xFEC9,
            ArabicForm::Final => 0xFECA,
            ArabicForm::Initial => 0xFECB,
            ArabicForm::Medial => 0xFECC,
        },
        '\u{063A}' => match form {
            ArabicForm::Isolated => 0xFECD,
            ArabicForm::Final => 0xFECE,
            ArabicForm::Initial => 0xFECF,
            ArabicForm::Medial => 0xFED0,
        },
        '\u{0641}' => match form {
            ArabicForm::Isolated => 0xFED1,
            ArabicForm::Final => 0xFED2,
            ArabicForm::Initial => 0xFED3,
            ArabicForm::Medial => 0xFED4,
        },
        '\u{0642}' => match form {
            ArabicForm::Isolated => 0xFED5,
            ArabicForm::Final => 0xFED6,
            ArabicForm::Initial => 0xFED7,
            ArabicForm::Medial => 0xFED8,
        },
        '\u{0643}' => match form {
            ArabicForm::Isolated => 0xFED9,
            ArabicForm::Final => 0xFEDA,
            ArabicForm::Initial => 0xFEDB,
            ArabicForm::Medial => 0xFEDC,
        },
        '\u{0644}' => match form {
            ArabicForm::Isolated => 0xFEDD,
            ArabicForm::Final => 0xFEDE,
            ArabicForm::Initial => 0xFEDF,
            ArabicForm::Medial => 0xFEE0,
        },
        '\u{0645}' => match form {
            ArabicForm::Isolated => 0xFEE1,
            ArabicForm::Final => 0xFEE2,
            ArabicForm::Initial => 0xFEE3,
            ArabicForm::Medial => 0xFEE4,
        },
        '\u{0646}' => match form {
            ArabicForm::Isolated => 0xFEE5,
            ArabicForm::Final => 0xFEE6,
            ArabicForm::Initial => 0xFEE7,
            ArabicForm::Medial => 0xFEE8,
        },
        '\u{0647}' => match form {
            ArabicForm::Isolated => 0xFEE9,
            ArabicForm::Final => 0xFEEA,
            ArabicForm::Initial => 0xFEEB,
            ArabicForm::Medial => 0xFEEC,
        },
        '\u{0648}' => match form {
            ArabicForm::Final => 0xFEEE,
            _ => 0xFEED,
        },
        '\u{0649}' => match form {
            ArabicForm::Final => 0xFEF0,
            _ => 0xFEEF,
        },
        '\u{064A}' => match form {
            ArabicForm::Isolated => 0xFEF1,
            ArabicForm::Final => 0xFEF2,
            ArabicForm::Initial => 0xFEF3,
            ArabicForm::Medial => 0xFEF4,
        },
        _ => c as u32,
    }
}

fn check_lam_alef_ligature(c_lam: char, c_alef: char, joins_before: bool) -> Option<u32> {
    if c_lam != '\u{0644}' {
        return None;
    }
    match c_alef {
        '\u{0622}' => Some(if joins_before { 0xFEF6 } else { 0xFEF5 }),
        '\u{0623}' => Some(if joins_before { 0xFEF8 } else { 0xFEF7 }),
        '\u{0625}' => Some(if joins_before { 0xFEFA } else { 0xFEF9 }),
        '\u{0627}' => Some(if joins_before { 0xFEFC } else { 0xFEFB }),
        _ => None,
    }
}
