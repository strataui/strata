//! CSS stylesheet, rule block, `@keyframes`, and declaration list parsing.

use crate::selector::Selector;
use crate::types::TransitionEasing;

/// Single CSS property declaration (e.g. `background-color: #000 !important;`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub property: String,
    pub value: String,
    pub important: bool,
}

/// CSS style rule associating a list of selectors with a declaration block and optional layer order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleRule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    pub layer_order: Option<u32>,
}

/// A single parsed stop inside a CSS `@keyframes` block.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeStopRule {
    /// Normalized offset along the animation timeline in [0.0, 1.0].
    pub offset: f32,
    /// Property declarations defined at this stop.
    pub declarations: Vec<Declaration>,
    /// Optional segment timing function specified via `animation-timing-function`.
    pub timing_function: Option<TransitionEasing>,
}

/// A complete parsed CSS `@keyframes` animation rule.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeRule {
    pub name: String,
    pub stops: Vec<KeyframeStopRule>,
}

/// A style rule inside a `@starting-style` at-rule block (W3C CSS Transitions Level 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartingStyleRule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
}

/// Parsed CSS stylesheet containing ordered style rules, keyframe rules, starting-style rules, and registered properties.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct StyleSheet {
    pub rules: Vec<StyleRule>,
    pub keyframes: Vec<KeyframeRule>,
    pub starting_styles: Vec<StartingStyleRule>,
    pub registered_properties: Vec<crate::properties::RegisteredProperty>,
}

impl StyleSheet {
    /// Parses a complete CSS stylesheet string using default media context.
    pub fn parse(css: &str) -> Result<Self, String> {
        Self::parse_with_context(css, &crate::media::MediaContext::default())
    }

