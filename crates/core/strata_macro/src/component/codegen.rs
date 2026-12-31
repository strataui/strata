use super::type_match::{
    extract_rc_dyn_fn_bound, is_children_convertible_type, is_class_list,
    is_implicit_default_type, is_numeric_literal, is_numeric_or_bool_primitive, is_plain_string,
    is_unit_fn_bound,
};
use super::types::{ParamDefault, ParamInfo, ParsedGenerics};
use proc_macro::{Group, TokenStream, TokenTree};

struct BuilderCodegen<'a> {
    fn_name: &'a str,
    vis: &'a str,
    parsed_generics: &'a ParsedGenerics,
    impl_generics: String,
    where_clause: &'a str,
    builder_fields: Vec<String>,
    default_inits: Vec<String>,
    spread_merges: Vec<String>,
    builder_setters: Vec<String>,
    callback_traits: Vec<String>,
    build_args: Vec<String>,
    default_expr_streams: Vec<(String, TokenStream)>,
    has_children_param: bool,
    has_key_param: bool,
}

impl<'a> BuilderCodegen<'a> {
    fn new(
        fn_name: &'a str,
        vis: &'a str,
        parsed_generics: &'a ParsedGenerics,
        impl_generics: String,
        where_clause: &'a str,
    ) -> Self {
        Self {
            fn_name,
            vis,
            parsed_generics,
            impl_generics,
            where_clause,
            builder_fields: Vec::new(),
            default_inits: Vec::new(),
            spread_merges: Vec::new(),
            builder_setters: Vec::new(),
            callback_traits: Vec::new(),
            build_args: Vec::new(),
            default_expr_streams: Vec::new(),
            has_children_param: false,
            has_key_param: false,
        }
    }

    fn register_default_expr(&mut self, tokens: &TokenStream) -> String {
        let idx = self.default_expr_streams.len();
        let marker = format!("__STRATA_PROP_DEFAULT_EXPR_{idx}__");
        self.default_expr_streams
            .push((marker.clone(), tokens.clone()));
        marker
    }

    fn emit_param(&mut self, param: &ParamInfo) {
        if param.name == "children" {
            self.has_children_param = true;
        }
        if param.name == "key" {
            self.has_key_param = true;
        }

        self.default_inits.push(format!("{}: None,", param.name));
        self.spread_merges.push(format!(
            "if other.{0}.is_some() {{ self.{0} = other.{0}; }}",
            param.name
        ));

        let rc_fn_bound = extract_rc_dyn_fn_bound(&param.ty, param.is_option);

        if param.name == "onclick" && rc_fn_bound.as_deref().is_some_and(is_unit_fn_bound) {
            self.emit_onclick_param(param);
        } else if let Some(fn_bound) = rc_fn_bound {
            self.emit_callback_param(param, &fn_bound);
        } else if param.is_option_string {
            self.emit_option_string_param(param);
        } else if param.is_option {
            self.emit_option_param(param);
        } else {
            self.emit_regular_param(param);
        }
    }

    fn emit_onclick_param(&mut self, param: &ParamInfo) {
        self.builder_fields
            .push("pub onclick: Option<std::rc::Rc<dyn Fn()>>,".to_string());
        self.builder_setters.push(format!(
            "#[allow(dead_code)]\n    {vis}fn onclick<Args>(mut self, handler: impl strata_dom::EventHandlerMarker<Args> + 'static) -> Self {{\n        self.onclick = Some(std::rc::Rc::new(move || handler.call_handler(strata_dom::Event::default())));\n        self\n    }}\n\n    #[allow(dead_code)]\n    {vis}fn onclick_fn(mut self, handler: impl Fn() + 'static) -> Self {{\n        self.onclick = Some(std::rc::Rc::new(handler));\n        self\n    }}",
            vis = self.vis,
        ));
        let arg = if param.is_option {
            match &param.default {
                ParamDefault::Expr { tokens, .. } => {
                    let expr = self.register_default_expr(tokens);
                    format!("self.onclick.or_else(|| ({expr}).into())")
                }
                ParamDefault::TraitDefault | ParamDefault::None => "self.onclick".to_string(),
            }
        } else {
            match &param.default {
                ParamDefault::Expr { tokens, .. } => {
                    let expr = self.register_default_expr(tokens);
                    format!("self.onclick.unwrap_or_else(|| ({expr}))")
                }
                ParamDefault::TraitDefault | ParamDefault::None => format!(
                    "self.onclick.expect(\"Prop `{}` is required for <{}>\")",
                    param.name, self.fn_name
                ),
            }
        };
        self.build_args.push(arg);
    }

