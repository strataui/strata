use super::{generate_mask_key, WsError, WsFrame, WsOpcode};

/// Encodes an RFC 6455 frame into bytes.
pub fn encode_frame(
    fin: bool,
    opcode: WsOpcode,
    payload: &[u8],
    masked: bool,
    mask_key: Option<[u8; 4]>,
) -> Vec<u8> {
    let mut frame = Vec::new();

    let byte0 = if fin { 0x80 } else { 0x00 } | (opcode as u8 & 0x0F);
    frame.push(byte0);

    let mask_bit = if masked { 0x80 } else { 0x00 };
    let len = payload.len();

    if len < 126 {
        frame.push(mask_bit | (len as u8));
    } else if len <= 0xFFFF {
        frame.push(mask_bit | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(mask_bit | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }

    if masked {
        let key = mask_key.unwrap_or_else(generate_mask_key);
        frame.extend_from_slice(&key);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ key[i % 4]);
        }
    } else {
        frame.extend_from_slice(payload);
    }

    frame
}

/// Decodes an RFC 6455 frame from a byte buffer.
pub fn decode_frame(buf: &[u8]) -> Result<Option<(WsFrame, usize)>, WsError> {
    if buf.len() < 2 {
        return Ok(None);
    }

    let byte0 = buf[0];
    let fin = (byte0 & 0x80) != 0;
    let opcode_raw = byte0 & 0x0F;
    let opcode = WsOpcode::from_u8(opcode_raw)
        .ok_or_else(|| WsError::InvalidFrame(format!("Unknown opcode: 0x{opcode_raw:X}")))?;

    let byte1 = buf[1];
    let masked = (byte1 & 0x80) != 0;
    let payload_indicator = byte1 & 0x7F;

    let mut cursor = 2;

    let payload_len: usize = if payload_indicator < 126 {
        payload_indicator as usize
    } else if payload_indicator == 126 {
        if opcode.is_control() {
            return Err(WsError::ProtocolError(
                "Control frames must not have payload length > 125 bytes (RFC 6455 §5.5)".into(),
            ));
        }
        if buf.len() < cursor + 2 {
            return Ok(None);
        }
        let len_bytes: [u8; 2] = [buf[cursor], buf[cursor + 1]];
        cursor += 2;
        u16::from_be_bytes(len_bytes) as usize
    } else {
        if opcode.is_control() {
            return Err(WsError::ProtocolError(
                "Control frames must not have payload length > 125 bytes (RFC 6455 §5.5)".into(),
            ));
        }
        if buf.len() < cursor + 8 {
            return Ok(None);
        }
        let mut len_bytes = [0u8; 8];
        len_bytes.copy_from_slice(&buf[cursor..cursor + 8]);
        cursor += 8;
        u64::from_be_bytes(len_bytes) as usize
    };

    if opcode.is_control() && !fin {
        return Err(WsError::ProtocolError(
            "Control frames must not be fragmented (FIN must be true, RFC 6455 §5.5)".into(),
        ));
    }

    let mask_key = if masked {
        if buf.len() < cursor + 4 {
            return Ok(None);
        }
        let key = [
            buf[cursor],
            buf[cursor + 1],
            buf[cursor + 2],
            buf[cursor + 3],
        ];
        cursor += 4;
        Some(key)
    } else {
        None
    };

    if buf.len() < cursor + payload_len {
        return Ok(None);
    }

    let mut payload = buf[cursor..cursor + payload_len].to_vec();
    if let Some(key) = mask_key {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= key[i % 4];
        }
    }

    cursor += payload_len;

    Ok(Some((
        WsFrame {
            fin,
            opcode,
            payload,
            masked,
        },
        cursor,
    )))
}
