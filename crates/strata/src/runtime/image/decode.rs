use super::super::*;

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
}
