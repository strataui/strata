use crate::swapchain::{PresentError, SwapchainFormat};
use std::sync::atomic::Ordering;
use strata_layout::Rect;

use super::device::{GpuAdapter, GpuDevice, GpuRenderPassDescriptor, NEXT_GPU_RESOURCE_ID};
use super::resources::GpuTextureHandle;

/// Presentation mode defining how swapchain images are presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GpuPresentMode {
    Immediate,
    Mailbox,
    #[default]
    Fifo,
    FifoRelaxed,
}

/// Hardware swapchain managing surface texture queue and presentation timing.
#[derive(Debug)]
pub struct GpuSwapchain {
    pub width: u32,
    pub height: u32,
    pub format: SwapchainFormat,
    pub present_mode: GpuPresentMode,
    pub textures: Vec<GpuTextureHandle>,
    pub current_index: usize,
    pub presented_count: u64,
}

impl GpuSwapchain {
    pub fn new(
        width: u32,
        height: u32,
        format: SwapchainFormat,
        present_mode: GpuPresentMode,
    ) -> Self {
        let mut textures = Vec::with_capacity(3);
        for _ in 0..3 {
            let id = NEXT_GPU_RESOURCE_ID.fetch_add(1, Ordering::Relaxed);
            textures.push(GpuTextureHandle::new(id, width, height, format, false));
        }
        Self {
            width,
            height,
            format,
            present_mode,
            textures,
            current_index: 0,
            presented_count: 0,
        }
    }

    pub fn acquire_next_texture(&mut self) -> Result<&mut GpuTextureHandle, PresentError> {
        if self.textures.is_empty() {
            return Err(PresentError::SurfaceLost);
        }
        self.current_index = (self.current_index + 1) % self.textures.len();
        Ok(&mut self.textures[self.current_index])
    }

    pub fn present(&mut self) -> Result<(), PresentError> {
        self.presented_count += 1;
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        for tex in &mut self.textures {
            *tex = GpuTextureHandle::new(tex.id, width, height, self.format, false);
        }
    }
}

/// Hardware-accelerated GPU surface presenter implementing SurfacePresenter.
pub struct GpuSurfacePresenter {
    pub device: GpuDevice,
    pub swapchain: GpuSwapchain,
    pub pipeline: crate::gpu_pipeline::GpuPresentationPipeline,
    pub backing_buffer: Vec<u8>,
    pub presented_frames: u64,
    pub damage_clipped_frames: u64,
}

impl GpuSurfacePresenter {
    pub fn new(width: u32, height: u32, format: SwapchainFormat) -> Self {
        let device = GpuDevice::new(width, height, format);
        let swapchain = GpuSwapchain::new(width, height, format, GpuPresentMode::Fifo);
        let pipeline =
            crate::gpu_pipeline::GpuPresentationPipeline::new(width as f32, height as f32);
        let byte_size = (width as usize) * (height as usize) * format.bytes_per_pixel();
        Self {
            device,
            swapchain,
            pipeline,
            backing_buffer: vec![0; byte_size],
            presented_frames: 0,
            damage_clipped_frames: 0,
        }
    }

    pub fn with_adapter(
        adapter: &GpuAdapter,
        width: u32,
        height: u32,
        format: SwapchainFormat,
    ) -> Result<Self, PresentError> {
        let device = adapter.request_device(width, height, format)?;
        let swapchain = GpuSwapchain::new(width, height, format, GpuPresentMode::Fifo);
        let pipeline =
            crate::gpu_pipeline::GpuPresentationPipeline::new(width as f32, height as f32);
        let byte_size = (width as usize) * (height as usize) * format.bytes_per_pixel();
        Ok(Self {
            device,
            swapchain,
            pipeline,
            backing_buffer: vec![0; byte_size],
            presented_frames: 0,
            damage_clipped_frames: 0,
        })
    }

    /// Directly compiles and presents a DisplayList via the GPU pipeline.
    pub fn present_display_list(
        &mut self,
        list: &crate::compositor::DisplayList,
        damage: Option<Rect>,
    ) -> Result<(), PresentError> {
        let prim_count = self.pipeline.compile_frame(list, damage);

        let mut encoder = self.device.create_command_encoder();
        let pass = GpuRenderPassDescriptor {
            color_texture_id: self.device.swapchain_texture.id,
            depth_texture_id: Some(self.device.depth_texture.id),
            clear_color: Some([0.0, 0.0, 0.0, 1.0]),
            clear_depth: Some(1.0),
            scissor_rect: damage,
        };
        encoder.begin_render_pass(pass);
        if prim_count > 0 {
            encoder.draw_instanced(6, prim_count);
        }
        encoder.end_render_pass();
        self.device.submit(encoder);

        self.swapchain.present()?;
        self.presented_frames += 1;
        if damage.is_some() {
            self.damage_clipped_frames += 1;
        }
        Ok(())
    }
}

