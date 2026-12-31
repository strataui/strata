#[cfg(doc)]
use super::{Compositor, DisplayList};
use strata_layout::{LayoutNode, Rect};
use strata_style::types::{BorderRadius, Color};

/// Precomputed scrollbar thumb overlay bound to a specific scroll container [`LayoutNode`]
/// so [`Compositor`] emits it inline inside that container's stacking context and clip bounds.
#[derive(Debug, Clone, Copy)]
pub struct ScrollbarOverlay {
    /// Pointer identity (`node as *const LayoutNode as usize`) of the owning scroll container.
    pub node_ptr: usize,
    /// Clip bounds in the owning container's coordinate space.
    pub clip_bounds: Rect,
    /// Clip corner radius.
    pub clip_radius: BorderRadius,
    /// Thumb rectangle in the owning container's coordinate space.
    pub thumb_bounds: Rect,
    /// Thumb fill color (including hover/active alpha).
    pub color: Color,
    /// Thumb corner radius.
    pub thumb_radius: BorderRadius,
}

pub(super) struct SlotRecorder<'a> {
    pub(super) isolated: &'a mut Vec<IsolatedPaintSlot>,
    pub(super) scroll: &'a mut Vec<ScrollPaintSlot>,
    pub(super) canvas2d: &'a mut Vec<Canvas2DPaintSlot>,
    pub(super) nodes: &'a mut Vec<NodePaintSlot>,
}

/// Command range and paint context recorded for a single hoverable, active-styled, transitionable,
/// or paint-contained node during display-list compilation so hover and transition-colors updates
/// can patch only the affected 1–2 node slices in place (< 50 us) without recompiling a full
/// `<Portal>` or document display list.
#[derive(Debug, Clone)]
pub struct NodePaintSlot {
    /// `EntityId` of the recorded layout node.
    pub entity_id: strata_primitives::EntityId,
    /// Inclusive start index into `DisplayList::commands`.
    pub start: usize,
    /// Exclusive end index into `DisplayList::commands`.
    pub end: usize,
    /// True when the slot covers a stacking context (`paint_stacking_context_inner`),
    /// false when it covers a normal-flow `paint_node_content_inner` subtree.
    pub is_stacking_context: bool,
    pub(crate) cull: Option<Rect>,
    pub(crate) root_cull: Option<Rect>,
    pub(crate) inherited_steps: Vec<ClipScrollStep>,
    pub skip_hoisted: bool,
    pub(crate) depth: usize,
}

impl NodePaintSlot {
    /// Returns the spatial cull rect captured when this slot was recorded, if any.
    #[inline]
    pub fn cull(&self) -> Option<Rect> {
        self.cull
    }
}

/// Recorded command index and paint callback handle for a callback-driven `<Canvas2D>` element
/// emitted into a [`DisplayList`], enabling lightweight in-place re-rasterization without DOM
/// reconciliation or flex layout recalculation.
#[derive(Debug, Clone)]
pub struct Canvas2DPaintSlot {
    /// Exact index of the `DrawCommand::DrawCanvas2D` entry in `DisplayList::commands`.
    pub cmd_idx: usize,
    /// `EntityId` of the `<canvas>` layout node.
    pub entity_id: strata_primitives::EntityId,
    /// Resolved post-layout bounds of the canvas drawing area.
    pub bounds: Rect,
    /// Thread-safe drop-guard handle referencing the UI-thread paint closure.
    pub callback: std::sync::Arc<crate::canvas2d::Canvas2DPaintCallback>,
    /// Cascaded CSS custom properties resolved on the `<canvas>` node during layout.
    pub css_vars: Vec<(String, String)>,
}

