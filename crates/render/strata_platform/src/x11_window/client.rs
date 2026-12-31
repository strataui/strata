//! Pure-Rust X11 client connection manager communicating over UNIX domain sockets.

use super::wire::{
    X11ServerInfo, X11WireDecoder, X11WireEncoder, X11_OPCODE_CHANGE_PROPERTY,
    X11_OPCODE_CREATE_GC, X11_OPCODE_CREATE_WINDOW, X11_OPCODE_INTERN_ATOM,
    X11_OPCODE_MAP_WINDOW, X11_OPCODE_PUT_IMAGE, X11_OPCODE_QUERY_EXTENSION,
    X11_OPCODE_SEND_EVENT, X11_SHM_OPCODE_ATTACH, X11_SHM_OPCODE_PUT_IMAGE, XA_STRING,
    XA_WM_NAME,
};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// Pure-Rust X11 client connection manager communicating directly over UNIX domain sockets.
pub struct PureX11Client {
    pub stream: UnixStream,
    pub info: X11ServerInfo,
    pub next_resource_id: u32,
    pub mit_shm_opcode: Option<u8>,
    pub read_buffer: Vec<u8>,
    pub encoder: X11WireEncoder,
}

impl PureX11Client {
    /// Establishes connection to the active X server and performs the protocol handshake.
    pub fn connect(socket_path: &str) -> Result<Self, String> {
        let mut stream = UnixStream::connect(socket_path)
            .map_err(|e| format!("Cannot connect to X11 socket \"{}\": {}", socket_path, e))?;

        // 1. Connection setup packet (12 bytes)
        // Little-endian byte-order: 'l' (0x6C)
        let mut setup_packet = [0u8; 12];
        setup_packet[0] = b'l';
        setup_packet[2..4].copy_from_slice(&11u16.to_ne_bytes()); // X11 Major Version
        setup_packet[4..6].copy_from_slice(&0u16.to_ne_bytes()); // Minor Version
        stream
            .write_all(&setup_packet)
            .map_err(|e| format!("Failed to send X11 connection setup: {}", e))?;

        // 2. Read setup reply header (8 bytes)
        let mut reply_header = [0u8; 8];
        stream
            .read_exact(&mut reply_header)
            .map_err(|e| format!("Failed to read X11 setup reply header: {}", e))?;

        let status = reply_header[0];
        let extra_length = u16::from_ne_bytes(reply_header[6..8].try_into().unwrap()) as usize * 4;

        let mut extra_data = vec![0u8; extra_length];
        stream
            .read_exact(&mut extra_data)
            .map_err(|e| format!("Failed to read X11 setup extra data: {}", e))?;

        if status != 1 {
            let reason = String::from_utf8_lossy(&extra_data);
            return Err(format!("X11 server refused connection: {}", reason));
        }

        let info = Self::parse_setup_reply(&extra_data)?;

        stream
            .set_nonblocking(true)
            .map_err(|e| format!("Failed to set nonblocking stream: {}", e))?;

        let mut client = Self {
            stream,
            info,
            next_resource_id: 0,
            mit_shm_opcode: None,
            read_buffer: Vec::with_capacity(4096),
            encoder: X11WireEncoder::new(),
        };

        // Query MIT-SHM extension
        client.mit_shm_opcode = client.query_extension("MIT-SHM").ok().flatten();

        Ok(client)
    }

    /// Parses the variable-length setup reply extra data into `X11ServerInfo`.
    fn parse_setup_reply(data: &[u8]) -> Result<X11ServerInfo, String> {
        if data.len() < 32 {
            return Err("Setup reply payload too short".to_string());
        }

        let mut decoder = X11WireDecoder::new(data);
        let _release = decoder.read_u32().unwrap();
        let resource_id_base = decoder.read_u32().unwrap();
        let resource_id_mask = decoder.read_u32().unwrap();
        let _motion_buffer_size = decoder.read_u32().unwrap();
        let vendor_len = decoder.read_u16().unwrap() as usize;
        let _max_req_len = decoder.read_u16().unwrap();
        let _num_screens = decoder.read_u8().unwrap();
        let num_formats = decoder.read_u8().unwrap() as usize;

        // Skip image formats and keycodes (10 bytes)
        let _ = decoder.read_bytes(10);

        // Skip vendor string padded to 4 bytes
        let vendor_padded = (vendor_len + 3) & !3;
        let _ = decoder.read_bytes(vendor_padded);

        // Skip formats (8 bytes each)
        let formats_len = num_formats * 8;
        let _ = decoder.read_bytes(formats_len);

        // Read Screen 0
        let root_window = decoder
            .read_u32()
            .ok_or_else(|| "Failed to read root window ID".to_string())?;
        let _default_colormap = decoder.read_u32();
        let white_pixel = decoder.read_u32().unwrap_or(0xFFFFFF);
        let black_pixel = decoder.read_u32().unwrap_or(0x000000);
        let _current_input_masks = decoder.read_u32();
        let width_in_pixels = decoder.read_u16().unwrap_or(1920);
        let height_in_pixels = decoder.read_u16().unwrap_or(1080);
        let _width_in_mm = decoder.read_u16();
        let _height_in_mm = decoder.read_u16();
        let _min_maps = decoder.read_u16();
        let _max_maps = decoder.read_u16();
        let root_visual = decoder.read_u32().unwrap_or(0);
        let _backing_stores = decoder.read_u8();
        let _save_unders = decoder.read_u8();
        let root_depth = decoder.read_u8().unwrap_or(24);

        Ok(X11ServerInfo {
            resource_id_base,
            resource_id_mask,
            root_window,
            root_visual,
            root_depth,
            black_pixel,
            white_pixel,
            width_in_pixels,
            height_in_pixels,
        })
    }

