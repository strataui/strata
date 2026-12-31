use super::super::*;

impl AppRuntime {
    /// Helper to convert SVG points attribute into path commands.
    pub(crate) fn parse_points_to_path(points_str: &str, closed: bool) -> Option<String> {
        let coords: Vec<f32> = points_str
            .replace(',', " ")
            .split_whitespace()
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        if coords.len() < 2 {
            return None;
        }
        let mut path = format!("M {} {}", coords[0], coords[1]);
        for chunk in coords[2..].chunks(2) {
            if chunk.len() == 2 {
                path.push_str(&format!(" L {} {}", chunk[0], chunk[1]));
            }
        }
        if closed {
            path.push_str(" Z");
        }
        Some(path)
    }

    /// Helper to parse a color or CSS `var(--token, fallback)` string.
    pub(crate) fn parse_svg_color_attr(value: &str) -> Option<strata_style::types::Color> {
        let trimmed = value.trim();
        if let Some(inner) = trimmed
            .strip_prefix("var(")
            .and_then(|s| s.strip_suffix(')'))
        {
            if let Some((_, fallback)) = inner.split_once(',') {
                return strata_style::parser::parse_color(fallback.trim());
            }
        }
        strata_style::parser::parse_color(trimmed)
    }

    /// Converts a possibly-rotated ellipse (or circle when rx == ry) into an exact 4-segment cubic Bezier SVG path.
    pub(crate) fn ellipse_to_cubic_bezier_path(
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        rot_deg: f32,
        rot_cx: f32,
        rot_cy: f32,
    ) -> String {
        const KAPPA: f32 = 0.552_284_8;
        let theta = rot_deg.to_radians();
        let cos_t = theta.cos();
        let sin_t = theta.sin();

        // Rotate ellipse center around (rot_cx, rot_cy) if needed
        let dx = cx - rot_cx;
        let dy = cy - rot_cy;
        let ecx = rot_cx + dx * cos_t - dy * sin_t;
        let ecy = rot_cy + dx * sin_t + dy * cos_t;

        // Semi-axis vectors in rotated frame
        let ux = rx * cos_t;
        let uy = rx * sin_t;
        let vx = -ry * sin_t;
        let vy = ry * cos_t;

        let p0 = (ecx + ux, ecy + uy);
        let p1 = (ecx + vx, ecy + vy);
        let p2 = (ecx - ux, ecy - uy);
        let p3 = (ecx - vx, ecy - vy);

        let c0_1 = (p0.0 + KAPPA * vx, p0.1 + KAPPA * vy);
        let c0_2 = (p1.0 + KAPPA * ux, p1.1 + KAPPA * uy);

        let c1_1 = (p1.0 - KAPPA * ux, p1.1 - KAPPA * uy);
        let c1_2 = (p2.0 + KAPPA * vx, p2.1 + KAPPA * vy);

        let c2_1 = (p2.0 - KAPPA * vx, p2.1 - KAPPA * vy);
        let c2_2 = (p3.0 - KAPPA * ux, p3.1 - KAPPA * uy);

        let c3_1 = (p3.0 + KAPPA * ux, p3.1 + KAPPA * uy);
        let c3_2 = (p0.0 - KAPPA * vx, p0.1 - KAPPA * vy);

        format!(
            "M {:.3} {:.3} C {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} C {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} C {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} C {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} Z",
            p0.0, p0.1,
            c0_1.0, c0_1.1, c0_2.0, c0_2.1, p1.0, p1.1,
            c1_1.0, c1_1.1, c1_2.0, c1_2.1, p2.0, p2.1,
            c2_1.0, c2_1.1, c2_2.0, c2_2.1, p3.0, p3.1,
            c3_1.0, c3_1.1, c3_2.0, c3_2.1, p0.0, p0.1,
        )
    }

