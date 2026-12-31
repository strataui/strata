/// Safely escapes special JSON string characters.
pub fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// Serialized Chrome DevTools DOM Node hierarchy.
#[derive(Debug, Clone, PartialEq)]
pub struct CdpDomNode {
    pub node_id: u64,
    pub backend_node_id: u64,
    pub parent_id: Option<u64>,
    pub node_type: u32,
    pub node_name: String,
    pub local_name: String,
    pub node_value: String,
    pub child_node_count: u32,
    pub children: Vec<CdpDomNode>,
    pub attributes: Vec<String>,
}

impl CdpDomNode {
    /// Serializes the node and its recursive children into standard CDP JSON.
    pub fn to_json(&self) -> String {
        let mut s = String::new();
        s.push('{');
        s.push_str(&format!(
            r#""nodeId":{},"backendNodeId":{},"nodeType":{},"nodeName":"{}","localName":"{}","nodeValue":"{}","childNodeCount":{}"#,
            self.node_id,
            self.backend_node_id,
            self.node_type,
            self.node_name,
            self.local_name,
            escape_json(&self.node_value),
            self.child_node_count
        ));
        if let Some(pid) = self.parent_id {
            s.push_str(&format!(r#","parentId":{}"#, pid));
        }
        if !self.attributes.is_empty() {
            s.push_str(r#","attributes":["#);
            for (i, attr) in self.attributes.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                s.push('"');
                s.push_str(&escape_json(attr));
                s.push('"');
            }
            s.push(']');
        }
        if !self.children.is_empty() {
            s.push_str(r#","children":["#);
            for (i, child) in self.children.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(&child.to_json());
            }
            s.push(']');
        }
        s.push('}');
        s
    }

    /// Finds a mutable reference to a node by its CDP node ID.
    pub fn find_node_mut(&mut self, target_id: u64) -> Option<&mut CdpDomNode> {
        if self.node_id == target_id {
            return Some(self);
        }
        for child in &mut self.children {
            if let Some(n) = child.find_node_mut(target_id) {
                return Some(n);
            }
        }
        None
    }

    /// Finds a node by its CDP node ID.
    pub fn find_node(&self, target_id: u64) -> Option<&CdpDomNode> {
        if self.node_id == target_id {
            return Some(self);
        }
        for child in &self.children {
            if let Some(n) = child.find_node(target_id) {
                return Some(n);
            }
        }
        None
    }

    /// Updates the text/node value of the target node.
    pub fn set_node_value(&mut self, target_id: u64, val: &str) -> bool {
        if let Some(node) = self.find_node_mut(target_id) {
            node.node_value = val.to_string();
            true
        } else {
            false
        }
    }

    /// Sets or adds an attribute key-value pair on the target node.
    pub fn set_attribute(&mut self, target_id: u64, name: &str, val: &str) -> bool {
        if let Some(node) = self.find_node_mut(target_id) {
            let mut found = false;
            let mut i = 0;
            while i < node.attributes.len() {
                if node.attributes[i] == name {
                    if i + 1 < node.attributes.len() {
                        node.attributes[i + 1] = val.to_string();
                    } else {
                        node.attributes.push(val.to_string());
                    }
                    found = true;
                    break;
                }
                i += 2;
            }
            if !found {
                node.attributes.push(name.to_string());
                node.attributes.push(val.to_string());
            }
            true
        } else {
            false
        }
    }

    /// Removes an attribute from the target node by name.
    pub fn remove_attribute(&mut self, target_id: u64, name: &str) -> bool {
        if let Some(node) = self.find_node_mut(target_id) {
            let mut i = 0;
            while i < node.attributes.len() {
                if node.attributes[i] == name {
                    node.attributes.remove(i);
                    if i < node.attributes.len() {
                        node.attributes.remove(i);
                    }
                    return true;
                }
                i += 2;
            }
            false
        } else {
            false
        }
    }

    /// Retrieves an attribute value on this node.
    pub fn get_attribute(&self, name: &str) -> Option<String> {
        let mut i = 0;
        while i < self.attributes.len() {
            if self.attributes[i] == name {
                return self.attributes.get(i + 1).cloned();
            }
            i += 2;
        }
        None
    }

    /// Finds the first descendant matching a simple selector (`.class`, `#id`, or tag).
    pub fn query_selector(&self, selector: &str) -> Option<u64> {
        let sel = selector.trim();
        if let Some(class_name) = sel.strip_prefix('.') {
            self.find_first_matching(&|n| {
                n.get_attribute("class")
                    .map(|c| c.split_whitespace().any(|cls| cls == class_name))
                    .unwrap_or(false)
            })
        } else if let Some(id_name) = sel.strip_prefix('#') {
            self.find_first_matching(&|n| n.get_attribute("id").as_deref() == Some(id_name))
        } else {
            let tag_lower = sel.to_lowercase();
            self.find_first_matching(&|n| {
                n.local_name == tag_lower || n.node_name.to_lowercase() == tag_lower
            })
        }
    }

    /// Collects all descendants matching a simple selector.
    pub fn query_selector_all(&self, selector: &str) -> Vec<u64> {
        let sel = selector.trim();
        let mut results = Vec::new();
        if let Some(class_name) = sel.strip_prefix('.') {
            self.collect_matching(
                &|n| {
                    n.get_attribute("class")
                        .map(|c| c.split_whitespace().any(|cls| cls == class_name))
                        .unwrap_or(false)
                },
                &mut results,
            );
        } else if let Some(id_name) = sel.strip_prefix('#') {
            self.collect_matching(
                &|n| n.get_attribute("id").as_deref() == Some(id_name),
                &mut results,
            );
        } else {
            let tag_lower = sel.to_lowercase();
            self.collect_matching(
                &|n| n.local_name == tag_lower || n.node_name.to_lowercase() == tag_lower,
                &mut results,
            );
        }
        results
    }

    fn find_first_matching(&self, pred: &dyn Fn(&CdpDomNode) -> bool) -> Option<u64> {
        if pred(self) {
            return Some(self.node_id);
        }
        for child in &self.children {
            if let Some(id) = child.find_first_matching(pred) {
                return Some(id);
            }
        }
        None
    }

    fn collect_matching(&self, pred: &dyn Fn(&CdpDomNode) -> bool, out: &mut Vec<u64>) {
        if pred(self) {
            out.push(self.node_id);
        }
        for child in &self.children {
            child.collect_matching(pred, out);
        }
    }
}

/// Builds a Chrome DevTools DOM tree from a `UiIrGraph`.
pub fn build_cdp_tree_from_ir(graph: &strata_dom::UiIrGraph) -> Option<CdpDomNode> {
    let root_id = graph.root_id?;
    let mut next_cdp_id = 2u64;
    let root_child = build_cdp_node_from_ir_recursive(graph, root_id, 1, &mut next_cdp_id);

    Some(CdpDomNode {
        node_id: 1,
        backend_node_id: 1,
        parent_id: None,
        node_type: 9, // DOCUMENT_NODE
        node_name: "#document".to_string(),
        local_name: String::new(),
        node_value: String::new(),
        child_node_count: 1,
        children: vec![root_child],
        attributes: Vec::new(),
    })
}

fn build_cdp_node_from_ir_recursive(
    graph: &strata_dom::UiIrGraph,
    ir_id: strata_dom::NodeId,
    parent_cdp_id: u64,
    next_cdp_id: &mut u64,
) -> CdpDomNode {
    let node = graph.get(ir_id).copied().unwrap_or_default();
    let cdp_id = *next_cdp_id;
    *next_cdp_id += 1;

    let (node_name, local_name, node_type) = match node.tag {
        strata_dom::IrTag::Text => ("#text".to_string(), String::new(), 3),
        strata_dom::IrTag::Div => ("DIV".to_string(), "div".to_string(), 1),
        strata_dom::IrTag::Span => ("SPAN".to_string(), "span".to_string(), 1),
        strata_dom::IrTag::Button => ("BUTTON".to_string(), "button".to_string(), 1),
        strata_dom::IrTag::Input => ("INPUT".to_string(), "input".to_string(), 1),
        strata_dom::IrTag::Image => ("IMG".to_string(), "img".to_string(), 1),
        strata_dom::IrTag::Svg => ("svg".to_string(), "svg".to_string(), 1),
        strata_dom::IrTag::Canvas3D => ("CANVAS".to_string(), "canvas".to_string(), 1),
        strata_dom::IrTag::ScrollView
        | strata_dom::IrTag::FlexContainer
        | strata_dom::IrTag::GridContainer
        | strata_dom::IrTag::ComponentRoot => ("DIV".to_string(), "div".to_string(), 1),
    };

    let (x, y, w, h) = node.layout_rect.to_f32();
    let attributes = vec![
        "data-ir-id".to_string(),
        format!("{}", ir_id.0),
        "data-rect".to_string(),
        format!("{:.1},{:.1},{:.1},{:.1}", x, y, w, h),
    ];

    let mut children = Vec::new();
    let mut curr_child = node.first_child;
    while !curr_child.is_null() {
        let child_cdp = build_cdp_node_from_ir_recursive(graph, curr_child, cdp_id, next_cdp_id);
        let next_sib = graph
            .get(curr_child)
            .map(|c| c.next_sibling)
            .unwrap_or(strata_dom::NodeId::NULL);
        children.push(child_cdp);
        curr_child = next_sib;
    }

    CdpDomNode {
        node_id: cdp_id,
        backend_node_id: cdp_id,
        parent_id: Some(parent_cdp_id),
        node_type,
        node_name,
        local_name,
        node_value: String::new(),
        child_node_count: children.len() as u32,
        children,
        attributes,
    }
}

/// Builds a Chrome DevTools DOM tree from a `NodeBlueprint`.
pub fn build_cdp_tree_from_blueprint(blueprint: &strata_dom::NodeBlueprint) -> CdpDomNode {
    let mut next_cdp_id = 2u64;
    let root_child = build_cdp_node_from_blueprint_recursive(blueprint, 1, &mut next_cdp_id);

    CdpDomNode {
        node_id: 1,
        backend_node_id: 1,
        parent_id: None,
        node_type: 9,
        node_name: "#document".to_string(),
        local_name: String::new(),
        node_value: String::new(),
        child_node_count: 1,
        children: vec![root_child],
        attributes: Vec::new(),
    }
}

fn build_cdp_node_from_blueprint_recursive(
    blueprint: &strata_dom::NodeBlueprint,
    parent_cdp_id: u64,
    next_cdp_id: &mut u64,
) -> CdpDomNode {
    let cdp_id = *next_cdp_id;
    *next_cdp_id += 1;

    match blueprint {
        strata_dom::NodeBlueprint::Element {
            tag,
            classes,
            attributes: raw_attrs,
            children: raw_children,
            ..
        } => {
            let tag_name = format!("{:?}", tag).to_uppercase();
            let local_name = format!("{:?}", tag).to_lowercase();
            let mut attrs = Vec::new();
            if !classes.is_empty() {
                attrs.push("class".to_string());
                attrs.push(classes.join(" "));
            }
            for attr in raw_attrs {
                if let strata_dom::Attribute::Property { key, value } = attr {
                    attrs.push(key.clone());
                    attrs.push(value.clone());
                }
            }

            let mut children = Vec::with_capacity(raw_children.len());
            for child in raw_children {
                children.push(build_cdp_node_from_blueprint_recursive(
                    child,
                    cdp_id,
                    next_cdp_id,
                ));
            }

            CdpDomNode {
                node_id: cdp_id,
                backend_node_id: cdp_id,
                parent_id: Some(parent_cdp_id),
                node_type: 1,
                node_name: tag_name,
                local_name,
                node_value: String::new(),
                child_node_count: children.len() as u32,
                children,
                attributes: attrs,
            }
        }
        strata_dom::NodeBlueprint::Text(text) => CdpDomNode {
            node_id: cdp_id,
            backend_node_id: cdp_id,
            parent_id: Some(parent_cdp_id),
            node_type: 3,
            node_name: "#text".to_string(),
            local_name: String::new(),
            node_value: text.clone(),
            child_node_count: 0,
            children: Vec::new(),
            attributes: Vec::new(),
        },
        strata_dom::NodeBlueprint::DynamicText(getter) => CdpDomNode {
            node_id: cdp_id,
            backend_node_id: cdp_id,
            parent_id: Some(parent_cdp_id),
            node_type: 3,
            node_name: "#text".to_string(),
            local_name: String::new(),
            node_value: getter(),
            child_node_count: 0,
            children: Vec::new(),
            attributes: Vec::new(),
        },
        strata_dom::NodeBlueprint::Fragment(children_bps) => {
            let mut children = Vec::with_capacity(children_bps.len());
            for child in children_bps {
                children.push(build_cdp_node_from_blueprint_recursive(
                    child,
                    cdp_id,
                    next_cdp_id,
                ));
            }
            CdpDomNode {
                node_id: cdp_id,
                backend_node_id: cdp_id,
                parent_id: Some(parent_cdp_id),
                node_type: 11,
                node_name: "#document-fragment".to_string(),
                local_name: String::new(),
                node_value: String::new(),
                child_node_count: children.len() as u32,
                children,
                attributes: Vec::new(),
            }
        }
        strata_dom::NodeBlueprint::Empty => CdpDomNode {
            node_id: cdp_id,
            backend_node_id: cdp_id,
            parent_id: Some(parent_cdp_id),
            node_type: 1,
            node_name: "DIV".to_string(),
            local_name: "div".to_string(),
            node_value: String::new(),
            child_node_count: 0,
            children: Vec::new(),
            attributes: vec!["style".to_string(), "display: none".to_string()],
        },
    }
}

/// Serializes a `ComputedStyle` into standard CSS name/value pairs.
pub fn format_computed_style(style: &strata_style::ComputedStyle) -> Vec<(String, String)> {
    let mut props = Vec::with_capacity(32);
    props.push((
        "display".to_string(),
        format!("{:?}", style.display).to_lowercase(),
    ));
    props.push((
        "position".to_string(),
        format!("{:?}", style.position).to_lowercase(),
    ));
    props.push((
        "box-sizing".to_string(),
        format!("{:?}", style.box_sizing).to_lowercase(),
    ));

    // Dimensions
    props.push(("width".to_string(), format_dimension(style.width)));
    props.push(("height".to_string(), format_dimension(style.height)));
    props.push(("min-width".to_string(), format_dimension(style.min_width)));
    props.push(("max-width".to_string(), format_dimension(style.max_width)));
    props.push(("min-height".to_string(), format_dimension(style.min_height)));
    props.push(("max-height".to_string(), format_dimension(style.max_height)));

    // Margin
    props.push((
        "margin-top".to_string(),
        format!("{:.1}px", style.margin.top),
    ));
    props.push((
        "margin-right".to_string(),
        format!("{:.1}px", style.margin.right),
    ));
    props.push((
        "margin-bottom".to_string(),
        format!("{:.1}px", style.margin.bottom),
    ));
    props.push((
        "margin-left".to_string(),
        format!("{:.1}px", style.margin.left),
    ));

    // Padding
    props.push((
        "padding-top".to_string(),
        format!("{:.1}px", style.padding.top),
    ));
    props.push((
        "padding-right".to_string(),
        format!("{:.1}px", style.padding.right),
    ));
    props.push((
        "padding-bottom".to_string(),
        format!("{:.1}px", style.padding.bottom),
    ));
    props.push((
        "padding-left".to_string(),
        format!("{:.1}px", style.padding.left),
    ));

    // Insets
    props.push(("top".to_string(), format_dimension(style.insets.top)));
    props.push(("right".to_string(), format_dimension(style.insets.right)));
    props.push(("bottom".to_string(), format_dimension(style.insets.bottom)));
    props.push(("left".to_string(), format_dimension(style.insets.left)));

    // Flexbox
    props.push((
        "flex-direction".to_string(),
        format!("{:?}", style.flex_direction).to_lowercase(),
    ));
    props.push(("flex-grow".to_string(), format!("{:.2}", style.flex_grow)));
    props.push((
        "flex-shrink".to_string(),
        format!("{:.2}", style.flex_shrink),
    ));
    props.push((
        "justify-content".to_string(),
        format!("{:?}", style.justify_content).to_lowercase(),
    ));
    props.push((
        "align-items".to_string(),
        format!("{:?}", style.align_items).to_lowercase(),
    ));
    props.push(("gap".to_string(), format!("{:.1}px", style.gap)));

    // Color & Typography
    props.push(("color".to_string(), format_color(style.color)));
    if let Some(bg) = style.background_color {
        props.push(("background-color".to_string(), format_color(bg)));
    } else {
        props.push(("background-color".to_string(), "transparent".to_string()));
    }
    props.push(("font-size".to_string(), format!("{:.1}px", style.font_size)));
    props.push(("opacity".to_string(), format!("{:.2}", style.opacity)));

    if let Some(z) = style.z_index {
        props.push(("z-index".to_string(), format!("{}", z)));
    }

    props
}

fn format_dimension(dim: strata_style::types::Dimension) -> String {
    match dim {
        strata_style::types::Dimension::Auto => "auto".to_string(),
        strata_style::types::Dimension::Px(px) => format!("{:.1}px", px),
        strata_style::types::Dimension::Percent(pct) => format!("{:.1}%", pct),
        strata_style::types::Dimension::Vw(vw) => format!("{:.1}vw", vw),
        strata_style::types::Dimension::Vh(vh) => format!("{:.1}vh", vh),
        strata_style::types::Dimension::Rem(rem) => format!("{:.1}rem", rem),
        strata_style::types::Dimension::Em(em) => format!("{:.1}em", em),
        _ => "auto".to_string(),
    }
}

fn format_color(color: strata_primitives::color::Rgba) -> String {
    format!(
        "rgba({}, {}, {}, {:.2})",
        color.r,
        color.g,
        color.b,
        color.a as f32 / 255.0
    )
}

