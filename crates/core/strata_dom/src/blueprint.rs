use std::rc::Rc;

use crate::classes::ClassList;
use crate::conversions::{EventHandlerMarker, ValueHandlerMarker};
use crate::events::{Event, EventType};
use crate::ir::{IrNodeFlags, IrTag, NodeId, UiIrGraph};
use strata_primitives::EntityId;

/// Represents an opaque handle to a rendered UI subtree.
#[derive(Debug, Clone)]
pub struct View {
    pub root: NodeBlueprint,
}

impl View {
    pub fn new(root: NodeBlueprint) -> Self {
        Self { root }
    }

    /// Recursively flattens nested Fragment nodes within Element children.
    pub fn flatten_fragments(self) -> Self {
        Self {
            root: self.root.flatten_fragments(),
        }
    }
}

impl Default for View {
    #[inline]
    fn default() -> Self {
        Self::new(NodeBlueprint::Empty)
    }
}

/// DOM element attribute or event listener.
#[derive(Clone)]
pub enum Attribute {
    Property {
        key: String,
        value: String,
    },
    EventListener {
        event: EventType,
        handler: Rc<dyn Fn(Event)>,
    },
    DirectStyle(Rc<dyn std::any::Any>),
    /// Thread-safe type-erased 3D scene handle (e.g. `Arc<strata_render::Scene3D>`) attached to a viewport element.
    ScenePayload(std::sync::Arc<dyn std::any::Any + Send + Sync>),
    Entity(EntityId),
}

impl Attribute {
    pub fn property(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self::Property {
            key: key.into(),
            value: value.into(),
        }
    }

    pub fn direct_style<T: 'static>(style: T) -> Self {
        Self::DirectStyle(Rc::new(style))
    }

    pub fn scene_payload<T: Send + Sync + 'static>(payload: T) -> Self {
        Self::ScenePayload(std::sync::Arc::new(payload))
    }

    pub fn scene_payload_arc(payload: std::sync::Arc<dyn std::any::Any + Send + Sync>) -> Self {
        Self::ScenePayload(payload)
    }

    pub fn entity(id: EntityId) -> Self {
        Self::Entity(id)
    }

    pub fn event_listener<Args, F: EventHandlerMarker<Args> + 'static>(
        event: EventType,
        handler: F,
    ) -> Self {
        Self::EventListener {
            event,
            handler: Rc::new(move |e| handler.call_handler(e)),
        }
    }

    pub fn value_listener<Args, F: ValueHandlerMarker<Args> + 'static>(
        event: EventType,
        handler: F,
    ) -> Self {
        Self::EventListener {
            event,
            handler: Rc::new(move |e| handler.call_handler(e.value.clone())),
        }
    }
}

impl std::fmt::Debug for Attribute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Property { key, value } => f
                .debug_struct("Property")
                .field("key", key)
                .field("value", value)
                .finish(),
            Self::EventListener { event, .. } => f
                .debug_struct("EventListener")
                .field("event", event)
                .field("handler", &"<callback>")
                .finish(),
            Self::DirectStyle(_) => f
                .debug_tuple("DirectStyle")
                .field(&"<typed_style>")
                .finish(),
            Self::ScenePayload(_) => f.debug_tuple("ScenePayload").field(&"<scene_3d>").finish(),
            Self::Entity(id) => f.debug_tuple("Entity").field(id).finish(),
        }
    }
}

/// Core reactive blueprint tree representation.
#[derive(Clone)]
pub enum NodeBlueprint {
    Element {
        tag: Tag,
        classes: ClassList,
        attributes: Vec<Attribute>,
        children: Vec<NodeBlueprint>,
    },
    Text(String),
    DynamicText(Rc<dyn Fn() -> String>),
    Fragment(Vec<NodeBlueprint>),
    Empty,
}

