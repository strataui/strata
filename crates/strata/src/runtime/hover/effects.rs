//! Hover and active selector matching, utility class checks, and interaction flag queries.

use super::super::*;

impl AppRuntime {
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
}
