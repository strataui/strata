//! Hardware `wgpu` swapchain surface presenter and offscreen GPU bridge for `strata_platform`.
//!
//! Supports uncapped presentation (`PresentMode::Immediate`, `AutoNoVsync`, `Mailbox`),
//! persistent cached 2D HUD overlay compositing (`ui_overlay_texture`), and graceful fallback
//! when running headless without a windowing GPU surface.

mod config;
mod hybrid_render;
mod offscreen;
mod overlay_3d;
mod present;
mod swapchain;
#[cfg(test)]
mod tests;

pub use config::{
    select_wgpu_alpha_mode, select_wgpu_present_mode, select_wgpu_present_mode_from_modes,
};
pub use swapchain::{
    clear_thread_wgpu_renderer, render_scene_3d_wgpu_bgra, render_scene_3d_wgpu_bgra_msaa,
    WgpuSwapchainPresenter,
};

use crate::surface::PresentMode;
use config::surface_perf_logging_enabled;
use std::sync::Arc;
use strata_render::gpu_wgpu::Wgpu3DRenderer;
use strata_render::{
    GpuBatchSummary, GpuStencilClipPipeline, Hardware2DFrame, UnifiedGpuCollector, Wgpu2DRenderer,
};

struct CachedOverlayTexture {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

struct CachedScene3DTarget {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    blit_bg: wgpu::BindGroup,
    cache_key: u64,
}

struct DisplayOffscreenTarget {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    color: wgpu::Texture,
    view: wgpu::TextureView,
    blit_bg: wgpu::BindGroup,
    readback: wgpu::Buffer,
    padded_bytes_per_row: u32,
}

struct CachedHybridFrame {
    frame: Hardware2DFrame,
    logical_w: f32,
    logical_h: f32,
    dpr: f32,
    clear_color: [f32; 4],
}

/// Hardware `wgpu` window surface presenter managing 3D rendering, hardware 2D/stencil-clip
/// [`Wgpu2DRenderer`] batches, offscreen 3D scene caching, and cached 2D HUD compositing.
pub struct WgpuWindowPresenter {
    // Drop order matters for Vulkan/wgpu teardown: cached textures and device/queue renderers
    // must drop before `surface`, and `_instance` must drop last.
    ui_overlay: Option<CachedOverlayTexture>,
    scene3d_cache: Option<CachedScene3DTarget>,
    display_offscreen: Option<DisplayOffscreenTarget>,
    display_offscreen_valid: bool,
    display_offscreen_size: (u32, u32),
    display_offscreen_clear: [f32; 4],
    display_offscreen_has_backdrop: bool,
    last_present_used_damage: Option<strata_layout::Rect>,
    last_present_was_cached_replay: bool,
    cached_hybrid_frame: Option<CachedHybridFrame>,
    renderer_2d: Wgpu2DRenderer,
    renderer: Wgpu3DRenderer,
    collector: UnifiedGpuCollector,
    last_batch_summary: GpuBatchSummary,
    present_mode: PresentMode,
    supported_present_modes: Vec<wgpu::PresentMode>,
    scene3d_cache_hits: u64,
    scene3d_cache_misses: u64,
    surface_config: Option<wgpu::SurfaceConfiguration>,
    surface: Option<wgpu::Surface<'static>>,
    _instance: wgpu::Instance,
}

impl WgpuWindowPresenter {
    /// Creates an offscreen-capable `WgpuWindowPresenter` with BGRA8 pixel format matching Cairo.
    pub fn new_offscreen(present_mode: PresentMode) -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let (adapter, device, queue) = strata_render::gpu_wgpu::request_working_adapter_and_device(
            &instance,
            None,
            "strata_platform_wgpu_device",
        )?;

        let dev_arc = Arc::new(device);
        let queue_arc = Arc::new(queue);
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let msaa4 = Wgpu3DRenderer::adapter_supports_msaa_4x(&adapter, format);
        let mut renderer =
            Wgpu3DRenderer::from_device(Arc::clone(&dev_arc), Arc::clone(&queue_arc), format);
        renderer.set_supports_msaa_4x(msaa4);
        let renderer_2d = Wgpu2DRenderer::from_device(dev_arc, queue_arc, format);
        Ok(Self {
            _instance: instance,
            surface: None,
            surface_config: None,
            renderer,
            renderer_2d,
            collector: UnifiedGpuCollector::new(1280.0, 800.0),
            last_batch_summary: GpuBatchSummary::default(),
            present_mode,
            supported_present_modes: Vec::new(),
            ui_overlay: None,
            scene3d_cache: None,
            scene3d_cache_hits: 0,
            scene3d_cache_misses: 0,
            display_offscreen: None,
            display_offscreen_valid: false,
            display_offscreen_size: (0, 0),
            display_offscreen_clear: [0.0; 4],
            display_offscreen_has_backdrop: false,
            last_present_used_damage: None,
            last_present_was_cached_replay: false,
            cached_hybrid_frame: None,
        })
    }

