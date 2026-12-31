use crate::swapchain::{PresentError, SwapchainFormat};
use strata_layout::Rect;

/// GPU memory residence location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GpuMemoryLocation {
    /// Resides in high-bandwidth dedicated GPU VRAM (fastest for GPU compute/raster).
    #[default]
    DeviceLocal,
    /// Resides in CPU host-visible memory directly accessible for CPU writes.
    HostVisible,
    /// Staging ring buffer for asynchronous PCIe DMA transfers.
    StagingRing,
}

/// GPU buffer allocation usage type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuBufferUsage {
    Vertex,
    Index,
    Uniform,
    Storage,
    CopySrc,
    CopyDst,
}

/// Abstract GPU VRAM buffer handle with device-allocated memory.
#[derive(Debug, Clone)]
pub struct GpuBufferHandle {
    pub id: u64,
    pub size: usize,
    pub usage: GpuBufferUsage,
    pub location: GpuMemoryLocation,
    pub alignment: usize,
    pub is_mapped: bool,
    pub data: Vec<u8>,
}

impl GpuBufferHandle {
    pub fn new(id: u64, size: usize, usage: GpuBufferUsage) -> Self {
        Self::with_location(id, size, usage, GpuMemoryLocation::DeviceLocal)
    }

    pub fn with_location(
        id: u64,
        size: usize,
        usage: GpuBufferUsage,
        location: GpuMemoryLocation,
    ) -> Self {
        let alignment = match usage {
            GpuBufferUsage::Uniform => 256,
            GpuBufferUsage::Storage => 256,
            _ => 16,
        };
        let aligned_size = Self::aligned_size(size, alignment);
        Self {
            id,
            size,
            usage,
            location,
            alignment,
            is_mapped: false,
            data: vec![0u8; aligned_size],
        }
    }

    /// Aligns buffer size to hardware requirements (e.g. 256-byte uniform alignment).
    pub const fn aligned_size(size: usize, alignment: usize) -> usize {
        if alignment == 0 {
            return size;
        }
        (size + alignment - 1) & !(alignment - 1)
    }

    /// Uploads CPU data into this GPU buffer.
    pub fn write_bytes(&mut self, offset: usize, bytes: &[u8]) {
        let end = (offset + bytes.len()).min(self.data.len());
        let copy_len = end.saturating_sub(offset);
        if copy_len > 0 {
            self.data[offset..offset + copy_len].copy_from_slice(&bytes[..copy_len]);
        }
    }

    /// Reads back bytes from this GPU buffer.
    pub fn read_bytes(&self, offset: usize, len: usize) -> &[u8] {
        let end = (offset + len).min(self.data.len());
        if offset >= self.data.len() {
            &[]
        } else {
            &self.data[offset..end]
        }
    }

    /// Maps buffer for direct CPU write access.
    pub fn map_write(&mut self) -> Result<&mut [u8], PresentError> {
        self.is_mapped = true;
        Ok(&mut self.data)
    }

    /// Maps buffer for direct CPU read access.
    pub fn map_read(&self) -> Result<&[u8], PresentError> {
        Ok(&self.data)
    }

    /// Unmaps buffer after host access.
    pub fn unmap(&mut self) {
        self.is_mapped = false;
    }
}

/// Abstract hardware GPU texture handle.
#[derive(Debug, Clone)]
pub struct GpuTextureHandle {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub format: SwapchainFormat,
    pub is_depth_stencil: bool,
    pub data: Vec<u8>,
}

impl GpuTextureHandle {
    pub fn new(id: u64, width: u32, height: u32, format: SwapchainFormat, is_depth: bool) -> Self {
        let bpp = if is_depth || format.is_depth() {
            4
        } else {
            format.bytes_per_pixel()
        };
        let size = (width as usize) * (height as usize) * bpp;
        Self {
            id,
            width,
            height,
            format,
            is_depth_stencil: is_depth || format.is_depth(),
            data: vec![0u8; size],
        }
    }

