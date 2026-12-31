//! CSS selector parsing and specificity computation helpers.

use crate::specificity::Specificity;

use super::{AttributeMatchOp, AttributeSelector, Combinator, CompoundSelector, Selector, SelectorPart};

/// Splits a comma-separated selector list respecting parentheses, brackets, and quotes.
pub fn split_selector_list(input: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut cur = String::new();
    let mut paren_depth = 0;
    let mut bracket_depth = 0;
    let mut in_quote = None;

    for c in input.chars() {
        if let Some(q) = in_quote {
            cur.push(c);
            if c == q {
                in_quote = None;
            }
        } else if c == '"' || c == '\'' {
            in_quote = Some(c);
            cur.push(c);
        } else if c == '(' {
            paren_depth += 1;
            cur.push(c);
        } else if c == ')' {
            if paren_depth > 0 {
                paren_depth -= 1;
            }
            cur.push(c);
        } else if c == '[' {
            bracket_depth += 1;
            cur.push(c);
        } else if c == ']' {
            if bracket_depth > 0 {
                bracket_depth -= 1;
            }
            cur.push(c);
        } else if c == ',' && paren_depth == 0 && bracket_depth == 0 {
            let s = cur.trim();
            if !s.is_empty() {
                result.push(s.to_string());
            }
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    let s = cur.trim();
    if !s.is_empty() {
        result.push(s.to_string());
    }
    result
}

/// Computes specificity for a subselector, including pseudo-classes (:is, :where, :not, :has).
pub fn compute_subselector_specificity(input: &str) -> Specificity {
    let trimmed = input.trim();
    let clean = if let Some(s) = trimmed.strip_prefix('>') {
        s.trim()
    } else if let Some(s) = trimmed.strip_prefix('+') {
        s.trim()
    } else if let Some(s) = trimmed.strip_prefix('~') {
        s.trim()
    } else {
        trimmed
    };

    let mut spec = Specificity::ZERO;
    let mut in_bracket = false;
    let mut chars = clean.chars().peekable();
    let mut last_was_boundary = true;

    while let Some(c) = chars.next() {
        if in_bracket {
            if c == ']' {
                in_bracket = false;
            }
            continue;
        }
        match c {
            '#' => {
                spec += Specificity::ID;
                last_was_boundary = false;
            }
            '.' => {
                spec += Specificity::CLASS;
                last_was_boundary = false;
            }
            '[' => {
                in_bracket = true;
                spec += Specificity::CLASS;
                last_was_boundary = false;
            }
            ':' => {
                if chars.peek() == Some(&':') {
                    chars.next();
                    spec += Specificity::TYPE;
                } else {
                    let mut ident = String::new();
                    while let Some(&nc) = chars.peek() {
                        if nc.is_alphanumeric() || nc == '-' || nc == '_' {
                            ident.push(chars.next().unwrap());
                        } else {
                            break;
                        }
                    }
                    if chars.peek() == Some(&'(') {
                        chars.next();
                        let mut depth = 1;
                        let mut inner = String::new();
                        for nc in chars.by_ref() {
                            if nc == '(' {
                                depth += 1;
                                inner.push(nc);
                            } else if nc == ')' {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                                inner.push(nc);
                            } else {
                                inner.push(nc);
                            }
                        }
                        if ident == "where" {
                            // :where() has 0 specificity
                        } else if ident == "is" || ident == "not" || ident == "has" {
                            let mut inner_max = Specificity::ZERO;
                            for sub in split_selector_list(&inner) {
                                let sub_spec = compute_subselector_specificity(&sub);
                                if sub_spec > inner_max {
                                    inner_max = sub_spec;
                                }
                            }
                            spec += inner_max;
                        } else {
                            spec += Specificity::CLASS;
                        }
                    } else {
                        spec += Specificity::CLASS;
                    }
                }
                last_was_boundary = false;
            }
            c if c.is_alphabetic() && last_was_boundary => {
                spec += Specificity::TYPE;
                last_was_boundary = false;
            }
            c if c.is_whitespace() || c == '>' || c == '+' || c == '~' => {
                last_was_boundary = true;
            }
            _ => {
                last_was_boundary = false;
            }
        }
    }
    spec
}

impl CompoundSelector {
    /// Parses a single compound selector (e.g. `button.btn-primary:hover[disabled]`).
    pub fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("Empty compound selector".to_string());
        }

        let mut parts = Vec::new();
        let mut spec = Specificity::ZERO;
        let mut chars = trimmed.chars().peekable();

        while let Some(&c) = chars.peek() {
            match c {
                '*' => {
                    chars.next();
                    parts.push(SelectorPart::Universal);
                }
                '#' => {
                    chars.next();
                    let ident = parse_ident(&mut chars);
                    if ident.is_empty() {
                        return Err("Empty ID selector after '#' in CSS".to_string());
                    }
                    parts.push(SelectorPart::Id(ident));
                    spec += Specificity::ID;
                }
                '.' => {
                    chars.next();
                    let ident = parse_ident(&mut chars);
                    if ident.is_empty() {
                        return Err("Empty class selector after '.' in CSS".to_string());
                    }
                    parts.push(SelectorPart::Class(ident));
                    spec += Specificity::CLASS;
                }
                ':' => {
                    chars.next();
                    // Handle double colons for pseudo-elements as pseudo-classes
                    let is_pseudo_element = if chars.peek() == Some(&':') {
                        chars.next();
                        true
                    } else {
                        false
                    };
                    let mut ident = parse_ident(&mut chars);
                    if ident.is_empty() {
                        return Err("Empty pseudo-class after ':' in CSS".to_string());
                    }
                    if chars.peek() == Some(&'(') {
                        chars.next();
                        let mut depth = 1;
                        ident.push('(');
                        for ch in chars.by_ref() {
                            ident.push(ch);
                            if ch == '(' {
                                depth += 1;
                            } else if ch == ')' {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                        }
                    }

                    if is_pseudo_element {
                        spec += Specificity::TYPE;
                    } else if ident.starts_with("where(") && ident.ends_with(')') {
                        // W3C Selectors Level 4: :where() always has zero specificity
                    } else if (ident.starts_with("is(")
                        || ident.starts_with("not(")
                        || ident.starts_with("has("))
                        && ident.ends_with(')')
                    {
                        // W3C Selectors Level 4: :is(), :not(), :has() take max specificity of their selector list
                        let start = if ident.starts_with("is(") { 3 } else { 4 };
                        let inner = &ident[start..ident.len() - 1];
                        let mut max_arg_spec = Specificity::ZERO;
                        for sub in split_selector_list(inner) {
                            let sub_spec = compute_subselector_specificity(&sub);
                            if sub_spec > max_arg_spec {
                                max_arg_spec = sub_spec;
                            }
                        }
                        spec += max_arg_spec;
                    } else {
                        spec += Specificity::CLASS;
                    }

                    parts.push(SelectorPart::PseudoClass(ident));
                }
                '[' => {
                    chars.next();
                    let attr_sel = parse_attribute_selector(&mut chars)?;
                    parts.push(SelectorPart::Attribute(attr_sel));
                    spec += Specificity::CLASS;
                }
                _ if c.is_alphabetic() || c == '_' || c == '-' => {
                    let ident = parse_ident(&mut chars);
                    parts.push(SelectorPart::Tag(ident));
                    spec += Specificity::TYPE;
                }
                _ => {
                    return Err(format!(
                        "Unexpected character '{}' in compound selector '{}'",
                        c, trimmed
                    ));
                }
            }
        }

        Ok(Self {
            parts,
            specificity: spec,
        })
    }
}

impl Selector {
    /// Parses a complete CSS selector, including combinators (e.g. `div.card > ul + p.text[title]`).
    pub fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("Empty selector".to_string());
        }

        let segments = tokenize_selector_segments(trimmed);
        if segments.is_empty() {
            return Err("Failed to extract selector segments".to_string());
        }

        // Parse each compound segment and accumulate specificity
        let mut parsed_compounds: Vec<(Option<Combinator>, CompoundSelector)> = Vec::new();
        let mut total_spec = Specificity::ZERO;

        for (comb, seg_str) in segments {
            let compound = CompoundSelector::parse(&seg_str)?;
            total_spec += compound.specificity;
            parsed_compounds.push((comb, compound));
        }

        // Rightmost segment is the target selector
        let (mut pending_comb, target) = parsed_compounds.pop().unwrap();
        let parts = target.parts.clone();

        // Remaining segments in reverse order represent the right-to-left traversal steps
        let mut steps = Vec::new();
        while let Some((prev_comb, compound)) = parsed_compounds.pop() {
            let comb = pending_comb.unwrap_or(Combinator::Descendant);
            steps.push((comb, compound));
            pending_comb = prev_comb;
        }

        Ok(Self {
            raw: trimmed.to_string(),
            target,
            steps,
            parts,
            specificity: total_spec,
        })
    }
}

