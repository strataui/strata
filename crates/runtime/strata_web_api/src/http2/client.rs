use std::io::{Read, Write};

use crate::fetch::{decompress_body, FetchError, Headers, ParsedUrl, RequestInit, Response};

use super::{
    encode_hpack_headers, HpackDecoder, Http2ConnectionSettings, Http2Frame, FLAG_ACK,
    FLAG_END_HEADERS, FLAG_END_STREAM, FLAG_PADDED, FLAG_PRIORITY, FRAME_CONTINUATION, FRAME_DATA,
    FRAME_GOAWAY, FRAME_HEADERS, FRAME_PING, FRAME_RST_STREAM, FRAME_SETTINGS,
    FRAME_WINDOW_UPDATE, HTTP2_PREFACE,
};

/// Manages RFC 7540 §5.2 flow control window tracking and updates.
#[derive(Debug, Clone)]
pub struct FlowControlWindow {
    pub current: i64,
}

impl FlowControlWindow {
    pub fn new(initial: i64) -> Self {
        Self { current: initial }
    }

    pub fn update(&mut self, increment: u32) -> Result<(), FetchError> {
        if increment == 0 {
            return Err(FetchError::NetworkError(
                "PROTOCOL_ERROR: WINDOW_UPDATE increment must be non-zero (RFC 7540 §6.9)".into(),
            ));
        }
        let next = self.current + increment as i64;
        if next > 0x7FFF_FFFF {
            return Err(FetchError::NetworkError(
                "FLOW_CONTROL_ERROR: Window update exceeds maximum 2^31-1 (RFC 7540 §6.9.1)".into(),
            ));
        }
        self.current = next;
        Ok(())
    }

    pub fn consume(&mut self, amount: usize) -> Result<(), FetchError> {
        if (amount as i64) > self.current {
            return Err(FetchError::NetworkError(
                "FLOW_CONTROL_ERROR: Sent data exceeds available flow control window".into(),
            ));
        }
        self.current -= amount as i64;
        Ok(())
    }
}

fn send_available_body_chunks<T: Write>(
    stream: &mut T,
    body: &[u8],
    body_bytes_sent: &mut usize,
    conn_win: &mut FlowControlWindow,
    stream_win: &mut FlowControlWindow,
    max_frame_size: u32,
) -> Result<bool, FetchError> {
    let body_total = body.len();
    while *body_bytes_sent < body_total {
        let available_window = conn_win.current.min(stream_win.current);
        if available_window <= 0 {
            return Ok(false);
        }

        let remaining = body_total - *body_bytes_sent;
        let chunk_size = remaining
            .min(available_window as usize)
            .min(max_frame_size as usize);

        if chunk_size == 0 {
            return Ok(false);
        }

        let next_offset = *body_bytes_sent + chunk_size;
        let is_last = next_offset == body_total;
        let flags = if is_last { FLAG_END_STREAM } else { 0 };

        let chunk_payload = body[*body_bytes_sent..next_offset].to_vec();
        let data_frame = Http2Frame::new(FRAME_DATA, flags, 1, chunk_payload);
        stream
            .write_all(&data_frame.encode())
            .map_err(|e| FetchError::NetworkError(format!("Failed to write request DATA: {e}")))?;
        stream
            .flush()
            .map_err(|e| FetchError::NetworkError(format!("Failed to flush request DATA: {e}")))?;

        conn_win.consume(chunk_size)?;
        stream_win.consume(chunk_size)?;
        *body_bytes_sent = next_offset;

        if is_last {
            return Ok(true);
        }
    }

    Ok(true)
}


