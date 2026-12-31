use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::tls::{create_tls_stream, HttpTransportStream};

use super::{
    compute_sec_websocket_accept, decode_frame, encode_frame, generate_sec_websocket_key,
    DEFAULT_MAX_FRAME_SIZE, WsError, WsFragment, WsFrame, WsMessage, WsOpcode, WsState,
};

struct ParsedWsUrl {
    is_secure: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_ws_url(url: &str) -> Result<ParsedWsUrl, WsError> {
    let (is_secure, rest) = if let Some(s) = url.strip_prefix("wss://") {
        (true, s)
    } else if let Some(s) = url.strip_prefix("ws://") {
        (false, s)
    } else {
        return Err(WsError::InvalidUrl(format!(
            "URL must start with ws:// or wss://: {url}"
        )));
    };

    let (host_port, path) = match rest.find('/') {
        Some(pos) => (&rest[..pos], &rest[pos..]),
        None => (rest, "/"),
    };

    let (host, port) = match host_port.find(':') {
        Some(pos) => {
            let h = &host_port[..pos];
            let p = host_port[pos + 1..]
                .parse::<u16>()
                .map_err(|e| WsError::InvalidUrl(format!("Invalid port: {e}")))?;
            (h.to_string(), p)
        }
        None => {
            let p = if is_secure { 443 } else { 80 };
            (host_port.to_string(), p)
        }
    };

    Ok(ParsedWsUrl {
        is_secure,
        host,
        port,
        path: path.to_string(),
    })
}

/// W3C WebSocket client interface supporting `ws://` and TLS `wss://`.
#[derive(Clone)]
pub struct WebSocket {
    pub url: String,
    state: Arc<Mutex<WsState>>,
    outgoing_queue: Arc<Mutex<Vec<Vec<u8>>>>,
    received_messages: Arc<Mutex<VecDeque<WsMessage>>>,
    closed_flag: Arc<AtomicBool>,
    fragment_state: Arc<Mutex<Option<WsFragment>>>,
    worker_handle: Arc<Mutex<Option<std::thread::JoinHandle<()>>>>,
}

impl WebSocket {
    /// Creates an in-memory/mock WebSocket for offline testing.
    pub fn new(url: &str) -> Self {
        Self {
            url: url.to_string(),
            state: Arc::new(Mutex::new(WsState::Connecting)),
            outgoing_queue: Arc::new(Mutex::new(Vec::new())),
            received_messages: Arc::new(Mutex::new(VecDeque::new())),
            closed_flag: Arc::new(AtomicBool::new(false)),
            fragment_state: Arc::new(Mutex::new(None)),
            worker_handle: Arc::new(Mutex::new(None)),
        }
    }


    /// Establishes a real RFC 6455 WebSocket connection over plain TCP (`ws://`) or TLS (`wss://`).
    pub fn connect(url: &str) -> Result<Self, WsError> {
        let parsed = parse_ws_url(url)?;
        let mut transport = connect_transport(&parsed)?;
        let initial_data = perform_opening_handshake(&mut transport, &parsed)?;

        let ws = Self {
            url: url.to_string(),
            state: Arc::new(Mutex::new(WsState::Open)),
            outgoing_queue: Arc::new(Mutex::new(Vec::new())),
            received_messages: Arc::new(Mutex::new(VecDeque::new())),
            closed_flag: Arc::new(AtomicBool::new(false)),
            fragment_state: Arc::new(Mutex::new(None)),
            worker_handle: Arc::new(Mutex::new(None)),
        };

        // Configure socket options for low latency and non-blocking worker polling
        let _ = transport.set_nodelay(true);
        let _ = transport.set_read_timeout(Some(Duration::from_millis(15)));
        let _ = transport.set_write_timeout(Some(Duration::from_secs(10)));

        let handle = spawn_worker_thread(
            transport,
            initial_data,
            ws.state.clone(),
            ws.outgoing_queue.clone(),
            ws.received_messages.clone(),
            ws.closed_flag.clone(),
            ws.fragment_state.clone(),
        )?;

        if let Ok(mut handle_guard) = ws.worker_handle.lock() {
            *handle_guard = Some(handle);
        }

        Ok(ws)
    }

