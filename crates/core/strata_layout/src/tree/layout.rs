//! Layout formatting context dispatch, preserved-box fast paths, and subtree caching.

use super::{
    layout_style_pin_hash, record_layout_overflow, style_uses_viewport_units, LayoutCacheEntry,
    LayoutDepthGuard, LayoutNode, MeasureCacheEntry, SUBTREE_META_VALID,
};
use crate::geometry::LayoutGeometry;
use strata_style::types::Display;

impl LayoutNode {
    /// Formats the children of this node within its already-resolved content box.
    pub fn layout_children(&mut self) {
        self.layout_children_guarded(LayoutDepthGuard::root());
    }

    /// Formats the children of this node with an active depth guard.
    pub fn layout_children_guarded(&mut self, guard: LayoutDepthGuard) {
        self.layout_children_inner_guarded(guard, true);
    }

    fn try_reuse_preserved_layout(
        &mut self,
        content_w: f32,
        content_h: f32,
        preserved_geom: LayoutGeometry,
        resolve_positioned: bool,
    ) -> bool {
        if !self.children_layout_clean || style_uses_viewport_units(&self.style) {
            return false;
        }
        let Some((prev_x, prev_y, prev_w, prev_h, prev_pos)) = self.last_preserved_box else {
            return false;
        };
        if prev_pos != resolve_positioned
            || (prev_w - preserved_geom.border_box.width).abs() >= 0.05
            || (prev_h - preserved_geom.border_box.height).abs() >= 0.05
            || !self.last_child_layout_content.is_some_and(|(cw, ch)| {
                (cw - content_w).abs() < 0.05 && (ch - content_h).abs() < 0.05
            })
        {
            return false;
        }
        let dx = preserved_geom.border_box.x - prev_x;
        let dy = preserved_geom.border_box.y - prev_y;
        if dx.abs() > 0.001 || dy.abs() > 0.001 {
            self.subtree_bounds.x += dx;
            self.subtree_bounds.y += dy;
            for line in &mut self.line_boxes {
                line.bounds.x += dx;
                line.bounds.y += dy;
                for frag in &mut line.text_fragments {
                    frag.bounds.x += dx;
                    frag.bounds.y += dy;
                    frag.baseline_y += dy;
                }
                for at in &mut line.atomic_fragments {
                    at.bounds.x += dx;
                    at.bounds.y += dy;
                }
            }
            for child in &mut self.children {
                child.translate(dx, dy);
            }
            self.last_preserved_box = Some((
                preserved_geom.border_box.x,
                preserved_geom.border_box.y,
                prev_w,
                prev_h,
                prev_pos,
            ));
        }
        true
    }

