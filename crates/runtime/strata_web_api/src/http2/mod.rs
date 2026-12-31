//! Pure-Rust HTTP/2 Framing, HPACK Header Compression, and Client Protocol Engine (RFC 7540, RFC 7541, RFC 9113).


mod client;
mod frame;
mod hpack;

pub use client::*;
pub use frame::*;
pub use hpack::*;

use crate::fetch::FetchError;

/// HTTP/2 Connection Preface sent by the client upon connection establishment.
pub const HTTP2_PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

/// Frame header length in octets (24-bit length + 8-bit type + 8-bit flags + 31-bit stream ID).
pub const FRAME_HEADER_LEN: usize = 9;

// Frame Types (RFC 7540 Section 11.2)
pub const FRAME_DATA: u8 = 0x0;
pub const FRAME_HEADERS: u8 = 0x1;
pub const FRAME_PRIORITY: u8 = 0x2;
pub const FRAME_RST_STREAM: u8 = 0x3;
pub const FRAME_SETTINGS: u8 = 0x4;
pub const FRAME_PUSH_PROMISE: u8 = 0x5;
pub const FRAME_PING: u8 = 0x6;
pub const FRAME_GOAWAY: u8 = 0x7;
pub const FRAME_WINDOW_UPDATE: u8 = 0x8;
pub const FRAME_CONTINUATION: u8 = 0x9;

// Frame Flags
pub const FLAG_END_STREAM: u8 = 0x1;
pub const FLAG_ACK: u8 = 0x1;
pub const FLAG_END_HEADERS: u8 = 0x4;
pub const FLAG_PADDED: u8 = 0x8;
pub const FLAG_PRIORITY: u8 = 0x20;

/// Default initial maximum frame size per RFC 7540 Section 6.5.2 (16,384 octets / 2^14).
pub const DEFAULT_MAX_FRAME_SIZE: u32 = 16_384;

/// Absolute maximum allowable frame size per RFC 7540 Section 4.1 (16,777,215 octets / 2^24 - 1).
pub const ABSOLUTE_MAX_FRAME_SIZE: u32 = 16_777_215;

// RFC 7540 Section 6.5.2 Settings Parameters
pub const SETTINGS_HEADER_TABLE_SIZE: u16 = 0x1;
pub const SETTINGS_ENABLE_PUSH: u16 = 0x2;
pub const SETTINGS_MAX_CONCURRENT_STREAMS: u16 = 0x3;
pub const SETTINGS_INITIAL_WINDOW_SIZE: u16 = 0x4;
pub const SETTINGS_MAX_FRAME_SIZE: u16 = 0x5;
pub const SETTINGS_MAX_HEADER_LIST_SIZE: u16 = 0x6;

/// RFC 7540 Section 7 HTTP/2 Error Codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Http2ErrorCode {
    NoError = 0x0,
    ProtocolError = 0x1,
    InternalError = 0x2,
    FlowControlError = 0x3,
    SettingsTimeout = 0x4,
    StreamClosed = 0x5,
    FrameSizeError = 0x6,
    RefusedStream = 0x7,
    Cancel = 0x8,
    CompressionError = 0x9,
    ConnectError = 0xa,
    EnhanceYourCalm = 0xb,
    InadequateSecurity = 0xc,
    Http11Required = 0xd,
}

/// Active HTTP/2 connection settings negotiated across the lifetime of the connection.
#[derive(Debug, Clone)]
pub struct Http2ConnectionSettings {
    pub header_table_size: u32,
    pub enable_push: bool,
    pub max_concurrent_streams: Option<u32>,
    pub initial_window_size: u32,
    pub max_frame_size: u32,
    pub max_header_list_size: Option<u32>,
}

impl Default for Http2ConnectionSettings {
    fn default() -> Self {
        Self {
            header_table_size: 4096,
            enable_push: false,
            max_concurrent_streams: None,
            initial_window_size: 65535,
            max_frame_size: DEFAULT_MAX_FRAME_SIZE,
            max_header_list_size: None,
        }
    }
}

impl Http2ConnectionSettings {
    /// Applies received SETTINGS payload key-value pairs (RFC 7540 Section 6.5.2).
    pub fn apply_settings(&mut self, payload: &[u8]) -> Result<(), FetchError> {
        if !payload.len().is_multiple_of(6) {
            return Err(FetchError::NetworkError(
                "FRAME_SIZE_ERROR: SETTINGS frame payload length must be a multiple of 6".into(),
            ));
        }

        let mut cursor = 0;
        while cursor < payload.len() {
            let id = u16::from_be_bytes([payload[cursor], payload[cursor + 1]]);
            let val = u32::from_be_bytes([
                payload[cursor + 2],
                payload[cursor + 3],
                payload[cursor + 4],
                payload[cursor + 5],
            ]);
            cursor += 6;

            match id {
                SETTINGS_HEADER_TABLE_SIZE => {
                    self.header_table_size = val;
                }
                SETTINGS_ENABLE_PUSH => {
                    if val > 1 {
                        return Err(FetchError::NetworkError(
                            "PROTOCOL_ERROR: SETTINGS_ENABLE_PUSH must be 0 or 1".into(),
                        ));
                    }
                    self.enable_push = val == 1;
                }
                SETTINGS_MAX_CONCURRENT_STREAMS => {
                    self.max_concurrent_streams = Some(val);
                }
                SETTINGS_INITIAL_WINDOW_SIZE => {
                    if val > 0x7FFF_FFFF {
                        return Err(FetchError::NetworkError(
                            "FLOW_CONTROL_ERROR: SETTINGS_INITIAL_WINDOW_SIZE exceeds 2^31-1"
                                .into(),
                        ));
                    }
                    self.initial_window_size = val;
                }
                SETTINGS_MAX_FRAME_SIZE => {
                    if !(DEFAULT_MAX_FRAME_SIZE..=ABSOLUTE_MAX_FRAME_SIZE).contains(&val) {
                        return Err(FetchError::NetworkError(format!(
                            "PROTOCOL_ERROR: Invalid SETTINGS_MAX_FRAME_SIZE {val} (must be between 16384 and 16777215)"
                        )));
                    }
                    self.max_frame_size = val;
                }
                SETTINGS_MAX_HEADER_LIST_SIZE => {
                    self.max_header_list_size = Some(val);
                }
                _ => {
                    // Unknown settings parameters MUST be ignored per RFC 7540 Section 6.5.2
                }
            }
        }
        Ok(())
    }
}

