//! Tailwind class tokenization, modifier matching, arbitrary var expansion, and bracket parsing.

use crate::types::ComputedStyle;

/// Safely extracts the inner content of a bracketed arbitrary value `[...]`.
/// Returns `None` if the token does not start with `[` or end with `]`.
#[inline]
pub fn extract_bracket_content(token: &str) -> Option<&str> {
    token.strip_prefix('[')?.strip_suffix(']')
}

/// Tokenizes a Tailwind classes string by whitespace, preserving bracketed expressions `[...]`.
pub fn tokenize_classes(classes: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut bracket_depth = 0;
    let mut start = None;

    for (idx, ch) in classes.char_indices() {
        if ch == '[' {
            bracket_depth += 1;
        } else if ch == ']' && bracket_depth > 0 {
            bracket_depth -= 1;
        }

        if ch.is_whitespace() && bracket_depth == 0 {
            if let Some(s) = start {
                tokens.push(&classes[s..idx]);
                start = None;
            }
        } else if start.is_none() {
            start = Some(idx);
        }
    }

    if let Some(s) = start {
        tokens.push(&classes[s..]);
    }

    tokens
}


/// Evaluates all chained modifiers (`dark:hover:...`, `hover:active:...`) on `token` against `state`.
/// Returns `Some((has_interactive_modifier, base_class))` when all modifiers are satisfied, or `None` otherwise.
pub(super) fn match_modifiers<'a>(
    token: &'a str,
    state: &crate::selector::PseudoState,
) -> Option<(bool, &'a str)> {
    let mut cur = token;
    let mut has_interactive = false;
    while let (Some(modifier), rest) = split_modifier(cur) {
        let matched = match modifier {
            "hover" => {
                has_interactive = true;
                state.is_hovered
            }
            "group-hover" => {
                has_interactive = true;
                state.is_group_hovered
            }
            "focus" | "focus-visible" | "focus-within" => {
                has_interactive = true;
                state.is_focused
            }
            "group-focus" | "group-focus-visible" | "group-focus-within" => {
                has_interactive = true;
                state.is_group_focused
            }
            "active" => {
                has_interactive = true;
                state.is_active
            }
            "group-active" => {
                has_interactive = true;
                state.is_group_active
            }
            "disabled" => state.is_disabled,
            "dark" => state.is_dark,
            _ => false,
        };
        if !matched {
            return None;
        }
        cur = rest;
    }
    Some((has_interactive, cur))
}

