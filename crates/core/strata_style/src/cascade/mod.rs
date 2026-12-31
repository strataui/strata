//! W3C-compliant CSS Cascade Solver and Property Application Engine.

mod box_model;
mod flex_grid;
mod keywords;
mod layout;
mod motion_transform;
mod typography;
mod var;
mod visual;

use crate::parser::{parse_declarations, Declaration, StyleSheet};
use crate::selector::PseudoState;
use crate::specificity::Specificity;
use crate::types::ComputedStyle;

pub use var::resolve_var;

/// Cascade origins per W3C CSS Cascading and Inheritance Level 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CascadeOrigin {
    UserAgent,
    User,
    Author,
    Inline,
}

/// An origin-annotated stylesheet for multi-origin cascade resolution.
#[derive(Debug, Clone, Copy)]
pub struct OriginStyleSheet<'a> {
    pub sheet: &'a StyleSheet,
    pub origin: CascadeOrigin,
}

impl<'a> OriginStyleSheet<'a> {
    pub fn new(sheet: &'a StyleSheet, origin: CascadeOrigin) -> Self {
        Self { sheet, origin }
    }

    pub fn user_agent(sheet: &'a StyleSheet) -> Self {
        Self {
            sheet,
            origin: CascadeOrigin::UserAgent,
        }
    }

    pub fn author(sheet: &'a StyleSheet) -> Self {
        Self {
            sheet,
            origin: CascadeOrigin::Author,
        }
    }
}

/// Computes declaration cascade priority rank per W3C Cascade Level 4:
/// Normal declarations: UserAgent (0) < User (1) < Author (2) < Inline (3)
/// Important declarations: Author !important (4) < Inline !important (5) < User !important (6) < UserAgent !important (7)
#[inline]
pub fn cascade_origin_rank(origin: CascadeOrigin, important: bool) -> u8 {
    if !important {
        match origin {
            CascadeOrigin::UserAgent => 0,
            CascadeOrigin::User => 1,
            CascadeOrigin::Author => 2,
            CascadeOrigin::Inline => 3,
        }
    } else {
        match origin {
            CascadeOrigin::Author => 4,
            CascadeOrigin::Inline => 5,
            CascadeOrigin::User => 6,
            CascadeOrigin::UserAgent => 7,
        }
    }
}

struct CascadeCandidate<'a> {
    declaration: &'a Declaration,
    rank: u8,
    layer_priority: u32,
    specificity: Specificity,
    source_order: usize,
}

/// The Strata CSS Cascade Solver.
pub struct CascadeSolver;

impl CascadeSolver {
    /// Resolves all matching CSS rules and inline styles into a final `ComputedStyle`.
    pub fn resolve(
        tag: &str,
        classes: &[&str],
        id: Option<&str>,
        inline_style: Option<&str>,
        stylesheets: &[&StyleSheet],
        parent_style: Option<&ComputedStyle>,
        state: &PseudoState,
    ) -> ComputedStyle {
        let owned_classes: Vec<String> = classes.iter().map(|s| s.to_string()).collect();
        let target = crate::selector::ElementRef {
            tag,
            classes: &owned_classes,
            id,
            attributes: &[],
            children: &[],
        };
        Self::resolve_with_hierarchy(
            &target,
            &[],
            &[],
            inline_style,
            stylesheets,
            parent_style,
            state,
        )
    }

    /// Collects and resolves all matching CSS declarations into a sorted list considering hierarchy and specificity.
    pub fn collect_declarations_with_hierarchy(
        target: &crate::selector::ElementRef,
        ancestors: &[crate::selector::ElementRef],
        preceding_siblings: &[crate::selector::ElementRef],
        inline_style: Option<&str>,
        stylesheets: &[&StyleSheet],
        state: &PseudoState,
    ) -> Vec<Declaration> {
        Self::collect_declarations_with_hierarchy_full(
            target,
            ancestors,
            preceding_siblings,
            None,
            None,
            inline_style,
            stylesheets,
            state,
        )
    }

    /// Collects and resolves all matching CSS declarations considering hierarchy, siblings, and position context.
    #[allow(clippy::too_many_arguments)]
    pub fn collect_declarations_with_hierarchy_full(
        target: &crate::selector::ElementRef,
        ancestors: &[crate::selector::ElementRef],
        preceding_siblings: &[crate::selector::ElementRef],
        is_last_child: Option<bool>,
        is_last_of_type: Option<bool>,
        inline_style: Option<&str>,
        stylesheets: &[&StyleSheet],
        state: &PseudoState,
    ) -> Vec<Declaration> {
        let ua = crate::ua_stylesheet::get_ua_stylesheet();
        let mut origin_sheets = Vec::with_capacity(1 + stylesheets.len());
        origin_sheets.push(OriginStyleSheet::user_agent(ua));
        for s in stylesheets {
            origin_sheets.push(OriginStyleSheet::author(s));
        }

        Self::collect_declarations_with_origins_full(
            target,
            ancestors,
            preceding_siblings,
            is_last_child,
            is_last_of_type,
            inline_style,
            &origin_sheets,
            state,
        )
    }

