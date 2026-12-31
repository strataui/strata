//! Static ligature, optical kerning, and Arabic multi-glyph ligature lookup tables.

use super::LigatureKind;

/// Known ligature definition with replacement glyph token.
pub(super) struct LigatureRule {
    pub(super) pattern: &'static str,
    pub(super) glyph_id: u32,
    pub(super) advance_factor: f32,
    pub(super) kind: LigatureKind,
}

pub(super) static KNOWN_LIGATURES: &[LigatureRule] = &[
    // 4-character ligatures
    LigatureRule {
        pattern: "<!--",
        glyph_id: 0xF001,
        advance_factor: 2.4,
        kind: LigatureKind::Contextual,
    },
    // 3-character code ligatures
    LigatureRule {
        pattern: "===",
        glyph_id: 0xF002,
        advance_factor: 1.8,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "!==",
        glyph_id: 0xF003,
        advance_factor: 1.8,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "-->",
        glyph_id: 0xF004,
        advance_factor: 1.8,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "...",
        glyph_id: 0xF005,
        advance_factor: 1.2,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "ffi",
        glyph_id: 0xFB03,
        advance_factor: 1.4,
        kind: LigatureKind::Standard,
    },
    LigatureRule {
        pattern: "ffl",
        glyph_id: 0xFB04,
        advance_factor: 1.4,
        kind: LigatureKind::Standard,
    },
    // 2-character code & typographic ligatures
    LigatureRule {
        pattern: "==",
        glyph_id: 0xF006,
        advance_factor: 1.3,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "!=",
        glyph_id: 0xF007,
        advance_factor: 1.3,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "<=",
        glyph_id: 0xF008,
        advance_factor: 1.3,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: ">=",
        glyph_id: 0xF009,
        advance_factor: 1.3,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "=>",
        glyph_id: 0xF00A,
        advance_factor: 1.3,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "->",
        glyph_id: 0xF00B,
        advance_factor: 1.3,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "<-",
        glyph_id: 0xF00C,
        advance_factor: 1.3,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "::",
        glyph_id: 0xF00D,
        advance_factor: 1.0,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "fi",
        glyph_id: 0xFB01,
        advance_factor: 0.95,
        kind: LigatureKind::Standard,
    },
    LigatureRule {
        pattern: "fl",
        glyph_id: 0xFB02,
        advance_factor: 0.95,
        kind: LigatureKind::Standard,
    },
    LigatureRule {
        pattern: "ff",
        glyph_id: 0xFB00,
        advance_factor: 0.95,
        kind: LigatureKind::Standard,
    },
    // Discretionary ligatures (dlig)
    LigatureRule {
        pattern: "st",
        glyph_id: 0xFB06,
        advance_factor: 1.0,
        kind: LigatureKind::Discretionary,
    },
    LigatureRule {
        pattern: "ct",
        glyph_id: 0xF020,
        advance_factor: 1.0,
        kind: LigatureKind::Discretionary,
    },
    LigatureRule {
        pattern: "sp",
        glyph_id: 0xF021,
        advance_factor: 1.0,
        kind: LigatureKind::Discretionary,
    },
    LigatureRule {
        pattern: "th",
        glyph_id: 0xF022,
        advance_factor: 1.0,
        kind: LigatureKind::Discretionary,
    },
    // Extended code operator ligatures
    LigatureRule {
        pattern: "||=",
        glyph_id: 0xF010,
        advance_factor: 1.8,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "&&=",
        glyph_id: 0xF011,
        advance_factor: 1.8,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "??=",
        glyph_id: 0xF012,
        advance_factor: 1.8,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: ":=",
        glyph_id: 0xF013,
        advance_factor: 1.2,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "+=",
        glyph_id: 0xF014,
        advance_factor: 1.2,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "-=",
        glyph_id: 0xF015,
        advance_factor: 1.2,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "*=",
        glyph_id: 0xF016,
        advance_factor: 1.2,
        kind: LigatureKind::Contextual,
    },
    LigatureRule {
        pattern: "/=",
        glyph_id: 0xF017,
        advance_factor: 1.2,
        kind: LigatureKind::Contextual,
    },
    // Indic complex script conjuncts (consonant + virama + consonant)
    LigatureRule {
        pattern: "\u{0915}\u{094D}\u{0937}", // ksha (क्ष)
        glyph_id: 0xF050,
        advance_factor: 1.1,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{0924}\u{094D}\u{0930}", // tra (त्र)
        glyph_id: 0xF051,
        advance_factor: 1.0,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{091C}\u{094D}\u{091E}", // gya (ज्ञ)
        glyph_id: 0xF052,
        advance_factor: 1.1,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{0936}\u{094D}\u{0930}", // shra (श्र)
        glyph_id: 0xF053,
        advance_factor: 1.1,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{0924}\u{094D}\u{0924}", // tta (त्त)
        glyph_id: 0xF054,
        advance_factor: 1.0,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{0926}\u{094D}\u{0935}", // dva (द्व)
        glyph_id: 0xF055,
        advance_factor: 1.0,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{0926}\u{094D}\u{0927}", // ddha (द्ध)
        glyph_id: 0xF056,
        advance_factor: 1.0,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{0938}\u{094D}\u{0924}\u{094D}\u{0930}", // stra (स्त्र)
        glyph_id: 0xF057,
        advance_factor: 1.2,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{0915}\u{094D}\u{0930}", // kra (क्र)
        glyph_id: 0xF058,
        advance_factor: 1.0,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{092A}\u{094D}\u{0930}", // pra (प्र)
        glyph_id: 0xF059,
        advance_factor: 1.0,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{0926}\u{094D}\u{092F}", // dya (द्य)
        glyph_id: 0xF05A,
        advance_factor: 1.0,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{0937}\u{094D}\u{091F}", // shta (ष्ट)
        glyph_id: 0xF05B,
        advance_factor: 1.0,
        kind: LigatureKind::Indic,
    },
    LigatureRule {
        pattern: "\u{0937}\u{094D}\u{0920}", // shtha (ष्ठ)
        glyph_id: 0xF05C,
        advance_factor: 1.0,
        kind: LigatureKind::Indic,
    },
];

