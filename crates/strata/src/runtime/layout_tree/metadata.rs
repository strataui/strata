use super::super::*;

impl AppRuntime {
    /// Precomputes [`LayoutNode::interaction_flags`] (`NODE_*` bitmask) in a single pass over
    /// `classes`, `attributes`, `style`, and `stylesheets` during layout tree construction so
    /// hover, active, cursor, and per-node paint slot checks never re-tokenize class strings on
    /// `MouseMove`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn compute_element_interaction_flags(
        tag: &Tag,
        classes: &strata_dom::ClassList,
        attributes: &[strata_dom::Attribute],
        style: &ComputedStyle,
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: Option<&StylesheetSelectorIndex>,
        current_meta: Option<&CascadeElementMeta>,
    ) -> u16 {
        let mut flags: u16 = strata_layout::NODE_INTERACTION_FLAGS_VALID;

        if !style.transitions.is_empty() || !style.animations.is_empty() {
            flags |= strata_layout::NODE_HAS_TRANSITION_OR_ANIM;
        }

        // Single pass over Tailwind utility tokens.
        for cls in classes.iter() {
            for tok in strata_style::tailwind::tokenize_classes(cls) {
                if tok == "group" {
                    flags |= strata_layout::NODE_HAS_GROUP_MARKER;
                    continue;
                }
                if !tok.contains(':') {
                    continue;
                }
                let mut cur = tok;
                let mut has_hover = false;
                let mut has_active = false;
                let mut has_group_hover = false;
                let mut has_group_active = false;
                while let (Some(m), rest) = strata_style::tailwind::split_modifier(cur) {
                    match m {
                        "hover" => has_hover = true,
                        "active" => has_active = true,
                        "group-hover" => has_group_hover = true,
                        "group-active" => has_group_active = true,
                        _ => {}
                    }
                    cur = rest;
                }
                if has_hover {
                    flags |= strata_layout::NODE_HAS_HOVER_EFFECT;
                    if !Self::hover_token_is_paint_only(cur) {
                        flags |= strata_layout::NODE_HOVER_AFFECTS_LAYOUT;
                    }
                }
                if has_active || has_group_active {
                    flags |= strata_layout::NODE_HAS_ACTIVE_EFFECT;
                }
                if has_group_hover || has_group_active {
                    flags |= strata_layout::NODE_SELF_GROUP_HOVER
                        | strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT;
                }
            }
        }

        // Single pass over DOM attributes & event listeners.
        for attr in attributes {
            match attr {
                strata_dom::Attribute::EventListener { event, .. } => match event {
                    strata_dom::EventType::MouseEnter | strata_dom::EventType::MouseLeave => {
                        flags |= strata_layout::NODE_HAS_HOVER_BOUNDARY_LISTENER;
                    }
                    strata_dom::EventType::MouseOver | strata_dom::EventType::MouseOut => {
                        flags |= strata_layout::NODE_HAS_BUBBLING_HOVER_LISTENER;
                    }
                    strata_dom::EventType::MouseMove | strata_dom::EventType::PointerMove => {
                        flags |= strata_layout::NODE_HAS_POINTER_MOVE_LISTENER;
                    }
                    strata_dom::EventType::Click
                    | strata_dom::EventType::DblClick
                    | strata_dom::EventType::MouseDown
                    | strata_dom::EventType::PointerDown
                    | strata_dom::EventType::ContextMenu
                    | strata_dom::EventType::Wheel => {
                        flags |= strata_layout::NODE_HAS_CLICK_LISTENER;
                    }
                    _ => {}
                },
                strata_dom::Attribute::Property { key, value } => {
                    if (key == "data-portal-backdrop"
                        || key == "data-dismiss-backdrop"
                        || key == "data-strata-portal-backdrop")
                        && value == "true"
                    {
                        flags |= strata_layout::NODE_IS_PORTAL_BACKDROP;
                    }
                }
                _ => {}
            }
        }

        // Check pre-indexed `<style>` `:hover` / `:active` rules only when stylesheets have any.
        if !stylesheets.is_empty() && !Self::is_style_tag(tag) {
            Self::apply_stylesheet_interaction_flags(
                tag,
                classes,
                attributes,
                stylesheets,
                sheet_index,
                current_meta,
                &mut flags,
            );
        }

        flags
    }

    fn apply_stylesheet_interaction_flags(
        tag: &Tag,
        classes: &strata_dom::ClassList,
        attributes: &[strata_dom::Attribute],
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index_opt: Option<&StylesheetSelectorIndex>,
        current_meta: Option<&CascadeElementMeta>,
        flags: &mut u16,
    ) {
        let owned_index;
        let index = match sheet_index_opt {
            Some(idx) => idx,
            None => {
                owned_index = StylesheetSelectorIndex::from_stylesheets(stylesheets);
                &owned_index
            }
        };
        if !index.has_any_hover_or_active_rule {
            return;
        }

        let tag_str = Self::tag_as_str(tag);
        let owned_meta;
        let (class_vec, id_val, attr_vec) = match current_meta {
            Some(m) => (m.classes.as_slice(), m.id.as_deref(), m.attributes.as_slice()),
            None => {
                owned_meta = Self::extract_element_selector_meta(classes, attributes);
                (
                    owned_meta.0.as_slice(),
                    owned_meta.1.as_deref(),
                    owned_meta.2.as_slice(),
                )
            }
        };

        let filter_matches = |cf: &InteractiveCompoundFilter| -> bool {
            if let Some(ref req_t) = cf.required_tag {
                if !tag_str.eq_ignore_ascii_case(req_t) {
                    return false;
                }
            }
            if let Some(ref req_id) = cf.required_id {
                if !id_val.is_some_and(|id| id.eq_ignore_ascii_case(req_id)) {
                    return false;
                }
            }
            if let Some(ref req_c) = cf.required_class {
                if !class_vec.iter().any(|c| c.eq_ignore_ascii_case(req_c)) {
                    return false;
                }
            }
            true
        };

        let probe_hover = strata_style::selector::PseudoState {
            is_hovered: true,
            ..Default::default()
        };
        let probe_hover_dark = strata_style::selector::PseudoState {
            is_hovered: true,
            is_dark: true,
            ..Default::default()
        };
        let probe_active = strata_style::selector::PseudoState {
            is_hovered: true,
            is_active: true,
            ..Default::default()
        };
        let probe_active_dark = strata_style::selector::PseudoState {
            is_hovered: true,
            is_active: true,
            is_dark: true,
            ..Default::default()
        };
        let matches_any_mode = |comp: &strata_style::selector::CompoundSelector,
                                st_light: &strata_style::selector::PseudoState,
                                st_dark: &strata_style::selector::PseudoState| {
            comp.matches_with_context(
                tag_str,
                class_vec,
                id_val,
                attr_vec,
                st_light,
                &[],
                Some(true),
                Some(true),
                &[],
            ) || comp.matches_with_context(
                tag_str,
                class_vec,
                id_val,
                attr_vec,
                st_dark,
                &[],
                Some(true),
                Some(true),
                &[],
            )
        };

        for entry in &index.hover_rule_entries {
            let Some(rule) = stylesheets
                .get(entry.sheet_idx)
                .and_then(|s| s.rules.get(entry.rule_idx))
            else {
                continue;
            };
            let mut matched = false;
            for cf in &entry.compounds {
                if !filter_matches(cf) {
                    continue;
                }
                let Some(sel) = rule.selectors.get(cf.sel_idx) else {
                    continue;
                };
                let comp = match cf.step_idx {
                    None => &sel.target,
                    Some(si) => match sel.steps.get(si) {
                        Some((_, c)) => c,
                        None => continue,
                    },
                };
                if matches_any_mode(comp, &probe_hover, &probe_hover_dark) {
                    matched = true;
                    break;
                }
            }
            if matched {
                *flags |= strata_layout::NODE_HAS_HOVER_EFFECT;
                if entry.affects_layout {
                    *flags |= strata_layout::NODE_HOVER_AFFECTS_LAYOUT;
                }
            }
        }

        if (*flags & strata_layout::NODE_HAS_ACTIVE_EFFECT) == 0 {
            for entry in &index.active_rule_entries {
                let Some(rule) = stylesheets
                    .get(entry.sheet_idx)
                    .and_then(|s| s.rules.get(entry.rule_idx))
                else {
                    continue;
                };
                let mut matched = false;
                for cf in &entry.compounds {
                    if !filter_matches(cf) {
                        continue;
                    }
                    let Some(sel) = rule.selectors.get(cf.sel_idx) else {
                        continue;
                    };
                    let comp = match cf.step_idx {
                        None => &sel.target,
                        Some(si) => match sel.steps.get(si) {
                            Some((_, c)) => c,
                            None => continue,
                        },
                    };
                    if matches_any_mode(comp, &probe_active, &probe_active_dark) {
                        matched = true;
                        break;
                    }
                }
                if matched {
                    *flags |= strata_layout::NODE_HAS_ACTIVE_EFFECT;
                    break;
                }
            }
        }
    }

    fn extract_inline_style_decl(style_raw: &str, target_prop: &str) -> Option<String> {
        for decl in style_raw.split(';') {
            if let Some((k, v)) = decl.split_once(':') {
                if k.trim().eq_ignore_ascii_case(target_prop) {
                    let val = v.trim().trim_end_matches("!important").trim();
                    if !val.is_empty() && !val.eq_ignore_ascii_case("none") {
                        return Some(val.trim_matches('"').trim_matches('\'').to_string());
                    }
                }
            }
        }
        None
    }

    #[inline(never)]
    pub(super) fn apply_top_layer_position_override(
        tag: &Tag,
        attributes: &[strata_dom::Attribute],
        style: &mut ComputedStyle,
    ) {
        if matches!(tag, Tag::Custom(name) if name.eq_ignore_ascii_case("portal")) {
            style.position = strata_style::types::Position::Fixed;
            return;
        }
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                let k = key.trim();
                let v = value.trim();
                match k {
                    "data-portal" => {
                        if !matches!(
                            v.to_ascii_lowercase().as_str(),
                            "false" | "0" | "no" | "off"
                        ) {
                            style.position = strata_style::types::Position::Fixed;
                            return;
                        }
                    }
                    "popover" => {
                        style.position = strata_style::types::Position::Fixed;
                        return;
                    }
                    "data-portal-anchor"
                    | "anchor"
                    | "position-anchor"
                    | "data-portal-anchor-x"
                    | "data-portal-anchor-y"
                        if !v.is_empty() =>
                    {
                        style.position = strata_style::types::Position::Fixed;
                        return;
                    }
                    "style" => {
                        if Self::extract_inline_style_decl(v, "position-anchor").is_some() {
                            style.position = strata_style::types::Position::Fixed;
                            return;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    #[inline(never)]
    pub(crate) fn apply_portal_and_anchor_metadata(
        node: &mut LayoutNode,
        tag: &Tag,
        attributes: &[strata_dom::Attribute],
    ) {
        let is_portal_tag = matches!(tag, Tag::Custom(name) if name.eq_ignore_ascii_case("portal"));
        if !is_portal_tag && attributes.is_empty() {
            return;
        }

        let mut element_id: Option<String> = None;
        let mut anchor_name: Option<String> = None;
        let mut is_portal_attr = false;
        let mut anchor_target: Option<String> = None;
        let mut anchor_x_opt: Option<f32> = None;
        let mut anchor_y_opt: Option<f32> = None;
        let mut placement_raw: Option<String> = None;
        let mut offset_opt: Option<f32> = None;
        let mut flip_opt: Option<bool> = None;
        let mut shift_opt: Option<bool> = None;
        let mut padding_opt: Option<f32> = None;
        let mut match_width_opt: Option<bool> = None;
        let mut min_width_from_anchor_opt: Option<bool> = None;
        let mut inline_style_raw: Option<&str> = None;

        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                let k = key.trim();
                let v = value.trim();
                match k {
                    "id" | "data-anchor-id" => {
                        if !v.is_empty() {
                            element_id = Some(v.to_string());
                        }
                    }
                    "data-anchor-name" | "anchor-name" => {
                        if !v.is_empty() {
                            anchor_name = Some(v.to_string());
                        }
                    }
                    "data-portal" => {
                        is_portal_attr = !matches!(
                            v.to_ascii_lowercase().as_str(),
                            "false" | "0" | "no" | "off"
                        );
                    }
                    "popover" => {
                        is_portal_attr = true;
                    }
                    "data-portal-anchor" | "anchor" | "position-anchor" => {
                        if !v.is_empty() {
                            anchor_target = Some(v.to_string());
                        }
                    }
                    "data-portal-anchor-x" => {
                        if let Ok(parsed) = v.trim_end_matches("px").trim().parse::<f32>() {
                            if parsed.is_finite() {
                                anchor_x_opt = Some(parsed);
                            }
                        }
                    }
                    "data-portal-anchor-y" => {
                        if let Ok(parsed) = v.trim_end_matches("px").trim().parse::<f32>() {
                            if parsed.is_finite() {
                                anchor_y_opt = Some(parsed);
                            }
                        }
                    }
                    "data-portal-placement" | "placement" | "position-area" | "inset-area" => {
                        if !v.is_empty() {
                            placement_raw = Some(v.to_string());
                        }
                    }
                    "data-portal-offset" => {
                        if let Ok(parsed) = v.trim_end_matches("px").trim().parse::<f32>() {
                            offset_opt = Some(parsed);
                        }
                    }
                    "data-portal-flip" => {
                        flip_opt = Some(!matches!(
                            v.to_ascii_lowercase().as_str(),
                            "false" | "0" | "no" | "off"
                        ));
                    }
                    "data-portal-shift" => {
                        shift_opt = Some(!matches!(
                            v.to_ascii_lowercase().as_str(),
                            "false" | "0" | "no" | "off"
                        ));
                    }
                    "data-portal-padding" => {
                        if let Ok(parsed) = v.trim_end_matches("px").trim().parse::<f32>() {
                            padding_opt = Some(parsed);
                        }
                    }
                    "data-portal-match-width" => {
                        match_width_opt = Some(matches!(
                            v.to_ascii_lowercase().as_str(),
                            "true" | "1" | "yes" | "on"
                        ));
                    }
                    "data-portal-min-width" => {
                        min_width_from_anchor_opt = Some(matches!(
                            v.to_ascii_lowercase().as_str(),
                            "true" | "1" | "yes" | "on"
                        ));
                    }
                    "style" => {
                        inline_style_raw = Some(v);
                    }
                    _ => {}
                }
            }
        }

        if let Some(style_str) = inline_style_raw {
            if anchor_name.is_none() {
                anchor_name = Self::extract_inline_style_decl(style_str, "anchor-name");
            }
            if anchor_target.is_none() {
                anchor_target = Self::extract_inline_style_decl(style_str, "position-anchor");
            }
            if placement_raw.is_none() {
                placement_raw = Self::extract_inline_style_decl(style_str, "position-area")
                    .or_else(|| Self::extract_inline_style_decl(style_str, "inset-area"));
            }
        }

        let anchor_point = match (anchor_x_opt, anchor_y_opt) {
            (Some(x), Some(y)) => Some((x, y)),
            _ => None,
        };

        let portal_anchor = if let Some((x, y)) = anchor_point {
            let placement = placement_raw
                .as_deref()
                .and_then(strata_layout::AnchorPlacement::parse)
                .unwrap_or(strata_layout::AnchorPlacement::BottomStart);
            Some(Box::new(strata_layout::PortalAnchorSpec {
                anchor_id: anchor_target.unwrap_or_default(),
                anchor_point: Some((x, y)),
                placement,
                offset: offset_opt.unwrap_or(0.0),
                flip: flip_opt.unwrap_or(true),
                shift: shift_opt.unwrap_or(true),
                viewport_padding: padding_opt.unwrap_or(8.0),
                match_width: false,
                min_width_from_anchor: false,
            }))
        } else {
            anchor_target.map(|anchor_id| {
                let placement = placement_raw
                    .as_deref()
                    .and_then(strata_layout::AnchorPlacement::parse)
                    .unwrap_or(strata_layout::AnchorPlacement::BottomEnd);
                Box::new(strata_layout::PortalAnchorSpec {
                    anchor_id,
                    anchor_point: None,
                    placement,
                    offset: offset_opt.unwrap_or(4.0),
                    flip: flip_opt.unwrap_or(true),
                    shift: shift_opt.unwrap_or(true),
                    viewport_padding: padding_opt.unwrap_or(8.0),
                    match_width: match_width_opt.unwrap_or(false),
                    min_width_from_anchor: min_width_from_anchor_opt.unwrap_or(false),
                })
            })
        };

        node.element_id = element_id;
        node.anchor_name = anchor_name;
        node.is_top_layer = is_portal_tag || is_portal_attr || portal_anchor.is_some();
        node.portal_anchor = portal_anchor;
    }
}
