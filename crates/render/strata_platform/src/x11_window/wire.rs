//! Pure-Rust X11 protocol opcodes, wire encoder/decoder, server info, and SysV MIT-SHM segments.

// Core X11 Protocol Request Opcodes
pub const X11_OPCODE_CREATE_WINDOW: u8 = 1;
pub const X11_OPCODE_CHANGE_WINDOW_ATTRIBUTES: u8 = 2;
pub const X11_OPCODE_MAP_WINDOW: u8 = 8;
pub const X11_OPCODE_INTERN_ATOM: u8 = 16;
pub const X11_OPCODE_CHANGE_PROPERTY: u8 = 18;
pub const X11_OPCODE_SEND_EVENT: u8 = 25;
pub const X11_OPCODE_CREATE_GC: u8 = 55;
pub const X11_OPCODE_PUT_IMAGE: u8 = 72;
pub const X11_OPCODE_QUERY_EXTENSION: u8 = 98;

// Standard X11 Predefined Atoms
pub const XA_STRING: u32 = 31;
pub const XA_WM_NAME: u32 = 39;

// MIT-SHM Extension Request Opcodes (Relative to Extension Major Opcode)
pub const X11_SHM_OPCODE_ATTACH: u8 = 1;
pub const X11_SHM_OPCODE_PUT_IMAGE: u8 = 3;

/// Resolves the default X11 UNIX domain socket path from the `$DISPLAY` environment variable.
pub fn default_x11_socket_path() -> String {
    let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".to_string());
    let display_num = display
        .rsplit(':')
        .next()
        .unwrap_or("0")
        .split('.')
        .next()
        .unwrap_or("0")
        .parse::<u32>()
        .unwrap_or(0);
    format!("/tmp/.X11-unix/X{}", display_num)
}

/// Pure-Rust X11 wire protocol request encoder.
#[derive(Debug, Default)]
pub struct X11WireEncoder {
    buffer: Vec<u8>,
}

impl X11WireEncoder {
    /// Creates a new encoder with default capacity.
    pub fn new() -> Self {
        Self {
            buffer: Vec::with_capacity(256),
        }
    }

    /// Clears the encoder buffer.
    pub fn clear(&mut self) {
        self.buffer.clear();
    }

    /// Returns the encoded byte slice.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buffer
    }

    /// Reserves space for the 4-byte X11 request header: [opcode, detail, len_lo, len_hi].
    pub fn begin_request(&mut self, opcode: u8, detail: u8) {
        self.buffer.clear();
        self.buffer.push(opcode);
        self.buffer.push(detail);
        self.buffer.push(0);
        self.buffer.push(0);
    }

    /// Finalizes the request header by calculating total length in 4-byte words, padding as needed.
    pub fn finish_request(&mut self) {
        while !self.buffer.len().is_multiple_of(4) {
            self.buffer.push(0);
        }
        let len_words = (self.buffer.len() / 4) as u16;
        let len_bytes = len_words.to_ne_bytes();
        self.buffer[2] = len_bytes[0];
        self.buffer[3] = len_bytes[1];
    }

    /// Appends an 8-bit unsigned integer.
    pub fn push_u8(&mut self, val: u8) {
        self.buffer.push(val);
    }

    /// Appends a 16-bit unsigned integer in native byte order.
    pub fn push_u16(&mut self, val: u16) {
        self.buffer.extend_from_slice(&val.to_ne_bytes());
    }

    /// Appends a 16-bit signed integer in native byte order.
    pub fn push_i16(&mut self, val: i16) {
        self.buffer.extend_from_slice(&val.to_ne_bytes());
    }

    /// Appends a 32-bit unsigned integer in native byte order.
    pub fn push_u32(&mut self, val: u32) {
        self.buffer.extend_from_slice(&val.to_ne_bytes());
    }

    /// Appends arbitrary raw bytes.
    pub fn push_bytes(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// Appends a string and aligns the buffer to a 4-byte boundary.
    pub fn push_padded_string(&mut self, s: &str) {
        let bytes = s.as_bytes();
        self.buffer.extend_from_slice(bytes);
        while !self.buffer.len().is_multiple_of(4) {
            self.buffer.push(0);
        }
    }
}

