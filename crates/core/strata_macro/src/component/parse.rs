use super::type_match::is_option_string_type;
use super::types::{GenericParam, ParamDefault, ParamInfo, ParsedGenerics};
use crate::cursor::TokenCursor;
use proc_macro::{Delimiter, TokenStream, TokenTree};

pub(super) fn parse_optional_fn_generics(
    cursor: &mut TokenCursor,
) -> (ParsedGenerics, Vec<TokenTree>) {
    let mut parsed = ParsedGenerics::default();
    let mut raw_tokens: Vec<TokenTree> = Vec::new();
    if !cursor.peek_punct('<') {
        return (parsed, raw_tokens);
    }
    if let Some(lt) = cursor.next() {
        raw_tokens.push(lt);
    }

    let mut depth = 1usize;
    let mut current: Vec<TokenTree> = Vec::new();
    let mut raw_params: Vec<Vec<TokenTree>> = Vec::new();

    while !cursor.is_eof() && depth > 0 {
        if cursor.peek_punct('<') {
            depth += 1;
            if let Some(tok) = cursor.next() {
                raw_tokens.push(tok.clone());
                current.push(tok);
            }
        } else if cursor.peek_punct('>') {
            depth -= 1;
            if depth == 0 {
                if let Some(tok) = cursor.next() {
                    raw_tokens.push(tok);
                }
                if !current.is_empty() {
                    raw_params.push(std::mem::take(&mut current));
                }
            } else if let Some(tok) = cursor.next() {
                raw_tokens.push(tok.clone());
                current.push(tok);
            }
        } else if cursor.peek_punct(',') && depth == 1 {
            if let Some(tok) = cursor.next() {
                raw_tokens.push(tok);
            }
            if !current.is_empty() {
                raw_params.push(std::mem::take(&mut current));
            }
        } else if let Some(tok) = cursor.next() {
            raw_tokens.push(tok.clone());
            current.push(tok);
        }
    }

    for param_toks in raw_params {
        if param_toks.is_empty() {
            continue;
        }
        let raw = format_token_trees(&param_toks);
        let impl_decl = strip_generic_default(&param_toks);

        // Lifetime parameter: `'a` or `'a: 'b`
        if matches!(&param_toks[0], TokenTree::Punct(p) if p.as_char() == '\'') {
            let ident = if param_toks.len() >= 2 {
                format!("'{}", param_toks[1])
            } else {
                "'_".to_string()
            };
            parsed.lifetimes.push(GenericParam {
                raw,
                impl_decl,
                ident,
            });
            continue;
        }

        // Const parameter: `const N: usize` or `const N: usize = 4`
        if matches!(&param_toks[0], TokenTree::Ident(id) if id.to_string() == "const") {
            let ident = param_toks.get(1).map(|t| t.to_string()).unwrap_or_default();
            parsed.consts.push(GenericParam {
                raw,
                impl_decl,
                ident,
            });
            continue;
        }

        // Type parameter: `T`, `T: Clone + 'static`, `T: Clone = String`
        let ident = param_toks[0].to_string();
        parsed.types.push(GenericParam {
            raw,
            impl_decl,
            ident,
        });
    }

    (parsed, raw_tokens)
}

fn strip_generic_default(tokens: &[TokenTree]) -> String {
    let mut angle_depth = 0usize;
    let mut cut_idx = tokens.len();
    for (i, tok) in tokens.iter().enumerate() {
        if let TokenTree::Punct(p) = tok {
            match p.as_char() {
                '<' => angle_depth += 1,
                '>' => angle_depth = angle_depth.saturating_sub(1),
                '=' if angle_depth == 0 => {
                    cut_idx = i;
                    break;
                }
                _ => {}
            }
        }
    }
    format_token_trees(&tokens[..cut_idx])
}

fn format_token_trees(tokens: &[TokenTree]) -> String {
    let strs: Vec<String> = tokens.iter().map(|t| t.to_string()).collect();
    format_type_tokens(&strs)
}

pub(super) fn split_ret_and_where(tokens: &[TokenTree]) -> (String, String) {
    let mut where_pos = None;
    for (i, tok) in tokens.iter().enumerate() {
        if let TokenTree::Ident(id) = tok {
            if id.to_string() == "where" {
                where_pos = Some(i);
                break;
            }
        }
    }
    match where_pos {
        Some(idx) => {
            let ret: TokenStream = tokens[..idx].iter().cloned().collect();
            let wh: TokenStream = tokens[idx..].iter().cloned().collect();
            (ret.to_string(), wh.to_string())
        }
        None => {
            let ret: TokenStream = tokens.iter().cloned().collect();
            (ret.to_string(), String::new())
        }
    }
}

pub(super) fn split_leading_inner_attrs(stream: TokenStream) -> (Vec<TokenTree>, Vec<TokenTree>) {
    let mut cursor = TokenCursor::new(stream);
    let mut inner = Vec::new();
    while cursor.peek_punct('#') && cursor.peek_punct_at(1, '!') {
        let hash = cursor.next().unwrap();
        let bang = cursor.next().unwrap();
        inner.push(hash);
        inner.push(bang);
        if let Some(g) = cursor.consume_group(Delimiter::Bracket) {
            inner.push(TokenTree::Group(g));
        }
    }
    let mut rest = Vec::new();
    while let Some(tok) = cursor.next() {
        rest.push(tok);
    }
    (inner, rest)
}

