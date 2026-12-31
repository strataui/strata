use std::io::Write;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::tls::HttpTransportStream;

use super::{
    compute_origin, is_cors_simple_request, read_http_response, resolve_redirect_url, FetchError,
    Headers, ParsedUrl, RequestCredentials, RequestInit, RequestMode, Response,
};

/// Executes an HTTP or HTTPS fetch request, following standard HTTP redirects and enforcing W3C CORS rules.
pub fn fetch(url: &str, init: Option<RequestInit>) -> Result<Response, FetchError> {
    let req = init.unwrap_or_default();
    let max_redirects = 5;
    let mut current_url = url.to_string();
    let mut current_req = req;

    let client_origin = current_req
        .origin
        .clone()
        .or_else(|| current_req.headers.get("origin").map(|s| s.to_string()));

    let client_origin_norm = client_origin
        .as_ref()
        .map(|raw| compute_origin(raw).unwrap_or_else(|_| raw.trim().to_string()));

    for _ in 0..max_redirects {
        let target_origin = compute_origin(&current_url)?;
        let is_same_origin = match &client_origin_norm {
            Some(orig) => orig.eq_ignore_ascii_case(&target_origin),
            None => true,
        };

        if !is_same_origin {
            let origin_str = client_origin_norm.as_deref().unwrap_or("");

            if current_req.mode == RequestMode::SameOrigin {
                return Err(FetchError::CorsError(format!(
                    "Cross-origin request to '{target_origin}' blocked by SameOrigin policy (origin: '{origin_str}')"
                )));
            }

            // In NoCors mode, only simple methods and headers are permitted
            let (is_simple, custom_headers) = is_cors_simple_request(&current_req);
            if current_req.mode == RequestMode::NoCors && !is_simple {
                return Err(FetchError::CorsError(
                    "Invalid request in 'no-cors' mode: method or headers require CORS preflight"
                        .into(),
                ));
            }

            // Omit or SameOrigin credentials mode: strip cookie jar on cross-origin requests
            if current_req.credentials != RequestCredentials::Include {
                current_req.cookie_jar = None;
                current_req.headers.delete("cookie");
            }

            // Under Cors mode, execute preflight OPTIONS check if request is not simple
            if current_req.mode == RequestMode::Cors && !is_simple {
                run_cors_preflight(&current_url, &current_req, origin_str, &custom_headers)?;
            }

            // Set Origin header on actual request
            current_req.headers.set("Origin", origin_str);
        }

        let resp = fetch_single(&current_url, &current_req)?;

        // If cross-origin in Cors mode, validate response CORS headers
        if !is_same_origin && current_req.mode == RequestMode::Cors {
            let origin_str = client_origin_norm.as_deref().unwrap_or("");
            validate_cors_response(&current_url, &current_req, &resp, origin_str)?;
        }

        if (301..=303).contains(&resp.status) || resp.status == 307 || resp.status == 308 {
            if let Some(loc) = resp.headers.get("location") {
                let next_url = resolve_redirect_url(&current_url, loc)?;
                let current_parsed = ParsedUrl::parse(&current_url)?;
                let next_parsed = ParsedUrl::parse(&next_url)?;

                // Disallow redirect downgrade from HTTPS to HTTP (CWE-319 / Goal 31)
                if current_parsed.scheme == "https" && next_parsed.scheme == "http" {
                    return Err(FetchError::NetworkError(format!(
                        "Insecure redirect downgrade from HTTPS to HTTP rejected (CWE-319): {next_url}"
                    )));
                }

                // Strip sensitive credentials on cross-origin redirects (RFC 9110 §15.4 / CWE-200)
                let is_cross_origin = current_parsed.scheme != next_parsed.scheme
                    || !current_parsed.host.eq_ignore_ascii_case(&next_parsed.host)
                    || current_parsed.port != next_parsed.port;

                if is_cross_origin {
                    current_req.headers.delete("authorization");
                    current_req.headers.delete("proxy-authorization");
                    current_req.headers.delete("cookie");
                }

                current_url = next_url;
                if resp.status == 303 || resp.status == 301 || resp.status == 302 {
                    current_req.method = "GET".to_string();
                    current_req.body = None;
                }
                continue;
            }
        }

        return Ok(resp);
    }

    Err(FetchError::NetworkError(
        "Too many redirects (exceeded 5 hops)".into(),
    ))
}

