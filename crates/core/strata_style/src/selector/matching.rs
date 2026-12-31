//! CSS selector matching and pseudo-class evaluation.

use super::parse::split_selector_list;
use super::{Combinator, CompoundSelector, ElementRef, PseudoState, Selector, SelectorPart};

/// Evaluates whether a 1-based index matches an `An+B` CSS formula per W3C Selectors Level 4.
pub fn matches_an_plus_b(formula: &str, index: usize) -> bool {
    let trimmed = formula.trim().to_ascii_lowercase();
    if trimmed == "odd" {
        return index % 2 == 1;
    }
    if trimmed == "even" {
        return index.is_multiple_of(2);
    }
    if let Ok(exact) = trimmed.parse::<usize>() {
        return index == exact;
    }
    let n_idx = match trimmed.find('n') {
        Some(i) => i,
        None => return false,
    };
    let a_str = trimmed[..n_idx].trim();
    let a: i64 = match a_str {
        "" | "+" => 1,
        "-" => -1,
        s => match s.parse::<i64>() {
            Ok(v) => v,
            Err(_) => return false,
        },
    };
    let b: i64 = if n_idx + 1 < trimmed.len() {
        let b_str = trimmed[n_idx + 1..].replace(' ', "");
        b_str.parse::<i64>().unwrap_or(0)
    } else {
        0
    };

    let idx = index as i64;
    if a == 0 {
        idx == b
    } else {
        let diff = idx - b;
        if a > 0 {
            diff >= 0 && diff % a == 0
        } else {
            diff <= 0 && diff % a == 0
        }
    }
}

impl CompoundSelector {
    /// Evaluates whether this compound selector matches an element's attributes and pseudo-state.
    pub fn matches<C: AsRef<str>>(
        &self,
        tag: &str,
        classes: &[C],
        id: Option<&str>,
        attributes: &[(String, String)],
        state: &PseudoState,
    ) -> bool {
        self.matches_with_context(tag, classes, id, attributes, state, &[], None, None, &[])
    }