    fn emit_callback_param(&mut self, param: &ParamInfo, fn_bound: &str) {
        let trait_name = format!("__{}_{}_IntoCallback", self.fn_name, param.name);
        let trait_decl_generics = self.parsed_generics.trait_generics_with_marker();
        let args_unit = self.parsed_generics.trait_args_with_marker("()");
        let args_fn = self.parsed_generics.trait_args_with_marker("((),)");
        let args_rc_fn = self.parsed_generics.trait_args_with_marker("(((),),)");
        let args_marker = self.parsed_generics.trait_args_with_marker("__Marker");
        let impl_f_generics = self
            .parsed_generics
            .impl_generics_with_extra_type(&format!("__F: {fn_bound} + 'static"));

        self.callback_traits.push(format!(
            r#"#[doc(hidden)]
#[allow(non_camel_case_types, dead_code)]
{vis}trait {trait_name}{trait_decl_generics} {where_clause} {{
    fn into_callback(self) -> Option<std::rc::Rc<dyn {fn_bound}>>;
}}

impl{impl_generics} {trait_name}{args_unit} for Option<std::rc::Rc<dyn {fn_bound}>> {where_clause} {{
    #[inline]
    fn into_callback(self) -> Option<std::rc::Rc<dyn {fn_bound}>> {{
        self
    }}
}}

impl{impl_generics} {trait_name}{args_unit} for std::rc::Rc<dyn {fn_bound}> {where_clause} {{
    #[inline]
    fn into_callback(self) -> Option<std::rc::Rc<dyn {fn_bound}>> {{
        Some(self)
    }}
}}

impl{impl_f_generics} {trait_name}{args_fn} for __F {where_clause} {{
    #[inline]
    fn into_callback(self) -> Option<std::rc::Rc<dyn {fn_bound}>> {{
        Some(std::rc::Rc::new(self))
    }}
}}

impl{impl_f_generics} {trait_name}{args_rc_fn} for std::rc::Rc<__F> {where_clause} {{
    #[inline]
    fn into_callback(self) -> Option<std::rc::Rc<dyn {fn_bound}>> {{
        let coerced: std::rc::Rc<dyn {fn_bound}> = self;
        Some(coerced)
    }}
}}"#,
            vis = self.vis,
            trait_name = trait_name,
            trait_decl_generics = trait_decl_generics,
            where_clause = self.where_clause,
            impl_generics = self.impl_generics,
            impl_f_generics = impl_f_generics,
            args_unit = args_unit,
            args_fn = args_fn,
            args_rc_fn = args_rc_fn,
            fn_bound = fn_bound,
        ));

        self.builder_fields.push(format!(
            "pub {}: Option<std::rc::Rc<dyn {}>>,",
            param.name, fn_bound
        ));
        self.builder_setters.push(format!(
            "#[allow(dead_code)]\n    {vis}fn {name}<__Marker>(mut self, val: impl {trait_name}{args_marker}) -> Self {{\n        self.{name} = val.into_callback();\n        self\n    }}\n\n    #[allow(dead_code)]\n    {vis}fn {name}_fn(mut self, val: impl {fn_bound} + 'static) -> Self {{\n        self.{name} = Some(std::rc::Rc::new(val));\n        self\n    }}",
            vis = self.vis,
            name = param.name,
            trait_name = trait_name,
            args_marker = args_marker,
            fn_bound = fn_bound,
        ));
        let arg = if param.is_option {
            match &param.default {
                ParamDefault::Expr { tokens, .. } => {
                    let expr = self.register_default_expr(tokens);
                    format!("self.{}.or_else(|| ({expr}).into())", param.name)
                }
                ParamDefault::TraitDefault | ParamDefault::None => {
                    format!("self.{}", param.name)
                }
            }
        } else {
            match &param.default {
                ParamDefault::Expr { tokens, .. } => {
                    let expr = self.register_default_expr(tokens);
                    format!("self.{}.unwrap_or_else(|| ({expr}))", param.name)
                }
                ParamDefault::TraitDefault | ParamDefault::None => format!(
                    "self.{}.expect(\"Prop `{}` is required for <{}>\")",
                    param.name, param.name, self.fn_name
                ),
            }
        };
        self.build_args.push(arg);
    }

