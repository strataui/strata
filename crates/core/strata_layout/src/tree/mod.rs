//! Layout tree node definition and top-level formatting context dispatcher.

mod anchor;
mod boundary;
mod cache;
mod hit_metadata;
mod layout;
mod svg;

#[cfg(test)]
mod tests;

pub use anchor::{solve_anchored_position, AnchorPlacement, PortalAnchorSpec};
pub(crate) use cache::{layout_style_pin_hash, style_uses_viewport_units};
pub use cache::{
    clear_layout_overflow, last_layout_overflow, record_layout_overflow, set_on_layout_overflow,
    IntrinsicCacheCell, LayoutCacheEntry, LayoutDepthGuard, MeasureCacheEntry, MAX_LAYOUT_DEPTH,
};
pub use svg::{
    FillRule, ImageResource, StrokeLineCap, StrokeLineJoin, SvgGradientStop, SvgGradientUnits,
    SvgItem, SvgLinearGradient, SvgSpreadMethod, SvgTextData,
};

use crate::geometry::{LayoutGeometry, Rect};
use crate::typography::{InlineItem, LineBox};
use strata_style::types::{ComputedStyle, Display};

/// Thread-safe type-erased handle to an embedded 3D scene (`Arc<Scene3D>`) carried on a layout node
/// so the 2D CSS compositor can emit `DrawViewport3D` at the exact stacking-context paint order.
#[derive(Clone)]
pub struct ViewportSceneHandle(pub std::sync::Arc<dyn std::any::Any + Send + Sync>);

impl std::fmt::Debug for ViewportSceneHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ViewportSceneHandle")
            .field(&"<scene_3d>")
            .finish()
    }
}

