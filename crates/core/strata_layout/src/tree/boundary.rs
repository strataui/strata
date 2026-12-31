//! Layout containment boundaries, isolated relayout, invalidation, and scroll metrics.

use super::{LayoutDepthGuard, LayoutNode, SUBTREE_META_VALID};
use crate::geometry::Rect;

#[inline]
fn is_definite_boundary_dim(dim: strata_style::types::Dimension, parent_def: bool) -> bool {
    use strata_style::types::Dimension;
    match dim {
        Dimension::Px(_)
        | Dimension::Vw(_)
        | Dimension::Vh(_)
        | Dimension::Rem(_)
        | Dimension::Em(_) => true,
        Dimension::Percent(_) | Dimension::Calc(_) => parent_def,
        Dimension::Auto
        | Dimension::MinContent
        | Dimension::MaxContent
        | Dimension::FitContent(_) => false,
    }
}

fn is_size_invariant_width_definite(
    curr: &LayoutNode,
    child: &LayoutNode,
    parent_w_def: bool,
    in_flow: bool,
    self_clips_any: bool,
) -> bool {
    use strata_style::types::{AlignItems, AlignSelf, Dimension, Display, FlexDirection, Position};
    let pos = child.style.position;
    if is_definite_boundary_dim(child.style.width, parent_w_def) {
        true
    } else if pos == Position::Fixed
        && !matches!(child.style.insets.left, Dimension::Auto)
        && !matches!(child.style.insets.right, Dimension::Auto)
    {
        true
    } else if pos == Position::Absolute
        && parent_w_def
        && !matches!(child.style.insets.left, Dimension::Auto)
        && !matches!(child.style.insets.right, Dimension::Auto)
    {
        true
    } else if in_flow && parent_w_def && child.style.width == Dimension::Auto {
        let block_fill = curr.style.display == Display::Block
            && matches!(
                child.style.display,
                Display::Block | Display::Flex | Display::Grid | Display::Table
            );
        let flex_col_stretch = matches!(curr.style.display, Display::Flex | Display::InlineFlex)
            && matches!(
                curr.style.flex_direction,
                FlexDirection::Column | FlexDirection::ColumnReverse
            )
            && (child.style.align_self == AlignSelf::Stretch
                || (child.style.align_self == AlignSelf::Auto
                    && curr.style.align_items == AlignItems::Stretch))
            && (self_clips_any || matches!(child.style.min_width, Dimension::Px(v) if v <= 0.0));
        let flex_row_grow = matches!(curr.style.display, Display::Flex | Display::InlineFlex)
            && matches!(
                curr.style.flex_direction,
                FlexDirection::Row | FlexDirection::RowReverse
            )
            && child.style.flex_grow > 0.0
            && is_definite_boundary_dim(child.style.flex_basis, parent_w_def)
            && (self_clips_any || matches!(child.style.min_width, Dimension::Px(v) if v <= 0.0));
        block_fill || flex_col_stretch || flex_row_grow
    } else {
        false
    }
}

fn is_size_invariant_height_definite(
    curr: &LayoutNode,
    child: &LayoutNode,
    parent_h_def: bool,
    in_flow: bool,
    self_clips_any: bool,
) -> bool {
    use strata_style::types::{AlignItems, AlignSelf, Dimension, Display, FlexDirection, Position};
    let pos = child.style.position;
    if is_definite_boundary_dim(child.style.height, parent_h_def) {
        true
    } else if pos == Position::Fixed
        && !matches!(child.style.insets.top, Dimension::Auto)
        && !matches!(child.style.insets.bottom, Dimension::Auto)
    {
        true
    } else if pos == Position::Absolute
        && parent_h_def
        && !matches!(child.style.insets.top, Dimension::Auto)
        && !matches!(child.style.insets.bottom, Dimension::Auto)
    {
        true
    } else if in_flow && parent_h_def && child.style.height == Dimension::Auto {
        let flex_row_stretch = matches!(curr.style.display, Display::Flex | Display::InlineFlex)
            && matches!(
                curr.style.flex_direction,
                FlexDirection::Row | FlexDirection::RowReverse
            )
            && (child.style.align_self == AlignSelf::Stretch
                || (child.style.align_self == AlignSelf::Auto
                    && curr.style.align_items == AlignItems::Stretch))
            && (self_clips_any || matches!(child.style.min_height, Dimension::Px(v) if v <= 0.0));
        let flex_col_grow = matches!(curr.style.display, Display::Flex | Display::InlineFlex)
            && matches!(
                curr.style.flex_direction,
                FlexDirection::Column | FlexDirection::ColumnReverse
            )
            && child.style.flex_grow > 0.0
            && is_definite_boundary_dim(child.style.flex_basis, parent_h_def)
            && (self_clips_any || matches!(child.style.min_height, Dimension::Px(v) if v <= 0.0));
        flex_row_stretch || flex_col_grow
    } else {
        false
    }
}

