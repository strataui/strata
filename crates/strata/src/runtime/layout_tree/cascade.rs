use super::super::*;

type MatchedRule<'a> = (
    u32,
    strata_style::Specificity,
    usize,
    &'a [strata_style::Declaration],
);

impl AppRuntime {
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_element_cascade_style(
        tag: &Tag,
        classes: &strata_dom::ClassList,
        attributes: &[strata_dom::Attribute],
        parent_style: Option<&ComputedStyle>,
        current_path: &[usize],
        ctx: &InteractionContext,
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        ancestors: &[CascadeElementMeta],
        preceding_siblings: &[CascadeElementMeta],
        is_last_element_child: bool,
        group_state: (bool, bool, bool),
    ) -> (Box<ComputedStyle>, Option<CascadeElementMeta>) {
        let is_hovered = ctx
            .hovered_path
            .is_some_and(|h| h.starts_with(current_path));
        let is_focused = ctx
            .focused_path
            .is_some_and(|f| f.starts_with(current_path));
        let is_active = is_hovered && ctx.is_mouse_down;
        let is_disabled = attributes.iter().any(|attr| match attr {
            strata_dom::Attribute::Property { key, value } => {
                key.eq_ignore_ascii_case("disabled") && !value.eq_ignore_ascii_case("false")
            }
            _ => false,
        });
        let is_dark = ctx.is_dark_mode;
        let pseudo_state = strata_style::selector::PseudoState {
            is_hovered,
            is_focused,
            is_active,
            is_disabled,
            is_dark,
            is_group_hovered: group_state.0,
            is_group_focused: group_state.1,
            is_group_active: group_state.2,
        };
        let mut style = Box::new(match parent_style {
            Some(p) => ComputedStyle::inherit_from(p),
            None => ComputedStyle::default(),
        });

        let (direct_computed_override, inline_decls) =
            Self::collect_inline_style_declarations(attributes);

        let tag_name = Self::tag_as_str(tag);
        let mut matched_base_rules: Vec<MatchedRule<'_>> = Vec::new();
        let mut matched_interactive_rules: Vec<MatchedRule<'_>> = Vec::new();
        let mut current_meta_opt: Option<CascadeElementMeta> = None;

        if !stylesheets.is_empty() {
            let (class_vec, id_val, attr_vec) =
                Self::extract_element_selector_meta(classes, attributes);
            let elem_ref = strata_style::selector::ElementRef::new(
                tag_name,
                &class_vec,
                id_val.as_deref(),
                &attr_vec,
            );
            let ancestor_refs: Vec<strata_style::selector::ElementRef<'_>> = ancestors
                .iter()
                .map(|a| {
                    strata_style::selector::ElementRef::new(
                        a.tag,
                        &a.classes,
                        a.id.as_deref(),
                        &a.attributes,
                    )
                })
                .collect();
            let ancestor_states: Vec<strata_style::selector::PseudoState> =
                ancestors.iter().map(|a| a.pseudo_state).collect();
            let sib_refs: Vec<strata_style::selector::ElementRef<'_>> = preceding_siblings
                .iter()
                .map(|s| {
                    strata_style::selector::ElementRef::new(
                        s.tag,
                        &s.classes,
                        s.id.as_deref(),
                        &s.attributes,
                    )
                })
                .collect();
            let sib_states: Vec<strata_style::selector::PseudoState> =
                preceding_siblings.iter().map(|s| s.pseudo_state).collect();

            let mut order_counter = 0usize;
            for sheet in stylesheets {
                for rule in &sheet.rules {
                    let layer = rule.layer_order.unwrap_or(u32::MAX);
                    for sel in &rule.selectors {
                        order_counter += 1;
                        if sel.matches_hierarchy_with_ancestor_states(
                            &elem_ref,
                            &ancestor_refs,
                            Some(&ancestor_states),
                            &sib_refs,
                            Some(&sib_states),
                            Some(is_last_element_child),
                            None,
                            &pseudo_state,
                        ) {
                            if sel.has_any_interactive_pseudo() {
                                matched_interactive_rules.push((
                                    layer,
                                    sel.specificity,
                                    order_counter,
                                    &rule.declarations,
                                ));
                            } else {
                                matched_base_rules.push((
                                    layer,
                                    sel.specificity,
                                    order_counter,
                                    &rule.declarations,
                                ));
                            }
                        }
                    }
                }
            }
            matched_base_rules.sort_by_key(|&(l, s, o, _)| (l, s, o));
            matched_interactive_rules.sort_by_key(|&(l, s, o, _)| (l, s, o));

            for sheet in stylesheets {
                for srule in &sheet.starting_styles {
                    if srule.selectors.iter().any(|sel| {
                        sel.matches_hierarchy_with_ancestor_states(
                            &elem_ref,
                            &ancestor_refs,
                            Some(&ancestor_states),
                            &sib_refs,
                            Some(&sib_states),
                            Some(is_last_element_child),
                            None,
                            &pseudo_state,
                        )
                    }) {
                        if style.starting_style.is_none() {
                            style.starting_style = Some(Box::new((*style).clone()));
                        }
                        if let Some(start_box) = style.starting_style.as_mut() {
                            for decl in &srule.declarations {
                                strata_style::CascadeSolver::apply_declaration(start_box, decl);
                            }
                        }
                    }
                }
            }

            current_meta_opt = Some(CascadeElementMeta {
                tag: tag_name,
                classes: class_vec,
                id: id_val,
                attributes: attr_vec,
                pseudo_state,
            });
        }

        Self::apply_default_display_and_portal_direction(
            tag,
            classes,
            &inline_decls,
            &matched_base_rules,
            &matched_interactive_rules,
            &mut style,
        );

        Self::apply_cascaded_declarations(
            tag,
            classes,
            attributes,
            &pseudo_state,
            &matched_base_rules,
            &matched_interactive_rules,
            &inline_decls,
            direct_computed_override,
            &mut style,
        );

        if matches!(tag, Tag::Button)
            && style.display == Display::Flex
            && style.width == Dimension::Auto
            && style.flex_grow == 0.0
        {
            style.display = Display::InlineFlex;
        }

        (style, current_meta_opt)
    }

