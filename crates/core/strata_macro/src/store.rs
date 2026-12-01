//! Hand-written zero-dependency implementation of the #[derive(Store)] macro.
//!
//! Generates a companion `<StructName>Store` struct where each field is an independent
//! atomic `Signal<FieldType>`, with batch transaction and rollback support.

use crate::cursor::TokenCursor;
use proc_macro::{Delimiter, TokenStream};

struct FieldInfo {
    vis: String,
    name: String,
    ty: String,
}

pub fn expand_derive_store(input: TokenStream) -> TokenStream {
    let mut cursor = TokenCursor::new(input.clone());

    // 1. Skip outer attributes (e.g. `#[derive(...)]`, `#[doc = "..."]`)
    while cursor.peek_punct('#') {
        cursor.next(); // consume '#'
        if cursor.peek_group(Delimiter::Bracket).is_some() {
            cursor.consume_group(Delimiter::Bracket);
        }
    }

    // 2. Consume visibility (e.g. `pub` or `pub(crate)`)
    let mut vis = String::new();
    if cursor.peek_ident().as_deref() == Some("pub") {
        vis.push_str("pub");
        cursor.consume_ident();
        if cursor.peek_group(Delimiter::Parenthesis).is_some() {
            let g = cursor.consume_group(Delimiter::Parenthesis).unwrap();
            vis.push_str(&format!("({})", g.stream()));
        }
        vis.push(' ');
    }

    // 3. Must be `struct`
    if cursor.peek_ident().as_deref() != Some("struct") {
        panic!("#[derive(Store)] can only be applied to named structs");
    }
    cursor.consume_ident(); // consume `struct`

    // 4. Struct Name
    let struct_name = match cursor.consume_ident() {
        Some(name) => name,
        None => panic!("Expected struct name in #[derive(Store)]"),
    };

    // 5. Consume optional generics (`<...>`) and split into declaration, impl, and type-arg forms.
    let mut raw_generic_tokens = Vec::new();
    if cursor.consume_punct('<') {
        let mut depth = 1usize;
        while !cursor.is_eof() && depth > 0 {
            if cursor.peek_punct('<') {
                depth += 1;
            } else if cursor.peek_punct('>') {
                depth -= 1;
                if depth == 0 {
                    cursor.next();
                    break;
                }
            }
            if let Some(t) = cursor.next() {
                raw_generic_tokens.push(t);
            }
        }
    }
    let parsed_generics = split_generics(&raw_generic_tokens);

    // 5b. Consume optional `where ...` clause prior to `{ ... }`.
    let mut where_tokens = Vec::new();
    if cursor.peek_ident().as_deref() == Some("where") {
        cursor.consume_ident();
        while !cursor.is_eof() && cursor.peek_group(Delimiter::Brace).is_none() {
            if let Some(t) = cursor.next() {
                where_tokens.push(t);
            }
        }
    }
    let where_preds = format_token_slice(&where_tokens);
    let where_clause = if where_preds.is_empty() {
        String::new()
    } else {
        format!(" where {}", where_preds)
    };
    let default_where_clause = if where_preds.is_empty() {
        format!(
            " where {}{}: Default",
            struct_name, parsed_generics.ty_generics
        )
    } else {
        format!(
            " where {}{}: Default, {}",
            struct_name, parsed_generics.ty_generics, where_preds
        )
    };

    // 6. Look for fields enclosed in `{ ... }`
    let body_group = match cursor.consume_group(Delimiter::Brace) {
        Some(g) => g,
        None => panic!("#[derive(Store)] only supports structs with named fields {{ ... }}"),
    };

    // 7. Parse fields from body
    let mut field_cursor = TokenCursor::new(body_group.stream());
    let mut fields = Vec::new();

    while !field_cursor.is_eof() {
        // Skip field attributes
        while field_cursor.peek_punct('#') {
            field_cursor.next();
            if field_cursor.peek_group(Delimiter::Bracket).is_some() {
                field_cursor.consume_group(Delimiter::Bracket);
            }
        }

        if field_cursor.is_eof() {
            break;
        }

        // Field visibility
        let mut f_vis = String::new();
        if field_cursor.peek_ident().as_deref() == Some("pub") {
            f_vis.push_str("pub");
            field_cursor.consume_ident();
            if field_cursor.peek_group(Delimiter::Parenthesis).is_some() {
                let g = field_cursor.consume_group(Delimiter::Parenthesis).unwrap();
                f_vis.push_str(&format!("({})", g.stream()));
            }
            f_vis.push(' ');
        }

        // Field name
        let f_name = match field_cursor.consume_ident() {
            Some(name) => name,
            None => break,
        };

        // Expect `:`
        if !field_cursor.consume_punct(':') {
            panic!(
                "Expected ':' after field name '{}' in struct '{}'",
                f_name, struct_name
            );
        }

        // Field type tokens until `,` or EOF
        let mut ty_tokens = Vec::new();
        let mut depth = 0usize;
        while !field_cursor.is_eof() {
            if depth == 0 && field_cursor.peek_punct(',') {
                field_cursor.consume_punct(',');
                break;
            }

            if field_cursor.peek_punct('<') {
                depth += 1;
            } else if field_cursor.peek_punct('>') && depth > 0 {
                depth -= 1;
            }

            if let Some(tt) = field_cursor.next() {
                ty_tokens.push(tt);
            }
        }

        let f_ty = format_token_slice(&ty_tokens);
        if !f_name.is_empty() && !f_ty.is_empty() {
            fields.push(FieldInfo {
                vis: f_vis,
                name: f_name,
                ty: f_ty,
            });
        }
    }

    // 8. Generate companion `<StructName>Store`
    let store_name = format!("{}Store", struct_name);
    let decl_generics = &parsed_generics.decl_generics;
    let impl_generics = &parsed_generics.impl_generics;
    let ty_generics = &parsed_generics.ty_generics;

    let mut store_fields = String::new();
    let mut clone_fields = String::new();
    let mut new_fields = String::new();
    let mut get_fields = String::new();
    let mut set_fields = String::new();
    let mut snapshot_fields = String::new();
    let mut restore_fields = String::new();

    for f in &fields {
        let field_vis = if f.vis.is_empty() {
            "pub ".to_string()
        } else {
            f.vis.clone()
        };
        store_fields.push_str(&format!(
            "    {}{}: strata_dom::Signal<{}>,\n",
            field_vis, f.name, f.ty
        ));
        clone_fields.push_str(&format!(
            "            {}: self.{}.clone(),\n",
            f.name, f.name
        ));
        new_fields.push_str(&format!(
            "            {}: strata_dom::Signal::new(initial.{}),\n",
            f.name, f.name
        ));
        get_fields.push_str(&format!("            {}: self.{}.get(),\n", f.name, f.name));
        set_fields.push_str(&format!(
            "            self.{}.set(next.{});\n",
            f.name, f.name
        ));
        snapshot_fields.push_str(&format!(
            "            {}: self.{}.untracked_get(),\n",
            f.name, f.name
        ));
        restore_fields.push_str(&format!(
            "            self.{}.set(snapshot.{}.clone());\n",
            f.name, f.name
        ));
    }

    let output = format!(
        r#"
{vis}struct {store_name}{decl_generics}{where_clause} {{
{store_fields}
}}

impl{impl_generics} Clone for {store_name}{ty_generics}{where_clause} {{
    fn clone(&self) -> Self {{
        Self {{
{clone_fields}
        }}
    }}
}}

impl{impl_generics} {store_name}{ty_generics}{where_clause} {{
    pub fn new(initial: {struct_name}{ty_generics}) -> Self {{
        Self {{
{new_fields}
        }}
    }}

    pub fn get(&self) -> {struct_name}{ty_generics} {{
        {struct_name} {{
{get_fields}
        }}
    }}

    pub fn set(&self, next: {struct_name}{ty_generics}) {{
        strata_dom::batch(|| {{
{set_fields}
        }});
    }}

    pub fn batch<R>(&self, f: impl FnOnce(&Self) -> R) -> R {{
        strata_dom::batch(|| f(self))
    }}

    pub fn snapshot(&self) -> {struct_name}{ty_generics} {{
        {struct_name} {{
{snapshot_fields}
        }}
    }}

    pub fn restore(&self, snapshot: &{struct_name}{ty_generics}) {{
        strata_dom::batch(|| {{
{restore_fields}
        }});
    }}
}}

impl{impl_generics} Default for {store_name}{ty_generics}{default_where_clause} {{
    fn default() -> Self {{
        Self::new({struct_name}::default())
    }}
}}

impl{impl_generics} {struct_name}{ty_generics}{where_clause} {{
    pub fn into_store(self) -> {store_name}{ty_generics} {{
        {store_name}::new(self)
    }}
}}
"#
    );

    output.parse().unwrap_or_else(|err| {
        panic!(
            "Failed to parse generated Store tokens: {:?}\nGenerated:\n{}",
            err, output
        )
    })
}