/// Known optical pair kerning adjustment rules (fractions of em).
pub(super) struct KerningPair {
    pub(super) first: char,
    pub(super) second: char,
    pub(super) delta_em: f32,
}

pub(super) static KNOWN_KERNING_PAIRS: &[KerningPair] = &[
    KerningPair {
        first: 'A',
        second: 'V',
        delta_em: -0.085,
    },
    KerningPair {
        first: 'V',
        second: 'A',
        delta_em: -0.085,
    },
    KerningPair {
        first: 'A',
        second: 'W',
        delta_em: -0.070,
    },
    KerningPair {
        first: 'W',
        second: 'A',
        delta_em: -0.070,
    },
    KerningPair {
        first: 'A',
        second: 'T',
        delta_em: -0.075,
    },
    KerningPair {
        first: 'T',
        second: 'A',
        delta_em: -0.075,
    },
    KerningPair {
        first: 'T',
        second: 'o',
        delta_em: -0.070,
    },
    KerningPair {
        first: 'T',
        second: 'e',
        delta_em: -0.065,
    },
    KerningPair {
        first: 'W',
        second: 'e',
        delta_em: -0.045,
    },
    KerningPair {
        first: 'P',
        second: 'a',
        delta_em: -0.055,
    },
    KerningPair {
        first: 'P',
        second: 'o',
        delta_em: -0.050,
    },
    KerningPair {
        first: 'Y',
        second: 'o',
        delta_em: -0.080,
    },
    KerningPair {
        first: 'Y',
        second: 'a',
        delta_em: -0.075,
    },
    KerningPair {
        first: 'F',
        second: 'a',
        delta_em: -0.060,
    },
    KerningPair {
        first: 'L',
        second: 'T',
        delta_em: -0.065,
    },
    KerningPair {
        first: 'L',
        second: 'V',
        delta_em: -0.070,
    },
    KerningPair {
        first: 'r',
        second: 'c',
        delta_em: -0.025,
    },
    KerningPair {
        first: 'f',
        second: 'i',
        delta_em: -0.020,
    },
];

