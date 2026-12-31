use super::super::*;

impl AppRuntime {
    /// Shifts every `data-clamp-viewport` element (popups such as context menus) back inside the
    /// viewport with an 8px margin, using the live viewport size rather than any hardcoded value.
    pub fn apply_viewport_clamps(&mut self) {
        let (vw, vh) = (self.viewport_width, self.viewport_height);
        Self::clamp_walk(&self.root_blueprint, &mut self.layout_root, vw, vh);
    }

    pub(crate) fn clamp_walk(blueprint: &NodeBlueprint, layout: &mut LayoutNode, vw: f32, vh: f32) {
        const MARGIN: f32 = 8.0;
        match blueprint {
            NodeBlueprint::Element {
                attributes,
                children,
                ..
            } => {
                let clamp = attributes.iter().any(|a| {
                    matches!(a, strata_dom::Attribute::Property { key, .. } if key == "data-clamp-viewport")
                });
                if clamp {
                    let b = layout.geometry.border_box;
                    let mut dx = 0.0;
                    let mut dy = 0.0;
                    if b.x + b.width > vw - MARGIN {
                        dx = vw - MARGIN - b.width - b.x;
                    }
                    if b.x + dx < MARGIN {
                        dx = MARGIN - b.x;
                    }
                    if b.y + b.height > vh - MARGIN {
                        dy = vh - MARGIN - b.height - b.y;
                    }
                    if b.y + dy < MARGIN {
                        dy = MARGIN - b.y;
                    }
                    strata_layout::box_model::translate_node_and_descendants(layout, dx, dy);
                    return;
                }
                let mut flat_children = Vec::new();
                for c in children {
                    Self::flatten_blueprints(c, &mut flat_children);
                }
                for (&child_bp, child_layout) in
                    flat_children.iter().zip(layout.children.iter_mut())
                {
                    Self::clamp_walk(child_bp, child_layout, vw, vh);
                }
            }
            NodeBlueprint::Fragment(children) => {
                for (child_bp, child_layout) in children.iter().zip(layout.children.iter_mut()) {
                    Self::clamp_walk(child_bp, child_layout, vw, vh);
                }
            }
            _ => {}
        }
    }

