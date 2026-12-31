/// RFC 6455 WebSocket Frame Opcodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebSocketOpcode {
    Continuation = 0x00,
    Text = 0x01,
    Binary = 0x02,
    Close = 0x08,
    Ping = 0x09,
    Pong = 0x0A,
}

impl WebSocketOpcode {
    pub fn from_u8(b: u8) -> Option<Self> {
        match b & 0x0F {
            0x00 => Some(Self::Continuation),
            0x01 => Some(Self::Text),
            0x02 => Some(Self::Binary),
            0x08 => Some(Self::Close),
            0x09 => Some(Self::Ping),
            0x0A => Some(Self::Pong),
            _ => None,
        }
    }
}

/// Decoded RFC 6455 WebSocket frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSocketFrame {
    pub fin: bool,
    pub opcode: WebSocketOpcode,
    pub payload: Vec<u8>,
}

/// Encoder & Decoder for RFC 6455 WebSocket communication.
pub struct WebSocketCodec;

impl WebSocketCodec {
    /// Encodes a server-to-client unmasked WebSocket frame.
    pub fn encode_frame(opcode: WebSocketOpcode, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(payload.len() + 10);
        let first_byte = 0x80 | (opcode as u8); // FIN bit set
        out.push(first_byte);

        let len = payload.len();
        if len <= 125 {
            out.push(len as u8); // Unmasked (Mask bit = 0)
        } else if len <= 65535 {
            out.push(126);
            out.push((len >> 8) as u8);
            out.push((len & 0xFF) as u8);
        } else {
            out.push(127);
            for i in (0..8).rev() {
                out.push(((len as u64) >> (i * 8)) as u8);
            }
        }

        out.extend_from_slice(payload);
        out
    }

    /// Decodes a client-to-server (potentially masked) or server frame.
    /// Returns the decoded frame and total bytes consumed from the buffer.
    pub fn decode_frame(buf: &[u8]) -> Result<(WebSocketFrame, usize), &'static str> {
        if buf.len() < 2 {
            return Err("Incomplete frame header");
        }

        let first = buf[0];
        let second = buf[1];

        let fin = (first & 0x80) != 0;
        let opcode = WebSocketOpcode::from_u8(first).ok_or("Invalid opcode")?;
        let masked = (second & 0x80) != 0;
        let mut payload_len = (second & 0x7F) as usize;

        let mut offset = 2;
        if payload_len == 126 {
            if buf.len() < offset + 2 {
                return Err("Incomplete 16-bit payload length");
            }
            payload_len = ((buf[offset] as usize) << 8) | (buf[offset + 1] as usize);
            offset += 2;
        } else if payload_len == 127 {
            if buf.len() < offset + 8 {
                return Err("Incomplete 64-bit payload length");
            }
            let mut l: u64 = 0;
            for i in 0..8 {
                l = (l << 8) | (buf[offset + i] as u64);
            }
            payload_len = l as usize;
            offset += 8;
        }

        let mask_key = if masked {
            if buf.len() < offset + 4 {
                return Err("Incomplete masking key");
            }
            let key = [
                buf[offset],
                buf[offset + 1],
                buf[offset + 2],
                buf[offset + 3],
            ];
            offset += 4;
            Some(key)
        } else {
            None
        };

        if buf.len() < offset + payload_len {
            return Err("Incomplete frame payload");
        }

        let mut payload = buf[offset..offset + payload_len].to_vec();
        if let Some(key) = mask_key {
            for (i, p) in payload.iter_mut().enumerate() {
                *p ^= key[i % 4];
            }
        }

        let consumed = offset + payload_len;
        Ok((
            WebSocketFrame {
                fin,
                opcode,
                payload,
            },
            consumed,
        ))
    }
}

/// Computes FIPS 180-1 SHA-1 digest in pure Rust.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0 = 0x67452301u32;
    let mut h1 = 0xEFCDAB89u32;
    let mut h2 = 0x98BADCFEu32;
    let mut h3 = 0x10325476u32;
    let mut h4 = 0xC3D2E1F0u32;

    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0x00);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let mut a = h0;
        let mut b = h1;
        let mut c = h2;
        let mut d = h3;
        let mut e = h4;

        for (i, &w_i) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(w_i);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

/// Pure-Rust Base64 string encoding.
pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };

        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Computes standard RFC 6455 `Sec-WebSocket-Accept` header response value.
pub fn compute_sec_websocket_accept(key: &str) -> String {
    const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let concat = format!("{}{}", key.trim(), WS_GUID);
    let digest = sha1(concat.as_bytes());
    base64_encode(&digest)
}