/// Command range and inherited paint context recorded for a single isolated stacking context
/// (such as a `position: fixed` HUD overlay) during a full document display-list compile.
#[derive(Debug, Clone)]
pub struct IsolatedPaintSlot {
    /// `EntityId` of the isolated stacking context root node.
    pub entity_id: strata_primitives::EntityId,
    /// Inclusive start index into `DisplayList::commands`.
    pub start: usize,
    /// Exclusive end index into `DisplayList::commands`.
    pub end: usize,
    pub(crate) cull: Option<Rect>,
    pub(crate) root_cull: Option<Rect>,
    pub(crate) inherited_steps: Vec<ClipScrollStep>,
    pub(crate) depth: usize,
}

/// Command range and cull context recorded for a single Top-Layer `<Portal>` root
/// during display-list compilation so portal-local hover and transition updates can splice
/// ONLY that portal's draw commands without recompiling the document or 3D viewports.
#[derive(Debug, Clone)]
pub struct PortalPaintSlot {
    /// `EntityId` of the Top-Layer portal root node.
    pub entity_id: strata_primitives::EntityId,
    /// Inclusive start index into `DisplayList::commands`.
    pub start: usize,
    /// Exclusive end index into `DisplayList::commands`.
    pub end: usize,
    pub(crate) cull: Option<Rect>,
}

/// Command range and inherited paint context recorded for a scrollable container during a full
/// document display-list compile so scroll ticks can splice ONLY that container's commands.
#[derive(Debug, Clone)]
pub struct ScrollPaintSlot {
    /// `EntityId` of the scrollable container node.
    pub entity_id: strata_primitives::EntityId,
    /// Inclusive start index of the container's content slice in `DisplayList::commands`.
    pub start: usize,
    /// Exclusive end index of the container's content slice in `DisplayList::commands`.
    pub end: usize,
    /// Index of the container's scrollbar thumb `DrawRoundedRect` command when hoisted outside
    /// `[start..end)` into Layer 6 (`HoistedKind::Scrollbar`).
    pub thumb_cmd_idx: Option<usize>,
    /// Clip rectangle of the container's scrollable interior (`padding_box`).
    pub clip_bounds: Rect,
    /// Border radius applied to the container's overflow clip.
    pub clip_radius: BorderRadius,
    /// True when the slot covers a full stacking context (`paint_stacking_context_inner`),
    /// false when it covers a normal-flow `paint_node_content_inner` subtree.
    pub is_stacking_context: bool,
    pub(crate) cull: Option<Rect>,
    pub(crate) root_cull: Option<Rect>,
    pub(crate) inherited_steps: Vec<ClipScrollStep>,
    pub skip_hoisted: bool,
    pub(crate) depth: usize,
}

/// Pixel-exact scroll blit hint passed from the runtime to software/Cairo overlay presenters so
/// vertical scrolls can shift intact interior pixels in-place and rasterize only the newly
/// exposed edge strip and scrollbar thumb region.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollBlitHint {
    /// Clipped interior rectangle of the scrolled container in overlay pixel coordinates.
    pub clip_bounds: Rect,
    /// Border radius of the scroll container's overflow clip.
    pub clip_radius: BorderRadius,
    /// Pixel shift applied to content along X (positive moves pixels right).
    pub dx_px: i32,
    /// Pixel shift applied to content along Y (negative moves pixels up when scrolling down).
    pub dy_px: i32,
    /// Previous scrollbar thumb rect before this scroll step, if any.
    pub old_thumb_bounds: Option<Rect>,
    /// Updated scrollbar thumb rect after this scroll step, if any.
    pub new_thumb_bounds: Option<Rect>,
    /// True when the container paints a solid opaque background fill covering `clip_bounds`.
    pub opaque_background: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ClipScrollStep {
    pub(super) clip: Option<(Rect, BorderRadius)>,
    pub(super) scroll_offset: (f32, f32),
    pub(super) is_abs_cb: bool,
    pub(super) is_fixed_cb: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HoistedKind {
    StackingContext,
    PositionedNode,
    Scrollbar,
}

pub(super) struct HoistedParticipant<'a> {
    pub(super) node: &'a LayoutNode,
    pub(super) kind: HoistedKind,
    pub(super) steps: Vec<ClipScrollStep>,
    pub(super) under_node_slot: bool,
}
