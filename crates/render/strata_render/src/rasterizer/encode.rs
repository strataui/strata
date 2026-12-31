use super::FrameBuffer;
use std::fs::File;
use std::io::Write;
use std::path::Path;

impl FrameBuffer {
    /// Encodes the current RGBA framebuffer into a standard, spec-compliant PNG byte buffer
    /// using fast zlib/deflate compression (level 1).
    pub fn to_png_bytes(&self) -> Result<Vec<u8>, String> {
        self.to_png_bytes_with_compression(1)
    }

    /// Encodes the current RGBA framebuffer into a PNG byte buffer with selectable deflate level
    /// (`0` writes uncompressed RFC 1951 store blocks; `1..=10` compresses with `miniz_oxide`).
    pub fn to_png_bytes_with_compression(&self, level: u8) -> Result<Vec<u8>, String> {
        if self.width == 0 || self.height == 0 {
            return Err("FrameBuffer dimensions must be non-zero to encode PNG".to_string());
        }

        let mut out = Vec::new();
        // 1. PNG 8-byte signature
        out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

        // 2. IHDR Chunk (13 bytes)
        let mut ihdr_data = Vec::with_capacity(13);
        ihdr_data.extend_from_slice(&(self.width as u32).to_be_bytes());
        ihdr_data.extend_from_slice(&(self.height as u32).to_be_bytes());
        ihdr_data.push(8); // Bit depth: 8 bits per channel
        ihdr_data.push(6); // Color type: 6 = RGBA
        ihdr_data.push(0); // Compression method: 0 = Deflate
        ihdr_data.push(0); // Filter method: 0 = Standard
        ihdr_data.push(0); // Interlace method: 0 = None
        write_png_chunk(&mut out, b"IHDR", &ihdr_data);

        // 3. Raw Scanlines with Filter None (0)
        let row_stride = self.width * 4;
        let mut raw_scanlines = Vec::with_capacity(self.height * (1 + row_stride));
        for y in 0..self.height {
            raw_scanlines.push(0); // Filter type: None
            let row_start = y * row_stride;
            raw_scanlines.extend_from_slice(&self.pixels[row_start..row_start + row_stride]);
        }

        // 4. Deflate zlib stream (RFC 1950 & RFC 1951)
        let deflate_stream = if level == 0 {
            let mut stream = Vec::new();
            stream.push(0x78); // CMF: Deflate, 32K window
            stream.push(0x01); // FLG: No preset dict, check bits

            const CHUNK_SIZE: usize = 65535;
            let total = raw_scanlines.len();
            let mut offset = 0;
            while offset < total {
                let chunk_len = (total - offset).min(CHUNK_SIZE);
                let is_last = (offset + chunk_len) >= total;
                let bfinal_btype: u8 = if is_last { 0x01 } else { 0x00 };
                stream.push(bfinal_btype);

                let len_u16 = chunk_len as u16;
                let nlen_u16 = !len_u16;
                stream.extend_from_slice(&len_u16.to_le_bytes());
                stream.extend_from_slice(&nlen_u16.to_le_bytes());
                stream.extend_from_slice(&raw_scanlines[offset..offset + chunk_len]);
                offset += chunk_len;
            }

            let adler = adler32(&raw_scanlines);
            stream.extend_from_slice(&adler.to_be_bytes());
            stream
        } else {
            miniz_oxide::deflate::compress_to_vec_zlib(&raw_scanlines, level.min(10))
        };

        // 5. IDAT Chunk
        write_png_chunk(&mut out, b"IDAT", &deflate_stream);

        // 6. IEND Chunk
        write_png_chunk(&mut out, b"IEND", &[]);

        Ok(out)
    }

    /// Exports the current framebuffer to a PNG image file at the specified path.
    pub fn export_png<P: AsRef<Path>>(&self, path: P) -> std::io::Result<()> {
        let bytes = self.to_png_bytes().map_err(std::io::Error::other)?;
        let mut file = File::create(path)?;
        file.write_all(&bytes)?;
        file.flush()?;
        Ok(())
    }

    /// Computes a 64-bit difference hash (dHash) for visual regression testing and perceptual diffing.
    #[allow(clippy::needless_range_loop)]
    pub fn compute_phash(&self) -> u64 {
        if self.width == 0 || self.height == 0 {
            return 0;
        }

        let mut grid = [[0.0f32; 9]; 8];
        for y in 0..8 {
            for x in 0..9 {
                let px = (((x as f32 + 0.5) * self.width as f32 / 9.0).floor() as usize)
                    .min(self.width - 1);
                let py = (((y as f32 + 0.5) * self.height as f32 / 8.0).floor() as usize)
                    .min(self.height - 1);
                let idx = (py * self.width + px) * 4;
                let r = self.pixels[idx] as f32;
                let g = self.pixels[idx + 1] as f32;
                let b = self.pixels[idx + 2] as f32;
                grid[y][x] = 0.299 * r + 0.587 * g + 0.114 * b;
            }
        }

        let mut hash = 0u64;
        for y in 0..8 {
            for x in 0..8 {
                if grid[y][x] > grid[y][x + 1] {
                    hash |= 1u64 << (y * 8 + x);
                }
            }
        }
        hash
    }

    /// Computes the Hamming distance (number of differing bits) between two perceptual hashes.
    pub fn phash_distance(hash_a: u64, hash_b: u64) -> u32 {
        (hash_a ^ hash_b).count_ones()
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
            j += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn adler32(data: &[u8]) -> u32 {
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in data {
        s1 = (s1 + b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    (s2 << 16) | s1
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);

    let mut crc = 0xFFFF_FFFFu32;
    for &byte in chunk_type {
        let idx = ((crc ^ (byte as u32)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC_TABLE[idx];
    }
    for &byte in data {
        let idx = ((crc ^ (byte as u32)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC_TABLE[idx];
    }
    let final_crc = !crc;
    out.extend_from_slice(&final_crc.to_be_bytes());
}