impl std::fmt::Debug for NodeBlueprint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Element {
                tag,
                classes,
                attributes,
                children,
            } => f
                .debug_struct("Element")
                .field("tag", tag)
                .field("classes", classes)
                .field("attributes", attributes)
                .field("children", children)
                .finish(),
            Self::Text(t) => f.debug_tuple("Text").field(t).finish(),
            Self::DynamicText(_) => f.debug_tuple("DynamicText").field(&"<dynamic>").finish(),
            Self::Fragment(c) => f.debug_tuple("Fragment").field(c).finish(),
            Self::Empty => write!(f, "Empty"),
        }
    }
}

impl Default for NodeBlueprint {
    #[inline]
    fn default() -> Self {
        Self::Empty
    }
}

impl NodeBlueprint {
    pub fn element(
        tag: Tag,
        classes: impl Into<ClassList>,
        attributes: Vec<Attribute>,
        children: Vec<NodeBlueprint>,
    ) -> Self {
        Self::Element {
            tag,
            classes: classes.into(),
            attributes,
            children,
        }
    }

    pub fn element_simple(
        tag: Tag,
        classes: impl Into<ClassList>,
        children: Vec<NodeBlueprint>,
    ) -> Self {
        Self::Element {
            tag,
            classes: classes.into(),
            attributes: Vec::new(),
            children,
        }
    }

    pub fn text(content: impl Into<String>) -> Self {
        Self::Text(content.into())
    }

    pub fn dynamic_text(f: impl Fn() -> String + 'static) -> Self {
        Self::DynamicText(Rc::new(f))
    }

    pub fn fragment(children: Vec<NodeBlueprint>) -> Self {
        Self::Fragment(children)
    }

    pub fn empty() -> Self {
        Self::Empty
    }

