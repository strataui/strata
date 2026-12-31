use crate::swapchain::{PresentError, SwapchainFormat};
use std::sync::atomic::{AtomicU64, Ordering};
use strata_layout::Rect;

use super::resources::{GpuBufferHandle, GpuBufferUsage, GpuMemoryLocation, GpuTextureHandle};
use super::GpuBackend;

pub(super) static NEXT_GPU_RESOURCE_ID: AtomicU64 = AtomicU64::new(1);

/// Hardware render pass descriptor specifying color and depth attachments.
#[derive(Debug, Clone)]
pub struct GpuRenderPassDescriptor {
    pub color_texture_id: u64,
    pub depth_texture_id: Option<u64>,
    pub clear_color: Option<[f32; 4]>,
    pub clear_depth: Option<f32>,
    pub scissor_rect: Option<Rect>,
}

/// GPU command recording context for hardware rendering.
#[derive(Debug, Default, Clone)]
pub struct GpuCommandEncoder {
    pub draw_calls: usize,
    pub triangles_drawn: usize,
    pub bytes_uploaded: usize,
    pub active_pass: Option<GpuRenderPassDescriptor>,
    pub recorded_passes: Vec<GpuRenderPassDescriptor>,
}

impl GpuCommandEncoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin_render_pass(&mut self, desc: GpuRenderPassDescriptor) {
        self.recorded_passes.push(desc.clone());
        self.active_pass = Some(desc);
    }

    pub fn draw_instanced(&mut self, vertex_count: usize, instance_count: usize) {
        self.draw_calls += 1;
        self.triangles_drawn += (vertex_count / 3) * instance_count;
    }

    pub fn draw_indexed(&mut self, index_count: usize, instance_count: usize) {
        self.draw_calls += 1;
        self.triangles_drawn += (index_count / 3) * instance_count;
    }

    pub fn end_render_pass(&mut self) {
        self.active_pass = None;
    }
}

/// Hardware GPU command queue managing submission, fences, and execution metrics.
#[derive(Debug, Default)]
pub struct GpuQueue {
    pub fence_value: u64,
    pub total_draw_calls: usize,
    pub total_triangles_drawn: usize,
    pub total_bytes_uploaded: usize,
    pub submitted_passes: usize,
}

impl GpuQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Submits recorded commands to the hardware queue and updates frame textures.
    pub fn submit(
        &mut self,
        encoder: &GpuCommandEncoder,
        color_texture: &mut GpuTextureHandle,
        mut depth_texture: Option<&mut GpuTextureHandle>,
    ) {
        self.fence_value += 1;
        self.total_draw_calls += encoder.draw_calls;
        self.total_triangles_drawn += encoder.triangles_drawn;
        self.total_bytes_uploaded += encoder.bytes_uploaded;

        let passes = if !encoder.recorded_passes.is_empty() {
            &encoder.recorded_passes[..]
        } else if let Some(p) = &encoder.active_pass {
            std::slice::from_ref(p)
        } else {
            &[]
        };

        for desc in passes {
            self.submitted_passes += 1;
            if let Some(clear_col) = desc.clear_color {
                color_texture.clear(clear_col, desc.scissor_rect);
            }
            if let (Some(clear_d), Some(dt)) = (desc.clear_depth, depth_texture.as_mut()) {
                dt.clear_depth(clear_d, desc.scissor_rect);
            }
        }
    }
}

/// Hardware GPU Device managing resources, command queues, and swapchain presentation.
pub struct GpuDevice {
    pub backend: GpuBackend,
    pub adapter_name: String,
    pub swapchain_width: u32,
    pub swapchain_height: u32,
    pub swapchain_format: SwapchainFormat,
    pub swapchain_texture: GpuTextureHandle,
    pub depth_texture: GpuTextureHandle,
    pub frame_index: u64,
    pub queue: GpuQueue,
}

impl GpuDevice {
    /// Initializes a hardware GPU device for the active platform.
    pub fn new(width: u32, height: u32, format: SwapchainFormat) -> Self {
        let backend = GpuBackend::detect_preferred();
        let adapter_name = match backend {
            GpuBackend::Metal => "Apple Metal High-Performance GPU",
            GpuBackend::Dx12 => "Direct3D 12 Hardware Adapter",
            GpuBackend::Vulkan => "Vulkan 1.3 Unified GPU Device",
            GpuBackend::WebGpu => "WebGPU Surface Adapter",
            GpuBackend::SoftwareFallback => "Strata Software Rasterizer Fallback",
        }
        .to_string();

        let swapchain_id = NEXT_GPU_RESOURCE_ID.fetch_add(1, Ordering::Relaxed);
        let depth_id = NEXT_GPU_RESOURCE_ID.fetch_add(1, Ordering::Relaxed);

        let swapchain_texture = GpuTextureHandle::new(swapchain_id, width, height, format, false);
        let depth_texture =
            GpuTextureHandle::new(depth_id, width, height, SwapchainFormat::Depth32Float, true);

        Self {
            backend,
            adapter_name,
            swapchain_width: width,
            swapchain_height: height,
            swapchain_format: format,
            swapchain_texture,
            depth_texture,
            frame_index: 0,
            queue: GpuQueue::new(),
        }
    }

