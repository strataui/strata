#[cfg(doc)]
use super::Canvas2DContext;
use strata_layout::Rect;
use strata_style::types::Color;

/// Line termination cap style for [`Canvas2DContext::set_line_cap`].
pub type CanvasLineCap = strata_layout::StrokeLineCap;

/// Line segment junction style for [`Canvas2DContext::set_line_join`].
pub type CanvasLineJoin = strata_layout::StrokeLineJoin;

/// Measured text metrics returned by [`Canvas2DContext::measure_text`], modeled after HTML5
/// `TextMetrics`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CanvasTextMetrics {
    /// Width of the inline text advance box in CSS pixels.
    pub width: f32,
    /// Total height of the measured text line in CSS pixels.
    pub height: f32,
    /// Distance from the baseline up to the bounding box top.
    pub actual_bounding_box_ascent: f32,
    /// Distance from the baseline down to the bounding box bottom.
    pub actual_bounding_box_descent: f32,
    /// Font-wide ascent above the baseline.
    pub font_bounding_box_ascent: f32,
    /// Font-wide descent below the baseline.
    pub font_bounding_box_descent: f32,
}

impl CanvasTextMetrics {
    /// Returns the measured `(width, height)` in CSS pixels.
    #[inline]
    pub fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }
}

/// Polymorphic corner radii input for [`Canvas2DContext::round_rect`], accepting a uniform scalar
/// `f32`, 1–4 element CSS/HTML5 arrays/slices (`[tl, tr, br, bl]`), or
/// [`strata_style::types::BorderRadius`].
pub trait IntoRoundRectRadii {
    fn into_round_rect_radii(self) -> [f32; 4];
}

impl IntoRoundRectRadii for f32 {
    #[inline]
    fn into_round_rect_radii(self) -> [f32; 4] {
        [self, self, self, self]
    }
}

impl IntoRoundRectRadii for [f32; 1] {
    #[inline]
    fn into_round_rect_radii(self) -> [f32; 4] {
        [self[0], self[0], self[0], self[0]]
    }
}

impl IntoRoundRectRadii for [f32; 2] {
    #[inline]
    fn into_round_rect_radii(self) -> [f32; 4] {
        [self[0], self[1], self[0], self[1]]
    }
}

impl IntoRoundRectRadii for [f32; 3] {
    #[inline]
    fn into_round_rect_radii(self) -> [f32; 4] {
        [self[0], self[1], self[2], self[1]]
    }
}

impl IntoRoundRectRadii for [f32; 4] {
    #[inline]
    fn into_round_rect_radii(self) -> [f32; 4] {
        self
    }
}

impl IntoRoundRectRadii for &[f32] {
    #[inline]
    fn into_round_rect_radii(self) -> [f32; 4] {
        match self {
            [] => [0.0; 4],
            [a] => [*a, *a, *a, *a],
            [a, b] => [*a, *b, *a, *b],
            [a, b, c] => [*a, *b, *c, *b],
            [a, b, c, d, ..] => [*a, *b, *c, *d],
        }
    }
}

impl IntoRoundRectRadii for strata_style::types::BorderRadius {
    #[inline]
    fn into_round_rect_radii(self) -> [f32; 4] {
        [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
    }
}

/// Horizontal text alignment for [`Canvas2DContext::fill_text`] and [`Canvas2DContext::stroke_text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasTextAlign {
    #[default]
    Left,
    Center,
    Right,
    Start,
    End,
}

/// Vertical text baseline for [`Canvas2DContext::fill_text`] and [`Canvas2DContext::stroke_text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasTextBaseline {
    #[default]
    Alphabetic,
    Top,
    Middle,
    Bottom,
    Hanging,
    Ideographic,
}

/// Canvas path primitive verbs in transformed coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasPathVerb {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadraticCurveTo {
        cpx: f32,
        cpy: f32,
        x: f32,
        y: f32,
    },
    BezierCurveTo {
        cp1x: f32,
        cp1y: f32,
        cp2x: f32,
        cp2y: f32,
        x: f32,
        y: f32,
    },
    Arc {
        cx: f32,
        cy: f32,
        radius: f32,
        start_angle: f32,
        end_angle: f32,
        counter_clockwise: bool,
    },
    Close,
}

/// Reusable linear gradient definition for [`Canvas2DContext::fill_gradient_rect`].
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasLinearGradient {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub stops: Vec<(f32, Color)>,
}

impl CanvasLinearGradient {
    /// Creates a new linear gradient spanning `(x0, y0) -> (x1, y1)` in canvas coordinates.
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self {
            x0,
            y0,
            x1,
            y1,
            stops: Vec::new(),
        }
    }

    /// Adds a color stop at `offset` (clamped to `[0.0, 1.0]`).
    pub fn add_color_stop(&mut self, offset: f32, color: Color) -> &mut Self {
        self.stops.push((offset.clamp(0.0, 1.0), color));
        self.stops
            .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        self
    }
}

