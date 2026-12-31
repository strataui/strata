//! Bottom-up subtree hit-testing metadata and height-dependency tracking.

use super::{
    style_uses_viewport_units, LayoutNode, SUBTREE_HAS_HEIGHT_DEP_DESCENDANT,
    SUBTREE_HAS_HOISTED, SUBTREE_HAS_TOP_LAYER, SUBTREE_HAS_TRANSFORM,
    SUBTREE_HAS_VIEWPORT_UNITS, SUBTREE_META_VALID,
};
use crate::geometry::Rect;

impl LayoutNode {
    /// Recomputes `subtree_hit_flags` and `subtree_bounds` bottom-up across the layout tree
    /// using an explicit heap stack (`O(1)` call stack, `#![forbid(unsafe_code)]`), skipping
    /// clean subtrees whose `SUBTREE_META_VALID` flag is already up to date.
    pub fn refresh_subtree_hit_metadata(&mut self) {
        if !Self::node_needs_hit_metadata_refresh(self, None, true) {
            return;
        }
        if matches!(self.style.display, strata_style::types::Display::None)
            || self.children.is_empty()
        {
            Self::finalize_node_hit_metadata(self, None, true);
            return;
        }

        struct MetaFrame {
            node: LayoutNode,
            parent_display: Option<strata_style::types::Display>,
            remaining_rev: Vec<LayoutNode>,
            processed: Vec<LayoutNode>,
        }

        let root_display = Some(self.style.display);
        let mut root_remaining = std::mem::take(&mut self.children);
        root_remaining.reverse();
        let mut root_processed = Vec::with_capacity(root_remaining.len());
        let mut stack: Vec<MetaFrame> = Vec::new();

        loop {
            if let Some(top) = stack.last_mut() {
                if let Some(mut child) = top.remaining_rev.pop() {
                    let parent_disp = Some(top.node.style.display);
                    if !Self::node_needs_hit_metadata_refresh(&child, parent_disp, false) {
                        top.processed.push(child);
                    } else if matches!(child.style.display, strata_style::types::Display::None)
                        || child.children.is_empty()
                    {
                        Self::finalize_node_hit_metadata(&mut child, parent_disp, false);
                        top.processed.push(child);
                    } else {
                        let mut sub = std::mem::take(&mut child.children);
                        sub.reverse();
                        let cap = sub.len();
                        stack.push(MetaFrame {
                            node: child,
                            parent_display: parent_disp,
                            remaining_rev: sub,
                            processed: Vec::with_capacity(cap),
                        });
                    }
                } else {
                    let mut frame = stack.pop().unwrap();
                    frame.node.children = frame.processed;
                    Self::finalize_node_hit_metadata(&mut frame.node, frame.parent_display, false);
                    if let Some(parent) = stack.last_mut() {
                        parent.processed.push(frame.node);
                    } else {
                        root_processed.push(frame.node);
                    }
                }
            } else if let Some(mut child) = root_remaining.pop() {
                if !Self::node_needs_hit_metadata_refresh(&child, root_display, false) {
                    root_processed.push(child);
                } else if matches!(child.style.display, strata_style::types::Display::None)
                    || child.children.is_empty()
                {
                    Self::finalize_node_hit_metadata(&mut child, root_display, false);
                    root_processed.push(child);
                } else {
                    let mut sub = std::mem::take(&mut child.children);
                    sub.reverse();
                    let cap = sub.len();
                    stack.push(MetaFrame {
                        node: child,
                        parent_display: root_display,
                        remaining_rev: sub,
                        processed: Vec::with_capacity(cap),
                    });
                }
            } else {
                break;
            }
        }

        self.children = root_processed;
        Self::finalize_node_hit_metadata(self, None, true);
    }

    #[inline]
    fn node_needs_hit_metadata_refresh(
        node: &LayoutNode,
        parent_display: Option<strata_style::types::Display>,
        is_root: bool,
    ) -> bool {
        let self_hoisted = !is_root
            && (node.style.position != strata_style::types::Position::Static
                || node.establishes_stacking_context_in(parent_display, false));
        !((node.subtree_hit_flags & SUBTREE_META_VALID) != 0
            && (!self_hoisted || (node.subtree_hit_flags & SUBTREE_HAS_HOISTED) != 0))
    }

    #[inline]
    fn is_self_height_dependent(&self) -> bool {
        use strata_style::types::{Dimension, Position};
        let is_h_dep = |d: Dimension| {
            matches!(
                d,
                Dimension::Percent(_) | Dimension::Vh(_) | Dimension::Calc(_)
            )
        };
        is_h_dep(self.style.height)
            || is_h_dep(self.style.min_height)
            || is_h_dep(self.style.max_height)
            || is_h_dep(self.style.flex_basis)
            || (matches!(self.style.position, Position::Absolute | Position::Fixed)
                && (!matches!(self.style.insets.bottom, Dimension::Auto)
                    || is_h_dep(self.style.insets.top)))
    }

