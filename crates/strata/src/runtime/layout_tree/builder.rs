use super::super::*;

impl AppRuntime {
    /// Recursively transforms an RSX `NodeBlueprint` into a `LayoutNode` hierarchy with styling and inheritance.
    pub fn build_layout_tree(blueprint: &NodeBlueprint) -> LayoutNode {
        let ctx = InteractionContext::default();
        Self::build_layout_tree_with_interaction(blueprint, &ctx)
    }

    /// Recursively transforms an RSX `NodeBlueprint` into a `LayoutNode` hierarchy with styling, inheritance, and interaction state.
    pub fn build_layout_tree_with_interaction(
        blueprint: &NodeBlueprint,
        ctx: &InteractionContext,
    ) -> LayoutNode {
        let mut path_buf = Vec::new();
        let stylesheets = Self::collect_stylesheets_from_blueprint(blueprint);
        let sheet_index =
            (!stylesheets.is_empty()).then(|| StylesheetSelectorIndex::from_stylesheets(&stylesheets));
        let doc_inherited = if !stylesheets.is_empty() {
            Some(Self::resolve_document_root_inherited_style(
                blueprint,
                &stylesheets,
                ctx,
            ))
        } else {
            None
        };
        let mut ancestors = Vec::new();
        Self::build_layout_tree_full(
            blueprint,
            doc_inherited.as_ref(),
            &mut path_buf,
            ctx,
            &stylesheets,
            sheet_index.as_ref(),
            &mut ancestors,
            &[],
            true,
            (false, false, false),
        )
    }

    /// Recursively transforms an RSX `NodeBlueprint` into a `LayoutNode` hierarchy with styling, inheritance, and hover state.
    pub fn build_layout_tree_with_hover(
        blueprint: &NodeBlueprint,
        hovered_path: Option<&[usize]>,
    ) -> LayoutNode {
        let ctx = InteractionContext {
            hovered_path,
            ..Default::default()
        };
        Self::build_layout_tree_with_interaction(blueprint, &ctx)
    }

    /// Internal recursive tree builder passing parent ComputedStyle for W3C CSS property inheritance.
    pub fn build_layout_tree_with_parent(
        blueprint: &NodeBlueprint,
        parent_style: Option<&ComputedStyle>,
    ) -> LayoutNode {
        let mut path_buf = Vec::new();
        let ctx = InteractionContext::default();
        Self::build_layout_tree_with_interaction_context(
            blueprint,
            parent_style,
            &mut path_buf,
            &ctx,
        )
    }

    /// Internal recursive tree builder passing parent style, node path, and active hover state.
    pub fn build_layout_tree_with_context(
        blueprint: &NodeBlueprint,
        parent_style: Option<&ComputedStyle>,
        current_path: &mut Vec<usize>,
        hovered_path: Option<&[usize]>,
    ) -> LayoutNode {
        let ctx = InteractionContext {
            hovered_path,
            ..Default::default()
        };
        Self::build_layout_tree_with_interaction_context(
            blueprint,
            parent_style,
            current_path,
            &ctx,
        )
    }