    /// Parses a complete CSS stylesheet string evaluating media queries against a specific device context.
    pub fn parse_with_context(
        css: &str,
        context: &crate::media::MediaContext,
    ) -> Result<Self, String> {
        let stripped = strip_css_comments(css);
        let mut rules = Vec::new();
        let mut keyframes = Vec::new();
        let mut starting_styles = Vec::new();
        let mut registered_properties = Vec::new();
        let mut layer_names: Vec<String> = Vec::new();
        let mut chars = stripped.chars().peekable();

        loop {
            skip_whitespace(&mut chars);
            if chars.peek().is_none() {
                break;
            }

            let (selector_buf, found_brace) = read_rule_header(&mut chars);
            if !found_brace {
                // Semicolon-terminated at-rule (like @layer base, components; or @charset "UTF-8";)
                let trimmed_stmt = selector_buf.trim();
                if let Some(layer_names_str) = trimmed_stmt.strip_prefix("@layer") {
                    for name in layer_names_str.split(',') {
                        let name = name.trim();
                        if !name.is_empty() && !layer_names.contains(&name.to_string()) {
                            layer_names.push(name.to_string());
                        }
                    }
                }
                continue;
            }

            let decl_buf = read_braced_block(&mut chars);
            let trimmed_sel = selector_buf.trim();

            // Evaluate @media queries
            if let Some(media_query_str) = trimmed_sel.strip_prefix("@media") {
                if let Ok(mql) = crate::media::MediaQueryList::parse(media_query_str) {
                    if mql.matches(context) {
                        // Recursively parse inner rules in the matching media query block
                        if let Ok(inner_sheet) = Self::parse_with_context(&decl_buf, context) {
                            extend_stylesheet_parts(
                                &mut rules,
                                &mut keyframes,
                                &mut starting_styles,
                                &mut registered_properties,
                                inner_sheet,
                            );
                        }
                    }
                }
                continue;
            }

            // Evaluate @layer
            if trimmed_sel.starts_with("@layer") {
                let layer_name = trimmed_sel.trim_start_matches("@layer").trim();
                let layer_id = if layer_name.is_empty() {
                    let id = layer_names.len() as u32;
                    layer_names.push(format!("__anon_{}", id));
                    id
                } else if let Some(idx) = layer_names.iter().position(|n| n == layer_name) {
                    idx as u32
                } else {
                    let id = layer_names.len() as u32;
                    layer_names.push(layer_name.to_string());
                    id
                };

                if let Ok(inner_sheet) = Self::parse_with_context(&decl_buf, context) {
                    for mut r in inner_sheet.rules {
                        if r.layer_order.is_none() {
                            r.layer_order = Some(layer_id);
                        }
                        rules.push(r);
                    }
                    keyframes.extend(inner_sheet.keyframes);
                    starting_styles.extend(inner_sheet.starting_styles);
                    registered_properties.extend(inner_sheet.registered_properties);
                }
                continue;
            }

            // Evaluate @container
            if trimmed_sel.starts_with("@container") {
                let query_str = trimmed_sel.trim_start_matches("@container").trim();
                if evaluate_container_query(query_str, context) {
                    if let Ok(inner_sheet) = Self::parse_with_context(&decl_buf, context) {
                        extend_stylesheet_parts(
                            &mut rules,
                            &mut keyframes,
                            &mut starting_styles,
                            &mut registered_properties,
                            inner_sheet,
                        );
                    }
                }
                continue;
            }

            // Evaluate @supports
            if trimmed_sel.starts_with("@supports") {
                if let Ok(inner_sheet) = Self::parse_with_context(&decl_buf, context) {
                    extend_stylesheet_parts(
                        &mut rules,
                        &mut keyframes,
                        &mut starting_styles,
                        &mut registered_properties,
                        inner_sheet,
                    );
                }
                continue;
            }

            // Evaluate @starting-style
            if trimmed_sel == "@starting-style" || trimmed_sel.starts_with("@starting-style") {
                if let Ok(inner_sheet) = Self::parse_with_context(&decl_buf, context) {
                    for r in inner_sheet.rules {
                        starting_styles.push(StartingStyleRule {
                            selectors: r.selectors,
                            declarations: r.declarations,
                        });
                    }
                    starting_styles.extend(inner_sheet.starting_styles);
                    keyframes.extend(inner_sheet.keyframes);
                    registered_properties.extend(inner_sheet.registered_properties);
                }
                continue;
            }

            // Evaluate @property --name
            if let Some(prop_name) = trimmed_sel.strip_prefix("@property") {
                let prop_name = prop_name.trim();
                if !prop_name.is_empty() {
                    let reg_prop =
                        crate::properties::parse_property_rule_body(prop_name, &decl_buf);
                    registered_properties.push(reg_prop);
                }
                continue;
            }

            // Evaluate @keyframes / @-webkit-keyframes
            if let Some(name) = trimmed_sel
                .strip_prefix("@keyframes")
                .or_else(|| trimmed_sel.strip_prefix("@-webkit-keyframes"))
            {
                let name = name.trim();
                if !name.is_empty() {
                    let kf_rule = parse_keyframe_rule_body(name, &decl_buf);
                    keyframes.push(kf_rule);
                }
                continue;
            }

            // Skip other unhandled at-rules (e.g. @font-face, @charset) in general cascade rules
            if trimmed_sel.starts_with('@') {
                continue;
            }

            // Parse comma-separated selectors respecting parentheses, brackets, and quotes
            let mut selectors = Vec::new();
            for sel_str in split_selector_list(&selector_buf) {
                let trimmed = sel_str.trim();
                if !trimmed.is_empty() {
                    if let Ok(sel) = Selector::parse(trimmed) {
                        selectors.push(sel);
                    }
                }
            }

            if selectors.is_empty() {
                continue;
            }

            let final_decl_buf =
                extract_nested_starting_style(&selectors, decl_buf, &mut starting_styles);

            // Parse declaration block
            let declarations = parse_declarations(&final_decl_buf);
            rules.push(StyleRule {
                selectors,
                declarations,
                layer_order: None,
            });
        }

        Ok(Self {
            rules,
            keyframes,
            starting_styles,
            registered_properties,
        })
    }
}

fn read_rule_header<I: Iterator<Item = char>>(
    chars: &mut std::iter::Peekable<I>,
) -> (String, bool) {
    let mut selector_buf = String::new();
    let mut found_brace = false;
    let mut in_quotes: Option<char> = None;

    for c in chars.by_ref() {
        if let Some(q) = in_quotes {
            if c == q {
                in_quotes = None;
            }
            selector_buf.push(c);
        } else if c == '"' || c == '\'' {
            in_quotes = Some(c);
            selector_buf.push(c);
        } else if c == '{' {
            found_brace = true;
            break;
        } else if c == ';' {
            // Semicolon-terminated statement outside braces (e.g. @charset, @import, stray ;)
            break;
        } else {
            selector_buf.push(c);
        }
    }

    (selector_buf, found_brace)
}