pub(super) struct ArabicMultiLigature {
    pub(super) pattern: &'static str,
    pub(super) glyph_id: u32,
    pub(super) advance_factor: f32,
}

pub(super) static ARABIC_MULTI_LIGATURES: &[ArabicMultiLigature] = &[
    // Bismillah ar-Rahman ar-Rahim: ﷽
    ArabicMultiLigature {
        pattern: "\u{0628}\u{0633}\u{0645}\u{0020}\u{0627}\u{0644}\u{0644}\u{0647}\u{0020}\u{0627}\u{0644}\u{0631}\u{062D}\u{0645}\u{0646}\u{0020}\u{0627}\u{0644}\u{0631}\u{062D}\u{064A}\u{0645}",
        glyph_id: 0xFDFD,
        advance_factor: 2.5,
    },
    // Sallallahu Alayhi Wasallam: ﷺ
    ArabicMultiLigature {
        pattern: "\u{0635}\u{0644}\u{0649}\u{0020}\u{0627}\u{0644}\u{0644}\u{0647}\u{0020}\u{0639}\u{0644}\u{064A}\u{0647}\u{0020}\u{0648}\u{0633}\u{0644}\u{0645}",
        glyph_id: 0xFDFA,
        advance_factor: 1.8,
    },
    // Jalla Jalalouhou: ﷻ
    ArabicMultiLigature {
        pattern: "\u{062C}\u{0644}\u{0020}\u{062C}\u{0644}\u{0627}\u{0644}\u{0647}",
        glyph_id: 0xFDFB,
        advance_factor: 1.5,
    },
    // Allah with Tashkeel: اَللّٰه or اللّٰه or الله
    ArabicMultiLigature {
        pattern: "\u{0627}\u{0644}\u{0644}\u{0651}\u{0670}\u{0647}",
        glyph_id: 0xFDF2,
        advance_factor: 1.2,
    },
    ArabicMultiLigature {
        pattern: "\u{0627}\u{0644}\u{0644}\u{0647}", // Allah (الله)
        glyph_id: 0xFDF2,
        advance_factor: 1.2,
    },
    ArabicMultiLigature {
        pattern: "\u{0644}\u{0644}\u{0647}", // Lillah (لله)
        glyph_id: 0xFDF2,
        advance_factor: 1.0,
    },
    // Akbar: أكبر
    ArabicMultiLigature {
        pattern: "\u{0623}\u{0643}\u{0628}\u{0631}",
        glyph_id: 0xFDF3,
        advance_factor: 1.2,
    },
    ArabicMultiLigature {
        pattern: "\u{0627}\u{0643}\u{0628}\u{0631}",
        glyph_id: 0xFDF3,
        advance_factor: 1.2,
    },
    // Muhammad: محمد
    ArabicMultiLigature {
        pattern: "\u{0645}\u{062D}\u{0645}\u{062F}",
        glyph_id: 0xFDF4,
        advance_factor: 1.2,
    },
    // Rasul: رسول
    ArabicMultiLigature {
        pattern: "\u{0631}\u{0633}\u{0648}\u{0644}",
        glyph_id: 0xFDF6,
        advance_factor: 1.1,
    },
    // Alayhi: عليه
    ArabicMultiLigature {
        pattern: "\u{0639}\u{0644}\u{064A}\u{0647}",
        glyph_id: 0xFDF7,
        advance_factor: 1.0,
    },
    // Wasallam: وسلم
    ArabicMultiLigature {
        pattern: "\u{0648}\u{0633}\u{0644}\u{0645}",
        glyph_id: 0xFDF8,
        advance_factor: 1.0,
    },
    // Salla: صلى
    ArabicMultiLigature {
        pattern: "\u{0635}\u{0644}\u{0649}",
        glyph_id: 0xFDF9,
        advance_factor: 0.9,
    },
];
