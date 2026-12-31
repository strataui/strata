//! W3C-Compatible Immediate-Mode 2D Canvas Engine (`CanvasRenderingContext2D`).
//!
//! Provides immediate-mode vector drawing, affine 2D transformations, cubic & quadratic Bézier
//! curves, dashed strokes, path clipping, text rendering, and analytical anti-aliased CPU/GPU
//! rasterization.

mod context;
mod path;
mod raster;
mod stroke;
mod types;

#[cfg(test)]
mod tests;

pub use context::{Canvas2DContext, Canvas2DPaintCallback};
pub use path::{canvas_verbs_bounds, flatten_canvas_verbs, measure_canvas_text_metrics};
pub use raster::{point_in_subpaths_even_odd, rasterize_canvas_commands};
pub use strata_primitives::geom::Transform2D;
pub use types::{
    parse_canvas_font, CanvasCommand, CanvasLineCap, CanvasLineJoin, CanvasLinearGradient,
    CanvasPathVerb, CanvasTextAlign, CanvasTextBaseline, CanvasTextMetrics, IntoRoundRectRadii,
};
