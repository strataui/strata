//! Pure-Rust W3C WebSocket Client with RFC 6455 Frame Serialization, Handshake & TLS (`wss://`).
//!
//! Provides:
//! - Complete RFC 6455 frame encoding and decoding with masking and control frame processing.
//! - Cryptographic `Sec-WebSocket-Key` generation and SHA-1 `Sec-WebSocket-Accept` validation.
//! - Native TLS transport for `wss://` connections via Mozilla WebPKI root certificates and `rustls`.
//! - Asynchronous background worker stream reading, heartbeat Ping/Pong processing, and queueing.


mod client;
mod crypto;
mod frame;

pub use client::*;
pub use crypto::*;
pub use frame::*;

use std::fmt;

/// Maximum default frame payload size before automatically fragmenting (64 KB).
pub const DEFAULT_MAX_FRAME_SIZE: usize = 65536;

/// RFC 6455 WebSocket Opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsOpcode {
    Continuation = 0x0,
    Text = 0x1,
    Binary = 0x2,
    Close = 0x8,
    Ping = 0x9,
    Pong = 0xA,
}

impl WsOpcode {
    pub fn from_u8(val: u8) -> Option<Self> {
        match val {
            0x0 => Some(Self::Continuation),
            0x1 => Some(Self::Text),
            0x2 => Some(Self::Binary),
            0x8 => Some(Self::Close),
            0x9 => Some(Self::Ping),
            0xA => Some(Self::Pong),
            _ => None,
        }
    }

    pub fn is_control(&self) -> bool {
        matches!(self, Self::Close | Self::Ping | Self::Pong)
    }
}

/// Errors occurring during WebSocket communication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsError {
    InvalidUrl(String),
    InvalidState(String),
    HandshakeFailed(String),
    ProtocolError(String),
    InvalidFrame(String),
    NetworkError(String),
    Closed,
}

impl fmt::Display for WsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(s) => write!(f, "Invalid WebSocket URL: {s}"),
            Self::InvalidState(s) => write!(f, "Invalid WebSocket state: {s}"),
            Self::HandshakeFailed(s) => write!(f, "WebSocket handshake failed: {s}"),
            Self::ProtocolError(s) => write!(f, "WebSocket protocol error: {s}"),
            Self::InvalidFrame(s) => write!(f, "Invalid WebSocket frame: {s}"),
            Self::NetworkError(s) => write!(f, "WebSocket network error: {s}"),
            Self::Closed => write!(f, "WebSocket is already closed"),
        }
    }
}

impl std::error::Error for WsError {}

/// State of the WebSocket connection per W3C specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsState {
    Connecting = 0,
    Open = 1,
    Closing = 2,
    Closed = 3,
}

/// A decoded RFC 6455 WebSocket frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsFrame {
    pub fin: bool,
    pub opcode: WsOpcode,
    pub payload: Vec<u8>,
    pub masked: bool,
}

/// High-level WebSocket message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMessage {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close(Option<u16>, String),
}


/// Ongoing fragmented message tracking state.
#[derive(Debug, Clone)]
pub struct WsFragment {
    pub opcode: WsOpcode,
    pub buffer: Vec<u8>,
}