    /// Collects and resolves all matching CSS declarations from multi-origin stylesheets.
    pub fn collect_declarations_with_origins(
        target: &crate::selector::ElementRef,
        ancestors: &[crate::selector::ElementRef],
        preceding_siblings: &[crate::selector::ElementRef],
        inline_style: Option<&str>,
        stylesheets: &[OriginStyleSheet],
        state: &PseudoState,
    ) -> Vec<Declaration> {
        Self::collect_declarations_with_origins_full(
            target,
            ancestors,
            preceding_siblings,
            None,
            None,
            inline_style,
            stylesheets,
            state,
        )
    }

    /// Collects and resolves all matching CSS declarations from multi-origin stylesheets with full position context.
    #[allow(clippy::too_many_arguments)]
    pub fn collect_declarations_with_origins_full(
        target: &crate::selector::ElementRef,
        ancestors: &[crate::selector::ElementRef],
        preceding_siblings: &[crate::selector::ElementRef],
        is_last_child: Option<bool>,
        is_last_of_type: Option<bool>,
        inline_style: Option<&str>,
        stylesheets: &[OriginStyleSheet],
        state: &PseudoState,
    ) -> Vec<Declaration> {
        let mut candidates = Vec::new();
        let mut global_order = 0;

        for origin_sheet in stylesheets {
            let sheet = origin_sheet.sheet;
            let origin = origin_sheet.origin;

            for rule in &sheet.rules {
                // Find highest specificity among matching selectors for this rule
                let mut best_match: Option<Specificity> = None;
                for selector in &rule.selectors {
                    if selector.matches_hierarchy_full(
                        target,
                        ancestors,
                        preceding_siblings,
                        is_last_child,
                        is_last_of_type,
                        state,
                    ) {
                        match best_match {
                            Some(current) => {
                                if selector.specificity > current {
                                    best_match = Some(selector.specificity);
                                }
                            }
                            None => best_match = Some(selector.specificity),
                        }
                    }
                }

                if let Some(spec) = best_match {
                    for decl in &rule.declarations {
                        let rank = cascade_origin_rank(origin, decl.important);
                        let layer_priority = match (rule.layer_order, decl.important) {
                            (None, false) => u32::MAX, // unlayered normal beats all layered normal
                            (Some(k), false) => k + 1, // later layers beat earlier layers
                            (None, true) => 0, // unlayered !important is beaten by all layered !important
                            (Some(k), true) => u32::MAX.saturating_sub(k), // earlier layers beat later layers
                        };
                        candidates.push(CascadeCandidate {
                            declaration: decl,
                            rank,
                            layer_priority,
                            specificity: spec,
                            source_order: global_order,
                        });
                        global_order += 1;
                    }
                }
            }
        }

        // Parse and append inline style declarations
        let inline_declarations = inline_style.map(parse_declarations).unwrap_or_default();
        for decl in &inline_declarations {
            let rank = cascade_origin_rank(CascadeOrigin::Inline, decl.important);
            let layer_priority = if decl.important { 0 } else { u32::MAX };
            candidates.push(CascadeCandidate {
                declaration: decl,
                rank,
                layer_priority,
                specificity: Specificity::INLINE,
                source_order: global_order,
            });
            global_order += 1;
        }

        // Sort candidates by W3C cascade priority: (rank, layer_priority, specificity, source_order)
        candidates.sort_by(|a, b| {
            a.rank
                .cmp(&b.rank)
                .then_with(|| a.layer_priority.cmp(&b.layer_priority))
                .then_with(|| a.specificity.cmp(&b.specificity))
                .then_with(|| a.source_order.cmp(&b.source_order))
        });

        candidates
            .into_iter()
            .map(|c| c.declaration.clone())
            .collect()
    }

    /// Resolves all matching CSS rules considering hierarchical ancestor and sibling relationships.
    pub fn resolve_with_hierarchy(
        target: &crate::selector::ElementRef,
        ancestors: &[crate::selector::ElementRef],
        preceding_siblings: &[crate::selector::ElementRef],
        inline_style: Option<&str>,
        stylesheets: &[&StyleSheet],
        parent_style: Option<&ComputedStyle>,
        state: &PseudoState,
    ) -> ComputedStyle {
        Self::resolve_with_hierarchy_full(
            target,
            ancestors,
            preceding_siblings,
            None,
            None,
            inline_style,
            stylesheets,
            parent_style,
            state,
        )
    }

