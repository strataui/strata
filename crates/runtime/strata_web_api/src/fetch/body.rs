use std::io::{Cursor, Read};

use super::{FetchError, Headers, Response};

/// Decodes HTTP/1.1 chunked transfer encoded payloads.
pub fn decode_chunked_body(raw_body: &[u8]) -> Result<Vec<u8>, FetchError> {
    let mut decoded = Vec::new();
    let mut cursor = 0;

    while cursor < raw_body.len() {
        let slice = &raw_body[cursor..];
        let Some(newline_pos) = slice.windows(2).position(|w| w == b"\r\n") else {
            break;
        };

        let size_str = std::str::from_utf8(&slice[..newline_pos])
            .map_err(|e| FetchError::NetworkError(format!("Invalid chunk size encoding: {e}")))?
            .trim();

        let size_hex = size_str.split(';').next().unwrap_or(size_str).trim();
        let chunk_size = usize::from_str_radix(size_hex, 16).map_err(|e| {
            FetchError::NetworkError(format!("Invalid hex chunk size '{size_hex}': {e}"))
        })?;

        cursor += newline_pos + 2;

        if chunk_size == 0 {
            break;
        }

        if cursor + chunk_size > raw_body.len() {
            return Err(FetchError::NetworkError(
                "Truncated chunked HTTP payload".into(),
            ));
        }

        decoded.extend_from_slice(&raw_body[cursor..cursor + chunk_size]);
        cursor += chunk_size;

        if cursor + 2 <= raw_body.len() && &raw_body[cursor..cursor + 2] == b"\r\n" {
            cursor += 2;
        }
    }

    Ok(decoded)
}

/// Maximum allowable HTTP header size in bytes (RFC 7230 / Slowloris DoS prevention).
pub const MAX_HEADER_SIZE: usize = 64 * 1024; // 64 KB

/// Maximum allowable HTTP response body size in bytes (128 MB).
pub const MAX_RESPONSE_BODY_SIZE: usize = 128 * 1024 * 1024; // 128 MB

/// Maximum allowable decompressed payload size in bytes (Decompression bomb protection).
pub const MAX_DECOMPRESSED_SIZE: usize = 128 * 1024 * 1024; // 128 MB

/// Decompresses body bytes based on HTTP Content-Encoding (gzip, deflate, br) with
/// strict decompression bomb expansion limits.
pub fn decompress_body(raw_body: &[u8], encoding: &str) -> Result<Vec<u8>, FetchError> {
    let lower = encoding.trim().to_ascii_lowercase();
    match lower.as_str() {
        "gzip" => {
            let mut decoder = flate2::read::GzDecoder::new(raw_body);
            let mut decompressed = Vec::new();
            let mut limited = (&mut decoder).take((MAX_DECOMPRESSED_SIZE + 1) as u64);
            limited
                .read_to_end(&mut decompressed)
                .map_err(|e| FetchError::NetworkError(format!("Gzip decompression failed: {e}")))?;
            if decompressed.len() > MAX_DECOMPRESSED_SIZE {
                return Err(FetchError::NetworkError(format!(
                    "Decompressed payload exceeded maximum limit of {MAX_DECOMPRESSED_SIZE} bytes (decompression bomb protection)"
                )));
            }
            Ok(decompressed)
        }
        "deflate" => {
            let mut decoder = flate2::read::ZlibDecoder::new(raw_body);
            let mut decompressed = Vec::new();
            let mut limited = (&mut decoder).take((MAX_DECOMPRESSED_SIZE + 1) as u64);
            if limited.read_to_end(&mut decompressed).is_ok() {
                if decompressed.len() > MAX_DECOMPRESSED_SIZE {
                    return Err(FetchError::NetworkError(format!(
                        "Decompressed payload exceeded maximum limit of {MAX_DECOMPRESSED_SIZE} bytes (decompression bomb protection)"
                    )));
                }
                Ok(decompressed)
            } else {
                let mut raw_decoder = flate2::read::DeflateDecoder::new(raw_body);
                let mut raw_decompressed = Vec::new();
                let mut raw_limited = (&mut raw_decoder).take((MAX_DECOMPRESSED_SIZE + 1) as u64);
                raw_limited
                    .read_to_end(&mut raw_decompressed)
                    .map_err(|e| {
                        FetchError::NetworkError(format!("Deflate decompression failed: {e}"))
                    })?;
                if raw_decompressed.len() > MAX_DECOMPRESSED_SIZE {
                    return Err(FetchError::NetworkError(format!(
                        "Decompressed payload exceeded maximum limit of {MAX_DECOMPRESSED_SIZE} bytes (decompression bomb protection)"
                    )));
                }
                Ok(raw_decompressed)
            }
        }
        "br" | "brotli" => {
            let mut decompressor = brotli::Decompressor::new(raw_body, 4096);
            let mut decompressed = Vec::new();
            let mut limited = (&mut decompressor).take((MAX_DECOMPRESSED_SIZE + 1) as u64);
            limited.read_to_end(&mut decompressed).map_err(|e| {
                FetchError::NetworkError(format!("Brotli decompression failed: {e:?}"))
            })?;
            if decompressed.len() > MAX_DECOMPRESSED_SIZE {
                return Err(FetchError::NetworkError(format!(
                    "Decompressed payload exceeded maximum limit of {MAX_DECOMPRESSED_SIZE} bytes (decompression bomb protection)"
                )));
            }
            Ok(decompressed)
        }
        "identity" | "" => Ok(raw_body.to_vec()),
        _ => Ok(raw_body.to_vec()),
    }
}

