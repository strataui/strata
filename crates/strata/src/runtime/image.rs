//! Image decoding, base64 data URI handling, SVG path conversion, and screenshots.

use super::*;

/// Returns the base64 payload of a `data:` URI, if the URI declares base64 encoding.
pub(crate) fn data_uri_base64_payload(src: &str) -> Option<&str> {
    let trimmed = src.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 5 || !bytes[..5].eq_ignore_ascii_case(b"data:") {
        return None;
    }
    let needle = b";base64,";
    bytes
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
        .map(|index| &trimmed[index + needle.len()..])
}

/// Decodes a standard-alphabet base64 payload, ignoring ASCII whitespace.
pub(crate) fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut accumulator: u32 = 0;
    let mut bits: u32 = 0;
    let mut padding = 0usize;
    for &byte in input.as_bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            padding += 1;
            continue;
        }
        if padding > 0 {
            return None;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((accumulator >> bits) as u8);
            accumulator &= (1u32 << bits) - 1;
        }
    }
    if padding > 2 {
        return None;
    }
    Some(out)
}

/// Reads the intrinsic width and height from a PNG signature and IHDR chunk.
pub(crate) fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if bytes.len() < 24 || bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

const MAX_LOCAL_IMAGE_FILE_BYTES: u64 = 32 * 1024 * 1024;
const IMAGE_RESOURCE_CACHE_CAP: usize = 256;

fn percent_decode_uri_path(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            let decoded = ((hi << 4) | lo) as u8;
            if decoded == 0 {
                return None;
            }
            out.push(decoded);
            i += 3;
        } else {
            if bytes[i] == 0 {
                return None;
            }
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Parses a local `file://` URI into a validated absolute `PathBuf`.
///
/// Rejects remote hosts (`file://example.com/...`), NUL bytes, relative paths,
/// and parent-directory (`..`) traversal components.
pub(crate) fn decode_local_file_uri(src: &str) -> Option<std::path::PathBuf> {
    let trimmed = src.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 7 || !bytes[..7].eq_ignore_ascii_case(b"file://") {
        return None;
    }
    let after_scheme = &trimmed[7..];
    let path_part = if after_scheme.starts_with('/') {
        after_scheme
    } else if after_scheme.len() >= 10
        && after_scheme.as_bytes()[..9].eq_ignore_ascii_case(b"localhost")
        && after_scheme.as_bytes()[9] == b'/'
    {
        &after_scheme[9..]
    } else {
        return None;
    };

    let without_query = path_part
        .split_once('?')
        .map(|(p, _)| p)
        .unwrap_or(path_part);
    let without_fragment = without_query
        .split_once('#')
        .map(|(p, _)| p)
        .unwrap_or(without_query);

    let mut decoded = percent_decode_uri_path(without_fragment)?;
    if cfg!(windows) {
        let d = decoded.as_bytes();
        if d.len() >= 3 && d[0] == b'/' && d[1].is_ascii_alphabetic() && d[2] == b':' {
            decoded.remove(0);
        }
    }

    let path = std::path::PathBuf::from(decoded);
    if !path.is_absolute() {
        return None;
    }
    for comp in path.components() {
        if matches!(comp, std::path::Component::ParentDir) {
            return None;
        }
    }
    Some(path)
}

#[derive(Default)]
struct ImageResourceCache {
    tick: u64,
    file_entries: std::collections::HashMap<
        (std::path::PathBuf, u64, u128),
        (u64, strata_layout::ImageResource),
    >,
    data_entries: std::collections::HashMap<String, (u64, strata_layout::ImageResource)>,
}

impl ImageResourceCache {
    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    fn insert_file(
        &mut self,
        key: (std::path::PathBuf, u64, u128),
        res: strata_layout::ImageResource,
    ) {
        if self.file_entries.len() >= IMAGE_RESOURCE_CACHE_CAP {
            if let Some(oldest_key) = self
                .file_entries
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| k.clone())
            {
                self.file_entries.remove(&oldest_key);
            }
        }
        let t = self.next_tick();
        self.file_entries.insert(key, (t, res));
    }

    fn insert_data(&mut self, key: String, res: strata_layout::ImageResource) {
        if self.data_entries.len() >= IMAGE_RESOURCE_CACHE_CAP {
            if let Some(oldest_key) = self
                .data_entries
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| k.clone())
            {
                self.data_entries.remove(&oldest_key);
            }
        }
        let t = self.next_tick();
        self.data_entries.insert(key, (t, res));
    }
}

