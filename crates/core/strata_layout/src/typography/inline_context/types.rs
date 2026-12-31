//! Public data types for inline formatting contexts, fragments, and line boxes.

use super::super::font_metrics::FontHeight;
use super::super::line_breaker::WhiteSpaceMode;
use super::super::shaper::ShapedGlyph;
use crate::exclusions::ExclusionSpace;
use crate::geometry::Rect;
use strata_style::types::{Color, FontStyle, FontWeight, TextDecoration};

/// CSS vertical-align property values for inline formatting context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalAlignment {
    /// Align the baseline of the element with the baseline of its parent box.
    #[default]
    Baseline,
    /// Align the top of the element with the top of the entire line box.
    Top,
    /// Align the bottom of the element with the bottom of the entire line box.
    Bottom,
    /// Align the vertical midpoint of the element with baseline + half x-height.
    Middle,
    /// Subscript: Lower the baseline by ~20% of font size.
    Sub,
    /// Superscript: Raise the baseline by ~35% of font size.
    Super,
    /// Align the top of the element with the top of the parent element's font.
    TextTop,
    /// Align the bottom of the element with the bottom of the parent element's font.
    TextBottom,
}

/// Typographic styling applied to an individual inline text run within an IFC.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineTextStyle {
    pub font_family: strata_primitives::AtomId,
    pub font_size: f32,
    pub font_weight: FontWeight,
    pub font_style: FontStyle,
    pub color: Color,
    pub background_color: Option<Color>,
    pub text_decoration: TextDecoration,
    pub vertical_align: VerticalAlignment,
    pub letter_spacing: f32,
    pub line_height: Option<f32>,
    pub is_monospace: bool,
    pub href: Option<String>,
}

impl Default for InlineTextStyle {
    fn default() -> Self {
        Self {
            font_family: strata_primitives::AtomId::FONT_SANS,
            font_size: 16.0,
            font_weight: FontWeight::Normal,
            font_style: FontStyle::Normal,
            color: Color::new(0, 0, 0, 255),
            background_color: None,
            text_decoration: TextDecoration::None,
            vertical_align: VerticalAlignment::Baseline,
            letter_spacing: 0.0,
            line_height: None,
            is_monospace: false,
            href: None,
        }
    }
}

/// An individual item in an Inline Formatting Context stream.
#[derive(Debug, Clone, PartialEq)]
pub enum InlineItem {
    /// Text content with specific typographic styling.
    Text {
        text: String,
        style: InlineTextStyle,
    },
    /// An atomic inline element (e.g. <img>, inline <button>, <input>).
    Atomic {
        node_index: usize,
        width: f32,
        height: f32,
        margin_left: f32,
        margin_right: f32,
        vertical_align: VerticalAlignment,
    },
    /// Forced hard line break (<br>).
    HardBreak,
}

impl InlineItem {
    pub fn text(text: impl Into<String>, style: InlineTextStyle) -> Self {
        Self::Text {
            text: text.into(),
            style,
        }
    }

    pub fn atomic(
        node_index: usize,
        width: f32,
        height: f32,
        margin_left: f32,
        margin_right: f32,
        vertical_align: VerticalAlignment,
    ) -> Self {
        Self::Atomic {
            node_index,
            width,
            height,
            margin_left,
            margin_right,
            vertical_align,
        }
    }

    pub fn hard_break() -> Self {
        Self::HardBreak
    }
}

/// A visual fragment of an inline text run positioned on a specific line box.
#[derive(Debug, Clone, PartialEq)]
pub struct TextFragment {
    /// Bounding rectangle in container coordinate space (x, y, width, height).
    pub bounds: Rect,
    /// Substring of the originating inline item positioned on this line.
    pub text: String,
    /// Baseline vertical offset from the container top.
    pub baseline_y: f32,
    /// Typographic style applied to this fragment.
    pub style: InlineTextStyle,
    /// Requested font family atom used for glyph advances and paint selection.
    pub font_family: strata_primitives::AtomId,
    /// Originating inline item index in the IFC stream.
    pub item_index: usize,
}

/// A positioned atomic inline fragment on a line box.
#[derive(Debug, Clone, PartialEq)]
pub struct AtomicFragment {
    /// Bounding rectangle in container coordinate space.
    pub bounds: Rect,
    /// Child node index in the parent's children array.
    pub node_index: usize,
}

/// A positioned inline line box representing a single rendered text line.
#[derive(Debug, Clone, PartialEq)]
pub struct LineBox {
    /// Bounding rectangle in container coordinate space (x, y, width, height).
    pub bounds: Rect,
    /// Distance from the top of the line box to the dominant baseline.
    pub baseline: f32,
    /// Ascent and descent bounds encompassing all inline items on this line.
    pub metrics: FontHeight,
    /// Positioned glyphs on this line.
    pub glyphs: Vec<ShapedGlyph>,
    /// Visual text fragments positioned on this line.
    pub text_fragments: Vec<TextFragment>,
    /// Positioned atomic inline boxes on this line.
    pub atomic_fragments: Vec<AtomicFragment>,
    /// Whether this line was terminated by a hard newline.
    pub is_hard_break: bool,
}

/// Options configuring inline text layout.
#[derive(Debug, Clone, Copy)]
pub struct InlineLayoutOptions<'a> {
    /// Font size in CSS pixels.
    pub font_size: f32,
    /// Explicit CSS line-height in pixels, or None for 'normal' (~1.2x).
    pub line_height: Option<f32>,
    /// Container max-width constraint for wrapping.
    pub max_width: Option<f32>,
    /// Whitespace handling mode.
    pub white_space: WhiteSpaceMode,
    /// Vertical alignment mode.
    pub vertical_align: VerticalAlignment,
    /// Whether font is monospace (disables ligatures and kerning).
    pub is_monospace: bool,
    /// Active exclusion space for float obstructions.
    pub exclusion_space: Option<&'a ExclusionSpace>,
    /// Container vertical origin offset within the BFC for float alignment.
    pub bfc_offset_y: f32,
}

impl<'a> Default for InlineLayoutOptions<'a> {
    fn default() -> Self {
        Self {
            font_size: 16.0,
            line_height: None,
            max_width: None,
            white_space: WhiteSpaceMode::Normal,
            vertical_align: VerticalAlignment::Baseline,
            is_monospace: false,
            exclusion_space: None,
            bfc_offset_y: 0.0,
        }
    }
}

/// Complete measurement and geometry result of an inline layout pass.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineLayoutResult {
    /// The formatted line boxes.
    pub lines: Vec<LineBox>,
    /// Maximum bounding width across all line boxes.
    pub total_width: f32,
    /// Total vertical height of all stacked line boxes.
    pub total_height: f32,
    /// Line box count.
    pub line_count: usize,
}