    pub(crate) fn layout_children_inner_guarded(
        &mut self,
        guard: LayoutDepthGuard,
        resolve_positioned: bool,
    ) {
        if (self.children.is_empty() && self.inline_items.is_empty()) || guard.is_exhausted() {
            return;
        }

        let content_w = self.geometry.content_box.width;
        let content_h = self.geometry.content_box.height;
        let preserved_geom = self.geometry;

        // O(1) clean subtree fast path: when neither `self` nor any descendant was invalidated
        // since the last layout and the preserved box + content dimensions match, simply translate
        // descendants if the box origin moved instead of re-solving the entire subtree.
        if self.try_reuse_preserved_layout(content_w, content_h, preserved_geom, resolve_positioned)
        {
            return;
        }

        self.subtree_hit_flags &= !SUBTREE_META_VALID;

        let saved_w = self.style.width;
        let saved_h = self.style.height;
        let saved_min_w = self.style.min_width;
        let saved_max_w = self.style.max_width;
        let saved_min_h = self.style.min_height;
        let saved_max_h = self.style.max_height;

        let pin_w = preserved_geom.border_box.width > 0.0
            || matches!(saved_w, strata_style::types::Dimension::Percent(_));
        let pin_h = preserved_geom.border_box.height > 0.0
            || matches!(saved_h, strata_style::types::Dimension::Percent(_));

        let container_avail_w = if pin_w {
            self.style.width = strata_style::types::Dimension::Px(preserved_geom.border_box.width);
            self.style.min_width = strata_style::types::Dimension::Auto;
            self.style.max_width = strata_style::types::Dimension::Auto;
            preserved_geom.border_box.width
        } else {
            preserved_geom.border_box.width + self.style.margin.left + self.style.margin.right
        };

        let container_avail_h = if pin_h {
            let pinned_h = if saved_h == strata_style::types::Dimension::Auto {
                crate::box_model::clamp_dimension_with_node(
                    preserved_geom.border_box.height,
                    saved_min_h,
                    saved_max_h,
                    content_h.max(preserved_geom.border_box.height),
                    self,
                )
            } else {
                preserved_geom.border_box.height
            };
            self.style.height = strata_style::types::Dimension::Px(pinned_h);
            self.style.min_height = strata_style::types::Dimension::Auto;
            self.style.max_height = strata_style::types::Dimension::Auto;
            pinned_h
        } else {
            preserved_geom.border_box.height + self.style.margin.top + self.style.margin.bottom
        };

        match self.style.display {
            Display::Flex | Display::InlineFlex => {
                let definite_cross = if content_h > 0.0 && !pin_h {
                    Some(content_h)
                } else {
                    None
                };
                crate::flexbox::solve_flexbox_with_definite_cross_guarded(
                    self,
                    container_avail_w,
                    container_avail_h,
                    definite_cross,
                    guard,
                );
            }
            Display::Grid | Display::InlineGrid => {
                crate::grid::solve_grid_guarded(self, container_avail_w, container_avail_h, guard);
            }
            Display::Table | Display::InlineTable => {
                crate::table::solve_table_guarded(
                    self,
                    container_avail_w,
                    container_avail_h,
                    guard,
                );
            }
            Display::Block
            | Display::ListItem
            | Display::Inline
            | Display::InlineBlock
            | Display::TableRowGroup
            | Display::TableHeaderGroup
            | Display::TableFooterGroup
            | Display::TableRow
            | Display::TableCell
            | Display::TableCaption
            | Display::TableColumnGroup
            | Display::TableColumn => {
                let block_h = crate::box_model::solve_block_children_with_exclusions_guarded(
                    self, content_w, content_h, None, 0.0, guard,
                );
                if saved_h == strata_style::types::Dimension::Auto {
                    self.geometry.border_box.height = block_h;
                }
            }
            Display::None => {}
        }

        self.style.width = saved_w;
        self.style.height = saved_h;
        self.style.min_width = saved_min_w;
        self.style.max_width = saved_max_w;
        self.style.min_height = saved_min_h;
        self.style.max_height = saved_max_h;

        let clamp_avail_h = preserved_geom.border_box.height.max(content_h);
        if self.style.height == strata_style::types::Dimension::Auto {
            self.geometry.border_box.height = crate::box_model::clamp_dimension_with_node(
                self.geometry.border_box.height,
                saved_min_h,
                saved_max_h,
                clamp_avail_h,
                self,
            );
        }

        let clips_y = self.style.overflow_y != strata_style::types::Overflow::Visible;
        let final_h = if self.style.height == strata_style::types::Dimension::Auto && !clips_y {
            let unclipped = self
                .geometry
                .border_box
                .height
                .max(preserved_geom.border_box.height);
            crate::box_model::clamp_dimension_with_node(
                unclipped,
                saved_min_h,
                saved_max_h,
                clamp_avail_h,
                self,
            )
        } else if preserved_geom.border_box.height > 0.0 {
            if self.style.height == strata_style::types::Dimension::Auto {
                crate::box_model::clamp_dimension_with_node(
                    preserved_geom.border_box.height,
                    saved_min_h,
                    saved_max_h,
                    clamp_avail_h,
                    self,
                )
            } else {
                preserved_geom.border_box.height
            }
        } else {
            self.geometry.border_box.height
        };

        let clips_x = self.style.overflow_x != strata_style::types::Overflow::Visible;
        let final_w = if self.style.width == strata_style::types::Dimension::Auto && !clips_x {
            self.geometry
                .border_box
                .width
                .max(preserved_geom.border_box.width)
        } else if preserved_geom.border_box.width > 0.0 {
            preserved_geom.border_box.width
        } else {
            self.geometry.border_box.width
        };

        self.geometry = LayoutGeometry::from_border_box(
            crate::geometry::Rect::new(
                preserved_geom.border_box.x,
                preserved_geom.border_box.y,
                final_w,
                final_h,
            ),
            self.style.effective_padding_with_scrollbar_gutter(),
            self.style.border_width,
            self.style.margin,
        );

        if resolve_positioned && self.style.position != strata_style::types::Position::Static {
            crate::positioning::solve_positioning_guarded(self, content_w, content_h, guard);
        }
        self.geometry.snap_to_pixel();
        self.update_scroll_metrics();
        self.last_child_layout_content = Some((content_w, content_h));
        self.children_layout_clean = true;
        self.last_preserved_box = Some((
            self.geometry.border_box.x,
            self.geometry.border_box.y,
            self.geometry.border_box.width,
            self.geometry.border_box.height,
            resolve_positioned,
        ));
        self.layout_cache.is_valid = false;
    }

