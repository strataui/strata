//! SVG vector item, gradient, and raster image resource types for layout nodes.

/// SVG stroke line cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeLineCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// SVG stroke line join.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeLineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// SVG fill rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// Coordinate space for an SVG `<linearGradient>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SvgGradientUnits {
    /// Coordinates `(x1, y1, x2, y2)` are normalized fractions (`0.0..=1.0`) of the target shape's bounding box.
    #[default]
    ObjectBoundingBox,
    /// Coordinates `(x1, y1, x2, y2)` are expressed directly in the SVG `viewBox` user coordinate space.
    UserSpaceOnUse,
}

/// Spread behavior outside `[0.0, 1.0]` along an SVG `<linearGradient>` vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SvgSpreadMethod {
    #[default]
    Pad,
    Reflect,
    Repeat,
}

/// A single color stop in an SVG `<linearGradient>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SvgGradientStop {
    /// Normalized stop offset in `0.0..=1.0`.
    pub offset: f32,
    /// Stop color with `stop-opacity` already applied to its alpha channel.
    pub color: strata_style::types::Color,
}

/// Resolved SVG `<linearGradient>` definition attached to an SVG shape's fill or stroke paint.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgLinearGradient {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub units: SvgGradientUnits,
    pub spread: SvgSpreadMethod,
    pub stops: Vec<SvgGradientStop>,
}

impl SvgLinearGradient {
    /// Evaluates the gradient color at normalized parameter `t` along the `(x1, y1) -> (x2, y2)` vector.
    pub fn sample(&self, t: f32) -> strata_style::types::Color {
        if self.stops.is_empty() {
            return strata_style::types::Color::rgba(0, 0, 0, 0);
        }
        if self.stops.len() == 1 {
            return self.stops[0].color;
        }
        let u = match self.spread {
            SvgSpreadMethod::Pad => t.clamp(0.0, 1.0),
            SvgSpreadMethod::Repeat => t.rem_euclid(1.0),
            SvgSpreadMethod::Reflect => {
                let m = t.rem_euclid(2.0);
                if m > 1.0 {
                    2.0 - m
                } else {
                    m
                }
            }
        };
        if u <= self.stops[0].offset {
            return self.stops[0].color;
        }
        let last = self.stops[self.stops.len() - 1];
        if u >= last.offset {
            return last.color;
        }
        for pair in self.stops.windows(2) {
            let a = pair[0];
            let b = pair[1];
            if u <= b.offset {
                let span = b.offset - a.offset;
                let f = if span > 1e-6 {
                    ((u - a.offset) / span).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let r = a.color.r() + (b.color.r() - a.color.r()) * f;
                let g = a.color.g() + (b.color.g() - a.color.g()) * f;
                let bl = a.color.b() + (b.color.b() - a.color.b()) * f;
                let al = a.color.a() + (b.color.a() - a.color.a()) * f;
                return strata_style::types::Color::from_f32(r, g, bl, al);
            }
        }
        last.color
    }

    /// Returns a representative solid color (midpoint sample) for backends without native gradient fills.
    pub fn fallback_color(&self) -> Option<strata_style::types::Color> {
        if self.stops.is_empty() {
            None
        } else {
            Some(self.sample(0.5))
        }
    }
}

/// An SVG `<text>` or `<tspan>` text span positioned within an `<svg>` coordinate system.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgTextData {
    pub content: String,
    pub x: f32,
    pub y: f32,
    pub font_size: f32,
    pub font_weight: strata_style::types::FontWeight,
    pub text_anchor: strata_style::TextAlign,
}

/// An individual SVG vector or text item within a layout node.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgItem {
    pub path_data: String,
    pub text: Option<SvgTextData>,
    pub stroke_color: Option<strata_style::types::Color>,
    pub fill_color: Option<strata_style::types::Color>,
    pub fill_gradient: Option<SvgLinearGradient>,
    pub stroke_gradient: Option<SvgLinearGradient>,
    pub stroke_is_current_color: bool,
    pub fill_is_current_color: bool,
    pub stroke_width: f32,
    pub stroke_linecap: StrokeLineCap,
    pub stroke_linejoin: StrokeLineJoin,
    pub stroke_dasharray: Vec<f32>,
    pub fill_rule: FillRule,
    pub view_box: (f32, f32),
}

impl SvgItem {
    pub fn new(path_data: String, view_box: (f32, f32)) -> Self {
        Self {
            path_data,
            text: None,
            stroke_color: None,
            fill_color: None,
            fill_gradient: None,
            stroke_gradient: None,
            stroke_is_current_color: false,
            fill_is_current_color: false,
            stroke_width: 1.0,
            stroke_linecap: StrokeLineCap::Butt,
            stroke_linejoin: StrokeLineJoin::Miter,
            stroke_dasharray: Vec::new(),
            fill_rule: FillRule::NonZero,
            view_box,
        }
    }
}

/// An encoded raster image carried on a layout node.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageResource {
    pub data: std::sync::Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}
