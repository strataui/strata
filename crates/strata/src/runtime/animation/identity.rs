use super::super::*;

fn fnv1a_mix(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3u64);
    }
    hash
}

fn blueprint_explicit_identity_attrs(bp: Option<&NodeBlueprint>) -> Vec<(&str, &str)> {
    let Some(NodeBlueprint::Element { attributes, .. }) = bp else {
        return Vec::new();
    };
    attributes
        .iter()
        .filter_map(|attr| match attr {
            strata_dom::Attribute::Property { key, value }
                if (key == "id" || key == "key" || key == "data-key") && !value.is_empty() =>
            {
                Some((key.as_str(), value.as_str()))
            }
            _ => None,
        })
        .collect()
}

pub(super) fn blueprint_has_explicit_identity(bp: Option<&NodeBlueprint>) -> bool {
    !blueprint_explicit_identity_attrs(bp).is_empty()
}

pub(crate) fn blueprint_node_identity_hash(
    parent_hash: u64,
    child_index: usize,
    bp: Option<&NodeBlueprint>,
) -> u64 {
    if let Some(NodeBlueprint::Element {
        tag, attributes, ..
    }) = bp
    {
        let explicit_keys = blueprint_explicit_identity_attrs(bp);
        if !explicit_keys.is_empty() {
            let has_global_id = explicit_keys.iter().any(|(k, _)| *k == "id");
            let is_canvas3d = attributes.iter().any(|a| {
                matches!(
                    a,
                    strata_dom::Attribute::Property { key, value }
                        if key == "data-strata-canvas3d" && value == "true"
                )
            });
            // Elements with a document-unique `id` (or `Canvas3D` elements with an explicit
            // `key`/`id`) derive identity independently of `parent_hash` so conditionally wrapping
            // or unwrapping ancestor split containers preserves transition and ResizeObserver state.
            // List-scoped `key`/`data-key` attributes on other elements stay scoped to `parent_hash`
            // so independent lists reusing keys such as `"0"` or `"1"` never collide.
            let seed = if has_global_id || is_canvas3d {
                0xcbf29ce484222325u64
            } else {
                parent_hash
            };
            let mut hash = fnv1a_mix(seed, &[0x11]);
            let mut tag_hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(tag, &mut tag_hasher);
            hash = fnv1a_mix(hash, &std::hash::Hasher::finish(&tag_hasher).to_le_bytes());
            for (key, value) in explicit_keys {
                hash = fnv1a_mix(hash, key.as_bytes());
                hash = fnv1a_mix(hash, &[0xff]);
                hash = fnv1a_mix(hash, value.as_bytes());
                hash = fnv1a_mix(hash, &[0xfe]);
            }
            return hash;
        }
    }

    let mut hash = fnv1a_mix(parent_hash, &[0x10]);
    hash = fnv1a_mix(hash, &child_index.to_le_bytes());
    match bp {
        Some(NodeBlueprint::Element { tag, .. }) => {
            hash = fnv1a_mix(hash, &[1]);
            let mut tag_hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(tag, &mut tag_hasher);
            hash = fnv1a_mix(hash, &std::hash::Hasher::finish(&tag_hasher).to_le_bytes());
        }
        Some(NodeBlueprint::Text(_)) => {
            hash = fnv1a_mix(hash, &[2]);
        }
        Some(NodeBlueprint::DynamicText(_)) => {
            hash = fnv1a_mix(hash, &[3]);
        }
        Some(NodeBlueprint::Fragment(_)) => {
            hash = fnv1a_mix(hash, &[4]);
        }
        Some(NodeBlueprint::Empty) => {
            hash = fnv1a_mix(hash, &[5]);
        }
        None => {
            hash = fnv1a_mix(hash, &[0]);
        }
    }
    hash
}

pub(super) fn flattened_blueprint_children(bp: Option<&NodeBlueprint>) -> Vec<&NodeBlueprint> {
    let mut flat = Vec::new();
    match bp {
        Some(NodeBlueprint::Element { children, .. }) | Some(NodeBlueprint::Fragment(children)) => {
            for c in children {
                AppRuntime::flatten_blueprints(c, &mut flat);
            }
        }
        _ => {}
    }
    flat
}

