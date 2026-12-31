use std::sync::OnceLock;

use crate::fetch::FetchError;
use crate::huffman_table::HUFFMAN_CODE_TABLE;

pub const STATIC_TABLE: &[(&str, &str)] = &[
    ("", ""), // 0 is unused in 1-based indexing
    (":authority", ""),
    (":method", "GET"),
    (":method", "POST"),
    (":path", "/"),
    (":path", "/index.html"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "200"),
    (":status", "204"),
    (":status", "206"),
    (":status", "304"),
    (":status", "400"),
    (":status", "404"),
    (":status", "500"),
    ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"),
    ("accept-language", ""),
    ("accept-ranges", ""),
    ("accept", ""),
    ("access-control-allow-origin", ""),
    ("age", ""),
    ("allow", ""),
    ("authorization", ""),
    ("cache-control", ""),
    ("content-disposition", ""),
    ("content-encoding", ""),
    ("content-language", ""),
    ("content-length", ""),
    ("content-location", ""),
    ("content-range", ""),
    ("content-type", ""),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("expect", ""),
    ("expires", ""),
    ("from", ""),
    ("host", ""),
    ("if-match", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("if-range", ""),
    ("if-unmodified-since", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("max-forwards", ""),
    ("proxy-authenticate", ""),
    ("proxy-authorization", ""),
    ("range", ""),
    ("referer", ""),
    ("refresh", ""),
    ("retry-after", ""),
    ("server", ""),
    ("set-cookie", ""),
    ("strict-transport-security", ""),
    ("transfer-encoding", ""),
    ("user-agent", ""),
    ("vary", ""),
    ("via", ""),
    ("www-authenticate", ""),
];

// RFC 7541 Appendix B: Huffman Decoding Prefix Tree Node
#[derive(Clone, Copy, Default)]
struct HuffmanNode {
    left: u16,   // Index of left child (bit 0); 0 means unallocated
    right: u16,  // Index of right child (bit 1); 0 means unallocated
    symbol: u16, // Decoded symbol (0..=255 for octet, 256 for EOS, 0xFFFF for branch)
}

fn get_huffman_tree() -> &'static [HuffmanNode] {
    static TREE: OnceLock<Vec<HuffmanNode>> = OnceLock::new();
    TREE.get_or_init(|| {
        let mut nodes = Vec::with_capacity(600);
        // Root node at index 0
        nodes.push(HuffmanNode {
            left: 0,
            right: 0,
            symbol: 0xFFFF,
        });

        for (sym, &(code, len)) in HUFFMAN_CODE_TABLE.iter().enumerate() {
            let mut curr = 0;
            for i in (0..len).rev() {
                let bit = ((code >> i) & 1) != 0;
                let next_idx = if !bit {
                    let left = nodes[curr].left;
                    if left == 0 {
                        let new_idx = nodes.len() as u16;
                        nodes.push(HuffmanNode {
                            left: 0,
                            right: 0,
                            symbol: 0xFFFF,
                        });
                        nodes[curr].left = new_idx;
                        new_idx
                    } else {
                        left
                    }
                } else {
                    let right = nodes[curr].right;
                    if right == 0 {
                        let new_idx = nodes.len() as u16;
                        nodes.push(HuffmanNode {
                            left: 0,
                            right: 0,
                            symbol: 0xFFFF,
                        });
                        nodes[curr].right = new_idx;
                        new_idx
                    } else {
                        right
                    }
                };
                curr = next_idx as usize;
            }
            nodes[curr].symbol = sym as u16;
        }

        nodes
    })
}

/// Decodes an HPACK Huffman-encoded octet slice into a UTF-8 string per RFC 7541 Section 5.2.
pub fn decode_huffman_string(raw: &[u8]) -> Result<String, FetchError> {
    let tree = get_huffman_tree();
    let mut out = Vec::with_capacity(raw.len());
    let mut curr = 0;

    for &b in raw {
        for bit_idx in (0..8).rev() {
            let bit = ((b >> bit_idx) & 1) != 0;
            let next = if !bit {
                tree[curr].left as usize
            } else {
                tree[curr].right as usize
            };

            if next == 0 {
                return Err(FetchError::NetworkError(
                    "Invalid HPACK Huffman bit code".into(),
                ));
            }

            let sym = tree[next].symbol;
            if sym != 0xFFFF {
                if sym == 256 {
                    return Err(FetchError::NetworkError(
                        "EOS symbol found in HPACK string".into(),
                    ));
                }
                out.push(sym as u8);
                curr = 0; // Reset to root
            } else {
                curr = next;
            }
        }
    }

    // Per RFC 7541 Section 5.2: At the end of the sequence, any remaining bits in the last octet
    // must be padding corresponding to the prefix of EOS (all 1s), and strictly less than 8 bits.
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Encodes an integer into a byte vector with a given prefix size per RFC 7541 Section 5.1.
pub fn encode_integer(mut value: usize, prefix_bits: u8, prefix_mask: u8) -> Vec<u8> {
    let max_prefix = (1 << prefix_bits) - 1;
    if value < max_prefix {
        return vec![prefix_mask | (value as u8)];
    }

    let mut out = vec![prefix_mask | (max_prefix as u8)];
    value -= max_prefix;

    while value >= 128 {
        out.push(((value % 128) as u8) | 0x80);
        value /= 128;
    }
    out.push(value as u8);
    out
}

/// Decodes an integer from a byte slice with a given prefix size per RFC 7541 Section 5.1.
pub fn decode_integer(slice: &[u8], prefix_bits: u8) -> Result<(usize, usize), FetchError> {
    if slice.is_empty() {
        return Err(FetchError::NetworkError("Truncated HPACK integer".into()));
    }

    let mask = (1usize << prefix_bits) - 1;
    let first = slice[0] as usize & mask;
    if first < mask {
        return Ok((first, 1));
    }

    let mut value = mask;
    let mut m = 0;
    let mut cursor = 1;

    while cursor < slice.len() {
        let b = slice[cursor];
        cursor += 1;
        value += ((b & 0x7F) as usize) << m;
        m += 7;
        if (b & 0x80) == 0 {
            return Ok((value, cursor));
        }
        if m >= 28 {
            return Err(FetchError::NetworkError("HPACK integer overflow".into()));
        }
    }

    Err(FetchError::NetworkError(
        "Truncated HPACK multi-byte integer".into(),
    ))
}

/// Encodes a string literal into an HPACK octet sequence (uncompressed literal, H=0).
pub fn encode_string_literal(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = encode_integer(bytes.len(), 7, 0x00);
    out.extend_from_slice(bytes);
    out
}

/// Decodes an HPACK string literal starting at cursor, supporting both plain and Huffman encoding.
pub fn decode_string_literal(slice: &[u8]) -> Result<(String, usize), FetchError> {
    if slice.is_empty() {
        return Err(FetchError::NetworkError(
            "Truncated HPACK string literal".into(),
        ));
    }
    let is_huffman = (slice[0] & 0x80) != 0;
    let (length, consumed) = decode_integer(slice, 7)?;

    if slice.len() < consumed + length {
        return Err(FetchError::NetworkError(
            "Truncated HPACK string body".into(),
        ));
    }

    let raw = &slice[consumed..consumed + length];
    let s = if is_huffman {
        decode_huffman_string(raw)?
    } else {
        String::from_utf8_lossy(raw).into_owned()
    };

    Ok((s, consumed + length))
}

/// Stateful HPACK decoder maintaining dynamic table per RFC 7541.
#[derive(Debug, Clone, Default)]
pub struct HpackDecoder {
    pub dynamic_table: Vec<(String, String)>,
    pub max_table_size: usize,
    pub current_table_size: usize,
}

impl HpackDecoder {
    pub fn new() -> Self {
        Self {
            dynamic_table: Vec::new(),
            max_table_size: 4096,
            current_table_size: 0,
        }
    }

    /// Retrieves an entry by 1-based combined static and dynamic table index.
    pub fn get_header(&self, index: usize) -> Result<(String, String), FetchError> {
        if index == 0 {
            return Err(FetchError::NetworkError("HPACK index 0 is invalid".into()));
        }
        if index < STATIC_TABLE.len() {
            let (k, v) = STATIC_TABLE[index];
            return Ok((k.to_string(), v.to_string()));
        }

        let dyn_idx = index - STATIC_TABLE.len();
        if dyn_idx < self.dynamic_table.len() {
            return Ok(self.dynamic_table[dyn_idx].clone());
        }

        Err(FetchError::NetworkError(format!(
            "HPACK index {index} out of table bounds"
        )))
    }

    /// Retrieves a header name by 1-based combined index.
    pub fn get_name(&self, index: usize) -> Result<String, FetchError> {
        self.get_header(index).map(|(name, _)| name)
    }

    /// Adds a new header entry to the dynamic table with FIFO eviction per RFC 7541 Section 4.1.
    pub fn add_entry(&mut self, name: String, value: String) {
        let entry_size = name.len() + value.len() + 32;
        while self.current_table_size + entry_size > self.max_table_size
            && !self.dynamic_table.is_empty()
        {
            if let Some((old_name, old_val)) = self.dynamic_table.pop() {
                let old_size = old_name.len() + old_val.len() + 32;
                self.current_table_size = self.current_table_size.saturating_sub(old_size);
            }
        }

        if entry_size <= self.max_table_size {
            self.current_table_size += entry_size;
            self.dynamic_table.insert(0, (name, value));
        }
    }

    /// Decodes an HPACK header block into key-value pairs.
    pub fn decode_header_block(
        &mut self,
        block: &[u8],
    ) -> Result<Vec<(String, String)>, FetchError> {
        let mut headers = Vec::new();
        let mut cursor = 0;

        while cursor < block.len() {
            let b = block[cursor];

            if (b & 0x80) != 0 {
                // Indexed Header Field: 1xxxxxxx (7-bit prefix)
                let (index, consumed) = decode_integer(&block[cursor..], 7)?;
                cursor += consumed;
                let header = self.get_header(index)?;
                headers.push(header);
            } else if (b & 0x40) != 0 {
                // Literal with Incremental Indexing: 01xxxxxx (6-bit prefix)
                let (index, consumed) = decode_integer(&block[cursor..], 6)?;
                cursor += consumed;

                let name = if index > 0 {
                    self.get_name(index)?
                } else {
                    let (n, n_consumed) = decode_string_literal(&block[cursor..])?;
                    cursor += n_consumed;
                    n
                };

                let (val, v_consumed) = decode_string_literal(&block[cursor..])?;
                cursor += v_consumed;

                self.add_entry(name.clone(), val.clone());
                headers.push((name, val));
            } else if (b & 0x20) != 0 {
                // Dynamic Table Size Update: 001xxxxx (5-bit prefix)
                let (new_size, consumed) = decode_integer(&block[cursor..], 5)?;
                cursor += consumed;
                self.max_table_size = new_size;
                while self.current_table_size > self.max_table_size
                    && !self.dynamic_table.is_empty()
                {
                    if let Some((old_name, old_val)) = self.dynamic_table.pop() {
                        let old_size = old_name.len() + old_val.len() + 32;
                        self.current_table_size = self.current_table_size.saturating_sub(old_size);
                    }
                }
            } else {
                // Literal without Indexing (0000xxxx) or Never Indexed (0001xxxx) (4-bit prefix)
                let (index, consumed) = decode_integer(&block[cursor..], 4)?;
                cursor += consumed;

                let name = if index > 0 {
                    self.get_name(index)?
                } else {
                    let (n, n_consumed) = decode_string_literal(&block[cursor..])?;
                    cursor += n_consumed;
                    n
                };

                let (val, v_consumed) = decode_string_literal(&block[cursor..])?;
                cursor += v_consumed;
                headers.push((name, val));
            }
        }

        Ok(headers)
    }
}

/// Convenience function to decode HPACK headers with a clean ephemeral decoder.
pub fn decode_hpack_headers(block: &[u8]) -> Result<Vec<(String, String)>, FetchError> {
    let mut decoder = HpackDecoder::new();
    decoder.decode_header_block(block)
}

/// Encodes a list of header key-value pairs into an HPACK header block.
pub fn encode_hpack_headers(headers: &[(&str, &str)]) -> Vec<u8> {
    let mut block = Vec::new();

    for &(k, v) in headers {
        let k_lower = k.to_ascii_lowercase();

        let mut matched_index = None;
        let mut name_matched_index = None;

        for (idx, &(s_k, s_v)) in STATIC_TABLE.iter().enumerate().skip(1) {
            if s_k == k_lower {
                if name_matched_index.is_none() {
                    name_matched_index = Some(idx);
                }
                if s_v == v {
                    matched_index = Some(idx);
                    break;
                }
            }
        }

        if let Some(idx) = matched_index {
            // Indexed Header Field Representation: 1xxxxxxx
            block.extend(encode_integer(idx, 7, 0x80));
        } else if let Some(idx) = name_matched_index {
            // Literal Header Field without Indexing — Indexed Name: 0000xxxx
            block.extend(encode_integer(idx, 4, 0x00));
            block.extend(encode_string_literal(v));
        } else {
            // Literal Header Field without Indexing — New Name: 00000000
            block.push(0x00);
            block.extend(encode_string_literal(&k_lower));
            block.extend(encode_string_literal(v));
        }
    }

    block
}

