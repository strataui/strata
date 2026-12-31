use super::*;

impl AppRuntime {
    pub(super) fn element_attr_value<'a>(
        attrs: &'a [strata_dom::Attribute],
        key_name: &str,
    ) -> Option<&'a str> {
        attrs.iter().find_map(|a| match a {
            strata_dom::Attribute::Property { key, value } if key == key_name => {
                Some(value.as_str())
            }
            _ => None,
        })
    }

    fn scene_payloads_share_retained_handle(
        s1: &std::sync::Arc<dyn std::any::Any + Send + Sync>,
        s2: &std::sync::Arc<dyn std::any::Any + Send + Sync>,
    ) -> bool {
        fn extract(
            any: &std::sync::Arc<dyn std::any::Any + Send + Sync>,
        ) -> Option<&strata_render::scene3d::Scene3D> {
            any.downcast_ref::<strata_render::scene3d::Scene3D>()
                .or_else(|| {
                    any.downcast_ref::<std::sync::Arc<strata_render::scene3d::Scene3D>>()
                        .map(|a| a.as_ref())
                })
        }
        let (Some(a), Some(b)) = (extract(s1), extract(s2)) else {
            return false;
        };
        let (Some(h1), Some(h2)) = (a.retained_handle(), b.retained_handle()) else {
            return false;
        };
        h1.ptr_eq(h2)
            && a.meshes.len() == b.meshes.len()
            && a.lights.len() == b.lights.len()
            && a.retained_terrain().is_none()
            && b.retained_terrain().is_none()
            && (a.meshes.is_empty() && a.lights.is_empty()
                || a.cache_fingerprint() == b.cache_fingerprint())
    }

    fn attributes_visually_equal(a: &[strata_dom::Attribute], b: &[strata_dom::Attribute]) -> bool {
        let mut iter_a = a.iter().filter(|attr| {
            !matches!(
                attr,
                strata_dom::Attribute::EventListener { .. } | strata_dom::Attribute::Entity(_)
            )
        });
        let mut iter_b = b.iter().filter(|attr| {
            !matches!(
                attr,
                strata_dom::Attribute::EventListener { .. } | strata_dom::Attribute::Entity(_)
            )
        });
        loop {
            match (iter_a.next(), iter_b.next()) {
                (None, None) => return true,
                (Some(x), Some(y)) => match (x, y) {
                    (
                        strata_dom::Attribute::Property { key: k1, value: v1 },
                        strata_dom::Attribute::Property { key: k2, value: v2 },
                    ) if k1 == k2 && v1 == v2 => {}
                    (
                        strata_dom::Attribute::DirectStyle(d1),
                        strata_dom::Attribute::DirectStyle(d2),
                    ) if std::rc::Rc::ptr_eq(d1, d2) => {}
                    (
                        strata_dom::Attribute::ScenePayload(s1),
                        strata_dom::Attribute::ScenePayload(s2),
                    ) if std::sync::Arc::ptr_eq(s1, s2)
                        || Self::scene_payloads_share_retained_handle(s1, s2) => {}
                    _ => return false,
                },
                _ => return false,
            }
        }
    }

    pub(super) fn inherited_style_equal(
        a: &strata_style::ComputedStyle,
        b: &strata_style::ComputedStyle,
    ) -> bool {
        a.color == b.color
            && a.font_family == b.font_family
            && a.font_size == b.font_size
            && a.root_font_size == b.root_font_size
            && a.font_weight == b.font_weight
            && a.font_style == b.font_style
            && a.text_align == b.text_align
            && a.line_height == b.line_height
            && a.letter_spacing == b.letter_spacing
            && a.text_decoration == b.text_decoration
            && a.text_transform == b.text_transform
            && a.text_overflow == b.text_overflow
            && a.white_space == b.white_space
            && a.cursor == b.cursor
            && a.user_select == b.user_select
            && a.pointer_events == b.pointer_events
            && a.visibility == b.visibility
            && a.caret_color == b.caret_color
            && a.border_collapse == b.border_collapse
            && a.border_spacing == b.border_spacing
            && a.caption_side == b.caption_side
            && a.custom_properties == b.custom_properties
    }

    fn blueprint_visually_equal(a: &NodeBlueprint, b: &NodeBlueprint) -> bool {
        match (a, b) {
            (NodeBlueprint::Text(t1), NodeBlueprint::Text(t2)) => t1 == t2,
            (NodeBlueprint::Empty, NodeBlueprint::Empty) => true,
            (
                NodeBlueprint::Element {
                    tag: t1,
                    classes: cls1,
                    attributes: a1,
                    children: c1,
                },
                NodeBlueprint::Element {
                    tag: t2,
                    classes: cls2,
                    attributes: a2,
                    children: c2,
                },
            ) => {
                t1 == t2
                    && cls1 == cls2
                    && c1.len() == c2.len()
                    && Self::attributes_visually_equal(a1, a2)
                    && c1
                        .iter()
                        .zip(c2.iter())
                        .all(|(x, y)| Self::blueprint_visually_equal(x, y))
            }
            _ => false,
        }
    }

    /// Materializes `CascadeElementMeta` for a single blueprint element at `node_path` on demand
    /// (called only when a node actually needs style re-resolution during reconciliation or fast hover).
    pub(crate) fn materialize_cascade_meta(
        bp: &NodeBlueprint,
        node_path: &[usize],
        ctx: &crate::runtime::InteractionContext,
        group_state: (bool, bool, bool),
    ) -> Option<CascadeElementMeta> {
        let NodeBlueprint::Element {
            tag,
            classes,
            attributes,
            ..
        } = bp
        else {
            return None;
        };
        if Self::is_style_tag(tag) {
            return None;
        }
        let is_hovered = ctx.hovered_path.is_some_and(|h| h.starts_with(node_path));
        let is_focused = ctx.focused_path.is_some_and(|f| f.starts_with(node_path));
        let is_active = is_hovered && ctx.is_mouse_down;
        let is_disabled = attributes.iter().any(|attr| match attr {
            strata_dom::Attribute::Property { key, value } => {
                key.eq_ignore_ascii_case("disabled") && !value.eq_ignore_ascii_case("false")
            }
            _ => false,
        });
        let (class_vec, id_val, attr_vec) =
            Self::extract_element_selector_meta(classes, attributes);
        Some(CascadeElementMeta {
            tag: Self::tag_as_str(tag),
            classes: class_vec,
            id: id_val,
            attributes: attr_vec,
            pseudo_state: strata_style::selector::PseudoState {
                is_hovered,
                is_focused,
                is_active,
                is_disabled,
                is_dark: ctx.is_dark_mode,
                is_group_hovered: group_state.0,
                is_group_focused: group_state.1,
                is_group_active: group_state.2,
            },
        })
    }

    pub(crate) fn materialize_ancestor_metas(
        ancestor_stack: &[(&NodeBlueprint, (bool, bool, bool))],
        path_buf: &[usize],
        ctx: &crate::runtime::InteractionContext,
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: &StylesheetSelectorIndex,
    ) -> Vec<CascadeElementMeta> {
        if stylesheets.is_empty() || !sheet_index.has_descendant_combinator_rules {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(ancestor_stack.len());
        for (depth_idx, &(anc_bp, anc_group)) in ancestor_stack.iter().enumerate() {
            let anc_path = &path_buf[..depth_idx.min(path_buf.len())];
            if let Some(meta) = Self::materialize_cascade_meta(anc_bp, anc_path, ctx, anc_group) {
                out.push(meta);
            }
        }
        out
    }

    pub(crate) fn materialize_preceding_sibling_metas(
        siblings: &[NodeBlueprint],
        child_idx: usize,
        parent_path: &[usize],
        ctx: &crate::runtime::InteractionContext,
        group_state: (bool, bool, bool),
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: &StylesheetSelectorIndex,
    ) -> Vec<CascadeElementMeta> {
        if stylesheets.is_empty()
            || !sheet_index.has_sibling_combinator_or_positional_rules
            || child_idx == 0
        {
            return Vec::new();
        }
        let mut sib_path = Vec::with_capacity(parent_path.len() + 1);
        sib_path.extend_from_slice(parent_path);
        sib_path.push(0);
        let mut out = Vec::with_capacity(child_idx);
        for (j, sib_bp) in siblings[..child_idx].iter().enumerate() {
            if let Some(last) = sib_path.last_mut() {
                *last = j;
            }
            if let Some(meta) = Self::materialize_cascade_meta(sib_bp, &sib_path, ctx, group_state)
            {
                out.push(meta);
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_entity_ids_recursive(new_bp: &NodeBlueprint, layout_node: &mut LayoutNode) -> u32 {
        if let Some(eid) = new_bp.entity_id() {
            layout_node.entity_id = eid;
        }
        let mut count = 1u32;
        if let NodeBlueprint::Element { children, .. } = new_bp {
            for (c_bp, c_lo) in children.iter().zip(layout_node.children.iter_mut()) {
                count += Self::sync_entity_ids_recursive(c_bp, c_lo);
            }
        }
        count
    }

    /// Rebuilds the shallow style/metadata of an element node while retaining its existing children.
    #[allow(clippy::too_many_arguments)]
    fn rebuild_shallow_element_node<'a>(
        tag: strata_dom::Tag,
        classes: &strata_dom::ClassList,
        attributes: &Vec<strata_dom::Attribute>,
        children: &[NodeBlueprint],
        new_bp: &'a NodeBlueprint,
        layout_node: &mut LayoutNode,
        parent_style: Option<&strata_style::ComputedStyle>,
        path_buf: &mut Vec<usize>,
        ancestor_stack: &[(&'a NodeBlueprint, (bool, bool, bool))],
        sibling_bps: &[NodeBlueprint],
        sibling_idx: usize,
        is_last_element_child: bool,
        group_state: (bool, bool, bool),
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: &StylesheetSelectorIndex,
        ctx: &crate::runtime::InteractionContext,
        stats: &mut ReconcileStats,
    ) -> bool {
        let shallow_bp = NodeBlueprint::Element {
            tag,
            classes: classes.clone(),
            attributes: attributes.clone(),
            children: Vec::new(),
        };
        let mut ancestors_meta = Self::materialize_ancestor_metas(
            ancestor_stack,
            path_buf,
            ctx,
            stylesheets,
            sheet_index,
        );
        let parent_path_len = path_buf.len().saturating_sub(1);
        let preceding_sibs = if !path_buf.is_empty() {
            Self::materialize_preceding_sibling_metas(
                sibling_bps,
                sibling_idx,
                &path_buf[..parent_path_len],
                ctx,
                group_state,
                stylesheets,
                sheet_index,
            )
        } else {
            Vec::new()
        };
        let mut updated = Self::build_layout_tree_full(
            &shallow_bp,
            parent_style,
            path_buf,
            ctx,
            stylesheets,
            &mut ancestors_meta,
            &preceding_sibs,
            is_last_element_child,
            group_state,
        );
        Self::apply_single_text_inline_intrinsic_sizing(&mut updated.style, children);
        if let Some(eid) = new_bp.entity_id() {
            updated.entity_id = eid;
        }
        let inh_changed = !Self::inherited_style_equal(&layout_node.style, &updated.style);
        updated.children = std::mem::take(&mut layout_node.children);
        *layout_node = updated;
        stats.rebuilt_nodes += 1;
        inh_changed
    }

    /// Reconciles the child list of a matched element node, returning `(children_mutated_in_flow, children_mutated_isolated)`.
    #[allow(clippy::too_many_arguments)]
    fn reconcile_element_children<'a>(
        c1: &[NodeBlueprint],
        c2: &'a [NodeBlueprint],
        new_bp: &'a NodeBlueprint,
        layout_node: &mut LayoutNode,
        child_inherited_changed: bool,
        next_ancestor_selector_changed: bool,
        active_state_changed: bool,
        old_hover: Option<&[usize]>,
        old_focus: Option<&[usize]>,
        path_buf: &mut Vec<usize>,
        ancestor_stack: &mut Vec<(&'a NodeBlueprint, (bool, bool, bool))>,
        group_state: (bool, bool, bool),
        child_group_state: (bool, bool, bool),
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: &StylesheetSelectorIndex,
        ctx: &crate::runtime::InteractionContext,
        stats: &mut ReconcileStats,
        isolated_boundaries: &mut Vec<Vec<usize>>,
        mutated_in_flow_paths: &mut Vec<(Vec<usize>, bool)>,
        style_tag_mutated: &mut bool,
    ) -> (bool, bool) {
        let parent_style_for_children = &layout_node.style;
        let layout_children = &mut layout_node.children;
        let child_count_changed = c1.len() != c2.len();
        let mut children_mutated_in_flow = child_count_changed;
        let mut children_mutated_isolated = false;
        let common = c1.len().min(c2.len());
        let last_elem_idx =
            if !stylesheets.is_empty() && sheet_index.has_sibling_combinator_or_positional_rules {
                c2.iter().rposition(|bp| {
                    matches!(bp, NodeBlueprint::Element { tag, .. } if !Self::is_style_tag(tag))
                })
            } else {
                None
            };

        ancestor_stack.push((new_bp, group_state));
        let mut preceding_sibling_mutated = false;

        for i in 0..common {
            path_buf.push(i);
            let is_last_child = last_elem_idx.map_or(i + 1 == c2.len(), |l| l == i);
            // If child count changed and a hover/focus path runs through this child,
            // force re-style so shifted indices never keep stale pseudo styles.
            let interaction_shifted = child_count_changed
                && (ctx.hovered_path.is_some_and(|h| h.starts_with(path_buf))
                    || ctx.focused_path.is_some_and(|f| f.starts_with(path_buf)));
            let positional_affected = sheet_index.has_sibling_combinator_or_positional_rules
                && (preceding_sibling_mutated
                    || (child_count_changed && (i + 1 == common || is_last_child)));
            let child_force_restyle = interaction_shifted || positional_affected;

            match Self::reconcile_layout_subtree(
                &c1[i],
                &c2[i],
                &mut layout_children[i],
                Some(parent_style_for_children),
                child_inherited_changed,
                next_ancestor_selector_changed,
                child_force_restyle,
                active_state_changed,
                old_hover,
                old_focus,
                path_buf,
                ancestor_stack,
                c2,
                i,
                is_last_child,
                child_group_state,
                stylesheets,
                sheet_index,
                ctx,
                stats,
                isolated_boundaries,
                mutated_in_flow_paths,
                style_tag_mutated,
            ) {
                Some(ReconcileOutcome::Unchanged) => {}
                Some(ReconcileOutcome::MutatedIsolatedBoundary) => {
                    children_mutated_isolated = true;
                }
                Some(ReconcileOutcome::MutatedInFlow) => {
                    children_mutated_in_flow = true;
                    if sheet_index.has_sibling_combinator_or_positional_rules {
                        preceding_sibling_mutated = true;
                    }
                }
                None => {
                    if Self::subtree_contains_style_tag(&c1[i])
                        || Self::subtree_contains_style_tag(&c2[i])
                    {
                        *style_tag_mutated = true;
                    }
                    let mut ancestors_meta = Self::materialize_ancestor_metas(
                        ancestor_stack,
                        path_buf,
                        ctx,
                        stylesheets,
                        sheet_index,
                    );
                    let parent_path_len = path_buf.len().saturating_sub(1);
                    let preceding_sibs = Self::materialize_preceding_sibling_metas(
                        c2,
                        i,
                        &path_buf[..parent_path_len],
                        ctx,
                        child_group_state,
                        stylesheets,
                        sheet_index,
                    );
                    layout_children[i] = Self::build_layout_tree_full(
                        &c2[i],
                        Some(parent_style_for_children),
                        path_buf,
                        ctx,
                        stylesheets,
                        &mut ancestors_meta,
                        &preceding_sibs,
                        is_last_child,
                        child_group_state,
                    );
                    stats.rebuilt_nodes += 1;
                    children_mutated_in_flow = true;
                    mutated_in_flow_paths.push((path_buf.clone(), false));
                    if sheet_index.has_sibling_combinator_or_positional_rules {
                        preceding_sibling_mutated = true;
                    }
                }
            }
            path_buf.pop();
        }

        if c2.len() < c1.len() {
            if c1[common..].iter().any(Self::subtree_contains_style_tag) {
                *style_tag_mutated = true;
            }
            layout_children.truncate(c2.len());
        } else if c2.len() > c1.len() {
            for (offset, nc) in c2[common..].iter().enumerate() {
                if Self::subtree_contains_style_tag(nc) {
                    *style_tag_mutated = true;
                }
                let idx = common + offset;
                path_buf.push(idx);
                let is_last_child = last_elem_idx.map_or(idx + 1 == c2.len(), |l| l == idx);
                let mut ancestors_meta = Self::materialize_ancestor_metas(
                    ancestor_stack,
                    path_buf,
                    ctx,
                    stylesheets,
                    sheet_index,
                );
                let parent_path_len = path_buf.len().saturating_sub(1);
                let preceding_sibs = Self::materialize_preceding_sibling_metas(
                    c2,
                    idx,
                    &path_buf[..parent_path_len],
                    ctx,
                    child_group_state,
                    stylesheets,
                    sheet_index,
                );
                layout_children.push(Self::build_layout_tree_full(
                    nc,
                    Some(parent_style_for_children),
                    path_buf,
                    ctx,
                    stylesheets,
                    &mut ancestors_meta,
                    &preceding_sibs,
                    is_last_child,
                    child_group_state,
                ));
                stats.rebuilt_nodes += 1;
                path_buf.pop();
            }
        }
        ancestor_stack.pop();

        (children_mutated_in_flow, children_mutated_isolated)
    }

    /// Finalizes interaction flags, cache invalidation, and boundary classification after element reconciliation.
    #[allow(clippy::too_many_arguments)]
    fn finalize_reconciled_element(
        layout_node: &mut LayoutNode,
        path_buf: &[usize],
        was_isolated_fixed: bool,
        self_props_changed: bool,
        self_rewritten: bool,
        child_count_changed: bool,
        children_mutated_in_flow: bool,
        children_mutated_isolated: bool,
        sheet_index: &StylesheetSelectorIndex,
        stats: &mut ReconcileStats,
        isolated_boundaries: &mut Vec<Vec<usize>>,
        mutated_in_flow_paths: &mut Vec<(Vec<usize>, bool)>,
    ) -> ReconcileOutcome {
        if self_rewritten || children_mutated_in_flow {
            // Refresh bottom-up group-hover descendant flag after child reconciliation.
            if (layout_node.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID) != 0 {
                let child_has_gh = layout_node.children.iter().any(|c| {
                    (c.interaction_flags & strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT) != 0
                });
                if child_has_gh
                    || (layout_node.interaction_flags & strata_layout::NODE_SELF_GROUP_HOVER) != 0
                {
                    layout_node.interaction_flags |=
                        strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT;
                    if (layout_node.interaction_flags & strata_layout::NODE_HAS_GROUP_MARKER) != 0
                        && child_has_gh
                    {
                        layout_node.interaction_flags |= strata_layout::NODE_HAS_HOVER_EFFECT;
                    }
                } else {
                    layout_node.interaction_flags &=
                        !strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT;
                }
            }

            layout_node.inline_items.clear();
            layout_node.line_boxes.clear();
            layout_node.invalidate_self_caches();

            let is_isolated_fixed_mutation = was_isolated_fixed
                && layout_node.is_isolated_relayout_root()
                && layout_node.style.position == strata_style::types::Position::Fixed
                && (!self_props_changed || !sheet_index.has_sibling_combinator_or_positional_rules);
            let is_isolated_containment_mutation = !path_buf.is_empty()
                && !self_rewritten
                && layout_node.is_layout_boundary()
                && !layout_node.is_top_layer;
            if is_isolated_fixed_mutation || is_isolated_containment_mutation {
                // Remove descendant in-flow mutation markers now subsumed by this boundary.
                mutated_in_flow_paths.retain(|(p, _)| !p.starts_with(path_buf));
                isolated_boundaries.push(path_buf.to_vec());
                ReconcileOutcome::MutatedIsolatedBoundary
            } else {
                if self_rewritten {
                    mutated_in_flow_paths.push((path_buf.to_vec(), false));
                } else if child_count_changed {
                    mutated_in_flow_paths.push((path_buf.to_vec(), true));
                }
                ReconcileOutcome::MutatedInFlow
            }
        } else if children_mutated_isolated {
            // Mutations happened strictly inside isolated descendant boundaries; keep
            // this ancestor's layout cache valid so clean siblings are never relaid out.
            ReconcileOutcome::MutatedIsolatedBoundary
        } else {
            stats.reused_subtrees += 1;
            ReconcileOutcome::Unchanged
        }
    }

    /// Incrementally reconciles `layout_node` in place against `old_bp` and `new_bp`.
    ///
    /// Supports static `<style>` sheets (`:root` variables, class/tag/combinator rules),
    /// active `:focus`/`:hover` interaction paths, `group-*` markers, and isolated relayout
    /// boundaries (`position: fixed` overlays and CSS containment containers) while keeping
    /// unchanged subtrees O(1) zero-allocation.
    ///
    /// Returns:
    /// - `None` if this node cannot be reconciled in place (caller should rebuild it),
    /// - `Some(ReconcileOutcome::Unchanged)` if the entire subtree is visually identical,
    /// - `Some(ReconcileOutcome::MutatedIsolatedBoundary)` if all mutations were confined
    ///   inside one or more isolated relayout roots appended to `isolated_boundaries` (ancestor
    ///   layout caches are preserved intact!),
    /// - `Some(ReconcileOutcome::MutatedInFlow)` if normal-flow layout caches must be invalidated.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn reconcile_layout_subtree<'a>(
        old_bp: &NodeBlueprint,
        new_bp: &'a NodeBlueprint,
        layout_node: &mut LayoutNode,
        parent_style: Option<&strata_style::ComputedStyle>,
        parent_inherited_changed: bool,
        ancestor_selector_changed: bool,
        force_restyle_self: bool,
        active_state_changed: bool,
        old_hover: Option<&[usize]>,
        old_focus: Option<&[usize]>,
        path_buf: &mut Vec<usize>,
        ancestor_stack: &mut Vec<(&'a NodeBlueprint, (bool, bool, bool))>,
        sibling_bps: &[NodeBlueprint],
        sibling_idx: usize,
        is_last_element_child: bool,
        group_state: (bool, bool, bool),
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: &StylesheetSelectorIndex,
        ctx: &crate::runtime::InteractionContext,
        stats: &mut ReconcileStats,
        isolated_boundaries: &mut Vec<Vec<usize>>,
        mutated_in_flow_paths: &mut Vec<(Vec<usize>, bool)>,
        style_tag_mutated: &mut bool,
    ) -> Option<ReconcileOutcome> {
        let active_restyle_self =
            active_state_changed && ctx.hovered_path.is_some_and(|h| h.starts_with(path_buf));
        let force_restyle_self = force_restyle_self || active_restyle_self;
        match (old_bp, new_bp) {
            (NodeBlueprint::Text(t1), NodeBlueprint::Text(t2)) => {
                if t1 == t2 && !parent_inherited_changed && !force_restyle_self {
                    stats.reused_subtrees += 1;
                    Some(ReconcileOutcome::Unchanged)
                } else {
                    *layout_node = Self::build_text_leaf_layout_node(t2.clone(), parent_style);
                    stats.rebuilt_nodes += 1;
                    mutated_in_flow_paths.push((path_buf.clone(), false));
                    Some(ReconcileOutcome::MutatedInFlow)
                }
            }
            (NodeBlueprint::Empty, NodeBlueprint::Empty) => {
                stats.reused_subtrees += 1;
                Some(ReconcileOutcome::Unchanged)
            }
            (
                NodeBlueprint::Element {
                    tag: t1,
                    children: c1,
                    ..
                },
                NodeBlueprint::Element {
                    tag: t2,
                    children: c2,
                    ..
                },
            ) if t1 == t2 && Self::is_style_tag(t1) => {
                if Self::hash_style_element_children(c1) != Self::hash_style_element_children(c2) {
                    *style_tag_mutated = true;
                }
                if let Some(eid) = new_bp.entity_id() {
                    layout_node.entity_id = eid;
                }
                stats.reused_subtrees += 1;
                Some(ReconcileOutcome::Unchanged)
            }
            (NodeBlueprint::Element { tag: t1, .. }, NodeBlueprint::Element { tag: t2, .. })
                if t1 == t2
                    && matches!(
                        t1,
                        strata_dom::Tag::Svg
                            | strata_dom::Tag::Path
                            | strata_dom::Tag::Input
                            | strata_dom::Tag::Textarea
                            | strata_dom::Tag::Img
                            | strata_dom::Tag::Canvas
                            | strata_dom::Tag::Custom("Canvas3D")
                    ) =>
            {
                if !parent_inherited_changed
                    && !ancestor_selector_changed
                    && !force_restyle_self
                    && Self::blueprint_visually_equal(old_bp, new_bp)
                {
                    if let Some(eid) = new_bp.entity_id() {
                        layout_node.entity_id = eid;
                    }
                    stats.reused_subtrees += 1;
                    Some(ReconcileOutcome::Unchanged)
                } else {
                    None
                }
            }
            (
                NodeBlueprint::Element {
                    tag: t1,
                    classes: cls1,
                    attributes: a1,
                    children: c1,
                },
                NodeBlueprint::Element {
                    tag: t2,
                    classes: cls2,
                    attributes: a2,
                    children: c2,
                },
            ) if t1 == t2
                && !layout_node.is_top_layer
                && layout_node.children.len() == c1.len()
                && Self::element_attr_value(a1, "key") == Self::element_attr_value(a2, "key")
                && Self::element_attr_value(a1, "id") == Self::element_attr_value(a2, "id") =>
            {
                let was_isolated_fixed = !path_buf.is_empty()
                    && layout_node.style.position == strata_style::types::Position::Fixed
                    && layout_node.style.display != strata_style::types::Display::None
                    && !layout_node.is_top_layer;
                let interaction_inside =
                    |p: Option<&[usize]>| p.is_some_and(|x| x.starts_with(path_buf));
                let hover_unchanged_here = (!interaction_inside(old_hover)
                    && !interaction_inside(ctx.hovered_path))
                    || old_hover == ctx.hovered_path;
                let focus_unchanged_here = (!interaction_inside(old_focus)
                    && !interaction_inside(ctx.focused_path))
                    || old_focus == ctx.focused_path;
                // R5: O(1) fast-path skip for unchanged signal-scoped `memo_view` subtrees
                // (avoids recursive `blueprint_visually_equal` and `sync_entity_ids_recursive` walks).
                if !parent_inherited_changed
                    && !ancestor_selector_changed
                    && !force_restyle_self
                    && !active_state_changed
                    && hover_unchanged_here
                    && focus_unchanged_here
                {
                    if let (Some(s1), Some(s2)) = (
                        Self::element_attr_value(a1, strata_dom::STRATA_MEMO_STAMP_ATTR),
                        Self::element_attr_value(a2, strata_dom::STRATA_MEMO_STAMP_ATTR),
                    ) {
                        if s1 == s2 && c1.len() == c2.len() {
                            stats.reused_subtrees += 1 + layout_node.children.len() as u32;
                            return Some(ReconcileOutcome::Unchanged);
                        }
                    }
                }
                let self_props_changed = cls1 != cls2 || !Self::attributes_visually_equal(a1, a2);
                if !self_props_changed
                    && !parent_inherited_changed
                    && !ancestor_selector_changed
                    && !force_restyle_self
                    && !active_state_changed
                    && hover_unchanged_here
                    && focus_unchanged_here
                    && c1.len() == c2.len()
                    && Self::blueprint_visually_equal(old_bp, new_bp)
                {
                    stats.reused_subtrees += Self::sync_entity_ids_recursive(new_bp, layout_node);
                    return Some(ReconcileOutcome::Unchanged);
                }
                let single_text_changed = c1.len() == 1
                    && c2.len() == 1
                    && matches!(
                        (&c1[0], &c2[0]),
                        (NodeBlueprint::Text(x), NodeBlueprint::Text(y)) if x != y
                    );

                let (self_rewritten, child_inherited_changed) = if self_props_changed
                    || parent_inherited_changed
                    || ancestor_selector_changed
                    || force_restyle_self
                    || single_text_changed
                {
                    let inh_changed = Self::rebuild_shallow_element_node(
                        *t2,
                        cls2,
                        a2,
                        c2,
                        new_bp,
                        layout_node,
                        parent_style,
                        path_buf,
                        ancestor_stack,
                        sibling_bps,
                        sibling_idx,
                        is_last_element_child,
                        group_state,
                        stylesheets,
                        sheet_index,
                        ctx,
                        stats,
                    );
                    (true, inh_changed)
                } else {
                    if let Some(eid) = new_bp.entity_id() {
                        layout_node.entity_id = eid;
                    }
                    (false, false)
                };

                let child_group_state = if Self::classes_have_group_marker(cls2) {
                    let self_hovered = ctx.hovered_path.is_some_and(|h| h.starts_with(path_buf));
                    let self_focused = ctx.focused_path.is_some_and(|f| f.starts_with(path_buf));
                    let self_active = self_hovered && ctx.is_mouse_down;
                    (
                        group_state.0 || self_hovered,
                        group_state.1 || self_focused,
                        group_state.2 || self_active,
                    )
                } else {
                    group_state
                };
                let old_group_marker = Self::classes_have_group_marker(cls1);
                let group_marker_changed =
                    old_group_marker != Self::classes_have_group_marker(cls2);
                let next_ancestor_selector_changed = ancestor_selector_changed
                    || group_marker_changed
                    || (self_props_changed && sheet_index.has_descendant_combinator_rules);

                let (children_mutated_in_flow, children_mutated_isolated) =
                    Self::reconcile_element_children(
                        c1,
                        c2,
                        new_bp,
                        layout_node,
                        child_inherited_changed,
                        next_ancestor_selector_changed,
                        active_state_changed,
                        old_hover,
                        old_focus,
                        path_buf,
                        ancestor_stack,
                        group_state,
                        child_group_state,
                        stylesheets,
                        sheet_index,
                        ctx,
                        stats,
                        isolated_boundaries,
                        mutated_in_flow_paths,
                        style_tag_mutated,
                    );

                Some(Self::finalize_reconciled_element(
                    layout_node,
                    path_buf,
                    was_isolated_fixed,
                    self_props_changed,
                    self_rewritten,
                    c1.len() != c2.len(),
                    children_mutated_in_flow,
                    children_mutated_isolated,
                    sheet_index,
                    stats,
                    isolated_boundaries,
                    mutated_in_flow_paths,
                ))
            }
            _ => None,
        }
    }
}