    /// Evaluates whether this compound selector matches an element considering sibling, positional, and children context.
    #[allow(clippy::too_many_arguments)]
    pub fn matches_with_context<C: AsRef<str>>(
        &self,
        tag: &str,
        classes: &[C],
        id: Option<&str>,
        attributes: &[(String, String)],
        state: &PseudoState,
        preceding_siblings: &[ElementRef],
        is_last_child: Option<bool>,
        is_last_of_type: Option<bool>,
        children: &[ElementRef],
    ) -> bool {
        for part in &self.parts {
            match part {
                SelectorPart::Universal => {}
                SelectorPart::Tag(expected_tag) => {
                    if !expected_tag.eq_ignore_ascii_case(tag) {
                        return false;
                    }
                }
                SelectorPart::Id(expected_id) => match id {
                    Some(actual_id) if actual_id == expected_id => {}
                    _ => return false,
                },
                SelectorPart::Class(expected_class) => {
                    if !classes
                        .iter()
                        .any(|c| c.as_ref() == expected_class.as_str())
                    {
                        return false;
                    }
                }
                SelectorPart::Attribute(attr_sel) => {
                    if !attr_sel.matches(attributes) {
                        return false;
                    }
                }
                SelectorPart::PseudoClass(pseudo) => {
                    if !matches_pseudo_class(
                        pseudo,
                        tag,
                        classes,
                        id,
                        attributes,
                        state,
                        preceding_siblings,
                        is_last_child,
                        is_last_of_type,
                        children,
                    ) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Returns true if this compound selector references `:hover`, `:active`, or `:focus`.
    pub fn has_interactive_pseudo(&self) -> bool {
        self.parts.iter().any(|p| match p {
            SelectorPart::PseudoClass(name) => {
                let n = name.trim().to_ascii_lowercase();
                n == "hover"
                    || n == "active"
                    || n == "focus"
                    || n.contains(":hover")
                    || n.contains(":active")
                    || n.contains(":focus")
            }
            _ => false,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn matches_pseudo_class<C: AsRef<str>>(
    pseudo: &str,
    tag: &str,
    classes: &[C],
    id: Option<&str>,
    attributes: &[(String, String)],
    state: &PseudoState,
    preceding_siblings: &[ElementRef],
    is_last_child: Option<bool>,
    is_last_of_type: Option<bool>,
    children: &[ElementRef],
) -> bool {
    let p = pseudo.trim();
    if p.eq_ignore_ascii_case("hover") {
        state.is_hovered
    } else if p.eq_ignore_ascii_case("focus") {
        state.is_focused
    } else if p.eq_ignore_ascii_case("active") {
        state.is_active
    } else if p.eq_ignore_ascii_case("disabled") {
        state.is_disabled
    } else if p.eq_ignore_ascii_case("dark") {
        state.is_dark
    } else if p.eq_ignore_ascii_case("root") {
        tag.eq_ignore_ascii_case("html") || tag.eq_ignore_ascii_case(":root")
    } else if p.eq_ignore_ascii_case("first-child") {
        let elem_siblings = preceding_siblings
            .iter()
            .filter(|s| !s.tag.starts_with('#'))
            .count();
        elem_siblings == 0
    } else if p.eq_ignore_ascii_case("last-child") {
        is_last_child == Some(true)
    } else if p.eq_ignore_ascii_case("only-child") {
        let elem_siblings = preceding_siblings
            .iter()
            .filter(|s| !s.tag.starts_with('#'))
            .count();
        elem_siblings == 0 && is_last_child == Some(true)
    } else if p.eq_ignore_ascii_case("first-of-type") {
        let type_siblings = preceding_siblings
            .iter()
            .filter(|s| s.tag.eq_ignore_ascii_case(tag))
            .count();
        type_siblings == 0
    } else if p.eq_ignore_ascii_case("last-of-type") {
        is_last_of_type == Some(true)
    } else if p.eq_ignore_ascii_case("only-of-type") {
        let type_siblings = preceding_siblings
            .iter()
            .filter(|s| s.tag.eq_ignore_ascii_case(tag))
            .count();
        type_siblings == 0 && is_last_of_type == Some(true)
    } else if p.starts_with("nth-child(") && p.ends_with(')') {
        let formula = &p[10..p.len() - 1];
        let child_idx = preceding_siblings
            .iter()
            .filter(|s| !s.tag.starts_with('#'))
            .count()
            + 1;
        matches_an_plus_b(formula, child_idx)
    } else if p.starts_with("nth-of-type(") && p.ends_with(')') {
        let formula = &p[12..p.len() - 1];
        let type_idx = preceding_siblings
            .iter()
            .filter(|s| s.tag.eq_ignore_ascii_case(tag))
            .count()
            + 1;
        matches_an_plus_b(formula, type_idx)
    } else if p.starts_with("not(") && p.ends_with(')') {
        let inner = &p[4..p.len() - 1];
        !matches_any_subselector(
            inner,
            tag,
            classes,
            id,
            attributes,
            state,
            preceding_siblings,
            is_last_child,
            is_last_of_type,
            children,
        )
    } else if (p.starts_with("is(") || p.starts_with("where(")) && p.ends_with(')') {
        let start = if p.starts_with("is(") { 3 } else { 6 };
        let inner = &p[start..p.len() - 1];
        matches_any_subselector(
            inner,
            tag,
            classes,
            id,
            attributes,
            state,
            preceding_siblings,
            is_last_child,
            is_last_of_type,
            children,
        )
    } else if p.starts_with("has(") && p.ends_with(')') {
        let inner = &p[4..p.len() - 1];
        matches_has_pseudo(inner, state, children)
    } else if p.eq_ignore_ascii_case("empty") {
        let is_empty = children.is_empty()
            && attributes
                .iter()
                .any(|(k, v)| k == "data-empty" && v == "true");
        is_empty || children.is_empty()
    } else {
        false
    }
}

#[allow(clippy::too_many_arguments)]
fn matches_any_subselector<C: AsRef<str>>(
    inner: &str,
    tag: &str,
    classes: &[C],
    id: Option<&str>,
    attributes: &[(String, String)],
    state: &PseudoState,
    preceding_siblings: &[ElementRef],
    is_last_child: Option<bool>,
    is_last_of_type: Option<bool>,
    children: &[ElementRef],
) -> bool {
    let el_classes: Vec<String> = classes.iter().map(|c| c.as_ref().to_string()).collect();
    let el = ElementRef {
        tag,
        classes: &el_classes,
        id,
        attributes,
        children,
    };
    for sub in split_selector_list(inner) {
        let sub_trimmed = sub.trim();
        let matches_sub = if let Ok(sub_sel) = Selector::parse(sub_trimmed) {
            sub_sel.matches_hierarchy_full(
                &el,
                &[],
                preceding_siblings,
                is_last_child,
                is_last_of_type,
                state,
            )
        } else if let Ok(sub_sel) = CompoundSelector::parse(sub_trimmed) {
            sub_sel.matches_with_context(
                tag,
                classes,
                id,
                attributes,
                state,
                preceding_siblings,
                is_last_child,
                is_last_of_type,
                children,
            )
        } else {
            false
        };
        if matches_sub {
            return true;
        }
    }
    false
}

fn matches_has_pseudo(inner: &str, state: &PseudoState, children: &[ElementRef]) -> bool {
    for sub in split_selector_list(inner) {
        let sub_trimmed = sub.trim();
        if let Some(child_sel_str) = sub_trimmed.strip_prefix('>') {
            let child_sel_str = child_sel_str.trim();
            if let Ok(child_sel) = Selector::parse(child_sel_str) {
                if children.iter().any(|child| {
                    child_sel.matches_hierarchy_full(child, &[], &[], None, None, state)
                }) {
                    return true;
                }
            } else if let Ok(comp) = CompoundSelector::parse(child_sel_str) {
                if children.iter().any(|child| {
                    comp.matches_with_context(
                        child.tag,
                        child.classes,
                        child.id,
                        child.attributes,
                        state,
                        &[],
                        None,
                        None,
                        child.children,
                    )
                }) {
                    return true;
                }
            }
        } else if let Ok(desc_sel) = Selector::parse(sub_trimmed) {
            if children
                .iter()
                .any(|child| subtree_matches_selector(child, &desc_sel, state))
            {
                return true;
            }
        }
    }
    false
}

fn subtree_matches_selector(node: &ElementRef, sel: &Selector, st: &PseudoState) -> bool {
    if sel.matches_hierarchy_full(node, &[], &[], None, None, st) {
        return true;
    }
    node.children
        .iter()
        .any(|ch| subtree_matches_selector(ch, sel, st))
}

impl Selector {
    /// Returns true if this compound selector references `:hover`, `:active`, or `:focus` (including inside `:is`/`:where`).
    pub fn has_interactive_pseudo(&self) -> bool {
        self.parts.iter().any(|p| match p {
            SelectorPart::PseudoClass(name) => {
                let n = name.trim().to_ascii_lowercase();
                n == "hover"
                    || n == "active"
                    || n == "focus"
                    || n.contains(":hover")
                    || n.contains(":active")
                    || n.contains(":focus")
            }
            _ => false,
        })
    }

    /// Returns true if this selector (either on the target or any ancestor/sibling combinator step)
    /// depends on `:hover`, `:active`, or `:focus`.
    pub fn has_any_interactive_pseudo(&self) -> bool {
        self.target.has_interactive_pseudo()
            || self
                .steps
                .iter()
                .any(|(_, comp)| comp.has_interactive_pseudo())
    }

    /// Returns true if this selector (either on target or any ancestor/sibling step) uses `:hover`.
    pub fn has_any_hover_pseudo(&self) -> bool {
        let compound_has_hover = |comp: &CompoundSelector| {
            comp.parts.iter().any(|p| match p {
                SelectorPart::PseudoClass(name) => {
                    let n = name.trim().to_ascii_lowercase();
                    n == "hover" || n.contains(":hover")
                }
                _ => false,
            })
        };
        compound_has_hover(&self.target) || self.steps.iter().any(|(_, c)| compound_has_hover(c))
    }

    /// Evaluates whether this selector matches an element without ancestors (simple matching).
    pub fn matches(
        &self,
        tag: &str,
        classes: &[&str],
        id: Option<&str>,
        state: &PseudoState,
    ) -> bool {
        self.target.matches(tag, classes, id, &[], state)
    }

    /// Evaluates whether this selector matches an element given its full ancestor chain and preceding siblings.
    pub fn matches_hierarchy(
        &self,
        target: &ElementRef,
        ancestors: &[ElementRef],
        preceding_siblings: &[ElementRef],
        state: &PseudoState,
    ) -> bool {
        self.matches_hierarchy_full(target, ancestors, preceding_siblings, None, None, state)
    }

    /// Evaluates whether this selector matches an element given full ancestor, sibling, and position context.
    pub fn matches_hierarchy_full(
        &self,
        target: &ElementRef,
        ancestors: &[ElementRef],
        preceding_siblings: &[ElementRef],
        is_last_child: Option<bool>,
        is_last_of_type: Option<bool>,
        state: &PseudoState,
    ) -> bool {
        self.matches_hierarchy_with_ancestor_states(
            target,
            ancestors,
            None,
            preceding_siblings,
            None,
            is_last_child,
            is_last_of_type,
            state,
        )
    }

    /// Evaluates whether this selector matches an element using per-ancestor and per-sibling `PseudoState`s
    /// when provided (enabling descendant rules like `.resizer:hover .resizer-line` when the ancestor is hovered).
    #[allow(clippy::too_many_arguments)]
    pub fn matches_hierarchy_with_ancestor_states(
        &self,
        target: &ElementRef,
        ancestors: &[ElementRef],
        ancestor_states: Option<&[PseudoState]>,
        preceding_siblings: &[ElementRef],
        sibling_states: Option<&[PseudoState]>,
        is_last_child: Option<bool>,
        is_last_of_type: Option<bool>,
        state: &PseudoState,
    ) -> bool {
        // Step 1: Target element must match target compound selector
        if !self.target.matches_with_context(
            target.tag,
            target.classes,
            target.id,
            target.attributes,
            state,
            preceding_siblings,
            is_last_child,
            is_last_of_type,
            target.children,
        ) {
            return false;
        }

        if self.steps.is_empty() {
            return true;
        }

        // Step 2: Traverse right-to-left combinator chain
        let mut cur_ancestor_idx = ancestors.len();
        let mut cur_sibling_idx = preceding_siblings.len();

        for (comb, compound) in &self.steps {
            match comb {
                Combinator::Child => {
                    if cur_ancestor_idx == 0 {
                        return false;
                    }
                    cur_ancestor_idx -= 1;
                    let parent = &ancestors[cur_ancestor_idx];
                    let parent_state = ancestor_states
                        .and_then(|s| s.get(cur_ancestor_idx))
                        .unwrap_or(state);
                    let _parent_preceding = if cur_ancestor_idx > 0 {
                        &ancestors[..cur_ancestor_idx]
                    } else {
                        &[]
                    };
                    if !compound.matches_with_context(
                        parent.tag,
                        parent.classes,
                        parent.id,
                        parent.attributes,
                        parent_state,
                        _parent_preceding,
                        None,
                        None,
                        parent.children,
                    ) {
                        return false;
                    }
                }
                Combinator::Descendant => {
                    let mut matched = false;
                    while cur_ancestor_idx > 0 {
                        cur_ancestor_idx -= 1;
                        let anc = &ancestors[cur_ancestor_idx];
                        let anc_state = ancestor_states
                            .and_then(|s| s.get(cur_ancestor_idx))
                            .unwrap_or(state);
                        if compound.matches_with_context(
                            anc.tag,
                            anc.classes,
                            anc.id,
                            anc.attributes,
                            anc_state,
                            &[],
                            None,
                            None,
                            anc.children,
                        ) {
                            matched = true;
                            break;
                        }
                    }
                    if !matched {
                        return false;
                    }
                }
                Combinator::AdjacentSibling => {
                    if cur_sibling_idx == 0 {
                        return false;
                    }
                    cur_sibling_idx -= 1;
                    let sib = &preceding_siblings[cur_sibling_idx];
                    let sib_state = sibling_states
                        .and_then(|s| s.get(cur_sibling_idx))
                        .unwrap_or(state);
                    let sib_preceding = &preceding_siblings[..cur_sibling_idx];
                    if !compound.matches_with_context(
                        sib.tag,
                        sib.classes,
                        sib.id,
                        sib.attributes,
                        sib_state,
                        sib_preceding,
                        None,
                        None,
                        sib.children,
                    ) {
                        return false;
                    }
                }
                Combinator::SubsequentSibling => {
                    let mut matched = false;
                    while cur_sibling_idx > 0 {
                        cur_sibling_idx -= 1;
                        let sib = &preceding_siblings[cur_sibling_idx];
                        let sib_state = sibling_states
                            .and_then(|s| s.get(cur_sibling_idx))
                            .unwrap_or(state);
                        let sib_preceding = &preceding_siblings[..cur_sibling_idx];
                        if compound.matches_with_context(
                            sib.tag,
                            sib.classes,
                            sib.id,
                            sib.attributes,
                            sib_state,
                            sib_preceding,
                            None,
                            None,
                            sib.children,
                        ) {
                            matched = true;
                            break;
                        }
                    }
                    if !matched {
                        return false;
                    }
                }
            }
        }

        true
    }
}