thread_local! {
    static IMAGE_RESOURCE_CACHE: std::cell::RefCell<ImageResourceCache> =
        std::cell::RefCell::new(ImageResourceCache::default());
}

/// Loads and caches an `ImageResource` from either a base64 `data:` URI or a local `file://` PNG path.
///
/// Repeated lookups for the same source (and unchanged file size/mtime for `file://`) return a
/// cloned `ImageResource` backed by the same `Arc<Vec<u8>>` allocation so renderer decode caches
/// and dirty-tile hashers hit via `Arc::ptr_eq`.
pub(crate) fn load_img_resource(src: &str) -> Option<strata_layout::ImageResource> {
    if let Some(payload) = data_uri_base64_payload(src) {
        let trimmed = src.trim();
        let cached = IMAGE_RESOURCE_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            let tick = cache.next_tick();
            if let Some((entry_tick, res)) = cache.data_entries.get_mut(trimmed) {
                *entry_tick = tick;
                return Some(res.clone());
            }
            None
        });
        if cached.is_some() {
            return cached;
        }
        let decoded = decode_base64(payload)?;
        let (width, height) = png_dimensions(&decoded)?;
        let res = strata_layout::ImageResource {
            data: std::sync::Arc::new(decoded),
            width,
            height,
        };
        IMAGE_RESOURCE_CACHE.with(|cell| {
            cell.borrow_mut()
                .insert_data(trimmed.to_string(), res.clone());
        });
        return Some(res);
    }

    if let Some(path) = decode_local_file_uri(src) {
        let canonical = std::fs::canonicalize(&path).ok()?;
        let meta = std::fs::metadata(&canonical).ok()?;
        if !meta.is_file() {
            return None;
        }
        let file_len = meta.len();
        if !(24..=MAX_LOCAL_IMAGE_FILE_BYTES).contains(&file_len) {
            return None;
        }
        let modified_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let key = (canonical.clone(), file_len, modified_ns);
        let cached = IMAGE_RESOURCE_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            let tick = cache.next_tick();
            if let Some((entry_tick, res)) = cache.file_entries.get_mut(&key) {
                *entry_tick = tick;
                return Some(res.clone());
            }
            None
        });
        if cached.is_some() {
            return cached;
        }
        let bytes = std::fs::read(&canonical).ok()?;
        let (width, height) = png_dimensions(&bytes)?;
        let res = strata_layout::ImageResource {
            data: std::sync::Arc::new(bytes),
            width,
            height,
        };
        IMAGE_RESOURCE_CACHE.with(|cell| {
            cell.borrow_mut().insert_file(key, res.clone());
        });
        return Some(res);
    }

    None
}

impl AppRuntime {
    /// Captures the current surface pixels on the UI thread into an owned buffer so PNG encoding
    /// and base64 serialization can run on a background worker thread without stalling frame presentation.
    #[cfg(feature = "mcp")]
    pub fn mcp_capture_screenshot_buffer(
        &mut self,
    ) -> Result<strata_platform::CapturedSurfaceBuffer, String> {
        let _ = self.compile_display_list_if_dirty();
        let overlay = self.mcp_cursor.as_ref().map(|c| (c, self.cursor_theme()));
        strata_platform::render_to_captured_buffer(
            &self.display_list,
            self.viewport_width.round().max(1.0) as i32,
            self.viewport_height.round().max(1.0) as i32,
            overlay,
        )
    }

    /// Captures a high-resolution PNG screenshot with the active MCP cursor composited.
    #[cfg(feature = "mcp")]
    pub fn mcp_capture_screenshot_png(&mut self) -> Result<Vec<u8>, String> {
        self.mcp_capture_screenshot_buffer()?.encode_png_bytes()
    }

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
    fn parse_svg_url_ref(value: &str) -> Option<(String, Option<strata_style::types::Color>)> {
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

    fn collect_svg_gradients_from_blueprint(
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

    /// Helper function to extract all SVG vector shapes from a blueprint hierarchy.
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