/// Executes a full HTTP/2 request cycle over a synchronous stream (Plain TCP or TLS).
pub fn execute_http2_request<T: Read + Write>(
    stream: &mut T,
    req: &RequestInit,
    parsed: &ParsedUrl,
) -> Result<Response, FetchError> {
    write_http2_request_head(stream, req, parsed)?;

    let mut conn_settings = Http2ConnectionSettings::default();
    let mut conn_send_window = FlowControlWindow::new(65_535);
    let mut stream_send_window = FlowControlWindow::new(65_535);
    let mut body_bytes_sent = 0usize;
    let body_total = req.body.as_ref().map(|b| b.len()).unwrap_or(0);

    if let Some(ref body) = req.body {
        if !body.is_empty() {
            let _ = send_available_body_chunks(
                stream,
                body,
                &mut body_bytes_sent,
                &mut conn_send_window,
                &mut stream_send_window,
                conn_settings.max_frame_size,
            )?;
        }
    }

    stream
        .flush()
        .map_err(|e| FetchError::NetworkError(format!("Failed to flush HTTP/2 request: {e}")))?;

    let mut state = Http2ResponseState {
        status_code: 200,
        status_text: "OK".to_string(),
        response_headers: Headers::new(),
        raw_body: Vec::new(),
        headers_received: false,
        stream_ended: false,
        header_fragments: Vec::new(),
        awaiting_continuation: false,
        hpack_decoder: HpackDecoder::new(),
    };

    while !state.stream_ended {
        let frame = Http2Frame::read_from_bounded(stream, conn_settings.max_frame_size)?;
        handle_response_frame(
            stream,
            frame,
            req,
            body_total,
            &mut body_bytes_sent,
            &mut conn_settings,
            &mut conn_send_window,
            &mut stream_send_window,
            &mut state,
        )?;
    }

    // 5. Decompress Payload based on Content-Encoding
    let body = if let Some(encoding) = state.response_headers.get("content-encoding") {
        decompress_body(&state.raw_body, encoding)?
    } else {
        state.raw_body
    };

    Ok(Response::new(
        state.status_code,
        &state.status_text,
        state.response_headers,
        body,
    ))
}

struct Http2ResponseState {
    status_code: u16,
    status_text: String,
    response_headers: Headers,
    raw_body: Vec<u8>,
    headers_received: bool,
    stream_ended: bool,
    header_fragments: Vec<u8>,
    awaiting_continuation: bool,
    hpack_decoder: HpackDecoder,
}

fn write_http2_request_head<T: Write>(
    stream: &mut T,
    req: &RequestInit,
    parsed: &ParsedUrl,
) -> Result<(), FetchError> {
    // 1. Send 24-octet Client Connection Preface
    stream
        .write_all(HTTP2_PREFACE)
        .map_err(|e| FetchError::NetworkError(format!("Failed to write HTTP/2 preface: {e}")))?;

    // 2. Send Initial Client SETTINGS Frame (Stream 0)
    let client_settings = Http2Frame::new(FRAME_SETTINGS, 0, 0, Vec::new());
    stream
        .write_all(&client_settings.encode())
        .map_err(|e| FetchError::NetworkError(format!("Failed to write client SETTINGS: {e}")))?;
    stream
        .flush()
        .map_err(|e| FetchError::NetworkError(format!("Failed to flush HTTP/2 init: {e}")))?;

    // 3. Assemble and Send Request HEADERS Frame (Stream 1)
    let method = req.method.to_uppercase();
    let authority = if (parsed.scheme == "https" && parsed.port == 443)
        || (parsed.scheme == "http" && parsed.port == 80)
    {
        parsed.host.clone()
    } else {
        format!("{}:{}", parsed.host, parsed.port)
    };

    let mut request_header_list: Vec<(&str, &str)> = vec![
        (":method", &method),
        (":scheme", &parsed.scheme),
        (":path", &parsed.path_and_query),
        (":authority", &authority),
    ];

    let mut owned_headers = Vec::new();
    if !req.headers.has("accept-encoding") {
        owned_headers.push((
            "accept-encoding".to_string(),
            "gzip, deflate, br".to_string(),
        ));
    }
    if !req.headers.has("user-agent") {
        owned_headers.push((
            "user-agent".to_string(),
            "Mozilla/5.0 (compatible; Onyx/1.0; +https://strataui.org)".to_string(),
        ));
    }
    for (k, v) in req.headers.entries() {
        owned_headers.push((k.to_ascii_lowercase(), v.to_string()));
    }
    for (k, v) in &owned_headers {
        request_header_list.push((k.as_str(), v.as_str()));
    }

    let hpack_block = encode_hpack_headers(&request_header_list);

    let has_body = req.body.as_ref().map(|b| !b.is_empty()).unwrap_or(false);
    let header_flags = if has_body {
        FLAG_END_HEADERS
    } else {
        FLAG_END_HEADERS | FLAG_END_STREAM
    };

    let headers_frame = Http2Frame::new(FRAME_HEADERS, header_flags, 1, hpack_block);
    stream
        .write_all(&headers_frame.encode())
        .map_err(|e| FetchError::NetworkError(format!("Failed to write request HEADERS: {e}")))
}