fn read_braced_block<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) -> String {
    let mut decl_buf = String::new();
    let mut depth = 1;
    let mut in_decl_quotes: Option<char> = None;

    for c in chars.by_ref() {
        if let Some(q) = in_decl_quotes {
            if c == q {
                in_decl_quotes = None;
            }
            decl_buf.push(c);
        } else if c == '"' || c == '\'' {
            in_decl_quotes = Some(c);
            decl_buf.push(c);
        } else if c == '{' {
            depth += 1;
            decl_buf.push(c);
        } else if c == '}' {
            depth -= 1;
            if depth == 0 {
                break;
            }
            decl_buf.push(c);
        } else {
            decl_buf.push(c);
        }
    }

    decl_buf
}

fn extend_stylesheet_parts(
    rules: &mut Vec<StyleRule>,
    keyframes: &mut Vec<KeyframeRule>,
    starting_styles: &mut Vec<StartingStyleRule>,
    registered_properties: &mut Vec<crate::properties::RegisteredProperty>,
    inner_sheet: StyleSheet,
) {
    rules.extend(inner_sheet.rules);
    keyframes.extend(inner_sheet.keyframes);
    starting_styles.extend(inner_sheet.starting_styles);
    registered_properties.extend(inner_sheet.registered_properties);
}

fn extract_nested_starting_style(
    selectors: &[Selector],
    mut decl_buf: String,
    starting_styles: &mut Vec<StartingStyleRule>,
) -> String {
    if let Some(start_pos) = decl_buf.find("@starting-style") {
        if let Some(brace_pos) = decl_buf[start_pos..].find('{') {
            let abs_brace = start_pos + brace_pos;
            let mut depth = 1;
            let mut end_pos = abs_brace + 1;
            for (i, ch) in decl_buf[abs_brace + 1..].char_indices() {
                if ch == '{' {
                    depth += 1;
                } else if ch == '}' {
                    depth -= 1;
                    if depth == 0 {
                        end_pos = abs_brace + 1 + i;
                        break;
                    }
                }
            }
            let inner_starting = &decl_buf[abs_brace + 1..end_pos];
            let nested_decls = parse_declarations(inner_starting);
            if !nested_decls.is_empty() && !selectors.is_empty() {
                starting_styles.push(StartingStyleRule {
                    selectors: selectors.to_vec(),
                    declarations: nested_decls,
                });
            }
            let mut stripped_body = String::new();
            stripped_body.push_str(&decl_buf[..start_pos]);
            if end_pos + 1 < decl_buf.len() {
                stripped_body.push_str(&decl_buf[end_pos + 1..]);
            }
            decl_buf = stripped_body;
        }
    }
    decl_buf
}

/// Parses a declaration block body into a list of `Declaration`s.
pub fn parse_declarations(block: &str) -> Vec<Declaration> {
    let mut declarations = Vec::new();

    for stmt in block.split(';') {
        let trimmed = stmt.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some((prop, val)) = trimmed.split_once(':') {
            let property = prop.trim().to_ascii_lowercase();
            let mut val_str = val.trim();
            let mut important = false;

            if let Some(stripped) = val_str.strip_suffix("!important") {
                important = true;
                val_str = stripped.trim();
            } else if val_str.to_ascii_lowercase().ends_with("!important") {
                important = true;
                let len = val_str.len();
                val_str = val_str[..len - 10].trim();
            }

            declarations.push(Declaration {
                property,
                value: val_str.to_string(),
                important,
            });
        }
    }

    declarations
}

/// Parses a keyframe offset identifier (e.g. `from`, `to`, `0%`, `50%`, `100%`) into a normalized float in `[0.0, 1.0]`.
pub fn parse_keyframe_stop_offset(s: &str) -> Option<f32> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("from") {
        Some(0.0)
    } else if s.eq_ignore_ascii_case("to") {
        Some(1.0)
    } else if let Some(pct) = s.strip_suffix('%') {
        pct.trim()
            .parse::<f32>()
            .map(|p| (p / 100.0).clamp(0.0, 1.0))
            .ok()
    } else if let Ok(p) = s.parse::<f32>() {
        Some((p / 100.0).clamp(0.0, 1.0))
    } else {
        None
    }
}