impl crate::swapchain::SurfacePresenter for GpuSurfacePresenter {
    fn present(
        &mut self,
        buffer: &crate::rasterizer::FrameBuffer,
        damage: Option<Rect>,
    ) -> Result<(), PresentError> {
        let expected_size = (self.swapchain.width as usize)
            * (self.swapchain.height as usize)
            * self.swapchain.format.bytes_per_pixel();
        if self.backing_buffer.len() < expected_size {
            return Err(PresentError::BufferTooSmall);
        }

        let bpp = self.swapchain.format.bytes_per_pixel();
        let src_stride = buffer.width * 4;
        let dst_stride = self.swapchain.width as usize * bpp;

        let (min_x, max_x, min_y, max_y) = if let Some(d) = damage {
            self.damage_clipped_frames += 1;
            (
                (d.x.floor() as isize)
                    .max(0)
                    .min(self.swapchain.width as isize) as usize,
                (d.max_x().ceil() as isize)
                    .max(0)
                    .min(self.swapchain.width as isize) as usize,
                (d.y.floor() as isize)
                    .max(0)
                    .min(self.swapchain.height as isize) as usize,
                (d.max_y().ceil() as isize)
                    .max(0)
                    .min(self.swapchain.height as isize) as usize,
            )
        } else {
            (
                0,
                self.swapchain.width as usize,
                0,
                self.swapchain.height as usize,
            )
        };

        for y in min_y..max_y {
            let src_row = y * src_stride;
            let dst_row = y * dst_stride;
            for x in min_x..max_x {
                let src_idx = src_row + x * 4;
                let dst_idx = dst_row + x * bpp;
                if src_idx + 4 <= buffer.pixels.len() && dst_idx + bpp <= self.backing_buffer.len()
                {
                    let r = buffer.pixels[src_idx];
                    let g = buffer.pixels[src_idx + 1];
                    let b = buffer.pixels[src_idx + 2];
                    let a = buffer.pixels[src_idx + 3];
                    if self.swapchain.format == SwapchainFormat::Bgra8Unorm {
                        self.backing_buffer[dst_idx] = b;
                        self.backing_buffer[dst_idx + 1] = g;
                        self.backing_buffer[dst_idx + 2] = r;
                        self.backing_buffer[dst_idx + 3] = a;
                    } else {
                        self.backing_buffer[dst_idx] = r;
                        self.backing_buffer[dst_idx + 1] = g;
                        self.backing_buffer[dst_idx + 2] = b;
                        self.backing_buffer[dst_idx + 3] = a;
                    }
                }
            }
        }

        let mut encoder = self.device.create_command_encoder();
        let pass = GpuRenderPassDescriptor {
            color_texture_id: self.device.swapchain_texture.id,
            depth_texture_id: None,
            clear_color: None,
            clear_depth: None,
            scissor_rect: damage,
        };
        encoder.begin_render_pass(pass);
        encoder.draw_instanced(6, 1);
        encoder.end_render_pass();
        self.device.submit(encoder);

        self.swapchain.present()?;
        self.presented_frames += 1;
        Ok(())
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), PresentError> {
        self.device.resize(width, height)?;
        self.swapchain.resize(width, height);
        self.pipeline.resize(width as f32, height as f32);
        let byte_size =
            (width as usize) * (height as usize) * self.swapchain.format.bytes_per_pixel();
        self.backing_buffer.resize(byte_size, 0);
        Ok(())
    }

    fn surface_size(&self) -> (u32, u32) {
        (self.swapchain.width, self.swapchain.height)
    }
}

/// Hardware offscreen render target surface for headless CI testing, server-side rendering, and image generation.
#[derive(Debug)]
pub struct GpuOffscreenSurface {
    pub width: u32,
    pub height: u32,
    pub format: SwapchainFormat,
    pub color_texture: GpuTextureHandle,
    pub depth_texture: GpuTextureHandle,
    pub pipeline: crate::gpu_pipeline::GpuPresentationPipeline,
}

impl GpuOffscreenSurface {
    /// Creates a new offscreen GPU surface with color and 32-bit floating point depth attachments.
    pub fn new(device: &GpuDevice, width: u32, height: u32, format: SwapchainFormat) -> Self {
        let color_texture = device.create_texture(width, height, format, false);
        let depth_texture =
            device.create_texture(width, height, SwapchainFormat::Depth32Float, true);
        let pipeline =
            crate::gpu_pipeline::GpuPresentationPipeline::new(width as f32, height as f32);
        Self {
            width,
            height,
            format,
            color_texture,
            depth_texture,
            pipeline,
        }
    }

    /// Renders a DisplayList into this offscreen surface.
    pub fn render_display_list(
        &mut self,
        device: &mut GpuDevice,
        list: &crate::compositor::DisplayList,
        damage: Option<Rect>,
    ) -> Result<usize, PresentError> {
        let prim_count = self.pipeline.compile_frame(list, damage);

        let mut encoder = device.create_command_encoder();
        let pass = GpuRenderPassDescriptor {
            color_texture_id: self.color_texture.id,
            depth_texture_id: Some(self.depth_texture.id),
            clear_color: Some([0.0, 0.0, 0.0, 1.0]),
            clear_depth: Some(1.0),
            scissor_rect: damage,
        };
        encoder.begin_render_pass(pass);
        if prim_count > 0 {
            encoder.draw_instanced(6, prim_count);
        }
        encoder.end_render_pass();
        device.queue.submit(
            &encoder,
            &mut self.color_texture,
            Some(&mut self.depth_texture),
        );
        device.frame_index += 1;

        Ok(prim_count)
    }

    /// Returns a direct slice of the rendered color pixels.
    pub fn read_pixels(&self) -> &[u8] {
        &self.color_texture.data
    }

    /// Reads back color buffer pixels into a new vector.
    pub fn read_pixels_to_vec(&self) -> Vec<u8> {
        self.color_texture.data.clone()
    }

    /// Reads back 32-bit floating-point depth buffer values.
    pub fn read_depth_to_vec(&self) -> Vec<f32> {
        let mut depths = Vec::with_capacity(self.depth_texture.data.len() / 4);
        for chunk in self.depth_texture.data.chunks_exact(4) {
            depths.push(f32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        depths
    }

    /// Resizes the offscreen render target attachments.
    pub fn resize(&mut self, device: &GpuDevice, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.color_texture = device.create_texture(width, height, self.format, false);
        self.depth_texture =
            device.create_texture(width, height, SwapchainFormat::Depth32Float, true);
        self.pipeline.resize(width as f32, height as f32);
    }
}