    fn emit_option_string_param(&mut self, param: &ParamInfo) {
        self.builder_fields
            .push(format!("pub {}: {},", param.name, param.ty));
        self.builder_setters.push(format!(
            "#[allow(dead_code)]\n    {vis}fn {name}(mut self, val: impl strata_dom::IntoOptionalString) -> Self {{\n        self.{name} = val.into_optional_string();\n        self\n    }}",
            vis = self.vis,
            name = param.name,
        ));
        let arg = match &param.default {
            ParamDefault::Expr { tokens, .. } => {
                let expr = self.register_default_expr(tokens);
                format!(
                    "self.{}.or_else(|| strata_dom::IntoOptionalString::into_optional_string({expr}))",
                    param.name
                )
            }
            ParamDefault::TraitDefault | ParamDefault::None => format!("self.{}", param.name),
        };
        self.build_args.push(arg);
    }

    fn emit_option_param(&mut self, param: &ParamInfo) {
        self.builder_fields
            .push(format!("pub {}: {},", param.name, param.ty));
        if param.name == "children" && is_children_convertible_type(&param.ty) {
            self.builder_setters.push(format!(
                "#[allow(dead_code)]\n    {vis}fn children(mut self, val: impl strata_dom::IntoChildren<{ty}>) -> Self {{\n        self.children = val.into_children();\n        self\n    }}",
                vis = self.vis,
                ty = param.ty,
            ));
        } else {
            self.builder_setters.push(format!(
                "#[allow(dead_code)]\n    {vis}fn {name}(mut self, val: impl Into<{ty}>) -> Self {{\n        self.{name} = val.into();\n        self\n    }}",
                vis = self.vis,
                name = param.name,
                ty = param.ty,
            ));
        }
        let arg = match &param.default {
            ParamDefault::Expr { text, tokens } => {
                let expr = self.register_default_expr(tokens);
                let trimmed = text.trim();
                if trimmed == "None"
                    || trimmed.starts_with("Some(")
                    || trimmed.starts_with("Some (")
                {
                    format!("self.{}.or_else(|| {expr})", param.name)
                } else if is_numeric_literal(trimmed) {
                    format!("self.{}.or_else(|| Some({expr}))", param.name)
                } else {
                    format!("self.{}.or_else(|| ({expr}).into())", param.name)
                }
            }
            ParamDefault::TraitDefault | ParamDefault::None => format!("self.{}", param.name),
        };
        self.build_args.push(arg);
    }