fn parse_prop_attr_default(group_stream: TokenStream) -> ParamDefault {
    let mut cursor = TokenCursor::new(group_stream);
    while !cursor.is_eof() {
        let Some(key) = cursor.consume_ident() else {
            cursor.next();
            continue;
        };
        if key == "default" {
            if cursor.consume_punct('=') {
                let mut expr_toks = TokenStream::new();
                let mut angle_depth = 0usize;
                while !cursor.is_eof() {
                    if cursor.peek_punct('<') {
                        angle_depth += 1;
                    } else if cursor.peek_punct('>') && angle_depth > 0 {
                        angle_depth -= 1;
                    } else if cursor.peek_punct(',') && angle_depth == 0 {
                        cursor.next();
                        break;
                    }
                    if let Some(tok) = cursor.next() {
                        expr_toks.extend(std::iter::once(tok));
                    }
                }
                let expr_str = expr_toks.to_string().trim().to_string();
                if !expr_str.is_empty() {
                    return ParamDefault::Expr {
                        text: expr_str,
                        tokens: expr_toks,
                    };
                }
                return ParamDefault::TraitDefault;
            }
            return ParamDefault::TraitDefault;
        } else if key == "optional" {
            return ParamDefault::TraitDefault;
        } else if key == "into" {
            let _ = cursor.consume_punct(',');
        } else {
            // Skip unknown `#[prop(...)]` item up to next comma
            while !cursor.is_eof() && !cursor.consume_punct(',') {
                cursor.next();
            }
        }
    }
    ParamDefault::None
}

pub(super) fn parse_component_params(stream: TokenStream) -> Vec<ParamInfo> {
    let mut cursor = TokenCursor::new(stream);
    let mut params = Vec::new();

    while !cursor.is_eof() {
        // Consume leading parameter attributes (`#[prop(...)]` is extracted & stripped;
        // other attributes like `#[allow(...)]` are preserved with original spans).
        let mut clean_param_tokens: Vec<TokenTree> = Vec::new();
        let mut param_default = ParamDefault::None;

        while cursor.peek_punct('#') {
            let hash_tok = cursor.next().unwrap();
            if let Some(g) = cursor.consume_group(Delimiter::Bracket) {
                let mut attr_cursor = TokenCursor::new(g.stream());
                if attr_cursor.peek_ident().as_deref() == Some("prop") {
                    attr_cursor.consume_ident();
                    if let Some(inner) = attr_cursor.consume_group(Delimiter::Parenthesis) {
                        let parsed = parse_prop_attr_default(inner.stream());
                        if !matches!(parsed, ParamDefault::None) {
                            param_default = parsed;
                        }
                    }
                } else {
                    clean_param_tokens.push(hash_tok);
                    clean_param_tokens.push(TokenTree::Group(g));
                }
            }
        }

        // Optional leading `mut`
        if cursor.peek_ident().as_deref() == Some("mut") {
            if let Some(mut_tok) = cursor.next() {
                clean_param_tokens.push(mut_tok);
            }
        }

        let name_tok = match cursor.next() {
            Some(tok @ TokenTree::Ident(_)) => tok,
            _ => break,
        };
        let name = name_tok.to_string();
        clean_param_tokens.push(name_tok);

        if !cursor.peek_punct(':') {
            break;
        }
        if let Some(colon_tok) = cursor.next() {
            clean_param_tokens.push(colon_tok);
        }

        // Collect type tokens until comma `,` at top level
        let mut ty_tokens = Vec::new();
        let mut angle_depth = 0;

        while !cursor.is_eof() {
            if cursor.peek_punct('<') {
                angle_depth += 1;
            } else if cursor.peek_punct('>') && angle_depth > 0 {
                angle_depth -= 1;
            } else if cursor.peek_punct(',') && angle_depth == 0 {
                if let Some(comma_tok) = cursor.next() {
                    clean_param_tokens.push(comma_tok);
                }
                break;
            }

            if let Some(tok) = cursor.next() {
                ty_tokens.push(tok.to_string());
                clean_param_tokens.push(tok);
            }
        }

        let ty_str = format_type_tokens(&ty_tokens);
        let ty_trimmed = ty_str.trim();
        let is_option = ty_trimmed.starts_with("Option <")
            || ty_trimmed.starts_with("Option<")
            || ty_trimmed.starts_with("std :: option :: Option")
            || ty_trimmed.starts_with("std::option::Option")
            || ty_trimmed.starts_with("core :: option :: Option")
            || ty_trimmed.starts_with("core::option::Option");
        let is_option_string = is_option && is_option_string_type(ty_trimmed);

        params.push(ParamInfo {
            name,
            ty: ty_str,
            is_option,
            is_option_string,
            default: param_default,
            clean_param_tokens,
        });
    }

    params
}

fn format_type_tokens(tokens: &[String]) -> String {
    let mut out = String::new();
    let mut prev_was_quote = false;

    for tok in tokens {
        if prev_was_quote {
            out.push_str(tok);
            prev_was_quote = false;
        } else if tok == "'" {
            if !out.is_empty() && !out.ends_with('&') && !out.ends_with('<') {
                out.push(' ');
            }
            out.push('\'');
            prev_was_quote = true;
        } else if tok == ":" {
            out.push(':');
        } else {
            if !out.is_empty()
                && !out.ends_with('<')
                && !out.ends_with('&')
                && !out.ends_with(':')
                && tok != ">"
                && tok != ","
            {
                out.push(' ');
            }
            out.push_str(tok);
        }
    }

    out
}
