//! Regression tests verifying that auto-sized multi-word `<span>` flex items do not
//! spuriously wrap onto two lines when ample horizontal space is available, even when
//! a platform measurer (e.g. Pango) rounds each measurement up with `.ceil()` and
//! accounts for `font-weight` differences.

use strata_layout::text::register_family_styled_text_measurer;
use strata_layout::LayoutNode;
use strata_primitives::AtomId;
use strata_style::types::{
    AlignItems, ComputedStyle, Dimension, Display, FlexDirection, FontStyle, FontWeight, WhiteSpace,
};

/// Simulates a platform measurer (like PangoCairo) that:
/// 1. Rounds every measurement up with `.ceil()`, so summing per-word measurements
///    (`ceil(w1) + ceil(w2)`) exceeds the continuous whole-string measurement
///    (`ceil(w1 + w2)`) by up to `N - 1` px.
/// 2. Produces wider advances for heavier font weights (e.g. SemiBold/Bold).
fn ceil_pango_like_measurer(
    text: &str,
    font_size: f32,
    line_height_multiplier: f32,
    _max_width: Option<f32>,
    _is_monospace: bool,
    _font_family: AtomId,
    font_weight: FontWeight,
    _font_style: FontStyle,
) -> (f32, f32) {
    let weight_scale = match font_weight {
        FontWeight::SemiBold | FontWeight::Bold | FontWeight::ExtraBold | FontWeight::Black => {
            1.12
        }
        FontWeight::Medium => 1.05,
        _ => 1.0,
    };
    // Fractional per-char width chosen so individual tokens ("Event ", "Graph", "Lon ", "/ ", "Y")
    // each have a fractional remainder (~0.1–0.4) that `.ceil()` inflates by 0.6–0.9 px per token.
    let mut raw_w = 0.0f32;
    for ch in text.chars() {
        let base = if ch == ' ' { 0.31 } else { 0.53 };
        raw_w += font_size * base * weight_scale;
    }
    let measured_w = raw_w.ceil();
    let measured_h = font_size * line_height_multiplier;
    (measured_w, measured_h)
}

fn ensure_measurer() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        register_family_styled_text_measurer(ceil_pango_like_measurer);
    });
}

fn make_flex_row(width: f32, gap: f32, children: Vec<LayoutNode>) -> LayoutNode {
    let mut style = ComputedStyle::default();
    style.display = Display::Flex;
    style.flex_direction = FlexDirection::Row;
    style.align_items = AlignItems::Center;
    style.gap = gap;
    style.width = Dimension::Px(width);
    let mut row = LayoutNode::new(style);
    row.children = children;
    row
}

fn make_span(text: &str, font_size: f32, font_weight: FontWeight) -> LayoutNode {
    let mut style = ComputedStyle::default();
    style.display = Display::Inline;
    style.white_space = WhiteSpace::Normal;
    style.font_size = font_size;
    style.line_height = 1.25;
    style.font_weight = font_weight;
    LayoutNode::with_text(style, text.to_string())
}

#[test]
fn test_auto_sized_flex_span_does_not_wrap_with_ample_width() {
    ensure_measurer();

    let mut icon_style = ComputedStyle::default();
    icon_style.display = Display::Block;
    icon_style.width = Dimension::Px(14.0);
    icon_style.height = Dimension::Px(14.0);
    let icon = LayoutNode::new(icon_style);

    let span = make_span("Event Graph", 12.0, FontWeight::Normal);
    let mut row = make_flex_row(250.0, 8.0, vec![icon, span]);
    row.compute_layout(250.0, 200.0);

    let span_node = &row.children[1];
    let single_line_h = 12.0 * 1.25;
    let (expected_w, _) = ceil_pango_like_measurer(
        "Event Graph",
        12.0,
        1.25,
        None,
        false,
        AtomId::FONT_SANS,
        FontWeight::Normal,
        FontStyle::Normal,
    );

    assert!(
        span_node.geometry.content_box.height <= single_line_h + 1.0,
        "Expected 'Event Graph' to stay on 1 line (<= {:.1}px), got {:.1}px (content_box={:?})",
        single_line_h + 1.0,
        span_node.geometry.content_box.height,
        span_node.geometry.content_box,
    );
    assert!(
        span_node.geometry.content_box.width >= expected_w - 0.5,
        "Expected span width >= {:.1}px, got {:.1}px",
        expected_w,
        span_node.geometry.content_box.width,
    );
}

#[test]
fn test_semibold_flex_span_does_not_wrap_in_wide_row() {
    ensure_measurer();

    let span = make_span("Cruise Speed", 11.0, FontWeight::SemiBold);
    let mut row = make_flex_row(360.0, 8.0, vec![span]);
    row.compute_layout(360.0, 200.0);

    let span_node = &row.children[0];
    let single_line_h = 11.0 * 1.25;
    let (expected_w, _) = ceil_pango_like_measurer(
        "Cruise Speed",
        11.0,
        1.25,
        None,
        false,
        AtomId::FONT_SANS,
        FontWeight::SemiBold,
        FontStyle::Normal,
    );

    assert!(
        span_node.geometry.content_box.height <= single_line_h + 1.0,
        "Expected semibold 'Cruise Speed' to stay on 1 line (<= {:.1}px), got {:.1}px (content_box={:?})",
        single_line_h + 1.0,
        span_node.geometry.content_box.height,
        span_node.geometry.content_box,
    );
    assert!(
        span_node.geometry.content_box.width >= expected_w - 0.5,
        "Expected semibold span width >= {:.1}px, got {:.1}px",
        expected_w,
        span_node.geometry.content_box.width,
    );
}

#[test]
fn test_three_token_flex_span_does_not_wrap_in_wide_row() {
    ensure_measurer();

    let span = make_span("Lon / Y", 12.0, FontWeight::Normal);
    let mut row = make_flex_row(250.0, 8.0, vec![span]);
    row.compute_layout(250.0, 200.0);

    let span_node = &row.children[0];
    let single_line_h = 12.0 * 1.25;

    assert!(
        span_node.geometry.content_box.height <= single_line_h + 1.0,
        "Expected 'Lon / Y' to stay on 1 line (<= {:.1}px), got {:.1}px (content_box={:?})",
        single_line_h + 1.0,
        span_node.geometry.content_box.height,
        span_node.geometry.content_box,
    );
}

#[test]
fn test_flex_span_still_wraps_when_container_is_genuinely_narrow() {
    ensure_measurer();

    let span = make_span("Event Graph", 12.0, FontWeight::Normal);
    let mut row = make_flex_row(45.0, 0.0, vec![span]);
    row.compute_layout(45.0, 200.0);

    let span_node = &row.children[0];
    let single_line_h = 12.0 * 1.25;

    assert!(
        span_node.geometry.content_box.height >= single_line_h * 1.8,
        "Expected 'Event Graph' to wrap onto 2 lines in a 45px row (>= {:.1}px), got {:.1}px",
        single_line_h * 1.8,
        span_node.geometry.content_box.height,
    );
}