    fn emit_regular_param(&mut self, param: &ParamInfo) {
        self.builder_fields
            .push(format!("pub {}: Option<{}>,", param.name, param.ty));
        if param.name == "children" && is_children_convertible_type(&param.ty) {
            self.builder_setters.push(format!(
                "#[allow(dead_code)]\n    {vis}fn children(mut self, val: impl strata_dom::IntoChildren<{ty}>) -> Self {{\n        self.children = Some(val.into_children());\n        self\n    }}",
                vis = self.vis,
                ty = param.ty,
            ));
        } else if is_numeric_or_bool_primitive(&param.ty) {
            self.builder_setters.push(format!(
                "#[allow(dead_code)]\n    {vis}fn {name}(mut self, val: {ty}) -> Self {{\n        self.{name} = Some(val);\n        self\n    }}",
                vis = self.vis,
                name = param.name,
                ty = param.ty,
            ));
        } else {
            self.builder_setters.push(format!(
                "#[allow(dead_code)]\n    {vis}fn {name}(mut self, val: impl Into<{ty}>) -> Self {{\n        self.{name} = Some(val.into());\n        self\n    }}",
                vis = self.vis,
                name = param.name,
                ty = param.ty,
            ));
        }
        let arg = match &param.default {
            ParamDefault::Expr { tokens, .. } => {
                let expr = self.register_default_expr(tokens);
                if is_plain_string(&param.ty) || is_class_list(&param.ty) {
                    format!("self.{}.unwrap_or_else(|| ({expr}).into())", param.name)
                } else {
                    format!("self.{}.unwrap_or_else(|| {expr})", param.name)
                }
            }
            ParamDefault::TraitDefault => {
                format!("self.{}.unwrap_or_default()", param.name)
            }
            ParamDefault::None => {
                if is_implicit_default_type(&param.ty) {
                    format!("self.{}.unwrap_or_default()", param.name)
                } else {
                    format!(
                        "self.{}.expect(\"Prop `{}` is required for <{}>\")",
                        param.name, param.name, self.fn_name
                    )
                }
            }
        };
        self.build_args.push(arg);
    }

    fn emit_implicit_slots(&mut self) {
        // If the function didn't explicitly have a `children` param, add slot to builder
        if !self.has_children_param {
            self.builder_fields
                .push("pub children: Option<Vec<strata_dom::NodeBlueprint>>,".to_string());
            self.default_inits.push("children: None,".to_string());
            self.spread_merges
                .push("if other.children.is_some() { self.children = other.children; }".to_string());
            self.builder_setters.push(format!(
                "#[allow(dead_code)]\n    {vis}fn children(mut self, children: Vec<strata_dom::NodeBlueprint>) -> Self {{\n        self.children = Some(children);\n        self\n    }}",
                vis = self.vis,
            ));
        }

        // If the function didn't declare its own `key` prop, provide reconciliation `.key(...)`
        if !self.has_key_param {
            self.builder_fields
                .push("pub __strata_key: Option<String>,".to_string());
            self.default_inits.push("__strata_key: None,".to_string());
            self.spread_merges.push(
                "if other.__strata_key.is_some() { self.__strata_key = other.__strata_key; }"
                    .to_string(),
            );
            self.builder_setters.push(format!(
                "#[allow(dead_code)]\n    {vis}fn key(mut self, key: impl std::fmt::Display) -> Self {{\n        self.__strata_key = Some(key.to_string());\n        self\n    }}",
                vis = self.vis,
            ));
        }
    }
}