fn run_cors_preflight(
    current_url: &str,
    current_req: &RequestInit,
    origin_str: &str,
    custom_headers: &[String],
) -> Result<(), FetchError> {
    let mut preflight_headers = Headers::new();
    preflight_headers.set("Origin", origin_str);
    preflight_headers.set(
        "Access-Control-Request-Method",
        &current_req.method.to_uppercase(),
    );
    if !custom_headers.is_empty() {
        preflight_headers.set("Access-Control-Request-Headers", &custom_headers.join(", "));
    }

    let preflight_req = RequestInit {
        method: "OPTIONS".to_string(),
        headers: preflight_headers,
        body: None,
        timeout_ms: current_req.timeout_ms,
        signal: current_req.signal.clone(),
        cookie_jar: None,
        mode: RequestMode::Cors,
        credentials: RequestCredentials::Omit,
        origin: Some(origin_str.to_string()),
    };

    let preflight_resp = fetch_single(current_url, &preflight_req)?;

    if !(200..=299).contains(&preflight_resp.status) && preflight_resp.status != 204 {
        return Err(FetchError::CorsError(format!(
            "CORS preflight failed with HTTP status {}",
            preflight_resp.status
        )));
    }

    let allow_origin = preflight_resp
        .headers
        .get("access-control-allow-origin")
        .map(|s| s.trim())
        .ok_or_else(|| {
            FetchError::CorsError(
                "CORS preflight failed: missing 'Access-Control-Allow-Origin' header".into(),
            )
        })?;

    if allow_origin == "*" {
        if current_req.credentials == RequestCredentials::Include {
            return Err(FetchError::CorsError(
                "CORS preflight failed: 'Access-Control-Allow-Origin' cannot be wildcard '*' when credentials mode is 'Include'".into(),
            ));
        }
    } else if !allow_origin.eq_ignore_ascii_case(origin_str) {
        return Err(FetchError::CorsError(format!(
            "CORS preflight failed: 'Access-Control-Allow-Origin' ('{allow_origin}') does not match origin '{origin_str}'"
        )));
    }

    if current_req.credentials == RequestCredentials::Include {
        let allow_creds = preflight_resp
            .headers
            .get("access-control-allow-credentials")
            .map(|s| s.trim());
        if allow_creds != Some("true") {
            return Err(FetchError::CorsError(
                "CORS preflight failed: 'Access-Control-Allow-Credentials' must be 'true'".into(),
            ));
        }
    }

    let allow_methods = preflight_resp
        .headers
        .get("access-control-allow-methods")
        .unwrap_or("");
    let methods_list: Vec<&str> = allow_methods.split(',').map(|s| s.trim()).collect();
    let req_method = current_req.method.to_uppercase();
    if !methods_list
        .iter()
        .any(|&m| m == "*" || m.eq_ignore_ascii_case(&req_method))
    {
        return Err(FetchError::CorsError(format!(
            "CORS preflight failed: method '{req_method}' not permitted by Access-Control-Allow-Methods ('{allow_methods}')"
        )));
    }

    if !custom_headers.is_empty() {
        let allow_headers = preflight_resp
            .headers
            .get("access-control-allow-headers")
            .unwrap_or("");
        let headers_list: Vec<&str> = allow_headers.split(',').map(|s| s.trim()).collect();
        let wildcard = headers_list.contains(&"*");
        if !wildcard {
            for header in custom_headers {
                if !headers_list.iter().any(|&h| h.eq_ignore_ascii_case(header)) {
                    return Err(FetchError::CorsError(format!(
                        "CORS preflight failed: header '{header}' not permitted by Access-Control-Allow-Headers ('{allow_headers}')"
                    )));
                }
            }
        }
    }

    Ok(())
}

fn validate_cors_response(
    current_url: &str,
    current_req: &RequestInit,
    resp: &Response,
    origin_str: &str,
) -> Result<(), FetchError> {
    let allow_origin = resp
        .headers
        .get("access-control-allow-origin")
        .map(|s| s.trim())
        .ok_or_else(|| {
            FetchError::CorsError(format!(
                "CORS policy violation: missing 'Access-Control-Allow-Origin' header on response from {current_url}"
            ))
        })?;

    if allow_origin == "*" {
        if current_req.credentials == RequestCredentials::Include {
            return Err(FetchError::CorsError(
                "CORS policy violation: 'Access-Control-Allow-Origin' cannot be wildcard '*' when credentials mode is 'Include'".into(),
            ));
        }
    } else if !allow_origin.eq_ignore_ascii_case(origin_str) {
        return Err(FetchError::CorsError(format!(
            "CORS policy violation: Access-Control-Allow-Origin '{allow_origin}' does not match request origin '{origin_str}'"
        )));
    }

    if current_req.credentials == RequestCredentials::Include {
        let allow_creds = resp
            .headers
            .get("access-control-allow-credentials")
            .map(|s| s.trim());
        if allow_creds != Some("true") {
            return Err(FetchError::CorsError(
                "CORS policy violation: 'Access-Control-Allow-Credentials' must be 'true' for credentialed requests".into(),
            ));
        }
    }

    Ok(())
}

