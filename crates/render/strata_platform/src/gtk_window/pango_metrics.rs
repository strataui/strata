use super::{FontStyle, FontWeight};

thread_local! {
    static MEASURE_SURFACE_AND_CR: (cairo::ImageSurface, cairo::Context, pango::Context, pango::Layout) = {
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1)
            .expect("failed to create cairo measurement surface");
        let cr = cairo::Context::new(&surface)
            .expect("failed to create cairo measurement context");
        // Measurement must use the same unhinted, grayscale font options as paint.
        cr.set_font_options(&parity_font_options());
        let pango_ctx = pangocairo::functions::create_context(&cr);
        pango_ctx.set_round_glyph_positions(false);
        let layout = pango::Layout::new(&pango_ctx);
        (surface, cr, pango_ctx, layout)
    };
}

/// Shared proportional font family stack used by both measurement and rasterization.
const SANS_FONT_FAMILY: &str = "Open Sans, DejaVu Sans, Noto Sans, system-ui, sans-serif";
/// Shared monospace font family stack used by both measurement and rasterization.
const MONO_FONT_FAMILY: &str = "JetBrains Mono, Fira Code, DejaVu Sans Mono, monospace";

/// Builds the Cairo font options used by both measurement and paint.
///
/// Chromium in the parity harness runs with `--font-render-hinting=none` and
/// `--disable-lcd-text`. Mirroring those settings keeps Pango advances
/// unhinted and grayscale-antialiased, so line breaking, measured widths, and
/// painted glyph positions all agree with the Chromium oracle.
pub(super) fn parity_font_options() -> cairo::FontOptions {
    let mut options = cairo::FontOptions::new().expect("failed to create cairo font options");
    options.set_antialias(cairo::Antialias::Gray);
    options.set_hint_style(cairo::HintStyle::None);
    options.set_hint_metrics(cairo::HintMetrics::Off);
    options
}

/// Creates a Pango layout whose context matches the parity text pipeline.
///
/// Chromium and WebKitGTK keep glyph positions at subpixel precision. Pango
/// rounds them to whole pixels by default, which accumulates a per-run advance
/// error (about 0.7 percent here) and drifts line widths. Disabling glyph
/// position rounding on both the measurement and paint contexts keeps Strata's
/// advances fractional and aligned with the Chromium oracle.
pub(super) fn create_parity_layout(cr: &cairo::Context) -> pango::Layout {
    let context = pangocairo::functions::create_context(cr);
    context.set_round_glyph_positions(false);
    pango::Layout::new(&context)
}

/// Single shared CSS-to-Pango weight mapping used by measurement and paint.
pub(super) fn pango_weight(weight: FontWeight) -> pango::Weight {
    match weight {
        FontWeight::Thin => pango::Weight::Thin,
        FontWeight::ExtraLight => pango::Weight::Ultralight,
        FontWeight::Light => pango::Weight::Light,
        FontWeight::Normal => pango::Weight::Normal,
        FontWeight::Medium => pango::Weight::Medium,
        FontWeight::SemiBold => pango::Weight::Semibold,
        FontWeight::Bold => pango::Weight::Bold,
        FontWeight::ExtraBold => pango::Weight::Ultrabold,
        FontWeight::Black => pango::Weight::Heavy,
    }
}

/// Resolves an interned `font-family` atom to a single Pango family name.
///
/// The first comma-separated entry is used, surrounding quotes and whitespace are
/// stripped, and generic CSS families are mapped to the host's pinned faces so
/// measurement and paint select the same physical font.
pub fn resolved_font_family(atom: strata_primitives::AtomId, is_monospace: bool) -> String {
    let raw = strata_primitives::atom::resolve(atom).unwrap_or_default();
    let first = raw
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(|c| c == '\'' || c == '"')
        .trim();

    if first.is_empty()
        || first.eq_ignore_ascii_case("system-ui")
        || first.eq_ignore_ascii_case("sans-serif")
        || first.eq_ignore_ascii_case("ui-sans-serif")
    {
        if is_monospace {
            "DejaVu Sans Mono".to_string()
        } else {
            "DejaVu Sans".to_string()
        }
    } else if first.eq_ignore_ascii_case("monospace") || first.eq_ignore_ascii_case("ui-monospace")
    {
        "DejaVu Sans Mono".to_string()
    } else if first.eq_ignore_ascii_case("ui-serif") {
        "serif".to_string()
    } else {
        first.to_string()
    }
}

