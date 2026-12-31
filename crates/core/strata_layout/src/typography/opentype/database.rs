//! Thread-safe OpenType font database and system font loader.

use super::{OpenTypeFont, OpenTypeParseError};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};
use strata_primitives::AtomId;
use strata_style::types::{FontStyle, FontWeight};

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