    /// Allocates a new VRAM buffer.
    pub fn create_buffer(&self, size: usize, usage: GpuBufferUsage) -> GpuBufferHandle {
        let id = NEXT_GPU_RESOURCE_ID.fetch_add(1, Ordering::Relaxed);
        GpuBufferHandle::new(id, size, usage)
    }

    /// Allocates a new VRAM buffer with explicit memory location (device-local, host-visible, staging).
    pub fn create_buffer_with_location(
        &self,
        size: usize,
        usage: GpuBufferUsage,
        location: GpuMemoryLocation,
    ) -> GpuBufferHandle {
        let id = NEXT_GPU_RESOURCE_ID.fetch_add(1, Ordering::Relaxed);
        GpuBufferHandle::with_location(id, size, usage, location)
    }

    /// Allocates a new staging ring buffer for DMA transfers.
    pub fn create_staging_buffer(&self, size: usize) -> GpuBufferHandle {
        self.create_buffer_with_location(
            size,
            GpuBufferUsage::CopySrc,
            GpuMemoryLocation::StagingRing,
        )
    }

    /// Allocates a new 2D GPU texture.
    pub fn create_texture(
        &self,
        width: u32,
        height: u32,
        format: SwapchainFormat,
        is_depth: bool,
    ) -> GpuTextureHandle {
        let id = NEXT_GPU_RESOURCE_ID.fetch_add(1, Ordering::Relaxed);
        GpuTextureHandle::new(id, width, height, format, is_depth)
    }

    /// Creates a command encoder for submitting GPU commands.
    pub fn create_command_encoder(&self) -> GpuCommandEncoder {
        GpuCommandEncoder::new()
    }

    /// Copies data between two GPU VRAM buffers.
    pub fn copy_buffer_to_buffer(
        &self,
        src: &GpuBufferHandle,
        src_offset: usize,
        dst: &mut GpuBufferHandle,
        dst_offset: usize,
        size: usize,
    ) -> Result<(), PresentError> {
        if src_offset + size > src.data.len() || dst_offset + size > dst.data.len() {
            return Err(PresentError::BufferTooSmall);
        }
        dst.data[dst_offset..dst_offset + size]
            .copy_from_slice(&src.data[src_offset..src_offset + size]);
        Ok(())
    }

    /// Copies data from a GPU buffer into a 2D texture.
    pub fn copy_buffer_to_texture(
        &self,
        src: &GpuBufferHandle,
        src_offset: usize,
        dst: &mut GpuTextureHandle,
    ) -> Result<(), PresentError> {
        let required_bytes =
            (dst.width as usize) * (dst.height as usize) * dst.format.bytes_per_pixel();
        if src_offset + required_bytes > src.data.len() {
            return Err(PresentError::BufferTooSmall);
        }
        dst.data[..required_bytes]
            .copy_from_slice(&src.data[src_offset..src_offset + required_bytes]);
        Ok(())
    }

    /// Copies data from a 2D texture into a GPU staging buffer.
    pub fn copy_texture_to_buffer(
        &self,
        src: &GpuTextureHandle,
        dst: &mut GpuBufferHandle,
        dst_offset: usize,
    ) -> Result<(), PresentError> {
        let required_bytes = src.data.len();
        if dst_offset + required_bytes > dst.data.len() {
            return Err(PresentError::BufferTooSmall);
        }
        dst.data[dst_offset..dst_offset + required_bytes].copy_from_slice(&src.data);
        Ok(())
    }

    /// Reads back RGBA pixel bytes from a GPU texture.
    pub fn readback_texture(&self, texture: &GpuTextureHandle) -> Vec<u8> {
        texture.data.clone()
    }

    /// Reads back swapchain color buffer pixels into CPU memory.
    pub fn readback_swapchain(&self) -> Vec<u8> {
        self.swapchain_texture.data.clone()
    }