fn strip_padded_payload<'a>(
    payload: &'a [u8],
    empty_msg: &str,
    overflow_msg: &str,
) -> Result<&'a [u8], FetchError> {
    if payload.is_empty() {
        return Err(FetchError::NetworkError(empty_msg.into()));
    }
    let pad_len = payload[0] as usize;
    let payload = &payload[1..];
    if payload.len() < pad_len {
        return Err(FetchError::NetworkError(overflow_msg.into()));
    }
    Ok(&payload[..payload.len() - pad_len])
}

fn http2_status_text(code: u16) -> &'static str {
    match code {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "HTTP/2 Response",
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_response_frame<T: Write>(
    stream: &mut T,
    frame: Http2Frame,
    req: &RequestInit,
    body_total: usize,
    body_bytes_sent: &mut usize,
    conn_settings: &mut Http2ConnectionSettings,
    conn_send_window: &mut FlowControlWindow,
    stream_send_window: &mut FlowControlWindow,
    state: &mut Http2ResponseState,
) -> Result<(), FetchError> {
    match frame.frame_type {
        FRAME_SETTINGS => {
            if (frame.flags & FLAG_ACK) == 0 {
                let old_initial = conn_settings.initial_window_size;
                conn_settings.apply_settings(&frame.payload)?;
                if conn_settings.initial_window_size != old_initial {
                    let delta = conn_settings.initial_window_size as i64 - old_initial as i64;
                    stream_send_window.current += delta;
                }
                let ack = Http2Frame::new(FRAME_SETTINGS, FLAG_ACK, 0, Vec::new());
                let _ = stream.write_all(&ack.encode());
                let _ = stream.flush();
                if let Some(ref body) = req.body {
                    if *body_bytes_sent < body_total {
                        let _ = send_available_body_chunks(
                            stream,
                            body,
                            body_bytes_sent,
                            conn_send_window,
                            stream_send_window,
                            conn_settings.max_frame_size,
                        )?;
                    }
                }
            }
        }
        FRAME_PING => {
            if (frame.flags & FLAG_ACK) == 0 {
                let ping_ack = Http2Frame::new(FRAME_PING, FLAG_ACK, 0, frame.payload);
                let _ = stream.write_all(&ping_ack.encode());
                let _ = stream.flush();
            }
        }
        FRAME_WINDOW_UPDATE => {
            if frame.payload.len() != 4 {
                return Err(FetchError::NetworkError(
                    "FRAME_SIZE_ERROR: WINDOW_UPDATE payload must be exactly 4 bytes".into(),
                ));
            }
            let increment = u32::from_be_bytes([
                frame.payload[0] & 0x7F,
                frame.payload[1],
                frame.payload[2],
                frame.payload[3],
            ]);
            if frame.stream_id == 0 {
                conn_send_window.update(increment)?;
            } else if frame.stream_id == 1 {
                stream_send_window.update(increment)?;
            }
            if let Some(ref body) = req.body {
                if *body_bytes_sent < body_total {
                    let _ = send_available_body_chunks(
                        stream,
                        body,
                        body_bytes_sent,
                        conn_send_window,
                        stream_send_window,
                        conn_settings.max_frame_size,
                    )?;
                }
            }
        }
        FRAME_HEADERS if frame.stream_id == 1 => {
            let mut payload_slice = &frame.payload[..];
            if (frame.flags & FLAG_PADDED) != 0 {
                payload_slice = strip_padded_payload(
                    payload_slice,
                    "Malformed padded HEADERS frame",
                    "Padding exceeds HEADERS payload",
                )?;
            }
            if (frame.flags & FLAG_PRIORITY) != 0 {
                if payload_slice.len() < 5 {
                    return Err(FetchError::NetworkError(
                        "Malformed prioritized HEADERS frame".into(),
                    ));
                }
                payload_slice = &payload_slice[5..];
            }

            state.header_fragments.extend_from_slice(payload_slice);
            if (frame.flags & FLAG_END_HEADERS) != 0 {
                let decoded = state
                    .hpack_decoder
                    .decode_header_block(&state.header_fragments)?;
                for (k, v) in decoded {
                    if k == ":status" {
                        if let Ok(code) = v.parse::<u16>() {
                            state.status_code = code;
                            state.status_text = http2_status_text(code).to_string();
                        }
                    } else if !k.starts_with(':') {
                        state.response_headers.append(&k, &v);
                    }
                }
                state.headers_received = true;
                state.header_fragments.clear();
                state.awaiting_continuation = false;
            } else {
                state.awaiting_continuation = true;
            }

            if (frame.flags & FLAG_END_STREAM) != 0 {
                state.stream_ended = true;
            }
        }
        FRAME_CONTINUATION if frame.stream_id == 1 && state.awaiting_continuation => {
            state.header_fragments.extend_from_slice(&frame.payload);
            if (frame.flags & FLAG_END_HEADERS) != 0 {
                let decoded = state
                    .hpack_decoder
                    .decode_header_block(&state.header_fragments)?;
                for (k, v) in decoded {
                    if k == ":status" {
                        if let Ok(code) = v.parse::<u16>() {
                            state.status_code = code;
                        }
                    } else if !k.starts_with(':') {
                        state.response_headers.set(&k, &v);
                    }
                }
                state.headers_received = true;
                state.header_fragments.clear();
                state.awaiting_continuation = false;
            }
            if (frame.flags & FLAG_END_STREAM) != 0 {
                state.stream_ended = true;
            }
        }
        FRAME_DATA if frame.stream_id == 1 => {
            let mut data_payload = &frame.payload[..];
            if (frame.flags & FLAG_PADDED) != 0 {
                data_payload = strip_padded_payload(
                    data_payload,
                    "PROTOCOL_ERROR: Padded DATA frame missing pad length byte",
                    "PROTOCOL_ERROR: DATA frame padding length exceeds or equals payload length",
                )?;
            }
            state.raw_body.extend_from_slice(data_payload);

            if (frame.flags & FLAG_END_STREAM) != 0 {
                state.stream_ended = true;
            } else if !data_payload.is_empty() {
                // Send WINDOW_UPDATE to maintain stream and connection flow control while stream is active
                let delta = data_payload.len() as u32;
                let win_conn =
                    Http2Frame::new(FRAME_WINDOW_UPDATE, 0, 0, delta.to_be_bytes().to_vec());
                let _ = stream.write_all(&win_conn.encode());
                let win_stream =
                    Http2Frame::new(FRAME_WINDOW_UPDATE, 0, 1, delta.to_be_bytes().to_vec());
                let _ = stream.write_all(&win_stream.encode());
                let _ = stream.flush();
            }
        }
        FRAME_RST_STREAM if frame.stream_id == 1 => {
            return Err(FetchError::NetworkError(format!(
                "HTTP/2 stream 1 reset by peer (error code {:?})",
                frame.payload
            )));
        }
        FRAME_GOAWAY => {
            if !state.headers_received {
                return Err(FetchError::NetworkError(
                    "Received GOAWAY before HTTP/2 headers".into(),
                ));
            }
            state.stream_ended = true;
        }
        _ => {
            // Ignore other stream IDs or unknown extension frames
        }
    }
    Ok(())
}