impl LayoutNode {
    /// Invalidates all layout, measurement, intrinsic sizing, and hit-metadata caches strictly on
    /// this node without disturbing clean child subtrees.
    #[inline]
    pub fn invalidate_self_caches(&mut self) {
        self.layout_cache.is_valid = false;
        self.measure_cache[0].is_valid = false;
        self.measure_cache[1].is_valid = false;
        self.intrinsic_cache.clear();
        self.last_child_layout_content = None;
        self.children_layout_clean = false;
        self.last_preserved_box = None;
        self.subtree_hit_flags &= !SUBTREE_META_VALID;
    }

    /// Invalidates layout cache on this node and all descendants using an iterative heap stack.
    pub fn invalidate_cache(&mut self) {
        let mut stack: Vec<&mut LayoutNode> = vec![self];
        while let Some(node) = stack.pop() {
            node.invalidate_self_caches();
            for child in &mut node.children {
                stack.push(child);
            }
        }
    }

    /// Returns true if this node forms an isolated layout boundary (W3C CSS Containment Level 2 §3.1).
    ///
    /// An element is a layout boundary if internal descendant changes can never affect
    /// the layout of ancestor or sibling elements outside this boundary:
    /// 1. Explicit CSS `contain: strict` or `contain: content`
    /// 2. Explicit CSS `contain: layout` combined with `contain: size` or definite pixel dimensions
    /// 3. CSS `content-visibility: auto` or `hidden` with definite pixel dimensions
    /// 4. Out-of-flow `position: fixed` boxes with definite pixel dimensions
    /// 5. Out-of-flow `position: absolute` boxes with clipping and definite pixel dimensions
    pub fn is_layout_boundary(&self) -> bool {
        // 1. Explicit contain: strict or contain: content
        if self.style.contain == strata_style::types::Containment::STRICT
            || self.style.contain == strata_style::types::Containment::CONTENT
        {
            return true;
        }

        // 2. Explicit contain: layout with contain: size
        if self.style.contain.layout && self.style.contain.size {
            return true;
        }

        // 3. Explicit contain: layout with definite width and height
        if self.style.contain.layout && self.has_definite_dimensions() {
            return true;
        }

        // 4. Content-visibility containment with definite dimensions
        if self.style.content_visibility != strata_style::types::ContentVisibility::Visible
            && self.has_definite_dimensions()
        {
            return true;
        }

        // 5. Out-of-flow `position: fixed` boxes with definite dimensions cannot affect
        // ancestor or sibling geometry or scroll bounds even when overflow is visible.
        if self.style.position == strata_style::types::Position::Fixed
            && self.has_definite_dimensions()
        {
            return true;
        }

        // 6. Out-of-flow `position: absolute` boxes with clipping and definite dimensions
        if self.style.position == strata_style::types::Position::Absolute
            && self.has_definite_dimensions()
            && self.style.overflow_x != strata_style::types::Overflow::Visible
            && self.style.overflow_y != strata_style::types::Overflow::Visible
        {
            return true;
        }

        false
    }

    /// Checks if both width and height are definite non-auto pixel dimensions.
    #[inline]
    pub fn has_definite_dimensions(&self) -> bool {
        matches!(self.style.width, strata_style::types::Dimension::Px(_))
            && matches!(self.style.height, strata_style::types::Dimension::Px(_))
    }

    /// Returns true if this node can be relaid out in isolation without running a full root
    /// layout pass.
    ///
    /// Includes all [`Self::is_layout_boundary`] containers plus any visible non-top-layer
    /// `position: fixed` overlay (even with shrink-to-fit `auto` dimensions), since fixed
    /// overlays are completely out of normal flow and excluded from ancestor scroll bounds.
    #[inline]
    pub fn is_isolated_relayout_root(&self) -> bool {
        if self.style.display == strata_style::types::Display::None {
            return false;
        }
        self.is_layout_boundary()
            || (self.style.position == strata_style::types::Position::Fixed && !self.is_top_layer)
    }