/// Executes a single HTTP or HTTPS fetch request without following redirects.
pub fn fetch_single(url: &str, req: &RequestInit) -> Result<Response, FetchError> {
    // Check cancellation
    if let Some(ref sig) = req.signal {
        if sig.is_aborted() {
            return Err(FetchError::Aborted);
        }
    }

    let parsed = ParsedUrl::parse(url)?;
    let timeout = Duration::from_millis(req.timeout_ms.unwrap_or(15000));

    // Resolve DNS host and establish TCP connection
    let addrs: Vec<std::net::SocketAddr> =
        match (parsed.host.as_str(), parsed.port).to_socket_addrs() {
            Ok(iter) => iter.collect(),
            Err(e) => {
                return Err(FetchError::NetworkError(format!(
                    "DNS resolution failed for {}: {e}",
                    parsed.host
                )));
            }
        };

    if addrs.is_empty() {
        return Err(FetchError::NetworkError(format!(
            "No IP addresses resolved for host {}",
            parsed.host
        )));
    }

    let mut tcp_stream_opt = None;
    let mut last_err = None;

    for addr in &addrs {
        match TcpStream::connect_timeout(addr, timeout) {
            Ok(s) => {
                tcp_stream_opt = Some(s);
                break;
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }

    let tcp_stream = tcp_stream_opt.ok_or_else(|| {
        FetchError::NetworkError(format!(
            "Connection to {}:{} failed: {}",
            parsed.host,
            parsed.port,
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "Network unreachable".into())
        ))
    })?;

    tcp_stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| FetchError::IoError(e.to_string()))?;
    tcp_stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| FetchError::IoError(e.to_string()))?;

    // Transparently multiplex between Plain TCP and TLS 1.2/1.3
    let mut transport: HttpTransportStream = if parsed.scheme == "https" {
        crate::tls::create_tls_stream(tcp_stream, &parsed.host).map_err(FetchError::NetworkError)?
    } else {
        HttpTransportStream::Plain(tcp_stream)
    };

    let mut req_effective = req.clone();
    if let Some(ref jar) = req_effective.cookie_jar {
        if !req_effective.headers.has("cookie") {
            if let Ok(mut jar_guard) = jar.lock() {
                if let Some(cookie_val) = jar_guard.get_cookie_header_value(url) {
                    req_effective.headers.set("Cookie", &cookie_val);
                }
            }
        }
    }

    // If ALPN negotiated HTTP/2 ("h2"), dispatch to pure-Rust HTTP/2 client engine
    if transport.alpn_protocol() == Some(b"h2") {
        let resp = crate::http2::execute_http2_request(&mut transport, &req_effective, &parsed)?;
        if let Some(ref jar) = req.cookie_jar {
            if let Ok(mut jar_guard) = jar.lock() {
                jar_guard.process_response_headers(&resp.headers, url);
            }
        }
        return Ok(resp);
    }

    // Build HTTP/1.1 request
    let mut request_bytes = Vec::new();
    let method = req_effective.method.to_uppercase();
    request_bytes
        .extend_from_slice(format!("{method} {} HTTP/1.1\r\n", parsed.path_and_query).as_bytes());
    request_bytes.extend_from_slice(format!("Host: {}\r\n", parsed.host).as_bytes());
    request_bytes.extend_from_slice(b"Connection: close\r\n");

    let body_len = req_effective.body.as_ref().map(|b| b.len()).unwrap_or(0);
    if body_len > 0 {
        request_bytes.extend_from_slice(format!("Content-Length: {body_len}\r\n").as_bytes());
    }

    if !req_effective.headers.has("Accept-Encoding") {
        request_bytes.extend_from_slice(b"Accept-Encoding: gzip, deflate, br\r\n");
    }

    if !req_effective.headers.has("User-Agent") && !req_effective.headers.has("user-agent") {
        request_bytes.extend_from_slice(
            b"User-Agent: Mozilla/5.0 (compatible; Onyx/1.0; +https://strataui.org)\r\n",
        );
    }

    for (k, v) in req_effective.headers.entries() {
        request_bytes.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
    }
    request_bytes.extend_from_slice(b"\r\n");

    if let Some(ref body) = req_effective.body {
        request_bytes.extend_from_slice(body);
    }

    transport
        .write_all(&request_bytes)
        .map_err(|e| FetchError::NetworkError(e.to_string()))?;
    transport
        .flush()
        .map_err(|e| FetchError::NetworkError(e.to_string()))?;

    // Read response with RFC 7230 framing (terminates on Content-Length or chunked without waiting for EOF)
    let resp = read_http_response(&mut transport)?;
    if let Some(ref jar) = req.cookie_jar {
        if let Ok(mut jar_guard) = jar.lock() {
            jar_guard.process_response_headers(&resp.headers, url);
        }
    }
    Ok(resp)
}

