//! CSS 2.1 Appendix E 7-Layer Stacking Context Compositor & Display List Generator.

mod command;
mod damage;
mod display_list;
mod entry;
mod hoisting;
mod paint;
mod slots;
mod stacking;

#[cfg(test)]
mod tests;

pub use command::{
    compute_object_fit_rect, draw_text_paint_size, effective_draw_text_line_height,
    layout_draw_text_lines, DrawCommand,
};
pub use damage::DamageTracker;
pub use display_list::DisplayList;
pub use slots::{
    Canvas2DPaintSlot, IsolatedPaintSlot, NodePaintSlot, PortalPaintSlot, ScrollBlitHint,
    ScrollPaintSlot, ScrollbarOverlay,
};
pub(crate) use slots::ClipScrollStep;

/// Compiles a `LayoutNode` tree into a `DisplayList` following CSS 2.1 Appendix E.
pub struct Compositor;