/// Tokenizes a selector string into alternating compound selector strings and combinators.
fn tokenize_selector_segments(trimmed: &str) -> Vec<(Option<Combinator>, String)> {
        let mut segments: Vec<(Option<Combinator>, String)> = Vec::new();
        let mut cur_buf = String::new();
        let mut pending_combinator: Option<Combinator> = None;
        let mut in_bracket = false;
        let mut in_quote = None;
        let mut paren_depth = 0;

        let chars: Vec<char> = trimmed.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if in_bracket {
                cur_buf.push(c);
                if let Some(q) = in_quote {
                    if c == q {
                        in_quote = None;
                    }
                } else if c == '"' || c == '\'' {
                    in_quote = Some(c);
                } else if c == ']' {
                    in_bracket = false;
                }
                i += 1;
                continue;
            }

            if c == '[' {
                in_bracket = true;
                cur_buf.push(c);
                i += 1;
                continue;
            }

            if let Some(q) = in_quote {
                cur_buf.push(c);
                if c == q {
                    in_quote = None;
                }
                i += 1;
                continue;
            } else if c == '"' || c == '\'' {
                in_quote = Some(c);
                cur_buf.push(c);
                i += 1;
                continue;
            }

            if c == '(' {
                paren_depth += 1;
                cur_buf.push(c);
                i += 1;
                continue;
            }

            if c == ')' {
                if paren_depth > 0 {
                    paren_depth -= 1;
                }
                cur_buf.push(c);
                i += 1;
                continue;
            }

            if paren_depth > 0 {
                cur_buf.push(c);
                i += 1;
                continue;
            }

            if c == '>' || c == '+' || c == '~' {
                let trimmed_buf = cur_buf.trim().to_string();
                if !trimmed_buf.is_empty() {
                    segments.push((pending_combinator.take(), trimmed_buf));
                    cur_buf.clear();
                }
                let comb = match c {
                    '>' => Combinator::Child,
                    '+' => Combinator::AdjacentSibling,
                    '~' => Combinator::SubsequentSibling,
                    _ => unreachable!(),
                };
                pending_combinator = Some(comb);
                i += 1;
                continue;
            }

            if c.is_whitespace() {
                let trimmed_buf = cur_buf.trim().to_string();
                if !trimmed_buf.is_empty() {
                    segments.push((pending_combinator.take(), trimmed_buf));
                    cur_buf.clear();
                    // Set default descendant combinator if no explicit combinator follows
                    pending_combinator = Some(Combinator::Descendant);
                }
                i += 1;
                continue;
            }

            cur_buf.push(c);
            i += 1;
        }

        let trimmed_buf = cur_buf.trim().to_string();
        if !trimmed_buf.is_empty() {
            segments.push((pending_combinator.take(), trimmed_buf));
        }
    segments
}