/// Renderable 2D canvas drawing instruction.
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasCommand {
    FillRect {
        bounds: Rect,
        color: Color,
    },
    /// Fills `bounds` with a linear gradient spanning `(x0, y0) -> (x1, y1)` in canvas space.
    FillGradientRect {
        bounds: Rect,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        stops: Vec<(f32, Color)>,
    },
    StrokeRect {
        bounds: Rect,
        color: Color,
        line_width: f32,
    },
    ClearRect {
        bounds: Rect,
    },
    DrawLine {
        p0: (f32, f32),
        p1: (f32, f32),
        color: Color,
        line_width: f32,
    },
    DrawCircle {
        center: (f32, f32),
        radius: f32,
        fill_color: Option<Color>,
        stroke_color: Option<Color>,
        line_width: f32,
    },
    DrawPath {
        verbs: Vec<CanvasPathVerb>,
        fill_color: Option<Color>,
        stroke_color: Option<Color>,
        line_width: f32,
    },
    /// Pushes the active backend graphics state (clip region, dash state, line cap/join).
    Save,
    /// Pops the most recently pushed backend graphics state.
    Restore,
    /// Sets the stroke dash pattern (empty clears dashing) and phase offset.
    SetLineDash {
        segments: Vec<f32>,
        offset: f32,
    },
    /// Sets the stroke line termination cap style (`Butt`, `Round`, `Square`).
    SetLineCap(CanvasLineCap),
    /// Sets the stroke corner join style (`Miter`, `Round`, `Bevel`).
    SetLineJoin(CanvasLineJoin),
    /// Intersects the active clip region with the given path until the matching `Restore`.
    ClipPath {
        verbs: Vec<CanvasPathVerb>,
    },
    /// Renders filled text at `(x, y)` in transformed canvas coordinates.
    FillText {
        text: String,
        x: f32,
        y: f32,
        color: Color,
        font: String,
        font_size: f32,
        font_family: String,
        font_weight: u16,
        italic: bool,
        text_align: CanvasTextAlign,
        text_baseline: CanvasTextBaseline,
        max_width: Option<f32>,
    },
    /// Renders outlined/stroked text at `(x, y)` in transformed canvas coordinates.
    StrokeText {
        text: String,
        x: f32,
        y: f32,
        color: Color,
        line_width: f32,
        font: String,
        font_size: f32,
        font_family: String,
        font_weight: u16,
        italic: bool,
        text_align: CanvasTextAlign,
        text_baseline: CanvasTextBaseline,
        max_width: Option<f32>,
    },
}

/// Parses a CSS/HTML5 Canvas `font` shorthand string (e.g. `"bold 12px monospace"`,
/// `"italic 600 11px/1.4 'JetBrains Mono', monospace"`, `"10pt sans-serif"`) into
/// `(font_size_px, font_family, font_weight, italic)`.
pub fn parse_canvas_font(font: &str) -> (f32, String, u16, bool) {
    let mut font_size = 12.0_f32;
    let mut font_weight = 400_u16;
    let mut italic = false;
    let mut family_start: Option<usize> = None;

    let bytes = font.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let token = &font[start..i];
        let lower = token.to_ascii_lowercase();

        if lower == "italic" || lower == "oblique" {
            italic = true;
            continue;
        }
        if lower == "bold" || lower == "bolder" {
            font_weight = 700;
            continue;
        }
        if lower == "lighter" {
            font_weight = 300;
            continue;
        }
        if lower == "normal" || lower == "small-caps" {
            continue;
        }
        if let Ok(w) = lower.parse::<u16>() {
            if (100..=900).contains(&w) {
                font_weight = w;
                continue;
            }
        }

        // Size token: `12px`, `12.5px/1.4`, `10pt`, `1rem`, `1em`
        let size_part = lower.split('/').next().unwrap_or("");
        let parsed_px = if let Some(num) = size_part.strip_suffix("px") {
            num.parse::<f32>().ok()
        } else if let Some(num) = size_part.strip_suffix("pt") {
            num.parse::<f32>().ok().map(|pt| pt * (4.0 / 3.0))
        } else if let Some(num) = size_part.strip_suffix("rem") {
            num.parse::<f32>().ok().map(|r| r * 16.0)
        } else if let Some(num) = size_part.strip_suffix("em") {
            num.parse::<f32>().ok().map(|e| e * 16.0)
        } else {
            None
        };

        if let Some(px) = parsed_px {
            if px.is_finite() && px > 0.0 {
                font_size = px;
                family_start = Some(i);
                break;
            }
        }
    }

    let raw_family = family_start.map(|idx| font[idx..].trim()).unwrap_or("");
    let cleaned_family = raw_family
        .split(',')
        .map(|s| s.trim().trim_matches('\'').trim_matches('"').trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");

    let font_family = if cleaned_family.is_empty() {
        "sans-serif".to_string()
    } else {
        cleaned_family
    };

    (font_size, font_family, font_weight, italic)
}