    /// Resolves all matching CSS rules considering hierarchical ancestor, sibling, and position relationships.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_with_hierarchy_full(
        target: &crate::selector::ElementRef,
        ancestors: &[crate::selector::ElementRef],
        preceding_siblings: &[crate::selector::ElementRef],
        is_last_child: Option<bool>,
        is_last_of_type: Option<bool>,
        inline_style: Option<&str>,
        stylesheets: &[&StyleSheet],
        parent_style: Option<&ComputedStyle>,
        state: &PseudoState,
    ) -> ComputedStyle {
        // Step 1: Base style from inheritance or initial default
        let mut computed = match parent_style {
            Some(parent) => ComputedStyle::inherit_from(parent),
            None => ComputedStyle::default(),
        };

        // Step 2: Collect and apply declarations in sorted priority order
        let declarations = Self::collect_declarations_with_hierarchy_full(
            target,
            ancestors,
            preceding_siblings,
            is_last_child,
            is_last_of_type,
            inline_style,
            stylesheets,
            state,
        );

        for decl in &declarations {
            if decl.property.starts_with("--") {
                Self::apply_declaration_with_parent(&mut computed, decl, parent_style);
            }
        }
        for decl in &declarations {
            if !decl.property.starts_with("--") {
                Self::apply_declaration_with_parent(&mut computed, decl, parent_style);
            }
        }

        if target.tag.eq_ignore_ascii_case("html") || target.tag.eq_ignore_ascii_case(":root") {
            computed.root_font_size = computed.font_size;
        }

        // Step 3: Evaluate matching @starting-style rules (W3C CSS Transitions Level 2)
        let mut starting_decls = Vec::new();
        for sheet in stylesheets {
            for s_rule in &sheet.starting_styles {
                if s_rule.selectors.iter().any(|sel| {
                    sel.matches_hierarchy_full(
                        target,
                        ancestors,
                        preceding_siblings,
                        is_last_child,
                        is_last_of_type,
                        state,
                    )
                }) {
                    starting_decls.extend(s_rule.declarations.clone());
                }
            }
        }

        if !starting_decls.is_empty() {
            let mut starting_computed = computed.clone();
            starting_computed.starting_style = None;
            for decl in &starting_decls {
                Self::apply_declaration_with_parent(&mut starting_computed, decl, parent_style);
            }
            computed.starting_style = Some(Box::new(starting_computed));
        }

        computed
    }

    /// Applies an individual CSS declaration to a mutable `ComputedStyle`.
    pub fn apply_declaration(style: &mut ComputedStyle, decl: &Declaration) {
        Self::apply_declaration_with_parent(style, decl, None);
    }

    /// Applies an individual CSS declaration to a mutable `ComputedStyle`, resolving
    /// CSS `inherit` and `initial` keywords relative to parent style and W3C defaults.
    pub fn apply_declaration_with_parent(
        style: &mut ComputedStyle,
        decl: &Declaration,
        parent: Option<&ComputedStyle>,
    ) {
        let prop = decl.property.as_str();

        // CSS custom properties declaration: --accent-color: #ff0000;
        if prop.starts_with("--") {
            let key = strata_primitives::atom::intern(prop);
            let val = strata_primitives::atom::intern(&decl.value);
            style.set_custom_property(key, val);
            return;
        }

        let resolved_val = resolve_var(&decl.value, style);
        let val = resolved_val.as_ref();


        // W3C CSS Cascading & Inheritance Level 4: Explicit `inherit` keyword
        if val.trim().eq_ignore_ascii_case("inherit") {
            if let Some(p) = parent {
                keywords::apply_style_from_source(style, prop, p);
            }
            return;
        }

        // W3C CSS Cascading & Inheritance Level 4: Explicit `initial` keyword
        if val.trim().eq_ignore_ascii_case("initial") {
            let initial = ComputedStyle::default();
            keywords::apply_style_from_source(style, prop, &initial);
            return;
        }

        let _ = layout::apply_layout_property(style, prop, val)
            || box_model::apply_box_model_property(style, prop, val)
            || flex_grid::apply_flex_grid_property(style, prop, val)
            || visual::apply_visual_property(style, prop, val)
            || typography::apply_typography_property(style, prop, val)
            || motion_transform::apply_motion_transform_property(style, prop, val);
    }
}