    /// Computes layout geometry for this node and all descendants given available bounds.
    pub fn compute_layout(&mut self, available_width: f32, available_height: f32) {
        let _vp_guard = crate::box_model::push_layout_viewport(available_width, available_height);
        let session_root = crate::intrinsic::begin_layout_session();
        let _guard = crate::prof::LayoutGuard::new();
        let guard = LayoutDepthGuard::root();
        self.compute_layout_guarded(available_width, available_height, None, 0.0, guard);
        crate::intrinsic::end_layout_session(session_root);
        self.refresh_subtree_hit_metadata();
    }

    /// Computes layout geometry passing an active exclusion space for float obstructions.
    pub fn compute_layout_with_exclusions(
        &mut self,
        available_width: f32,
        available_height: f32,
        exclusions: Option<&mut crate::exclusions::ExclusionSpace>,
        bfc_offset_y: f32,
    ) {
        let _vp_guard = crate::box_model::push_layout_viewport(available_width, available_height);
        let guard = LayoutDepthGuard::root();
        self.compute_layout_guarded(
            available_width,
            available_height,
            exclusions,
            bfc_offset_y,
            guard,
        );
        self.refresh_subtree_hit_metadata();
    }

    #[inline]
    pub(crate) fn is_height_independent_for_cache(&self) -> bool {
        use strata_style::types::Dimension;
        self.style.height == Dimension::Auto
            && self.style.flex_basis == Dimension::Auto
            && self.style.flex_grow == 0.0
            && !matches!(
                self.style.min_height,
                Dimension::Percent(_) | Dimension::Vh(_) | Dimension::Calc(_)
            )
            && !matches!(
                self.style.max_height,
                Dimension::Percent(_) | Dimension::Vh(_) | Dimension::Calc(_)
            )
            && !(matches!(
                self.style.position,
                strata_style::types::Position::Absolute | strata_style::types::Position::Fixed
            ) && (!matches!(self.style.insets.bottom, Dimension::Auto)
                || matches!(
                    self.style.insets.top,
                    Dimension::Percent(_) | Dimension::Vh(_) | Dimension::Calc(_)
                )))
            && !self.has_height_dependent_descendant_fast()
    }

    /// Looks up a cached measurement probe `(result_w, result_h, baseline_offset)` for a clean
    /// subtree without modifying `self.geometry` or descending into children.
    #[inline]
    pub(crate) fn lookup_measure_cache(
        &self,
        available_w: f32,
        available_h: f32,
        style_pin_hash: u64,
    ) -> Option<(f32, f32, f32)> {
        if !self.children_layout_clean {
            return None;
        }
        for slot in &self.measure_cache {
            if slot.is_valid
                && slot.style_pin_hash == style_pin_hash
                && (available_w - slot.available_w).abs() < 0.01
                && ((available_h - slot.available_h).abs() < 0.01
                    || self.is_height_independent_for_cache())
            {
                return Some((slot.result_w, slot.result_h, slot.baseline_offset));
            }
        }
        None
    }

