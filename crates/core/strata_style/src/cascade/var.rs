//! CSS custom property `var()` resolution and length-to-pixel helpers.

use crate::parser::parse_dimension;
use crate::types::{ComputedStyle, Dimension};

/// Resolves `var(--custom-prop)` and `var(--custom-prop, fallback)` expressions against `style.custom_properties`,
/// supporting nested parentheses in fallbacks (e.g. `var(--bg, rgba(15, 23, 42, 0.85))`), chained custom properties,
/// and cycle detection.
pub fn resolve_var<'a>(val: &'a str, style: &ComputedStyle) -> std::borrow::Cow<'a, str> {
    if !val.contains("var(") {
        return std::borrow::Cow::Borrowed(val);
    }
    let mut stack = Vec::new();
    let resolved = resolve_var_recursive(val, style, &mut stack, 0).unwrap_or_default();
    std::borrow::Cow::Owned(resolved)
}

fn resolve_var_recursive(
    val: &str,
    style: &ComputedStyle,
    stack: &mut Vec<strata_primitives::atom::AtomId>,
    depth: usize,
) -> Option<String> {
    if depth >= 16 {
        return None;
    }
    if !val.contains("var(") {
        return Some(val.to_string());
    }

    let mut out = String::with_capacity(val.len());
    let mut cursor = 0usize;
    while cursor < val.len() {
        let Some(rel_start) = val[cursor..].find("var(") else {
            out.push_str(&val[cursor..]);
            break;
        };
        let start = cursor + rel_start;
        out.push_str(&val[cursor..start]);

        let after_open = start + 4;
        let mut paren_depth = 1usize;
        let mut end_idx = None;
        let mut first_comma = None;
        for (rel_i, ch) in val[after_open..].char_indices() {
            match ch {
                '(' => paren_depth += 1,
                ')' => {
                    paren_depth -= 1;
                    if paren_depth == 0 {
                        end_idx = Some(after_open + rel_i);
                        break;
                    }
                }
                ',' if paren_depth == 1 && first_comma.is_none() => {
                    first_comma = Some(after_open + rel_i);
                }
                _ => {}
            }
        }
        let Some(end) = end_idx else {
            out.push_str(&val[start..]);
            break;
        };

        let (name, fallback) = match first_comma {
            Some(comma) => (val[after_open..comma].trim(), Some(val[comma + 1..end].trim())),
            None => (val[after_open..end].trim(), None),
        };

        let key_atom = strata_primitives::atom::intern(name);
        let mut hit_cycle = false;
        let resolved_part = if stack.contains(&key_atom) {
            hit_cycle = true;
            None
        } else if let Some(raw_prop) = style
            .get_custom_property(key_atom)
            .and_then(strata_primitives::atom::resolve)
        {
            stack.push(key_atom);
            let expanded = resolve_var_recursive(&raw_prop, style, stack, depth + 1);
            stack.pop();
            if expanded.is_none() {
                hit_cycle = true;
            }
            expanded
        } else {
            None
        };

        if let Some(part) = resolved_part {
            out.push_str(&part);
        } else if let Some(fb) = fallback {
            let fb_resolved = resolve_var_recursive(fb, style, stack, depth + 1)?;
            out.push_str(&fb_resolved);
        } else if hit_cycle {
            return None;
        }

        cursor = end + 1;
    }
    Some(out)
}

#[inline]
pub(super) fn resolve_length_px(val: &str, current_font_size: f32, root_font_size: f32) -> Option<f32> {
    match parse_dimension(val) {
        Some(Dimension::Px(px)) => Some(px),
        Some(Dimension::Em(em)) => Some(em * current_font_size),
        Some(Dimension::Rem(rem)) => Some(rem * root_font_size),
        Some(Dimension::Percent(pct)) => Some(current_font_size * (pct / 100.0)),
        _ => None,
    }
}
