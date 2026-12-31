fn strip_single_generic_wrapper<'a>(ty: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let trimmed = ty.trim();
    if !trimmed.ends_with('>') {
        return None;
    }
    for prefix in prefixes {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let rest = rest.trim_start();
            if let Some(inner) = rest.strip_prefix('<') {
                return Some(inner[..inner.len() - 1].trim());
            }
        }
    }
    None
}

pub(super) fn is_option_string_type(ty: &str) -> bool {
    let Some(inner) = strip_single_generic_wrapper(
        ty,
        &[
            "Option",
            "std::option::Option",
            "std :: option :: Option",
            "core::option::Option",
            "core :: option :: Option",
        ],
    ) else {
        return false;
    };
    let compact: String = inner.chars().filter(|c| !c.is_whitespace()).collect();
    matches!(
        compact.as_str(),
        "String" | "std::string::String" | "alloc::string::String"
    )
}

pub(super) fn is_plain_string(ty: &str) -> bool {
    let compact: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    matches!(
        compact.as_str(),
        "String" | "std::string::String" | "alloc::string::String"
    )
}

pub(super) fn is_class_list(ty: &str) -> bool {
    let compact: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    matches!(
        compact.as_str(),
        "ClassList" | "strata_dom::ClassList" | "strata::ClassList" | "strata::prelude::ClassList"
    )
}

fn is_static_str_ref(ty: &str) -> bool {
    let compact: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    matches!(compact.as_str(), "&'staticstr" | "&str")
}

fn is_vec_type(ty: &str) -> bool {
    let compact: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    compact.starts_with("Vec<")
        || compact.starts_with("std::vec::Vec<")
        || compact.starts_with("alloc::vec::Vec<")
}

pub(super) fn is_implicit_default_type(ty: &str) -> bool {
    is_plain_string(ty)
        || is_numeric_or_bool_primitive(ty)
        || is_static_str_ref(ty)
        || is_vec_type(ty)
        || is_class_list(ty)
        || is_view_type(ty)
        || is_node_blueprint_type(ty)
}

fn is_view_type(ty: &str) -> bool {
    let compact: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    matches!(
        compact.as_str(),
        "View" | "strata_dom::View" | "strata::View" | "strata::prelude::View"
    )
}

fn is_node_blueprint_type(ty: &str) -> bool {
    let compact: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    matches!(
        compact.as_str(),
        "NodeBlueprint"
            | "strata_dom::NodeBlueprint"
            | "strata::NodeBlueprint"
            | "strata::prelude::NodeBlueprint"
    )
}

pub(super) fn is_children_convertible_type(ty: &str) -> bool {
    let trimmed = ty.trim();
    if is_view_type(trimmed) || is_node_blueprint_type(trimmed) {
        return true;
    }
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.starts_with("Vec<NodeBlueprint>")
        || compact.starts_with("std::vec::Vec<NodeBlueprint>")
        || compact.starts_with("Vec<strata_dom::NodeBlueprint>")
        || compact.starts_with("std::vec::Vec<strata_dom::NodeBlueprint>")
    {
        return true;
    }
    if let Some(inner) = strip_single_generic_wrapper(
        trimmed,
        &[
            "Option",
            "std::option::Option",
            "std :: option :: Option",
            "core::option::Option",
            "core :: option :: Option",
        ],
    ) {
        return is_children_convertible_type(inner);
    }
    false
}

pub(super) fn is_unit_fn_bound(bound: &str) -> bool {
    let compact: String = bound.chars().filter(|c| !c.is_whitespace()).collect();
    compact == "Fn()"
        || compact.starts_with("Fn()+")
        || compact == "std::ops::Fn()"
        || compact.starts_with("std::ops::Fn()+")
        || compact == "core::ops::Fn()"
        || compact.starts_with("core::ops::Fn()+")
}

pub(super) fn is_numeric_or_bool_primitive(ty: &str) -> bool {
    let compact: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    matches!(
        compact.as_str(),
        "usize"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "f32"
            | "f64"
            | "bool"
            | "char"
    )
}

pub(super) fn is_numeric_literal(expr: &str) -> bool {
    let trimmed = expr.trim();
    let stripped = trimmed
        .strip_prefix('-')
        .or_else(|| trimmed.strip_prefix('+'))
        .unwrap_or(trimmed)
        .trim_start();
    stripped.chars().next().is_some_and(|c| c.is_ascii_digit())
}

pub(super) fn extract_rc_dyn_fn_bound(ty: &str, is_option: bool) -> Option<String> {
    let maybe_rc = if is_option {
        strip_single_generic_wrapper(
            ty,
            &[
                "Option",
                "std::option::Option",
                "std :: option :: Option",
                "core::option::Option",
                "core :: option :: Option",
            ],
        )?
    } else {
        ty.trim()
    };

    let rc_inner = strip_single_generic_wrapper(
        maybe_rc,
        &[
            "Rc",
            "std::rc::Rc",
            "std :: rc :: Rc",
            "alloc::rc::Rc",
            "alloc :: rc :: Rc",
        ],
    )?;

    let fn_bound = rc_inner.strip_prefix("dyn ")?.trim();
    if fn_bound.starts_with("Fn")
        || fn_bound.starts_with("std::ops::Fn")
        || fn_bound.starts_with("core::ops::Fn")
    {
        Some(fn_bound.to_string())
    } else {
        None
    }
}