    /// Stores a measurement probe result in slot `0` (Pass 1) or `1` (Pass 2).
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn store_measure_cache(
        &mut self,
        slot_idx: usize,
        available_w: f32,
        available_h: f32,
        style_pin_hash: u64,
        result_w: f32,
        result_h: f32,
        baseline_offset: f32,
    ) {
        self.measure_cache[slot_idx.min(1)] = MeasureCacheEntry {
            available_w,
            available_h,
            style_pin_hash,
            result_w,
            result_h,
            baseline_offset,
            is_valid: true,
        };
    }

    #[cold]
    #[inline(never)]
    fn layout_overflow_fallback(
        &mut self,
        available_width: f32,
        available_height: f32,
        guard: LayoutDepthGuard,
    ) {
        record_layout_overflow(guard.current_depth(), guard.max_depth());
        let padding = self.style.padding;
        let border = self.style.border_width;
        let margin = self.style.margin;

        let w =
            crate::box_model::resolve_dimension_with_node(self.style.width, available_width, self)
                .unwrap_or(available_width)
                .max(0.0);
        let h = crate::box_model::resolve_dimension(self.style.height, available_height)
            .unwrap_or_else(|| {
                if self.text.is_some() {
                    self.style.font_size * self.style.line_height
                } else {
                    0.0
                }
            })
            .max(0.0);

        self.geometry = LayoutGeometry::from_border_box(
            crate::geometry::Rect::new(
                self.geometry.border_box.x,
                self.geometry.border_box.y,
                w,
                h,
            ),
            padding,
            border,
            margin,
        );
        self.geometry.snap_to_pixel();
        self.layout_cache.is_valid = false;
        self.children_layout_clean = false;
        self.subtree_hit_flags &= !SUBTREE_META_VALID;
    }

    #[inline(never)]
    fn translate_cached_subtree_hit(&mut self) {
        let dx = self.geometry.border_box.x - self.layout_cache.origin_x;
        let dy = self.geometry.border_box.y - self.layout_cache.origin_y;
        if dx.abs() > 0.001 || dy.abs() > 0.001 {
            self.geometry.padding_box.x += dx;
            self.geometry.padding_box.y += dy;
            self.geometry.content_box.x += dx;
            self.geometry.content_box.y += dy;
            self.geometry.margin_box.x += dx;
            self.geometry.margin_box.y += dy;
            self.subtree_bounds.x += dx;
            self.subtree_bounds.y += dy;
            if let Some(ref mut pb) = self.last_preserved_box {
                pb.0 += dx;
                pb.1 += dy;
            }
            if let Some(ref mut grid) = self.table_grid {
                grid.translate(dx, dy);
            }
            for line in &mut self.line_boxes {
                line.bounds.x += dx;
                line.bounds.y += dy;
                for frag in &mut line.text_fragments {
                    frag.bounds.x += dx;
                    frag.bounds.y += dy;
                    frag.baseline_y += dy;
                }
                for at in &mut line.atomic_fragments {
                    at.bounds.x += dx;
                    at.bounds.y += dy;
                }
            }
            for child in &mut self.children {
                child.translate(dx, dy);
            }
            self.layout_cache.origin_x = self.geometry.border_box.x;
            self.layout_cache.origin_y = self.geometry.border_box.y;
        }
        self.applied_relative_offset = (0.0, 0.0);
    }