struct SplitGenerics {
    decl_generics: String,
    impl_generics: String,
    ty_generics: String,
}

fn format_token_slice(tokens: &[proc_macro::TokenTree]) -> String {
    let mut out = String::new();
    let mut prev_joint = false;
    for (i, tt) in tokens.iter().enumerate() {
        if i > 0 && !prev_joint {
            out.push(' ');
        }
        out.push_str(&tt.to_string());
        prev_joint = matches!(
            tt,
            proc_macro::TokenTree::Punct(p) if p.spacing() == proc_macro::Spacing::Joint
        );
    }
    out.trim().to_string()
}

fn split_generics(tokens: &[proc_macro::TokenTree]) -> SplitGenerics {
    if tokens.is_empty() {
        return SplitGenerics {
            decl_generics: String::new(),
            impl_generics: String::new(),
            ty_generics: String::new(),
        };
    }

    // Partition into top-level comma-separated generic parameters.
    let mut params: Vec<Vec<proc_macro::TokenTree>> = Vec::new();
    let mut current: Vec<proc_macro::TokenTree> = Vec::new();
    let mut angle_depth = 0usize;
    for tt in tokens {
        match tt {
            proc_macro::TokenTree::Punct(p) if p.as_char() == '<' => {
                angle_depth += 1;
                current.push(tt.clone());
            }
            proc_macro::TokenTree::Punct(p) if p.as_char() == '>' => {
                angle_depth = angle_depth.saturating_sub(1);
                current.push(tt.clone());
            }
            proc_macro::TokenTree::Punct(p) if p.as_char() == ',' && angle_depth == 0 => {
                if !current.is_empty() {
                    params.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(tt.clone()),
        }
    }
    if !current.is_empty() {
        params.push(current);
    }

    let mut decl_parts = Vec::with_capacity(params.len());
    let mut impl_parts = Vec::with_capacity(params.len());
    let mut ty_parts = Vec::with_capacity(params.len());

    for param in &params {
        decl_parts.push(format_token_slice(param));

        // Strip top-level default (`= ...`) for `impl<...>` parameter list.
        let mut impl_end = param.len();
        let mut depth = 0usize;
        for (idx, tt) in param.iter().enumerate() {
            match tt {
                proc_macro::TokenTree::Punct(p) if p.as_char() == '<' => depth += 1,
                proc_macro::TokenTree::Punct(p) if p.as_char() == '>' => {
                    depth = depth.saturating_sub(1)
                }
                proc_macro::TokenTree::Punct(p) if p.as_char() == '=' && depth == 0 => {
                    impl_end = idx;
                    break;
                }
                _ => {}
            }
        }
        impl_parts.push(format_token_slice(&param[..impl_end]));

        // Extract bare argument token (`'a`, `N` from `const N: usize`, or `T` from `T: Bound`).
        let ty_arg = if matches!(param.first(), Some(proc_macro::TokenTree::Ident(id)) if id.to_string() == "const")
        {
            param
                .get(1)
                .map(|t| t.to_string())
                .unwrap_or_default()
        } else if matches!(param.first(), Some(proc_macro::TokenTree::Punct(p)) if p.as_char() == '\'')
        {
            let name = param.get(1).map(|t| t.to_string()).unwrap_or_default();
            format!("'{name}")
        } else {
            param
                .first()
                .map(|t| t.to_string())
                .unwrap_or_default()
        };
        if !ty_arg.is_empty() {
            ty_parts.push(ty_arg);
        }
    }

    SplitGenerics {
        decl_generics: format!("<{}>", decl_parts.join(", ")),
        impl_generics: format!("<{}>", impl_parts.join(", ")),
        ty_generics: format!("<{}>", ty_parts.join(", ")),
    }
}