    /// Recursively searches for the nearest ancestor layout boundary containing the given index path.
    /// Returns the prefix of `path` that terminates at the nearest layout boundary container.
    pub fn find_layout_boundary_path<'a>(&self, path: &'a [usize]) -> Option<&'a [usize]> {
        let mut best_boundary_len = if self.is_layout_boundary() {
            Some(0)
        } else {
            None
        };

        let mut curr = self;
        for (i, &child_idx) in path.iter().enumerate() {
            if child_idx >= curr.children.len() {
                break;
            }
            curr = &curr.children[child_idx];
            if curr.is_layout_boundary() {
                best_boundary_len = Some(i + 1);
            }
        }

        best_boundary_len.map(|len| &path[..len])
    }

    /// Searches along `path` for the nearest non-root isolated relayout boundary
    /// ([`Self::is_isolated_relayout_root`]) containing `path`.
    pub fn find_isolated_relayout_boundary_path<'a>(
        &self,
        path: &'a [usize],
    ) -> Option<&'a [usize]> {
        let mut best_boundary_len = None;
        let mut curr = self;
        for (i, &child_idx) in path.iter().enumerate() {
            if child_idx >= curr.children.len() {
                break;
            }
            curr = &curr.children[child_idx];
            if curr.is_isolated_relayout_root() {
                best_boundary_len = Some(i + 1);
            }
        }
        best_boundary_len.map(|len| &path[..len])
    }

    /// Searches along `path` for the nearest non-root size-invariant layout boundary whose outer
    /// border box cannot change when descendants inside it mutate (R5 dirty-subtree layout).
    ///
    /// Includes all [`Self::is_isolated_relayout_root`] nodes plus clipped/scrollable in-flow
    /// containers (`overflow_x != Visible && overflow_y != Visible`, or `overflow_y != Visible`
    /// inside an x-clipping ancestor) whose width and height are strictly determined by definite
    /// styles or definite ancestor bounds (e.g. `flex-1 min-h-0 overflow-y-auto`, fixed-width
    /// sidebars, docked panes, and bounded modal bodies).
    pub fn find_size_invariant_layout_boundary_path<'a>(
        &self,
        path: &'a [usize],
    ) -> Option<&'a [usize]> {
        use strata_style::types::{Display, Float, Overflow, Position};

        let mut best_boundary_len = None;
        let mut curr = self;
        let mut parent_w_def = self.geometry.border_box.width > 0.0;
        let mut parent_h_def = self.geometry.border_box.height > 0.0;
        let mut anc_scrolls_x = matches!(self.style.overflow_x, Overflow::Auto | Overflow::Scroll);
        let mut anc_scrolls_y = matches!(self.style.overflow_y, Overflow::Auto | Overflow::Scroll);

        for (i, &child_idx) in path.iter().enumerate() {
            let Some(child) = curr.children.get(child_idx) else {
                break;
            };
            if child.style.display == Display::None {
                break;
            }
            let pos = child.style.position;
            let in_flow = matches!(pos, Position::Static | Position::Relative | Position::Sticky)
                && child.style.float == Float::None;

            let self_clips_x = child.style.overflow_x != Overflow::Visible;
            let self_clips_y = child.style.overflow_y != Overflow::Visible;
            let self_clips_any = self_clips_x || self_clips_y;

            let child_w_def =
                is_size_invariant_width_definite(curr, child, parent_w_def, in_flow, self_clips_any);
            let child_h_def =
                is_size_invariant_height_definite(curr, child, parent_h_def, in_flow, self_clips_any);

            let isolated_overflow = (self_clips_x && self_clips_y)
                || (self_clips_y && !anc_scrolls_x)
                || (self_clips_x && !anc_scrolls_y);

            let is_size_invariant = !child.is_top_layer
                && (child.is_isolated_relayout_root()
                    || (child_w_def
                        && child_h_def
                        && isolated_overflow
                        && child.geometry.border_box.width > 0.0
                        && child.geometry.border_box.height > 0.0
                        && child.style.aspect_ratio.is_none()
                        && child.transition_layout_width_px.is_none()
                        && child.transition_layout_height_px.is_none()));

            if is_size_invariant {
                best_boundary_len = Some(i + 1);
            }

            curr = child;
            parent_w_def = child_w_def;
            parent_h_def = child_h_def;
            anc_scrolls_x = match child.style.overflow_x {
                Overflow::Auto | Overflow::Scroll => true,
                Overflow::Hidden => false,
                Overflow::Visible => anc_scrolls_x,
            };
            anc_scrolls_y = match child.style.overflow_y {
                Overflow::Auto | Overflow::Scroll => true,
                Overflow::Hidden => false,
                Overflow::Visible => anc_scrolls_y,
            };
        }

        best_boundary_len.map(|len| &path[..len])
    }

    /// Returns `true` when `boundary_path` itself terminates at a valid size-invariant layout
    /// boundary (either [`Self::is_isolated_relayout_root`] or a clipped/scrollable container
    /// whose outer dimensions are fixed by definite styles / ancestors).
    pub fn is_size_invariant_boundary_at_path(&self, boundary_path: &[usize]) -> bool {
        !boundary_path.is_empty()
            && self.find_size_invariant_layout_boundary_path(boundary_path) == Some(boundary_path)
    }

    /// Invalidates self caches strictly from `boundary_path` down to `descendant_path`,
    /// preserving layout caches on the root and all ancestors above `boundary_path`.
    pub fn invalidate_ancestors_within(
        &mut self,
        boundary_path: &[usize],
        descendant_path: &[usize],
    ) -> bool {
        if boundary_path.is_empty() || !descendant_path.starts_with(boundary_path) {
            return false;
        }
        let mut curr = self;
        for &idx in boundary_path {
            if idx >= curr.children.len() {
                return false;
            }
            curr = &mut curr.children[idx];
        }
        curr.invalidate_self_caches();
        curr.inline_items.clear();
        curr.line_boxes.clear();
        for &idx in &descendant_path[boundary_path.len()..] {
            if idx >= curr.children.len() {
                break;
            }
            curr = &mut curr.children[idx];
            curr.invalidate_self_caches();
            curr.inline_items.clear();
            curr.line_boxes.clear();
        }
        true
    }

    /// Recomputes layout strictly for the isolated boundary at `boundary_path` without
    /// invalidating or traversing root/sibling layout subtrees.
    ///
    /// For `position: fixed` overlays, solves the out-of-flow box directly against its
    /// fixed containing block (`initial_viewport` or nearest `transform`/`filter` ancestor)
    /// and resolves any nested positioned descendants. For containment boundaries, relayouts
    /// children within the boundary's existing border box.
    ///
    /// Returns `true` when the isolated relayout succeeded, or `false` when the caller
    /// should fall back to a full root `compute_layout` pass.
    pub fn recompute_isolated_boundary_at_path(
        &mut self,
        boundary_path: &[usize],
        viewport_width: f32,
        viewport_height: f32,
    ) -> bool {
        use strata_style::types::{Dimension, Display, Position};

        if boundary_path.is_empty() || viewport_width <= 0.0 || viewport_height <= 0.0 {
            return false;
        }

        let initial_viewport = Rect::new(0.0, 0.0, viewport_width, viewport_height);
        let mut fixed_vp = initial_viewport;
        let mut abs_cb = self.geometry.padding_box;
        let mut parent_display = self.style.display;

        // Walk ancestors immutably to validate path and compute containing blocks.
        {
            let mut curr = &*self;
            if curr.style.display == Display::None {
                return false;
            }
            if curr.style.establishes_fixed_containing_block() {
                fixed_vp = curr.geometry.padding_box;
            }
            for &idx in &boundary_path[..boundary_path.len() - 1] {
                if idx >= curr.children.len() {
                    return false;
                }
                curr = &curr.children[idx];
                if curr.style.display == Display::None {
                    return false;
                }
                parent_display = curr.style.display;
                let establishes_fixed = curr.style.establishes_fixed_containing_block();
                if establishes_fixed {
                    fixed_vp = curr.geometry.padding_box;
                }
                if curr.style.position != Position::Static || establishes_fixed {
                    abs_cb = curr.geometry.padding_box;
                }
            }
            let last_idx = boundary_path[boundary_path.len() - 1];
            let Some(target) = curr.children.get(last_idx) else {
                return false;
            };
            if !target.is_isolated_relayout_root()
                && !self.is_size_invariant_boundary_at_path(boundary_path)
            {
                return false;
            }
            if target.style.position == Position::Fixed
                && matches!(parent_display, Display::Flex | Display::InlineFlex)
            {
                let h_auto = matches!(target.style.insets.left, Dimension::Auto)
                    && matches!(target.style.insets.right, Dimension::Auto);
                let v_auto = matches!(target.style.insets.top, Dimension::Auto)
                    && matches!(target.style.insets.bottom, Dimension::Auto);
                if h_auto || v_auto {
                    // Static-position fixed children inside flex containers depend on
                    // `apply_flex_static_positions(parent)`; fall back to full layout.
                    return false;
                }
            }
        }

        let _vp_guard = crate::box_model::push_layout_viewport(viewport_width, viewport_height);

        // Navigate mutably to the isolated boundary and relayout strictly within it.
        {
            let mut curr = &mut *self;
            for &idx in boundary_path {
                curr = &mut curr.children[idx];
            }
            let guard = LayoutDepthGuard::root();
            if curr.style.position == Position::Fixed {
                let effective_fixed_vp = if curr.is_top_layer {
                    initial_viewport
                } else {
                    fixed_vp
                };
                crate::positioning::solve_out_of_flow_box_guarded(
                    curr,
                    effective_fixed_vp,
                    effective_fixed_vp,
                    true,
                    guard,
                );
                if !curr.children.is_empty() {
                    let child_vp = if curr.style.establishes_fixed_containing_block() {
                        curr.geometry.padding_box
                    } else {
                        effective_fixed_vp
                    };
                    let child_cb = crate::positioning::ContainingBlock {
                        padding_box: curr.geometry.padding_box,
                        viewport: child_vp,
                        initial_viewport,
                        scroll_offset: (0.0, 0.0),
                    };
                    crate::positioning::solve_positioning_children_guarded(curr, child_cb, guard);
                }
            } else {
                curr.layout_children();
                if !curr.children.is_empty() {
                    let establishes_fixed = curr.style.establishes_fixed_containing_block();
                    let child_vp = if establishes_fixed {
                        curr.geometry.padding_box
                    } else {
                        fixed_vp
                    };
                    let child_cb = crate::positioning::ContainingBlock {
                        padding_box: if curr.style.position != Position::Static || establishes_fixed
                        {
                            curr.geometry.padding_box
                        } else {
                            abs_cb
                        },
                        viewport: child_vp,
                        initial_viewport,
                        scroll_offset: (0.0, 0.0),
                    };
                    crate::positioning::solve_positioning_children_guarded(curr, child_cb, guard);
                }
            }
            curr.subtree_hit_flags &= !SUBTREE_META_VALID;
        }

        // Invalidate ONLY hit-metadata validity bit along the O(depth) ancestor chain so
        // `refresh_subtree_hit_metadata` updates ancestor flags/bounds while skipping every
        // clean sibling subtree in O(1) and keeping all ancestor `layout_cache` entries valid.
        self.subtree_hit_flags &= !SUBTREE_META_VALID;
        let mut anc = &mut *self;
        for &idx in &boundary_path[..boundary_path.len() - 1] {
            anc = &mut anc.children[idx];
            anc.subtree_hit_flags &= !SUBTREE_META_VALID;
        }
        self.refresh_subtree_hit_metadata();
        true
    }

    /// Recomputes layout for the subtree rooted at `path` within its containing layout boundary.
    ///
    /// If an ancestor layout boundary exists along `path`, layout is recomputed ONLY for that
    /// boundary container and its descendants, guaranteeing zero re-layouts on the rest of the tree.
    /// Returns `true` if a layout boundary was found and laid out locally, or `false` if root
    /// layout recomputation is required.
    pub fn compute_subgrid_or_boundary_layout(&mut self, path: &[usize]) -> bool {
        let _vp_guard = crate::box_model::push_layout_viewport_if_unset(
            self.geometry.border_box.width,
            self.geometry.border_box.height,
        );
        let boundary_len = match self.find_layout_boundary_path(path) {
            Some(subpath) => subpath.len(),
            None => return false,
        };

        if boundary_len == 0 {
            // Root itself is the layout boundary
            self.layout_children();
            return true;
        }

        // Navigate to the boundary node mutably
        let mut curr = self;
        for &idx in &path[..boundary_len] {
            if idx >= curr.children.len() {
                return false;
            }
            curr = &mut curr.children[idx];
        }

        // Recompute layout strictly within the isolated boundary
        curr.layout_children();
        true
    }

    /// Invalidates layout cache only for nodes along `path` under the nearest layout boundary.
    pub fn invalidate_layout_boundary(&mut self, path: &[usize]) -> bool {
        let boundary_len = match self.find_layout_boundary_path(path) {
            Some(subpath) => subpath.len(),
            None => {
                self.invalidate_cache();
                return false;
            }
        };

        let mut curr = self;
        for &idx in &path[..boundary_len] {
            if idx >= curr.children.len() {
                return false;
            }
            curr = &mut curr.children[idx];
        }

        curr.invalidate_cache();
        true
    }

    /// Iteratively calculates the index path to the layout node with matching EntityId (`O(1)` call stack).
    pub fn find_path_by_entity_id(
        &self,
        target_id: strata_primitives::EntityId,
    ) -> Option<Vec<usize>> {
        if !target_id.is_valid() {
            return None;
        }
        if self.entity_id == target_id {
            return Some(Vec::new());
        }
        let mut path = Vec::new();
        let mut stack: Vec<(&LayoutNode, usize)> = vec![(self, 0)];
        while let Some((node, next_idx)) = stack.last_mut() {
            let idx = *next_idx;
            if idx < node.children.len() {
                *next_idx += 1;
                let child = &node.children[idx];
                path.push(idx);
                if child.entity_id == target_id {
                    return Some(path);
                }
                if !child.children.is_empty() {
                    stack.push((child, 0));
                } else {
                    path.pop();
                }
            } else {
                stack.pop();
                if !stack.is_empty() {
                    path.pop();
                }
            }
        }
        None
    }

    /// Invalidates layout cache on self and all ancestors leading down to `path`.
    pub fn invalidate_ancestors(&mut self, path: &[usize]) {
        self.invalidate_self_caches();
        let mut curr = self;
        for &idx in path {
            if idx >= curr.children.len() {
                break;
            }
            curr = &mut curr.children[idx];
            curr.invalidate_self_caches();
        }
    }

    /// Evaluates child geometry to compute `scroll_bounds` and `has_scroll` for this container.
    ///
    /// Compensates for `self.geometry.scroll_offset` so calling `update_scroll_metrics()` on a
    /// container whose children are already translated by `-scroll_offset` produces the exact same
    /// unshifted `scroll_bounds` and `max_scroll()` without shrinking bounds or clipping top rows.
    pub fn update_scroll_metrics(&mut self) {
        let origin_x = self.geometry.padding_box.x;
        let origin_y = self.geometry.padding_box.y;
        let scroll_x = if self.geometry.scroll_offset.x.is_finite() {
            self.geometry.scroll_offset.x
        } else {
            0.0
        };
        let scroll_y = if self.geometry.scroll_offset.y.is_finite() {
            self.geometry.scroll_offset.y
        } else {
            0.0
        };
        let target_fixed_cb = self.style.establishes_fixed_containing_block();
        let target_abs_cb =
            self.style.position != strata_style::types::Position::Static || target_fixed_cb;

        let mut max_extent_x = self.geometry.content_box.width;
        let mut max_extent_y = self.geometry.content_box.height;

        for child in &self.children {
            if child.is_top_layer
                || child.style.display == strata_style::types::Display::None
                || child.style.position == strata_style::types::Position::Fixed
            {
                continue;
            }
            let child_shifted = child.style.position != strata_style::types::Position::Absolute
                || target_abs_cb;
            let comp_x = if child_shifted { scroll_x } else { 0.0 };
            let comp_y = if child_shifted { scroll_y } else { 0.0 };
            let child_end_x = child.geometry.border_box.max_x() + comp_x - origin_x;
            let child_end_y = child.geometry.border_box.max_y() + comp_y - origin_y;
            if child_end_x.is_finite() && child_end_x > max_extent_x {
                max_extent_x = child_end_x;
            }
            if child_end_y.is_finite() && child_end_y > max_extent_y {
                max_extent_y = child_end_y;
            }
        }

        for line in &self.line_boxes {
            let line_end_x = line.bounds.max_x() + scroll_x - origin_x;
            let line_end_y = line.bounds.max_y() + scroll_y - origin_y;
            if line_end_x.is_finite() && line_end_x > max_extent_x {
                max_extent_x = line_end_x;
            }
            if line_end_y.is_finite() && line_end_y > max_extent_y {
                max_extent_y = line_end_y;
            }
        }

        self.geometry.scroll_bounds = crate::geometry::Size::new(max_extent_x, max_extent_y);

        let has_scroll_x = match self.style.overflow_x {
            strata_style::types::Overflow::Scroll => true,
            strata_style::types::Overflow::Auto => max_extent_x > self.geometry.padding_box.width,
            _ => false,
        };
        let has_scroll_y = match self.style.overflow_y {
            strata_style::types::Overflow::Scroll => true,
            strata_style::types::Overflow::Auto => max_extent_y > self.geometry.padding_box.height,
            _ => false,
        };
        self.geometry.has_scroll = (has_scroll_x, has_scroll_y);
        self.geometry.scroll_offset = self
            .geometry
            .clamp_scroll_offset(self.geometry.scroll_offset);
    }
}
