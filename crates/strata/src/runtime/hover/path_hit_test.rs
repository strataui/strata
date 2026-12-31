//! Path lookup, top-layer portal backdrop passthrough, and stacking-context hit-testing.

use super::super::*;

impl AppRuntime {
    /// Locates the blueprint and layout node at a hierarchical index path in the tree.
    pub fn find_node_by_path<'a>(
        blueprint: &'a NodeBlueprint,
        layout: &'a LayoutNode,
        path: &[usize],
    ) -> Option<(&'a NodeBlueprint, &'a LayoutNode)> {
        let mut cur_bp = blueprint;
        let mut cur_layout = layout;

        for &idx in path {
            match cur_bp {
                NodeBlueprint::Element { children, .. } => {
                    let mut flat = Vec::new();
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                    if idx >= flat.len() || idx >= cur_layout.children.len() {
                        return None;
                    }
                    cur_bp = flat[idx];
                    cur_layout = &cur_layout.children[idx];
                }
                NodeBlueprint::Fragment(children) => {
                    let mut flat = Vec::new();
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                    if idx >= flat.len() || idx >= cur_layout.children.len() {
                        return None;
                    }
                    cur_bp = flat[idx];
                    cur_layout = &cur_layout.children[idx];
                }
                _ => return None,
            }
        }

        Some((cur_bp, cur_layout))
    }

    /// Recursively hit tests a coordinate point against the blueprint and computed layout hierarchy,
    /// returning the hierarchical index path of the deepest matching element node.
    pub fn hit_test_node_path(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        px: f32,
        py: f32,
    ) -> Option<Vec<usize>> {
        let mut path = Vec::new();
        Self::hit_test_node_path_rec(blueprint, layout, px, py, &mut path)
    }

    pub(crate) fn collect_top_layer_hover_portals<'a>(
        bp: &'a NodeBlueprint,
        layout: &'a LayoutNode,
        current_path: &mut Vec<usize>,
        out: &mut Vec<(&'a NodeBlueprint, &'a LayoutNode, Vec<usize>)>,
    ) {
        if current_path.len() >= 256 {
            return;
        }
        for (idx, child_bp, child_layout) in Self::paired_blueprint_children(bp, layout) {
            if matches!(
                child_layout.style.display,
                strata_style::types::Display::None
            ) {
                continue;
            }
            current_path.push(idx);
            if child_layout.is_top_layer {
                out.push((child_bp, child_layout, current_path.clone()));
            }
            if !child_layout.children.is_empty()
                && ((child_layout.subtree_hit_flags & strata_layout::tree::SUBTREE_META_VALID) == 0
                    || (child_layout.subtree_hit_flags
                        & strata_layout::tree::SUBTREE_HAS_TOP_LAYER)
                        != 0)
            {
                Self::collect_top_layer_hover_portals(child_bp, child_layout, current_path, out);
            }
            current_path.pop();
        }
    }

    /// Resolves whether a hit-tested document path opts into passing through a fullscreen
    /// `data-portal-backdrop` overlay (e.g., frameless titlebar drag areas and window controls).
    ///
    /// Walks from the innermost hit node outward to the root so nearest explicit attributes win:
    /// - `data-portal-passthrough="true"` immediately passes through (even on buttons that also
    ///   declare `data-app-region="no-drag"`).
    /// - `data-portal-passthrough="false"` immediately blocks.
    /// - Otherwise `data-app-region="no-drag"` blocks (keeping titlebar menu triggers inert under
    ///   modal backdrops) and `data-app-region="drag"` passes through.
    pub(crate) fn path_is_portal_backdrop_passthrough(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        path: &[usize],
    ) -> bool {
        let chain = Self::resolve_chain_for_path(blueprint, layout, path);
        for (bp, _) in chain.into_iter().rev() {
            let NodeBlueprint::Element { attributes, .. } = bp else {
                continue;
            };
            let mut explicit_passthrough: Option<bool> = None;
            let mut app_region_drag: Option<bool> = None;
            for attr in attributes {
                if let strata_dom::Attribute::Property { key, value } = attr {
                    if key == "data-portal-passthrough" {
                        let v = value.trim();
                        if v.eq_ignore_ascii_case("true")
                            || v == "1"
                            || v.eq_ignore_ascii_case("yes")
                        {
                            explicit_passthrough = Some(true);
                        } else if v.eq_ignore_ascii_case("false")
                            || v == "0"
                            || v.eq_ignore_ascii_case("no")
                        {
                            explicit_passthrough = Some(false);
                        }
                    } else if key == "data-app-region" || key == "app-region" {
                        let v = value.trim();
                        if v.eq_ignore_ascii_case("no-drag") {
                            app_region_drag = Some(false);
                        } else if v.eq_ignore_ascii_case("drag") {
                            app_region_drag = Some(true);
                        }
                    }
                }
            }
            if let Some(pass) = explicit_passthrough {
                return pass;
            }
            if let Some(is_drag) = app_region_drag {
                return is_drag;
            }
        }
        false
    }

    /// Returns the path of the topmost transient (`data-portal-dismiss-on-passthrough="true"`)
    /// portal backdrop covering `(px, py)` when hit-testing passed through it to underlying
    /// document chrome (such as a frameless titlebar drag region or window control).
    pub(crate) fn find_passthrough_transient_backdrop_at(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        px: f32,
        py: f32,
    ) -> Option<Vec<usize>> {
        if (layout.subtree_hit_flags & strata_layout::tree::SUBTREE_META_VALID) != 0
            && (layout.subtree_hit_flags & strata_layout::tree::SUBTREE_HAS_TOP_LAYER) == 0
        {
            return None;
        }
        let mut portals = Vec::new();
        let mut scan_path = Vec::new();
        Self::collect_top_layer_hover_portals(blueprint, layout, &mut scan_path, &mut portals);
        let mut blocked_backdrops = false;
        for (p_bp, p_layout, mut p_path) in portals.into_iter().rev() {
            let is_backdrop = Self::is_portal_backdrop_bp(p_bp);
            if blocked_backdrops && is_backdrop {
                continue;
            }
            if let Some(hit) = Self::hit_test_node_path_sc(p_bp, p_layout, px, py, &[], &mut p_path)
            {
                if is_backdrop {
                    let dismiss_on_pass =
                        Self::bp_attr_is_true(p_bp, "data-portal-dismiss-on-passthrough");
                    if dismiss_on_pass {
                        return Some(hit);
                    }
                    return None;
                }
                return None;
            }
            if !is_backdrop
                && Self::top_layer_portal_node_is_visual_content(p_bp, p_layout, px, py, 0)
            {
                blocked_backdrops = true;
            }
        }
        None
    }

    pub(crate) fn bp_attr_is_true(bp: &NodeBlueprint, attr_name: &str) -> bool {
        let NodeBlueprint::Element { attributes, .. } = bp else {
            return false;
        };
        attributes.iter().any(|a| {
            matches!(
                a,
                strata_dom::Attribute::Property { key, value }
                    if key == attr_name
                        && !value.trim().eq_ignore_ascii_case("false")
                        && value.trim() != "0"
                        && !value.trim().eq_ignore_ascii_case("no")
                        && !value.trim().eq_ignore_ascii_case("off")
            )
        })
    }

    pub(crate) fn hit_test_node_path_rec(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        px: f32,
        py: f32,
        current_path: &mut Vec<usize>,
    ) -> Option<Vec<usize>> {
        Self::hit_test_node_path_rec_impl(blueprint, layout, px, py, current_path, false)
    }

    /// Hit-tests `(px, py)` while skipping `data-portal-backdrop` layers (used when an outside
    /// right-click just dismissed a transient portal and the paired `ContextMenu` event should
    /// target the underlying element on the first click).
    pub(crate) fn hit_test_node_path_skipping_backdrops(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        px: f32,
        py: f32,
    ) -> Option<Vec<usize>> {
        let mut path = Vec::new();
        Self::hit_test_node_path_rec_impl(blueprint, layout, px, py, &mut path, true)
    }

    fn hit_test_node_path_rec_impl(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        px: f32,
        py: f32,
        current_path: &mut Vec<usize>,
        skip_backdrops: bool,
    ) -> Option<Vec<usize>> {
        if current_path.is_empty()
            && ((layout.subtree_hit_flags & strata_layout::tree::SUBTREE_META_VALID) == 0
                || (layout.subtree_hit_flags & strata_layout::tree::SUBTREE_HAS_TOP_LAYER) != 0)
        {
            let mut portals = Vec::new();
            let mut scan_path = Vec::new();
            Self::collect_top_layer_hover_portals(blueprint, layout, &mut scan_path, &mut portals);
            let mut blocked_backdrops = false;
            for (p_bp, p_layout, mut p_path) in portals.into_iter().rev() {
                let is_backdrop = Self::is_portal_backdrop_bp(p_bp);
                if is_backdrop && (blocked_backdrops || skip_backdrops) {
                    continue;
                }
                if let Some(hit) =
                    Self::hit_test_node_path_sc(p_bp, p_layout, px, py, &[], &mut p_path)
                {
                    if is_backdrop {
                        let mut doc_path = Vec::new();
                        if let Some(under_path) = Self::hit_test_node_path_sc(
                            blueprint,
                            layout,
                            px,
                            py,
                            &[],
                            &mut doc_path,
                        ) {
                            if Self::path_is_portal_backdrop_passthrough(
                                blueprint,
                                layout,
                                &under_path,
                            ) {
                                return Some(under_path);
                            }
                        }
                    }
                    return Some(hit);
                }
                if !is_backdrop
                    && Self::top_layer_portal_node_is_visual_content(p_bp, p_layout, px, py, 0)
                {
                    blocked_backdrops = true;
                }
            }
        }
        Self::hit_test_node_path_sc(blueprint, layout, px, py, &[], current_path)
    }

    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn collect_hoisted_hover_participants<'a>(
        bp: &'a NodeBlueprint,
        layout: &'a LayoutNode,
        steps: &[super::super::hit_test::HitClipStep],
        current_path: &mut Vec<usize>,
        negative_z: &mut Vec<(
            &'a NodeBlueprint,
            &'a LayoutNode,
            Vec<usize>,
            Vec<super::super::hit_test::HitClipStep>,
        )>,
        auto_or_zero_z: &mut Vec<(
            &'a NodeBlueprint,
            &'a LayoutNode,
            Vec<usize>,
            bool,
            Vec<super::super::hit_test::HitClipStep>,
        )>,
        positive_z: &mut Vec<(
            &'a NodeBlueprint,
            &'a LayoutNode,
            Vec<usize>,
            Vec<super::super::hit_test::HitClipStep>,
        )>,
    ) {
        if current_path.len() >= 256 {
            return;
        }
        let parent_display = Some(layout.style.display);
        for (idx, child_bp, child_layout) in Self::paired_blueprint_children(bp, layout) {
            if child_layout.is_top_layer
                || matches!(
                    child_layout.style.display,
                    strata_style::types::Display::None
                )
            {
                continue;
            }
            current_path.push(idx);
            if Self::establishes_stacking_context_in(child_layout, parent_display, false) {
                let eff_steps = Self::effective_hit_clip_steps(child_layout, steps).to_vec();
                let z = child_layout.style.z_index.unwrap_or(0);
                if z < 0 {
                    negative_z.push((child_bp, child_layout, current_path.clone(), eff_steps));
                } else if z > 0 {
                    positive_z.push((child_bp, child_layout, current_path.clone(), eff_steps));
                } else {
                    auto_or_zero_z.push((
                        child_bp,
                        child_layout,
                        current_path.clone(),
                        true,
                        eff_steps,
                    ));
                }
            } else {
                let eff_for_child = Self::effective_hit_clip_steps(child_layout, steps);
                if child_layout.style.position != strata_style::types::Position::Static {
                    auto_or_zero_z.push((
                        child_bp,
                        child_layout,
                        current_path.clone(),
                        false,
                        eff_for_child.to_vec(),
                    ));
                }
                let skip_recurse = child_layout.children.is_empty()
                    || ((child_layout.subtree_hit_flags & strata_layout::tree::SUBTREE_META_VALID)
                        != 0
                        && (child_layout.subtree_hit_flags
                            & strata_layout::tree::SUBTREE_HAS_HOISTED)
                            == 0);
                if !skip_recurse {
                    let step = Self::hit_clip_step_for(child_layout);
                    if step.clip.is_some() || step.is_abs_cb || step.is_fixed_cb {
                        let mut child_steps = Vec::with_capacity(eff_for_child.len() + 1);
                        child_steps.extend_from_slice(eff_for_child);
                        child_steps.push(step);
                        Self::collect_hoisted_hover_participants(
                            child_bp,
                            child_layout,
                            &child_steps,
                            current_path,
                            negative_z,
                            auto_or_zero_z,
                            positive_z,
                        );
                    } else {
                        Self::collect_hoisted_hover_participants(
                            child_bp,
                            child_layout,
                            eff_for_child,
                            current_path,
                            negative_z,
                            auto_or_zero_z,
                            positive_z,
                        );
                    }
                }
            }
            current_path.pop();
        }
    }

    fn hit_test_direct_in_flow_node_path(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        px: f32,
        py: f32,
        current_path: &mut Vec<usize>,
    ) -> Option<Vec<usize>> {
        let paired = Self::paired_blueprint_children(blueprint, layout);
        if paired.is_empty() {
            return None;
        }

        let parent_display = Some(layout.style.display);
        let is_in_flow_non_sc = |c: &LayoutNode| {
            !c.is_top_layer
                && !matches!(c.style.display, strata_style::types::Display::None)
                && !Self::establishes_stacking_context_in(c, parent_display, false)
                && c.style.position == strata_style::types::Position::Static
                && !((c.subtree_hit_flags
                    & (strata_layout::tree::SUBTREE_META_VALID
                        | strata_layout::tree::SUBTREE_HAS_TRANSFORM))
                    == strata_layout::tree::SUBTREE_META_VALID
                    && !c.subtree_bounds.contains_point(px, py))
        };
        let is_inline_level = |c: &LayoutNode| {
            matches!(
                c.style.display,
                strata_style::types::Display::Inline
                    | strata_style::types::Display::InlineBlock
                    | strata_style::types::Display::InlineFlex
                    | strata_style::types::Display::InlineGrid
            )
        };

        // Layer 5: In-flow inline-level descendants (front-to-back)
        for &(idx, child_bp, child_layout) in paired.iter().rev() {
            if is_in_flow_non_sc(child_layout)
                && child_layout.style.float == strata_style::types::Float::None
                && is_inline_level(child_layout)
            {
                current_path.push(idx);
                if let Some(res) = Self::hit_test_node_path_in_flow(
                    child_bp,
                    child_layout,
                    px,
                    py,
                    &[],
                    current_path,
                ) {
                    return Some(res);
                }
                current_path.pop();
            }
        }

        // Layer 4: Non-positioned floats (front-to-back)
        for &(idx, child_bp, child_layout) in paired.iter().rev() {
            if is_in_flow_non_sc(child_layout)
                && child_layout.style.float != strata_style::types::Float::None
            {
                current_path.push(idx);
                if let Some(res) = Self::hit_test_node_path_in_flow(
                    child_bp,
                    child_layout,
                    px,
                    py,
                    &[],
                    current_path,
                ) {
                    return Some(res);
                }
                current_path.pop();
            }
        }

        // Layer 3: In-flow block-level descendants (front-to-back)
        for &(idx, child_bp, child_layout) in paired.iter().rev() {
            if is_in_flow_non_sc(child_layout)
                && child_layout.style.float == strata_style::types::Float::None
                && !is_inline_level(child_layout)
            {
                current_path.push(idx);
                if let Some(res) = Self::hit_test_node_path_in_flow(
                    child_bp,
                    child_layout,
                    px,
                    py,
                    &[],
                    current_path,
                ) {
                    return Some(res);
                }
                current_path.pop();
            }
        }

        None
    }

    fn hit_test_node_path_in_flow(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        px: f32,
        py: f32,
        inherited_steps: &[super::super::hit_test::HitClipStep],
        current_path: &mut Vec<usize>,
    ) -> Option<Vec<usize>> {
        if current_path.len() >= 256
            || matches!(layout.style.display, strata_style::types::Display::None)
        {
            return None;
        }

        let eff_inherited = Self::effective_hit_clip_steps(layout, inherited_steps);
        if !Self::hit_clip_steps_allow(eff_inherited, px, py) {
            return None;
        }
        if (layout.style.overflow_x != strata_style::types::Overflow::Visible
            || layout.style.overflow_y != strata_style::types::Overflow::Visible)
            && !layout.geometry.border_box.contains_point(px, py)
        {
            return None;
        }
        if (layout.subtree_hit_flags
            & (strata_layout::tree::SUBTREE_META_VALID
                | strata_layout::tree::SUBTREE_HAS_TRANSFORM))
            == strata_layout::tree::SUBTREE_META_VALID
            && !layout.subtree_bounds.contains_point(px, py)
        {
            return None;
        }

        if let Some(res) =
            Self::hit_test_direct_in_flow_node_path(blueprint, layout, px, py, current_path)
        {
            return Some(res);
        }

        if !matches!(
            layout.style.visibility,
            strata_style::types::Visibility::Hidden
        ) && !matches!(
            layout.style.pointer_events,
            strata_style::types::PointerEvents::None
        ) {
            match blueprint {
                NodeBlueprint::Element { .. }
                | NodeBlueprint::Text(_)
                | NodeBlueprint::DynamicText(_) => {
                    if layout.geometry.border_box.contains_point(px, py) {
                        return Some(current_path.clone());
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn hit_test_node_path_sc(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        px: f32,
        py: f32,
        inherited_steps: &[super::super::hit_test::HitClipStep],
        current_path: &mut Vec<usize>,
    ) -> Option<Vec<usize>> {
        if current_path.len() >= 256
            || matches!(layout.style.display, strata_style::types::Display::None)
        {
            return None;
        }

        let eff_inherited = Self::effective_hit_clip_steps(layout, inherited_steps);
        let inherited_allows = Self::hit_clip_steps_allow(eff_inherited, px, py);

        let (px, py) = Self::unproject_point(layout, px, py);

        let own_clips = layout.style.overflow_x != strata_style::types::Overflow::Visible
            || layout.style.overflow_y != strata_style::types::Overflow::Visible;
        let own_allows = !own_clips || layout.geometry.border_box.contains_point(px, py);

        let need_hoisted = (layout.subtree_hit_flags & strata_layout::tree::SUBTREE_META_VALID)
            == 0
            || layout
                .children
                .iter()
                .any(|c| (c.subtree_hit_flags & strata_layout::tree::SUBTREE_HAS_HOISTED) != 0);
        if !need_hoisted {
            if !inherited_allows {
                return None;
            }
            if (layout.subtree_hit_flags
                & (strata_layout::tree::SUBTREE_META_VALID
                    | strata_layout::tree::SUBTREE_HAS_TRANSFORM))
                == strata_layout::tree::SUBTREE_META_VALID
                && !layout.subtree_bounds.contains_point(px, py)
            {
                return None;
            }
        }
        let mut negative_z = Vec::new();
        if need_hoisted {
            let mut base_steps = Vec::with_capacity(eff_inherited.len() + 1);
            base_steps.extend_from_slice(eff_inherited);
            let own_step = Self::hit_clip_step_for(layout);
            if own_step.clip.is_some() || own_step.is_abs_cb || own_step.is_fixed_cb {
                base_steps.push(own_step);
            }

            let mut auto_or_zero_z = Vec::new();
            let mut positive_z = Vec::new();
            Self::collect_hoisted_hover_participants(
                blueprint,
                layout,
                &base_steps,
                current_path,
                &mut negative_z,
                &mut auto_or_zero_z,
                &mut positive_z,
            );

            negative_z.sort_by_key(|(_, l, _, _)| l.style.z_index.unwrap_or(0));
            positive_z.sort_by_key(|(_, l, _, _)| l.style.z_index.unwrap_or(0));

            let can_prune_by_bounds = |c_layout: &LayoutNode| -> bool {
                (c_layout.subtree_hit_flags
                    & (strata_layout::tree::SUBTREE_META_VALID
                        | strata_layout::tree::SUBTREE_HAS_TRANSFORM
                        | strata_layout::tree::SUBTREE_HAS_HOISTED))
                    == strata_layout::tree::SUBTREE_META_VALID
                    && !c_layout.subtree_bounds.contains_point(px, py)
            };

            // Layer 7: positive z-index child stacking contexts
            for (c_bp, c_layout, c_path, c_steps) in positive_z.into_iter().rev() {
                if can_prune_by_bounds(c_layout) {
                    continue;
                }
                let mut path_buf = c_path;
                if let Some(res) =
                    Self::hit_test_node_path_sc(c_bp, c_layout, px, py, &c_steps, &mut path_buf)
                {
                    return Some(res);
                }
            }

            // Layer 6: positioned auto/0 z-index descendants
            for (c_bp, c_layout, c_path, is_sc, c_steps) in auto_or_zero_z.into_iter().rev() {
                if can_prune_by_bounds(c_layout) {
                    continue;
                }
                let mut path_buf = c_path;
                let hit = if is_sc {
                    Self::hit_test_node_path_sc(c_bp, c_layout, px, py, &c_steps, &mut path_buf)
                } else {
                    Self::hit_test_node_path_in_flow(
                        c_bp,
                        c_layout,
                        px,
                        py,
                        &c_steps,
                        &mut path_buf,
                    )
                };
                if hit.is_some() {
                    return hit;
                }
            }
        }

        // Layers 5, 4, 3: direct static non-stacking-context children (CSS 2.1 Appendix E order)
        if inherited_allows && own_allows {
            if let Some(res) =
                Self::hit_test_direct_in_flow_node_path(blueprint, layout, px, py, current_path)
            {
                return Some(res);
            }
        }

        // Layer 2: negative z-index child stacking contexts
        for (c_bp, c_layout, c_path, c_steps) in negative_z.into_iter().rev() {
            if (c_layout.subtree_hit_flags
                & (strata_layout::tree::SUBTREE_META_VALID
                    | strata_layout::tree::SUBTREE_HAS_TRANSFORM
                    | strata_layout::tree::SUBTREE_HAS_HOISTED))
                == strata_layout::tree::SUBTREE_META_VALID
                && !c_layout.subtree_bounds.contains_point(px, py)
            {
                continue;
            }
            let mut path_buf = c_path;
            if let Some(res) =
                Self::hit_test_node_path_sc(c_bp, c_layout, px, py, &c_steps, &mut path_buf)
            {
                return Some(res);
            }
        }

        // Layer 1: stacking context root itself
        if inherited_allows
            && !matches!(
                layout.style.visibility,
                strata_style::types::Visibility::Hidden
            )
            && !matches!(
                layout.style.pointer_events,
                strata_style::types::PointerEvents::None
            )
        {
            match blueprint {
                NodeBlueprint::Element { .. }
                | NodeBlueprint::Text(_)
                | NodeBlueprint::DynamicText(_) => {
                    if layout.geometry.border_box.contains_point(px, py) {
                        Some(current_path.clone())
                    } else {
                        None
                    }
                }
                _ => None,
            }
        } else {
            None
        }
    }

    /// Resolves the front-most visual hit-tested node path at `(px, py)` so a single `MouseMove`
    /// can share one hit-test across retained-3D detection, pointer/mouse move listeners, hover
    /// updates, and cursor resolution (R2).
    #[inline]
    pub fn hit_test_visual_path(&self, px: f32, py: f32) -> Option<Vec<usize>> {
        Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py)
    }
}
