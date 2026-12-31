use std::io::Read;

use crate::fetch::FetchError;

use super::{
    DEFAULT_MAX_FRAME_SIZE, FLAG_ACK, FRAME_DATA, FRAME_HEADERS,
    FRAME_HEADER_LEN, FRAME_PING, FRAME_RST_STREAM, FRAME_SETTINGS, FRAME_WINDOW_UPDATE,
};

/// An individual HTTP/2 protocol frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Http2Frame {
    pub length: u32,
    pub frame_type: u8,
    pub flags: u8,
    pub stream_id: u32,
    pub payload: Vec<u8>,
}

impl Http2Frame {
    /// Constructs a new `Http2Frame`.
    pub fn new(frame_type: u8, flags: u8, stream_id: u32, payload: Vec<u8>) -> Self {
        Self {
            length: payload.len() as u32,
            frame_type,
            flags,
            stream_id,
            payload,
        }
    }

    /// Serializes the frame into its wire representation.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FRAME_HEADER_LEN + self.payload.len());
        let len = self.payload.len() as u32;

        out.push(((len >> 16) & 0xFF) as u8);
        out.push(((len >> 8) & 0xFF) as u8);
        out.push((len & 0xFF) as u8);

        out.push(self.frame_type);
        out.push(self.flags);

        let stream_be = (self.stream_id & 0x7FFF_FFFF).to_be_bytes();
        out.extend_from_slice(&stream_be);

        out.extend_from_slice(&self.payload);
        out
    }

    /// Validates frame invariants according to RFC 7540 Section 6.
    pub fn validate_invariants(&self) -> Result<(), FetchError> {
        match self.frame_type {
            FRAME_SETTINGS => {
                if self.stream_id != 0 {
                    return Err(FetchError::NetworkError(
                        "PROTOCOL_ERROR: SETTINGS frame stream ID must be 0".into(),
                    ));
                }
                if (self.flags & FLAG_ACK) != 0 && self.length != 0 {
                    return Err(FetchError::NetworkError(
                        "FRAME_SIZE_ERROR: ACK SETTINGS frame must have empty payload".into(),
                    ));
                }
                if !self.length.is_multiple_of(6) {
                    return Err(FetchError::NetworkError(
                        "FRAME_SIZE_ERROR: SETTINGS frame payload length must be a multiple of 6"
                            .into(),
                    ));
                }
            }
            FRAME_PING => {
                if self.stream_id != 0 {
                    return Err(FetchError::NetworkError(
                        "PROTOCOL_ERROR: PING frame stream ID must be 0".into(),
                    ));
                }
                if self.length != 8 {
                    return Err(FetchError::NetworkError(format!(
                        "FRAME_SIZE_ERROR: PING frame payload length must be exactly 8, got {}",
                        self.length
                    )));
                }
            }
            FRAME_RST_STREAM => {
                if self.stream_id == 0 {
                    return Err(FetchError::NetworkError(
                        "PROTOCOL_ERROR: RST_STREAM frame stream ID cannot be 0".into(),
                    ));
                }
                if self.length != 4 {
                    return Err(FetchError::NetworkError(format!(
                        "FRAME_SIZE_ERROR: RST_STREAM frame payload length must be exactly 4, got {}",
                        self.length
                    )));
                }
            }
            FRAME_WINDOW_UPDATE => {
                if self.length != 4 {
                    return Err(FetchError::NetworkError(format!(
                        "FRAME_SIZE_ERROR: WINDOW_UPDATE frame payload length must be exactly 4, got {}",
                        self.length
                    )));
                }
                if self.payload.len() == 4 {
                    let increment = u32::from_be_bytes([
                        self.payload[0] & 0x7F,
                        self.payload[1],
                        self.payload[2],
                        self.payload[3],
                    ]);
                    if increment == 0 {
                        return Err(FetchError::NetworkError(
                            "PROTOCOL_ERROR: WINDOW_UPDATE increment must be non-zero".into(),
                        ));
                    }
                }
            }
            FRAME_DATA | FRAME_HEADERS if self.stream_id == 0 => {
                return Err(FetchError::NetworkError(
                    "PROTOCOL_ERROR: DATA and HEADERS frames cannot have stream ID 0".into(),
                ));
            }
            _ => {}
        }
        Ok(())
    }

    /// Reads an individual frame from a synchronous byte stream, enforcing the active max frame size.
    pub fn read_from_bounded<R: Read>(
        reader: &mut R,
        max_frame_size: u32,
    ) -> Result<Self, FetchError> {
        let mut header = [0u8; FRAME_HEADER_LEN];
        reader.read_exact(&mut header).map_err(|e| {
            FetchError::NetworkError(format!("Failed to read HTTP/2 frame header: {e}"))
        })?;

        let length = ((header[0] as u32) << 16) | ((header[1] as u32) << 8) | (header[2] as u32);
        let frame_type = header[3];
        let flags = header[4];
        let stream_id = u32::from_be_bytes([header[5] & 0x7F, header[6], header[7], header[8]]);

        if length > max_frame_size {
            return Err(FetchError::NetworkError(format!(
                "FRAME_SIZE_ERROR: Frame length {length} exceeds maximum permitted frame size {max_frame_size}"
            )));
        }

        let mut payload = vec![0u8; length as usize];
        if length > 0 {
            reader.read_exact(&mut payload).map_err(|e| {
                FetchError::NetworkError(format!(
                    "Failed to read HTTP/2 frame payload ({length} bytes): {e}"
                ))
            })?;
        }

        let frame = Self {
            length,
            frame_type,
            flags,
            stream_id,
            payload,
        };

        frame.validate_invariants()?;
        Ok(frame)
    }

    /// Reads an individual frame from a synchronous byte stream using the default RFC 7540 initial limit (16,384 bytes).
    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, FetchError> {
        Self::read_from_bounded(reader, DEFAULT_MAX_FRAME_SIZE)
    }
}

// RFC 7541 Appendix A — Static Table (Indices 1..=61)