impl PartialEq for ViewportSceneHandle {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Subtree hit-testing bitflags stored on [`LayoutNode::subtree_hit_flags`].
pub const SUBTREE_HAS_TOP_LAYER: u8 = 1 << 0;
pub const SUBTREE_HAS_HOISTED: u8 = 1 << 1;
pub const SUBTREE_HAS_TRANSFORM: u8 = 1 << 2;
pub const SUBTREE_META_VALID: u8 = 1 << 3;
/// Cached summary bit indicating whether any descendant (up to an explicit pixel-height boundary)
/// depends on parent height (`has_height_dependent_descendant`).
pub const SUBTREE_HAS_HEIGHT_DEP_DESCENDANT: u8 = 1 << 4;
/// Bitmask flag indicating this node or any descendant uses viewport-relative units (`vw`/`vh`/`calc`).
pub const SUBTREE_HAS_VIEWPORT_UNITS: u8 = 1 << 5;

/// Precomputed per-node interaction and style-capability bitflags stored on
/// [`LayoutNode::interaction_flags`]. Populated during layout tree construction and style
/// reconciliation so `MouseMove`, hover transitions, cursor resolution, and per-node display-list
/// slot recording run in O(1) without re-tokenizing class strings or scanning stylesheets.
pub const NODE_INTERACTION_FLAGS_VALID: u16 = 1 << 0;
/// Node has visual `:hover` styles (Tailwind `hover:*` or matching stylesheet `:hover` rule).
pub const NODE_HAS_HOVER_EFFECT: u16 = 1 << 1;
/// Node has `:hover` styles that can affect layout geometry (width, height, padding, margin, etc.).
pub const NODE_HOVER_AFFECTS_LAYOUT: u16 = 1 << 2;
/// Node has visual `:active` styles (Tailwind `active:*` or matching stylesheet `:active` rule).
pub const NODE_HAS_ACTIVE_EFFECT: u16 = 1 << 3;
/// Node carries a Tailwind `group` or `group/<name>` marker class.
pub const NODE_HAS_GROUP_MARKER: u16 = 1 << 4;
/// Node or one of its descendants uses `group-hover:*` / `group-active:*` utilities.
pub const NODE_HAS_GROUP_HOVER_DESCENDANT: u16 = 1 << 5;
/// Node has a direct hover boundary listener (`onmouseenter` / `onmouseleave`).
pub const NODE_HAS_HOVER_BOUNDARY_LISTENER: u16 = 1 << 6;
/// Node has a bubbling hover listener (`onmouseover` / `onmouseout`).
pub const NODE_HAS_BUBBLING_HOVER_LISTENER: u16 = 1 << 7;
/// Node has a pointer or mouse move listener (`onmousemove` / `onpointermove`).
pub const NODE_HAS_POINTER_MOVE_LISTENER: u16 = 1 << 8;
/// Node has a click/pointer/wheel/key activation listener.
pub const NODE_HAS_CLICK_LISTENER: u16 = 1 << 9;
/// Node is marked as a portal backdrop (`data-strata-portal-backdrop`).
pub const NODE_IS_PORTAL_BACKDROP: u16 = 1 << 10;
/// Node declares CSS transitions or animations in its computed style.
pub const NODE_HAS_TRANSITION_OR_ANIM: u16 = 1 << 11;
/// Node itself carries Tailwind `group-hover:*` or `group-active:*` utilities.
pub const NODE_SELF_GROUP_HOVER: u16 = 1 << 12;

/// A node participating in the layout tree.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutNode {
    pub style: ComputedStyle,
    pub geometry: LayoutGeometry,
    pub children: Vec<LayoutNode>,
    pub text: Option<String>,
    pub svg_path: Option<String>,
    pub svg_items: Vec<SvgItem>,
    pub image: Option<ImageResource>,
    pub scene_3d: Option<ViewportSceneHandle>,
    pub inline_items: Vec<InlineItem>,
    pub line_boxes: Vec<LineBox>,
    pub layout_cache: LayoutCacheEntry,
    /// Two-slot measurement probe cache used by Flexbox Pass 1 & Pass 2 to skip clean subtrees
    /// in O(1) without clobbering their final Pass-4 child geometry.
    pub measure_cache: [MeasureCacheEntry; 2],
    /// Persistent per-node intrinsic min/max sizing cache cleared only on subtree invalidation.
    pub intrinsic_cache: IntrinsicCacheCell,
    /// Content-box size used the last time this node formatted its descendants.
    pub last_child_layout_content: Option<(f32, f32)>,
    /// True when this node's descendants have been laid out for the current style/tree state and
    /// neither `self` nor any descendant has been invalidated since.
    pub children_layout_clean: bool,
    /// Last preserved box parameters `(x, y, border_w, border_h, resolve_positioned)` formatted by
    /// `layout_children_inner_guarded`, enabling O(1) skip + translate when unchanged.
    pub last_preserved_box: Option<(f32, f32, f32, f32, bool)>,
    /// Cumulative `position: relative` `(dx, dy)` offset already translated onto this node's
    /// geometry so nested positioning passes remain strictly idempotent.
    pub applied_relative_offset: (f32, f32),
    /// Table border grid matrix for collapsed border rendering (CSS 2.1 §17.6.2).
    pub table_grid: Option<crate::table::TableBorderGrid>,
    /// Unique 64-bit entity identifier associating this layout node with its blueprint element.
    pub entity_id: strata_primitives::EntityId,
    /// True when one or more CSS `transition-*` interpolations are currently in-flight on this node.
    pub active_transitions: bool,
    /// DOM `id` or `data-anchor-id` attribute used for live anchor lookup.
    pub element_id: Option<String>,
    /// CSS `anchor-name` (e.g. `--card-menu-trigger`) declared on this element.
    pub anchor_name: Option<String>,
    /// True when this element renders in the root Top Layer (`<Portal>` / `create_portal`),
    /// escaping all ancestor `overflow`, `transform`, `filter`, and stacking-context boundaries.
    pub is_top_layer: bool,
    /// Live anchor positioning specification resolved against post-scroll trigger bounds.
    pub portal_anchor: Option<Box<PortalAnchorSpec>>,
    /// Bitflags summarizing descendants (`SUBTREE_HAS_*`, `SUBTREE_META_VALID`).
    pub subtree_hit_flags: u8,
    /// Precomputed per-node interaction/hover/listener flags (`NODE_*`).
    pub interaction_flags: u16,
    /// Conservative axis-aligned bounding box covering this node and in-flow descendants.
    pub subtree_bounds: Rect,
    /// Expanded border-box width locked during collapse/expand transitions so children avoid 0px squeeze.
    pub transition_layout_width_px: Option<f32>,
    /// Expanded border-box height locked during collapse/expand transitions so children avoid 0px squeeze.
    pub transition_layout_height_px: Option<f32>,
}