    /// Returns the EntityId assigned to this blueprint element if present.
    pub fn entity_id(&self) -> Option<EntityId> {
        match self {
            Self::Element { attributes, .. } => {
                for attr in attributes {
                    if let Attribute::Entity(id) = attr {
                        if id.is_valid() {
                            return Some(*id);
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// Assigns or overrides the EntityId for an Element node blueprint.
    pub fn with_entity_id(mut self, entity_id: EntityId) -> Self {
        self.set_entity_id(entity_id);
        self
    }

    /// Mutably assigns or overrides the EntityId for an Element node blueprint.
    pub fn set_entity_id(&mut self, entity_id: EntityId) {
        if let Self::Element { attributes, .. } = self {
            if let Some(pos) = attributes
                .iter()
                .position(|a| matches!(a, Attribute::Entity(_)))
            {
                attributes[pos] = Attribute::Entity(entity_id);
            } else {
                attributes.push(Attribute::Entity(entity_id));
            }
        }
    }

    /// Iteratively ensures all Element nodes in this blueprint tree have a valid EntityId
    /// without consuming call-stack frames on deeply nested trees.
    pub fn ensure_entity_ids(&mut self) {
        let mut stack: Vec<&mut NodeBlueprint> = vec![self];
        while let Some(node) = stack.pop() {
            match node {
                Self::Element {
                    attributes,
                    children,
                    ..
                } => {
                    let has_id = attributes
                        .iter()
                        .any(|a| matches!(a, Attribute::Entity(id) if id.is_valid()));
                    if !has_id {
                        attributes.push(Attribute::Entity(EntityId::next()));
                    }
                    for child in children.iter_mut().rev() {
                        stack.push(child);
                    }
                }
                Self::Fragment(children) => {
                    for child in children.iter_mut().rev() {
                        stack.push(child);
                    }
                }
                _ => {}
            }
        }
    }

    /// Iteratively locates an element blueprint node by its EntityId (O(1) call stack).
    pub fn find_by_entity_id(&self, target_id: EntityId) -> Option<&NodeBlueprint> {
        if !target_id.is_valid() {
            return None;
        }
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            if node.entity_id() == Some(target_id) {
                return Some(node);
            }
            match node {
                Self::Element { children, .. } | Self::Fragment(children) => {
                    for child in children.iter().rev() {
                        stack.push(child);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Iteratively locates a mutable element blueprint node by its EntityId (O(1) call stack).
    pub fn find_by_entity_id_mut(&mut self, target_id: EntityId) -> Option<&mut NodeBlueprint> {
        if !target_id.is_valid() {
            return None;
        }
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            if node.entity_id() == Some(target_id) {
                return Some(node);
            }
            match node {
                Self::Element { children, .. } | Self::Fragment(children) => {
                    for child in children.iter_mut().rev() {
                        stack.push(child);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Returns the DOM node UID from a `data-strata-node-uid` attribute if present.
    pub fn dom_uid(&self) -> Option<u64> {
        match self {
            Self::Element { attributes, .. } => {
                for attr in attributes {
                    if let Attribute::Property { key, value } = attr {
                        if key == "data-strata-node-uid" {
                            if let Ok(uid) = value.parse::<u64>() {
                                return Some(uid);
                            }
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// Iteratively locates an element blueprint node by its DOM node UID (O(1) call stack).
    pub fn find_by_dom_uid(&self, target_uid: u64) -> Option<&NodeBlueprint> {
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            if node.dom_uid() == Some(target_uid) {
                return Some(node);
            }
            match node {
                Self::Element { children, .. } | Self::Fragment(children) => {
                    for child in children.iter().rev() {
                        stack.push(child);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Iteratively locates a mutable element blueprint node by its DOM node UID (O(1) call stack).
    pub fn find_by_dom_uid_mut(&mut self, target_uid: u64) -> Option<&mut NodeBlueprint> {
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            if node.dom_uid() == Some(target_uid) {
                return Some(node);
            }
            match node {
                Self::Element { children, .. } | Self::Fragment(children) => {
                    for child in children.iter_mut().rev() {
                        stack.push(child);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Iteratively calculates the index path to the element blueprint node with matching DOM node UID (O(1) call stack).
    pub fn find_path_by_dom_uid(&self, target_uid: u64) -> Option<Vec<usize>> {
        if self.dom_uid() == Some(target_uid) {
            return Some(Vec::new());
        }
        let mut path = Vec::new();
        let mut stack: Vec<(&[NodeBlueprint], usize)> = Vec::new();
        match self {
            Self::Element { children, .. } | Self::Fragment(children) if !children.is_empty() => {
                stack.push((children.as_slice(), 0));
            }
            _ => return None,
        }
        while let Some((slice, idx)) = stack.last_mut() {
            if *idx >= slice.len() {
                stack.pop();
                path.pop();
                continue;
            }
            let current_idx = *idx;
            let child = &slice[current_idx];
            *idx += 1;
            path.push(current_idx);
            if child.dom_uid() == Some(target_uid) {
                return Some(path);
            }
            match child {
                Self::Element { children, .. } | Self::Fragment(children)
                    if !children.is_empty() =>
                {
                    stack.push((children.as_slice(), 0));
                }
                _ => {
                    path.pop();
                }
            }
        }
        None
    }

    /// Iteratively calculates the index path to the element blueprint node with matching EntityId (O(1) call stack).
    pub fn find_path_by_entity_id(&self, target_id: EntityId) -> Option<Vec<usize>> {
        if !target_id.is_valid() {
            return None;
        }
        if self.entity_id() == Some(target_id) {
            return Some(Vec::new());
        }
        let mut path = Vec::new();
        let mut stack: Vec<(&[NodeBlueprint], usize)> = Vec::new();
        match self {
            Self::Element { children, .. } | Self::Fragment(children) if !children.is_empty() => {
                stack.push((children.as_slice(), 0));
            }
            _ => return None,
        }
        while let Some((slice, idx)) = stack.last_mut() {
            if *idx >= slice.len() {
                stack.pop();
                path.pop();
                continue;
            }
            let current_idx = *idx;
            let child = &slice[current_idx];
            *idx += 1;
            path.push(current_idx);
            if child.entity_id() == Some(target_id) {
                return Some(path);
            }
            match child {
                Self::Element { children, .. } | Self::Fragment(children)
                    if !children.is_empty() =>
                {
                    stack.push((children.as_slice(), 0));
                }
                _ => {
                    path.pop();
                }
            }
        }
        None
    }

    /// Iteratively flattens nested Fragment nodes within Element children,
    /// splicing fragment children directly into their parent elements without deep recursion.
    pub fn flatten_fragments(mut self) -> Self {
        let mut stack: Vec<&mut NodeBlueprint> = vec![&mut self];
        while let Some(node) = stack.pop() {
            let children_opt = match node {
                Self::Element { children, .. } | Self::Fragment(children) => Some(children),
                _ => None,
            };
            if let Some(children) = children_opt {
                let needs_flatten = children
                    .iter()
                    .any(|c| matches!(c, Self::Fragment(_) | Self::Empty));
                if needs_flatten {
                    let old = std::mem::take(children);
                    let mut flat = Vec::with_capacity(old.len());
                    let mut splice_stack: Vec<NodeBlueprint> = old.into_iter().rev().collect();
                    while let Some(mut item) = splice_stack.pop() {
                        match &mut item {
                            Self::Fragment(sub) => {
                                for s in std::mem::take(sub).into_iter().rev() {
                                    splice_stack.push(s);
                                }
                            }
                            Self::Empty => {}
                            _ => flat.push(item),
                        }
                    }
                    *children = flat;
                }
                for child in children.iter_mut().rev() {
                    stack.push(child);
                }
            }
        }
        self
    }

    fn append_ir_children(
        graph: &mut UiIrGraph,
        parent_id: NodeId,
        children: &[NodeBlueprint],
        depth: usize,
    ) {
        if depth >= 256 {
            return;
        }
        for child in children {
            match child {
                NodeBlueprint::Fragment(subchildren) => {
                    Self::append_ir_children(graph, parent_id, subchildren, depth + 1);
                }
                NodeBlueprint::Empty => {}
                _ => {
                    let child_id = child.compile_to_ir_depth(graph, depth + 1);
                    if !child_id.is_null() {
                        graph.append_child(parent_id, child_id);
                    }
                }
            }
        }
    }

    /// Compiles this reactive blueprint tree into a contiguous 64-byte aligned `UiIrGraph`.
    pub fn compile_to_ir(&self, graph: &mut UiIrGraph) -> NodeId {
        self.compile_to_ir_depth(graph, 0)
    }

    fn compile_to_ir_depth(&self, graph: &mut UiIrGraph, depth: usize) -> NodeId {
        if depth >= 256 {
            return NodeId::NULL;
        }
        match self {
            Self::Element {
                tag,
                classes,
                attributes,
                children,
            } => {
                let mut ir_tag = tag.to_ir_tag();
                if classes
                    .iter()
                    .any(|c| c == "grid" || c.starts_with("grid-"))
                {
                    ir_tag = IrTag::GridContainer;
                } else if classes
                    .iter()
                    .any(|c| c == "flex" || c.starts_with("flex-"))
                {
                    ir_tag = IrTag::FlexContainer;
                } else if classes.iter().any(|c| {
                    c == "overflow-auto"
                        || c == "overflow-scroll"
                        || c == "overflow-y-auto"
                        || c == "overflow-y-scroll"
                }) {
                    ir_tag = IrTag::ScrollView;
                }

                let mut flags = IrNodeFlags::IS_VISIBLE;
                for attr in attributes {
                    if matches!(attr, Attribute::EventListener { .. }) {
                        flags |= IrNodeFlags::HAS_EVENT_LISTENERS;
                    }
                }
                if classes.iter().any(|c| {
                    c == "contain-strict" || c == "contain-paint" || c == "overflow-hidden"
                }) {
                    flags |= IrNodeFlags::IS_CONTAINMENT_BOUNDARY;
                }

                let node_id = graph.alloc_node(ir_tag);
                let memo_hash = Self::compute_hash(ir_tag as u8, classes);
                if let Some(node) = graph.get_mut(node_id) {
                    node.flags = flags;
                    node.memo_hash = memo_hash;
                }

                Self::append_ir_children(graph, node_id, children, depth);
                node_id
            }
            Self::Text(text) => {
                let node_id = graph.alloc_node(IrTag::Text);
                let mut h = 0xcbf29ce484222325u64;
                for &b in text.as_bytes() {
                    h ^= b as u64;
                    h = h.wrapping_mul(0x100000001b3u64);
                }
                if let Some(node) = graph.get_mut(node_id) {
                    node.flags = IrNodeFlags::IS_VISIBLE | IrNodeFlags::IS_TEXT_LEAF;
                    node.memo_hash = h;
                }
                node_id
            }
            Self::DynamicText(_) => {
                let node_id = graph.alloc_node(IrTag::Text);
                if let Some(node) = graph.get_mut(node_id) {
                    node.flags = IrNodeFlags::IS_VISIBLE | IrNodeFlags::IS_TEXT_LEAF;
                }
                node_id
            }
            Self::Fragment(children) => {
                if children.is_empty() {
                    return NodeId::NULL;
                }
                let node_id = graph.alloc_node(IrTag::ComponentRoot);
                if let Some(node) = graph.get_mut(node_id) {
                    node.flags = IrNodeFlags::IS_VISIBLE;
                }
                for child in children {
                    let child_id = child.compile_to_ir_depth(graph, depth + 1);
                    if !child_id.is_null() {
                        graph.append_child(node_id, child_id);
                    }
                }
                node_id
            }
            Self::Empty => NodeId::NULL,
        }
    }

    fn compute_hash(tag_u8: u8, classes: &ClassList) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        h ^= tag_u8 as u64;
        h = h.wrapping_mul(0x100000001b3u64);
        for c in classes.iter() {
            for &b in c.as_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3u64);
            }
        }
        h
    }
}

/// Supported HTML tag variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tag {
    Div,
    Span,
    Button,
    Input,
    Select,
    Option,
    Textarea,
    Label,
    Form,
    Header,
    Nav,
    Main,
    Section,
    Aside,
    Footer,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    P,
    Ul,
    Ol,
    Li,
    A,
    Img,
    Audio,
    Video,
    Svg,
    Path,
    Canvas,
    Table,
    Thead,
    Tbody,
    Tr,
    Th,
    Td,
    Hr,
    Br,
    Custom(&'static str),
}

impl Tag {
    /// Maps this DOM tag to its corresponding 1-byte IR tag variant.
    pub fn to_ir_tag(self) -> IrTag {
        match self {
            Tag::Div
            | Tag::Main
            | Tag::Section
            | Tag::Header
            | Tag::Footer
            | Tag::Nav
            | Tag::Aside
            | Tag::Form
            | Tag::Table
            | Tag::Thead
            | Tag::Tbody
            | Tag::Tr
            | Tag::Th
            | Tag::Td
            | Tag::Ul
            | Tag::Ol
            | Tag::Li
            | Tag::Hr
            | Tag::Audio => IrTag::Div,
            Tag::Span
            | Tag::Label
            | Tag::P
            | Tag::H1
            | Tag::H2
            | Tag::H3
            | Tag::H4
            | Tag::H5
            | Tag::H6
            | Tag::A
            | Tag::Br => IrTag::Span,
            Tag::Button => IrTag::Button,
            Tag::Input | Tag::Textarea | Tag::Select | Tag::Option => IrTag::Input,
            Tag::Img | Tag::Video => IrTag::Image,
            Tag::Svg | Tag::Path => IrTag::Svg,
            Tag::Canvas => IrTag::Canvas3D,
            Tag::Custom(_) => IrTag::Div,
        }
    }
}

impl Drop for NodeBlueprint {
    fn drop(&mut self) {
        let initial = match self {
            Self::Element { children, .. } | Self::Fragment(children) if !children.is_empty() => {
                std::mem::take(children)
            }
            _ => return,
        };
        drop_blueprint_children_iterative(initial);
    }
}

#[inline(never)]
fn drop_blueprint_children_iterative(mut stack: Vec<NodeBlueprint>) {
    while let Some(mut node) = stack.pop() {
        match &mut node {
            NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children)
                if !children.is_empty() =>
            {
                stack.append(children);
            }
            _ => {}
        }
        // `node` now has empty `children`, so its `Drop` exits immediately on the fast path.
    }
}