/// Pure-Rust X11 wire protocol reply and event decoder.
#[derive(Debug)]
pub struct X11WireDecoder<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> X11WireDecoder<'a> {
    /// Creates a decoder over the given buffer slice.
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    /// Returns the number of remaining bytes.
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.offset)
    }

    /// Reads an 8-bit unsigned integer.
    pub fn read_u8(&mut self) -> Option<u8> {
        if self.remaining() < 1 {
            return None;
        }
        let val = self.data[self.offset];
        self.offset += 1;
        Some(val)
    }

    /// Reads a 16-bit unsigned integer in native byte order.
    pub fn read_u16(&mut self) -> Option<u16> {
        if self.remaining() < 2 {
            return None;
        }
        let val = u16::from_ne_bytes(self.data[self.offset..self.offset + 2].try_into().unwrap());
        self.offset += 2;
        Some(val)
    }

    /// Reads a 16-bit signed integer in native byte order.
    pub fn read_i16(&mut self) -> Option<i16> {
        if self.remaining() < 2 {
            return None;
        }
        let val = i16::from_ne_bytes(self.data[self.offset..self.offset + 2].try_into().unwrap());
        self.offset += 2;
        Some(val)
    }

    /// Reads a 32-bit unsigned integer in native byte order.
    pub fn read_u32(&mut self) -> Option<u32> {
        if self.remaining() < 4 {
            return None;
        }
        let val = u32::from_ne_bytes(self.data[self.offset..self.offset + 4].try_into().unwrap());
        self.offset += 4;
        Some(val)
    }

    /// Reads `n` raw bytes.
    pub fn read_bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.remaining() < n {
            return None;
        }
        let slice = &self.data[self.offset..self.offset + n];
        self.offset += n;
        Some(slice)
    }
}

/// Discovered display server properties extracted from initial X11 connection setup reply.
#[derive(Debug, Clone)]
pub struct X11ServerInfo {
    pub resource_id_base: u32,
    pub resource_id_mask: u32,
    pub root_window: u32,
    pub root_visual: u32,
    pub root_depth: u8,
    pub black_pixel: u32,
    pub white_pixel: u32,
    pub width_in_pixels: u16,
    pub height_in_pixels: u16,
}

/// SysV Shared Memory Segment backing MIT-SHM zero-copy presentation.
pub struct X11ShmSegment {
    pub shmid: libc::c_int,
    pub shmseg_id: u32,
    pub size: usize,
    pub ptr: *mut u8,
}

impl X11ShmSegment {
    /// Allocates and maps a new shared memory segment.
    pub fn new(shmseg_id: u32, size: usize) -> Result<Self, String> {
        unsafe {
            let shmid = libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o777);
            if shmid < 0 {
                return Err(format!(
                    "shmget allocation failed: {}",
                    std::io::Error::last_os_error()
                ));
            }

            let ptr = libc::shmat(shmid, std::ptr::null(), 0);
            if ptr == -1isize as *mut libc::c_void {
                libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
                return Err(format!(
                    "shmat mapping failed: {}",
                    std::io::Error::last_os_error()
                ));
            }

            // Immediately mark for removal on disconnect so resources are automatically reclaimed
            libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());

            Ok(Self {
                shmid,
                shmseg_id,
                size,
                ptr: ptr as *mut u8,
            })
        }
    }

    /// Copies a slice of BGRA8 pixel bytes into the shared memory buffer.
    pub fn write_pixels(&mut self, pixels: &[u8]) {
        let copy_len = pixels.len().min(self.size);
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.ptr, copy_len);
        }
    }
}

impl Drop for X11ShmSegment {
    fn drop(&mut self) {
        unsafe {
            libc::shmdt(self.ptr as *const libc::c_void);
        }
    }
}