#[inline]
fn pango_measured_size(
    layout: &pango::Layout,
    font_size: f32,
    line_height_multiplier: f32,
) -> (f32, f32) {
    let (ink_rect, logical_rect) = layout.extents();
    let logical_w = logical_rect.width() as f32 / pango::SCALE as f32;
    let ink_right = (ink_rect.x() + ink_rect.width()) as f32 / pango::SCALE as f32;
    let measured_w = logical_w.max(ink_right).ceil();
    let measured_h =
        (logical_rect.height() as f32 / pango::SCALE as f32).max(font_size * line_height_multiplier);
    (measured_w, measured_h)
}

/// Measures exact text dimensions using Pango font metrics and system fallback fonts.
pub fn pango_measure_text(
    text: &str,
    font_size: f32,
    line_height_multiplier: f32,
    max_width: Option<f32>,
    is_monospace: bool,
) -> (f32, f32) {
    if text.is_empty() {
        return (0.0, font_size * line_height_multiplier);
    }

    MEASURE_SURFACE_AND_CR.with(|(_, _, _, layout)| {
        let mut font_desc = pango::FontDescription::new();
        // Must match the family used by the DrawTextFragments rasterizer exactly,
        // otherwise layout widths diverge from painted glyph widths.
        if is_monospace {
            font_desc.set_family(MONO_FONT_FAMILY);
        } else {
            font_desc.set_family(SANS_FONT_FAMILY);
        }
        font_desc.set_absolute_size(font_size as f64 * pango::SCALE as f64);
        layout.set_font_description(Some(&font_desc));
        layout.set_text(text);

        if let Some(mw) = max_width {
            layout.set_width((mw * pango::SCALE as f32) as i32);
            layout.set_wrap(pango::WrapMode::WordChar);
        } else {
            layout.set_width(-1);
        }

        pango_measured_size(layout, font_size, line_height_multiplier)
    })
}

/// Measures exact text dimensions using Pango with specific font weight and font style (Italic/Oblique).
pub fn pango_measure_styled_text(
    text: &str,
    font_size: f32,
    line_height_multiplier: f32,
    max_width: Option<f32>,
    is_monospace: bool,
    font_weight: strata_style::FontWeight,
    font_style: strata_style::FontStyle,
) -> (f32, f32) {
    if text.is_empty() {
        return (0.0, font_size * line_height_multiplier);
    }

    MEASURE_SURFACE_AND_CR.with(|(_, _, _, layout)| {
        let mut font_desc = pango::FontDescription::new();
        if is_monospace {
            font_desc.set_family(MONO_FONT_FAMILY);
        } else {
            font_desc.set_family(SANS_FONT_FAMILY);
        }
        font_desc.set_absolute_size(font_size as f64 * pango::SCALE as f64);

        font_desc.set_weight(pango_weight(font_weight));

        if font_style == FontStyle::Italic {
            font_desc.set_style(pango::Style::Italic);
        } else if font_style == FontStyle::Oblique {
            font_desc.set_style(pango::Style::Oblique);
        }

        layout.set_font_description(Some(&font_desc));
        layout.set_text(text);

        if let Some(mw) = max_width {
            layout.set_width((mw * pango::SCALE as f32) as i32);
            layout.set_wrap(pango::WrapMode::WordChar);
        } else {
            layout.set_width(-1);
        }

        pango_measured_size(layout, font_size, line_height_multiplier)
    })
}