impl LayoutNode {
    /// Constructs a leaf layout node with specified computed styles.
    pub fn new(style: ComputedStyle) -> Self {
        Self {
            style,
            geometry: LayoutGeometry::default(),
            children: Vec::new(),
            text: None,
            svg_path: None,
            svg_items: Vec::new(),
            image: None,
            scene_3d: None,
            inline_items: Vec::new(),
            line_boxes: Vec::new(),
            layout_cache: LayoutCacheEntry::invalid(),
            measure_cache: [MeasureCacheEntry::invalid(); 2],
            intrinsic_cache: IntrinsicCacheCell::empty(),
            last_child_layout_content: None,
            children_layout_clean: false,
            last_preserved_box: None,
            applied_relative_offset: (0.0, 0.0),
            table_grid: None,
            entity_id: strata_primitives::EntityId::NONE,
            active_transitions: false,
            element_id: None,
            anchor_name: None,
            is_top_layer: false,
            portal_anchor: None,
            subtree_hit_flags: 0,
            interaction_flags: 0,
            subtree_bounds: Rect::new(0.0, 0.0, 0.0, 0.0),
            transition_layout_width_px: None,
            transition_layout_height_px: None,
        }
    }

    /// Constructs a layout node with child nodes.
    pub fn with_children(style: ComputedStyle, children: Vec<LayoutNode>) -> Self {
        let mut node = Self::new(style);
        node.children = children;
        node
    }

    /// Constructs a text leaf node with computed styles and string content.
    pub fn with_text(style: ComputedStyle, text: String) -> Self {
        let mut node = Self::new(style);
        node.text = Some(text);
        node
    }

    /// Constructs an inline phrasing container with an inline item stream.
    pub fn with_inline_items(style: ComputedStyle, inline_items: Vec<InlineItem>) -> Self {
        let mut node = Self::new(style);
        node.inline_items = inline_items;
        node
    }

    /// Constructs an SVG vector path leaf node with computed styles and path string.
    pub fn with_svg_path(style: ComputedStyle, svg_path: String) -> Self {
        let mut node = Self::new(style);
        node.svg_path = Some(svg_path.clone());
        node.svg_items = vec![SvgItem {
            path_data: svg_path,
            stroke_color: None,
            fill_color: None,
            fill_gradient: None,
            stroke_gradient: None,
            stroke_is_current_color: true,
            fill_is_current_color: false,
            stroke_width: 2.0,
            stroke_linecap: StrokeLineCap::Round,
            stroke_linejoin: StrokeLineJoin::Round,
            stroke_dasharray: Vec::new(),
            fill_rule: FillRule::NonZero,
            view_box: (24.0, 24.0),
            text: None,
        }];
        node
    }

    /// Constructs an SVG layout node with multiple styled vector items and viewBox.
    pub fn with_svg_items(style: ComputedStyle, svg_items: Vec<SvgItem>) -> Self {
        let first_path = svg_items.first().map(|i| i.path_data.clone());
        let mut node = Self::new(style);
        node.svg_path = first_path;
        node.svg_items = svg_items;
        node
    }