/// Parses the declaration body of a `@keyframes` block into an ordered list of `KeyframeStopRule`s.
pub fn parse_keyframe_rule_body(name: &str, body: &str) -> KeyframeRule {
    let mut stops = Vec::new();
    let mut chars = body.chars().peekable();

    loop {
        skip_whitespace(&mut chars);
        if chars.peek().is_none() {
            break;
        }

        // Read stop offsets header (e.g. "0%, 100%" or "from") up to '{'
        let mut offset_buf = String::new();
        let mut found_brace = false;
        for c in chars.by_ref() {
            if c == '{' {
                found_brace = true;
                break;
            }
            offset_buf.push(c);
        }
        if !found_brace {
            break;
        }

        // Read stop body up to matching '}'
        let mut stop_body = String::new();
        let mut depth = 1;
        for c in chars.by_ref() {
            if c == '{' {
                depth += 1;
                stop_body.push(c);
            } else if c == '}' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                stop_body.push(c);
            } else {
                stop_body.push(c);
            }
        }

        let decls = parse_declarations(&stop_body);
        let timing_function = decls
            .iter()
            .find(|d| d.property == "animation-timing-function")
            .and_then(|d| TransitionEasing::parse(&d.value));

        // Parse comma-separated offsets (e.g. "0%, 100%")
        for off_str in offset_buf.split(',') {
            if let Some(offset) = parse_keyframe_stop_offset(off_str) {
                stops.push(KeyframeStopRule {
                    offset,
                    declarations: decls.clone(),
                    timing_function,
                });
            }
        }
    }

    stops.sort_by(|a, b| {
        a.offset
            .partial_cmp(&b.offset)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    KeyframeRule {
        name: name.to_string(),
        stops,
    }
}

/// Strips all `/* ... */` comment blocks from a CSS string.
fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut chars = css.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'*') {
            chars.next(); // consume '*'
            while let Some(inner) = chars.next() {
                if inner == '*' && chars.peek() == Some(&'/') {
                    chars.next(); // consume '/'
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }

    out
}


pub(super) fn skip_whitespace<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) {
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else {
            break;
        }
    }
}

/// Splits a comma-separated CSS selector list while respecting parentheses, brackets, and quotes.
pub fn split_selector_list(input: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut in_single_quote = false;
    let mut in_double_quote = false;
    let mut prev_idx = 0;

    for (idx, ch) in input.char_indices() {
        match ch {
            '\'' if !in_double_quote => in_single_quote = !in_single_quote,
            '"' if !in_single_quote => in_double_quote = !in_double_quote,
            '(' if !in_single_quote && !in_double_quote => paren_depth += 1,
            ')' if !in_single_quote && !in_double_quote => {
                paren_depth = paren_depth.saturating_sub(1);
            }
            '[' if !in_single_quote && !in_double_quote => bracket_depth += 1,
            ']' if !in_single_quote && !in_double_quote => {
                bracket_depth = bracket_depth.saturating_sub(1);
            }
            ',' if !in_single_quote
                && !in_double_quote
                && paren_depth == 0
                && bracket_depth == 0 =>
            {
                result.push(&input[prev_idx..idx]);
                prev_idx = idx + 1;
            }
            _ => {}
        }
    }
    if prev_idx < input.len() {
        result.push(&input[prev_idx..]);
    }
    result
}

/// Evaluates a `@container` query condition against the active media and container context.
fn evaluate_container_query(query_str: &str, context: &crate::media::MediaContext) -> bool {
    let container_w = context.container_width.unwrap_or(context.viewport_width);
    let container_h = context.container_height.unwrap_or(context.viewport_height);

    let parts: Vec<&str> = query_str
        .split(" and ")
        .flat_map(|p| p.split(" AND "))
        .map(|s| s.trim())
        .collect();

    for part in parts {
        let trimmed = part.trim();
        if trimmed.starts_with('(') && trimmed.ends_with(')') {
            let inner = trimmed[1..trimmed.len() - 1].trim();
            if let Some((feat, val)) = inner.split_once(':') {
                let feat = feat.trim().to_ascii_lowercase();
                let val_str = val.trim();
                let px = if let Some(px_str) = val_str.strip_suffix("px") {
                    px_str.trim().parse::<f32>().unwrap_or(0.0)
                } else if let Some(rem_str) = val_str.strip_suffix("rem") {
                    rem_str.trim().parse::<f32>().unwrap_or(0.0) * 16.0
                } else {
                    val_str.parse::<f32>().unwrap_or(0.0)
                };

                match feat.as_str() {
                    "min-width" if container_w < px => return false,
                    "max-width" if container_w > px => return false,
                    "min-height" if container_h < px => return false,
                    "max-height" if container_h > px => return false,
                    "width" if (container_w - px).abs() > 0.5 => return false,
                    "height" if (container_h - px).abs() > 0.5 => return false,
                    _ => {}
                }
            }
        }
    }
    true
}