    fn collect_inline_style_declarations(
        attributes: &[strata_dom::Attribute],
    ) -> (
        Option<&strata_style::types::ComputedStyle>,
        Vec<strata_style::Declaration>,
    ) {
        let mut has_direct_style = false;
        let mut direct_computed_override: Option<&strata_style::types::ComputedStyle> = None;
        let mut inline_decls: Vec<strata_style::Declaration> = Vec::new();
        for attr in attributes {
            if let strata_dom::Attribute::DirectStyle(any) = attr {
                if let Some(decls) = any.downcast_ref::<Vec<strata_style::Declaration>>() {
                    inline_decls.extend(decls.iter().cloned());
                    has_direct_style = true;
                } else if let Some(cs) = any.downcast_ref::<strata_style::types::ComputedStyle>() {
                    direct_computed_override = Some(cs);
                    has_direct_style = true;
                }
            }
        }
        if !has_direct_style {
            for attr in attributes {
                if let strata_dom::Attribute::Property { key, value } = attr {
                    if key.eq_ignore_ascii_case("style") && !value.is_empty() {
                        inline_decls.extend(strata_style::parse_declarations(value));
                    }
                }
            }
        }
        (direct_computed_override, inline_decls)
    }

    fn apply_default_display_and_portal_direction(
        tag: &Tag,
        classes: &strata_dom::ClassList,
        inline_decls: &[strata_style::Declaration],
        matched_base_rules: &[MatchedRule<'_>],
        matched_interactive_rules: &[MatchedRule<'_>],
        style: &mut ComputedStyle,
    ) {
        let has_display_class = classes.iter().any(|c| {
            strata_style::tailwind::tokenize_classes(c)
                .into_iter()
                .any(|tok| {
                    let mut base = tok;
                    while let (Some(_), rest) = strata_style::tailwind::split_modifier(base) {
                        base = rest;
                    }
                    matches!(
                        base,
                        "flex"
                            | "grid"
                            | "block"
                            | "inline-flex"
                            | "inline-block"
                            | "inline"
                            | "hidden"
                            | "table"
                            | "inline-table"
                            | "table-row-group"
                            | "table-header-group"
                            | "table-footer-group"
                            | "table-row"
                            | "table-cell"
                            | "table-column-group"
                            | "table-column"
                            | "table-caption"
                    )
                })
        });
        let has_explicit_display_decl = inline_decls
            .iter()
            .any(|d| d.property.eq_ignore_ascii_case("display"))
            || matched_base_rules.iter().any(|(_, _, _, decls)| {
                decls
                    .iter()
                    .any(|d| d.property.eq_ignore_ascii_case("display"))
            })
            || matched_interactive_rules.iter().any(|(_, _, _, decls)| {
                decls
                    .iter()
                    .any(|d| d.property.eq_ignore_ascii_case("display"))
            });

        if !has_display_class && !has_explicit_display_decl {
            match tag {
                Tag::Svg | Tag::Path | Tag::Input | Tag::Textarea => {}
                Tag::Table => {
                    style.display = Display::Table;
                }
                Tag::Thead => {
                    style.display = Display::TableHeaderGroup;
                }
                Tag::Tbody => {
                    style.display = Display::TableRowGroup;
                }
                Tag::Tr => {
                    style.display = Display::TableRow;
                }
                Tag::Th | Tag::Td => {
                    style.display = Display::TableCell;
                }
                Tag::Div
                | Tag::Main
                | Tag::Section
                | Tag::Header
                | Tag::Footer
                | Tag::Nav
                | Tag::Aside
                | Tag::Ul
                | Tag::Ol
                | Tag::Form => {
                    style.display = Display::Flex;
                    style.flex_direction = FlexDirection::Column;
                }
                Tag::P => {
                    style.display = Display::Block;
                }
                Tag::H1 | Tag::H2 | Tag::H3 | Tag::H4 | Tag::H5 | Tag::H6 => {
                    style.display = Display::Flex;
                    style.flex_direction = FlexDirection::Column;
                }
                Tag::Button => {
                    style.display = Display::InlineFlex;
                    style.align_items = strata_style::types::AlignItems::Center;
                    style.justify_content = strata_style::types::JustifyContent::Center;
                }
                Tag::Span => {
                    style.display = Display::Inline;
                }
                Tag::Img => {
                    style.display = Display::InlineBlock;
                }
                Tag::A => {
                    style.display = Display::Inline;
                    if style.text_decoration == strata_style::types::TextDecoration::None {
                        style.text_decoration = strata_style::types::TextDecoration::Underline;
                    }
                }
                _ => {
                    if let Tag::Custom(name) = tag {
                        if matches!(
                            name.to_ascii_lowercase().as_str(),
                            "code"
                                | "strong"
                                | "em"
                                | "b"
                                | "i"
                                | "u"
                                | "s"
                                | "small"
                                | "mark"
                                | "kbd"
                                | "samp"
                                | "var"
                                | "abbr"
                                | "cite"
                                | "q"
                                | "sub"
                                | "sup"
                                | "del"
                                | "ins"
                                | "time"
                        ) {
                            style.display = Display::Inline;
                        } else {
                            style.display = Display::Flex;
                            if name.eq_ignore_ascii_case("portal") {
                                style.flex_direction = FlexDirection::Column;
                            }
                        }
                    } else {
                        style.display = Display::Flex;
                    }
                }
            }
        } else if matches!(tag, Tag::Custom(name) if name.eq_ignore_ascii_case("portal"))
            && matches!(style.display, Display::Flex | Display::InlineFlex)
        {
            let has_explicit_flex_dir = classes.iter().any(|c| {
                c.split_whitespace().any(|tok| {
                    matches!(
                        tok,
                        "flex-row" | "flex-row-reverse" | "flex-col" | "flex-col-reverse"
                    )
                })
            }) || inline_decls
                .iter()
                .any(|d| d.property.eq_ignore_ascii_case("flex-direction"));
            if !has_explicit_flex_dir {
                style.flex_direction = FlexDirection::Column;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_cascaded_declarations(
        tag: &Tag,
        classes: &strata_dom::ClassList,
        attributes: &[strata_dom::Attribute],
        pseudo_state: &strata_style::selector::PseudoState,
        matched_base_rules: &[MatchedRule<'_>],
        matched_interactive_rules: &[MatchedRule<'_>],
        inline_decls: &[strata_style::Declaration],
        direct_computed_override: Option<&strata_style::types::ComputedStyle>,
        style: &mut ComputedStyle,
    ) {
        let mut important_rules: Vec<MatchedRule<'_>> = Vec::new();
        for &entry in matched_base_rules
            .iter()
            .chain(matched_interactive_rules.iter())
        {
            if entry.3.iter().any(|d| d.important) {
                important_rules.push(entry);
            }
        }
        important_rules.sort_by_key(|&(l, s, o, _)| (l, s, o));

        for &(_, _, _, decls) in matched_base_rules {
            for decl in decls {
                if decl.property.starts_with("--") && !decl.important {
                    strata_style::CascadeSolver::apply_declaration(style, decl);
                }
            }
        }
        for decl in inline_decls {
            if decl.property.starts_with("--") && !decl.important {
                strata_style::CascadeSolver::apply_declaration(style, decl);
            }
        }
        for &(_, _, _, decls) in &important_rules {
            for decl in decls {
                if decl.important && decl.property.starts_with("--") {
                    strata_style::CascadeSolver::apply_declaration(style, decl);
                }
            }
        }
        for decl in inline_decls {
            if decl.important && decl.property.starts_with("--") {
                strata_style::CascadeSolver::apply_declaration(style, decl);
            }
        }

        for &(_, _, _, decls) in matched_base_rules {
            for decl in decls {
                if !decl.property.starts_with("--") && !decl.important {
                    strata_style::CascadeSolver::apply_declaration(style, decl);
                }
            }
        }

        Self::apply_base_tailwind_classes(style, classes, pseudo_state);

        if let Some(cs) = direct_computed_override {
            *style = cs.clone();
        }
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key.eq_ignore_ascii_case("href") && !value.is_empty() {
                    let val_atom = strata_primitives::atom::intern(value);
                    style.set_custom_property(strata_primitives::AtomId::HREF, val_atom);
                    if matches!(tag, Tag::A)
                        && style.color == strata_style::types::Color::new(0, 0, 0, 255)
                    {
                        style.color = strata_style::types::Color::new(37, 99, 235, 255);
                    }
                } else if key.eq_ignore_ascii_case("colspan") {
                    if let Ok(cs) = value.parse::<u32>() {
                        style.colspan = cs.max(1);
                    }
                } else if key.eq_ignore_ascii_case("rowspan") {
                    if let Ok(rs) = value.parse::<u32>() {
                        style.rowspan = rs.max(1);
                    }
                }
            }
        }
        for decl in inline_decls {
            if !decl.property.starts_with("--") && !decl.important {
                strata_style::CascadeSolver::apply_declaration(style, decl);
            }
        }

        for &(_, _, _, decls) in matched_interactive_rules {
            for decl in decls {
                if decl.property.starts_with("--") && !decl.important {
                    strata_style::CascadeSolver::apply_declaration(style, decl);
                }
            }
        }
        for &(_, _, _, decls) in &important_rules {
            for decl in decls {
                if decl.important && decl.property.starts_with("--") {
                    strata_style::CascadeSolver::apply_declaration(style, decl);
                }
            }
        }
        for decl in inline_decls {
            if decl.important && decl.property.starts_with("--") {
                strata_style::CascadeSolver::apply_declaration(style, decl);
            }
        }
        for &(_, _, _, decls) in matched_interactive_rules {
            for decl in decls {
                if !decl.property.starts_with("--") && !decl.important {
                    strata_style::CascadeSolver::apply_declaration(style, decl);
                }
            }
        }

        Self::apply_interactive_tailwind_classes(style, classes, pseudo_state);

        for &(_, _, _, decls) in &important_rules {
            for decl in decls {
                if decl.important && !decl.property.starts_with("--") {
                    strata_style::CascadeSolver::apply_declaration(style, decl);
                }
            }
        }
        for decl in inline_decls {
            if decl.important && !decl.property.starts_with("--") {
                strata_style::CascadeSolver::apply_declaration(style, decl);
            }
        }
    }
}