pub(super) fn generate_companion_builder(
    fn_name: &str,
    vis: &str,
    parsed_generics: &ParsedGenerics,
    params: &[ParamInfo],
    where_clause: &str,
) -> Option<TokenStream> {
    let builder_name = format!("{}Builder", fn_name);
    let struct_generics = parsed_generics.struct_generics();
    let impl_generics = parsed_generics.impl_generics();
    let ty_generics = parsed_generics.ty_generics();
    let turbofish = parsed_generics.turbofish();
    let phantom_type = parsed_generics.phantom_type();

    let mut codegen = BuilderCodegen::new(
        fn_name,
        vis,
        parsed_generics,
        impl_generics.clone(),
        where_clause,
    );
    for param in params {
        codegen.emit_param(param);
    }
    codegen.emit_implicit_slots();

    let (struct_phantom_field, builder_phantom_field, builder_phantom_init) = match phantom_type {
        Some(ref pty) => (
            format!("_marker: {pty},"),
            format!("_marker: {pty},"),
            "_marker: std::marker::PhantomData,".to_string(),
        ),
        None => (String::new(), String::new(), String::new()),
    };

    let build_call = if !codegen.has_key_param {
        format!(
            "if let Some(__k) = self.__strata_key {{\n            strata_dom::with_component_key(__k, || {fn_name}{turbofish}(\n                {args}\n            ))\n        }} else {{\n            {fn_name}{turbofish}(\n                {args}\n            )\n        }}",
            fn_name = fn_name,
            turbofish = turbofish,
            args = codegen.build_args.join(",\n                "),
        )
    } else {
        format!(
            "{fn_name}{turbofish}(\n            {args}\n        )",
            fn_name = fn_name,
            turbofish = turbofish,
            args = codegen.build_args.join(",\n            "),
        )
    };

    let companion_code = format!(
        r#"
{callback_traits}

// Companion Type Namespace Item
#[allow(non_snake_case, dead_code)]
{vis}struct {fn_name}{struct_generics} {where_clause} {{
    {struct_phantom_field}
}}

impl{impl_generics} {fn_name}{ty_generics} {where_clause} {{
    #[allow(dead_code)]
    {vis}fn builder() -> {builder_name}{ty_generics} {{
        {builder_name}::default()
    }}
}}

// Companion Builder Struct
#[allow(non_snake_case, dead_code)]
{vis}struct {builder_name}{struct_generics} {where_clause} {{
    {fields}
    {builder_phantom_field}
}}

impl{impl_generics} Default for {builder_name}{ty_generics} {where_clause} {{
    fn default() -> Self {{
        Self {{
            {default_inits}
            {builder_phantom_init}
        }}
    }}
}}

impl{impl_generics} {builder_name}{ty_generics} {where_clause} {{
    {setters}

    #[doc(hidden)]
    #[allow(dead_code)]
    {vis}fn __spread(mut self, other: Self) -> Self {{
        {spread_merges}
        self
    }}

    #[allow(dead_code)]
    {vis}fn build(self) -> strata_dom::View {{
        {build_call}
    }}
}}
"#,
        callback_traits = codegen.callback_traits.join("\n\n"),
        vis = vis,
        fn_name = fn_name,
        struct_generics = struct_generics,
        impl_generics = impl_generics,
        ty_generics = ty_generics,
        where_clause = where_clause,
        struct_phantom_field = struct_phantom_field,
        builder_name = builder_name,
        fields = codegen.builder_fields.join("\n    "),
        builder_phantom_field = builder_phantom_field,
        default_inits = codegen.default_inits.join("\n            "),
        builder_phantom_init = builder_phantom_init,
        setters = codegen.builder_setters.join("\n\n    "),
        spread_merges = codegen.spread_merges.join("\n        "),
        build_call = build_call,
    );

    let stream: TokenStream = companion_code.parse().ok()?;
    if codegen.default_expr_streams.is_empty() {
        Some(stream)
    } else {
        Some(splice_placeholder_tokens(
            stream,
            &codegen.default_expr_streams,
        ))
    }
}

fn splice_placeholder_tokens(
    stream: TokenStream,
    replacements: &[(String, TokenStream)],
) -> TokenStream {
    let mut out = TokenStream::new();
    for tok in stream {
        match tok {
            TokenTree::Ident(ref id) => {
                let s = id.to_string();
                if let Some((_, replacement)) = replacements.iter().find(|(k, _)| *k == s) {
                    out.extend(replacement.clone());
                } else {
                    out.extend(std::iter::once(tok));
                }
            }
            TokenTree::Group(g) => {
                let inner = splice_placeholder_tokens(g.stream(), replacements);
                let mut rebuilt = Group::new(g.delimiter(), inner);
                rebuilt.set_span(g.span());
                out.extend(std::iter::once(TokenTree::Group(rebuilt)));
            }
            other => out.extend(std::iter::once(other)),
        }
    }
    out
}