    fn finalize_node_hit_metadata(
        node: &mut LayoutNode,
        parent_display: Option<strata_style::types::Display>,
        is_root: bool,
    ) {
        if matches!(node.style.display, strata_style::types::Display::None) {
            node.subtree_hit_flags = SUBTREE_META_VALID;
            node.subtree_bounds = Rect::new(0.0, 0.0, 0.0, 0.0);
            return;
        }

        let self_hoisted = !is_root
            && (node.style.position != strata_style::types::Position::Static
                || node.establishes_stacking_context_in(parent_display, false));

        let mut flags = SUBTREE_META_VALID;
        if node.is_top_layer {
            flags |= SUBTREE_HAS_TOP_LAYER;
        }
        if node.style.has_transform() {
            flags |= SUBTREE_HAS_TRANSFORM;
        }
        if self_hoisted {
            flags |= SUBTREE_HAS_HOISTED;
        }
        if style_uses_viewport_units(&node.style) {
            flags |= SUBTREE_HAS_VIEWPORT_UNITS;
        }

        let own = node.geometry.border_box;
        let mut min_x = own.x;
        let mut min_y = own.y;
        let mut max_x = own.x + own.width.max(0.0);
        let mut max_y = own.y + own.height.max(0.0);
        let mut has_bounds = own.width > 0.0 || own.height > 0.0 || node.children.is_empty();

        let union_rect = |r: Rect,
                          min_x: &mut f32,
                          min_y: &mut f32,
                          max_x: &mut f32,
                          max_y: &mut f32,
                          has_bounds: &mut bool| {
            let rx1 = r.x + r.width.max(0.0);
            let ry1 = r.y + r.height.max(0.0);
            if *has_bounds {
                *min_x = min_x.min(r.x);
                *min_y = min_y.min(r.y);
                *max_x = max_x.max(rx1);
                *max_y = max_y.max(ry1);
            } else {
                *min_x = r.x;
                *min_y = r.y;
                *max_x = rx1;
                *max_y = ry1;
                *has_bounds = true;
            }
        };

        for line in &node.line_boxes {
            if line.bounds.width > 0.0 || line.bounds.height > 0.0 {
                union_rect(
                    line.bounds,
                    &mut min_x,
                    &mut min_y,
                    &mut max_x,
                    &mut max_y,
                    &mut has_bounds,
                );
            }
        }

        let self_display = Some(node.style.display);
        for child in &node.children {
            flags |= child.subtree_hit_flags & !SUBTREE_HAS_HEIGHT_DEP_DESCENDANT;
            if child.is_self_height_dependent()
                || (!matches!(child.style.height, strata_style::types::Dimension::Px(_))
                    && (child.subtree_hit_flags & SUBTREE_HAS_HEIGHT_DEP_DESCENDANT) != 0)
            {
                flags |= SUBTREE_HAS_HEIGHT_DEP_DESCENDANT;
            }
            if matches!(child.style.display, strata_style::types::Display::None)
                || child.is_top_layer
                || child.style.position != strata_style::types::Position::Static
                || child.establishes_stacking_context_in(self_display, false)
            {
                continue;
            }
            let cb = child.subtree_bounds;
            if cb.width > 0.0
                || cb.height > 0.0
                || (child.children.is_empty() && (cb.x != 0.0 || cb.y != 0.0))
            {
                union_rect(
                    cb,
                    &mut min_x,
                    &mut min_y,
                    &mut max_x,
                    &mut max_y,
                    &mut has_bounds,
                );
            }
        }

        if has_bounds {
            if node.style.overflow_x != strata_style::types::Overflow::Visible {
                let clip_x0 = own.x;
                let clip_x1 = own.x + own.width.max(0.0);
                min_x = min_x.max(clip_x0).min(clip_x1);
                max_x = max_x.min(clip_x1).max(min_x);
            }
            if node.style.overflow_y != strata_style::types::Overflow::Visible {
                let clip_y0 = own.y;
                let clip_y1 = own.y + own.height.max(0.0);
                min_y = min_y.max(clip_y0).min(clip_y1);
                max_y = max_y.min(clip_y1).max(min_y);
            }
            node.subtree_bounds = Rect::new(min_x, min_y, max_x - min_x, max_y - min_y);
        } else {
            node.subtree_bounds = own;
        }
        node.subtree_hit_flags = flags;
    }

    #[inline]
    pub(super) fn has_height_dependent_descendant_fast(&self) -> bool {
        if (self.subtree_hit_flags & SUBTREE_META_VALID) != 0 {
            return (self.subtree_hit_flags
                & (SUBTREE_HAS_HEIGHT_DEP_DESCENDANT | SUBTREE_HAS_VIEWPORT_UNITS))
                != 0;
        }
        self.has_height_dependent_descendant()
    }

    /// Returns true if any descendant depends on parent height or viewport height.
    fn has_height_dependent_descendant(&self) -> bool {
        use strata_style::types::Dimension;
        let mut stack: Vec<(&LayoutNode, bool)> =
            self.children.iter().map(|c| (c, false)).collect();
        while let Some((node, behind_px_height)) = stack.pop() {
            if style_uses_viewport_units(&node.style) {
                return true;
            }
            if !behind_px_height && node.is_self_height_dependent() {
                return true;
            }
            let next_behind_px = behind_px_height || matches!(node.style.height, Dimension::Px(_));
            for grand in &node.children {
                stack.push((grand, next_behind_px));
            }
        }
        false
    }
}
