use super::super::*;

impl AppRuntime {
    /// Locates a blueprint node given its hierarchical index path.
    pub fn find_blueprint_at_path<'a>(
        blueprint: &'a NodeBlueprint,
        path: &[usize],
    ) -> Option<&'a NodeBlueprint> {
        let mut cur = blueprint;
        for &idx in path {
            match cur {
                NodeBlueprint::Element { children, .. } => {
                    let mut flat = Vec::new();
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                    if idx >= flat.len() {
                        return None;
                    }
                    cur = flat[idx];
                }
                NodeBlueprint::Fragment(children) => {
                    let mut flat = Vec::new();
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                    if idx >= flat.len() {
                        return None;
                    }
                    cur = flat[idx];
                }
                _ => return None,
            }
        }
        Some(cur)
    }

    /// Compiles a reactive blueprint tree into a 64-byte cache-aligned UiIrGraph.
    pub fn build_ir_graph(blueprint: &NodeBlueprint) -> strata_dom::UiIrGraph {
        let mut graph = strata_dom::UiIrGraph::new();
        let root_id = blueprint.compile_to_ir(&mut graph);
        graph.root_id = if root_id.is_null() {
            None
        } else {
            Some(root_id)
        };
        graph.recompute_subtree_spans();
        graph
    }

    /// Synchronizes computed 2D geometry from LayoutNode hierarchy to UiIrGraph FixedRect coordinates.
    pub fn sync_layout_to_ir(layout_root: &LayoutNode, ir_graph: &mut strata_dom::UiIrGraph) {
        if let Some(root_id) = ir_graph.root_id {
            Self::sync_layout_to_ir_recursive(layout_root, ir_graph, root_id);
        }
    }

    pub(crate) fn sync_layout_to_ir_recursive(
        layout_node: &LayoutNode,
        ir_graph: &mut strata_dom::UiIrGraph,
        ir_id: strata_dom::NodeId,
    ) {
        if ir_id.is_null() {
            return;
        }
        if let Some(node) = ir_graph.get_mut(ir_id) {
            node.layout_rect = strata_dom::FixedRect::from_f32(
                layout_node.geometry.border_box.x,
                layout_node.geometry.border_box.y,
                layout_node.geometry.border_box.width,
                layout_node.geometry.border_box.height,
            );
        }

        let first_child = ir_graph
            .get(ir_id)
            .map(|n| n.first_child)
            .unwrap_or(strata_dom::NodeId::NULL);
        let mut curr_ir_child = first_child;
        let mut layout_child_idx = 0;
        while !curr_ir_child.is_null() && layout_child_idx < layout_node.children.len() {
            let next_ir_child = ir_graph
                .get(curr_ir_child)
                .map(|n| n.next_sibling)
                .unwrap_or(strata_dom::NodeId::NULL);
            Self::sync_layout_to_ir_recursive(
                &layout_node.children[layout_child_idx],
                ir_graph,
                curr_ir_child,
            );
            curr_ir_child = next_ir_child;
            layout_child_idx += 1;
        }
    }

    /// Synchronizes computed 2D geometry into `ir_graph` strictly within the subtree at `path`.
    ///
    /// Returns `true` when `path` matched the existing IR tree topology in-place (preserving all
    /// untouched nodes without rebuilding `UiIrGraph`), or `false` if child counts diverged and
    /// a full `build_ir_graph` + `sync_layout_to_ir` rebuild is required.
    pub(crate) fn sync_layout_to_ir_for_path(
        layout_root: &LayoutNode,
        ir_graph: &mut strata_dom::UiIrGraph,
        path: &[usize],
    ) -> bool {
        let Some(mut ir_id) = ir_graph.root_id else {
            return false;
        };
        let mut layout_node = layout_root;
        for &idx in path {
            let Some(next_layout) = layout_node.children.get(idx) else {
                return false;
            };
            let mut curr_ir = ir_graph
                .get(ir_id)
                .map(|n| n.first_child)
                .unwrap_or(strata_dom::NodeId::NULL);
            for _ in 0..idx {
                if curr_ir.is_null() {
                    return false;
                }
                curr_ir = ir_graph
                    .get(curr_ir)
                    .map(|n| n.next_sibling)
                    .unwrap_or(strata_dom::NodeId::NULL);
            }
            if curr_ir.is_null() {
                return false;
            }
            ir_id = curr_ir;
            layout_node = next_layout;
        }
        Self::sync_layout_to_ir_checked(layout_node, ir_graph, ir_id)
    }

    fn sync_layout_to_ir_checked(
        layout_node: &LayoutNode,
        ir_graph: &mut strata_dom::UiIrGraph,
        ir_id: strata_dom::NodeId,
    ) -> bool {
        let Some(node) = ir_graph.get_mut(ir_id) else {
            return false;
        };
        if node.child_count as usize != layout_node.children.len() {
            return false;
        }
        node.layout_rect = strata_dom::FixedRect::from_f32(
            layout_node.geometry.border_box.x,
            layout_node.geometry.border_box.y,
            layout_node.geometry.border_box.width,
            layout_node.geometry.border_box.height,
        );
        if node.tag == strata_dom::IrTag::Text {
            if let Some(ref text) = layout_node.text {
                let mut h = 0xcbf29ce484222325u64;
                for &b in text.as_bytes() {
                    h ^= b as u64;
                    h = h.wrapping_mul(0x100000001b3u64);
                }
                node.memo_hash = h;
            }
        }
        let mut curr_ir_child = node.first_child;
        for child_layout in &layout_node.children {
            if curr_ir_child.is_null() {
                return false;
            }
            let next_ir_child = ir_graph
                .get(curr_ir_child)
                .map(|n| n.next_sibling)
                .unwrap_or(strata_dom::NodeId::NULL);
            if !Self::sync_layout_to_ir_checked(child_layout, ir_graph, curr_ir_child) {
                return false;
            }
            curr_ir_child = next_ir_child;
        }
        curr_ir_child.is_null()
    }

    /// Reconstructs a LayoutNode hierarchy directly from a UiIrGraph.
    pub fn build_layout_from_ir(
        graph: &strata_dom::UiIrGraph,
        node_id: strata_dom::NodeId,
    ) -> LayoutNode {
        let ir_node = match graph.get(node_id) {
            Some(n) => n,
            None => return LayoutNode::new(ComputedStyle::default()),
        };

        let mut style = ComputedStyle::default();
        match ir_node.tag {
            strata_dom::IrTag::FlexContainer => {
                style.display = Display::Flex;
            }
            strata_dom::IrTag::GridContainer => {
                style.display = Display::Grid;
            }
            strata_dom::IrTag::Span | strata_dom::IrTag::Text => {
                style.display = Display::Inline;
            }
            _ => {
                style.display = Display::Block;
            }
        }

        let mut children = Vec::with_capacity(ir_node.child_count as usize);
        let mut child_id = ir_node.first_child;
        while !child_id.is_null() {
            let next_sibling = graph
                .get(child_id)
                .map(|n| n.next_sibling)
                .unwrap_or(strata_dom::NodeId::NULL);
            children.push(Self::build_layout_from_ir(graph, child_id));
            child_id = next_sibling;
        }

        let mut layout_node = LayoutNode::with_children(style, children);
        let (x, y, w, h) = ir_node.layout_rect.to_f32();
        if w > 0.0 || h > 0.0 {
            let rect = strata_layout::Rect::new(x, y, w, h);
            layout_node.geometry.border_box = rect;
            layout_node.geometry.content_box = rect;
            layout_node.geometry.padding_box = rect;
            layout_node.geometry.margin_box = rect;
        }
        layout_node
    }

    /// Locates a mutable LayoutNode in the layout hierarchy by its hierarchical tree path.
    pub fn find_layout_node_mut<'a>(
        root: &'a mut LayoutNode,
        path: &[usize],
    ) -> Option<&'a mut LayoutNode> {
        let mut cur = root;
        for &idx in path {
            if idx >= cur.children.len() {
                return None;
            }
            cur = &mut cur.children[idx];
        }
        Some(cur)
    }

    /// Recursively collects dynamic text node bindings with their exact hierarchical paths.
    pub fn collect_dynamic_text_bindings(
        blueprint: &NodeBlueprint,
        parent_path: &mut Vec<usize>,
        bindings: &mut Vec<DynamicTextBinding>,
    ) {
        if parent_path.len() >= 256 {
            return;
        }
        match blueprint {
            NodeBlueprint::Element { children, .. } => {
                let mut child_counter = 0;
                for child in children {
                    Self::collect_child_dynamic_text_bindings(
                        child,
                        parent_path,
                        &mut child_counter,
                        bindings,
                    );
                }
            }
            NodeBlueprint::Fragment(children) => {
                let mut child_counter = 0;
                for child in children {
                    Self::collect_child_dynamic_text_bindings(
                        child,
                        parent_path,
                        &mut child_counter,
                        bindings,
                    );
                }
            }
            NodeBlueprint::DynamicText(f) => {
                let val = f();
                bindings.push(DynamicTextBinding {
                    path: parent_path.clone(),
                    closure: f.clone(),
                    last_value: val,
                });
            }
            _ => {}
        }
    }

    fn collect_child_dynamic_text_bindings(
        blueprint: &NodeBlueprint,
        parent_path: &mut Vec<usize>,
        child_counter: &mut usize,
        bindings: &mut Vec<DynamicTextBinding>,
    ) {
        if let NodeBlueprint::Fragment(children) = blueprint {
            for child in children {
                Self::collect_child_dynamic_text_bindings(
                    child,
                    parent_path,
                    child_counter,
                    bindings,
                );
            }
        } else {
            let this_idx = *child_counter;
            *child_counter += 1;
            parent_path.push(this_idx);
            Self::collect_dynamic_text_bindings(blueprint, parent_path, bindings);
            parent_path.pop();
        }
    }
}