    /// Allocates a unique X11 resource ID.
    pub fn allocate_id(&mut self) -> u32 {
        let id = self.info.resource_id_base | (self.next_resource_id & self.info.resource_id_mask);
        self.next_resource_id += 1;
        id
    }

    /// Sends current encoder contents down the socket.
    pub fn flush_encoder(&mut self) -> Result<(), String> {
        let bytes = self.encoder.as_bytes();
        self.stream
            .write_all(bytes)
            .map_err(|e| format!("X11 socket write error: {}", e))?;
        self.encoder.clear();
        Ok(())
    }

    /// Queries the server for an extension by name.
    pub fn query_extension(&mut self, name: &str) -> Result<Option<u8>, String> {
        self.encoder.begin_request(X11_OPCODE_QUERY_EXTENSION, 0);
        self.encoder.push_u16(name.len() as u16);
        self.encoder.push_u16(0); // Pad
        self.encoder.push_padded_string(name);
        self.encoder.finish_request();
        self.flush_encoder()?;

        // Read 32-byte reply
        let mut reply = [0u8; 32];
        let mut bytes_read = 0;
        let start = std::time::Instant::now();
        while bytes_read < 32 {
            if start.elapsed() > Duration::from_millis(500) {
                return Ok(None);
            }
            match self.stream.read(&mut reply[bytes_read..]) {
                Ok(0) => return Err("Server closed socket while querying extension".to_string()),
                Ok(n) => bytes_read += n,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) => return Err(format!("Error reading extension reply: {}", e)),
            }
        }

