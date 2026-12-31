use proc_macro::{TokenStream, TokenTree};

#[derive(Debug, Clone)]
pub(super) enum ParamDefault {
    None,
    TraitDefault,
    Expr { text: String, tokens: TokenStream },
}

pub(super) struct ParamInfo {
    pub(super) name: String,
    pub(super) ty: String,
    pub(super) is_option: bool,
    pub(super) is_option_string: bool,
    pub(super) default: ParamDefault,
    /// Original parameter tokens with only `#[prop(...)]` stripped, preserving source spans.
    pub(super) clean_param_tokens: Vec<TokenTree>,
}

#[derive(Debug, Clone)]
pub(super) struct GenericParam {
    /// Exact parameter declaration as written (including bounds and any `= Default`).
    pub(super) raw: String,
    /// Declaration with any `= Default` removed (valid inside `impl<...>`).
    pub(super) impl_decl: String,
    /// Bare parameter identifier / lifetime name (valid in type-argument position).
    pub(super) ident: String,
}

#[derive(Debug, Default)]
pub(super) struct ParsedGenerics {
    pub(super) lifetimes: Vec<GenericParam>,
    pub(super) types: Vec<GenericParam>,
    pub(super) consts: Vec<GenericParam>,
}

impl ParsedGenerics {
    fn is_empty(&self) -> bool {
        self.lifetimes.is_empty() && self.types.is_empty() && self.consts.is_empty()
    }

    fn all_ordered(&self) -> impl Iterator<Item = &GenericParam> {
        self.lifetimes
            .iter()
            .chain(self.types.iter())
            .chain(self.consts.iter())
    }

    /// `<'a, T: Clone = String, const N: usize = 4>` (or empty string if none).
    pub(super) fn struct_generics(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let items: Vec<&str> = self.all_ordered().map(|p| p.raw.as_str()).collect();
        format!("<{}>", items.join(", "))
    }

    /// `<'a, T: Clone, const N: usize>` (or empty string if none).
    pub(super) fn impl_generics(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let items: Vec<&str> = self.all_ordered().map(|p| p.impl_decl.as_str()).collect();
        format!("<{}>", items.join(", "))
    }

    /// `<'a, T, N>` (or empty string if none).
    pub(super) fn ty_generics(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let items: Vec<&str> = self.all_ordered().map(|p| p.ident.as_str()).collect();
        format!("<{}>", items.join(", "))
    }

    /// `::<'a, T, N>` (or empty string if none).
    pub(super) fn turbofish(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        format!("::{}", self.ty_generics())
    }

    /// Builds an `impl<...>` header inserting an extra type parameter (e.g. `__F: Fn() + 'static`)
    /// after lifetimes and type parameters, and before any const parameters.
    pub(super) fn impl_generics_with_extra_type(&self, extra_type_param: &str) -> String {
        let mut items: Vec<String> = Vec::new();
        for p in &self.lifetimes {
            items.push(p.impl_decl.clone());
        }
        for p in &self.types {
            items.push(p.impl_decl.clone());
        }
        items.push(extra_type_param.to_string());
        for p in &self.consts {
            items.push(p.impl_decl.clone());
        }
        format!("<{}>", items.join(", "))
    }

    /// Builds a trait parameter list `<'a, T: Bound, __Marker, const N: usize>` placing
    /// `__Marker` right before any const parameters so Rust's lifetime/type/const ordering holds.
    pub(super) fn trait_generics_with_marker(&self) -> String {
        let mut items: Vec<String> = Vec::new();
        for p in &self.lifetimes {
            items.push(p.impl_decl.clone());
        }
        for p in &self.types {
            items.push(p.impl_decl.clone());
        }
        if self.consts.is_empty() {
            items.push("__Marker = ()".to_string());
        } else {
            items.push("__Marker".to_string());
        }
        for p in &self.consts {
            items.push(p.impl_decl.clone());
        }
        format!("<{}>", items.join(", "))
    }

    /// Builds trait type arguments `<'a, T, <marker_ty>, N>` matching `trait_generics_with_marker`.
    pub(super) fn trait_args_with_marker(&self, marker_ty: &str) -> String {
        let mut items: Vec<String> = Vec::new();
        for p in &self.lifetimes {
            items.push(p.ident.clone());
        }
        for p in &self.types {
            items.push(p.ident.clone());
        }
        items.push(marker_ty.to_string());
        for p in &self.consts {
            items.push(p.ident.clone());
        }
        format!("<{}>", items.join(", "))
    }

    /// `PhantomData<(...)>` type consuming every declared generic parameter so `struct` items
    /// never trigger `E0392` and never require `T: Default` or `T: Sized`.
    pub(super) fn phantom_type(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let mut elems = Vec::new();
        for p in &self.lifetimes {
            elems.push(format!("fn(&{} ())", p.ident));
        }
        for p in &self.types {
            elems.push(format!("fn(*const {})", p.ident));
        }
        for p in &self.consts {
            elems.push(format!("[(); {}]", p.ident));
        }
        Some(format!("std::marker::PhantomData<({},)>", elems.join(", ")))
    }
}
