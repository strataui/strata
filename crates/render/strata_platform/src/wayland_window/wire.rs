use crate::raw_abi::wayland::WaylandHeader;
use std::os::unix::io::RawFd;

/// Low-level Wayland wire protocol message encoder.
#[derive(Debug, Default)]
pub struct WaylandEncoder {
    buffer: Vec<u8>,
}

impl WaylandEncoder {
    /// Creates a new empty message encoder.
    pub fn new() -> Self {
        Self {
            buffer: Vec::with_capacity(128),
        }
    }

    /// Clears the encoder buffer.
    pub fn clear(&mut self) {
        self.buffer.clear();
    }

    /// Returns the encoded message slice.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buffer
    }

    /// Reserves space for the 8-byte Wayland header.
    pub fn begin_message(&mut self) {
        self.buffer.clear();
        self.buffer.extend_from_slice(&[0u8; 8]);
    }

    /// Finalizes the header with the target object ID and opcode.
    pub fn finish_message(&mut self, object_id: u32, opcode: u16) {
        let size = self.buffer.len() as u16;
        let header = WaylandHeader {
            object_id,
            opcode,
            size,
        };
        self.buffer[0..8].copy_from_slice(&header.to_bytes());
    }

    /// Appends a 32-bit unsigned integer.
    pub fn push_u32(&mut self, val: u32) {
        self.buffer.extend_from_slice(&val.to_ne_bytes());
    }

    /// Appends a 32-bit signed integer.
    pub fn push_i32(&mut self, val: i32) {
        self.buffer.extend_from_slice(&val.to_ne_bytes());
    }

    /// Appends a 24.8 signed fixed-point value.
    pub fn push_fixed(&mut self, val: f64) {
        let fixed = (val * 256.0) as i32;
        self.push_i32(fixed);
    }

    /// Appends a length-prefixed, null-terminated, 4-byte aligned string.
    pub fn push_string(&mut self, s: &str) {
        let bytes = s.as_bytes();
        let len = (bytes.len() + 1) as u32; // including trailing null
        self.push_u32(len);
        self.buffer.extend_from_slice(bytes);
        self.buffer.push(0); // trailing null
                             // Align to 4 bytes
        while !self.buffer.len().is_multiple_of(4) {
            self.buffer.push(0);
        }
    }
}

/// Low-level Wayland wire protocol message decoder.
#[derive(Debug)]
pub struct WaylandDecoder<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> WaylandDecoder<'a> {
    /// Creates a decoder for the specified message payload (after the 8-byte header).
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    /// Remaining undecoded bytes.
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.offset)
    }

    /// Reads a 32-bit unsigned integer.
    pub fn read_u32(&mut self) -> Option<u32> {
        if self.remaining() < 4 {
            return None;
        }
        let val = u32::from_ne_bytes(self.data[self.offset..self.offset + 4].try_into().unwrap());
        self.offset += 4;
        Some(val)
    }

    /// Reads a 32-bit signed integer.
    pub fn read_i32(&mut self) -> Option<i32> {
        if self.remaining() < 4 {
            return None;
        }
        let val = i32::from_ne_bytes(self.data[self.offset..self.offset + 4].try_into().unwrap());
        self.offset += 4;
        Some(val)
    }

    /// Reads a 24.8 signed fixed-point number as f64.
    pub fn read_fixed(&mut self) -> Option<f64> {
        self.read_i32().map(|fixed| fixed as f64 / 256.0)
    }

    /// Reads a length-prefixed, 4-byte aligned string.
    pub fn read_string(&mut self) -> Option<String> {
        let len = self.read_u32()? as usize;
        if len == 0 || self.remaining() < len {
            return None;
        }
        let raw_str = &self.data[self.offset..self.offset + len];
        let aligned_len = (len + 3) & !3;
        self.offset += aligned_len.min(self.remaining());

        let trimmed = if let Some(null_pos) = raw_str.iter().position(|&b| b == 0) {
            &raw_str[..null_pos]
        } else {
            raw_str
        };
        String::from_utf8(trimmed.to_vec()).ok()
    }
}

/// Helper to send bytes with an optional file descriptor via `sendmsg` (`SCM_RIGHTS`).
pub(super) fn sendmsg_with_fd(
    socket_fd: RawFd,
    data: &[u8],
    fd_to_send: Option<RawFd>,
) -> std::io::Result<()> {
    unsafe {
        let mut iov = libc::iovec {
            iov_base: data.as_ptr() as *mut libc::c_void,
            iov_len: data.len(),
        };

        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;

        if let Some(fd) = fd_to_send {
            let cmsg_space = libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) as usize;
            let mut cmsg_buf = vec![0u8; cmsg_space];

            msg.msg_control = cmsg_buf.as_mut_ptr() as *mut libc::c_void;
            msg.msg_controllen = cmsg_space;

            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as usize;

            let fd_ptr = libc::CMSG_DATA(cmsg) as *mut RawFd;
            std::ptr::write_unaligned(fd_ptr, fd);

            let ret = libc::sendmsg(socket_fd, &msg, 0);
            if ret < 0 {
                return Err(std::io::Error::last_os_error());
            }
        } else {
            let ret = libc::sendmsg(socket_fd, &msg, 0);
            if ret < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

/// Creates a POSIX shared memory file descriptor of the requested byte size.
fn create_shm_fd(size: usize) -> std::io::Result<RawFd> {
    unsafe {
        let name = std::ffi::CString::new("strata-wayland-shm").unwrap();
        let mut fd = libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING);
        if fd < 0 {
            // Fallback: temp file in XDG_RUNTIME_DIR or /tmp
            let path = if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
                format!("{}/strata-shm-XXXXXX\0", runtime)
            } else {
                "/tmp/strata-shm-XXXXXX\0".to_string()
            };
            let mut template = path.into_bytes();
            fd = libc::mkostemp(template.as_mut_ptr() as *mut libc::c_char, libc::O_CLOEXEC);
            if fd >= 0 {
                libc::unlink(template.as_ptr() as *const libc::c_char);
            }
        }
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }

        if libc::ftruncate(fd, size as libc::off_t) < 0 {
            libc::close(fd);
            return Err(std::io::Error::last_os_error());
        }

        Ok(fd)
    }
}

/// Shared memory buffer mapping for software surface swapchain presentation.
pub struct ShmBuffer {
    pub fd: RawFd,
    pub pool_id: u32,
    pub buffer_id: u32,
    pub width: u32,
    pub height: u32,
    pub size: usize,
    pub ptr: *mut u8,
}

impl ShmBuffer {
    /// Allocates and mmaps a new shared memory pixel buffer.
    pub fn new(pool_id: u32, buffer_id: u32, width: u32, height: u32) -> Result<Self, String> {
        let size = (width * height * 4) as usize;
        let fd = create_shm_fd(size).map_err(|e| format!("Failed to create shm fd: {}", e))?;

        let ptr = unsafe {
            let p = libc::mmap(
                std::ptr::null_mut(),
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            );
            if p == libc::MAP_FAILED {
                libc::close(fd);
                return Err("Failed to mmap shm fd".to_string());
            }
            p as *mut u8
        };

        Ok(Self {
            fd,
            pool_id,
            buffer_id,
            width,
            height,
            size,
            ptr,
        })
    }

    /// Copies BGRA pixels into the mapped shared memory area.
    pub fn write_pixels(&mut self, pixels: &[u8]) {
        let copy_len = pixels.len().min(self.size);
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.ptr, copy_len);
        }
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr as *mut libc::c_void, self.size);
            libc::close(self.fd);
        }
    }
}
