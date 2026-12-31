//! Direct Hardware GPU Device Abstraction and Presentation Context.
//!
//! Provides a zero-overhead hardware GPU abstraction supporting Vulkan, Metal,
//! DirectX 12, and WebGPU backends with swapchains, command encoders, and VRAM buffers.

mod device;
mod present;
mod resources;

pub use device::{
    GpuAdapter, GpuCommandEncoder, GpuDevice, GpuDeviceType, GpuFeatures, GpuLimits, GpuQueue,
    GpuRenderPassDescriptor,
};
pub use present::{GpuOffscreenSurface, GpuPresentMode, GpuSurfacePresenter, GpuSwapchain};
pub use resources::{GpuBufferHandle, GpuBufferUsage, GpuMemoryLocation, GpuTextureHandle};

use crate::swapchain::{PresentError, SwapchainFormat};
use strata_layout::Rect;

/// Active hardware graphics API backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GpuBackend {
    Vulkan,
    Metal,
    Dx12,
    WebGpu,
    #[default]
    SoftwareFallback,
}

impl GpuBackend {
    /// Detects the optimal GPU backend for the current runtime platform.
    pub fn detect_preferred() -> Self {
        #[cfg(target_os = "macos")]
        return GpuBackend::Metal;
        #[cfg(target_os = "ios")]
        return GpuBackend::Metal;
        #[cfg(target_os = "windows")]
        return GpuBackend::Dx12;
        #[cfg(target_os = "android")]
        return GpuBackend::Vulkan;
        #[cfg(target_os = "linux")]
        return GpuBackend::Vulkan;
        #[cfg(all(target_arch = "wasm32", not(target_os = "unknown")))]
        return GpuBackend::WebGpu;
        #[allow(unreachable_code)]
        GpuBackend::SoftwareFallback
    }
}

/// Overarching GPU Context coordinating adapter discovery, device acquisition, and queue lifecycle.
pub struct GpuContext {
    pub adapter: GpuAdapter,
    pub device: GpuDevice,
}

impl GpuContext {
    /// Discovers system GPU adapter and initializes logical device and presentation queue.
    pub fn new(width: u32, height: u32, format: SwapchainFormat) -> Result<Self, PresentError> {
        let adapters = GpuAdapter::enumerate_adapters();
        let adapter = adapters
            .into_iter()
            .next()
            .ok_or(PresentError::SurfaceLost)?;
        let device = adapter.request_device(width, height, format)?;
        Ok(Self { adapter, device })
    }

    /// Creates an offscreen render surface for headless CI testing or server-side rendering.
    pub fn create_offscreen_surface(
        &self,
        width: u32,
        height: u32,
        format: SwapchainFormat,
    ) -> GpuOffscreenSurface {
        GpuOffscreenSurface::new(&self.device, width, height, format)
    }

    /// Renders a DisplayList into a target texture and returns the readback pixel buffer.
    pub fn render_to_texture(
        &mut self,
        list: &crate::compositor::DisplayList,
        target: &mut GpuTextureHandle,
        damage: Option<Rect>,
    ) -> Result<Vec<u8>, PresentError> {
        let mut encoder = self.device.create_command_encoder();
        let pass = GpuRenderPassDescriptor {
            color_texture_id: target.id,
            depth_texture_id: Some(self.device.depth_texture.id),
            clear_color: Some([0.0, 0.0, 0.0, 1.0]),
            clear_depth: Some(1.0),
            scissor_rect: damage,
        };
        encoder.begin_render_pass(pass);
        encoder.draw_instanced(6, list.len().max(1));
        encoder.end_render_pass();
        self.device
            .queue
            .submit(&encoder, target, Some(&mut self.device.depth_texture));
        self.device.frame_index += 1;
        Ok(target.data.clone())
    }
}