    /// Parses an SVG `url(#id)` paint reference (supporting optional quotes and fallback color).
    pub(super) fn parse_svg_url_ref(value: &str) -> Option<(String, Option<strata_style::types::Color>)> {
        let trimmed = value.trim();
        let rest = if trimmed.len() >= 4 && trimmed[..4].eq_ignore_ascii_case("url(") {
            &trimmed[4..]
        } else {
            return None;
        };
        let close_idx = rest.find(')')?;
        let raw_inner = rest[..close_idx].trim();
        let unquoted = raw_inner
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| {
                raw_inner
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
            })
            .unwrap_or(raw_inner)
            .trim();
        let id = unquoted.strip_prefix('#')?.trim();
        if id.is_empty() {
            return None;
        }
        let trailing = rest[close_idx + 1..].trim();
        let fallback = if trailing.is_empty() || trailing.eq_ignore_ascii_case("none") {
            None
        } else {
            Self::parse_svg_color_attr(trailing)
        };
        Some((id.to_string(), fallback))
    }

    fn parse_svg_gradient_coord(
        value: &str,
        units: strata_layout::SvgGradientUnits,
        axis_extent: f32,
    ) -> Option<f32> {
        let trimmed = value.trim();
        if let Some(pct_str) = trimmed.strip_suffix('%') {
            let pct = pct_str.trim().parse::<f32>().ok()?;
            let frac = pct / 100.0;
            Some(match units {
                strata_layout::SvgGradientUnits::ObjectBoundingBox => frac,
                strata_layout::SvgGradientUnits::UserSpaceOnUse => frac * axis_extent,
            })
        } else {
            trimmed.trim_end_matches("px").trim().parse::<f32>().ok()
        }
    }

    fn parse_svg_stop_offset(value: &str) -> Option<f32> {
        let trimmed = value.trim();
        if let Some(pct_str) = trimmed.strip_suffix('%') {
            let pct = pct_str.trim().parse::<f32>().ok()?;
            Some((pct / 100.0).clamp(0.0, 1.0))
        } else {
            let v = trimmed.parse::<f32>().ok()?;
            Some(v.clamp(0.0, 1.0))
        }
    }

    fn collect_svg_gradient_stops(
        children: &[NodeBlueprint],
        parent_color: strata_style::types::Color,
        stops: &mut Vec<strata_layout::SvgGradientStop>,
    ) {
        for child in children {
            match child {
                NodeBlueprint::Element {
                    tag: Tag::Custom(name),
                    attributes,
                    ..
                } if name.eq_ignore_ascii_case("stop") => {
                    let mut offset = 0.0f32;
                    let mut stop_color = strata_style::types::Color::rgba(0, 0, 0, 255);
                    let mut stop_opacity = 1.0f32;
                    for attr in attributes {
                        if let strata_dom::Attribute::Property { key, value } = attr {
                            match key.as_str() {
                                "offset" => {
                                    if let Some(o) = Self::parse_svg_stop_offset(value) {
                                        offset = o;
                                    }
                                }
                                "stop-color" | "stopColor" => {
                                    let v = value.trim();
                                    if v.eq_ignore_ascii_case("currentcolor") {
                                        stop_color = parent_color;
                                    } else if let Some(c) = Self::parse_svg_color_attr(v) {
                                        stop_color = c;
                                    }
                                }
                                "stop-opacity" | "stopOpacity" => {
                                    if let Ok(op) = value.trim().parse::<f32>() {
                                        stop_opacity = op.clamp(0.0, 1.0);
                                    }
                                }
                                "style" => {
                                    for decl in value.split(';') {
                                        if let Some((prop, val)) = decl.split_once(':') {
                                            let p = prop.trim();
                                            let v = val.trim();
                                            if p.eq_ignore_ascii_case("stop-color") {
                                                if v.eq_ignore_ascii_case("currentcolor") {
                                                    stop_color = parent_color;
                                                } else if let Some(c) =
                                                    Self::parse_svg_color_attr(v)
                                                {
                                                    stop_color = c;
                                                }
                                            } else if p.eq_ignore_ascii_case("stop-opacity") {
                                                if let Ok(op) = v.parse::<f32>() {
                                                    stop_opacity = op.clamp(0.0, 1.0);
                                                }
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    let final_a = (stop_color.a() * stop_opacity).clamp(0.0, 1.0);
                    stops.push(strata_layout::SvgGradientStop {
                        offset,
                        color: strata_style::types::Color::from_f32(
                            stop_color.r(),
                            stop_color.g(),
                            stop_color.b(),
                            final_a,
                        ),
                    });
                }
                NodeBlueprint::Fragment(inner) => {
                    Self::collect_svg_gradient_stops(inner, parent_color, stops);
                }
                _ => {}
            }
        }
    }

    pub(super) fn collect_svg_gradients_from_blueprint(
        blueprint: &NodeBlueprint,
        default_view_box: (f32, f32),
        parent_color: strata_style::types::Color,
        out: &mut std::collections::HashMap<String, strata_layout::SvgLinearGradient>,
        href_links: &mut Vec<(String, String)>,
    ) {
        match blueprint {
            NodeBlueprint::Element {
                tag,
                attributes,
                children,
                ..
            } => {
                if let Tag::Custom(name) = tag {
                    if name.eq_ignore_ascii_case("lineargradient") {
                        let mut id: Option<String> = None;
                        let mut units = strata_layout::SvgGradientUnits::ObjectBoundingBox;
                        let mut spread = strata_layout::SvgSpreadMethod::Pad;
                        let mut raw_x1: Option<&str> = None;
                        let mut raw_y1: Option<&str> = None;
                        let mut raw_x2: Option<&str> = None;
                        let mut raw_y2: Option<&str> = None;
                        let mut href: Option<String> = None;

                        for attr in attributes {
                            if let strata_dom::Attribute::Property { key, value } = attr {
                                match key.as_str() {
                                    "id" => {
                                        let trimmed = value.trim();
                                        if !trimmed.is_empty() {
                                            id = Some(trimmed.to_string());
                                        }
                                    }
                                    "gradientUnits" | "gradient-units" => {
                                        if value.trim().eq_ignore_ascii_case("userspaceonuse") {
                                            units = strata_layout::SvgGradientUnits::UserSpaceOnUse;
                                        } else {
                                            units =
                                                strata_layout::SvgGradientUnits::ObjectBoundingBox;
                                        }
                                    }
                                    "spreadMethod" | "spread-method" => {
                                        let v = value.trim();
                                        if v.eq_ignore_ascii_case("reflect") {
                                            spread = strata_layout::SvgSpreadMethod::Reflect;
                                        } else if v.eq_ignore_ascii_case("repeat") {
                                            spread = strata_layout::SvgSpreadMethod::Repeat;
                                        } else {
                                            spread = strata_layout::SvgSpreadMethod::Pad;
                                        }
                                    }
                                    "x1" => raw_x1 = Some(value.as_str()),
                                    "y1" => raw_y1 = Some(value.as_str()),
                                    "x2" => raw_x2 = Some(value.as_str()),
                                    "y2" => raw_y2 = Some(value.as_str()),
                                    "href" | "xlink:href" => {
                                        if let Some(target) = value.trim().strip_prefix('#') {
                                            if !target.is_empty() {
                                                href = Some(target.to_string());
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }

                        if let Some(grad_id) = id {
                            let default_x2 = match units {
                                strata_layout::SvgGradientUnits::ObjectBoundingBox => 1.0,
                                strata_layout::SvgGradientUnits::UserSpaceOnUse => {
                                    default_view_box.0
                                }
                            };
                            let x1 = raw_x1
                                .and_then(|v| {
                                    Self::parse_svg_gradient_coord(v, units, default_view_box.0)
                                })
                                .unwrap_or(0.0);
                            let y1 = raw_y1
                                .and_then(|v| {
                                    Self::parse_svg_gradient_coord(v, units, default_view_box.1)
                                })
                                .unwrap_or(0.0);
                            let x2 = raw_x2
                                .and_then(|v| {
                                    Self::parse_svg_gradient_coord(v, units, default_view_box.0)
                                })
                                .unwrap_or(default_x2);
                            let y2 = raw_y2
                                .and_then(|v| {
                                    Self::parse_svg_gradient_coord(v, units, default_view_box.1)
                                })
                                .unwrap_or(0.0);

                            let mut stops = Vec::new();
                            Self::collect_svg_gradient_stops(children, parent_color, &mut stops);
                            stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));

                            if stops.is_empty() {
                                if let Some(target_id) = href {
                                    href_links.push((grad_id.clone(), target_id));
                                }
                            }

                            out.insert(
                                grad_id,
                                strata_layout::SvgLinearGradient {
                                    x1,
                                    y1,
                                    x2,
                                    y2,
                                    units,
                                    spread,
                                    stops,
                                },
                            );
                        }
                        return;
                    }
                }
                for child in children {
                    Self::collect_svg_gradients_from_blueprint(
                        child,
                        default_view_box,
                        parent_color,
                        out,
                        href_links,
                    );
                }
            }
            NodeBlueprint::Fragment(children) => {
                for child in children {
                    Self::collect_svg_gradients_from_blueprint(
                        child,
                        default_view_box,
                        parent_color,
                        out,
                        href_links,
                    );
                }
            }
            _ => {}
        }
    }
}