impl AppRuntime {
    /// Records current solved `border_box` dimensions for every tracked animation node ID
    /// before a DOM update/rebuild overwrites styles or geometries.
    pub(crate) fn capture_previous_node_sizes(&mut self) {
        if self.path_node_ids.is_empty() {
            return;
        }
        self.previous_node_sizes.clear();
        let mut path = Vec::new();
        Self::capture_node_sizes_rec(
            &self.layout_root,
            &mut path,
            &self.path_node_ids,
            &mut self.previous_node_sizes,
        );
    }

    fn capture_node_sizes_rec(
        node: &LayoutNode,
        path: &mut Vec<usize>,
        path_node_ids: &std::collections::HashMap<Vec<usize>, u64>,
        out: &mut std::collections::HashMap<u64, (f32, f32)>,
    ) {
        if !node.style.transitions.is_empty() {
            if let Some(&id) = path_node_ids.get(path) {
                out.insert(
                    id,
                    (
                        node.geometry.border_box.width,
                        node.geometry.border_box.height,
                    ),
                );
            }
        }
        for (idx, child) in node.children.iter().enumerate() {
            path.push(idx);
            Self::capture_node_sizes_rec(child, path, path_node_ids, out);
            path.pop();
        }
    }

    pub(super) fn has_transition_to_auto_dim(
        node: &LayoutNode,
        blueprint: Option<&NodeBlueprint>,
        parent_hash: u64,
        child_index: usize,
        previous_styles: &std::collections::HashMap<u64, ComputedStyle>,
    ) -> bool {
        let node_id = blueprint_node_identity_hash(parent_hash, child_index, blueprint);
        if !node.style.transitions.is_empty() {
            if let Some(old) = previous_styles.get(&node_id) {
                let is_auto = |d| matches!(d, strata_style::types::Dimension::Auto);
                let width_changed_to_auto =
                    old.width != node.style.width && is_auto(node.style.width);
                let height_changed_to_auto =
                    old.height != node.style.height && is_auto(node.style.height);
                if width_changed_to_auto || height_changed_to_auto {
                    return true;
                }
            }
        }
        let flat_children = flattened_blueprint_children(blueprint);
        for (idx, child) in node.children.iter().enumerate() {
            if Self::has_transition_to_auto_dim(
                child,
                flat_children.get(idx).copied(),
                node_id,
                idx,
                previous_styles,
            ) {
                return true;
            }
        }
        false
    }

    pub(super) fn collect_measured_auto_sizes(
        node: &LayoutNode,
        blueprint: Option<&NodeBlueprint>,
        parent_hash: u64,
        child_index: usize,
        out: &mut std::collections::HashMap<u64, (f32, f32)>,
    ) {
        let node_id = blueprint_node_identity_hash(parent_hash, child_index, blueprint);
        if !node.style.transitions.is_empty() {
            out.insert(
                node_id,
                (
                    node.geometry.border_box.width,
                    node.geometry.border_box.height,
                ),
            );
        }
        let flat_children = flattened_blueprint_children(blueprint);
        for (idx, child) in node.children.iter().enumerate() {
            Self::collect_measured_auto_sizes(
                child,
                flat_children.get(idx).copied(),
                node_id,
                idx,
                out,
            );
        }
    }

    pub(super) fn collect_explicit_id_paths_rec(
        node: &LayoutNode,
        bp: Option<&NodeBlueprint>,
        parent_hash: u64,
        child_index: usize,
        path: &mut Vec<usize>,
        out: &mut std::collections::HashMap<Vec<usize>, u64>,
    ) {
        let node_id = blueprint_node_identity_hash(parent_hash, child_index, bp);
        if blueprint_has_explicit_identity(bp) {
            out.insert(path.clone(), node_id);
        }
        let flat_children = flattened_blueprint_children(bp);
        for (idx, child) in node.children.iter().enumerate() {
            path.push(idx);
            Self::collect_explicit_id_paths_rec(
                child,
                flat_children.get(idx).copied(),
                node_id,
                idx,
                path,
                out,
            );
            path.pop();
        }
    }

    pub(super) fn tree_has_any_animation_or_transition(node: &LayoutNode) -> bool {
        if !node.style.transitions.is_empty()
            || !node.style.animations.is_empty()
            || node.style.starting_style.is_some()
        {
            return true;
        }
        node.children
            .iter()
            .any(Self::tree_has_any_animation_or_transition)
    }
}