    /// Constructs a replaced raster image leaf node with intrinsic dimensions.
    pub fn with_image(style: ComputedStyle, image: ImageResource) -> Self {
        let mut node = Self::new(style);
        node.image = Some(image);
        node
    }

    /// Returns `true` if this node or any of its descendants currently has an active CSS transition (O(1) call stack).
    pub fn has_active_transitions(&self) -> bool {
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            if node.active_transitions {
                return true;
            }
            for child in &node.children {
                stack.push(child);
            }
        }
        false
    }

    /// Inner content-box width override used during collapse/expand transitions so children
    /// keep their expanded layout width without squeezing to zero mid-animation.
    #[inline]
    pub fn transition_content_width(&self) -> Option<f32> {
        let inset_h = self.style.padding.left
            + self.style.padding.right
            + self.style.border_width.left
            + self.style.border_width.right;
        self.transition_layout_width_px
            .map(|w| (w - inset_h).max(0.0))
    }

    /// Inner content-box height override used during collapse/expand transitions.
    #[inline]
    pub fn transition_content_height(&self) -> Option<f32> {
        let inset_v = self.style.padding.top
            + self.style.padding.bottom
            + self.style.border_width.top
            + self.style.border_width.bottom;
        self.transition_layout_height_px
            .map(|h| (h - inset_v).max(0.0))
    }

    /// Attaches a 3D viewport scene handle to this layout node.
    pub fn with_scene_3d(mut self, handle: ViewportSceneHandle) -> Self {
        self.scene_3d = Some(handle);
        self
    }

    /// Mutably sets or clears the 3D viewport scene handle on this layout node.
    pub fn set_scene_3d(&mut self, handle: Option<ViewportSceneHandle>) {
        self.scene_3d = handle;
    }

    /// Sets the EntityId on this layout node.
    pub fn with_entity_id(mut self, entity_id: strata_primitives::EntityId) -> Self {
        self.entity_id = entity_id;
        self
    }

    /// Mutably assigns the EntityId on this layout node.
    pub fn set_entity_id(&mut self, entity_id: strata_primitives::EntityId) {
        self.entity_id = entity_id;
    }

    /// Iteratively locates a layout node by its EntityId (O(1) call stack).
    pub fn find_by_entity_id(&self, target_id: strata_primitives::EntityId) -> Option<&LayoutNode> {
        if !target_id.is_valid() {
            return None;
        }
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            if node.entity_id == target_id {
                return Some(node);
            }
            for child in node.children.iter().rev() {
                stack.push(child);
            }
        }
        None
    }

    /// Iteratively locates a mutable layout node by its EntityId (O(1) call stack).
    pub fn find_by_entity_id_mut(
        &mut self,
        target_id: strata_primitives::EntityId,
    ) -> Option<&mut LayoutNode> {
        if !target_id.is_valid() {
            return None;
        }
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            if node.entity_id == target_id {
                return Some(node);
            }
            for child in node.children.iter_mut().rev() {
                stack.push(child);
            }
        }
        None
    }

    /// Appends a child layout node.
    pub fn add_child(&mut self, child: LayoutNode) {
        self.children.push(child);
    }

    /// Evaluates if this layout node establishes an atomic CSS stacking context within `parent_display`.
    #[inline]
    pub fn establishes_stacking_context_in(
        &self,
        parent_display: Option<Display>,
        is_root: bool,
    ) -> bool {
        self.style
            .establishes_stacking_context_in(parent_display, is_root)
    }

    /// Translates this node's geometry and all descendants by (dx, dy) using an iterative heap stack (O(1) call stack).
    pub fn translate(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }

        let mut stack: Vec<&mut LayoutNode> = vec![self];
        while let Some(node) = stack.pop() {
            node.geometry.translate(dx, dy);
            node.subtree_bounds.x += dx;
            node.subtree_bounds.y += dy;
            node.layout_cache.origin_x += dx;
            node.layout_cache.origin_y += dy;
            if let Some(ref mut pb) = node.last_preserved_box {
                pb.0 += dx;
                pb.1 += dy;
            }
            for line in &mut node.line_boxes {
                line.bounds.x += dx;
                line.bounds.y += dy;
                for frag in &mut line.text_fragments {
                    frag.bounds.x += dx;
                    frag.bounds.y += dy;
                    frag.baseline_y += dy;
                }
                for atomic in &mut line.atomic_fragments {
                    atomic.bounds.x += dx;
                    atomic.bounds.y += dy;
                }
            }
            if let Some(ref mut grid) = node.table_grid {
                grid.translate(dx, dy);
            }
            for child in &mut node.children {
                stack.push(child);
            }
        }
    }

    /// Translates descendants of a scroll container by `(dx, dy)` while honoring CSS containing-block
    /// escape semantics:
    /// - `Position::Fixed` subtrees do not scroll unless an ancestor at or inside the scroll container
    ///   established a fixed containing block (`transform`, `filter`, `backdrop-filter`).
    /// - `Position::Absolute` subtrees do not scroll unless an ancestor at or inside the scroll container
    ///   established an absolute containing block (`position != Static` or fixed CB).
    pub fn translate_scrolled(
        &mut self,
        dx: f32,
        dy: f32,
        parent_is_abs_cb: bool,
        parent_is_fixed_cb: bool,
    ) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }

        let mut stack: Vec<(&mut LayoutNode, bool, bool)> =
            vec![(self, parent_is_abs_cb, parent_is_fixed_cb)];
        while let Some((node, abs_cb_inside, fixed_cb_inside)) = stack.pop() {
            if node.is_top_layer {
                continue;
            }
            match node.style.position {
                strata_style::types::Position::Fixed if !fixed_cb_inside => {
                    continue;
                }
                strata_style::types::Position::Absolute if !abs_cb_inside => {
                    continue;
                }
                _ => {}
            }

            node.geometry.translate(dx, dy);
            node.subtree_bounds.x += dx;
            node.subtree_bounds.y += dy;
            node.layout_cache.origin_x += dx;
            node.layout_cache.origin_y += dy;
            if let Some(ref mut pb) = node.last_preserved_box {
                pb.0 += dx;
                pb.1 += dy;
            }
            for line in &mut node.line_boxes {
                line.bounds.x += dx;
                line.bounds.y += dy;
                for frag in &mut line.text_fragments {
                    frag.bounds.x += dx;
                    frag.bounds.y += dy;
                    frag.baseline_y += dy;
                }
                for atomic in &mut line.atomic_fragments {
                    atomic.bounds.x += dx;
                    atomic.bounds.y += dy;
                }
            }
            if let Some(ref mut grid) = node.table_grid {
                grid.translate(dx, dy);
            }

            let child_fixed_cb = fixed_cb_inside || node.style.establishes_fixed_containing_block();
            let child_abs_cb = abs_cb_inside
                || node.style.position != strata_style::types::Position::Static
                || child_fixed_cb;

            for child in &mut node.children {
                stack.push((child, child_abs_cb, child_fixed_cb));
            }
        }
    }
}

#[inline(never)]
fn drop_layout_children_iterative(mut stack: Vec<LayoutNode>) {
    while let Some(mut node) = stack.pop() {
        if !node.children.is_empty() {
            let grandchildren = std::mem::take(&mut node.children);
            stack.extend(grandchildren);
        }
    }
}

impl Drop for LayoutNode {
    fn drop(&mut self) {
        if self.children.is_empty() {
            return;
        }
        // Drain descendants iteratively onto a heap stack to prevent recursion stack overflow
        // during deallocation of deeply nested trees (e.g. 10,000+ levels).
        let stack = std::mem::take(&mut self.children);
        drop_layout_children_iterative(stack);
    }
}