    /// Mark the connection as Open.
    pub fn set_open(&self) {
        if let Ok(mut s) = self.state.lock() {
            *s = WsState::Open;
        }
    }

    /// Current connection state.
    pub fn ready_state(&self) -> WsState {
        self.state.lock().map(|s| *s).unwrap_or(WsState::Closed)
    }

    /// Whether the WebSocket is open.
    pub fn is_open(&self) -> bool {
        self.ready_state() == WsState::Open
    }

    /// Sends a text message over the WebSocket. If length exceeds `DEFAULT_MAX_FRAME_SIZE`, it is fragmented.
    pub fn send_text(&self, text: &str) -> Result<(), WsError> {
        if text.len() > DEFAULT_MAX_FRAME_SIZE {
            self.send_text_fragmented(text, DEFAULT_MAX_FRAME_SIZE)
        } else {
            let state = self.ready_state();
            if state != WsState::Open {
                return Err(WsError::InvalidState(format!(
                    "Cannot send in state {state:?}"
                )));
            }

            let frame = encode_frame(true, WsOpcode::Text, text.as_bytes(), true, None);
            if let Ok(mut q) = self.outgoing_queue.lock() {
                q.push(frame);
            }
            Ok(())
        }
    }

    /// Sends binary data over the WebSocket. If length exceeds `DEFAULT_MAX_FRAME_SIZE`, it is fragmented.
    pub fn send_binary(&self, data: &[u8]) -> Result<(), WsError> {
        if data.len() > DEFAULT_MAX_FRAME_SIZE {
            self.send_binary_fragmented(data, DEFAULT_MAX_FRAME_SIZE)
        } else {
            let state = self.ready_state();
            if state != WsState::Open {
                return Err(WsError::InvalidState(format!(
                    "Cannot send in state {state:?}"
                )));
            }

            let frame = encode_frame(true, WsOpcode::Binary, data, true, None);
            if let Ok(mut q) = self.outgoing_queue.lock() {
                q.push(frame);
            }
            Ok(())
        }
    }

    /// Sends a text message split into multiple frames with given chunk size.
    pub fn send_text_fragmented(&self, text: &str, chunk_size: usize) -> Result<(), WsError> {
        self.send_payload_fragmented(WsOpcode::Text, text.as_bytes(), chunk_size)
    }

    /// Sends binary data split into multiple frames with given chunk size.
    pub fn send_binary_fragmented(&self, data: &[u8], chunk_size: usize) -> Result<(), WsError> {
        self.send_payload_fragmented(WsOpcode::Binary, data, chunk_size)
    }

    /// Helper to send payload in fragmented RFC 6455 frames.
    pub fn send_payload_fragmented(
        &self,
        opcode: WsOpcode,
        payload: &[u8],
        chunk_size: usize,
    ) -> Result<(), WsError> {
        let state = self.ready_state();
        if state != WsState::Open {
            return Err(WsError::InvalidState(format!(
                "Cannot send in state {state:?}"
            )));
        }

        let chunk_size = chunk_size.max(1);
        let chunks: Vec<&[u8]> = payload.chunks(chunk_size).collect();
        if chunks.is_empty() {
            let frame = encode_frame(true, opcode, &[], true, None);
            if let Ok(mut q) = self.outgoing_queue.lock() {
                q.push(frame);
            }
            return Ok(());
        }

        let num_chunks = chunks.len();
        for (i, chunk) in chunks.iter().enumerate() {
            let fin = i == num_chunks - 1;
            let op = if i == 0 {
                opcode
            } else {
                WsOpcode::Continuation
            };
            let frame = encode_frame(fin, op, chunk, true, None);
            if let Ok(mut q) = self.outgoing_queue.lock() {
                q.push(frame);
            }
        }
        Ok(())
    }

    /// Sends a Ping frame.
    pub fn send_ping(&self, payload: &[u8]) -> Result<(), WsError> {
        let frame = encode_frame(true, WsOpcode::Ping, payload, true, None);
        if let Ok(mut q) = self.outgoing_queue.lock() {
            q.push(frame);
        }
        Ok(())
    }

