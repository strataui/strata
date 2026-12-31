use super::super::*;

impl AppRuntime {
    #[inline(never)]
    pub(super) fn try_build_svg_leaf_node(
        blueprint: &NodeBlueprint,
        attributes: &[strata_dom::Attribute],
        style: &mut ComputedStyle,
        entity_id: strata_primitives::EntityId,
    ) -> Option<LayoutNode> {
        let mut view_box = (24.0f32, 24.0f32);
        let mut explicit_svg_w = None;
        let mut explicit_svg_h = None;
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key == "viewBox" {
                    let parts: Vec<f32> = value
                        .split(|c: char| c.is_whitespace() || c == ',')
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| s.parse::<f32>().ok())
                        .collect();
                    if parts.len() >= 4 {
                        view_box = (parts[2], parts[3]);
                    }
                } else if key == "width" {
                    if let Ok(w) = value.trim_end_matches("px").parse::<f32>() {
                        explicit_svg_w = Some(w);
                    }
                } else if key == "height" {
                    if let Ok(h) = value.trim_end_matches("px").parse::<f32>() {
                        explicit_svg_h = Some(h);
                    }
                }
            }
        }

        let svg_items = Self::collect_svg_items_from_blueprint(
            blueprint,
            view_box,
            None,
            None,
            2.0,
            strata_layout::StrokeLineCap::Round,
            strata_layout::StrokeLineJoin::Round,
            Vec::new(),
            strata_layout::FillRule::NonZero,
            style.color,
        );

        if svg_items.is_empty() {
            return None;
        }

        if style.width == Dimension::Auto {
            style.width = Dimension::Px(explicit_svg_w.unwrap_or(if view_box.0 > 24.0 {
                view_box.0.min(80.0)
            } else {
                16.0
            }));
        }
        if style.height == Dimension::Auto {
            style.height = Dimension::Px(explicit_svg_h.unwrap_or(if view_box.1 > 24.0 {
                view_box.1.min(80.0)
            } else {
                16.0
            }));
        }
        Some(LayoutNode::with_svg_items(style.clone(), svg_items).with_entity_id(entity_id))
    }

    /// Standard bullet glyph (`U+2022`) rendered in place of characters for `<input type="password">`.
    pub(crate) const PASSWORD_MASK_CHAR: char = '\u{2022}';

    /// Returns `true` when an element's attributes include `type="password"` (case-insensitive).
    pub(crate) fn is_password_input_attrs(attributes: &[strata_dom::Attribute]) -> bool {
        attributes.iter().any(|attr| {
            matches!(
                attr,
                strata_dom::Attribute::Property { key, value }
                    if key.eq_ignore_ascii_case("type")
                        && value.trim().eq_ignore_ascii_case("password")
            )
        })
    }

    /// Replaces each Unicode scalar value in `text` with [`Self::PASSWORD_MASK_CHAR`] (`•`),
    /// preserving exact 1-to-1 character indexing with `TextInputState`.
    pub(crate) fn mask_password_text(text: &str) -> String {
        let count = text.chars().count();
        let mut masked = String::with_capacity(count * Self::PASSWORD_MASK_CHAR.len_utf8());
        for _ in 0..count {
            masked.push(Self::PASSWORD_MASK_CHAR);
        }
        masked
    }

    #[inline(never)]
    pub(super) fn build_input_leaf_node(
        blueprint: &NodeBlueprint,
        is_textarea: bool,
        attributes: &[strata_dom::Attribute],
        mut style: ComputedStyle,
        entity_id: strata_primitives::EntityId,
    ) -> LayoutNode {
        if style.cursor == strata_style::types::Cursor::Default {
            style.cursor = strata_style::types::Cursor::Text;
        }
        style.white_space = if is_textarea {
            strata_style::types::WhiteSpace::PreWrap
        } else {
            strata_style::types::WhiteSpace::NoWrap
        };
        style.overflow_x = strata_style::types::Overflow::Hidden;
        if is_textarea {
            if style.overflow_y == strata_style::types::Overflow::Visible {
                style.overflow_y = strata_style::types::Overflow::Auto;
            }
        } else {
            style.overflow_y = strata_style::types::Overflow::Hidden;
        }
        let is_password = !is_textarea && Self::is_password_input_attrs(attributes);
        let mut value_text = None;
        let mut placeholder_text = None;
        let mut rows_attr: Option<usize> = None;
        let mut cols_attr: Option<usize> = None;
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key == "value" && !value.is_empty() {
                    value_text = Some(value.clone());
                } else if key == "placeholder" && !value.is_empty() {
                    placeholder_text = Some(value.clone());
                } else if key == "rows" {
                    rows_attr = value.trim().parse::<usize>().ok().filter(|&r| r > 0);
                } else if key == "cols" {
                    cols_attr = value.trim().parse::<usize>().ok().filter(|&c| c > 0);
                }
            }
        }
        if is_textarea && value_text.is_none() {
            let child_text = Self::extract_text_content(blueprint);
            if !child_text.is_empty() {
                value_text = Some(child_text);
            }
        }
        let is_mono = strata_layout::is_monospace_family(style.font_family);
        let char_w = if is_mono {
            style.font_size * 0.60
        } else {
            style.font_size * 0.55
        };
        if style.height == Dimension::Auto {
            let line_count = if is_textarea {
                rows_attr.unwrap_or(3) as f32
            } else {
                1.0
            };
            let text_h = style.font_size * style.line_height * line_count;
            style.height = Dimension::Px(
                text_h
                    + style.padding.top
                    + style.padding.bottom
                    + style.border_width.top
                    + style.border_width.bottom,
            );
        }
        let border_h = style.border_width.left + style.border_width.right;
        if let Some(val) = value_text {
            let display_val = if is_password {
                Self::mask_password_text(&val)
            } else {
                val
            };
            let max_chars = if is_textarea {
                display_val
                    .lines()
                    .map(|l| l.chars().count())
                    .max()
                    .unwrap_or(0)
            } else {
                display_val.chars().count()
            };
            let approx_width = if is_textarea {
                cols_attr
                    .map(|c| c as f32 * char_w)
                    .unwrap_or_else(|| (max_chars as f32 * char_w).max(200.0))
            } else {
                (max_chars as f32 * char_w).max(40.0)
            };
            if style.width == Dimension::Auto && style.flex_grow <= 0.0 {
                style.width = Dimension::Px(
                    approx_width + style.padding.left + style.padding.right + border_h,
                );
            }
            LayoutNode::with_text(style, display_val).with_entity_id(entity_id)
        } else if let Some(ph) = placeholder_text {
            let approx_width = if is_textarea {
                cols_attr
                    .map(|c| c as f32 * char_w)
                    .unwrap_or_else(|| (ph.chars().count() as f32 * char_w).max(200.0))
            } else {
                (ph.chars().count() as f32 * char_w).max(40.0)
            };
            if style.width == Dimension::Auto && style.flex_grow <= 0.0 {
                style.width = Dimension::Px(
                    approx_width + style.padding.left + style.padding.right + border_h,
                );
            }
            style.color = strata_style::types::Color::new(140, 145, 155, 255);
            LayoutNode::with_text(style, ph).with_entity_id(entity_id)
        } else {
            let default_w = if is_textarea {
                cols_attr.map(|c| c as f32 * char_w).unwrap_or(200.0)
            } else {
                60.0
            };
            if style.width == Dimension::Auto && style.flex_grow <= 0.0 {
                style.width =
                    Dimension::Px(default_w + style.padding.left + style.padding.right + border_h);
            }
            LayoutNode::with_text(style, String::new()).with_entity_id(entity_id)
        }
    }

    #[inline(never)]
    pub(super) fn try_build_img_leaf_node(
        attributes: &[strata_dom::Attribute],
        style: &mut ComputedStyle,
        entity_id: strata_primitives::EntityId,
    ) -> Option<LayoutNode> {
        let mut src_value = None;
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key.eq_ignore_ascii_case("src") && !value.is_empty() {
                    src_value = Some(value.as_str());
                }
            }
        }
        let src = src_value?;
        let image = load_img_resource(src)?;
        if style.width == Dimension::Auto {
            style.width = Dimension::Px(image.width as f32);
        }
        if style.height == Dimension::Auto {
            style.height = Dimension::Px(image.height as f32);
        }
        if style.display == Display::Inline {
            style.display = Display::InlineBlock;
        }
        Some(LayoutNode::with_image(style.clone(), image).with_entity_id(entity_id))
    }

    #[inline(never)]
    pub(super) fn apply_canvas3d_sizing_and_check_leaf(
        attributes: &[strata_dom::Attribute],
        children: &[NodeBlueprint],
        style: &mut ComputedStyle,
    ) -> bool {
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key == "width" && style.width == Dimension::Auto {
                    if let Ok(w) = value.trim_end_matches("px").parse::<f32>() {
                        style.width = Dimension::Px(w);
                    }
                } else if key == "height" && style.height == Dimension::Auto {
                    if let Ok(h) = value.trim_end_matches("px").parse::<f32>() {
                        style.height = Dimension::Px(h);
                    }
                }
            }
        }
        let is_declarative_3d_child = |c: &NodeBlueprint| match c {
            NodeBlueprint::Element {
                tag: Tag::Custom(name),
                ..
            } => matches!(
                *name,
                "PerspectiveCamera"
                    | "OrthographicCamera"
                    | "AmbientLight"
                    | "DirectionalLight"
                    | "PointLight"
                    | "Mesh"
                    | "BoxGeometry"
                    | "SphereGeometry"
                    | "PlaneGeometry"
                    | "CylinderGeometry"
                    | "StandardMaterial"
                    | "ShaderMaterial"
            ),
            NodeBlueprint::Empty => true,
            _ => false,
        };
        let has_dom_overlay_children = children.iter().any(|c| !is_declarative_3d_child(c));
        if has_dom_overlay_children {
            return false;
        }
        attributes.iter().any(|a| {
            matches!(a, strata_dom::Attribute::ScenePayload(_))
                || matches!(a, strata_dom::Attribute::Property { key, value } if key == "data-strata-canvas3d" && value == "true")
        }) || children.iter().any(|c| match c {
            NodeBlueprint::Element { .. } => is_declarative_3d_child(c),
            _ => false,
        })
    }

    #[inline(never)]
    pub(crate) fn apply_single_text_inline_intrinsic_sizing(
        style: &mut ComputedStyle,
        children: &[NodeBlueprint],
    ) {
        // Non-replaced `display: inline` elements (e.g. `<span>`, `<a>`, `<label>`)
        // must remain `width: auto; height: auto` so their inline text wraps to
        // whatever width their containing block, flex item (`flex-1 min-w-0`), or
        // grid track resolves to. Only atomic inline containers (`inline-flex` /
        // `inline-block`) that are not flexible (`flex-grow == 0`) or explicitly
        // `min-w-0` should receive eager single-text intrinsic dimensions.
        let is_atomic_inline = matches!(style.display, Display::InlineFlex | Display::InlineBlock);
        let is_flexible_or_min_zero =
            style.flex_grow > 0.0 || matches!(style.min_width, Dimension::Px(px) if px == 0.0);
        if is_atomic_inline
            && !is_flexible_or_min_zero
            && style.width == Dimension::Auto
            && children.len() == 1
        {
            let single_text: Option<std::borrow::Cow<'_, str>> = match &children[0] {
                NodeBlueprint::Text(t) => Some(std::borrow::Cow::Borrowed(t.as_str())),
                NodeBlueprint::DynamicText(dyn_fn) => Some(std::borrow::Cow::Owned(dyn_fn())),
                _ => None,
            };
            if let Some(t) = single_text {
                let is_mono = strata_layout::is_monospace_family(style.font_family);
                let (text_w, raw_h) = strata_layout::measure_text_bounds_styled_with_family(
                    &t,
                    style.font_size,
                    style.line_height,
                    None,
                    is_mono,
                    style.font_family,
                    style.font_weight,
                    style.font_style,
                );
                let total_w = (text_w
                    + style.padding.left
                    + style.padding.right
                    + style.border_width.left
                    + style.border_width.right)
                    .ceil();
                style.width = Dimension::Px(total_w);
                if style.height == Dimension::Auto {
                    let total_h = raw_h
                        + style.padding.top
                        + style.padding.bottom
                        + style.border_width.top
                        + style.border_width.bottom;
                    style.height = Dimension::Px(total_h);
                }
            }
        }
    }
}