fn parse_attribute_selector<I: Iterator<Item = char>>(
    chars: &mut std::iter::Peekable<I>,
) -> Result<AttributeSelector, String> {
    let mut name = String::new();
    while let Some(&c) = chars.peek() {
        if c == ']' || c == '=' || c == '~' || c == '|' || c == '^' || c == '$' || c == '*' {
            break;
        }
        if !c.is_whitespace() {
            name.push(c);
        }
        chars.next();
    }

    if name.is_empty() {
        return Err("Empty attribute name in '[...]' selector".to_string());
    }

    let mut op_str = String::new();
    while let Some(&c) = chars.peek() {
        if c == '=' || c == '~' || c == '|' || c == '^' || c == '$' || c == '*' {
            op_str.push(c);
            chars.next();
        } else {
            break;
        }
    }

    if op_str.is_empty() {
        // [attr]
        if chars.peek() == Some(&']') {
            chars.next();
        }
        return Ok(AttributeSelector {
            name,
            op: AttributeMatchOp::Exists,
        });
    }

    // Skip whitespace before value
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else {
            break;
        }
    }

    // Read attribute value (handling optional single/double quotes)
    let mut val = String::new();
    let quote = if chars.peek() == Some(&'"') || chars.peek() == Some(&'\'') {
        Some(chars.next().unwrap())
    } else {
        None
    };

    while let Some(&c) = chars.peek() {
        if let Some(q) = quote {
            if c == q {
                chars.next();
                break;
            }
            val.push(c);
            chars.next();
        } else {
            if c == ']' || c.is_whitespace() {
                break;
            }
            val.push(c);
            chars.next();
        }
    }

    // Advance past closing ']'
    for c in chars.by_ref() {
        if c == ']' {
            break;
        }
    }

    let op = match op_str.as_str() {
        "=" => AttributeMatchOp::Exact(val),
        "^=" => AttributeMatchOp::Prefix(val),
        "$=" => AttributeMatchOp::Suffix(val),
        "*=" => AttributeMatchOp::Substring(val),
        "~=" => AttributeMatchOp::Includes(val),
        "|=" => AttributeMatchOp::DashMatch(val),
        _ => return Err(format!("Unsupported attribute match operator '{}'", op_str)),
    };

    Ok(AttributeSelector { name, op })
}

fn parse_ident<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) -> String {
    let mut s = String::new();
    while let Some(&c) = chars.peek() {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            s.push(chars.next().unwrap());
        } else {
            break;
        }
    }
    s
}
