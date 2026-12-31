use super::super::*;

impl AppRuntime {
    /// Maps a DOM `Tag` to its canonical lowercase HTML element name for CSS selector matching.
    pub(crate) fn tag_as_str(tag: &Tag) -> &'static str {
        match tag {
            Tag::Div => "div",
            Tag::Span => "span",
            Tag::Button => "button",
            Tag::Input => "input",
            Tag::Select => "select",
            Tag::Option => "option",
            Tag::Textarea => "textarea",
            Tag::Label => "label",
            Tag::Form => "form",
            Tag::Header => "header",
            Tag::Nav => "nav",
            Tag::Main => "main",
            Tag::Section => "section",
            Tag::Aside => "aside",
            Tag::Footer => "footer",
            Tag::H1 => "h1",
            Tag::H2 => "h2",
            Tag::H3 => "h3",
            Tag::H4 => "h4",
            Tag::H5 => "h5",
            Tag::H6 => "h6",
            Tag::P => "p",
            Tag::Ul => "ul",
            Tag::Ol => "ol",
            Tag::Li => "li",
            Tag::A => "a",
            Tag::Img => "img",
            Tag::Audio => "audio",
            Tag::Video => "video",
            Tag::Svg => "svg",
            Tag::Path => "path",
            Tag::Canvas => "canvas",
            Tag::Table => "table",
            Tag::Thead => "thead",
            Tag::Tbody => "tbody",
            Tag::Tr => "tr",
            Tag::Th => "th",
            Tag::Td => "td",
            Tag::Hr => "hr",
            Tag::Br => "br",
            Tag::Custom(name) => name,
        }
    }

    /// Returns true if `tag` represents a `<style>` element.
    #[inline]
    pub(crate) fn is_style_tag(tag: &Tag) -> bool {
        matches!(tag, Tag::Custom(name) if name.eq_ignore_ascii_case("style"))
    }

    /// Extracts concatenated text content inside a `<style>` element blueprint.
    pub(crate) fn extract_style_element_text(children: &[NodeBlueprint], out: &mut String) {
        for child in children {
            match child {
                NodeBlueprint::Text(t) => out.push_str(t),
                NodeBlueprint::DynamicText(f) => out.push_str(&f()),
                NodeBlueprint::Fragment(inner) => Self::extract_style_element_text(inner, out),
                _ => {}
            }
        }
    }

    /// Parses and caches a CSS stylesheet string so hover/focus restyles avoid re-parsing unchanged `<style>` blocks.
    pub(crate) fn parse_cached_stylesheet(
        css: &str,
    ) -> Option<std::sync::Arc<strata_style::StyleSheet>> {
        thread_local! {
            static STYLE_SHEET_CACHE: std::cell::RefCell<
                std::collections::HashMap<String, std::sync::Arc<strata_style::StyleSheet>>
            > = std::cell::RefCell::new(std::collections::HashMap::new());
        }
        let trimmed = css.trim();
        if trimmed.is_empty() {
            return None;
        }
        STYLE_SHEET_CACHE.with(|cache| {
            if let Some(existing) = cache.borrow().get(trimmed) {
                return Some(existing.clone());
            }
            let parsed = strata_style::StyleSheet::parse(trimmed).ok()?;
            let arc = std::sync::Arc::new(parsed);
            let mut map = cache.borrow_mut();
            if map.len() >= 64 {
                map.clear();
            }
            map.insert(trimmed.to_string(), arc.clone());
            Some(arc)
        })
    }

    /// Collects all `<style>` elements mounted inside `blueprint` in document order.
    pub(crate) fn collect_stylesheets_from_blueprint(
        blueprint: &NodeBlueprint,
    ) -> Vec<std::sync::Arc<strata_style::StyleSheet>> {
        let mut sheets = Vec::new();
        Self::collect_stylesheets_rec(blueprint, &mut sheets, 0);
        sheets
    }

    /// Computes a deterministic 64-bit FNV-1a hash of a `<style>` element's concatenated CSS text
    /// without allocating a temporary `String` unless needed.
    pub(crate) fn hash_style_element_children(children: &[NodeBlueprint]) -> u64 {
        fn feed_bytes(h: &mut u64, bytes: &[u8]) {
            for &b in bytes {
                *h ^= b as u64;
                *h = h.wrapping_mul(0x00000100000001B3);
            }
        }
        fn walk(children: &[NodeBlueprint], h: &mut u64, depth: usize) {
            if depth >= 64 {
                return;
            }
            for child in children {
                match child {
                    NodeBlueprint::Text(s) => feed_bytes(h, s.as_bytes()),
                    NodeBlueprint::DynamicText(f) => feed_bytes(h, f().as_bytes()),
                    NodeBlueprint::Fragment(inner) => walk(inner, h, depth + 1),
                    _ => {}
                }
            }
        }
        let mut h: u64 = 0xcbf29ce484222325;
        walk(children, &mut h, 0);
        h
    }

    /// Collects all `<style>` elements in document order along with their tree paths and CSS text
    /// hashes so subsequent `update_view()` passes can validate stylesheet invariance in O(k)
    /// without walking the entire DOM or deep-comparing parsed `StyleSheet` ASTs.
    pub(crate) fn collect_stylesheets_with_paths(
        blueprint: &NodeBlueprint,
    ) -> (
        Vec<std::sync::Arc<strata_style::StyleSheet>>,
        Vec<(Vec<usize>, u64)>,
    ) {
        fn walk(
            bp: &NodeBlueprint,
            path: &mut Vec<usize>,
            sheets: &mut Vec<std::sync::Arc<strata_style::StyleSheet>>,
            entries: &mut Vec<(Vec<usize>, u64)>,
            depth: usize,
        ) {
            if depth >= 256 {
                return;
            }
            match bp {
                NodeBlueprint::Element { tag, children, .. } => {
                    if AppRuntime::is_style_tag(tag) {
                        let hash = AppRuntime::hash_style_element_children(children);
                        entries.push((path.clone(), hash));
                        let mut css = String::new();
                        AppRuntime::extract_style_element_text(children, &mut css);
                        if let Some(sheet) = AppRuntime::parse_cached_stylesheet(&css) {
                            sheets.push(sheet);
                        }
                    } else {
                        let mut flat_idx = 0usize;
                        let mut flat = Vec::new();
                        for child in children {
                            AppRuntime::flatten_blueprints(child, &mut flat);
                        }
                        for child in flat {
                            path.push(flat_idx);
                            walk(child, path, sheets, entries, depth + 1);
                            path.pop();
                            flat_idx += 1;
                        }
                    }
                }
                NodeBlueprint::Fragment(children) => {
                    let mut flat = Vec::new();
                    for child in children {
                        AppRuntime::flatten_blueprints(child, &mut flat);
                    }
                    for (flat_idx, child) in flat.into_iter().enumerate() {
                        path.push(flat_idx);
                        walk(child, path, sheets, entries, depth + 1);
                        path.pop();
                    }
                }
                _ => {}
            }
        }
        let mut sheets = Vec::new();
        let mut entries = Vec::new();
        let mut path = Vec::new();
        walk(blueprint, &mut path, &mut sheets, &mut entries, 0);
        (sheets, entries)
    }

    /// Verifies in O(k) (where `k` is the number of mounted `<style>` tags) that every cached
    /// `<style>` element still exists at its recorded path with an identical CSS text hash.
    pub(crate) fn cached_stylesheets_match_at_paths(
        blueprint: &NodeBlueprint,
        cached_entries: &[(Vec<usize>, u64)],
    ) -> bool {
        for (path, expected_hash) in cached_entries {
            let Some(bp) = Self::find_blueprint_at_path(blueprint, path) else {
                return false;
            };
            let NodeBlueprint::Element { tag, children, .. } = bp else {
                return false;
            };
            if !Self::is_style_tag(tag) {
                return false;
            }
            if Self::hash_style_element_children(children) != *expected_hash {
                return false;
            }
        }
        true
    }

    /// Returns `true` if `blueprint` is or contains any `<style>` element (checked only on newly
    /// inserted or structurally replaced subtrees during reconciliation).
    pub(crate) fn subtree_contains_style_tag(blueprint: &NodeBlueprint) -> bool {
        let mut stack = vec![blueprint];
        while let Some(bp) = stack.pop() {
            match bp {
                NodeBlueprint::Element { tag, children, .. } => {
                    if Self::is_style_tag(tag) {
                        return true;
                    }
                    for child in children {
                        stack.push(child);
                    }
                }
                NodeBlueprint::Fragment(children) => {
                    for child in children {
                        stack.push(child);
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// Compares two cached stylesheet slices in O(k) via `Arc::ptr_eq` first before falling back
    /// to structural equality only when distinct `Arc` instances are present.
    pub(crate) fn stylesheets_arc_eq(
        a: &[std::sync::Arc<strata_style::StyleSheet>],
        b: &[std::sync::Arc<strata_style::StyleSheet>],
    ) -> bool {
        if a.len() != b.len() {
            return false;
        }
        a.iter()
            .zip(b.iter())
            .all(|(x, y)| std::sync::Arc::ptr_eq(x, y) || x == y)
    }

    fn collect_stylesheets_rec(
        blueprint: &NodeBlueprint,
        out: &mut Vec<std::sync::Arc<strata_style::StyleSheet>>,
        depth: usize,
    ) {
        if depth >= 256 {
            return;
        }
        match blueprint {
            NodeBlueprint::Element { tag, children, .. } => {
                if Self::is_style_tag(tag) {
                    let mut css = String::new();
                    Self::extract_style_element_text(children, &mut css);
                    if let Some(sheet) = Self::parse_cached_stylesheet(&css) {
                        out.push(sheet);
                    }
                } else {
                    for child in children {
                        Self::collect_stylesheets_rec(child, out, depth + 1);
                    }
                }
            }
            NodeBlueprint::Fragment(children) => {
                for child in children {
                    Self::collect_stylesheets_rec(child, out, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// Extracts tokenized class names, `id`, and key-value `Property` attributes from a blueprint element.
    pub(crate) fn extract_element_selector_meta(
        classes: &strata_dom::ClassList,
        attributes: &[strata_dom::Attribute],
    ) -> (Vec<String>, Option<String>, Vec<(String, String)>) {
        let mut class_vec = Vec::new();
        for cls in classes.iter() {
            for tok in strata_style::tailwind::tokenize_classes(cls) {
                if !tok.is_empty() {
                    class_vec.push(tok.to_string());
                }
            }
        }
        let mut id_val = None;
        let mut attr_vec = Vec::new();
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key.eq_ignore_ascii_case("id") && !value.is_empty() {
                    id_val = Some(value.clone());
                }
                attr_vec.push((key.clone(), value.clone()));
            }
        }
        (class_vec, id_val, attr_vec)
    }

    /// Resolves `:root`, `html`, and `body` rules from mounted `<style>` sheets so root custom properties
    /// (`--*`) and document typography/color defaults cascade to the entire RSX tree.
    pub(crate) fn resolve_document_root_inherited_style(
        blueprint: &NodeBlueprint,
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        ctx: &InteractionContext,
    ) -> ComputedStyle {
        let mut doc_style = ComputedStyle::default();
        let (root_classes, root_id, root_attrs) = match blueprint {
            NodeBlueprint::Element {
                classes,
                attributes,
                ..
            } => Self::extract_element_selector_meta(classes, attributes),
            _ => (Vec::new(), None, Vec::new()),
        };
        let pseudo_state = strata_style::selector::PseudoState {
            is_dark: ctx.is_dark_mode,
            ..Default::default()
        };

        for synthetic_tag in [":root", "html", "body"] {
            let elem_ref = strata_style::selector::ElementRef::new(
                synthetic_tag,
                &root_classes,
                root_id.as_deref(),
                &root_attrs,
            );
            let mut matched = Vec::new();
            let mut order = 0usize;
            for sheet in stylesheets {
                for rule in &sheet.rules {
                    let layer = rule.layer_order.unwrap_or(u32::MAX);
                    for sel in &rule.selectors {
                        order += 1;
                        if sel.matches_hierarchy_full(
                            &elem_ref,
                            &[],
                            &[],
                            Some(true),
                            Some(true),
                            &pseudo_state,
                        ) {
                            matched.push((layer, sel.specificity, order, &rule.declarations));
                        }
                    }
                }
            }
            matched.sort_by_key(|&(layer, spec, ord, _)| (layer, spec, ord));
            for &(_, _, _, decls) in &matched {
                for decl in decls {
                    if decl.property.starts_with("--") && !decl.important {
                        strata_style::CascadeSolver::apply_declaration(&mut doc_style, decl);
                    }
                }
            }
            for &(_, _, _, decls) in &matched {
                for decl in decls {
                    if !decl.property.starts_with("--") && !decl.important {
                        strata_style::CascadeSolver::apply_declaration(&mut doc_style, decl);
                    }
                }
            }
            for &(_, _, _, decls) in &matched {
                for decl in decls {
                    if decl.important {
                        strata_style::CascadeSolver::apply_declaration(&mut doc_style, decl);
                    }
                }
            }
        }

        ComputedStyle::inherit_from(&doc_style)
    }
}