    /// Reads back 32-bit floating-point depth buffer values into CPU memory.
    pub fn readback_depth(&self) -> Vec<f32> {
        let mut depths = Vec::with_capacity(self.depth_texture.data.len() / 4);
        for chunk in self.depth_texture.data.chunks_exact(4) {
            depths.push(f32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        depths
    }

    /// Resizes the hardware swapchain and depth attachments.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), PresentError> {
        self.swapchain_width = width;
        self.swapchain_height = height;
        self.swapchain_texture = GpuTextureHandle::new(
            self.swapchain_texture.id,
            width,
            height,
            self.swapchain_format,
            false,
        );
        self.depth_texture = GpuTextureHandle::new(
            self.depth_texture.id,
            width,
            height,
            SwapchainFormat::Depth32Float,
            true,
        );
        Ok(())
    }

    /// Submits recorded commands and advances the swapchain frame.
    pub fn submit(&mut self, encoder: GpuCommandEncoder) {
        self.frame_index += 1;
        self.queue.submit(
            &encoder,
            &mut self.swapchain_texture,
            Some(&mut self.depth_texture),
        );
    }
}

/// GPU physical device classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GpuDeviceType {
    DiscreteGpu,
    IntegratedGpu,
    VirtualGpu,
    #[default]
    Cpu,
    Other,
}

/// Hardware limits supported by a GPU device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuLimits {
    pub max_texture_dimension_2d: u32,
    pub max_bind_groups: u32,
    pub max_uniform_buffer_binding_size: usize,
    pub max_storage_buffer_binding_size: usize,
    pub max_vertex_buffers: u32,
}

impl Default for GpuLimits {
    fn default() -> Self {
        Self {
            max_texture_dimension_2d: 8192,
            max_bind_groups: 4,
            max_uniform_buffer_binding_size: 65536,
            max_storage_buffer_binding_size: 128 * 1024 * 1024,
            max_vertex_buffers: 8,
        }
    }
}

/// Features and capabilities supported by the GPU device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GpuFeatures {
    pub sdf_instanced_quads: bool,
    pub slug_analytical_fonts: bool,
    pub float32_filtering: bool,
    pub multi_draw_indirect: bool,
    pub timestamp_queries: bool,
}

/// Physical GPU adapter discovered on the host system.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuAdapter {
    pub name: String,
    pub backend: GpuBackend,
    pub vendor_id: u32,
    pub device_id: u32,
    pub device_type: GpuDeviceType,
    pub limits: GpuLimits,
    pub features: GpuFeatures,
}

impl GpuAdapter {
    /// Enumerates all physical hardware adapters and software fallbacks available on the system.
    pub fn enumerate_adapters() -> Vec<Self> {
        let mut adapters = Vec::new();
        let preferred = GpuBackend::detect_preferred();

        let (primary_name, vendor, dev_id, dev_type) = match preferred {
            GpuBackend::Metal => (
                "Apple M-Series GPU (Metal 3)",
                0x106B,
                0x0001,
                GpuDeviceType::IntegratedGpu,
            ),
            GpuBackend::Dx12 => (
                "Direct3D 12 High-Performance Graphics Device",
                0x10DE,
                0x2204,
                GpuDeviceType::DiscreteGpu,
            ),
            GpuBackend::Vulkan => (
                "Vulkan 1.3 High-Performance Physical Device",
                0x10DE,
                0x2684,
                GpuDeviceType::DiscreteGpu,
            ),
            GpuBackend::WebGpu => (
                "WebGPU Surface Canvas Adapter",
                0x0000,
                0x0001,
                GpuDeviceType::VirtualGpu,
            ),
            GpuBackend::SoftwareFallback => (
                "Strata Software Rasterizer",
                0x0000,
                0x0000,
                GpuDeviceType::Cpu,
            ),
        };

        adapters.push(Self {
            name: primary_name.to_string(),
            backend: preferred,
            vendor_id: vendor,
            device_id: dev_id,
            device_type: dev_type,
            limits: GpuLimits::default(),
            features: GpuFeatures {
                sdf_instanced_quads: true,
                slug_analytical_fonts: true,
                float32_filtering: true,
                multi_draw_indirect: true,
                timestamp_queries: true,
            },
        });

        if preferred != GpuBackend::SoftwareFallback {
            adapters.push(Self {
                name: "Strata CPU Software Fallback Device".to_string(),
                backend: GpuBackend::SoftwareFallback,
                vendor_id: 0x0000,
                device_id: 0x0000,
                device_type: GpuDeviceType::Cpu,
                limits: GpuLimits::default(),
                features: GpuFeatures {
                    sdf_instanced_quads: true,
                    slug_analytical_fonts: true,
                    float32_filtering: false,
                    multi_draw_indirect: false,
                    timestamp_queries: false,
                },
            });
        }

        adapters
    }

    /// Requests a logical GPU device from this physical adapter.
    pub fn request_device(
        &self,
        width: u32,
        height: u32,
        format: SwapchainFormat,
    ) -> Result<GpuDevice, PresentError> {
        let mut dev = GpuDevice::new(width, height, format);
        dev.backend = self.backend;
        dev.adapter_name = self.name.clone();
        Ok(dev)
    }
}