    /// Internal recursive tree builder passing parent style, node path, and full interaction context.
    pub fn build_layout_tree_with_interaction_context(
        blueprint: &NodeBlueprint,
        parent_style: Option<&ComputedStyle>,
        current_path: &mut Vec<usize>,
        ctx: &InteractionContext,
    ) -> LayoutNode {
        let stylesheets = Self::collect_stylesheets_from_blueprint(blueprint);
        let sheet_index =
            (!stylesheets.is_empty()).then(|| StylesheetSelectorIndex::from_stylesheets(&stylesheets));
        let doc_inherited = if parent_style.is_none() && !stylesheets.is_empty() {
            Some(Self::resolve_document_root_inherited_style(
                blueprint,
                &stylesheets,
                ctx,
            ))
        } else {
            None
        };
        let mut ancestors = Vec::new();
        Self::build_layout_tree_full(
            blueprint,
            parent_style.or(doc_inherited.as_ref()),
            current_path,
            ctx,
            &stylesheets,
            sheet_index.as_ref(),
            &mut ancestors,
            &[],
            true,
            (false, false, false),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_layout_tree_full(
        blueprint: &NodeBlueprint,
        parent_style: Option<&ComputedStyle>,
        current_path: &mut Vec<usize>,
        ctx: &InteractionContext,
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: Option<&StylesheetSelectorIndex>,
        ancestors: &mut Vec<CascadeElementMeta>,
        preceding_siblings: &[CascadeElementMeta],
        is_last_element_child: bool,
        group_state: (bool, bool, bool),
    ) -> LayoutNode {
        let max_build_depth = if cfg!(debug_assertions) { 128 } else { 256 };
        if current_path.len() >= max_build_depth {
            let style = match parent_style {
                Some(p) => ComputedStyle::inherit_from(p),
                None => ComputedStyle::default(),
            };
            return LayoutNode::new(style);
        }
        match blueprint {
            NodeBlueprint::Element {
                tag,
                classes,
                attributes,
                children,
                ..
            } => {
                let entity_id = blueprint
                    .entity_id()
                    .unwrap_or(strata_primitives::EntityId::NONE);

                // <style> tags are registered in `stylesheets` and emit a hidden placeholder node
                // so 1-to-1 blueprint/layout child index correspondence is preserved.
                if Self::is_style_tag(tag) {
                    let mut style = ComputedStyle::default();
                    style.display = Display::None;
                    return LayoutNode::new(style).with_entity_id(entity_id);
                }

                let (mut style, current_meta_opt) = Self::resolve_element_cascade_style(
                    tag,
                    classes,
                    attributes,
                    parent_style,
                    current_path,
                    ctx,
                    stylesheets,
                    ancestors,
                    preceding_siblings,
                    is_last_element_child,
                    group_state,
                );

                Self::apply_top_layer_position_override(tag, attributes, &mut style);

                let own_interaction_flags = Self::compute_element_interaction_flags(
                    tag,
                    classes,
                    attributes,
                    &style,
                    stylesheets,
                    sheet_index,
                    current_meta_opt.as_ref(),
                );

                // 1. Vector SVG handling (runs AFTER full cascade so inherited `color`, `w-*`/`h-*`,
                // custom properties, and `:hover` overrides apply to `<svg stroke="currentColor">`).
                if matches!(tag, Tag::Svg | Tag::Path) {
                    if let Some(mut svg_node) =
                        Self::try_build_svg_leaf_node(blueprint, attributes, &mut style, entity_id)
                    {
                        svg_node.interaction_flags = own_interaction_flags;
                        Self::apply_portal_and_anchor_metadata(&mut svg_node, tag, attributes);
                        return svg_node;
                    }
                }

                // 2. Input / Textarea handling: synthesize text from value, children, or placeholder
                if matches!(tag, Tag::Input | Tag::Textarea) {
                    let mut input_node = Self::build_input_leaf_node(
                        blueprint,
                        matches!(tag, Tag::Textarea),
                        attributes,
                        *style,
                        entity_id,
                    );
                    input_node.interaction_flags = own_interaction_flags;
                    Self::apply_portal_and_anchor_metadata(&mut input_node, tag, attributes);
                    return input_node;
                }

                // Replaced raster images: decode a base64 PNG data URI and carry
                // its intrinsic dimensions on the layout node for painting.
                if matches!(tag, Tag::Img) {
                    if let Some(mut img_node) =
                        Self::try_build_img_leaf_node(attributes, &mut style, entity_id)
                    {
                        img_node.interaction_flags = own_interaction_flags;
                        Self::apply_portal_and_anchor_metadata(&mut img_node, tag, attributes);
                        return img_node;
                    }
                }

                // 2D / 3D / Custom GPU Surface Viewport handling
                let canvas2d_payload = Self::extract_canvas2d_payload(attributes);
                if (canvas2d_payload.is_some()
                    || matches!(tag, Tag::Canvas)
                    || matches!(tag, Tag::Custom("Canvas3D" | "Canvas2D")))
                    && Self::apply_canvas3d_sizing_and_check_leaf(attributes, children, &mut style)
                {
                    let mut canvas_node = LayoutNode::new(*style).with_entity_id(entity_id);
                    canvas_node.interaction_flags = own_interaction_flags;
                    if let Some(payload) = canvas2d_payload {
                        canvas_node.scene_3d = Some(strata_layout::ViewportSceneHandle(payload));
                    } else if let Some(scene_arc) =
                        strata_render::scene3d::extract_scene3d_arc_from_blueprint(blueprint)
                    {
                        canvas_node.scene_3d = Some(strata_layout::ViewportSceneHandle(scene_arc));
                    }
                    Self::apply_portal_and_anchor_metadata(&mut canvas_node, tag, attributes);
                    return canvas_node;
                }

                Self::apply_single_text_inline_intrinsic_sizing(&mut style, children);

                let child_group_state =
                    if (own_interaction_flags & strata_layout::NODE_HAS_GROUP_MARKER) != 0 {
                        let self_hovered = ctx
                            .hovered_path
                            .is_some_and(|h| h.starts_with(current_path));
                        let self_focused = ctx
                            .focused_path
                            .is_some_and(|f| f.starts_with(current_path));
                        let self_active = self_hovered && ctx.is_mouse_down;
                        (
                            group_state.0 || self_hovered,
                            group_state.1 || self_focused,
                            group_state.2 || self_active,
                        )
                    } else {
                        group_state
                    };

                let pushed_ancestor = if let Some(meta) = current_meta_opt {
                    ancestors.push(meta);
                    true
                } else {
                    false
                };

                let child_nodes = Self::build_flattened_children_full(
                    children,
                    Some(&style),
                    current_path,
                    ctx,
                    stylesheets,
                    sheet_index,
                    ancestors,
                    child_group_state,
                );

                if pushed_ancestor {
                    ancestors.pop();
                }

                let mut node_flags = own_interaction_flags;
                let mut child_has_group_hover = false;
                for c in &child_nodes {
                    if (c.interaction_flags & strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT) != 0 {
                        child_has_group_hover = true;
                        break;
                    }
                }
                if child_has_group_hover {
                    node_flags |= strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT;
                    if (node_flags & strata_layout::NODE_HAS_GROUP_MARKER) != 0 {
                        node_flags |= strata_layout::NODE_HAS_HOVER_EFFECT;
                    }
                }

                let mut node =
                    LayoutNode::with_children(*style, child_nodes).with_entity_id(entity_id);
                node.interaction_flags = node_flags;
                Self::attach_scene_payload(&mut node, tag, blueprint, attributes, canvas2d_payload);
                Self::apply_portal_and_anchor_metadata(&mut node, tag, attributes);
                node
            }
            NodeBlueprint::Text(text) => {
                Self::build_text_leaf_layout_node(text.clone(), parent_style)
            }
            NodeBlueprint::DynamicText(dyn_fn) => {
                Self::build_text_leaf_layout_node(dyn_fn(), parent_style)
            }
            NodeBlueprint::Fragment(children) => {
                let mut style = Box::new(match parent_style {
                    Some(p) => ComputedStyle::inherit_from(p),
                    None => ComputedStyle::default(),
                });
                style.display = Display::Flex;
                style.flex_direction = FlexDirection::Column;

                let child_nodes = Self::build_flattened_children_full(
                    children,
                    Some(&style),
                    current_path,
                    ctx,
                    stylesheets,
                    sheet_index,
                    ancestors,
                    group_state,
                );

                LayoutNode::with_children(*style, child_nodes)
            }
            NodeBlueprint::Empty => Self::build_empty_leaf_layout_node(),
        }
    }

    #[inline(never)]
    pub(crate) fn build_text_leaf_layout_node(
        text: String,
        parent_style: Option<&ComputedStyle>,
    ) -> LayoutNode {
        let mut style = match parent_style {
            Some(p) => ComputedStyle::inherit_from(p),
            None => ComputedStyle::default(),
        };
        style.display = Display::Inline;
        let is_mono = strata_layout::is_monospace_family(style.font_family);
        let (w, h) = strata_layout::measure_text_bounds_styled_with_family(
            &text,
            style.font_size,
            style.line_height,
            None,
            is_mono,
            style.font_family,
            style.font_weight,
            style.font_style,
        );
        style.width = Dimension::Px(w.ceil());
        style.height = Dimension::Px(h);
        LayoutNode::with_text(style, text)
    }

    #[inline(never)]
    fn build_empty_leaf_layout_node() -> LayoutNode {
        let mut style = ComputedStyle::default();
        style.display = Display::None;
        LayoutNode::new(style)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_flattened_children_full(
        children: &[NodeBlueprint],
        parent_style: Option<&ComputedStyle>,
        parent_path: &mut Vec<usize>,
        ctx: &InteractionContext,
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: Option<&StylesheetSelectorIndex>,
        ancestors: &mut Vec<CascadeElementMeta>,
        group_state: (bool, bool, bool),
    ) -> Vec<LayoutNode> {
        if parent_path.len() >= 256 {
            return Vec::new();
        }
        let mut flat = Vec::with_capacity(children.len());
        for child in children {
            Self::flatten_blueprints(child, &mut flat);
        }

        let last_elem_flat_idx = if !stylesheets.is_empty() {
            flat.iter().rposition(
                |bp| matches!(bp, NodeBlueprint::Element { tag, .. } if !Self::is_style_tag(tag)),
            )
        } else {
            None
        };

        let mut out = Vec::with_capacity(flat.len());
        let mut preceding_siblings: Vec<CascadeElementMeta> = Vec::new();

        for (idx, child_bp) in flat.into_iter().enumerate() {
            parent_path.push(idx);
            let is_last_elem = last_elem_flat_idx == Some(idx);
            let node = Self::build_layout_tree_full(
                child_bp,
                parent_style,
                parent_path,
                ctx,
                stylesheets,
                sheet_index,
                ancestors,
                &preceding_siblings,
                is_last_elem,
                group_state,
            );
            if !stylesheets.is_empty() {
                if let NodeBlueprint::Element {
                    tag,
                    classes,
                    attributes,
                    ..
                } = child_bp
                {
                    if !Self::is_style_tag(tag) {
                        let is_hovered =
                            ctx.hovered_path.is_some_and(|h| h.starts_with(parent_path));
                        let is_focused =
                            ctx.focused_path.is_some_and(|f| f.starts_with(parent_path));
                        let is_active = is_hovered && ctx.is_mouse_down;
                        let is_disabled = attributes.iter().any(|attr| match attr {
                            strata_dom::Attribute::Property { key, value } => {
                                key.eq_ignore_ascii_case("disabled")
                                    && !value.eq_ignore_ascii_case("false")
                            }
                            _ => false,
                        });
                        let (class_vec, id_val, attr_vec) =
                            Self::extract_element_selector_meta(classes, attributes);
                        preceding_siblings.push(CascadeElementMeta {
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
                        });
                    }
                }
            }
            parent_path.pop();
            out.push(node);
        }
        out
    }

    /// Recursively flattens Fragment blueprints so child elements splice directly into parent layout contexts.
    pub(crate) fn append_child_layout_nodes_with_interaction_context(
        blueprint: &NodeBlueprint,
        parent_style: Option<&ComputedStyle>,
        parent_path: &mut Vec<usize>,
        child_counter: &mut usize,
        ctx: &InteractionContext,
        out: &mut Vec<LayoutNode>,
    ) {
        if parent_path.len() >= 256 {
            return;
        }
        if let NodeBlueprint::Fragment(children) = blueprint {
            for child in children {
                Self::append_child_layout_nodes_with_interaction_context(
                    child,
                    parent_style,
                    parent_path,
                    child_counter,
                    ctx,
                    out,
                );
            }
        } else {
            let this_idx = *child_counter;
            *child_counter += 1;
            parent_path.push(this_idx);
            let node = Self::build_layout_tree_with_interaction_context(
                blueprint,
                parent_style,
                parent_path,
                ctx,
            );
            parent_path.pop();
            out.push(node);
        }
    }

    /// Recursively flattens Fragment blueprints so child elements splice directly into parent layout contexts.
    pub(crate) fn append_child_layout_nodes_with_context(
        blueprint: &NodeBlueprint,
        parent_style: Option<&ComputedStyle>,
        parent_path: &mut Vec<usize>,
        child_counter: &mut usize,
        hovered_path: Option<&[usize]>,
        out: &mut Vec<LayoutNode>,
    ) {
        let ctx = InteractionContext {
            hovered_path,
            ..Default::default()
        };
        Self::append_child_layout_nodes_with_interaction_context(
            blueprint,
            parent_style,
            parent_path,
            child_counter,
            &ctx,
            out,
        );
    }

    /// Recursively flattens Fragment blueprints so child elements splice directly into parent layout contexts.
    pub fn append_child_layout_nodes(
        blueprint: &NodeBlueprint,
        parent_style: Option<&ComputedStyle>,
        out: &mut Vec<LayoutNode>,
    ) {
        let mut path_buf = Vec::new();
        let mut child_counter = out.len();
        Self::append_child_layout_nodes_with_context(
            blueprint,
            parent_style,
            &mut path_buf,
            &mut child_counter,
            None,
            out,
        );
    }

    /// Iteratively flattens Fragment blueprints for linear child index alignment without call-stack recursion.
    pub(crate) fn flatten_blueprints<'a>(bp: &'a NodeBlueprint, out: &mut Vec<&'a NodeBlueprint>) {
        let mut stack = vec![bp];
        while let Some(current) = stack.pop() {
            if let NodeBlueprint::Fragment(children) = current {
                for c in children.iter().rev() {
                    stack.push(c);
                }
            } else {
                out.push(current);
            }
        }
    }

    fn extract_canvas2d_payload(
        attributes: &[strata_dom::Attribute],
    ) -> Option<std::sync::Arc<dyn std::any::Any + Send + Sync>> {
        attributes.iter().find_map(|attr| {
            if let strata_dom::Attribute::ScenePayload(payload) = attr {
                if payload
                            .downcast_ref::<Vec<strata_render::canvas2d::CanvasCommand>>()
                            .is_some()
                            || payload
                                .downcast_ref::<std::sync::Arc<
                                    Vec<strata_render::canvas2d::CanvasCommand>,
                                >>()
                                .is_some()
                            || payload
                                .downcast_ref::<strata_render::canvas2d::Canvas2DPaintCallback>()
                                .is_some()
                            || payload
                                .downcast_ref::<strata_render::custom_shader::GpuSurfaceCallback>()
                                .is_some()
                        {
                            return Some(std::sync::Arc::clone(payload));
                        }
            }
            None
        })
    }

    fn attach_scene_payload(
        node: &mut LayoutNode,
        tag: &Tag,
        blueprint: &NodeBlueprint,
        attributes: &[strata_dom::Attribute],
        canvas2d_payload: Option<std::sync::Arc<dyn std::any::Any + Send + Sync>>,
    ) {
        if let Some(payload) = canvas2d_payload {
            node.scene_3d = Some(strata_layout::ViewportSceneHandle(payload));
        } else if matches!(tag, Tag::Canvas | Tag::Custom("Canvas3D")) {
            if let Some(scene_arc) =
                strata_render::scene3d::extract_scene3d_arc_from_blueprint(blueprint)
            {
                node.scene_3d = Some(strata_layout::ViewportSceneHandle(scene_arc));
            }
        } else {
            for attr in attributes {
                if let strata_dom::Attribute::ScenePayload(payload) = attr {
                    node.scene_3d = Some(strata_layout::ViewportSceneHandle(
                        std::sync::Arc::clone(payload),
                    ));
                    break;
                }
            }
        }
    }

    /// Re-evaluates styling with the current interaction state, recomputes layout, and compiles display list.
    pub fn rebuild_layout_tree(&mut self) {
        self.applied_scroll_offsets.clear();
        self.applied_portal_offsets.clear();
        let stylesheets = Self::collect_stylesheets_from_blueprint(&self.root_blueprint);
        for sheet in &stylesheets {
            self.register_keyframes_stylesheet(sheet);
        }
        let rebuild_start = std::time::Instant::now();
        let ctx = self.interaction_context();
        self.layout_root = Self::build_layout_tree_with_interaction(&self.root_blueprint, &ctx);
        self.last_built_is_mouse_down = self.is_mouse_down;
        self.sync_active_input_layout();
        let now_ms = self.now_ms();
        self.sync_tree_animations(now_ms);
        let compute_start = std::time::Instant::now();
        self.frame_profile.rebuild += compute_start.duration_since(rebuild_start);
        self.layout_root
            .compute_layout(self.viewport_width, self.viewport_height);
        Self::sync_layout_to_ir(&self.layout_root, &mut self.ir_graph);
        self.layout_computations += 1;
        self.frame_profile.layout += compute_start.elapsed();
        if perf_logging_enabled() {
            perf_log_ms(
                "compute_layout_rebuild",
                compute_start,
                format!(
                    "{} layout nodes",
                    perf_count_layout_nodes(&self.layout_root)
                ),
            );
        }
        self.apply_viewport_clamps();
        self.apply_scroll_offsets();
        self.dispatch_resize_observers();
        self.spatial_index
            .rebuild(&self.root_blueprint, &self.layout_root);
        self.compile_display_list();
        self.flush_pending_focus_commands();
    }

    /// Number of full layout computations performed by this runtime.
    pub fn layout_compute_count(&self) -> u64 {
        self.layout_computations
    }
}