    /// Creates a `WgpuWindowPresenter` bound directly to a native window/display handle pair,
    /// preferring [`wgpu::CompositeAlphaMode::Opaque`].
    ///
    /// # Safety
    /// `window_handle` and `display_handle` must remain valid for the lifetime of this presenter.
    pub unsafe fn from_raw_handles(
        window_handle: raw_window_handle::RawWindowHandle,
        display_handle: raw_window_handle::RawDisplayHandle,
        width: u32,
        height: u32,
        present_mode: PresentMode,
    ) -> Result<Self, String> {
        unsafe {
            Self::from_raw_handles_with_transparency(
                window_handle,
                display_handle,
                width,
                height,
                present_mode,
                false,
            )
        }
    }

    /// Creates a `WgpuWindowPresenter` bound directly to a native window/display handle pair,
    /// preferring [`wgpu::CompositeAlphaMode::Opaque`] when `transparent` is `false` and an
    /// alpha-compositing mode when `transparent` is `true`.
    ///
    /// # Safety
    /// `window_handle` and `display_handle` must remain valid for the lifetime of this presenter.
    pub unsafe fn from_raw_handles_with_transparency(
        window_handle: raw_window_handle::RawWindowHandle,
        display_handle: raw_window_handle::RawDisplayHandle,
        width: u32,
        height: u32,
        present_mode: PresentMode,
        transparent: bool,
    ) -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: display_handle,
            raw_window_handle: window_handle,
        };
        let surface = unsafe { instance.create_surface_unsafe(target) }
            .map_err(|e| format!("create_surface_unsafe failed: {e}"))?;

        let (adapter, device, queue) = strata_render::gpu_wgpu::request_working_adapter_and_device(
            &instance,
            Some(&surface),
            "strata_platform_surface_device",
        )?;

        let caps = surface.get_capabilities(&adapter);
        if surface_perf_logging_enabled() {
            let info = adapter.get_info();
            eprintln!(
                "[perf] wgpu adapter: {} ({:?}/{:?}), caps present_modes={:?}, alpha_modes={:?}",
                info.name, info.backend, info.device_type, caps.present_modes, caps.alpha_modes
            );
        }
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .unwrap_or_else(|| caps.formats[0]);
        let supported_present_modes = caps.present_modes.clone();
        let selected_mode =
            select_wgpu_present_mode_from_modes(present_mode, &supported_present_modes);
        let alpha_mode = select_wgpu_alpha_mode(transparent, &caps);

        let usage = if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC
        } else {
            wgpu::TextureUsages::RENDER_ATTACHMENT
        };
        let cfg = wgpu::SurfaceConfiguration {
            usage,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: selected_mode,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: match selected_mode {
                wgpu::PresentMode::Immediate | wgpu::PresentMode::AutoNoVsync => 1,
                _ => 3,
            },
        };
        surface.configure(&device, &cfg);

        let dev_arc = Arc::new(device);
        let queue_arc = Arc::new(queue);
        let msaa4 = Wgpu3DRenderer::adapter_supports_msaa_4x(&adapter, format);
        let mut renderer =
            Wgpu3DRenderer::from_device(Arc::clone(&dev_arc), Arc::clone(&queue_arc), format);
        renderer.set_supports_msaa_4x(msaa4);
        let renderer_2d = Wgpu2DRenderer::from_device(dev_arc, queue_arc, format);
        Ok(Self {
            _instance: instance,
            surface: Some(surface),
            surface_config: Some(cfg),
            renderer,
            renderer_2d,
            collector: UnifiedGpuCollector::new(width.max(1) as f32, height.max(1) as f32),
            last_batch_summary: GpuBatchSummary::default(),
            present_mode,
            supported_present_modes,
            ui_overlay: None,
            scene3d_cache: None,
            scene3d_cache_hits: 0,
            scene3d_cache_misses: 0,
            display_offscreen: None,
            display_offscreen_valid: false,
            display_offscreen_size: (0, 0),
            display_offscreen_clear: [0.0; 4],
            display_offscreen_has_backdrop: false,
            last_present_used_damage: None,
            last_present_was_cached_replay: false,
            cached_hybrid_frame: None,
        })
    }

    /// Dynamically reconfigures the swapchain presentation mode if it differs from the
    /// active mode, returning `true` when `surface.configure` ran.
    pub fn set_present_mode(&mut self, mode: PresentMode) -> bool {
        self.present_mode = mode;
        let (Some(surface), Some(cfg)) = (self.surface.as_ref(), self.surface_config.as_mut()) else {
            return false;
        };
        let new_mode = select_wgpu_present_mode_from_modes(mode, &self.supported_present_modes);
        if cfg.present_mode == new_mode {
            return false;
        }
        cfg.present_mode = new_mode;
        cfg.desired_maximum_frame_latency = match new_mode {
            wgpu::PresentMode::Immediate | wgpu::PresentMode::AutoNoVsync => 1,
            _ => 3,
        };
        surface.configure(self.renderer.device(), cfg);
        self.display_offscreen_valid = false;
        true
    }

    /// Configures 3D MSAA sample count (`1` or `4`), returning the active effective sample count.
    pub fn set_msaa_samples(&mut self, samples: u32) -> u32 {
        self.renderer.set_sample_count(samples)
    }

    /// Returns the active 3D MSAA sample count (`1` or `4`).
    pub fn msaa_samples(&self) -> u32 {
        self.renderer.sample_count()
    }

    pub fn renderer_mut(&mut self) -> &mut Wgpu3DRenderer {
        &mut self.renderer
    }

    pub fn renderer_2d(&self) -> &Wgpu2DRenderer {
        &self.renderer_2d
    }

    pub fn renderer_2d_mut(&mut self) -> &mut Wgpu2DRenderer {
        &mut self.renderer_2d
    }

    pub fn batch_collector(&self) -> &UnifiedGpuCollector {
        &self.collector
    }

    pub fn last_batch_summary(&self) -> GpuBatchSummary {
        self.last_batch_summary
    }

    pub fn stencil_clip_pipeline(&self) -> &GpuStencilClipPipeline {
        self.renderer_2d.stencil_clip_pipeline()
    }

    pub fn active_wgpu_present_mode(&self) -> Option<wgpu::PresentMode> {
        self.surface_config.as_ref().map(|c| c.present_mode)
    }

    /// Returns the active [`wgpu::CompositeAlphaMode`] configured on the swapchain surface.
    pub fn active_wgpu_alpha_mode(&self) -> Option<wgpu::CompositeAlphaMode> {
        self.surface_config.as_ref().map(|c| c.alpha_mode)
    }

    /// Returns `(hits, misses)` for the offscreen `Scene3D` color attachment cache.
    pub fn scene3d_cache_stats(&self) -> (u64, u64) {
        (self.scene3d_cache_hits, self.scene3d_cache_misses)
    }

    /// Returns the snapped logical damage rectangle used on the most recent GPU-2D present, or
    /// `None` when a full-frame collect/render executed.
    #[inline]
    pub fn last_present_damage_used(&self) -> Option<strata_layout::Rect> {
        self.last_present_used_damage
    }

    /// Returns `true` when the most recent GPU-2D present replayed the cached hybrid frame with
    /// zero CPU 2D re-collection.
    #[inline]
    pub fn last_present_was_cached_replay(&self) -> bool {
        self.last_present_was_cached_replay
    }

    /// Total allocated GPU VRAM bytes across 3D targets, tile atlases, 2D buffers, and cached overlays.
    pub fn gpu_memory_bytes(&self) -> u64 {
        let mut bytes = self.renderer.gpu_memory_bytes() + self.renderer_2d.gpu_memory_bytes();
        if let Some(ref ov) = self.ui_overlay {
            bytes += (ov.width as u64) * (ov.height as u64) * 4;
        }
        if let Some(ref s3d) = self.scene3d_cache {
            bytes += (s3d.width as u64) * (s3d.height as u64) * 4;
        }
        if let Some(ref off) = self.display_offscreen {
            bytes += (off.width as u64) * (off.height as u64) * 4
                + (off.padded_bytes_per_row as u64) * (off.height as u64);
        }
        bytes
    }

    /// Snapshots hardware GPU pass timings, `Scene3D` cache hit/miss counts, and VRAM bytes.
    pub fn gpu_telemetry(&mut self) -> crate::PlatformGpuTelemetry {
        self.renderer.poll_gpu_timestamps();
        let ts = self.renderer.last_gpu_pass_timings();
        crate::PlatformGpuTelemetry {
            gpu_timestamps_supported: ts.supported,
            gpu_shadow_pass_us: ts.shadow_pass_us,
            gpu_3d_pass_us: ts.total_3d_gpu_us,
            gpu_2d_overlay_pass_us: ts.overlay_pass_us,
            scene3d_cache_hits: self.scene3d_cache_hits,
            scene3d_cache_misses: self.scene3d_cache_misses,
            gpu_memory_bytes: self.gpu_memory_bytes(),
        }
    }

    pub fn present_mode(&self) -> PresentMode {
        self.present_mode
    }
}