/// Reads an HTTP/1.1 response from a synchronous byte stream, enforcing RFC 7230 framing.
/// Terminates immediately upon reading `Content-Length` bytes or the terminal chunk `0\r\n\r\n`,
/// preventing hangs on persistent keep-alive connections.
pub fn read_http_response<R: Read>(reader: &mut R) -> Result<Response, FetchError> {
    let mut buffer = Vec::with_capacity(4096);
    let mut header_end = None;

    // 1. Read headers incrementally until \r\n\r\n with strict 64 KB limit
    let mut temp = [0u8; 1024];
    while header_end.is_none() {
        let n = reader
            .read(&mut temp)
            .map_err(|e| FetchError::NetworkError(e.to_string()))?;
        if n == 0 {
            break;
        }
        buffer.extend_from_slice(&temp[..n]);
        if buffer.len() > MAX_HEADER_SIZE {
            return Err(FetchError::NetworkError(format!(
                "HTTP header section exceeded {MAX_HEADER_SIZE} bytes limit (RFC 7230 DoS protection)"
            )));
        }
        header_end = buffer.windows(4).position(|w| w == b"\r\n\r\n");
    }

    let Some(header_end_pos) = header_end else {
        return Err(FetchError::NetworkError(
            "Malformed HTTP response: no header delimiter".into(),
        ));
    };

    let header_str = String::from_utf8_lossy(&buffer[..header_end_pos]);
    let mut lines = header_str.split("\r\n");

    let status_line = lines
        .next()
        .ok_or_else(|| FetchError::NetworkError("Missing HTTP status line".into()))?;

    let mut status_parts = status_line.splitn(3, ' ');
    let _version = status_parts.next();
    let status_code_str = status_parts.next().unwrap_or("0");
    let status_text = status_parts.next().unwrap_or("");
    let status_code = status_code_str.parse::<u16>().unwrap_or(0);

    let mut headers = Headers::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.append(k.trim(), v.trim());
        }
    }

    // Residual bytes already read into buffer after the \r\n\r\n delimiter
    let initial_body = buffer[header_end_pos + 4..].to_vec();

    // Responses to 1xx, 204 No Content, 304 Not Modified have no body per RFC 7230 §3.3.3
    if (100..200).contains(&status_code) || status_code == 204 || status_code == 304 {
        return Ok(Response::new(status_code, status_text, headers, Vec::new()));
    }

    let is_chunked = headers
        .get("transfer-encoding")
        .map(|v| v.eq_ignore_ascii_case("chunked"))
        .unwrap_or(false);

    let raw_body = if is_chunked {
        read_chunked_stream(reader, initial_body)?
    } else if let Some(cl_str) = headers.get("content-length") {
        let content_length = cl_str.trim().parse::<usize>().map_err(|e| {
            FetchError::NetworkError(format!("Invalid Content-Length '{cl_str}': {e}"))
        })?;
        read_fixed_length_body(reader, initial_body, content_length)?
    } else {
        // Delimited by connection closure (RFC 7230 Section 3.3.3 #7)
        let mut full_body = initial_body;
        let mut eof_buf = [0u8; 4096];
        loop {
            match reader.read(&mut eof_buf) {
                Ok(0) => break,
                Ok(n) => {
                    if full_body.len() + n > MAX_RESPONSE_BODY_SIZE {
                        return Err(FetchError::NetworkError(format!(
                            "Response body exceeded maximum allowable size ({MAX_RESPONSE_BODY_SIZE} bytes)"
                        )));
                    }
                    full_body.extend_from_slice(&eof_buf[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(FetchError::NetworkError(e.to_string())),
            }
        }
        full_body
    };

    let body = if let Some(encoding) = headers.get("content-encoding") {
        decompress_body(&raw_body, encoding)?
    } else {
        raw_body
    };

    Ok(Response::new(status_code, status_text, headers, body))
}

fn read_fixed_length_body<R: Read>(
    reader: &mut R,
    mut initial: Vec<u8>,
    content_length: usize,
) -> Result<Vec<u8>, FetchError> {
    if content_length > MAX_RESPONSE_BODY_SIZE {
        return Err(FetchError::NetworkError(format!(
            "Content-Length {content_length} exceeds maximum allowable body size ({MAX_RESPONSE_BODY_SIZE} bytes)"
        )));
    }
    if initial.len() >= content_length {
        initial.truncate(content_length);
        return Ok(initial);
    }

    let remaining = content_length - initial.len();
    let mut temp = [0u8; 16384];
    let mut bytes_read = 0;
    while bytes_read < remaining {
        let to_read = (remaining - bytes_read).min(temp.len());
        let n = reader
            .read(&mut temp[..to_read])
            .map_err(|e| FetchError::NetworkError(format!("Error reading body: {e}")))?;
        if n == 0 {
            return Err(FetchError::NetworkError(format!(
                "Truncated HTTP body: expected {content_length} bytes, received {}",
                initial.len() + bytes_read
            )));
        }
        initial.extend_from_slice(&temp[..n]);
        bytes_read += n;
    }
    Ok(initial)
}

fn read_chunked_stream<R: Read>(reader: &mut R, initial: Vec<u8>) -> Result<Vec<u8>, FetchError> {
    let mut decoded = Vec::new();
    let mut stream_buf = initial;
    let mut temp = [0u8; 4096];

    loop {
        let newline_pos = loop {
            if let Some(pos) = stream_buf.windows(2).position(|w| w == b"\r\n") {
                break pos;
            }
            let n = reader
                .read(&mut temp)
                .map_err(|e| FetchError::NetworkError(e.to_string()))?;
            if n == 0 {
                return Err(FetchError::NetworkError(
                    "Unexpected EOF while reading chunk size".into(),
                ));
            }
            stream_buf.extend_from_slice(&temp[..n]);
        };

        let size_str = std::str::from_utf8(&stream_buf[..newline_pos])
            .map_err(|e| FetchError::NetworkError(format!("Invalid chunk size UTF-8: {e}")))?
            .trim();
        let size_hex = size_str.split(';').next().unwrap_or(size_str).trim();
        let chunk_size = usize::from_str_radix(size_hex, 16).map_err(|e| {
            FetchError::NetworkError(format!("Invalid hex chunk size '{size_hex}': {e}"))
        })?;

        stream_buf.drain(..newline_pos + 2);

        if chunk_size == 0 {
            // Drain trailing CRLF / trailers
            while !stream_buf.starts_with(b"\r\n") {
                if stream_buf.is_empty() {
                    let n = reader
                        .read(&mut temp)
                        .map_err(|e| FetchError::NetworkError(e.to_string()))?;
                    if n == 0 {
                        break;
                    }
                    stream_buf.extend_from_slice(&temp[..n]);
                } else if let Some(end) = stream_buf.windows(2).position(|w| w == b"\r\n") {
                    stream_buf.drain(..end + 2);
                    break;
                } else {
                    break;
                }
            }
            if stream_buf.starts_with(b"\r\n") {
                stream_buf.drain(..2);
            }
            break;
        }

        if chunk_size > MAX_RESPONSE_BODY_SIZE
            || decoded.len() + chunk_size > MAX_RESPONSE_BODY_SIZE
        {
            return Err(FetchError::NetworkError(format!(
                "Chunked response body exceeded maximum allowable size ({MAX_RESPONSE_BODY_SIZE} bytes)"
            )));
        }

        let total_needed = chunk_size + 2;
        while stream_buf.len() < total_needed {
            let n = reader
                .read(&mut temp)
                .map_err(|e| FetchError::NetworkError(e.to_string()))?;
            if n == 0 {
                return Err(FetchError::NetworkError(
                    "Unexpected EOF while reading chunk payload".into(),
                ));
            }
            stream_buf.extend_from_slice(&temp[..n]);
        }

        decoded.extend_from_slice(&stream_buf[..chunk_size]);
        stream_buf.drain(..total_needed);
    }

    Ok(decoded)
}

/// Parses raw HTTP/1.1 response bytes into a structured `Response`.
pub fn parse_http_response(raw: &[u8]) -> Result<Response, FetchError> {
    let mut cursor = Cursor::new(raw);
    read_http_response(&mut cursor)
}
