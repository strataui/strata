//! High-performance Tailwind CSS v3/v4 JIT Compiler and resolver.

mod borders;
mod colors;
mod effects;
mod layout;
mod motion;
mod positioning;
mod shadows_rings;
mod spacing_sizing;
mod tokens;
mod transforms;
mod typography;
mod values;

use crate::types::ComputedStyle;

pub use tokens::{extract_bracket_content, split_modifier, tokenize_classes};
use tokens::{
    expand_arbitrary_vars_in_class_tracked, match_modifiers, replace_tailwind_underscores,
    split_first_colon_outside_parens,
};

/// High-speed Tailwind CSS JIT compiler and resolver.
pub struct TailwindEngine;

impl TailwindEngine {
    /// Resolves a space-delimited string of Tailwind classes into a `ComputedStyle`.
    pub fn resolve_classes(classes: &str) -> ComputedStyle {
        Self::resolve_classes_with_state(classes, false, false, false)
    }

    /// Resolves Tailwind classes evaluating pseudo-classes (`hover:`, `focus:`, `dark:`).
    pub fn resolve_classes_with_state(
        classes: &str,
        is_hovered: bool,
        is_focused: bool,
        is_dark_mode: bool,
    ) -> ComputedStyle {
        let state = crate::selector::PseudoState {
            is_hovered,
            is_focused,
            is_dark: is_dark_mode,
            ..Default::default()
        };
        Self::resolve_classes_with_pseudo_state(classes, &state)
    }

    /// Resolves Tailwind classes evaluating a full `PseudoState` (`hover:`, `focus:`, `active:`, `disabled:`, `dark:`, `group-hover:`).
    pub fn resolve_classes_with_pseudo_state(
        classes: &str,
        state: &crate::selector::PseudoState,
    ) -> ComputedStyle {
        let mut style = ComputedStyle::default();

        for raw_token in tokenize_classes(classes) {
            Self::apply_class_with_pseudo_state(&mut style, raw_token, state);
        }

        style
    }

    /// Applies a single Tailwind class token evaluating pseudo-classes (`hover:`, `focus:`, `dark:`).
    pub fn apply_class_with_state(
        style: &mut ComputedStyle,
        token: &str,
        is_hovered: bool,
        is_focused: bool,
        is_dark_mode: bool,
    ) {
        let state = crate::selector::PseudoState {
            is_hovered,
            is_focused,
            is_dark: is_dark_mode,
            ..Default::default()
        };
        Self::apply_class_with_pseudo_state(style, token, &state);
    }

    /// Applies a single Tailwind class token evaluating a full `PseudoState` (including chained modifiers like `dark:hover:*`).
    pub fn apply_class_with_pseudo_state(
        style: &mut ComputedStyle,
        token: &str,
        state: &crate::selector::PseudoState,
    ) {
        if let Some((_is_interactive, class)) = match_modifiers(token, state) {
            Self::apply_class(style, class);
        }
    }

    /// Applies a Tailwind class token ONLY if it has no interactive pseudo-modifiers (`hover:`, `focus:`, `active:`).
    /// Non-interactive modifiers (`dark:`, `disabled:`) are still evaluated against `state`.
    pub fn apply_base_class_with_pseudo_state(
        style: &mut ComputedStyle,
        token: &str,
        state: &crate::selector::PseudoState,
    ) {
        if let Some((is_interactive, class)) = match_modifiers(token, state) {
            if !is_interactive {
                Self::apply_class(style, class);
            }
        }
    }

    /// Applies a Tailwind class token ONLY if it includes at least one active interactive pseudo-modifier
    /// (`hover:`, `focus:`, `active:`) and all of its modifiers match `state`.
    pub fn apply_interactive_class_with_pseudo_state(
        style: &mut ComputedStyle,
        token: &str,
        state: &crate::selector::PseudoState,
    ) {
        if let Some((is_interactive, class)) = match_modifiers(token, state) {
            if is_interactive {
                Self::apply_class(style, class);
            }
        }
    }

    /// Applies a single, non-modified Tailwind class to `ComputedStyle`.
    pub fn apply_class(style: &mut ComputedStyle, class: &str) {
        let (resolved_class_cow, expanded_var) = expand_arbitrary_vars_in_class_tracked(class, style);
        Self::apply_class_inner(style, resolved_class_cow.as_ref(), !expanded_var);
    }

    fn apply_class_inner(style: &mut ComputedStyle, class: &str, allow_underscore_space: bool) {
        // 0. Arbitrary CSS Property / Custom Property Token: `[prop:value]` or `[--var:value]`
        if let Some(inner) = extract_bracket_content(class) {
            if let Some((prop, raw_val)) = split_first_colon_outside_parens(inner) {
                let prop = prop.trim();
                let val_trimmed = raw_val.trim();
                if !prop.is_empty() && !prop.contains(char::is_whitespace) {
                    let value = if allow_underscore_space {
                        replace_tailwind_underscores(val_trimmed)
                    } else {
                        val_trimmed.to_string()
                    };
                    let decl = crate::parser::Declaration {
                        property: prop.to_string(),
                        value,
                        important: false,
                    };
                    crate::cascade::CascadeSolver::apply_declaration(style, &decl);
                    return;
                }
            }
        }

        let _ = layout::apply_layout_utility(style, class, allow_underscore_space)
            || spacing_sizing::apply_spacing_and_sizing(style, class)
            || colors::apply_color_utility(style, class, allow_underscore_space)
            || typography::apply_typography_utility(style, class)
            || borders::apply_border_utility(style, class)
            || shadows_rings::apply_opacity_shadow_ring_outline(
                style,
                class,
                allow_underscore_space,
            )
            || positioning::apply_positioning_utility(style, class)
            || motion::apply_motion_utility(style, class, allow_underscore_space)
            || transforms::apply_transform_utility(style, class)
            || effects::resolve_visual_effects(class, style, allow_underscore_space);
    }
}
