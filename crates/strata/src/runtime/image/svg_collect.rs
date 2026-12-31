use super::super::*;

impl AppRuntime {
    /// Helper function to extract all SVG vector shapes from a blueprint hierarchy.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn collect_svg_items_from_blueprint(
        blueprint: &NodeBlueprint,
        default_view_box: (f32, f32),
        inherited_stroke: Option<strata_style::types::Color>,
        inherited_fill: Option<strata_style::types::Color>,
        inherited_stroke_width: f32,
        inherited_linecap: strata_layout::StrokeLineCap,
        inherited_linejoin: strata_layout::StrokeLineJoin,
        inherited_dasharray: Vec<f32>,
        inherited_fill_rule: strata_layout::FillRule,
        parent_color: strata_style::types::Color,
    ) -> Vec<strata_layout::SvgItem> {
        let mut gradients = std::collections::HashMap::new();
        let mut href_links = Vec::new();
        Self::collect_svg_gradients_from_blueprint(
            blueprint,
            default_view_box,
            parent_color,
            &mut gradients,
            &mut href_links,
        );
        for (grad_id, target_id) in href_links {
            if let Some(target_stops) = gradients.get(&target_id).map(|g| g.stops.clone()) {
                if let Some(grad) = gradients.get_mut(&grad_id) {
                    if grad.stops.is_empty() {
                        grad.stops = target_stops;
                    }
                }
            }
        }
        Self::collect_svg_items_with_transform(
            blueprint,
            default_view_box,
            inherited_stroke,
            inherited_fill,
            None,
            None,
            false,
            false,
            inherited_stroke_width,
            inherited_linecap,
            inherited_linejoin,
            inherited_dasharray,
            inherited_fill_rule,
            parent_color,
            (0.0, default_view_box.0 * 0.5, default_view_box.1 * 0.5),
            &gradients,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn collect_svg_items_with_transform(
        blueprint: &NodeBlueprint,
        default_view_box: (f32, f32),
        inherited_stroke: Option<strata_style::types::Color>,
        inherited_fill: Option<strata_style::types::Color>,
        inherited_stroke_gradient: Option<strata_layout::SvgLinearGradient>,
        inherited_fill_gradient: Option<strata_layout::SvgLinearGradient>,
        inherited_stroke_is_current: bool,
        inherited_fill_is_current: bool,
        inherited_stroke_width: f32,
        inherited_linecap: strata_layout::StrokeLineCap,
        inherited_linejoin: strata_layout::StrokeLineJoin,
        inherited_dasharray: Vec<f32>,
        inherited_fill_rule: strata_layout::FillRule,
        parent_color: strata_style::types::Color,
        inherited_rotation: (f32, f32, f32),
        gradients: &std::collections::HashMap<String, strata_layout::SvgLinearGradient>,
    ) -> Vec<strata_layout::SvgItem> {
        let mut items = Vec::new();
        match blueprint {
            NodeBlueprint::Element {
                tag,
                attributes,
                children,
                ..
            } => {
                // Skip non-rendering definition & metadata subtrees (<defs>, <linearGradient>, <stop>, etc.)
                if let Tag::Custom(name) = tag {
                    if name.eq_ignore_ascii_case("defs")
                        || name.eq_ignore_ascii_case("lineargradient")
                        || name.eq_ignore_ascii_case("radialgradient")
                        || name.eq_ignore_ascii_case("stop")
                        || name.eq_ignore_ascii_case("title")
                        || name.eq_ignore_ascii_case("desc")
                        || name.eq_ignore_ascii_case("metadata")
                        || name.eq_ignore_ascii_case("clippath")
                        || name.eq_ignore_ascii_case("mask")
                        || name.eq_ignore_ascii_case("pattern")
                    {
                        return items;
                    }
                }

                let mut d = None;
                let mut stroke = inherited_stroke;
                let mut fill = inherited_fill;
                let mut stroke_gradient = inherited_stroke_gradient;
                let mut fill_gradient = inherited_fill_gradient;
                let mut stroke_is_current = inherited_stroke_is_current;
                let mut fill_is_current = inherited_fill_is_current;
                let mut stroke_width = inherited_stroke_width;
                let mut stroke_linecap = inherited_linecap;
                let mut stroke_linejoin = inherited_linejoin;
                let mut stroke_dasharray = inherited_dasharray.clone();
                let mut fill_rule = inherited_fill_rule;
                let mut rotation = inherited_rotation;

                let mut x1 = 0.0f32;
                let mut y1 = 0.0f32;
                let mut x2 = 0.0f32;
                let mut y2 = 0.0f32;
                let mut has_line = false;

                let mut cx = 0.0f32;
                let mut cy = 0.0f32;
                let mut r = 0.0f32;
                let mut rx = 0.0f32;
                let mut ry = 0.0f32;
                let mut has_circle = false;
                let mut has_ellipse = false;

                let mut rect_x = 0.0f32;
                let mut rect_y = 0.0f32;
                let mut rect_w = 0.0f32;
                let mut rect_h = 0.0f32;
                let mut rect_rx = 0.0f32;
                let mut has_rect = false;

                let mut points = None;
                let is_polygon = match tag {
                    Tag::Custom(s) => *s == "polygon",
                    _ => false,
                };
                let is_rect_tag = match tag {
                    Tag::Custom(s) => *s == "rect",
                    _ => false,
                };
                let is_text_tag = match tag {
                    Tag::Custom(s) => matches!(*s, "text" | "tspan"),
                    _ => false,
                };
                let mut text_dx = 0.0f32;
                let mut text_dy = 0.0f32;
                let mut text_font_size = 12.0f32;
                let mut text_font_weight = strata_style::types::FontWeight::Normal;
                let mut text_anchor = strata_style::TextAlign::Left;

                for attr in attributes {
                    if let strata_dom::Attribute::Property { key, value } = attr {
                        match key.as_str() {
                            "d" => d = Some(value.clone()),
                            "stroke" => {
                                let v = value.trim();
                                if let Some((id, fallback)) = Self::parse_svg_url_ref(v) {
                                    if let Some(grad) = gradients.get(&id) {
                                        stroke_gradient = Some(grad.clone());
                                        stroke = None;
                                        stroke_is_current = false;
                                    } else {
                                        stroke_gradient = None;
                                        stroke = fallback;
                                        stroke_is_current = false;
                                    }
                                } else if v.eq_ignore_ascii_case("currentcolor") {
                                    stroke = Some(parent_color);
                                    stroke_gradient = None;
                                    stroke_is_current = true;
                                } else if v.eq_ignore_ascii_case("none") {
                                    stroke = None;
                                    stroke_gradient = None;
                                    stroke_is_current = false;
                                } else if let Some(c) = Self::parse_svg_color_attr(v) {
                                    stroke = Some(c);
                                    stroke_gradient = None;
                                    stroke_is_current = false;
                                }
                            }
                            "fill" => {
                                let v = value.trim();
                                if let Some((id, fallback)) = Self::parse_svg_url_ref(v) {
                                    if let Some(grad) = gradients.get(&id) {
                                        fill_gradient = Some(grad.clone());
                                        fill = None;
                                        fill_is_current = false;
                                    } else {
                                        fill_gradient = None;
                                        fill = fallback;
                                        fill_is_current = false;
                                    }
                                } else if v.eq_ignore_ascii_case("currentcolor") {
                                    fill = Some(parent_color);
                                    fill_gradient = None;
                                    fill_is_current = true;
                                } else if v.eq_ignore_ascii_case("none") {
                                    fill = None;
                                    fill_gradient = None;
                                    fill_is_current = false;
                                } else if let Some(c) = Self::parse_svg_color_attr(v) {
                                    fill = Some(c);
                                    fill_gradient = None;
                                    fill_is_current = false;
                                }
                            }
                            "transform" => {
                                let trimmed = value.trim();
                                if let Some(inner) = trimmed
                                    .strip_prefix("rotate(")
                                    .and_then(|s| s.strip_suffix(')'))
                                {
                                    let nums: Vec<f32> = inner
                                        .replace(',', " ")
                                        .split_whitespace()
                                        .filter_map(|s| s.parse::<f32>().ok())
                                        .collect();
                                    if let Some(&deg) = nums.first() {
                                        let rcx = nums
                                            .get(1)
                                            .copied()
                                            .unwrap_or(default_view_box.0 * 0.5);
                                        let rcy = nums
                                            .get(2)
                                            .copied()
                                            .unwrap_or(default_view_box.1 * 0.5);
                                        rotation = (rotation.0 + deg, rcx, rcy);
                                    }
                                }
                            }
                            "stroke-width" => {
                                if let Ok(w) = value.parse::<f32>() {
                                    stroke_width = w;
                                }
                            }
                            "stroke-linecap" => match value.as_str() {
                                "round" => stroke_linecap = strata_layout::StrokeLineCap::Round,
                                "square" => stroke_linecap = strata_layout::StrokeLineCap::Square,
                                "butt" => stroke_linecap = strata_layout::StrokeLineCap::Butt,
                                _ => {}
                            },
                            "stroke-linejoin" => match value.as_str() {
                                "round" => stroke_linejoin = strata_layout::StrokeLineJoin::Round,
                                "bevel" => stroke_linejoin = strata_layout::StrokeLineJoin::Bevel,
                                "miter" => stroke_linejoin = strata_layout::StrokeLineJoin::Miter,
                                _ => {}
                            },
                            "stroke-dasharray" => {
                                stroke_dasharray = value
                                    .replace(',', " ")
                                    .split_whitespace()
                                    .filter_map(|s| s.parse::<f32>().ok())
                                    .collect();
                            }
                            "fill-rule" => match value.as_str() {
                                "evenodd" => fill_rule = strata_layout::FillRule::EvenOdd,
                                "nonzero" => fill_rule = strata_layout::FillRule::NonZero,
                                _ => {}
                            },
                            "points" => points = Some(value.clone()),
                            "x1" => {
                                x1 = value.parse().unwrap_or(0.0);
                                has_line = true;
                            }
                            "y1" => {
                                y1 = value.parse().unwrap_or(0.0);
                                has_line = true;
                            }
                            "x2" => {
                                x2 = value.parse().unwrap_or(0.0);
                                has_line = true;
                            }
                            "y2" => {
                                y2 = value.parse().unwrap_or(0.0);
                                has_line = true;
                            }
                            "cx" => {
                                cx = value.parse().unwrap_or(0.0);
                            }
                            "cy" => {
                                cy = value.parse().unwrap_or(0.0);
                            }
                            "r" => {
                                r = value.parse().unwrap_or(0.0);
                                has_circle = true;
                            }
                            "rx" => {
                                let v = value.parse().unwrap_or(0.0);
                                rx = v;
                                rect_rx = v;
                            }
                            "ry" => {
                                ry = value.parse().unwrap_or(0.0);
                                has_ellipse = true;
                            }
                            "x" => {
                                rect_x = value.trim_end_matches("px").parse().unwrap_or(0.0);
                            }
                            "y" => {
                                rect_y = value.trim_end_matches("px").parse().unwrap_or(0.0);
                            }
                            "dx" => {
                                text_dx = value.trim_end_matches("px").parse().unwrap_or(0.0);
                            }
                            "dy" => {
                                text_dy = value.trim_end_matches("px").parse().unwrap_or(0.0);
                            }
                            "font-size" | "fontSize" => {
                                if let Ok(fs) = value.trim().trim_end_matches("px").parse::<f32>() {
                                    text_font_size = fs.max(1.0);
                                }
                            }
                            "font-weight" | "fontWeight" => {
                                text_font_weight = match value.trim().to_ascii_lowercase().as_str()
                                {
                                    "bold" | "700" | "800" | "900" => {
                                        strata_style::types::FontWeight::Bold
                                    }
                                    "semibold" | "600" => strata_style::types::FontWeight::SemiBold,
                                    "medium" | "500" => strata_style::types::FontWeight::Medium,
                                    _ => strata_style::types::FontWeight::Normal,
                                };
                            }
                            "text-anchor" | "textAnchor" => {
                                text_anchor = match value.trim().to_ascii_lowercase().as_str() {
                                    "middle" => strata_style::TextAlign::Center,
                                    "end" => strata_style::TextAlign::Right,
                                    _ => strata_style::TextAlign::Left,
                                };
                            }
                            "width" => {
                                rect_w = value.parse().unwrap_or(0.0);
                                has_rect = true;
                            }
                            "height" => {
                                rect_h = value.parse().unwrap_or(0.0);
                                has_rect = true;
                            }
                            _ => {}
                        }
                    }
                }

                if is_text_tag {
                    let mut text_content = String::new();
                    for child in children {
                        match child {
                            NodeBlueprint::Text(t) => text_content.push_str(t),
                            NodeBlueprint::DynamicText(f) => {
                                text_content.push_str(&f());
                            }
                            _ => {}
                        }
                    }
                    if !text_content.is_empty() {
                        let resolved_fill = fill.or(stroke).or(Some(parent_color));
                        let resolved_is_current =
                            fill_is_current || (fill.is_none() && stroke.is_none());
                        items.push(strata_layout::SvgItem {
                            path_data: String::new(),
                            text: Some(strata_layout::SvgTextData {
                                content: text_content,
                                x: rect_x + text_dx,
                                y: rect_y + text_dy,
                                font_size: text_font_size,
                                font_weight: text_font_weight,
                                text_anchor,
                            }),
                            stroke_color: stroke,
                            fill_color: resolved_fill,
                            fill_gradient: fill_gradient.clone(),
                            stroke_gradient: stroke_gradient.clone(),
                            stroke_is_current_color: stroke_is_current,
                            fill_is_current_color: resolved_is_current,
                            stroke_width,
                            stroke_linecap,
                            stroke_linejoin,
                            stroke_dasharray: stroke_dasharray.clone(),
                            fill_rule,
                            view_box: default_view_box,
                        });
                    }
                } else if let Some(path_str) = d {
                    items.push(strata_layout::SvgItem {
                        path_data: path_str,
                        text: None,
                        stroke_color: stroke,
                        fill_color: fill,
                        fill_gradient: fill_gradient.clone(),
                        stroke_gradient: stroke_gradient.clone(),
                        stroke_is_current_color: stroke_is_current,
                        fill_is_current_color: fill_is_current,
                        stroke_width,
                        stroke_linecap,
                        stroke_linejoin,
                        stroke_dasharray: stroke_dasharray.clone(),
                        fill_rule,
                        view_box: default_view_box,
                    });
                } else if let Some(pts) = points {
                    if let Some(poly_path) = Self::parse_points_to_path(&pts, is_polygon) {
                        items.push(strata_layout::SvgItem {
                            path_data: poly_path,
                            text: None,
                            stroke_color: stroke,
                            fill_color: fill,
                            fill_gradient: fill_gradient.clone(),
                            stroke_gradient: stroke_gradient.clone(),
                            stroke_is_current_color: stroke_is_current,
                            fill_is_current_color: fill_is_current,
                            stroke_width,
                            stroke_linecap,
                            stroke_linejoin,
                            stroke_dasharray: stroke_dasharray.clone(),
                            fill_rule,
                            view_box: default_view_box,
                        });
                    }
                } else if has_line {
                    let has_explicit_stroke = stroke.is_some() || stroke_gradient.is_some();
                    items.push(strata_layout::SvgItem {
                        path_data: format!("M {} {} L {} {}", x1, y1, x2, y2),
                        text: None,
                        stroke_color: if has_explicit_stroke {
                            stroke
                        } else {
                            Some(parent_color)
                        },
                        fill_color: None,
                        fill_gradient: None,
                        stroke_gradient: stroke_gradient.clone(),
                        stroke_is_current_color: stroke_is_current || !has_explicit_stroke,
                        fill_is_current_color: false,
                        stroke_width,
                        stroke_linecap,
                        stroke_linejoin,
                        stroke_dasharray: stroke_dasharray.clone(),
                        fill_rule,
                        view_box: default_view_box,
                    });
                } else if has_circle && r > 0.0 {
                    items.push(strata_layout::SvgItem {
                        path_data: Self::ellipse_to_cubic_bezier_path(
                            cx, cy, r, r, rotation.0, rotation.1, rotation.2,
                        ),
                        text: None,
                        stroke_color: stroke,
                        fill_color: fill,
                        fill_gradient: fill_gradient.clone(),
                        stroke_gradient: stroke_gradient.clone(),
                        stroke_is_current_color: stroke_is_current,
                        fill_is_current_color: fill_is_current,
                        stroke_width,
                        stroke_linecap,
                        stroke_linejoin,
                        stroke_dasharray: stroke_dasharray.clone(),
                        fill_rule,
                        view_box: default_view_box,
                    });
                } else if has_ellipse && rx > 0.0 && ry > 0.0 {
                    items.push(strata_layout::SvgItem {
                        path_data: Self::ellipse_to_cubic_bezier_path(
                            cx, cy, rx, ry, rotation.0, rotation.1, rotation.2,
                        ),
                        text: None,
                        stroke_color: stroke,
                        fill_color: fill,
                        fill_gradient: fill_gradient.clone(),
                        stroke_gradient: stroke_gradient.clone(),
                        stroke_is_current_color: stroke_is_current,
                        fill_is_current_color: fill_is_current,
                        stroke_width,
                        stroke_linecap,
                        stroke_linejoin,
                        stroke_dasharray: stroke_dasharray.clone(),
                        fill_rule,
                        view_box: default_view_box,
                    });
                } else if is_rect_tag && has_rect && rect_w > 0.0 && rect_h > 0.0 {
                    let rect_path = if rect_rx > 0.0 {
                        const K: f32 = 0.552_284_8;
                        let r = rect_rx.min(rect_w * 0.5).min(rect_h * 0.5);
                        let x0 = rect_x;
                        let y0 = rect_y;
                        let x1 = rect_x + rect_w;
                        let y1 = rect_y + rect_h;
                        let c = r * (1.0 - K);
                        format!(
                            "M {:.3} {:.3} L {:.3} {:.3} C {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} L {:.3} {:.3} C {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} L {:.3} {:.3} C {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} L {:.3} {:.3} C {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} Z",
                            x0 + r, y0,
                            x1 - r, y0,
                            x1 - c, y0, x1, y0 + c, x1, y0 + r,
                            x1, y1 - r,
                            x1, y1 - c, x1 - c, y1, x1 - r, y1,
                            x0 + r, y1,
                            x0 + c, y1, x0, y1 - c, x0, y1 - r,
                            x0, y0 + r,
                            x0, y0 + c, x0 + c, y0, x0 + r, y0,
                        )
                    } else {
                        format!(
                            "M {} {} h {} v {} h {} Z",
                            rect_x, rect_y, rect_w, rect_h, -rect_w
                        )
                    };
                    items.push(strata_layout::SvgItem {
                        path_data: rect_path,
                        text: None,
                        stroke_color: stroke,
                        fill_color: fill,
                        fill_gradient: fill_gradient.clone(),
                        stroke_gradient: stroke_gradient.clone(),
                        stroke_is_current_color: stroke_is_current,
                        fill_is_current_color: fill_is_current,
                        stroke_width,
                        stroke_linecap,
                        stroke_linejoin,
                        stroke_dasharray: stroke_dasharray.clone(),
                        fill_rule,
                        view_box: default_view_box,
                    });
                }

                // Recurse for children (e.g. <g>, <text><tspan>, or nested paths)
                for child in children {
                    let child_items = Self::collect_svg_items_with_transform(
                        child,
                        default_view_box,
                        stroke,
                        fill,
                        stroke_gradient.clone(),
                        fill_gradient.clone(),
                        stroke_is_current,
                        fill_is_current,
                        stroke_width,
                        stroke_linecap,
                        stroke_linejoin,
                        stroke_dasharray.clone(),
                        fill_rule,
                        parent_color,
                        rotation,
                        gradients,
                    );
                    items.extend(child_items);
                }
            }
            NodeBlueprint::Fragment(children) => {
                for child in children {
                    let child_items = Self::collect_svg_items_with_transform(
                        child,
                        default_view_box,
                        inherited_stroke,
                        inherited_fill,
                        inherited_stroke_gradient.clone(),
                        inherited_fill_gradient.clone(),
                        inherited_stroke_is_current,
                        inherited_fill_is_current,
                        inherited_stroke_width,
                        inherited_linecap,
                        inherited_linejoin,
                        inherited_dasharray.clone(),
                        inherited_fill_rule,
                        parent_color,
                        inherited_rotation,
                        gradients,
                    );
                    items.extend(child_items);
                }
            }
            _ => {}
        }
        items
    }
}