/// Measures exact text dimensions using Pango with an explicit font family.
pub fn pango_measure_text_family(
    text: &str,
    font_size: f32,
    line_height_multiplier: f32,
    max_width: Option<f32>,
    is_monospace: bool,
    font_family: strata_primitives::AtomId,
) -> (f32, f32) {
    if text.is_empty() {
        return (0.0, font_size * line_height_multiplier);
    }

    MEASURE_SURFACE_AND_CR.with(|(_, _, _, layout)| {
        let mut font_desc = pango::FontDescription::new();
        let family = resolved_font_family(font_family, is_monospace);
        font_desc.set_family(&family);
        font_desc.set_absolute_size(font_size as f64 * pango::SCALE as f64);
        layout.set_font_description(Some(&font_desc));
        layout.set_text(text);

        if let Some(mw) = max_width {
            layout.set_width((mw * pango::SCALE as f32) as i32);
            layout.set_wrap(pango::WrapMode::WordChar);
        } else {
            layout.set_width(-1);
        }

        pango_measured_size(layout, font_size, line_height_multiplier)
    })
}

/// Measures exact text dimensions using Pango with an explicit font family, weight, and style.
pub fn pango_measure_styled_text_family(
    text: &str,
    font_size: f32,
    line_height_multiplier: f32,
    max_width: Option<f32>,
    is_monospace: bool,
    font_family: strata_primitives::AtomId,
    font_weight: strata_style::FontWeight,
    font_style: strata_style::FontStyle,
) -> (f32, f32) {
    if text.is_empty() {
        return (0.0, font_size * line_height_multiplier);
    }

    MEASURE_SURFACE_AND_CR.with(|(_, _, _, layout)| {
        let mut font_desc = pango::FontDescription::new();
        let family = resolved_font_family(font_family, is_monospace);
        font_desc.set_family(&family);
        font_desc.set_absolute_size(font_size as f64 * pango::SCALE as f64);

        font_desc.set_weight(pango_weight(font_weight));

        if font_style == FontStyle::Italic {
            font_desc.set_style(pango::Style::Italic);
        } else if font_style == FontStyle::Oblique {
            font_desc.set_style(pango::Style::Oblique);
        }

        layout.set_font_description(Some(&font_desc));
        layout.set_text(text);

        if let Some(mw) = max_width {
            layout.set_width((mw * pango::SCALE as f32) as i32);
            layout.set_wrap(pango::WrapMode::WordChar);
        } else {
            layout.set_width(-1);
        }

        pango_measured_size(layout, font_size, line_height_multiplier)
    })
}

/// Reports Pango font metrics as `(ascent, descent, line_gap)` in CSS pixels.
pub fn pango_font_metrics(
    font_family: strata_primitives::AtomId,
    font_size: f32,
    is_monospace: bool,
) -> (f32, f32, f32) {
    MEASURE_SURFACE_AND_CR.with(|(_, _, context, _)| {
        let mut font_desc = pango::FontDescription::new();
        let family = resolved_font_family(font_family, is_monospace);
        font_desc.set_family(&family);
        font_desc.set_absolute_size(font_size as f64 * pango::SCALE as f64);
        let metrics = context.metrics(Some(&font_desc), None);
        let raw_ascent = metrics.ascent() as f32 / pango::SCALE as f32;
        let raw_descent = metrics.descent() as f32 / pango::SCALE as f32;
        let raw_height = metrics.height() as f32 / pango::SCALE as f32;
        let ascent = (raw_ascent * 64.0).round() / 64.0;
        let descent = (raw_descent * 64.0).round() / 64.0;
        let height = (raw_height * 64.0).round() / 64.0;
        let line_gap = ((height - ascent - descent).max(0.0) * 64.0).round() / 64.0;
        (ascent, descent, line_gap)
    })
}

/// Initializes Pango text measurement hook into `strata_layout`.
pub fn init_pango_text_measurement() {
    strata_layout::text::register_text_measurer(pango_measure_text);
    strata_layout::text::register_styled_text_measurer(pango_measure_styled_text);
    strata_layout::text::register_family_text_measurer(pango_measure_text_family);
    strata_layout::text::register_family_styled_text_measurer(pango_measure_styled_text_family);
    strata_layout::text::register_font_metrics(pango_font_metrics);
}
