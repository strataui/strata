use super::super::*;

impl AppRuntime {
    fn subtree_has_portal_anchor(node: &LayoutNode, depth: usize) -> bool {
        if depth >= 256 || matches!(node.style.display, strata_style::types::Display::None) {
            return false;
        }
        if node.portal_anchor.is_some() {
            return true;
        }
        node.children
            .iter()
            .any(|c| Self::subtree_has_portal_anchor(c, depth + 1))
    }

    fn insert_anchor_key(
        map: &mut std::collections::HashMap<String, Vec<usize>>,
        raw_key: &str,
        path: &[usize],
    ) {
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            return;
        }
        let p = path.to_vec();
        map.insert(trimmed.to_string(), p.clone());
        if let Some(stripped) = trimmed.strip_prefix("--") {
            if !stripped.is_empty() {
                map.entry(stripped.to_string()).or_insert_with(|| p.clone());
            }
        } else {
            map.entry(format!("--{}", trimmed)).or_insert(p);
        }
    }

    fn collect_anchor_paths(
        node: &LayoutNode,
        current_path: &mut Vec<usize>,
        out: &mut std::collections::HashMap<String, Vec<usize>>,
    ) {
        if current_path.len() >= 256
            || matches!(node.style.display, strata_style::types::Display::None)
        {
            return;
        }
        if let Some(ref id) = node.element_id {
            Self::insert_anchor_key(out, id, current_path);
        }
        if let Some(ref aname) = node.anchor_name {
            Self::insert_anchor_key(out, aname, current_path);
        }
        for (idx, child) in node.children.iter().enumerate() {
            current_path.push(idx);
            Self::collect_anchor_paths(child, current_path, out);
            current_path.pop();
        }
    }

    fn collect_anchored_portal_paths(
        node: &LayoutNode,
        current_path: &mut Vec<usize>,
        out: &mut Vec<Vec<usize>>,
    ) {
        if current_path.len() >= 256
            || matches!(node.style.display, strata_style::types::Display::None)
        {
            return;
        }
        if node.portal_anchor.is_some() {
            out.push(current_path.clone());
        }
        for (idx, child) in node.children.iter().enumerate() {
            current_path.push(idx);
            Self::collect_anchored_portal_paths(child, current_path, out);
            current_path.pop();
        }
    }

    fn maybe_resize_anchored_portal(
        &mut self,
        portal_path: &[usize],
        spec: &strata_layout::PortalAnchorSpec,
        anchor_rect: strata_layout::Rect,
        is_point_anchor: bool,
        viewport_rect: strata_layout::Rect,
        mut active_box: strata_layout::Rect,
    ) -> strata_layout::Rect {
        let mut portal_relayout = false;
        let max_vp_width = (viewport_rect.width - 2.0 * spec.viewport_padding).max(0.0);
        if !is_point_anchor
            && spec.match_width
            && (active_box.width - anchor_rect.width).abs() > 0.5
        {
            self.unapply_scroll_offsets_for_prefix(portal_path);
            let prior = self
                .applied_portal_offsets
                .remove(portal_path)
                .unwrap_or((0.0, 0.0));
            if let Some(target) = Self::get_layout_node_mut(&mut self.layout_root, portal_path) {
                if prior.0.abs() > 0.0001 || prior.1.abs() > 0.0001 {
                    target.translate(-prior.0, -prior.1);
                }
                target.style.width = strata_style::types::Dimension::Px(anchor_rect.width);
                strata_layout::solve_out_of_flow_box(target, viewport_rect, viewport_rect, true);
                active_box = target.geometry.border_box;
                portal_relayout = true;
            }
        } else if !is_point_anchor && !spec.match_width && spec.min_width_from_anchor {
            let target_min_w = if max_vp_width > 0.0 {
                anchor_rect.width.min(max_vp_width)
            } else {
                anchor_rect.width
            };
            let needs_min_resize = active_box.width + 0.5 < target_min_w;
            let needs_max_cap = max_vp_width > 0.0 && active_box.width > max_vp_width + 0.5;
            if needs_min_resize || needs_max_cap {
                self.unapply_scroll_offsets_for_prefix(portal_path);
                let prior = self
                    .applied_portal_offsets
                    .remove(portal_path)
                    .unwrap_or((0.0, 0.0));
                if let Some(target) = Self::get_layout_node_mut(&mut self.layout_root, portal_path)
                {
                    if prior.0.abs() > 0.0001 || prior.1.abs() > 0.0001 {
                        target.translate(-prior.0, -prior.1);
                    }
                    target.style.min_width = strata_style::types::Dimension::Px(target_min_w);
                    if max_vp_width > 0.0
                        && matches!(target.style.max_width, strata_style::types::Dimension::Auto)
                    {
                        target.style.max_width = strata_style::types::Dimension::Px(max_vp_width);
                    }
                    strata_layout::solve_out_of_flow_box(
                        target,
                        viewport_rect,
                        viewport_rect,
                        true,
                    );
                    active_box = target.geometry.border_box;
                    portal_relayout = true;
                }
            } else if let Some(target) =
                Self::get_layout_node_mut(&mut self.layout_root, portal_path)
            {
                target.style.min_width = strata_style::types::Dimension::Px(target_min_w);
                if max_vp_width > 0.0
                    && matches!(target.style.max_width, strata_style::types::Dimension::Auto)
                {
                    target.style.max_width = strata_style::types::Dimension::Px(max_vp_width);
                }
            }
        }

        if portal_relayout {
            self.applied_scroll_offsets
                .retain(|p, _| !p.starts_with(portal_path));
            let mut cur_bp = Some(&self.root_blueprint);
            for &idx in portal_path {
                cur_bp = cur_bp.and_then(|bp| {
                    let mut flat = Vec::new();
                    match bp {
                        NodeBlueprint::Element { children, .. }
                        | NodeBlueprint::Fragment(children) => {
                            for c in children {
                                Self::flatten_blueprints(c, &mut flat);
                            }
                        }
                        _ => {}
                    }
                    flat.get(idx).copied()
                });
            }
            if let (Some(bp), Some(target)) = (
                cur_bp,
                Self::get_layout_node_mut(&mut self.layout_root, portal_path),
            ) {
                let mut pbuf = portal_path.to_vec();
                Self::apply_scroll_walk(
                    bp,
                    target,
                    &mut pbuf,
                    &self.scroll_offsets,
                    &self.scroll_offsets_by_id,
                    &mut self.applied_scroll_offsets,
                );
                target.refresh_subtree_hit_metadata();
                active_box = target.geometry.border_box;
            }
        }
        active_box
    }

    /// Resolves anchored `<Portal>` / CSS `position-anchor` nodes against their trigger elements'
    /// live post-scroll bounding boxes with automatic viewport collision flipping (`bottom-end <-> top-end`)
    /// and viewport margin shifting.
    pub fn resolve_top_layer_portals(&mut self) {
        let has_any = Self::subtree_has_portal_anchor(&self.layout_root, 0);
        self.has_anchored_portals = has_any;
        if !has_any {
            return;
        }

        let mut anchor_paths = std::collections::HashMap::new();
        let mut path_buf = Vec::new();
        Self::collect_anchor_paths(&self.layout_root, &mut path_buf, &mut anchor_paths);

        let mut portal_paths = Vec::new();
        path_buf.clear();
        Self::collect_anchored_portal_paths(&self.layout_root, &mut path_buf, &mut portal_paths);

        let viewport_rect =
            strata_layout::Rect::new(0.0, 0.0, self.viewport_width, self.viewport_height);

        for portal_path in portal_paths {
            let Some((spec, cur_box)) = Self::get_layout_node(&self.layout_root, &portal_path)
                .and_then(|n| {
                    n.portal_anchor
                        .as_deref()
                        .cloned()
                        .map(|s| (s, n.geometry.border_box))
                })
            else {
                continue;
            };

            let (anchor_rect, is_point_anchor) = if let Some((ax, ay)) = spec.anchor_point {
                (strata_layout::Rect::new(ax, ay, 0.0, 0.0), true)
            } else {
                let key = spec.anchor_id.trim();
                let anchor_path_opt = anchor_paths
                    .get(key)
                    .or_else(|| key.strip_prefix("--").and_then(|s| anchor_paths.get(s)));
                let Some(rect) = anchor_path_opt
                    .and_then(|ap| Self::effective_screen_border_box(&self.layout_root, ap))
                else {
                    continue;
                };
                (rect, false)
            };

            let active_box = self.maybe_resize_anchored_portal(
                &portal_path,
                &spec,
                anchor_rect,
                is_point_anchor,
                viewport_rect,
                cur_box,
            );

            let (target_x, target_y, _resolved_placement) = strata_layout::solve_anchored_position(
                anchor_rect,
                active_box.width,
                active_box.height,
                spec.placement,
                spec.offset,
                spec.flip,
                spec.shift,
                spec.viewport_padding,
                viewport_rect,
            );

            let dx = target_x - active_box.x;
            let dy = target_y - active_box.y;
            if dx.abs() > 0.0001 || dy.abs() > 0.0001 {
                if let Some(target) = Self::get_layout_node_mut(&mut self.layout_root, &portal_path)
                {
                    target.translate(dx, dy);
                }
                let entry = self
                    .applied_portal_offsets
                    .entry(portal_path)
                    .or_insert((0.0, 0.0));
                entry.0 += dx;
                entry.1 += dy;
            }
        }
    }
}