/// Replaces Tailwind's underscore-as-space convention inside arbitrary bracket values while
/// preserving underscores inside CSS custom property identifiers (`--my_custom_var`).
pub(super) fn replace_tailwind_underscores(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_custom_prop = false;
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'_') {
            chars.next();
            out.push('_');
            continue;
        }
        if ch == '-' && chars.peek() == Some(&'-') && !in_custom_prop {
            in_custom_prop = true;
            out.push('-');
            out.push(chars.next().unwrap());
            continue;
        }
        if in_custom_prop {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                out.push(ch);
                continue;
            }
            in_custom_prop = false;
        }
        if ch == '_' {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

pub(super) fn split_first_colon_outside_parens(input: &str) -> Option<(&str, &str)> {
    let mut paren_depth = 0usize;
    for (idx, ch) in input.char_indices() {
        match ch {
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            ':' if paren_depth == 0 => {
                return Some((&input[..idx], &input[idx + 1..]));
            }
            _ => {}
        }
    }
    None
}

/// Rewrites Tailwind v4 parenthesized custom-property shorthand `-(...)` outside brackets
/// (e.g., `bg-(--surface)`) into `-[var(--surface)]`.
fn normalize_parenthesized_vars<'a>(class: &'a str) -> std::borrow::Cow<'a, str> {
    if !class.contains("-(--") {
        return std::borrow::Cow::Borrowed(class);
    }
    let mut out = String::with_capacity(class.len() + 8);
    let mut cursor = 0usize;
    let mut bracket_depth = 0usize;
    let bytes = class.as_bytes();
    let mut idx = 0usize;
    let mut changed = false;
    while idx < bytes.len() {
        let b = bytes[idx];
        if b == b'[' {
            bracket_depth += 1;
            idx += 1;
            continue;
        }
        if b == b']' {
            bracket_depth = bracket_depth.saturating_sub(1);
            idx += 1;
            continue;
        }
        if bracket_depth == 0 && class[idx..].starts_with("-(--") {
            let open_paren = idx + 1;
            let mut paren_depth = 0usize;
            let mut close_paren = None;
            for (rel_i, ch) in class[open_paren..].char_indices() {
                match ch {
                    '(' => paren_depth += 1,
                    ')' => {
                        paren_depth -= 1;
                        if paren_depth == 0 {
                            close_paren = Some(open_paren + rel_i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(end_paren) = close_paren {
                out.push_str(&class[cursor..=idx]);
                out.push_str("[var(");
                out.push_str(&class[open_paren + 1..end_paren]);
                out.push_str(")]");
                changed = true;
                cursor = end_paren + 1;
                idx = cursor;
                continue;
            }
        }
        idx += 1;
    }
    if !changed {
        return std::borrow::Cow::Borrowed(class);
    }
    out.push_str(&class[cursor..]);
    std::borrow::Cow::Owned(out)
}

/// Expands `var(--*)` inside all `[...]` arbitrary value brackets of a Tailwind class token
/// against `style.custom_properties` before utility dispatch.
#[allow(dead_code)]
fn expand_arbitrary_vars_in_class<'a>(
    class: &'a str,
    style: &ComputedStyle,
) -> std::borrow::Cow<'a, str> {
    expand_arbitrary_vars_in_class_tracked(class, style).0
}

pub(super) fn expand_arbitrary_vars_in_class_tracked<'a>(
    class: &'a str,
    style: &ComputedStyle,
) -> (std::borrow::Cow<'a, str>, bool) {
    let normalized = normalize_parenthesized_vars(class);
    let src = normalized.as_ref();
    if !src.contains("var(") || !src.contains('[') {
        return match normalized {
            std::borrow::Cow::Borrowed(b) => (std::borrow::Cow::Borrowed(b), false),
            std::borrow::Cow::Owned(o) => (std::borrow::Cow::Owned(o), false),
        };
    }

    let mut out = String::with_capacity(src.len());
    let mut cursor = 0usize;
    let mut expanded_any = false;

    while cursor < src.len() {
        let Some(rel_open) = src[cursor..].find('[') else {
            out.push_str(&src[cursor..]);
            break;
        };
        let open_bracket = cursor + rel_open;
        let mut depth = 0usize;
        let mut close_bracket = None;
        for (rel_i, ch) in src[open_bracket..].char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        close_bracket = Some(open_bracket + rel_i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close_idx) = close_bracket else {
            out.push_str(&src[cursor..]);
            break;
        };

        out.push_str(&src[cursor..=open_bracket]);
        let inner = &src[open_bracket + 1..close_idx];
        if inner.contains("var(") {
            let inner_unescaped = replace_tailwind_underscores(inner);
            let resolved_inner = crate::cascade::resolve_var(&inner_unescaped, style);
            out.push_str(resolved_inner.trim());
            expanded_any = true;
        } else {
            out.push_str(inner);
        }
        out.push(']');
        cursor = close_idx + 1;
    }

    if !expanded_any {
        return match normalized {
            std::borrow::Cow::Borrowed(b) => (std::borrow::Cow::Borrowed(b), false),
            std::borrow::Cow::Owned(o) => (std::borrow::Cow::Owned(o), false),
        };
    }
    (std::borrow::Cow::Owned(out), true)
}

/// Splits a modifier prefix (`hover:`, `dark:`, `sm:`) from a class token,
/// ignoring colons located within arbitrary value brackets `[...]`.
pub fn split_modifier(token: &str) -> (Option<&str>, &str) {
    let mut bracket_depth = 0;
    for (idx, ch) in token.char_indices() {
        match ch {
            '[' => bracket_depth += 1,
            ']' => {
                if bracket_depth > 0 {
                    bracket_depth -= 1;
                }
            }
            ':' if bracket_depth == 0 => {
                let modifier = &token[..idx];
                let rest = &token[idx + 1..];
                return (Some(modifier), rest);
            }
            _ => {}
        }
    }
    (None, token)
}
