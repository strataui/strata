//! Hierarchical hover path tracking, boundary event dispatch, and restyling.

use super::*;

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
        steps: &[super::hit_test::HitClipStep],
        current_path: &mut Vec<usize>,
        negative_z: &mut Vec<(
            &'a NodeBlueprint,
            &'a LayoutNode,
            Vec<usize>,
            Vec<super::hit_test::HitClipStep>,
        )>,
        auto_or_zero_z: &mut Vec<(
            &'a NodeBlueprint,
            &'a LayoutNode,
            Vec<usize>,
            bool,
            Vec<super::hit_test::HitClipStep>,
        )>,
        positive_z: &mut Vec<(
            &'a NodeBlueprint,
            &'a LayoutNode,
            Vec<usize>,
            Vec<super::hit_test::HitClipStep>,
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
        inherited_steps: &[super::hit_test::HitClipStep],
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
        inherited_steps: &[super::hit_test::HitClipStep],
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

    /// Dispatches W3C boundary events (`mouseout`, `mouseleave`, `mouseover`, `mouseenter`)
    /// between the previous hover path and the newly active hover path.
    pub fn dispatch_boundary_events(
        &self,
        old_path: Option<&[usize]>,
        new_path: Option<&[usize]>,
        px: f32,
        py: f32,
    ) {
        let old_slice = old_path.unwrap_or(&[]);
        let new_slice = new_path.unwrap_or(&[]);

        let mut common_len = 0;
        if old_path.is_some() && new_path.is_some() {
            while common_len < old_slice.len()
                && common_len < new_slice.len()
                && old_slice[common_len] == new_slice[common_len]
            {
                common_len += 1;
            }
        }

        // Dispatches exit events for nodes no longer hovered (from deepest child up)
        if old_path.is_some() {
            let min_len = if new_path.is_some() {
                common_len + 1
            } else {
                0
            };
            for len in (min_len..=old_slice.len()).rev() {
                let subpath = &old_slice[..len];
                if let Some((bp, layout)) =
                    Self::find_node_by_path(&self.root_blueprint, &self.layout_root, subpath)
                {
                    self.dispatch_node_events(
                        bp,
                        layout,
                        &[
                            strata_dom::EventType::MouseOut,
                            strata_dom::EventType::MouseLeave,
                        ],
                        px,
                        py,
                    );
                }
            }
        }

        // Dispatches enter events for newly hovered nodes (from shallowest ancestor down)
        if new_path.is_some() {
            let start_len = if old_path.is_some() {
                common_len + 1
            } else {
                0
            };
            for len in start_len..=new_slice.len() {
                let subpath = &new_slice[..len];
                if let Some((bp, layout)) =
                    Self::find_node_by_path(&self.root_blueprint, &self.layout_root, subpath)
                {
                    self.dispatch_node_events(
                        bp,
                        layout,
                        &[
                            strata_dom::EventType::MouseOver,
                            strata_dom::EventType::MouseEnter,
                        ],
                        px,
                        py,
                    );
                }
            }
        }
    }

    /// Helper to invoke registered event listeners of specified types on a single blueprint node.
    pub(crate) fn dispatch_node_events(
        &self,
        bp: &NodeBlueprint,
        layout: &LayoutNode,
        event_types: &[strata_dom::EventType],
        px: f32,
        py: f32,
    ) {
        if let NodeBlueprint::Element { attributes, .. } = bp {
            for attr in attributes {
                if let strata_dom::Attribute::EventListener { event, handler } = attr {
                    if event_types.contains(event) {
                        let ev = self.create_mouse_event(
                            *event,
                            px,
                            py,
                            0,
                            0,
                            Some(&layout.geometry.border_box),
                        );
                        handler(ev);
                    }
                }
            }
        }
    }

    /// Checks whether any element along the index path has active hover styles (Tailwind or `<style>`) or boundary handlers.
    pub fn node_path_has_hover_effects(blueprint: &NodeBlueprint, path: &[usize]) -> bool {
        let stylesheets = Self::collect_stylesheets_from_blueprint(blueprint);
        Self::node_path_has_hover_effects_with_sheets(blueprint, path, &stylesheets)
    }

    pub(crate) fn node_path_has_hover_effects_with_sheets(
        blueprint: &NodeBlueprint,
        path: &[usize],
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
    ) -> bool {
        let mut path_nodes: Vec<&NodeBlueprint> = Vec::with_capacity(path.len() + 1);
        let mut cur_bp = blueprint;
        if Self::node_has_hover_effects(cur_bp) {
            return true;
        }
        path_nodes.push(cur_bp);

        for &idx in path {
            match cur_bp {
                NodeBlueprint::Element { children, .. } => {
                    let mut flat = Vec::new();
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                    if idx >= flat.len() {
                        break;
                    }
                    cur_bp = flat[idx];
                }
                NodeBlueprint::Fragment(children) => {
                    let mut flat = Vec::new();
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                    if idx >= flat.len() {
                        break;
                    }
                    cur_bp = flat[idx];
                }
                _ => break,
            }
            if Self::node_has_hover_effects(cur_bp) {
                return true;
            }
            path_nodes.push(cur_bp);
        }

        if stylesheets.is_empty() {
            return false;
        }

        Self::path_nodes_match_stylesheet_hover(&path_nodes, stylesheets)
    }

    /// Returns true if any element in `path_nodes` matches a `:hover`-bearing compound selector in `stylesheets`.
    pub(crate) fn path_nodes_match_stylesheet_hover(
        path_nodes: &[&NodeBlueprint],
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
    ) -> bool {
        let compound_has_hover = |comp: &strata_style::selector::CompoundSelector| {
            comp.parts.iter().any(|p| match p {
                strata_style::selector::SelectorPart::PseudoClass(name) => {
                    let n = name.trim().to_ascii_lowercase();
                    n == "hover" || n.contains(":hover")
                }
                _ => false,
            })
        };

        let probe_state = strata_style::selector::PseudoState {
            is_hovered: true,
            ..Default::default()
        };
        let probe_state_dark = strata_style::selector::PseudoState {
            is_hovered: true,
            is_dark: true,
            ..Default::default()
        };

        for bp in path_nodes {
            if let NodeBlueprint::Element {
                tag,
                classes,
                attributes,
                ..
            } = bp
            {
                if Self::is_style_tag(tag) {
                    continue;
                }
                let tag_str = Self::tag_as_str(tag);
                let (class_vec, id_val, attr_vec) =
                    Self::extract_element_selector_meta(classes, attributes);
                for sheet in stylesheets {
                    for rule in &sheet.rules {
                        for sel in &rule.selectors {
                            if !sel.has_any_hover_pseudo() {
                                continue;
                            }
                            if compound_has_hover(&sel.target)
                                && (sel.target.matches_with_context(
                                    tag_str,
                                    &class_vec,
                                    id_val.as_deref(),
                                    &attr_vec,
                                    &probe_state,
                                    &[],
                                    Some(true),
                                    Some(true),
                                    &[],
                                ) || sel.target.matches_with_context(
                                    tag_str,
                                    &class_vec,
                                    id_val.as_deref(),
                                    &attr_vec,
                                    &probe_state_dark,
                                    &[],
                                    Some(true),
                                    Some(true),
                                    &[],
                                ))
                            {
                                return true;
                            }
                            for (_, step_comp) in &sel.steps {
                                if compound_has_hover(step_comp)
                                    && (step_comp.matches_with_context(
                                        tag_str,
                                        &class_vec,
                                        id_val.as_deref(),
                                        &attr_vec,
                                        &probe_state,
                                        &[],
                                        Some(true),
                                        Some(true),
                                        &[],
                                    ) || step_comp.matches_with_context(
                                        tag_str,
                                        &class_vec,
                                        id_val.as_deref(),
                                        &attr_vec,
                                        &probe_state_dark,
                                        &[],
                                        Some(true),
                                        Some(true),
                                        &[],
                                    ))
                                {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }
        false
    }

    /// Returns true if any element in `path_nodes` matches an `:active`-bearing compound selector in `stylesheets`.
    pub(crate) fn path_nodes_match_stylesheet_active(
        path_nodes: &[&NodeBlueprint],
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
    ) -> bool {
        if stylesheets.is_empty() {
            return false;
        }
        let compound_has_active = |comp: &strata_style::selector::CompoundSelector| {
            comp.parts.iter().any(|p| match p {
                strata_style::selector::SelectorPart::PseudoClass(name) => {
                    let n = name.trim().to_ascii_lowercase();
                    n == "active" || n.contains(":active")
                }
                _ => false,
            })
        };

        let probe_state = strata_style::selector::PseudoState {
            is_hovered: true,
            is_active: true,
            ..Default::default()
        };
        let probe_state_dark = strata_style::selector::PseudoState {
            is_hovered: true,
            is_active: true,
            is_dark: true,
            ..Default::default()
        };

        for bp in path_nodes {
            if let NodeBlueprint::Element {
                tag,
                classes,
                attributes,
                ..
            } = bp
            {
                if Self::is_style_tag(tag) {
                    continue;
                }
                let tag_str = Self::tag_as_str(tag);
                let (class_vec, id_val, attr_vec) =
                    Self::extract_element_selector_meta(classes, attributes);
                for sheet in stylesheets {
                    for rule in &sheet.rules {
                        for sel in &rule.selectors {
                            if compound_has_active(&sel.target)
                                && (sel.target.matches_with_context(
                                    tag_str,
                                    &class_vec,
                                    id_val.as_deref(),
                                    &attr_vec,
                                    &probe_state,
                                    &[],
                                    Some(true),
                                    Some(true),
                                    &[],
                                ) || sel.target.matches_with_context(
                                    tag_str,
                                    &class_vec,
                                    id_val.as_deref(),
                                    &attr_vec,
                                    &probe_state_dark,
                                    &[],
                                    Some(true),
                                    Some(true),
                                    &[],
                                ))
                            {
                                return true;
                            }
                            for (_, step_comp) in &sel.steps {
                                if compound_has_active(step_comp)
                                    && (step_comp.matches_with_context(
                                        tag_str,
                                        &class_vec,
                                        id_val.as_deref(),
                                        &attr_vec,
                                        &probe_state,
                                        &[],
                                        Some(true),
                                        Some(true),
                                        &[],
                                    ) || step_comp.matches_with_context(
                                        tag_str,
                                        &class_vec,
                                        id_val.as_deref(),
                                        &attr_vec,
                                        &probe_state_dark,
                                        &[],
                                        Some(true),
                                        Some(true),
                                        &[],
                                    ))
                                {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }
        false
    }

    /// Returns true if a single blueprint node declares any `active:` / `group-active:` utility classes.
    pub(crate) fn node_has_active_classes(bp: &NodeBlueprint) -> bool {
        if let NodeBlueprint::Element { classes, .. } = bp {
            classes
                .iter()
                .any(|c| c.split_whitespace().any(|tok| tok.contains("active:")))
        } else {
            false
        }
    }

    /// Returns true when `node` carries the Tailwind `"group"` class and any descendant uses `group-hover:`.
    pub(crate) fn subtree_has_group_hover_effects(node: &NodeBlueprint) -> bool {
        fn check(bp: &NodeBlueprint) -> bool {
            match bp {
                NodeBlueprint::Element {
                    classes, children, ..
                } => {
                    let has_gh = classes.iter().any(|c| {
                        strata_style::tailwind::tokenize_classes(c)
                            .into_iter()
                            .any(|tok| {
                                let mut cur = tok;
                                while let (Some(m), rest) =
                                    strata_style::tailwind::split_modifier(cur)
                                {
                                    if m == "group-hover" {
                                        return true;
                                    }
                                    cur = rest;
                                }
                                false
                            })
                    });
                    has_gh || children.iter().any(check)
                }
                NodeBlueprint::Fragment(children) => children.iter().any(check),
                _ => false,
            }
        }
        match node {
            NodeBlueprint::Element {
                classes, children, ..
            } if Self::classes_have_group_marker(classes) => children.iter().any(check),
            _ => false,
        }
    }

    /// Checks if a single blueprint node has hover utility classes (including chained modifiers like `dark:hover:*`),
    /// `.group` descendants with `group-hover:*`, or boundary event listeners.
    pub fn node_has_hover_effects(node: &NodeBlueprint) -> bool {
        match node {
            NodeBlueprint::Element {
                classes,
                attributes,
                ..
            } => {
                let has_hover_class = classes.iter().any(|c| {
                    strata_style::tailwind::tokenize_classes(c)
                        .into_iter()
                        .any(|tok| {
                            let mut cur = tok;
                            while let (Some(m), rest) = strata_style::tailwind::split_modifier(cur)
                            {
                                if m == "hover" {
                                    return true;
                                }
                                cur = rest;
                            }
                            false
                        })
                });
                if has_hover_class {
                    return true;
                }
                if Self::subtree_has_group_hover_effects(node) {
                    return true;
                }
                attributes.iter().any(|attr| match attr {
                    strata_dom::Attribute::EventListener { event, .. } => matches!(
                        event,
                        strata_dom::EventType::MouseEnter
                            | strata_dom::EventType::MouseLeave
                            | strata_dom::EventType::MouseOver
                            | strata_dom::EventType::MouseOut
                    ),
                    _ => false,
                })
            }
            _ => false,
        }
    }

    /// Checks if a single blueprint node has visual hover utility classes (`hover:*`, `dark:hover:*`,
    /// or `.group` descendants with `group-hover:*`), strictly excluding boundary event listeners.
    pub(crate) fn node_has_visual_hover_effects(node: &NodeBlueprint) -> bool {
        match node {
            NodeBlueprint::Element { classes, .. } => {
                let has_hover_class = classes.iter().any(|c| {
                    strata_style::tailwind::tokenize_classes(c)
                        .into_iter()
                        .any(|tok| {
                            let mut cur = tok;
                            while let (Some(m), rest) = strata_style::tailwind::split_modifier(cur)
                            {
                                if m == "hover" {
                                    return true;
                                }
                                cur = rest;
                            }
                            false
                        })
                });
                has_hover_class || Self::subtree_has_group_hover_effects(node)
            }
            _ => false,
        }
    }

    /// Resolves the front-most visual hit-tested node path at `(px, py)` so a single `MouseMove`
    /// can share one hit-test across retained-3D detection, pointer/mouse move listeners, hover
    /// updates, and cursor resolution (R2).
    #[inline]
    pub fn hit_test_visual_path(&self, px: f32, py: f32) -> Option<Vec<usize>> {
        Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py)
    }

    /// O(depth) precomputed-bitflag check for whether any node strictly below `shared_prefix_len`
    /// along `path` has visual `:hover` styles (Tailwind `hover:*`, `.group` with `group-hover:*`,
    /// or matching stylesheet `:hover` rule) — never triggering on bare event listeners.
    pub(crate) fn layout_path_has_visual_hover_effects_from_depth(
        &self,
        path: &[usize],
        shared_prefix_len: Option<usize>,
    ) -> bool {
        let mut cur_layout = &self.layout_root;
        let check_root = shared_prefix_len.is_none();
        if check_root {
            if (cur_layout.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0 {
                if (cur_layout.interaction_flags & strata_layout::NODE_HAS_HOVER_EFFECT) != 0 {
                    return true;
                }
            } else if Self::node_has_visual_hover_effects(&self.root_blueprint)
                || Self::single_node_matches_stylesheet_hover(
                    &self.root_blueprint,
                    &self.cached_stylesheets,
                    &self.stylesheet_index,
                )
            {
                return true;
            }
        }
        let mut fallback_needed = false;
        for (step_idx, &idx) in path.iter().enumerate() {
            let Some(child) = cur_layout.children.get(idx) else {
                break;
            };
            cur_layout = child;
            let depth = step_idx + 1;
            if shared_prefix_len.is_some_and(|shared| depth <= shared) {
                continue;
            }
            if (cur_layout.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0 {
                if (cur_layout.interaction_flags & strata_layout::NODE_HAS_HOVER_EFFECT) != 0 {
                    return true;
                }
            } else {
                fallback_needed = true;
            }
        }
        if !fallback_needed {
            return false;
        }
        // Fallback only when a node lacks precomputed flags (e.g., manually constructed trees).
        let mut cur_bp = &self.root_blueprint;
        for (step_idx, &idx) in path.iter().enumerate() {
            let mut flat = Vec::new();
            match cur_bp {
                NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                }
                _ => break,
            }
            let Some(&next_bp) = flat.get(idx) else {
                break;
            };
            cur_bp = next_bp;
            let depth = step_idx + 1;
            if shared_prefix_len.is_some_and(|shared| depth <= shared) {
                continue;
            }
            if Self::node_has_visual_hover_effects(cur_bp)
                || Self::single_node_matches_stylesheet_hover(
                    cur_bp,
                    &self.cached_stylesheets,
                    &self.stylesheet_index,
                )
            {
                return true;
            }
        }
        false
    }

    /// O(depth) precomputed-bitflag check for whether any node strictly below `shared_prefix_len`
    /// along `path` has `:hover` styles that can alter layout geometry.
    pub(crate) fn layout_path_hover_affects_layout_from_depth(
        &self,
        path: &[usize],
        shared_prefix_len: Option<usize>,
    ) -> bool {
        let mut cur_layout = &self.layout_root;
        let check_root = shared_prefix_len.is_none();
        let mut needs_group_check_depths: Vec<usize> = Vec::new();
        let mut fallback_needed = false;

        if check_root {
            if (cur_layout.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0 {
                if (cur_layout.interaction_flags & strata_layout::NODE_HOVER_AFFECTS_LAYOUT) != 0 {
                    return true;
                }
                if (cur_layout.interaction_flags
                    & (strata_layout::NODE_HAS_GROUP_MARKER
                        | strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT))
                    == (strata_layout::NODE_HAS_GROUP_MARKER
                        | strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT)
                {
                    needs_group_check_depths.push(0);
                }
            } else {
                fallback_needed = true;
            }
        }
        for (step_idx, &idx) in path.iter().enumerate() {
            let Some(child) = cur_layout.children.get(idx) else {
                break;
            };
            cur_layout = child;
            let depth = step_idx + 1;
            if shared_prefix_len.is_some_and(|shared| depth <= shared) {
                continue;
            }
            if (cur_layout.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0 {
                if (cur_layout.interaction_flags & strata_layout::NODE_HOVER_AFFECTS_LAYOUT) != 0 {
                    return true;
                }
                if (cur_layout.interaction_flags
                    & (strata_layout::NODE_HAS_GROUP_MARKER
                        | strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT))
                    == (strata_layout::NODE_HAS_GROUP_MARKER
                        | strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT)
                {
                    needs_group_check_depths.push(depth);
                }
            } else {
                fallback_needed = true;
            }
        }
        if fallback_needed {
            return Self::path_hover_affects_layout_with_sheets(
                &self.root_blueprint,
                path,
                &self.cached_stylesheets,
                &self.stylesheet_index,
            );
        }
        for depth in needs_group_check_depths {
            if let Some(bp) = Self::find_blueprint_at_path(&self.root_blueprint, &path[..depth]) {
                if Self::subtree_group_hover_affects_layout(bp) {
                    return true;
                }
            }
        }
        false
    }

    /// Continuously updates hover state from pointer coordinates.
    /// Dispatches boundary events and restyles paint-only hover subtrees without rebuilding on no-op listeners.
    /// Returns true if the hover target changed and a repaint or rebuild is required.
    pub fn update_hover(&mut self, px: f32, py: f32) -> bool {
        let new_path = Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py);
        self.update_hover_with_hit(px, py, new_path)
    }

    /// Shared-hit variant of [`Self::update_hover`] that reuses a precomputed visual hit-test path
    /// (R2) and evaluates hover boundary listeners in a signal-aware manner (R1) so no-op
    /// `onmouseenter`/`onmouseleave`/`onmouseover`/`onmouseout` handlers never trigger full rebuilds
    /// or fail `HoverFastPath`.
    pub fn update_hover_with_hit(
        &mut self,
        px: f32,
        py: f32,
        new_path: Option<Vec<usize>>,
    ) -> bool {
        self.last_mouse_pos = (px, py);
        if new_path == self.current_hover_path {
            if self.hover_tooltip_since.is_some() && !self.hover_tooltip_visible {
                self.hover_tooltip_anchor = (px, py);
            }
            return false;
        }

        let old_path = self.current_hover_path.take();
        self.current_hover_path = new_path.clone();

        let signals_before = strata_dom::reactive::has_dirty_signals();
        let focus_cmds_before = strata_dom::has_pending_focus_commands();
        let canvas2d_before = strata_dom::has_canvas2d_dirty();

        let listener_start = std::time::Instant::now();
        self.dispatch_boundary_events(old_path.as_deref(), new_path.as_deref(), px, py);
        self.frame_profile.dom_listener += listener_start.elapsed();

        let signals_mutated = !signals_before && strata_dom::reactive::has_dirty_signals();
        let focus_mutated = !focus_cmds_before && strata_dom::has_pending_focus_commands();
        let canvas2d_mutated = !canvas2d_before && strata_dom::has_canvas2d_dirty();
        let dynamic_text_mutated = self.sync_dynamic_text();
        if canvas2d_mutated {
            self.mark_canvas2d_dirty();
        }
        let listener_mutated_app = signals_mutated || focus_mutated || dynamic_text_mutated;

        let tooltip_changed = self.sync_hover_tooltip(px, py);

        // When both old and new hover paths exist and no sibling `:hover` combinator is active,
        // every ancestor along their longest common prefix remained `:hover` before AND after.
        // Only nodes strictly below the shared prefix flipped `:hover` state, eliminating
        // spurious repaints when moving between static children inside a hovered button or modal.
        let shared_prefix_len = match (old_path.as_deref(), new_path.as_deref()) {
            (Some(op), Some(np)) if !self.stylesheet_index.has_sibling_hover_rule => {
                Some(op.iter().zip(np.iter()).take_while(|(a, b)| a == b).count())
            }
            _ => None,
        };

        let restyle_start = std::time::Instant::now();
        let old_has_effects = old_path
            .as_deref()
            .is_some_and(|p| self.layout_path_has_visual_hover_effects_from_depth(p, shared_prefix_len));
        let new_has_effects = new_path
            .as_deref()
            .is_some_and(|p| self.layout_path_has_visual_hover_effects_from_depth(p, shared_prefix_len));

        if old_has_effects || new_has_effects {
            let layout_required = old_path.as_deref().is_some_and(|p| {
                self.layout_path_hover_affects_layout_from_depth(p, shared_prefix_len)
            }) || new_path.as_deref().is_some_and(|p| {
                self.layout_path_hover_affects_layout_from_depth(p, shared_prefix_len)
            });
            if layout_required {
                self.hover_paint_only = false;
                self.last_hover_fast_path_used = false;
                self.last_hover_fast_path_bailout = Some("HoverAffectsLayout".to_string());
                self.last_rebuild_reason =
                    RebuildReason::HoverFastPathFailed("HoverAffectsLayout".to_string());
                self.rebuild_layout_tree();
                self.frame_profile.hover_restyle += restyle_start.elapsed();
            } else {
                // Paint-only hover (even if boundary listeners existed, as long as they did not
                // mutate layout-affecting app state; if they mutated signals, caller runs update_view).
                self.hover_paint_only = !listener_mutated_app;
                let hover_start = std::time::Instant::now();
                let fast_ok = self.restyle_hover_subtrees_fast_with_skip(
                    if old_has_effects {
                        old_path.as_deref()
                    } else {
                        None
                    },
                    if new_has_effects {
                        new_path.as_deref()
                    } else {
                        None
                    },
                    shared_prefix_len,
                );
                self.last_hover_fast_path_used = fast_ok;
                if fast_ok {
                    self.last_hover_fast_path_bailout = None;
                    self.last_rebuild_reason = RebuildReason::HoverFastPath;
                } else {
                    if let Some(ref reason) = self.last_hover_fast_path_bailout {
                        self.last_rebuild_reason =
                            RebuildReason::HoverFastPathFailed(reason.clone());
                    }
                    self.restyle_for_hover_paint();
                }
                let elapsed = hover_start.elapsed();
                self.frame_profile.style_cascade += elapsed;
                self.frame_profile.hover_restyle += restyle_start.elapsed();
                if perf_logging_enabled() {
                    perf_log_ms(
                        "hover_repaint",
                        hover_start,
                        if fast_ok {
                            "paint-only hover (fast)"
                        } else {
                            "paint-only hover (full)"
                        },
                    );
                }
            }
            true
        } else if listener_mutated_app {
            self.hover_paint_only = false;
            self.frame_profile.hover_restyle += restyle_start.elapsed();
            true
        } else if tooltip_changed {
            self.hover_paint_only = true;
            self.compile_display_list_preserving_damage(None, true);
            self.frame_profile.hover_restyle += restyle_start.elapsed();
            true
        } else {
            self.hover_paint_only = false;
            false
        }
    }

    /// Re-applies hover/active styles, synchronizes CSS transitions, and recompiles paint commands without re-running layout when paint-only.
    ///
    /// Paint-only hover variants (`hover:bg-*`, `hover:text-*`, `hover:underline`,
    /// shadows, opacity, `<style>` `:hover` color/background rules) do not change box geometry.
    /// Rebuilding the tree carries the new styles; the previous geometry, line boxes, and inline item streams
    /// are transplanted so the display list can be recompiled immediately.
    pub fn restyle_for_hover_paint(&mut self) {
        self.capture_previous_node_sizes();
        let ctx = self.interaction_context();
        let new_tree = Self::build_layout_tree_with_interaction(&self.root_blueprint, &ctx);
        self.last_built_is_mouse_down = self.is_mouse_down;
        let mut previous = std::mem::replace(&mut self.layout_root, new_tree);
        let transplanted = Self::transplant_layout_state(&mut previous, &mut self.layout_root);
        let now_ms = self.now_ms();
        self.sync_tree_animations(now_ms);
        let mut layout_node_ids = self.transition_manager.layout_affecting_node_ids();
        layout_node_ids.extend(self.animation_manager.layout_affecting_node_ids());
        let has_layout_transition = self.transition_manager.has_layout_affecting_transitions()
            || self.animation_manager.has_layout_affecting_animations();
        if transplanted && !has_layout_transition {
            strata_layout::box_model::refresh_inline_fragment_styles(&mut self.layout_root);
        } else {
            if transplanted {
                self.unapply_scroll_offsets();
            } else {
                self.applied_scroll_offsets.clear();
                self.applied_portal_offsets.clear();
            }
            if has_layout_transition {
                self.invalidate_layout_for_node_ids(&layout_node_ids);
            }
            let localized_layout = if let Some(ref path) = self.current_hover_path {
                self.layout_root.compute_subgrid_or_boundary_layout(path)
            } else {
                false
            };
            if !localized_layout {
                self.layout_root
                    .compute_layout(self.viewport_width, self.viewport_height);
            }
            Self::sync_layout_to_ir(&self.layout_root, &mut self.ir_graph);
            self.layout_computations += 1;
            self.apply_viewport_clamps();
            self.apply_scroll_offsets();
        }
        self.sync_active_input_layout();
        self.compile_display_list_preserving_damage(None, transplanted && !has_layout_transition);
    }

    /// Returns true if a single blueprint element matches any `:hover` rule in `stylesheets`
    /// (fast-rejected in O(1) via `index`'s Bloom filter).
    pub(crate) fn single_node_matches_stylesheet_hover(
        bp: &NodeBlueprint,
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        index: &StylesheetSelectorIndex,
    ) -> bool {
        if stylesheets.is_empty() || !index.has_any_hover_rule {
            return false;
        }
        let NodeBlueprint::Element {
            tag,
            classes,
            attributes,
            ..
        } = bp
        else {
            return false;
        };
        if Self::is_style_tag(tag) {
            return false;
        }
        let tag_str = Self::tag_as_str(tag);
        let (class_vec, id_val, _) = Self::extract_element_selector_meta(classes, attributes);
        if !index.node_may_match_hover(tag_str, id_val.as_deref(), &class_vec) {
            return false;
        }
        Self::path_nodes_match_stylesheet_hover(&[bp], stylesheets)
    }

    /// Bloom-filter-accelerated variant of [`Self::node_path_has_hover_effects_with_sheets`].
    #[allow(dead_code)]
    pub(crate) fn node_path_has_hover_effects_with_index(
        blueprint: &NodeBlueprint,
        path: &[usize],
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        index: &StylesheetSelectorIndex,
    ) -> bool {
        Self::node_path_has_hover_effects_from_depth(blueprint, path, None, stylesheets, index)
    }

    /// Checks whether any node along `path` whose `:hover` state actually changed (strictly below
    /// `shared_prefix_len` when both old and new paths share an unchanged hovered ancestor prefix,
    /// or from root when `None`) has hover styles, `group-hover:` effects, or boundary listeners.
    #[allow(dead_code)]
    pub(crate) fn node_path_has_hover_effects_from_depth(
        blueprint: &NodeBlueprint,
        path: &[usize],
        shared_prefix_len: Option<usize>,
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        index: &StylesheetSelectorIndex,
    ) -> bool {
        let mut diverging_nodes: Vec<&NodeBlueprint> = Vec::with_capacity(path.len() + 1);
        let mut cur_bp = blueprint;
        let check_root = shared_prefix_len.is_none();
        if check_root {
            if Self::node_has_hover_effects(cur_bp) {
                return true;
            }
            diverging_nodes.push(cur_bp);
        } else if Self::node_has_bubbling_hover_listeners(cur_bp) {
            return true;
        }

        for (step_idx, &idx) in path.iter().enumerate() {
            match cur_bp {
                NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                    let mut flat = Vec::new();
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                    if idx >= flat.len() {
                        break;
                    }
                    cur_bp = flat[idx];
                }
                _ => break,
            }
            let depth = step_idx + 1;
            let in_diverging_suffix = shared_prefix_len.is_none_or(|shared| depth > shared);
            if in_diverging_suffix {
                if Self::node_has_hover_effects(cur_bp) {
                    return true;
                }
                diverging_nodes.push(cur_bp);
            } else if Self::node_has_bubbling_hover_listeners(cur_bp) {
                return true;
            }
        }

        if stylesheets.is_empty() || !index.has_any_hover_rule || diverging_nodes.is_empty() {
            return false;
        }

        for bp in &diverging_nodes {
            if Self::single_node_matches_stylesheet_hover(bp, stylesheets, index) {
                return true;
            }
        }
        false
    }

    #[inline]
    #[allow(dead_code)]
    fn node_has_bubbling_hover_listeners(node: &NodeBlueprint) -> bool {
        match node {
            NodeBlueprint::Element { attributes, .. } => attributes.iter().any(|attr| match attr {
                strata_dom::Attribute::EventListener { event, .. } => matches!(
                    event,
                    strata_dom::EventType::MouseOver | strata_dom::EventType::MouseOut
                ),
                _ => false,
            }),
            _ => false,
        }
    }

    /// Fast paint-only hover restyle that updates only the diverging subtrees along
    /// `old_path` and `new_path`, supporting static `<style>` sheets (`:root` variables,
    /// `.class:hover`, `.parent:hover .child`), `group-hover:`, and unrelated active transitions.
    pub(crate) fn restyle_hover_subtrees_fast(
        &mut self,
        old_path: Option<&[usize]>,
        new_path: Option<&[usize]>,
    ) -> bool {
        self.restyle_interaction_subtrees_fast_with_skip(old_path, new_path, false, None)
    }

    pub(crate) fn restyle_hover_subtrees_fast_with_skip(
        &mut self,
        old_path: Option<&[usize]>,
        new_path: Option<&[usize]>,
        shared_prefix_len: Option<usize>,
    ) -> bool {
        self.restyle_interaction_subtrees_fast_with_skip(
            old_path,
            new_path,
            false,
            shared_prefix_len,
        )
    }

    pub(crate) fn restyle_interaction_subtrees_fast(
        &mut self,
        old_path: Option<&[usize]>,
        new_path: Option<&[usize]>,
        include_active: bool,
    ) -> bool {
        self.restyle_interaction_subtrees_fast_with_skip(old_path, new_path, include_active, None)
    }

    pub(crate) fn restyle_interaction_subtrees_fast_with_skip(
        &mut self,
        old_path: Option<&[usize]>,
        new_path: Option<&[usize]>,
        include_active: bool,
        shared_prefix_len: Option<usize>,
    ) -> bool {
        let root_hover_flipped = include_active || shared_prefix_len.is_none();
        let root_has_effect = if (self.layout_root.interaction_flags
            & strata_layout::NODE_INTERACTION_FLAGS_VALID)
            != 0
        {
            (self.layout_root.interaction_flags & strata_layout::NODE_HAS_HOVER_EFFECT) != 0
                || (include_active
                    && (self.layout_root.interaction_flags & strata_layout::NODE_HAS_ACTIVE_EFFECT)
                        != 0)
        } else {
            Self::node_has_visual_hover_effects(&self.root_blueprint)
                || Self::single_node_matches_stylesheet_hover(
                    &self.root_blueprint,
                    &self.cached_stylesheets,
                    &self.stylesheet_index,
                )
                || (include_active
                    && (Self::node_has_active_classes(&self.root_blueprint)
                        || Self::path_nodes_match_stylesheet_active(
                            &[&self.root_blueprint],
                            &self.cached_stylesheets,
                        )))
        };
        if root_hover_flipped && root_has_effect {
            self.last_hover_fast_path_bailout = Some("RootHasHoverEffects".to_string());
            return false;
        }
        if self.stylesheet_index.has_sibling_hover_rule {
            self.last_hover_fast_path_bailout =
                Some("StylesheetSiblingHoverCombinator".to_string());
            return false;
        }

        let skip_shared_depth = if include_active {
            0
        } else {
            shared_prefix_len.unwrap_or(0)
        };

        fn subtree_has_animations(node: &LayoutNode) -> bool {
            if !node.style.animations.is_empty() {
                return true;
            }
            node.children.iter().any(subtree_has_animations)
        }

        fn subtree_has_transitions(node: &LayoutNode) -> bool {
            if !node.style.transitions.is_empty() || node.active_transitions {
                return true;
            }
            node.children.iter().any(subtree_has_transitions)
        }

        #[allow(clippy::too_many_arguments)]
        fn restyle_one_path(
            bp_root: &NodeBlueprint,
            layout_root: &mut LayoutNode,
            target_path: &[usize],
            include_active: bool,
            skip_shared_depth: usize,
            ctx: &InteractionContext,
            stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
            sheet_index: &StylesheetSelectorIndex,
            path_node_ids: &std::collections::HashMap<Vec<usize>, u64>,
            base_node_styles: &std::collections::HashMap<u64, ComputedStyle>,
            restyled_paths: &mut Vec<(Vec<usize>, bool, Option<strata_layout::Rect>)>,
            bailout: &mut Option<String>,
        ) -> bool {
            let mut cur_bp = bp_root;
            let mut cur_layout = layout_root;
            let mut prefix = Vec::with_capacity(target_path.len());
            let mut ancestor_stack: Vec<(&NodeBlueprint, (bool, bool, bool))> =
                Vec::with_capacity(target_path.len() + 1);
            let mut group_state = (false, false, false);

            for &idx in target_path {
                // Push current node onto ancestor stack before descending to its child.
                let next_group_state = if let NodeBlueprint::Element { classes, .. } = cur_bp {
                    if AppRuntime::classes_have_group_marker(classes) {
                        let self_hovered = ctx.hovered_path.is_some_and(|h| h.starts_with(&prefix));
                        let self_focused = ctx.focused_path.is_some_and(|f| f.starts_with(&prefix));
                        let self_active = self_hovered && ctx.is_mouse_down;
                        (
                            group_state.0 || self_hovered,
                            group_state.1 || self_focused,
                            group_state.2 || self_active,
                        )
                    } else {
                        group_state
                    }
                } else {
                    group_state
                };
                ancestor_stack.push((cur_bp, group_state));

                let mut flat = Vec::new();
                match cur_bp {
                    NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                        for c in children {
                            AppRuntime::flatten_blueprints(c, &mut flat);
                        }
                    }
                    _ => {
                        *bailout = Some("PathNotElement".to_string());
                        return false;
                    }
                }
                if idx >= flat.len() || idx >= cur_layout.children.len() {
                    *bailout = Some("PathIndexOutOfBounds".to_string());
                    return false;
                }
                let child_bp = flat[idx];
                let parent_base_style = path_node_ids
                    .get(&prefix)
                    .and_then(|id| base_node_styles.get(id))
                    .cloned();
                prefix.push(idx);

                // If an ancestor of this path was already restyled in this pass (e.g. shared
                // hover ancestor between old_path and new_path), we are already up to date.
                if restyled_paths
                    .iter()
                    .any(|(rp, _, _)| prefix.starts_with(rp.as_slice()))
                {
                    return true;
                }

                // Skip shared unchanged hover ancestors (prefix.len() <= skip_shared_depth) so
                // hovering between buttons inside a hoverable panel or portal only restyles the
                // diverging buttons themselves. Use O(1) precomputed `interaction_flags` when valid.
                let child_flags = cur_layout.children[idx].interaction_flags;
                let node_has_effect = prefix.len() > skip_shared_depth
                    && if (child_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0 {
                        (child_flags & strata_layout::NODE_HAS_HOVER_EFFECT) != 0
                            || (include_active
                                && (child_flags & strata_layout::NODE_HAS_ACTIVE_EFFECT) != 0)
                    } else {
                        AppRuntime::node_has_visual_hover_effects(child_bp)
                            || AppRuntime::single_node_matches_stylesheet_hover(
                                child_bp,
                                stylesheets,
                                sheet_index,
                            )
                            || (include_active
                                && (AppRuntime::node_has_active_classes(child_bp)
                                    || AppRuntime::path_nodes_match_stylesheet_active(
                                        &[child_bp],
                                        stylesheets,
                                    )))
                    };
                if node_has_effect {
                    let parent_style =
                        parent_base_style.unwrap_or_else(|| cur_layout.style.clone());
                    let child_layout = &mut cur_layout.children[idx];
                    if subtree_has_animations(child_layout) {
                        *bailout = Some("SubtreeHasKeyframeAnimation".to_string());
                        return false;
                    }
                    let pre_damage = AppRuntime::compute_node_paint_damage_rect(child_layout);
                    let has_trans = subtree_has_transitions(child_layout);
                    let mut ancestors_meta = AppRuntime::materialize_ancestor_metas(
                        &ancestor_stack,
                        &prefix,
                        ctx,
                        stylesheets,
                        sheet_index,
                    );
                    let preceding_sibs = if !stylesheets.is_empty()
                        && sheet_index.has_sibling_combinator_or_positional_rules
                        && idx > 0
                    {
                        let parent_path = &prefix[..prefix.len() - 1];
                        let mut sib_path = Vec::with_capacity(prefix.len());
                        sib_path.extend_from_slice(parent_path);
                        sib_path.push(0);
                        let mut sibs = Vec::with_capacity(idx);
                        for (j, sib_bp) in flat[..idx].iter().enumerate() {
                            if let Some(last) = sib_path.last_mut() {
                                *last = j;
                            }
                            if let Some(meta) = AppRuntime::materialize_cascade_meta(
                                sib_bp,
                                &sib_path,
                                ctx,
                                next_group_state,
                            ) {
                                sibs.push(meta);
                            }
                        }
                        sibs
                    } else {
                        Vec::new()
                    };
                    let is_last_elem = flat.iter().rposition(|bp| {
                        matches!(bp, NodeBlueprint::Element { tag, .. } if !AppRuntime::is_style_tag(tag))
                    }) == Some(idx);

                    let mut rebuilt = AppRuntime::build_layout_tree_full(
                        child_bp,
                        Some(&parent_style),
                        &mut prefix,
                        ctx,
                        stylesheets,
                        &mut ancestors_meta,
                        &preceding_sibs,
                        is_last_elem,
                        next_group_state,
                    );
                    if !AppRuntime::transplant_layout_state(child_layout, &mut rebuilt) {
                        *bailout = Some("TransplantMismatch".to_string());
                        return false;
                    }
                    *child_layout = rebuilt;
                    restyled_paths.push((prefix.clone(), has_trans, pre_damage));
                    return true;
                }
                cur_bp = child_bp;
                cur_layout = &mut cur_layout.children[idx];
                group_state = next_group_state;
            }
            true
        }

        let hovered_owned = self.current_hover_path.clone();
        let focused_owned = self.current_focus_path.clone();
        let ctx = InteractionContext {
            hovered_path: hovered_owned.as_deref(),
            focused_path: focused_owned.as_deref(),
            is_mouse_down: self.is_mouse_down,
            is_dark_mode: self.is_dark_mode,
        };
        let mut restyled_paths: Vec<(Vec<usize>, bool, Option<strata_layout::Rect>)> = Vec::new();
        let mut bailout: Option<String> = None;

        if let Some(p) = old_path {
            if !restyle_one_path(
                &self.root_blueprint,
                &mut self.layout_root,
                p,
                include_active,
                skip_shared_depth,
                &ctx,
                &self.cached_stylesheets,
                &self.stylesheet_index,
                &self.path_node_ids,
                &self.base_node_styles,
                &mut restyled_paths,
                &mut bailout,
            ) {
                self.last_hover_fast_path_bailout = bailout;
                return false;
            }
        }
        if let Some(p) = new_path {
            if !restyle_one_path(
                &self.root_blueprint,
                &mut self.layout_root,
                p,
                include_active,
                skip_shared_depth,
                &ctx,
                &self.cached_stylesheets,
                &self.stylesheet_index,
                &self.path_node_ids,
                &self.base_node_styles,
                &mut restyled_paths,
                &mut bailout,
            ) {
                self.last_hover_fast_path_bailout = bailout;
                return false;
            }
        }

        // Sync paint-only transitions strictly on restyled subtrees BEFORE refreshing
        // inline fragment styles so frame 0 paints the interpolated start color rather
        // than flashing the final target text color.
        let now_ms = self.now_ms();
        let anims_active = self.had_active_animations || self.has_active_animations();
        for (path, has_trans, _) in &restyled_paths {
            if *has_trans {
                self.sync_subtree_paint_transitions(path, now_ms);
            } else if anims_active {
                self.sync_subtree_base_styles(path);
            }
        }
        let mut all_damage_known = !restyled_paths.is_empty();
        let mut damage_rects = Vec::with_capacity(restyled_paths.len() * 2);
        for (path, _, pre_damage) in &restyled_paths {
            if let Some(node) = Self::find_layout_node_mut(&mut self.layout_root, path) {
                strata_layout::box_model::refresh_inline_fragment_styles(node);
            }
            if all_damage_known {
                match (
                    *pre_damage,
                    Self::get_layout_node(&self.layout_root, path)
                        .and_then(Self::compute_node_paint_damage_rect),
                ) {
                    (Some(pre), Some(post)) => {
                        let x1 = pre.x.min(post.x);
                        let y1 = pre.y.min(post.y);
                        let x2 = (pre.x + pre.width).max(post.x + post.width);
                        let y2 = (pre.y + pre.height).max(post.y + post.height);
                        damage_rects.push(strata_layout::Rect::new(
                            x1,
                            y1,
                            (x2 - x1).max(0.0),
                            (y2 - y1).max(0.0),
                        ));
                    }
                    _ => {
                        all_damage_known = false;
                    }
                }
            }
        }

        self.last_built_is_mouse_down = self.is_mouse_down;
        self.last_hover_fast_path_bailout = None;
        self.sync_active_input_layout();

        let restyled_only_paths: Vec<Vec<usize>> =
            restyled_paths.into_iter().map(|(p, _, _)| p).collect();
        let damage_opt = if all_damage_known && !damage_rects.is_empty() {
            Some(damage_rects)
        } else {
            None
        };
        if !self.try_patch_display_list_for_restyled_paths(&restyled_only_paths, damage_opt.clone())
        {
            self.compile_display_list_preserving_damage(damage_opt, true);
        }
        true
    }

    /// Returns `true` when the currently hovered path matches any `active:` utility class
    /// or stylesheet `:active` rule that can visually respond to pointer press/release.
    pub(crate) fn path_has_active_styles(&self) -> bool {
        let Some(ref path) = self.current_hover_path else {
            return false;
        };
        let mut cur_layout = &self.layout_root;
        let mut all_flags_valid =
            (cur_layout.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0;
        if all_flags_valid
            && (cur_layout.interaction_flags & strata_layout::NODE_HAS_ACTIVE_EFFECT) != 0
        {
            return true;
        }
        for &idx in path {
            let Some(child) = cur_layout.children.get(idx) else {
                break;
            };
            cur_layout = child;
            if (cur_layout.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0 {
                if (cur_layout.interaction_flags & strata_layout::NODE_HAS_ACTIVE_EFFECT) != 0 {
                    return true;
                }
            } else {
                all_flags_valid = false;
            }
        }
        if all_flags_valid {
            return false;
        }
        let mut path_nodes: Vec<&NodeBlueprint> = Vec::with_capacity(path.len() + 1);
        let mut cur_bp = &self.root_blueprint;
        if Self::node_has_active_classes(cur_bp) {
            return true;
        }
        path_nodes.push(cur_bp);
        for &idx in path {
            let mut flat = Vec::new();
            match cur_bp {
                NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                }
                _ => break,
            }
            if idx >= flat.len() {
                break;
            }
            cur_bp = flat[idx];
            if Self::node_has_active_classes(cur_bp) {
                return true;
            }
            path_nodes.push(cur_bp);
        }
        Self::path_nodes_match_stylesheet_active(&path_nodes, &self.cached_stylesheets)
    }

    /// Re-applies `:active` styles only when the hovered path can visually react
    /// to pointer press/release, returning `true` if a repaint is needed.
    pub fn restyle_for_active_change(&mut self) -> bool {
        if !self.path_has_active_styles() {
            return false;
        }
        let hovered = self.current_hover_path.clone();
        if self.restyle_interaction_subtrees_fast(None, hovered.as_deref(), true) {
            return true;
        }
        self.restyle_for_hover_paint();
        true
    }

    /// Copies resolved geometry and text state from a previous tree into a newly styled tree.
    pub(crate) fn transplant_layout_state(
        previous: &mut LayoutNode,
        next: &mut LayoutNode,
    ) -> bool {
        if previous.children.len() != next.children.len() {
            return false;
        }
        next.geometry = previous.geometry;
        next.line_boxes = std::mem::take(&mut previous.line_boxes);
        next.inline_items = std::mem::take(&mut previous.inline_items);
        next.layout_cache = previous.layout_cache;
        next.measure_cache = previous.measure_cache;
        next.intrinsic_cache = previous.intrinsic_cache.clone();
        next.last_child_layout_content = previous.last_child_layout_content;
        next.children_layout_clean = previous.children_layout_clean;
        next.last_preserved_box = previous.last_preserved_box;
        next.applied_relative_offset = previous.applied_relative_offset;
        next.subtree_hit_flags = previous.subtree_hit_flags;
        next.subtree_bounds = previous.subtree_bounds;
        for (prev_child, next_child) in previous.children.iter_mut().zip(next.children.iter_mut()) {
            if !Self::transplant_layout_state(prev_child, next_child) {
                return false;
            }
        }
        true
    }

    /// Returns true when any element on the path has mouse boundary listeners.
    #[allow(dead_code)]
    pub(crate) fn path_has_hover_listeners(blueprint: &NodeBlueprint, path: &[usize]) -> bool {
        Self::path_has_hover_listeners_from_depth(blueprint, path, None)
    }

    /// Returns true when any diverging element (strictly below `shared_prefix_len`) carries
    /// `mouseenter`/`mouseleave` listeners, or any element along `path` carries bubbling
    /// `mouseover`/`mouseout` listeners.
    #[allow(dead_code)]
    pub(crate) fn path_has_hover_listeners_from_depth(
        blueprint: &NodeBlueprint,
        path: &[usize],
        shared_prefix_len: Option<usize>,
    ) -> bool {
        let mut current = blueprint;
        let check_root = shared_prefix_len.is_none();
        if if check_root {
            Self::node_has_hover_listeners(current)
        } else {
            Self::node_has_bubbling_hover_listeners(current)
        } {
            return true;
        }
        for (step_idx, &idx) in path.iter().enumerate() {
            let mut flat = Vec::new();
            match current {
                NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                    for child in children {
                        Self::flatten_blueprints(child, &mut flat);
                    }
                }
                _ => return false,
            }
            if idx >= flat.len() {
                return false;
            }
            current = flat[idx];
            let depth = step_idx + 1;
            let in_diverging_suffix = shared_prefix_len.is_none_or(|shared| depth > shared);
            if if in_diverging_suffix {
                Self::node_has_hover_listeners(current)
            } else {
                Self::node_has_bubbling_hover_listeners(current)
            } {
                return true;
            }
        }
        false
    }

    #[allow(dead_code)]
    pub(crate) fn node_has_hover_listeners(node: &NodeBlueprint) -> bool {
        match node {
            NodeBlueprint::Element { attributes, .. } => attributes.iter().any(|attr| match attr {
                strata_dom::Attribute::EventListener { event, .. } => matches!(
                    event,
                    strata_dom::EventType::MouseEnter
                        | strata_dom::EventType::MouseLeave
                        | strata_dom::EventType::MouseOver
                        | strata_dom::EventType::MouseOut
                ),
                _ => false,
            }),
            _ => false,
        }
    }

    /// Clears any active hover state when the pointer departs the window surface.
    pub fn clear_hover(&mut self) -> bool {
        if self.current_hover_path.is_none() {
            if self.dismiss_hover_tooltip() {
                self.hover_paint_only = true;
                self.compile_display_list_preserving_damage(None, true);
                return true;
            }
            return false;
        }
        let old_path = self.current_hover_path.take();
        let signals_before = strata_dom::reactive::has_dirty_signals();
        let focus_cmds_before = strata_dom::has_pending_focus_commands();
        let canvas2d_before = strata_dom::has_canvas2d_dirty();
        self.dispatch_boundary_events(
            old_path.as_deref(),
            None,
            self.last_mouse_pos.0,
            self.last_mouse_pos.1,
        );
        let signals_mutated = !signals_before && strata_dom::reactive::has_dirty_signals();
        let focus_mutated = !focus_cmds_before && strata_dom::has_pending_focus_commands();
        let canvas2d_mutated = !canvas2d_before && strata_dom::has_canvas2d_dirty();
        let dynamic_text_mutated = self.sync_dynamic_text();
        if canvas2d_mutated {
            self.mark_canvas2d_dirty();
        }
        let listener_mutated_app = signals_mutated || focus_mutated || dynamic_text_mutated;

        let tooltip_dismissed = self.dismiss_hover_tooltip();
        let old_has_effects = old_path
            .as_deref()
            .is_some_and(|p| self.layout_path_has_visual_hover_effects_from_depth(p, None));
        if old_has_effects {
            let layout_required = old_path
                .as_deref()
                .is_some_and(|p| self.layout_path_hover_affects_layout_from_depth(p, None));
            if layout_required {
                self.hover_paint_only = false;
                self.last_hover_fast_path_used = false;
                self.last_hover_fast_path_bailout = Some("HoverAffectsLayout".to_string());
                self.rebuild_layout_tree();
            } else {
                self.hover_paint_only = !listener_mutated_app;
                let hover_start = std::time::Instant::now();
                let fast_ok = self.restyle_hover_subtrees_fast(old_path.as_deref(), None);
                self.last_hover_fast_path_used = fast_ok;
                if !fast_ok {
                    self.restyle_for_hover_paint();
                }
                self.frame_profile.style_cascade += hover_start.elapsed();
                if perf_logging_enabled() {
                    perf_log_ms(
                        "hover_repaint",
                        hover_start,
                        if fast_ok {
                            "paint-only clear_hover (fast)"
                        } else {
                            "paint-only clear_hover (full)"
                        },
                    );
                }
            }
            true
        } else if listener_mutated_app {
            self.hover_paint_only = false;
            true
        } else if tooltip_dismissed {
            self.hover_paint_only = true;
            self.compile_display_list_preserving_damage(None, true);
            true
        } else {
            self.hover_paint_only = false;
            false
        }
    }

    /// Resolves the nearest native tooltip text along `path` (deepest hovered element up to root).
    /// Prefers non-empty `title` attributes, falling back to non-empty `alt` attributes on
    /// `<button>` and `<img>` elements when no `title` is present along the hovered chain.
    pub(crate) fn resolve_hover_tooltip(
        blueprint: &NodeBlueprint,
        path: &[usize],
    ) -> Option<(Vec<usize>, String)> {
        let mut chain: Vec<(Vec<usize>, &NodeBlueprint)> = Vec::with_capacity(path.len() + 1);
        let mut current = blueprint;
        let mut prefix = Vec::with_capacity(path.len());
        chain.push((prefix.clone(), current));
        for &idx in path {
            let mut flat = Vec::new();
            match current {
                NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                    for child in children {
                        Self::flatten_blueprints(child, &mut flat);
                    }
                }
                _ => break,
            }
            if idx >= flat.len() {
                break;
            }
            current = flat[idx];
            prefix.push(idx);
            chain.push((prefix.clone(), current));
        }

        // Pass 1: explicit non-empty `title` attribute (deepest wins).
        for (node_path, node) in chain.iter().rev() {
            if let NodeBlueprint::Element { attributes, .. } = node {
                for attr in attributes {
                    if let strata_dom::Attribute::Property { key, value } = attr {
                        if key.eq_ignore_ascii_case("title") {
                            let trimmed = value.trim();
                            if !trimmed.is_empty() {
                                return Some((node_path.clone(), trimmed.to_string()));
                            }
                        }
                    }
                }
            }
        }

        // Pass 2: fallback to non-empty `alt` attribute on `<button>` or `<img>`.
        for (node_path, node) in chain.iter().rev() {
            if let NodeBlueprint::Element {
                tag, attributes, ..
            } = node
            {
                let supports_alt_tooltip = match tag {
                    strata_dom::Tag::Img | strata_dom::Tag::Button => true,
                    strata_dom::Tag::Custom(name) => {
                        name.eq_ignore_ascii_case("img") || name.eq_ignore_ascii_case("button")
                    }
                    _ => false,
                };
                if !supports_alt_tooltip {
                    continue;
                }
                for attr in attributes {
                    if let strata_dom::Attribute::Property { key, value } = attr {
                        if key.eq_ignore_ascii_case("alt") {
                            let trimmed = value.trim();
                            if !trimmed.is_empty() {
                                return Some((node_path.clone(), trimmed.to_string()));
                            }
                        }
                    }
                }
            }
        }

        None
    }

    /// Synchronizes hover tooltip state with `self.current_hover_path`.
    /// Returns `true` when an active visible tooltip was hidden or changed and requires repainting.
    pub(crate) fn sync_hover_tooltip(&mut self, px: f32, py: f32) -> bool {
        let resolved = self
            .current_hover_path
            .as_deref()
            .and_then(|p| Self::resolve_hover_tooltip(&self.root_blueprint, p));

        match resolved {
            Some((owner_path, text)) => {
                if self.hover_tooltip_path.as_ref() == Some(&owner_path)
                    && self.hover_tooltip_text.as_deref() == Some(text.as_str())
                {
                    if self.hover_tooltip_since.is_some() && !self.hover_tooltip_visible {
                        self.hover_tooltip_anchor = (px, py);
                    }
                    false
                } else {
                    let was_visible = self.hover_tooltip_visible;
                    self.hover_tooltip_path = Some(owner_path);
                    self.hover_tooltip_text = Some(text);
                    self.hover_tooltip_anchor = (px, py);
                    self.hover_tooltip_since = if self.is_mouse_down {
                        None
                    } else {
                        Some(self.now())
                    };
                    self.hover_tooltip_visible = false;
                    was_visible
                }
            }
            None => self.dismiss_hover_tooltip(),
        }
    }

    /// Re-validates the active hover tooltip after `root_blueprint` is replaced by `update_view`.
    pub(crate) fn refresh_hover_tooltip_after_view_update(&mut self) {
        let Some(ref path) = self.current_hover_path else {
            self.dismiss_hover_tooltip();
            return;
        };
        match Self::resolve_hover_tooltip(&self.root_blueprint, path) {
            Some((owner_path, text)) => {
                if self.hover_tooltip_path.as_ref() == Some(&owner_path) {
                    self.hover_tooltip_text = Some(text);
                } else {
                    self.hover_tooltip_path = Some(owner_path);
                    self.hover_tooltip_text = Some(text);
                    self.hover_tooltip_anchor = self.last_mouse_pos;
                    self.hover_tooltip_since = if self.is_mouse_down {
                        None
                    } else {
                        Some(self.now())
                    };
                    self.hover_tooltip_visible = false;
                }
            }
            None => {
                self.dismiss_hover_tooltip();
            }
        }
    }

    /// Clears all pending/visible native hover tooltip state.
    /// Returns `true` if a visible tooltip was dismissed.
    pub fn dismiss_hover_tooltip(&mut self) -> bool {
        let was_visible = self.hover_tooltip_visible;
        self.hover_tooltip_text = None;
        self.hover_tooltip_path = None;
        self.hover_tooltip_since = None;
        self.hover_tooltip_visible = false;
        was_visible
    }

    /// Dismisses any visible or pending native hover tooltip and recompiles the display list if
    /// the tooltip was visible on screen.
    pub fn dismiss_hover_tooltip_and_repaint(&mut self) -> bool {
        let was_visible = self.hover_tooltip_visible;
        self.hover_tooltip_since = None;
        self.hover_tooltip_visible = false;
        if was_visible {
            self.paint_dirty = true;
            self.compile_display_list();
        }
        was_visible
    }

    /// Returns the remaining duration until a pending native hover tooltip should appear.
    pub fn next_hover_tooltip_due_in(&self) -> Option<std::time::Duration> {
        if self.hover_tooltip_visible || self.is_mouse_down {
            return None;
        }
        let (_, Some(since)) = (&self.hover_tooltip_text, self.hover_tooltip_since) else {
            return None;
        };
        Some(
            self.hover_tooltip_delay
                .saturating_sub(self.elapsed_since(since)),
        )
    }

    /// Advances the native hover tooltip dwell timer at the current runtime clock.
    /// Returns `true` when the tooltip transitions to visible and updates the display list.
    #[inline]
    pub fn poll_hover_tooltip(&mut self) -> bool {
        let now = self.now();
        self.poll_hover_tooltip_at(now)
    }

    /// Advances the native hover tooltip dwell timer at an explicit monotonic `Instant`.
    /// Returns `true` when the tooltip transitions to visible and updates the display list.
    pub fn poll_hover_tooltip_at(&mut self, now: std::time::Instant) -> bool {
        if self.hover_tooltip_visible || self.is_mouse_down {
            return false;
        }
        let (Some(_), Some(since)) = (&self.hover_tooltip_text, self.hover_tooltip_since) else {
            return false;
        };
        if now.saturating_duration_since(since) < self.hover_tooltip_delay {
            return false;
        }
        self.hover_tooltip_visible = true;
        self.paint_dirty = true;
        self.compile_display_list();
        true
    }

    /// Appends native hover tooltip draw commands on top of the compiled display list when active.
    pub fn render_hover_tooltip(&mut self) {
        if !self.hover_tooltip_visible {
            return;
        }
        let Some(ref text) = self.hover_tooltip_text else {
            return;
        };
        if text.is_empty() || self.viewport_width <= 0.0 || self.viewport_height <= 0.0 {
            return;
        }

        let style = self.hover_tooltip_style;
        let font_size = style.font_size.max(6.0);
        let line_height = style.line_height.max(1.0);
        let font_family = strata_primitives::AtomId::FONT_SANS;
        let font_weight = strata_style::types::FontWeight::Normal;
        let pad_x = style.padding_x.max(0.0);
        let pad_y = style.padding_y.max(0.0);
        let margin = 6.0_f32;
        let max_allowed_w = style.max_width.max(24.0);
        let max_text_w = (self.viewport_width - pad_x * 2.0 - margin * 2.0)
            .clamp(24.0_f32.min(max_allowed_w), max_allowed_w);

        // Use generous width slack and check natural unwrapped width against both the styled
        // family measurer and the CPU proportional glyph advance so short single-line tooltips
        // never spuriously wrap their trailing token onto a second line.
        const WIDTH_SLACK: f32 = 6.0;
        let single_line_h =
            strata_render::compositor::effective_draw_text_line_height(font_size, line_height);
        let scale = (font_size / 16.0).max(0.65);
        let (unwrapped_tw, unwrapped_th) = strata_layout::measure_text_bounds_styled_with_family(
            text,
            font_size,
            line_height,
            None,
            false,
            font_family,
            font_weight,
            strata_style::types::FontStyle::Normal,
        );
        let cpu_single_w: f32 = text
            .chars()
            .map(|ch| strata_render::font::proportional_glyph_advance(ch, scale))
            .sum();
        let natural_w = unwrapped_tw.max(cpu_single_w);
        let is_single_line = !text.contains('\n') && natural_w + WIDTH_SLACK <= max_text_w;

        let (box_w, draw_bounds_w, text_h) = if is_single_line {
            let text_w = (natural_w.max(12.0) + WIDTH_SLACK).min(max_text_w);
            let bw = (text_w + pad_x * 2.0)
                .ceil()
                .min((self.viewport_width - margin * 2.0).max(24.0));
            // Left-aligned DrawText uses bounds_width purely as a wrap threshold, so passing
            // `max_text_w` prevents measurer-vs-renderer advance differences from wrapping.
            (bw, max_text_w, unwrapped_th.max(single_line_h))
        } else {
            let (tw, th) = strata_layout::measure_text_bounds_styled_with_family(
                text,
                font_size,
                line_height,
                Some(max_text_w),
                false,
                font_family,
                font_weight,
                strata_style::types::FontStyle::Normal,
            );
            let text_w = (tw + WIDTH_SLACK).max(12.0).min(max_text_w);
            let bw = (text_w + pad_x * 2.0)
                .ceil()
                .min((self.viewport_width - margin * 2.0).max(24.0));
            let inner_w = (bw - pad_x * 2.0).max(1.0);
            let wrapped_h = strata_layout::measure_text_bounds_styled_with_family(
                text,
                font_size,
                line_height,
                Some(inner_w),
                false,
                font_family,
                font_weight,
                strata_style::types::FontStyle::Normal,
            )
            .1;
            let (cpu_lines, _) = strata_render::compositor::layout_draw_text_lines(
                text,
                Some(inner_w),
                None,
                font_size,
                line_height,
                strata_style::TextAlign::Left,
                |ch| strata_render::font::proportional_glyph_advance(ch, scale),
            );
            let final_h = th
                .max(wrapped_h)
                .max(cpu_lines.len() as f32 * single_line_h)
                .max(single_line_h);
            (bw, inner_w, final_h)
        };
        let box_h = (text_h + pad_y * 2.0)
            .ceil()
            .min((self.viewport_height - margin * 2.0).max(22.0));

        let (ax, ay) = self.hover_tooltip_anchor;
        let mut x = ax + style.cursor_offset_x;
        let mut y = ay + style.cursor_offset_y;
        if x + box_w > self.viewport_width - margin {
            x = (self.viewport_width - margin - box_w).max(margin);
        }
        if y + box_h > self.viewport_height - margin {
            y = (ay - box_h - 10.0).max(margin);
        }
        x = x.max(margin);
        y = y.max(margin);

        let bounds = strata_layout::Rect::new(x, y, box_w, box_h);
        let radius = strata_style::types::BorderRadius::all(style.corner_radius.max(0.0));

        if style.shadow_color.a > 0 {
            self.display_list
                .push(strata_render::compositor::DrawCommand::DrawShadow {
                    bounds,
                    shadow: strata_style::types::BoxShadow {
                        offset_x: 0.0,
                        offset_y: 4.0,
                        blur_radius: 12.0,
                        spread_radius: 0.0,
                        color: style.shadow_color,
                        inset: false,
                    },
                    border_radius: radius,
                });
        }
        let border_w = style.border_width.max(0.0);
        self.display_list
            .push(strata_render::compositor::DrawCommand::DrawRoundedRect {
                bounds,
                color: style.background_color,
                border_radius: radius,
                border_width: strata_primitives::geom::EdgeInsets::all(border_w),
                border_color: if border_w > 0.0 {
                    Some(style.border_color)
                } else {
                    None
                },
            });
        self.display_list
            .push(strata_render::compositor::DrawCommand::DrawText {
                origin: (x + pad_x, y + pad_y),
                bounds_width: Some(draw_bounds_w),
                bounds_height: Some((box_h - pad_y * 2.0).max(1.0)),
                text_align: strata_style::TextAlign::Left,
                text: text.clone(),
                font_size,
                line_height,
                font_weight,
                color: style.text_color,
                is_monospace: false,
                font_family,
            });
    }
}