    /// Closes the WebSocket connection with status code and reason.
    pub fn close(&self, code: u16, reason: &str) -> Result<(), WsError> {
        if let Ok(mut s) = self.state.lock() {
            if *s == WsState::Closed || *s == WsState::Closing {
                return Ok(());
            }
            *s = WsState::Closing;
        }

        let mut payload = code.to_be_bytes().to_vec();
        payload.extend_from_slice(reason.as_bytes());
        let frame = encode_frame(true, WsOpcode::Close, &payload, true, None);
        if let Ok(mut q) = self.outgoing_queue.lock() {
            q.push(frame);
        }

        self.closed_flag.store(true, Ordering::Relaxed);
        if let Ok(mut s) = self.state.lock() {
            *s = WsState::Closed;
        }

        Ok(())
    }

    /// Ingests received raw bytes and decodes messages into the internal buffer.
    pub fn ingest_incoming_bytes(&self, mut buf: &[u8]) -> Result<usize, WsError> {
        let mut total_consumed = 0;
        while let Some((frame, consumed)) = decode_frame(buf)? {
            buf = &buf[consumed..];
            total_consumed += consumed;

            if frame.masked {
                return Err(WsError::ProtocolError(
                    "Frames received from server must not be masked (RFC 6455 §5.1)".into(),
                ));
            }

            match frame.opcode {
                WsOpcode::Text => {
                    if let Ok(mut frag) = self.fragment_state.lock() {
                        if frag.is_some() {
                            return Err(WsError::ProtocolError(
                                "Cannot start new data frame while fragmented frame is in progress (RFC 6455 §5.4)".into(),
                            ));
                        }
                        if frame.fin {
                            let s = String::from_utf8(frame.payload).map_err(|e| {
                                WsError::ProtocolError(format!("Invalid UTF-8 in text frame: {e}"))
                            })?;
                            if let Ok(mut msgs) = self.received_messages.lock() {
                                msgs.push_back(WsMessage::Text(s));
                            }
                        } else {
                            *frag = Some(WsFragment {
                                opcode: WsOpcode::Text,
                                buffer: frame.payload,
                            });
                        }
                    }
                }
                WsOpcode::Binary => {
                    if let Ok(mut frag) = self.fragment_state.lock() {
                        if frag.is_some() {
                            return Err(WsError::ProtocolError(
                                "Cannot start new data frame while fragmented frame is in progress (RFC 6455 §5.4)".into(),
                            ));
                        }
                        if frame.fin {
                            if let Ok(mut msgs) = self.received_messages.lock() {
                                msgs.push_back(WsMessage::Binary(frame.payload));
                            }
                        } else {
                            *frag = Some(WsFragment {
                                opcode: WsOpcode::Binary,
                                buffer: frame.payload,
                            });
                        }
                    }
                }
                WsOpcode::Continuation => {
                    let mut completed_msg = None;
                    if let Ok(mut frag_guard) = self.fragment_state.lock() {
                        if let Some(ref mut fragment) = *frag_guard {
                            fragment.buffer.extend_from_slice(&frame.payload);
                            if frame.fin {
                                let fragment_val = frag_guard.take().unwrap();
                                match fragment_val.opcode {
                                    WsOpcode::Text => {
                                        let s = String::from_utf8(fragment_val.buffer).map_err(
                                            |e| {
                                                WsError::ProtocolError(format!(
                                                    "Invalid UTF-8 in continuation frame: {e}"
                                                ))
                                            },
                                        )?;
                                        completed_msg = Some(WsMessage::Text(s));
                                    }
                                    WsOpcode::Binary => {
                                        completed_msg =
                                            Some(WsMessage::Binary(fragment_val.buffer));
                                    }
                                    _ => {}
                                }
                            }
                        } else {
                            return Err(WsError::ProtocolError(
                                "Unexpected continuation frame without initial fragmented frame"
                                    .into(),
                            ));
                        }
                    }
                    if let Some(msg) = completed_msg {
                        if let Ok(mut msgs) = self.received_messages.lock() {
                            msgs.push_back(msg);
                        }
                    }
                }
                WsOpcode::Ping => {
                    if let Ok(mut msgs) = self.received_messages.lock() {
                        msgs.push_back(WsMessage::Ping(frame.payload));
                    }
                }
                WsOpcode::Pong => {
                    if let Ok(mut msgs) = self.received_messages.lock() {
                        msgs.push_back(WsMessage::Pong(frame.payload));
                    }
                }
                WsOpcode::Close => {
                    let (code, reason) = if frame.payload.len() >= 2 {
                        let code = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
                        let r = String::from_utf8_lossy(&frame.payload[2..]).to_string();
                        (Some(code), r)
                    } else {
                        (None, String::new())
                    };
                    if let Ok(mut msgs) = self.received_messages.lock() {
                        msgs.push_back(WsMessage::Close(code, reason));
                    }
                }
            }
        }
        Ok(total_consumed)
    }