        let present = reply[8];
        if present == 1 {
            let major_opcode = reply[9];
            Ok(Some(major_opcode))
        } else {
            Ok(None)
        }
    }

    /// Sends a `CreateWindow` request.
    pub fn create_window(
        &mut self,
        window_id: u32,
        parent: u32,
        width: u16,
        height: u16,
    ) -> Result<(), String> {
        self.encoder.begin_request(X11_OPCODE_CREATE_WINDOW, 0); // depth 0 = copy from parent
        self.encoder.push_u32(window_id);
        self.encoder.push_u32(parent);
        self.encoder.push_i16(0); // x
        self.encoder.push_i16(0); // y
        self.encoder.push_u16(width);
        self.encoder.push_u16(height);
        self.encoder.push_u16(0); // border width
        self.encoder.push_u16(1); // class: InputOutput
        self.encoder.push_u32(0); // visual: CopyFromParent

        // Value mask: CWBackPixel (0x02) | CWEventMask (0x800)
        let value_mask = 0x0000_0802u32;
        self.encoder.push_u32(value_mask);
        self.encoder.push_u32(self.info.black_pixel);

        // Event mask: Exposure | KeyPress | KeyRelease | ButtonPress | ButtonRelease | Enter | Leave | Motion | StructureNotify | FocusChange
        let event_mask = 0x0022_807Fu32;
        self.encoder.push_u32(event_mask);

        self.encoder.finish_request();
        self.flush_encoder()
    }

    /// Sends a `MapWindow` request to display the window on screen.
    pub fn map_window(&mut self, window_id: u32) -> Result<(), String> {
        self.encoder.begin_request(X11_OPCODE_MAP_WINDOW, 0);
        self.encoder.push_u32(window_id);
        self.encoder.finish_request();
        self.flush_encoder()
    }

    /// Sends a `CreateGC` request for software blitting.
    pub fn create_gc(&mut self, gc_id: u32, drawable_id: u32) -> Result<(), String> {
        self.encoder.begin_request(X11_OPCODE_CREATE_GC, 0);
        self.encoder.push_u32(gc_id);
        self.encoder.push_u32(drawable_id);
        self.encoder.push_u32(0); // value mask: none
        self.encoder.finish_request();
        self.flush_encoder()
    }

    /// Sets the window title via `ChangeProperty` (`WM_NAME`).
    pub fn set_wm_name(&mut self, window_id: u32, title: &str) -> Result<(), String> {
        self.encoder.begin_request(X11_OPCODE_CHANGE_PROPERTY, 0); // 0 = Replace mode
        self.encoder.push_u32(window_id);
        self.encoder.push_u32(XA_WM_NAME);
        self.encoder.push_u32(XA_STRING);
        self.encoder.push_u8(8); // format: 8-bit
        self.encoder.push_u8(0); // pad
        self.encoder.push_u16(0); // pad
        self.encoder.push_u32(title.len() as u32);
        self.encoder.push_padded_string(title);
        self.encoder.finish_request();
        self.flush_encoder()
    }

    /// Attaches a shared memory segment with the X server via `MIT-SHM ShmAttach`.
    pub fn shm_attach(
        &mut self,
        shm_major: u8,
        shmseg_id: u32,
        shmid: libc::c_int,
    ) -> Result<(), String> {
        self.encoder.begin_request(shm_major, X11_SHM_OPCODE_ATTACH);
        self.encoder.push_u32(shmseg_id);
        self.encoder.push_u32(shmid as u32);
        self.encoder.push_u32(0); // read_only = false
        self.encoder.finish_request();
        self.flush_encoder()
    }

    /// Dispatches a zero-copy blit from shared memory via `MIT-SHM ShmPutImage`.
    pub fn shm_put_image(
        &mut self,
        shm_major: u8,
        drawable: u32,
        gc: u32,
        shmseg: u32,
        width: u16,
        height: u16,
    ) -> Result<(), String> {
        self.encoder
            .begin_request(shm_major, X11_SHM_OPCODE_PUT_IMAGE);
        self.encoder.push_u32(drawable);
        self.encoder.push_u32(gc);
        self.encoder.push_u16(width);
        self.encoder.push_u16(height);
        self.encoder.push_u16(0); // src_x
        self.encoder.push_u16(0); // src_y
        self.encoder.push_u16(width); // src_w
        self.encoder.push_u16(height); // src_h
        self.encoder.push_i16(0); // dst_x
        self.encoder.push_i16(0); // dst_y
        self.encoder.push_u8(24); // depth
        self.encoder.push_u8(2); // format: 2 = ZPixmap
        self.encoder.push_u8(0); // send_event = 0
        self.encoder.push_u8(0); // bpad
        self.encoder.push_u32(shmseg);
        self.encoder.push_u32(0); // offset
        self.encoder.finish_request();
        self.flush_encoder()
    }

    /// Dispatches a streaming pixel blit via standard `PutImage` (ZPixmap).
    pub fn put_image(
        &mut self,
        drawable: u32,
        gc: u32,
        width: u16,
        height: u16,
        pixels: &[u8],
    ) -> Result<(), String> {
        self.encoder.begin_request(X11_OPCODE_PUT_IMAGE, 2); // 2 = ZPixmap
        self.encoder.push_u32(drawable);
        self.encoder.push_u32(gc);
        self.encoder.push_u16(width);
        self.encoder.push_u16(height);
        self.encoder.push_i16(0); // dst_x
        self.encoder.push_i16(0); // dst_y
        self.encoder.push_u8(0); // left_pad
        self.encoder.push_u8(24); // depth
        self.encoder.push_u16(0); // pad
        self.encoder.push_bytes(pixels);
        self.encoder.finish_request();
        self.flush_encoder()
    }

    /// Queries or registers an interned atom by name.
    pub fn intern_atom(&mut self, name: &str, only_if_exists: bool) -> Result<u32, String> {
        self.encoder
            .begin_request(X11_OPCODE_INTERN_ATOM, if only_if_exists { 1 } else { 0 });
        self.encoder.push_u16(name.len() as u16);
        self.encoder.push_u16(0); // Pad
        self.encoder.push_padded_string(name);
        self.encoder.finish_request();
        self.flush_encoder()?;

        let mut reply = [0u8; 32];
        let mut bytes_read = 0;
        let start = std::time::Instant::now();
        while bytes_read < 32 {
            if start.elapsed() > Duration::from_millis(500) {
                return Err("Timeout reading InternAtom reply".to_string());
            }
            match self.stream.read(&mut reply[bytes_read..]) {
                Ok(0) => return Err("Server closed socket while reading InternAtom".to_string()),
                Ok(n) => bytes_read += n,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) => return Err(format!("Error reading InternAtom reply: {}", e)),
            }
        }
        if reply[0] != 1 {
            return Err("InternAtom returned error reply".to_string());
        }
        let atom = u32::from_ne_bytes(reply[8..12].try_into().unwrap());
        Ok(atom)
    }

    /// Sends a synthetic 32-bit ClientMessage event to a destination window.
    pub fn send_client_message(
        &mut self,
        dest_window: u32,
        event_mask: u32,
        target_window: u32,
        message_type: u32,
        data: [u32; 5],
    ) -> Result<(), String> {
        self.encoder.begin_request(X11_OPCODE_SEND_EVENT, 0); // propagate = false
        self.encoder.push_u32(dest_window);
        self.encoder.push_u32(event_mask);
        // 32-byte ClientMessage packet
        self.encoder.push_u8(33); // ClientMessage opcode
        self.encoder.push_u8(32); // 32-bit format
        self.encoder.push_u16(0); // Sequence number
        self.encoder.push_u32(target_window);
        self.encoder.push_u32(message_type);
        for &d in &data {
            self.encoder.push_u32(d);
        }
        self.encoder.finish_request();
        self.flush_encoder()
    }
}