    /// Computes layout geometry passing an active exclusion space and depth guard.
    pub fn compute_layout_guarded(
        &mut self,
        available_width: f32,
        available_height: f32,
        exclusions: Option<&mut crate::exclusions::ExclusionSpace>,
        bfc_offset_y: f32,
        guard: LayoutDepthGuard,
    ) {
        let _guard = crate::prof::LayoutGuard::new();
        crate::prof::observe_width(self.children.len());

        let available_width = if available_width.is_finite() && available_width >= 0.0 {
            available_width.min(1e7)
        } else {
            0.0
        };
        let available_height = if available_height.is_finite() && available_height >= 0.0 {
            available_height.min(1e7)
        } else {
            0.0
        };

        if self.style.display == Display::None {
            self.geometry = LayoutGeometry::default();
            self.applied_relative_offset = (0.0, 0.0);
            self.layout_cache.is_valid = false;
            self.children_layout_clean = false;
            self.subtree_hit_flags &= !SUBTREE_META_VALID;
            return;
        }

        if guard.is_exhausted() {
            self.layout_overflow_fallback(available_width, available_height, guard);
            return;
        }

        let is_unconstrained_root = exclusions
            .as_ref()
            .is_none_or(|e| e.exclusions().is_empty());
        let style_pin_hash = layout_style_pin_hash(&self.style);

        // Subtree layout cache hit: skip re-traversal if available dimensions & style pins match.
        // Only evaluate `is_height_independent_for_cache()` when `available_w` and `style_pin_hash`
        // already match and `available_h` differs (avoiding unnecessary subtree walks).
        if is_unconstrained_root
            && self.layout_cache.is_valid
            && self.layout_cache.style_pin_hash == style_pin_hash
            && (available_width - self.layout_cache.available_w).abs() < 0.01
            && ((available_height - self.layout_cache.available_h).abs() < 0.01
                || self.is_height_independent_for_cache())
        {
            self.translate_cached_subtree_hit();
            return;
        }

        self.applied_relative_offset = (0.0, 0.0);
        self.subtree_hit_flags &= !SUBTREE_META_VALID;

        // Dispatch according to container display formatting context
        match self.style.display {
            Display::Flex | Display::InlineFlex => {
                crate::flexbox::solve_flexbox_guarded(
                    self,
                    available_width,
                    available_height,
                    guard,
                );
            }
            Display::Grid | Display::InlineGrid => {
                crate::grid::solve_grid_guarded(self, available_width, available_height, guard);
            }
            Display::Table | Display::InlineTable => {
                crate::table::solve_table_guarded(self, available_width, available_height, guard);
            }
            Display::Block
            | Display::ListItem
            | Display::Inline
            | Display::InlineBlock
            | Display::TableRowGroup
            | Display::TableHeaderGroup
            | Display::TableFooterGroup
            | Display::TableRow
            | Display::TableCell
            | Display::TableCaption
            | Display::TableColumnGroup
            | Display::TableColumn => {
                crate::box_model::solve_block_with_exclusions_guarded(
                    self,
                    available_width,
                    available_height,
                    exclusions,
                    bfc_offset_y,
                    guard,
                );
            }
            Display::None => unreachable!(),
        }

        // Resolve relative and out-of-flow absolute/fixed positioned children.
        // Skip redundant inner static-chain re-traversals when an ancestor root pass will walk them.
        let needs_positioning_pass = guard.current_depth() == 0
            || self.style.position != strata_style::types::Position::Static
            || self.style.establishes_fixed_containing_block()
            || self
                .children
                .iter()
                .any(|c| c.style.position != strata_style::types::Position::Static);
        if needs_positioning_pass {
            crate::positioning::solve_positioning_guarded(
                self,
                available_width,
                available_height,
                guard,
            );
        }

        // Subpixel snapping and geometry sanitization
        self.geometry.snap_to_pixel();
        self.geometry.sanitize();

        // Update scrollable overflow metrics
        self.update_scroll_metrics();

        if !self.children.is_empty() || !self.inline_items.is_empty() || self.text.is_some() {
            self.last_child_layout_content = Some((
                self.geometry.content_box.width,
                self.geometry.content_box.height,
            ));
        }
        self.children_layout_clean = true;
        self.last_preserved_box = None;

        // Record layout result in cache for subsequent multi-pass probes
        if is_unconstrained_root {
            self.layout_cache = LayoutCacheEntry {
                available_w: available_width,
                available_h: available_height,
                result_w: self.geometry.border_box.width,
                result_h: self.geometry.border_box.height,
                origin_x: self.geometry.border_box.x,
                origin_y: self.geometry.border_box.y,
                style_pin_hash,
                is_valid: true,
            };
        }
    }
}