    /// Pops the next received message from the queue, if any.
    pub fn poll_message(&self) -> Option<WsMessage> {
        self.received_messages.lock().ok()?.pop_front()
    }

    /// Waits up to `timeout` for a message to arrive.
    pub fn recv_message_timeout(&self, timeout: Duration) -> Option<WsMessage> {
        let start = std::time::Instant::now();
        while start.elapsed() < timeout {
            if let Some(msg) = self.poll_message() {
                return Some(msg);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    /// Drains all currently queued outgoing encoded frames.
    pub fn drain_outgoing_frames(&self) -> Vec<Vec<u8>> {
        self.outgoing_queue
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

impl Drop for WebSocket {
    fn drop(&mut self) {
        // Only perform teardown when the last cloned handle drops
        if Arc::strong_count(&self.closed_flag) == 1 {
            self.closed_flag.store(true, Ordering::Relaxed);
            if let Ok(mut handle_guard) = self.worker_handle.lock() {
                if let Some(handle) = handle_guard.take() {
                    let _ = handle.join();
                }
            }
        }
    }
}

fn connect_transport(parsed: &ParsedWsUrl) -> Result<HttpTransportStream, WsError> {
    let addr = format!("{}:{}", parsed.host, parsed.port);
    let tcp = TcpStream::connect_timeout(
        &addr
            .parse()
            .or_else(|_| {
                use std::net::ToSocketAddrs;
                addr.to_socket_addrs()
                    .map_err(std::io::Error::other)?
                    .next()
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            "Host resolution failed",
                        )
                    })
            })
            .map_err(|e| WsError::NetworkError(format!("DNS/Socket resolution error: {e}")))?,
        Duration::from_secs(10),
    )
    .map_err(|e| WsError::NetworkError(format!("TCP connection failed: {e}")))?;

    if parsed.is_secure {
        create_tls_stream(tcp, &parsed.host)
            .map_err(|e| WsError::NetworkError(format!("TLS handshake failed: {e}")))
    } else {
        Ok(HttpTransportStream::Plain(tcp))
    }
}

fn perform_opening_handshake(
    transport: &mut HttpTransportStream,
    parsed: &ParsedWsUrl,
) -> Result<Vec<u8>, WsError> {
    // HTTP/1.1 Upgrade Handshake
    let sec_key = generate_sec_websocket_key();
    let expected_accept = compute_sec_websocket_accept(&sec_key);

    let handshake_req = format!(
        "GET {} HTTP/1.1\r\n\
         Host: {}:{}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         User-Agent: Strata/0.1.0\r\n\r\n",
        parsed.path, parsed.host, parsed.port, sec_key
    );

    transport.write_all(handshake_req.as_bytes()).map_err(|e| {
        WsError::NetworkError(format!("Failed to write handshake request: {e}"))
    })?;
    transport.flush().map_err(|e| {
        WsError::NetworkError(format!("Failed to flush handshake request: {e}"))
    })?;

    // Read handshake response
    let mut response_buf = Vec::new();
    let mut temp_buf = [0u8; 1024];
    let mut accept_validated = false;

    let initial_data = loop {
        let n = transport.read(&mut temp_buf).map_err(|e| {
            WsError::NetworkError(format!("Error reading handshake response: {e}"))
        })?;
        if n == 0 {
            return Err(WsError::HandshakeFailed(
                "Connection closed by server during handshake".into(),
            ));
        }
        response_buf.extend_from_slice(&temp_buf[..n]);

        if let Some(pos) = response_buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let header_str = String::from_utf8_lossy(&response_buf[..pos]);
            if !header_str.starts_with("HTTP/1.1 101")
                && !header_str.starts_with("HTTP/1.0 101")
            {
                return Err(WsError::HandshakeFailed(format!(
                    "Server returned non-101 status: {}",
                    header_str.lines().next().unwrap_or("")
                )));
            }

            for line in header_str.lines() {
                if let Some((name, val)) = line.split_once(':') {
                    if name.trim().eq_ignore_ascii_case("sec-websocket-accept") {
                        if val.trim() == expected_accept {
                            accept_validated = true;
                        } else {
                            return Err(WsError::ProtocolError(format!(
                                "Sec-WebSocket-Accept mismatch: expected {expected_accept}, got {}",
                                val.trim()
                            )));
                        }
                    }
                }
            }
            let initial_data = response_buf[pos + 4..].to_vec();
            break initial_data;
        }
    };

    if !accept_validated {
        return Err(WsError::ProtocolError(
            "Missing Sec-WebSocket-Accept header in response".into(),
        ));
    }
    Ok(initial_data)
}

enum WorkerFrameAction {
    Continue,
    ProtocolViolation,
    Closed,
}

fn handle_worker_frame(
    transport: &mut HttpTransportStream,
    frame: WsFrame,
    worker_state: &Arc<Mutex<WsState>>,
    worker_received: &Arc<Mutex<VecDeque<WsMessage>>>,
    worker_closed: &Arc<AtomicBool>,
    worker_fragment: &Arc<Mutex<Option<WsFragment>>>,
) -> WorkerFrameAction {
    if frame.masked {
        // RFC 6455 §5.1: server frames must not be masked
        return WorkerFrameAction::ProtocolViolation;
    }

    match frame.opcode {
        WsOpcode::Text | WsOpcode::Binary => {
            if let Ok(mut frag) = worker_fragment.lock() {
                if frag.is_some() {
                    return WorkerFrameAction::ProtocolViolation;
                }
                if frame.fin {
                    if frame.opcode == WsOpcode::Text {
                        if let Ok(s) = String::from_utf8(frame.payload) {
                            if let Ok(mut msgs) = worker_received.lock() {
                                msgs.push_back(WsMessage::Text(s));
                            }
                        }
                    } else if let Ok(mut msgs) = worker_received.lock() {
                        msgs.push_back(WsMessage::Binary(frame.payload));
                    }
                } else {
                    *frag = Some(WsFragment {
                        opcode: frame.opcode,
                        buffer: frame.payload,
                    });
                }
            }
        }
        WsOpcode::Continuation => {
            let mut completed_msg = None;
            if let Ok(mut frag_guard) = worker_fragment.lock() {
                if let Some(ref mut fragment) = *frag_guard {
                    fragment.buffer.extend_from_slice(&frame.payload);
                    if frame.fin {
                        let fragment_val = frag_guard.take().unwrap();
                        match fragment_val.opcode {
                            WsOpcode::Text => {
                                if let Ok(s) = String::from_utf8(fragment_val.buffer) {
                                    completed_msg = Some(WsMessage::Text(s));
                                }
                            }
                            WsOpcode::Binary => {
                                completed_msg = Some(WsMessage::Binary(fragment_val.buffer));
                            }
                            _ => {}
                        }
                    }
                } else {
                    return WorkerFrameAction::ProtocolViolation;
                }
            }
            if let Some(msg) = completed_msg {
                if let Ok(mut msgs) = worker_received.lock() {
                    msgs.push_back(msg);
                }
            }
        }
        WsOpcode::Ping => {
            // Auto-reply with Pong per RFC 6455 §5.5.3
            let pong = encode_frame(true, WsOpcode::Pong, &frame.payload, true, None);
            let _ = transport.write_all(&pong);
            let _ = transport.flush();
        }
        WsOpcode::Pong => {
            if let Ok(mut msgs) = worker_received.lock() {
                msgs.push_back(WsMessage::Pong(frame.payload));
            }
        }
        WsOpcode::Close => {
            // Echo close frame per RFC 6455 §5.5.1
            let echo = encode_frame(true, WsOpcode::Close, &frame.payload, true, None);
            let _ = transport.write_all(&echo);
            let _ = transport.flush();

            let (code, reason) = if frame.payload.len() >= 2 {
                let code = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
                let r = String::from_utf8_lossy(&frame.payload[2..]).to_string();
                (Some(code), r)
            } else {
                (None, String::new())
            };
            if let Ok(mut msgs) = worker_received.lock() {
                msgs.push_back(WsMessage::Close(code, reason));
            }
            worker_closed.store(true, Ordering::Relaxed);
            if let Ok(mut s) = worker_state.lock() {
                *s = WsState::Closed;
            }
            return WorkerFrameAction::Closed;
        }
    }
    WorkerFrameAction::Continue
}

fn spawn_worker_thread(
    mut transport: HttpTransportStream,
    initial_data: Vec<u8>,
    worker_state: Arc<Mutex<WsState>>,
    worker_outgoing: Arc<Mutex<Vec<Vec<u8>>>>,
    worker_received: Arc<Mutex<VecDeque<WsMessage>>>,
    worker_closed: Arc<AtomicBool>,
    worker_fragment: Arc<Mutex<Option<WsFragment>>>,
) -> Result<std::thread::JoinHandle<()>, WsError> {
    std::thread::Builder::new()
        .name("strata-ws-worker".into())
        .spawn(move || {
            let mut read_buf = initial_data;
            let mut temp = [0u8; 4096];
            let mut last_ping = std::time::Instant::now();
            let ping_interval = Duration::from_secs(30);

            while !worker_closed.load(Ordering::Relaxed) {
                // 1. Drain and send outgoing frames
                let outgoing = worker_outgoing
                    .lock()
                    .map(|mut q| std::mem::take(&mut *q))
                    .unwrap_or_default();

                for frame in outgoing {
                    if transport.write_all(&frame).is_err() || transport.flush().is_err() {
                        worker_closed.store(true, Ordering::Relaxed);
                        break;
                    }
                }

                if worker_closed.load(Ordering::Relaxed) {
                    break;
                }

                // 2. Send periodic RFC 6455 Ping heartbeat
                if last_ping.elapsed() >= ping_interval {
                    let ping =
                        encode_frame(true, WsOpcode::Ping, b"strata-heartbeat", true, None);
                    if transport.write_all(&ping).is_err() || transport.flush().is_err() {
                        worker_closed.store(true, Ordering::Relaxed);
                        break;
                    }
                    last_ping = std::time::Instant::now();
                }

                // 3. Read incoming frames with non-blocking 15ms window
                match transport.read(&mut temp) {
                    Ok(0) => {
                        worker_closed.store(true, Ordering::Relaxed);
                        break;
                    }
                    Ok(n) => {
                        read_buf.extend_from_slice(&temp[..n]);
                    }
                    Err(ref e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        // Non-fatal read timeout: continue to process read_buf and service outgoing queue
                    }
                    Err(_) => {
                        worker_closed.store(true, Ordering::Relaxed);
                        break;
                    }
                }

                // 4. Drain and process all complete frames present in read_buf
                let mut proto_violation = false;
                while let Ok(Some((frame, consumed))) = decode_frame(&read_buf) {
                    read_buf.drain(..consumed);
                    match handle_worker_frame(
                        &mut transport,
                        frame,
                        &worker_state,
                        &worker_received,
                        &worker_closed,
                        &worker_fragment,
                    ) {
                        WorkerFrameAction::Continue => {}
                        WorkerFrameAction::ProtocolViolation => {
                            proto_violation = true;
                            break;
                        }
                        WorkerFrameAction::Closed => break,
                    }
                }

                if proto_violation {
                    let close_frame =
                        encode_frame(true, WsOpcode::Close, &1002u16.to_be_bytes(), true, None);
                    let _ = transport.write_all(&close_frame);
                    let _ = transport.flush();
                    worker_closed.store(true, Ordering::Relaxed);
                    if let Ok(mut s) = worker_state.lock() {
                        *s = WsState::Closed;
                    }
                    break;
                }
            }

            // Final drain of any queued frames (e.g. Close frame queued by close())
            let final_outgoing = worker_outgoing
                .lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default();
            for frame in final_outgoing {
                let _ = transport.write_all(&frame);
                let _ = transport.flush();
            }

            if let Ok(mut s) = worker_state.lock() {
                *s = WsState::Closed;
            }
        })
        .map_err(|e| WsError::NetworkError(format!("Failed to spawn WebSocket thread: {e}")))
}
