use super::{FetchError, RequestInit};

/// Parsed URL components.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

impl ParsedUrl {
    pub fn parse(url: &str) -> Result<Self, FetchError> {
        let (scheme, rest) = if let Some(stripped) = url.strip_prefix("http://") {
            ("http", stripped)
        } else if let Some(stripped) = url.strip_prefix("https://") {
            ("https", stripped)
        } else {
            return Err(FetchError::InvalidUrl(format!("Unsupported scheme: {url}")));
        };

        // Under RFC 3986, the authority segment terminates at the first '/', '?', or '#' (or end of string).
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (host_port, path_query_frag) = rest.split_at(authority_end);

        // Strip fragment (#...) from HTTP request path_and_query
        let path_and_query_raw = match path_query_frag.split_once('#') {
            Some((pq, _frag)) => pq,
            None => path_query_frag,
        };

        let path = if path_and_query_raw.is_empty() {
            "/".to_string()
        } else if path_and_query_raw.starts_with('?') {
            format!("/{path_and_query_raw}")
        } else {
            path_and_query_raw.to_string()
        };

        let (host, port) = if let Some((h, p)) = host_port.split_once(':') {
            let parsed_port = p
                .parse::<u16>()
                .map_err(|_| FetchError::InvalidUrl(format!("Invalid port: {p}")))?;
            (h.to_string(), parsed_port)
        } else {
            let default_port = if scheme == "https" { 443 } else { 80 };
            (host_port.to_string(), default_port)
        };

        if host.is_empty() {
            return Err(FetchError::InvalidUrl(format!(
                "Missing host in URL: {url}"
            )));
        }

        // CWE-319 / Goal 27: Enforce strict TLS transport on HTTPS standard port 443.
        // Cleartext transmission on port 443 is forbidden.
        if scheme == "http" && port == 443 {
            return Err(FetchError::InvalidUrl(format!(
                "Cleartext transmission on HTTPS standard port 443 is forbidden (CWE-319): {url}"
            )));
        }

        Ok(Self {
            scheme: scheme.to_string(),
            host,
            port,
            path_and_query: path,
        })
    }
}

/// Resolves a redirect location header against the base URL.
pub fn resolve_redirect_url(base: &str, location: &str) -> Result<String, FetchError> {
    let loc_trimmed = location.trim();
    if loc_trimmed.starts_with("http://") || loc_trimmed.starts_with("https://") {
        return Ok(loc_trimmed.to_string());
    }

    let parsed_base = ParsedUrl::parse(base)?;
    let host_part = if (parsed_base.scheme == "http" && parsed_base.port == 80)
        || (parsed_base.scheme == "https" && parsed_base.port == 443)
    {
        parsed_base.host
    } else {
        format!("{}:{}", parsed_base.host, parsed_base.port)
    };

    if let Some(stripped) = loc_trimmed.strip_prefix("//") {
        return Ok(format!("{}://{stripped}", parsed_base.scheme));
    }

    if loc_trimmed.starts_with('/') {
        return Ok(format!(
            "{}://{}{}",
            parsed_base.scheme, host_part, loc_trimmed
        ));
    }

    let base_dir = match parsed_base.path_and_query.rfind('/') {
        Some(idx) => &parsed_base.path_and_query[..=idx],
        None => "/",
    };
    Ok(format!(
        "{}://{}{}{}",
        parsed_base.scheme, host_part, base_dir, loc_trimmed
    ))
}

/// Computes the serialized origin (scheme + host + port) for an HTTP/HTTPS URL per RFC 6454 / W3C Fetch.
pub fn compute_origin(url: &str) -> Result<String, FetchError> {
    let parsed = ParsedUrl::parse(url)?;
    let is_default_port = (parsed.scheme == "http" && parsed.port == 80)
        || (parsed.scheme == "https" && parsed.port == 443);
    if is_default_port {
        Ok(format!("{}://{}", parsed.scheme, parsed.host))
    } else {
        Ok(format!(
            "{}://{}:{}",
            parsed.scheme, parsed.host, parsed.port
        ))
    }
}

/// Checks whether an HTTP request qualifies as a CORS-simple request under W3C Fetch spec.
/// Returns (is_simple, list_of_custom_headers).
pub fn is_cors_simple_request(req: &RequestInit) -> (bool, Vec<String>) {
    let method = req.method.to_uppercase();
    let method_simple = matches!(method.as_str(), "GET" | "HEAD" | "POST");
    let mut custom_headers = Vec::new();

    for (k, v) in req.headers.entries() {
        let key_lower = k.to_ascii_lowercase();
        match key_lower.as_str() {
            "accept" | "accept-language" | "content-language" | "user-agent" | "host"
            | "connection" | "accept-encoding" | "origin" | "content-length" => {}
            "content-type" => {
                let mime = v
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                if !matches!(
                    mime.as_str(),
                    "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
                ) {
                    custom_headers.push(key_lower);
                }
            }
            _ => {
                custom_headers.push(key_lower);
            }
        }
    }

    let is_simple = method_simple && custom_headers.is_empty();
    (is_simple, custom_headers)
}