    pub fn write_pixels(&mut self, pixels: &[u8]) {
        let copy_len = pixels.len().min(self.data.len());
        self.data[..copy_len].copy_from_slice(&pixels[..copy_len]);
    }

    /// Reads RGBA pixel at integer coordinates.
    pub fn read_pixel_rgba(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let bpp = self.format.bytes_per_pixel();
        let idx = (y as usize * self.width as usize + x as usize) * bpp;
        if idx + 4 <= self.data.len() {
            if self.format == SwapchainFormat::Bgra8Unorm {
                Some([
                    self.data[idx + 2],
                    self.data[idx + 1],
                    self.data[idx],
                    self.data[idx + 3],
                ])
            } else {
                Some([
                    self.data[idx],
                    self.data[idx + 1],
                    self.data[idx + 2],
                    self.data[idx + 3],
                ])
            }
        } else {
            None
        }
    }

    /// Reads 32-bit floating point depth value at integer coordinates.
    pub fn read_depth(&self, x: u32, y: u32) -> Option<f32> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = (y as usize * self.width as usize + x as usize) * 4;
        if idx + 4 <= self.data.len() {
            Some(f32::from_ne_bytes([
                self.data[idx],
                self.data[idx + 1],
                self.data[idx + 2],
                self.data[idx + 3],
            ]))
        } else {
            None
        }
    }

    /// Clears texture contents to specified color with optional scissor rect clipping.
    pub fn clear(&mut self, color: [f32; 4], scissor: Option<Rect>) {
        let (r, g, b, a) = (
            (color[0].clamp(0.0, 1.0) * 255.0) as u8,
            (color[1].clamp(0.0, 1.0) * 255.0) as u8,
            (color[2].clamp(0.0, 1.0) * 255.0) as u8,
            (color[3].clamp(0.0, 1.0) * 255.0) as u8,
        );

        let (min_x, max_x, min_y, max_y) = if let Some(s) = scissor {
            (
                (s.x.floor() as isize).max(0).min(self.width as isize) as usize,
                (s.max_x().ceil() as isize).max(0).min(self.width as isize) as usize,
                (s.y.floor() as isize).max(0).min(self.height as isize) as usize,
                (s.max_y().ceil() as isize).max(0).min(self.height as isize) as usize,
            )
        } else {
            (0, self.width as usize, 0, self.height as usize)
        };

        let bpp = self.format.bytes_per_pixel();
        let stride = self.width as usize * bpp;

        for y in min_y..max_y {
            let row = y * stride;
            for x in min_x..max_x {
                let idx = row + x * bpp;
                if idx + 4 <= self.data.len() {
                    if self.format == SwapchainFormat::Bgra8Unorm {
                        self.data[idx] = b;
                        self.data[idx + 1] = g;
                        self.data[idx + 2] = r;
                        self.data[idx + 3] = a;
                    } else {
                        self.data[idx] = r;
                        self.data[idx + 1] = g;
                        self.data[idx + 2] = b;
                        self.data[idx + 3] = a;
                    }
                }
            }
        }
    }

    /// Clears 32-bit floating point depth texture with optional scissor rect clipping.
    pub fn clear_depth(&mut self, depth: f32, scissor: Option<Rect>) {
        let d_bytes = depth.to_ne_bytes();
        let (min_x, max_x, min_y, max_y) = if let Some(s) = scissor {
            (
                (s.x.floor() as isize).max(0).min(self.width as isize) as usize,
                (s.max_x().ceil() as isize).max(0).min(self.width as isize) as usize,
                (s.y.floor() as isize).max(0).min(self.height as isize) as usize,
                (s.max_y().ceil() as isize).max(0).min(self.height as isize) as usize,
            )
        } else {
            (0, self.width as usize, 0, self.height as usize)
        };

        let stride = self.width as usize * 4;
        for y in min_y..max_y {
            let row = y * stride;
            for x in min_x..max_x {
                let idx = row + x * 4;
                if idx + 4 <= self.data.len() {
                    self.data[idx..idx + 4].copy_from_slice(&d_bytes);
                }
            }
        }
    }
}
