use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Errors occurring during HTTP fetch requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    InvalidUrl(String),
    NetworkError(String),
    Timeout(String),
    Aborted,
    IoError(String),
    SerializationError(String),
    CorsError(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(s) => write!(f, "Invalid URL: {s}"),
            Self::NetworkError(s) => write!(f, "Network error: {s}"),
            Self::Timeout(s) => write!(f, "Request timed out: {s}"),
            Self::Aborted => write!(f, "Request was aborted by AbortController"),
            Self::IoError(s) => write!(f, "I/O error: {s}"),
            Self::SerializationError(s) => write!(f, "Serialization error: {s}"),
            Self::CorsError(s) => write!(f, "CORS error: {s}"),
        }
    }
}

impl std::error::Error for FetchError {}

/// W3C AbortSignal signaling cancellation of asynchronous requests.
#[derive(Clone, Default)]
pub struct AbortSignal {
    aborted: Arc<AtomicBool>,
}

impl AbortSignal {
    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }
}

/// W3C AbortController used to cancel in-flight network requests.
#[derive(Default)]
pub struct AbortController {
    signal: AbortSignal,
}

impl AbortController {
    pub fn new() -> Self {
        Self {
            signal: AbortSignal::default(),
        }
    }

    pub fn signal(&self) -> AbortSignal {
        self.signal.clone()
    }

    pub fn abort(&self) {
        self.signal.aborted.store(true, Ordering::SeqCst);
    }
}

/// Case-insensitive HTTP Header map conforming to W3C Fetch spec.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Headers {
    map: HashMap<String, String>,
    all: HashMap<String, Vec<String>>,
}

impl Headers {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
            all: HashMap::new(),
        }
    }

    pub fn set(&mut self, key: &str, value: &str) {
        let lower = key.to_ascii_lowercase();
        self.map.insert(lower.clone(), value.to_string());
        self.all.insert(lower, vec![value.to_string()]);
    }

    pub fn append(&mut self, key: &str, value: &str) {
        let lower = key.to_ascii_lowercase();
        if lower == "set-cookie" {
            // Per RFC 6265 §3, Set-Cookie headers must NOT be joined with comma
            self.map.insert(lower.clone(), value.to_string());
        } else if let Some(existing) = self.map.get_mut(&lower) {
            existing.push_str(", ");
            existing.push_str(value);
        } else {
            self.map.insert(lower.clone(), value.to_string());
        }
        self.all.entry(lower).or_default().push(value.to_string());
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.map.get(&key.to_ascii_lowercase()).map(|s| s.as_str())
    }

    pub fn get_all(&self, key: &str) -> Vec<&str> {
        self.all
            .get(&key.to_ascii_lowercase())
            .map(|vec| vec.iter().map(|s| s.as_str()).collect())
            .unwrap_or_default()
    }

    pub fn has(&self, key: &str) -> bool {
        self.map.contains_key(&key.to_ascii_lowercase())
    }

    pub fn delete(&mut self, key: &str) {
        let lower = key.to_ascii_lowercase();
        self.map.remove(&lower);
        self.all.remove(&lower);
    }

    pub fn entries(&self) -> Vec<(&str, &str)> {
        self.map
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }

    pub fn all_entries(&self) -> Vec<(&str, &str)> {
        let mut out = Vec::new();
        for (k, vals) in &self.all {
            for v in vals {
                out.push((k.as_str(), v.as_str()));
            }
        }
        out
    }
}

/// W3C Fetch request mode governing Cross-Origin Resource Sharing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequestMode {
    #[default]
    Cors,
    NoCors,
    SameOrigin,
}

/// W3C Fetch credentials mode governing cookie inclusion in cross-origin requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequestCredentials {
    #[default]
    SameOrigin,
    Include,
    Omit,
}

/// Configuration options for an HTTP request.
#[derive(Clone)]
pub struct RequestInit {
    pub method: String,
    pub headers: Headers,
    pub body: Option<Vec<u8>>,
    pub timeout_ms: Option<u64>,
    pub signal: Option<AbortSignal>,
    pub cookie_jar: Option<Arc<std::sync::Mutex<crate::cookie::CookieJar>>>,
    pub mode: RequestMode,
    pub credentials: RequestCredentials,
    pub origin: Option<String>,
}

impl Default for RequestInit {
    fn default() -> Self {
        Self {
            method: "GET".to_string(),
            headers: Headers::new(),
            body: None,
            timeout_ms: Some(15000),
            signal: None,
            cookie_jar: None,
            mode: RequestMode::Cors,
            credentials: RequestCredentials::SameOrigin,
            origin: None,
        }
    }
}

impl RequestInit {
    pub fn get() -> Self {
        Self {
            method: "GET".to_string(),
            ..Default::default()
        }
    }

    pub fn post() -> Self {
        Self {
            method: "POST".to_string(),
            ..Default::default()
        }
    }

    pub fn put() -> Self {
        Self {
            method: "PUT".to_string(),
            ..Default::default()
        }
    }

    pub fn delete() -> Self {
        Self {
            method: "DELETE".to_string(),
            ..Default::default()
        }
    }

    pub fn header(mut self, key: &str, val: &str) -> Self {
        self.headers.set(key, val);
        self
    }

    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = Some(body.into());
        self
    }

    pub fn body_json_str(mut self, json_str: &str) -> Self {
        self.headers.set("Content-Type", "application/json");
        self.body = Some(json_str.as_bytes().to_vec());
        self
    }

    pub fn signal(mut self, signal: AbortSignal) -> Self {
        self.signal = Some(signal);
        self
    }

    pub fn cookie_jar(mut self, jar: Arc<std::sync::Mutex<crate::cookie::CookieJar>>) -> Self {
        self.cookie_jar = Some(jar);
        self
    }

    pub fn mode(mut self, mode: RequestMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn credentials(mut self, creds: RequestCredentials) -> Self {
        self.credentials = creds;
        self
    }

    pub fn origin(mut self, origin: impl Into<String>) -> Self {
        self.origin = Some(origin.into());
        self
    }
}

/// HTTP Response representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub status_text: String,
    pub headers: Headers,
    body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, status_text: &str, headers: Headers, body: Vec<u8>) -> Self {
        Self {
            status,
            status_text: status_text.to_string(),
            headers,
            body,
        }
    }

    /// Whether HTTP status code is in the range 200..=299.
    pub fn ok(&self) -> bool {
        (200..=299).contains(&self.status)
    }

    /// Returns response body as UTF-8 string.
    pub fn text(&self) -> Result<String, FetchError> {
        String::from_utf8(self.body.clone()).map_err(|e| {
            FetchError::SerializationError(format!("Response body is not valid UTF-8: {e}"))
        })
    }

    /// Raw body bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.body
    }
}

/// Multipart form data builder.
#[derive(Debug, Clone, Default)]
pub struct FormData {
    fields: Vec<(String, String)>,
}

impl FormData {
    pub fn new() -> Self {
        Self { fields: Vec::new() }
    }

    pub fn append(&mut self, name: &str, value: &str) {
        self.fields.push((name.to_string(), value.to_string()));
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// Formats multipart form payload with boundary.
    pub fn to_multipart_payload(&self, boundary: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, val) in &self.fields {
            out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            out.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
            );
            out.extend_from_slice(val.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        out
    }
}

