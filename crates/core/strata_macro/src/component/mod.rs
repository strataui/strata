//! Implementation of the `#[component]` attribute macro.
//!
//! Generates a companion builder struct in the type namespace to power named JSX props
//! with defaults, generics, `Option<String>` ergonomic setters, `{..props}` spread merging,
//! reconciliation keys, and children, while wrapping the component body in a
//! `strata_dom::ComponentScopeGuard` so React-style hooks persist per component instance.

mod codegen;
mod parse;
mod type_match;
mod types;

use crate::cursor::TokenCursor;
use proc_macro::{Delimiter, Group, TokenStream, TokenTree};

pub fn expand_component(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let mut cursor = TokenCursor::new(item.clone());

    // 1. Consume leading outer attributes (e.g. `#[allow(...)]`, `#[doc = "..."]`), preserving spans
    let mut outer_attr_tokens: Vec<TokenTree> = Vec::new();
    while cursor.peek_punct('#') {
        let hash = cursor.next().unwrap();
        outer_attr_tokens.push(hash);
        if let Some(g) = cursor.consume_group(Delimiter::Bracket) {
            outer_attr_tokens.push(TokenTree::Group(g));
        }
    }

    // 2. Consume visibility (e.g. `pub` or `pub(crate)`), preserving spans
    let mut vis = String::new();
    let mut vis_tokens: Vec<TokenTree> = Vec::new();
    if cursor.peek_ident().as_deref() == Some("pub") {
        vis.push_str("pub");
        if let Some(pub_tok) = cursor.next() {
            vis_tokens.push(pub_tok);
        }
        if cursor.peek_group(Delimiter::Parenthesis).is_some() {
            let g = cursor.consume_group(Delimiter::Parenthesis).unwrap();
            vis.push_str(&format!("({})", g.stream()));
            vis_tokens.push(TokenTree::Group(g));
        }
        vis.push(' ');
    }

    // 3. Must see `fn`
    if cursor.peek_ident().as_deref() != Some("fn") {
        return item;
    }
    let fn_kw_tok = cursor.next().unwrap(); // consume `fn`

    // 4. Function name (preserve original Ident span)
    let fn_name_tok = match cursor.next() {
        Some(tok @ TokenTree::Ident(_)) => tok,
        _ => return item,
    };
    let fn_name = fn_name_tok.to_string();

    // 5. Consume optional generics e.g. `<'a, T: Clone + 'static, const N: usize>`
    let (parsed_generics, generics_tokens) = parse::parse_optional_fn_generics(&mut cursor);

    // 6. Parameter list group `(...)`
    let params_group = match cursor.consume_group(Delimiter::Parenthesis) {
        Some(g) => g,
        None => return item,
    };

    let params = parse::parse_component_params(params_group.stream());

    // 7. Return type + optional `where` clause up to body `{ ... }`
    let mut pre_body_tokens: Vec<TokenTree> = Vec::new();
    while !cursor.is_eof() && cursor.peek_group(Delimiter::Brace).is_none() {
        if let Some(tok) = cursor.next() {
            pre_body_tokens.push(tok);
        }
    }
    let body_group = match cursor.consume_group(Delimiter::Brace) {
        Some(g) => g,
        None => return item,
    };

    let (_ret_part, where_clause) = parse::split_ret_and_where(&pre_body_tokens);

    let Some(mut fn_rebuilt_stream) = rebuild_component_fn(
        outer_attr_tokens,
        vis_tokens,
        fn_kw_tok,
        fn_name_tok,
        &fn_name,
        generics_tokens,
        &params_group,
        &params,
        pre_body_tokens,
        body_group,
    ) else {
        return item;
    };

    let Some(companion_stream) = codegen::generate_companion_builder(
        &fn_name,
        &vis,
        &parsed_generics,
        &params,
        &where_clause,
    ) else {
        return item;
    };

    fn_rebuilt_stream.extend(companion_stream);
    fn_rebuilt_stream
}

/// Reconstructs the function directly from original TokenTrees so every span in the
/// signature, parameter types, return type, where clause, and function body is preserved.
#[allow(clippy::too_many_arguments)]
fn rebuild_component_fn(
    outer_attr_tokens: Vec<TokenTree>,
    vis_tokens: Vec<TokenTree>,
    fn_kw_tok: TokenTree,
    fn_name_tok: TokenTree,
    fn_name: &str,
    generics_tokens: Vec<TokenTree>,
    params_group: &Group,
    params: &[types::ParamInfo],
    pre_body_tokens: Vec<TokenTree>,
    body_group: Group,
) -> Option<TokenStream> {
    let mut clean_params_stream = TokenStream::new();
    for (idx, param) in params.iter().enumerate() {
        clean_params_stream.extend(param.clean_param_tokens.iter().cloned());
        if idx + 1 < params.len()
            && !matches!(
                param.clean_param_tokens.last(),
                Some(TokenTree::Punct(p)) if p.as_char() == ','
            )
        {
            clean_params_stream.extend(std::iter::once(TokenTree::Punct(proc_macro::Punct::new(
                ',',
                proc_macro::Spacing::Alone,
            ))));
        }
    }
    let mut rebuilt_params_group = Group::new(Delimiter::Parenthesis, clean_params_stream);
    rebuilt_params_group.set_span(params_group.span());

    let (inner_attr_tokens, body_rest_tokens) =
        parse::split_leading_inner_attrs(body_group.stream());
    let guard_code = format!(
        "let __strata_component_scope_guard = strata_dom::ComponentScopeGuard::enter(concat!(module_path!(), \"::\", stringify!({fn_name})));",
        fn_name = fn_name
    );
    let guard_stream: TokenStream = guard_code.parse().ok()?;

    let mut rebuilt_body_stream = TokenStream::new();
    rebuilt_body_stream.extend(inner_attr_tokens);
    rebuilt_body_stream.extend(guard_stream);
    rebuilt_body_stream.extend(body_rest_tokens);
    let mut rebuilt_body_group = Group::new(Delimiter::Brace, rebuilt_body_stream);
    rebuilt_body_group.set_span(body_group.span());

    let allow_component_lints: TokenStream =
        "#[allow(non_snake_case, clippy::too_many_arguments, clippy::type_complexity)]"
            .parse()
            .unwrap();
    let mut fn_rebuilt_stream = TokenStream::new();
    fn_rebuilt_stream.extend(allow_component_lints);
    fn_rebuilt_stream.extend(outer_attr_tokens);
    fn_rebuilt_stream.extend(vis_tokens);
    fn_rebuilt_stream.extend(std::iter::once(fn_kw_tok));
    fn_rebuilt_stream.extend(std::iter::once(fn_name_tok));
    fn_rebuilt_stream.extend(generics_tokens);
    fn_rebuilt_stream.extend(std::iter::once(TokenTree::Group(rebuilt_params_group)));
    fn_rebuilt_stream.extend(pre_body_tokens);
    fn_rebuilt_stream.extend(std::iter::once(TokenTree::Group(rebuilt_body_group)));
    Some(fn_rebuilt_stream)
}
