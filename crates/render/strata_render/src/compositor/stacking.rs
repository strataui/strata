use super::slots::{HoistedKind, HoistedParticipant, SlotRecorder};
use super::{
    ClipScrollStep, Compositor, DisplayList, DrawCommand, IsolatedPaintSlot, NodePaintSlot,
    ScrollPaintSlot, ScrollbarOverlay,
};
use strata_layout::{LayoutNode, Rect};
use strata_style::types::{BlendMode, Display, Isolation, Overflow, Position};

impl Compositor {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_stacking_context_inner(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        root_cull: Option<Rect>,
        inherited_steps: &[ClipScrollStep],
        is_root: bool,
        scrollbars: &[ScrollbarOverlay],
        depth: usize,
        mut slots: Option<&mut SlotRecorder<'_>>,
        force_node_slot: bool,
    ) {
        let record_isolated = !is_root
            && node.entity_id.is_valid()
            && node.is_isolated_relayout_root()
            && !node.is_top_layer;
        let record_scroll = !is_root
            && node.entity_id.is_valid()
            && !node.is_top_layer
            && Self::has_scrollbar(node, scrollbars)
            && !Self::subtree_has_top_layer_or_escaping_fixed(node);
        let record_node = !is_root
            && node.entity_id.is_valid()
            && !node.is_top_layer
            && node.scene_3d.is_none()
            && (force_node_slot || Self::should_record_node_paint_slot(node))
            && !Self::subtree_has_top_layer_or_escaping_fixed(node);
        let slot_start = if (record_isolated || record_scroll || record_node) && slots.is_some() {
            Some(list.commands.len())
        } else {
            None
        };
        Self::paint_stacking_context_body(
            node,
            list,
            cull,
            root_cull,
            inherited_steps,
            is_root,
            scrollbars,
            depth,
            slots.as_deref_mut(),
        );
        if let (Some(start), Some(recorder)) = (slot_start, slots) {
            let end = list.commands.len();
            if record_isolated {
                recorder.isolated.push(IsolatedPaintSlot {
                    entity_id: node.entity_id,
                    start,
                    end,
                    cull,
                    root_cull,
                    inherited_steps: inherited_steps.to_vec(),
                    depth,
                });
            }
            if record_scroll {
                let clip_bounds = if node.geometry.padding_box.width > 0.0
                    && node.geometry.padding_box.height > 0.0
                {
                    node.geometry.padding_box
                } else {
                    node.geometry.border_box
                };
                recorder.scroll.push(ScrollPaintSlot {
                    entity_id: node.entity_id,
                    start,
                    end,
                    thumb_cmd_idx: None,
                    clip_bounds,
                    clip_radius: node.style.border_radius,
                    is_stacking_context: true,
                    cull,
                    root_cull,
                    inherited_steps: inherited_steps.to_vec(),
                    skip_hoisted: false,
                    depth,
                });
            }
            if record_node {
                recorder.nodes.push(NodePaintSlot {
                    entity_id: node.entity_id,
                    start,
                    end,
                    is_stacking_context: true,
                    cull,
                    root_cull,
                    inherited_steps: inherited_steps.to_vec(),
                    skip_hoisted: false,
                    depth,
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_stacking_context_body(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        root_cull: Option<Rect>,
        inherited_steps: &[ClipScrollStep],
        is_root: bool,
        scrollbars: &[ScrollbarOverlay],
        depth: usize,
        mut slots: Option<&mut SlotRecorder<'_>>,
    ) {
        if depth >= Self::MAX_COMPOSITOR_DEPTH {
            return;
        }
        if node.style.display == Display::None {
            return;
        }
        if node.style.content_visibility == strata_style::types::ContentVisibility::Hidden {
            return;
        }

        let node_eff_steps = Self::effective_steps(node.style.position, inherited_steps);
        let base_cull = if node.style.position == Position::Fixed
            && !inherited_steps.iter().any(|s| s.is_fixed_cb)
        {
            root_cull
        } else {
            Self::cull_with_steps(cull, node_eff_steps)
        };

        if let Some(c) = base_cull {
            if (c.width < 0.0 || c.height < 0.0) && !Self::subtree_has_fixed_escape(node, depth) {
                return;
            }
        }

        let bounds = node.geometry.border_box;
        let border_radius = node.style.border_radius;
        let has_any_radius = border_radius.top_left > 0.0
            || border_radius.top_right > 0.0
            || border_radius.bottom_left > 0.0
            || border_radius.bottom_right > 0.0;
        let clips_overflow = node.style.overflow_x != Overflow::Visible
            || node.style.overflow_y != Overflow::Visible
            || node.transition_layout_width_px.is_some()
            || node.transition_layout_height_px.is_some();
        let should_clip =
            clips_overflow || (has_any_radius && (node.image.is_some() || node.scene_3d.is_some()));

        let mut static_cull_empty = base_cull.is_some_and(|c| c.width < 0.0 || c.height < 0.0);

        let child_cull = if clips_overflow
            && bounds.width > 0.0
            && bounds.height > 0.0
            && node.style.position != Position::Fixed
        {
            match base_cull {
                Some(c) => {
                    if c.width < 0.0 || c.height < 0.0 {
                        Some(c)
                    } else {
                        match bounds.intersect(c) {
                            Some(ic) => Some(ic),
                            None => {
                                if !Self::subtree_has_fixed_escape(node, depth) {
                                    return;
                                }
                                static_cull_empty = true;
                                Some(Rect::new(0.0, 0.0, -1.0, -1.0))
                            }
                        }
                    }
                }
                None => None,
            }
        } else {
            base_cull
        };

        let is_visible = !static_cull_empty
            && match base_cull {
                Some(c) => {
                    if node.style.position == Position::Fixed {
                        true
                    } else if bounds.width > 0.0 && bounds.height > 0.0 {
                        bounds.intersect(c).is_some()
                    } else {
                        true
                    }
                }
                None => true,
            };

        let has_isolation = node.style.isolation == Isolation::Isolate;
        let has_blend_mode = node.style.mix_blend_mode != BlendMode::Normal;
        let has_filter_cfg = node.style.filter.as_ref().is_some_and(|f| !f.is_empty());
        let has_clip_path_cfg = node
            .style
            .clip_path
            .as_ref()
            .is_some_and(|cp| !cp.is_none());
        let transform_matrix = if node.style.has_transform() {
            Some(
                node.style
                    .compute_transform_matrix(bounds.width, bounds.height),
            )
        } else {
            None
        };
        let has_opacity = node.style.opacity < 0.999;
        let has_backdrop_cfg = node
            .style
            .backdrop_filter
            .as_ref()
            .is_some_and(|bf| !bf.is_empty());

        let has_group_effect = has_isolation
            || has_blend_mode
            || has_filter_cfg
            || has_clip_path_cfg
            || transform_matrix.is_some()
            || has_opacity
            || has_backdrop_cfg;

        let wrap_inherited_outside_group = has_group_effect
            && (node.style.establishes_fixed_containing_block()
                || !Self::subtree_has_fixed_escape(node, depth));

        if wrap_inherited_outside_group {
            Self::push_clip_scroll_steps(node_eff_steps, list);
        }

        if has_isolation {
            list.push(DrawCommand::PushIsolation { isolate: true });
        }
        if has_blend_mode {
            list.push(DrawCommand::PushBlendMode {
                mode: node.style.mix_blend_mode,
            });
        }
        let has_filter = if let Some(ref f) = node.style.filter {
            if !f.is_empty() {
                list.push(DrawCommand::PushFilter {
                    bounds,
                    filter: f.clone(),
                });
                true
            } else {
                false
            }
        } else {
            false
        };
        let has_clip_path = if let Some(ref cp) = node.style.clip_path {
            if !cp.is_none() {
                list.push(DrawCommand::PushClipPath {
                    bounds,
                    clip_path: cp.clone(),
                });
                true
            } else {
                false
            }
        } else {
            false
        };
        if let Some(mat) = transform_matrix {
            list.push(DrawCommand::PushTransform { matrix: mat });
        }
        if has_opacity {
            list.push(DrawCommand::PushOpacity {
                alpha: node.style.opacity,
            });
        }
        let has_backdrop_filter = if let Some(ref bf) = node.style.backdrop_filter {
            if !bf.is_empty() {
                list.push(DrawCommand::PushBackdropFilter {
                    bounds,
                    radius: border_radius,
                    filter: bf.clone(),
                });
                true
            } else {
                false
            }
        } else {
            false
        };

        // Build base clip/scroll step chain for hoisted descendants of this stacking context.
        let mut hoisted_base_steps: Vec<ClipScrollStep> = if wrap_inherited_outside_group {
            Vec::new()
        } else {
            node_eff_steps.to_vec()
        };
        let overhang_x = Self::non_overflowing_text_clip_overhang_x(node);
        let mut own_clip_bounds = if clips_overflow
            && node.geometry.padding_box.width > 0.0
            && node.geometry.padding_box.height > 0.0
        {
            node.geometry.padding_box
        } else {
            bounds
        };
        if overhang_x > 0.0 {
            own_clip_bounds.width += overhang_x;
        }
        let own_is_fixed_cb = node.style.establishes_fixed_containing_block();
        let own_is_abs_cb = node.style.position != Position::Static || own_is_fixed_cb || is_root;
        let has_scroll_offset = !node.geometry.scroll_offset_applied_to_children
            && (node.geometry.scroll_offset.x != 0.0 || node.geometry.scroll_offset.y != 0.0);
        let own_clip_opt = if should_clip {
            Some((own_clip_bounds, border_radius))
        } else {
            None
        };
        if own_clip_opt.is_some() || has_scroll_offset || own_is_abs_cb || own_is_fixed_cb {
            let step_scroll = if has_scroll_offset {
                (node.geometry.scroll_offset.x, node.geometry.scroll_offset.y)
            } else {
                (0.0, 0.0)
            };
            hoisted_base_steps.push(ClipScrollStep {
                clip: own_clip_opt,
                scroll_offset: step_scroll,
                is_abs_cb: own_is_abs_cb,
                is_fixed_cb: own_is_fixed_cb,
            });
        }

        // Collect hoisted stacking participants across non-stacking-context descendants (CSS 2.1 Appendix E)
        let mut negative_z: Vec<HoistedParticipant<'_>> = Vec::new();
        let mut auto_or_zero_z: Vec<HoistedParticipant<'_>> = Vec::new();
        let mut positive_z: Vec<HoistedParticipant<'_>> = Vec::new();
        Self::collect_hoisted_participants(
            node,
            &mut hoisted_base_steps,
            &mut negative_z,
            &mut auto_or_zero_z,
            &mut positive_z,
            scrollbars,
            depth + 1,
            false,
        );

        // Stable ascending z-index sort preserves DOM order on ties
        negative_z.sort_by_key(|p| p.node.style.z_index.unwrap_or(0));
        positive_z.sort_by_key(|p| p.node.style.z_index.unwrap_or(0));

        // Direct in-flow static non-stacking-context children (Layers 3, 4, 5)
        let mut in_flow_blocks: Vec<&LayoutNode> = Vec::new();
        let mut floats: Vec<&LayoutNode> = Vec::new();
        let mut in_flow_inlines: Vec<&LayoutNode> = Vec::new();

        // In-flow static children are painted inside `PushTransform(-scroll_offset)` while their
        // `geometry.border_box` stays in unscrolled content space, so translate the cull rect
        // into content space before culling direct children and recursing into them.
        let scrolled_child_cull = if has_scroll_offset {
            child_cull.map(|mut c| {
                if c.width >= 0.0 && c.height >= 0.0 {
                    c.x += node.geometry.scroll_offset.x;
                    c.y += node.geometry.scroll_offset.y;
                }
                c
            })
        } else {
            child_cull
        };

        if !static_cull_empty {
            let has_line_boxes = !node.line_boxes.is_empty();
            let parent_display = node.style.display;
            for child in &node.children {
                if child.is_top_layer
                    || child.style.display == Display::None
                    || child.style.content_visibility
                        == strata_style::types::ContentVisibility::Hidden
                {
                    continue;
                }
                if has_line_boxes
                    && (child.text.is_some()
                        || (matches!(child.style.display, Display::Inline)
                            && !Self::inline_has_paintable_non_text_content(child)))
                {
                    continue;
                }
                if child.establishes_stacking_context_in(Some(parent_display), false)
                    || child.style.position != Position::Static
                {
                    continue;
                }
                if let Some(c) = scrolled_child_cull {
                    if child.geometry.border_box.y > c.y + c.height {
                        continue;
                    }
                    if child.geometry.border_box.height > 0.0
                        && child.geometry.border_box.y + child.geometry.border_box.height < c.y
                    {
                        continue;
                    }
                }
                if child.style.float != strata_style::types::Float::None {
                    floats.push(child);
                } else {
                    match child.style.display {
                        Display::Inline
                        | Display::InlineBlock
                        | Display::InlineFlex
                        | Display::InlineGrid => {
                            in_flow_inlines.push(child);
                        }
                        _ => {
                            in_flow_blocks.push(child);
                        }
                    }
                }
            }
        }

        let inner_inherited_steps: &[ClipScrollStep] = if wrap_inherited_outside_group {
            &[]
        } else {
            node_eff_steps
        };

        // Layer 1: Background and borders of the element establishing the stacking context
        if !inner_inherited_steps.is_empty() {
            Self::push_clip_scroll_steps(inner_inherited_steps, list);
        }
        if is_visible {
            Self::paint_node_box_decorations(node, list);
        }
        if !negative_z.is_empty() && !inner_inherited_steps.is_empty() {
            Self::pop_clip_scroll_steps(inner_inherited_steps, list);
        }

        // Layer 2: Child stacking contexts with negative z-index
        let child_root_cull = if own_is_fixed_cb {
            child_cull
        } else {
            root_cull
        };
        for entry in &negative_z {
            Self::paint_stacking_context_inner(
                entry.node,
                list,
                root_cull,
                child_root_cull,
                &entry.steps,
                false,
                scrollbars,
                depth + 1,
                slots.as_deref_mut(),
                false,
            );
        }

        if !negative_z.is_empty() && !inner_inherited_steps.is_empty() {
            Self::push_clip_scroll_steps(inner_inherited_steps, list);
        }

        // Own content clip + replaced/text/SVG content + Layers 3..5 (static in-flow descendants)
        if should_clip && is_visible {
            list.push(DrawCommand::PushClip {
                bounds: own_clip_bounds,
                radius: border_radius,
            });
        }
        if is_visible {
            Self::paint_node_foreground_content(node, list, base_cull, slots.as_deref_mut());
        }

        if has_scroll_offset && !static_cull_empty {
            let mat = strata_primitives::geom::Matrix4x4::translation(
                -node.geometry.scroll_offset.x,
                -node.geometry.scroll_offset.y,
                0.0,
            );
            list.push(DrawCommand::PushTransform { matrix: mat });
        }

        // Layer 3: In-flow, non-inline, non-positioned block descendants
        for child in in_flow_blocks {
            Self::paint_node_content_inner(
                child,
                list,
                scrolled_child_cull,
                true,
                scrollbars,
                depth + 1,
                slots.as_deref_mut(),
                false,
            );
        }

        // Layer 4: Non-positioned floating descendants
        for child in floats {
            Self::paint_node_content_inner(
                child,
                list,
                scrolled_child_cull,
                true,
                scrollbars,
                depth + 1,
                slots.as_deref_mut(),
                false,
            );
        }

        // Layer 5: In-flow inline-level descendants
        for child in in_flow_inlines {
            Self::paint_node_content_inner(
                child,
                list,
                scrolled_child_cull,
                true,
                scrollbars,
                depth + 1,
                slots.as_deref_mut(),
                false,
            );
        }

        // Collapsed table boundaries paint once above cell content.
        if !static_cull_empty {
            Self::paint_collapsed_table_grid(node, list);
        }

        if has_scroll_offset && !static_cull_empty {
            list.push(DrawCommand::PopTransform);
        }
        if should_clip && is_visible {
            list.push(DrawCommand::PopClip);
        }
        if !inner_inherited_steps.is_empty() {
            Self::pop_clip_scroll_steps(inner_inherited_steps, list);
        }

        // Layer 6: Positioned descendants with z-index: auto, child stacking contexts with z-index: 0,
        // and inline scrollbars for non-stacking-context scroll containers within this context.
        for entry in &auto_or_zero_z {
            match entry.kind {
                HoistedKind::StackingContext => {
                    Self::paint_stacking_context_inner(
                        entry.node,
                        list,
                        root_cull,
                        child_root_cull,
                        &entry.steps,
                        false,
                        scrollbars,
                        depth + 1,
                        slots.as_deref_mut(),
                        entry.under_node_slot,
                    );
                }
                HoistedKind::PositionedNode => {
                    let eff = Self::effective_steps(entry.node.style.position, &entry.steps);
                    let entry_cull = Self::cull_with_steps(child_root_cull, eff);
                    if entry_cull.is_none_or(|c| c.width >= 0.0 && c.height >= 0.0) {
                        Self::push_clip_scroll_steps(eff, list);
                        Self::paint_node_content_inner(
                            entry.node,
                            list,
                            entry_cull,
                            true,
                            scrollbars,
                            depth + 1,
                            slots.as_deref_mut(),
                            entry.under_node_slot,
                        );
                        Self::pop_clip_scroll_steps(eff, list);
                    }
                }
                HoistedKind::Scrollbar => {
                    let eff = Self::effective_steps(entry.node.style.position, &entry.steps);
                    let entry_cull = Self::cull_with_steps(child_root_cull, eff);
                    if entry_cull.is_none_or(|c| c.width >= 0.0 && c.height >= 0.0) {
                        Self::push_clip_scroll_steps(eff, list);
                        let before_len = list.commands.len();
                        Self::emit_node_scrollbar(entry.node, list, scrollbars);
                        if list.commands.len() >= before_len + 3 && entry.node.entity_id.is_valid()
                        {
                            let thumb_idx = list.commands.len() - 2;
                            if matches!(
                                list.commands[thumb_idx],
                                DrawCommand::DrawRoundedRect { .. }
                            ) {
                                if let Some(ref mut recorder) = slots {
                                    if let Some(slot) = recorder
                                        .scroll
                                        .iter_mut()
                                        .rev()
                                        .find(|s| s.entity_id == entry.node.entity_id)
                                    {
                                        slot.thumb_cmd_idx = Some(thumb_idx);
                                    }
                                }
                            }
                        }
                        Self::pop_clip_scroll_steps(eff, list);
                    }
                }
            }
        }

        // If this stacking context node itself is a scroll container, emit its scrollbar thumb
        // above its own in-flow/Layer-6 content and strictly below Layer-7 positive-z overlays
        // and any higher-z sibling stacking contexts.
        if is_visible && Self::has_scrollbar(node, scrollbars) {
            if !inner_inherited_steps.is_empty() {
                Self::push_clip_scroll_steps(inner_inherited_steps, list);
            }
            Self::emit_node_scrollbar(node, list, scrollbars);
            if !inner_inherited_steps.is_empty() {
                Self::pop_clip_scroll_steps(inner_inherited_steps, list);
            }
        }

        // Layer 7: Child stacking contexts with positive z-index
        for entry in &positive_z {
            Self::paint_stacking_context_inner(
                entry.node,
                list,
                root_cull,
                child_root_cull,
                &entry.steps,
                false,
                scrollbars,
                depth + 1,
                slots.as_deref_mut(),
                false,
            );
        }

        if has_backdrop_filter {
            list.push(DrawCommand::PopBackdropFilter);
        }
        if transform_matrix.is_some() {
            list.push(DrawCommand::PopTransform);
        }
        if has_clip_path {
            list.push(DrawCommand::PopClipPath);
        }
        if has_filter {
            list.push(DrawCommand::PopFilter);
        }
        if has_blend_mode {
            list.push(DrawCommand::PopBlendMode);
        }
        if has_isolation {
            list.push(DrawCommand::PopIsolation);
        }
        if has_opacity {
            list.push(DrawCommand::PopOpacity);
        }
        if wrap_inherited_outside_group {
            Self::pop_clip_scroll_steps(node_eff_steps, list);
        }
    }
}