    /// Traverses the LayoutNode hierarchy down a slice of child indices in O(depth).
    pub fn get_layout_node_mut<'a>(
        root: &'a mut LayoutNode,
        path: &[usize],
    ) -> Option<&'a mut LayoutNode> {
        let mut current = root;
        for &idx in path {
            if idx < current.children.len() {
                current = &mut current.children[idx];
            } else {
                return None;
            }
        }
        Some(current)
    }

    /// Traverses the LayoutNode hierarchy down a slice of child indices in O(depth).
    pub fn get_layout_node<'a>(root: &'a LayoutNode, path: &[usize]) -> Option<&'a LayoutNode> {
        let mut current = root;
        for &idx in path {
            current = current.children.get(idx)?;
        }
        Some(current)
    }

    pub(crate) fn unapply_scroll_offsets_for_prefix(&mut self, prefix: &[usize]) {
        if self.applied_scroll_offsets.is_empty() {
            return;
        }
        let matching: Vec<(Vec<usize>, (f32, f32))> = self
            .applied_scroll_offsets
            .iter()
            .filter(|(p, _)| p.starts_with(prefix))
            .map(|(p, &off)| (p.clone(), off))
            .collect();
        for (path, (applied_x, applied_y)) in matching {
            self.applied_scroll_offsets.remove(&path);
            if applied_x.abs() > 0.0001 || applied_y.abs() > 0.0001 {
                if let Some(target) = Self::get_layout_node_mut(&mut self.layout_root, &path) {
                    if Self::is_multiline_text_scroll_leaf(target) {
                        target.geometry.scroll_offset.y = 0.0;
                    } else {
                        let target_fixed_cb = target.style.establishes_fixed_containing_block();
                        let target_abs_cb = target.style.position
                            != strata_style::types::Position::Static
                            || target_fixed_cb;
                        for child in &mut target.children {
                            child.translate_scrolled(
                                applied_x,
                                applied_y,
                                target_abs_cb,
                                target_fixed_cb,
                            );
                        }
                        for line in &mut target.line_boxes {
                            line.bounds.x += applied_x;
                            line.bounds.y += applied_y;
                            for frag in &mut line.text_fragments {
                                frag.bounds.x += applied_x;
                                frag.bounds.y += applied_y;
                                frag.baseline_y += applied_y;
                            }
                            for atomic in &mut line.atomic_fragments {
                                atomic.bounds.x += applied_x;
                                atomic.bounds.y += applied_y;
                            }
                        }
                        target.geometry.scroll_offset = strata_layout::Point::ZERO;
                        target.geometry.scroll_offset_applied_to_children = false;
                    }
                }
            }
        }
    }

    /// Re-applies scroll offsets strictly within the subtree rooted at `prefix` after an
    /// isolated boundary relayout (R5).
    pub(crate) fn apply_scroll_offsets_for_prefix(&mut self, prefix: &[usize]) {
        if let (Some(bp), Some(layout_node)) = (
            Self::find_blueprint_at_path(&self.root_blueprint, prefix),
            Self::get_layout_node_mut(&mut self.layout_root, prefix),
        ) {
            let mut path = prefix.to_vec();
            Self::apply_scroll_walk(
                bp,
                layout_node,
                &mut path,
                &self.scroll_offsets,
                &self.scroll_offsets_by_id,
                &mut self.applied_scroll_offsets,
            );
        }
    }

    /// Restores any scrollable containers and anchored `<Portal>` nodes previously translated by
    /// `apply_scroll_offsets` back to their baseline unshifted coordinates so layout computations
    /// and metric measurements remain invariant.
    pub fn unapply_scroll_offsets(&mut self) {
        if !self.applied_portal_offsets.is_empty() {
            for (path, &(dx, dy)) in &self.applied_portal_offsets {
                if dx.abs() > 0.0001 || dy.abs() > 0.0001 {
                    if let Some(target) = Self::get_layout_node_mut(&mut self.layout_root, path) {
                        target.translate(-dx, -dy);
                    }
                }
            }
            self.applied_portal_offsets.clear();
        }

        if self.applied_scroll_offsets.is_empty() {
            return;
        }
        for (path, &(applied_x, applied_y)) in &self.applied_scroll_offsets {
            if applied_x.abs() > 0.0001 || applied_y.abs() > 0.0001 {
                if let Some(target) = Self::get_layout_node_mut(&mut self.layout_root, path) {
                    if Self::is_multiline_text_scroll_leaf(target) {
                        target.geometry.scroll_offset.y = 0.0;
                    } else {
                        let target_fixed_cb = target.style.establishes_fixed_containing_block();
                        let target_abs_cb = target.style.position
                            != strata_style::types::Position::Static
                            || target_fixed_cb;
                        for child in &mut target.children {
                            child.translate_scrolled(
                                applied_x,
                                applied_y,
                                target_abs_cb,
                                target_fixed_cb,
                            );
                        }
                        for line in &mut target.line_boxes {
                            line.bounds.x += applied_x;
                            line.bounds.y += applied_y;
                            for frag in &mut line.text_fragments {
                                frag.bounds.x += applied_x;
                                frag.bounds.y += applied_y;
                                frag.baseline_y += applied_y;
                            }
                            for atomic in &mut line.atomic_fragments {
                                atomic.bounds.x += applied_x;
                                atomic.bounds.y += applied_y;
                            }
                        }
                        target.geometry.scroll_offset = strata_layout::Point::ZERO;
                        target.geometry.scroll_offset_applied_to_children = false;
                    }
                }
            }
        }
        self.applied_scroll_offsets.clear();
    }

    /// Discovers scrollable containers, clamps offsets, translates children, computes scrollbars,
    /// and anchors top-layer `<Portal>` overlays to their trigger elements' live post-scroll bounds.
    pub fn apply_scroll_offsets(&mut self) {
        self.active_scrollbars.clear();
        let mut path = Vec::new();
        Self::apply_scroll_walk(
            &self.root_blueprint,
            &mut self.layout_root,
            &mut path,
            &self.scroll_offsets,
            &self.scroll_offsets_by_id,
            &mut self.applied_scroll_offsets,
        );
        self.flush_pending_scroll_commands();
        self.sync_scroll_animations();
        self.resolve_top_layer_portals();
        self.rebuild_active_scrollbars();
    }

    pub(super) fn transform_rect_aabb(
        mat: &strata_primitives::geom::Matrix4x4,
        b: strata_layout::Rect,
    ) -> strata_layout::Rect {
        if *mat == strata_primitives::geom::Matrix4x4::identity() {
            return b;
        }
        let corners = [
            mat.transform_point(b.x, b.y),
            mat.transform_point(b.x + b.width, b.y),
            mat.transform_point(b.x, b.y + b.height),
            mat.transform_point(b.x + b.width, b.y + b.height),
        ];
        let min_x = corners.iter().map(|c| c.0).fold(f32::INFINITY, f32::min);
        let min_y = corners.iter().map(|c| c.1).fold(f32::INFINITY, f32::min);
        let max_x = corners
            .iter()
            .map(|c| c.0)
            .fold(f32::NEG_INFINITY, f32::max);
        let max_y = corners
            .iter()
            .map(|c| c.1)
            .fold(f32::NEG_INFINITY, f32::max);
        strata_layout::Rect::new(
            min_x,
            min_y,
            (max_x - min_x).max(0.0),
            (max_y - min_y).max(0.0),
        )
    }

    pub(super) fn apply_node_transform(
        parent_mat: &strata_primitives::geom::Matrix4x4,
        node: &LayoutNode,
    ) -> strata_primitives::geom::Matrix4x4 {
        if !node.style.has_transform() {
            return *parent_mat;
        }
        let b = node.geometry.border_box;
        let local_mat = node.style.compute_transform_matrix(b.width, b.height);
        let origin_mat = strata_primitives::geom::Matrix4x4::translation(b.x, b.y, 0.0)
            .multiply(&local_mat)
            .multiply(&strata_primitives::geom::Matrix4x4::translation(
                -b.x, -b.y, 0.0,
            ));
        parent_mat.multiply(&origin_mat)
    }

    /// Walks from `root` to `path`, accumulating CSS `style.transform` matrices and returning the
    /// screen-space axis-aligned bounding box of the target node.
    pub(super) fn effective_screen_border_box(
        root: &LayoutNode,
        path: &[usize],
    ) -> Option<strata_layout::Rect> {
        let mut mat = strata_primitives::geom::Matrix4x4::identity();
        let mut cur = root;
        for &idx in path {
            if cur.is_top_layer {
                mat = strata_primitives::geom::Matrix4x4::identity();
            }
            mat = Self::apply_node_transform(&mat, cur);
            cur = cur.children.get(idx)?;
        }
        if cur.is_top_layer {
            mat = strata_primitives::geom::Matrix4x4::identity();
        }
        mat = Self::apply_node_transform(&mat, cur);
        Some(Self::transform_rect_aabb(&mat, cur.geometry.border_box))
    }

    #[inline]
    pub(crate) fn is_multiline_text_scroll_leaf(layout: &LayoutNode) -> bool {
        layout.children.is_empty()
            && layout.line_boxes.is_empty()
            && layout.text.is_some()
            && matches!(
                layout.style.white_space,
                strata_style::types::WhiteSpace::PreWrap
                    | strata_style::types::WhiteSpace::PreLine
                    | strata_style::types::WhiteSpace::Pre
            )
    }

    pub(super) fn compute_container_scroll_extents(
        layout: &LayoutNode,
        applied_x: f32,
        applied_y: f32,
    ) -> (f32, f32, f32, f32) {
        let viewport_w = layout.geometry.content_box.width;
        let viewport_h = layout.geometry.content_box.height;

        let mut max_child_x = layout.geometry.content_box.x;
        let mut max_child_y = layout.geometry.content_box.y;

        let target_fixed_cb = layout.style.establishes_fixed_containing_block();
        let target_abs_cb =
            layout.style.position != strata_style::types::Position::Static || target_fixed_cb;

        for child in &layout.children {
            if child.is_top_layer
                || child.style.position == strata_style::types::Position::Fixed
                || (child.style.position == strata_style::types::Position::Absolute
                    && !target_abs_cb)
            {
                continue;
            }
            max_child_x = max_child_x
                .max(child.geometry.border_box.x + child.geometry.border_box.width + applied_x);
            max_child_y = max_child_y
                .max(child.geometry.border_box.y + child.geometry.border_box.height + applied_y);
        }
        for line in &layout.line_boxes {
            max_child_x = max_child_x.max(line.bounds.x + line.bounds.width + applied_x);
            max_child_y = max_child_y.max(line.bounds.y + line.bounds.height + applied_y);
        }
        if Self::is_multiline_text_scroll_leaf(layout) {
            if let Some(ref text) = layout.text {
                let is_mono = strata_layout::is_monospace_family(layout.style.font_family);
                let (lines, line_step) = Self::layout_visual_lines(
                    text,
                    viewport_w,
                    layout.style.font_size,
                    layout.style.line_height,
                    is_mono,
                    layout.style.font_family,
                );
                let text_h = lines.len().max(1) as f32 * line_step;
                max_child_y = max_child_y.max(layout.geometry.content_box.y + text_h);
            }
        }

        let content_w = (max_child_x - layout.geometry.content_box.x).max(0.0);
        let content_h = (max_child_y - layout.geometry.content_box.y).max(0.0);
        let max_scroll_x = (content_w - viewport_w).max(0.0);
        let max_scroll_y = (content_h - viewport_h).max(0.0);
        (content_w, content_h, max_scroll_x, max_scroll_y)
    }

    pub(crate) fn apply_scroll_walk(
        blueprint: &NodeBlueprint,
        layout: &mut LayoutNode,
        current_path: &mut Vec<usize>,
        scroll_offsets: &std::collections::HashMap<Vec<usize>, (f32, f32)>,
        scroll_offsets_by_id: &std::collections::HashMap<String, (f32, f32)>,
        applied_scroll_offsets: &mut std::collections::HashMap<Vec<usize>, (f32, f32)>,
    ) {
        if matches!(layout.style.display, strata_style::types::Display::None) {
            return;
        }

        let is_scroll_y = matches!(
            layout.style.overflow_y,
            strata_style::types::Overflow::Auto | strata_style::types::Overflow::Scroll
        );
        let is_scroll_x = matches!(
            layout.style.overflow_x,
            strata_style::types::Overflow::Auto | strata_style::types::Overflow::Scroll
        );

        let elem_id = match blueprint {
            NodeBlueprint::Element { attributes, .. } => attributes.iter().find_map(|a| {
                if let strata_dom::Attribute::Property { key, value } = a {
                    if key == "id" {
                        Some(value.clone())
                    } else {
                        None
                    }
                } else {
                    None
                }
            }),
            _ => None,
        };

        if is_scroll_y || is_scroll_x {
            let is_text_leaf = Self::is_multiline_text_scroll_leaf(layout);
            let (cur_x, cur_y) =
                if !is_text_leaf && layout.geometry.scroll_offset_applied_to_children {
                    (
                        layout.geometry.scroll_offset.x,
                        layout.geometry.scroll_offset.y,
                    )
                } else {
                    (0.0, 0.0)
                };
            let (_, _, max_scroll_x, max_scroll_y) =
                Self::compute_container_scroll_extents(layout, cur_x, cur_y);

            let (stored_x, stored_y) = if let Some(ref id) = elem_id {
                scroll_offsets_by_id
                    .get(id)
                    .copied()
                    .or_else(|| scroll_offsets.get(current_path).copied())
                    .unwrap_or((0.0, 0.0))
            } else {
                scroll_offsets
                    .get(current_path)
                    .copied()
                    .unwrap_or((0.0, 0.0))
            };

            let clamped_x = stored_x.clamp(0.0, max_scroll_x);
            let clamped_y = stored_y.clamp(0.0, max_scroll_y);

            if let Some(ref id) = elem_id {
                strata_dom::hooks::set_live_scroll_offset(id, clamped_x, clamped_y);
            }

            if is_text_leaf {
                layout.geometry.scroll_offset.y = clamped_y;
                if clamped_y > 0.0 {
                    applied_scroll_offsets.insert(current_path.clone(), (0.0, clamped_y));
                } else {
                    applied_scroll_offsets.remove(current_path);
                }
            } else {
                let dx = clamped_x - cur_x;
                let dy = clamped_y - cur_y;
                if dx.abs() > 0.0001 || dy.abs() > 0.0001 {
                    let target_fixed_cb = layout.style.establishes_fixed_containing_block();
                    let target_abs_cb = layout.style.position
                        != strata_style::types::Position::Static
                        || target_fixed_cb;
                    for child in &mut layout.children {
                        child.translate_scrolled(-dx, -dy, target_abs_cb, target_fixed_cb);
                    }
                    for line in &mut layout.line_boxes {
                        line.bounds.x -= dx;
                        line.bounds.y -= dy;
                        for frag in &mut line.text_fragments {
                            frag.bounds.x -= dx;
                            frag.bounds.y -= dy;
                            frag.baseline_y -= dy;
                        }
                        for atomic in &mut line.atomic_fragments {
                            atomic.bounds.x -= dx;
                            atomic.bounds.y -= dy;
                        }
                    }
                }
                layout.geometry.scroll_offset = strata_layout::Point::new(clamped_x, clamped_y);
                layout.geometry.scroll_offset_applied_to_children =
                    clamped_x != 0.0 || clamped_y != 0.0;
                if clamped_x > 0.0 || clamped_y > 0.0 {
                    applied_scroll_offsets.insert(current_path.clone(), (clamped_x, clamped_y));
                } else {
                    applied_scroll_offsets.remove(current_path);
                }
            }
        }

        // Recursively walk children
        match blueprint {
            NodeBlueprint::Element { children, .. } => {
                let mut flat_children = Vec::new();
                for c in children {
                    Self::flatten_blueprints(c, &mut flat_children);
                }
                for (i, (&child_bp, child_layout)) in flat_children
                    .iter()
                    .zip(layout.children.iter_mut())
                    .enumerate()
                {
                    current_path.push(i);
                    Self::apply_scroll_walk(
                        child_bp,
                        child_layout,
                        current_path,
                        scroll_offsets,
                        scroll_offsets_by_id,
                        applied_scroll_offsets,
                    );
                    current_path.pop();
                }
            }
            NodeBlueprint::Fragment(children) => {
                let mut flat_children = Vec::new();
                for c in children {
                    Self::flatten_blueprints(c, &mut flat_children);
                }
                for (i, (&child_bp, child_layout)) in flat_children
                    .iter()
                    .zip(layout.children.iter_mut())
                    .enumerate()
                {
                    current_path.push(i);
                    Self::apply_scroll_walk(
                        child_bp,
                        child_layout,
                        current_path,
                        scroll_offsets,
                        scroll_offsets_by_id,
                        applied_scroll_offsets,
                    );
                    current_path.pop();
                }
            }
            _ => {}
        }
    }
}
