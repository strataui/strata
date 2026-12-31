//! [`WgpuSwapchainPresenter`] implementation and thread-local offscreen 3D rendering helpers.

use super::WgpuWindowPresenter;
use crate::surface::{PresentError, PresentMode, SurfaceConfig, SurfacePresenter};
use strata_layout::Rect;
use strata_render::compositor::DisplayList;
use strata_render::scene3d::Scene3D;
use strata_render::{GpuBatchSummary, GpuStencilClipPipeline, UnifiedGpuCollector};

/// Hardware `wgpu` Swapchain Presenter wiring [`UnifiedGpuCollector`],
/// [`GpuStencilClipPipeline`], and [`Wgpu2DRenderer`] into `strata_platform`'s swapchain layer.
pub struct WgpuSwapchainPresenter {
    config: SurfaceConfig,
    presenter: WgpuWindowPresenter,
    pub presented_frames: u64,
    pub damage_clipped_frames: u64,
    upload_scratch: Vec<u8>,
}

impl WgpuSwapchainPresenter {
    /// Creates a headless/offscreen hardware GPU swapchain presenter.
    pub fn new_offscreen(config: SurfaceConfig) -> Result<Self, String> {
        let presenter = WgpuWindowPresenter::new_offscreen(config.present_mode)?;
        Ok(Self {
            config,
            presenter,
            presented_frames: 0,
            damage_clipped_frames: 0,
            upload_scratch: Vec::new(),
        })
    }

    /// Creates a hardware GPU swapchain presenter bound directly to a native window handle pair,
    /// preferring [`wgpu::CompositeAlphaMode::Opaque`].
    ///
    /// # Safety
    /// `window_handle` and `display_handle` must remain valid for the lifetime of this presenter.
    pub unsafe fn from_raw_handles(
        window_handle: raw_window_handle::RawWindowHandle,
        display_handle: raw_window_handle::RawDisplayHandle,
        config: SurfaceConfig,
    ) -> Result<Self, String> {
        unsafe {
            Self::from_raw_handles_with_transparency(window_handle, display_handle, config, false)
        }
    }

    /// Creates a hardware GPU swapchain presenter bound directly to a native window handle pair
    /// with explicit surface transparency preference.
    ///
    /// # Safety
    /// `window_handle` and `display_handle` must remain valid for the lifetime of this presenter.
    pub unsafe fn from_raw_handles_with_transparency(
        window_handle: raw_window_handle::RawWindowHandle,
        display_handle: raw_window_handle::RawDisplayHandle,
        config: SurfaceConfig,
        transparent: bool,
    ) -> Result<Self, String> {
        let (pw, ph) = config.physical_size();
        let presenter = unsafe {
            WgpuWindowPresenter::from_raw_handles_with_transparency(
                window_handle,
                display_handle,
                pw.max(1),
                ph.max(1),
                config.present_mode,
                transparent,
            )?
        };
        Ok(Self {
            config,
            presenter,
            presented_frames: 0,
            damage_clipped_frames: 0,
            upload_scratch: Vec::new(),
        })
    }

    #[inline]
    pub fn config(&self) -> &SurfaceConfig {
        &self.config
    }

    #[inline]
    pub fn presenter(&self) -> &WgpuWindowPresenter {
        &self.presenter
    }

    #[inline]
    pub fn presenter_mut(&mut self) -> &mut WgpuWindowPresenter {
        &mut self.presenter
    }

    #[inline]
    pub fn batch_collector(&self) -> &UnifiedGpuCollector {
        self.presenter.batch_collector()
    }

    #[inline]
    pub fn last_batch_summary(&self) -> GpuBatchSummary {
        self.presenter.last_batch_summary()
    }

    #[inline]
    pub fn stencil_clip_pipeline(&self) -> &GpuStencilClipPipeline {
        self.presenter.stencil_clip_pipeline()
    }

    /// Compiles and presents a `DisplayList` directly via `Wgpu2DRenderer` + `GpuStencilClipPipeline`
    /// onto the configured swapchain (or offscreen target when headless).
    pub fn present_display_list(
        &mut self,
        list: &DisplayList,
        damage: Option<Rect>,
        clear_color: [f32; 4],
    ) -> Result<GpuBatchSummary, PresentError> {
        let (pw, ph) = self.config.physical_size();
        let summary = if self.presenter.has_surface() {
            self.presenter
                .present_display_list_to_surface(
                    list,
                    self.config.width.max(1) as f32,
                    self.config.height.max(1) as f32,
                    self.config.scale_factor,
                    damage,
                    clear_color,
                )
                .map_err(PresentError::Custom)?
        } else {
            let (s, _) = self
                .presenter
                .render_display_list_offscreen_bgra(
                    list,
                    pw.max(1),
                    ph.max(1),
                    self.config.scale_factor,
                    damage,
                    clear_color,
                    false,
                )
                .map_err(PresentError::Custom)?;
            s
        };
        self.presented_frames += 1;
        if damage.is_some() {
            self.damage_clipped_frames += 1;
        }
        Ok(summary)
    }

    /// Renders a `DisplayList` into BGRA8 pixels via the GPU 2D + stencil clip + 3D pipelines.
    pub fn render_display_list_to_bgra(
        &mut self,
        list: &DisplayList,
        damage: Option<Rect>,
        clear_color: [f32; 4],
    ) -> Result<(GpuBatchSummary, Vec<u8>), PresentError> {
        let (pw, ph) = self.config.physical_size();
        let res = self
            .presenter
            .render_display_list_offscreen_bgra(
                list,
                pw.max(1),
                ph.max(1),
                self.config.scale_factor,
                damage,
                clear_color,
                true,
            )
            .map_err(PresentError::Custom)?;
        self.presented_frames += 1;
        if damage.is_some() {
            self.damage_clipped_frames += 1;
        }
        Ok(res)
    }

    /// Configures GPU `backdrop-filter` blur mode (`ExactPerPanel` default vs `SharedQuarterRes`).
    #[inline]
    pub fn set_backdrop_blur_mode(&mut self, mode: strata_render::BackdropBlurMode) {
        self.presenter.set_backdrop_blur_mode(mode);
    }

    /// Returns the active [`strata_render::BackdropBlurMode`].
    #[inline]
    pub fn backdrop_blur_mode(&self) -> strata_render::BackdropBlurMode {
        self.presenter.backdrop_blur_mode()
    }

    /// Invalidates the cached 1/4-res shared backdrop blur texture.
    #[inline]
    pub fn invalidate_backdrop_blur_cache(&mut self) {
        self.presenter.invalidate_backdrop_blur_cache();
    }

    /// Returns `(cache_hits, cache_misses)` for the shared 1/4-res backdrop blur pyramid.
    #[inline]
    pub fn backdrop_blur_cache_stats(&self) -> (u64, u64) {
        self.presenter.backdrop_blur_cache_stats()
    }

    /// Returns the number of `queue.submit()` calls executed on the most recent frame.
    #[inline]
    pub fn last_frame_submit_count(&self) -> u32 {
        self.presenter.last_frame_submit_count()
    }
}

impl SurfacePresenter for WgpuSwapchainPresenter {
    fn present(
        &mut self,
        buffer: &strata_render::FrameBuffer,
        damage: Option<Rect>,
    ) -> Result<(), PresentError> {
        let w = buffer.width as u32;
        let h = buffer.height as u32;
        let expected = buffer.width * buffer.height * 4;
        if buffer.pixels.len() < expected || w == 0 || h == 0 {
            return Err(PresentError::BufferTooSmall);
        }

        // Convert RGBA8 FrameBuffer pixels into BGRA8 matching WgpuWindowPresenter overlay format.
        self.upload_scratch.resize(expected, 0);
        for (dst, src) in self
            .upload_scratch
            .chunks_exact_mut(4)
            .zip(buffer.pixels[..expected].chunks_exact(4))
        {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = src[3];
        }
        self.presenter
            .upload_ui_overlay_bgra(w, h, &self.upload_scratch);
        if self.presenter.has_surface() {
            self.presenter
                .present_overlay_to_surface([0.0, 0.0, 0.0, 1.0])
                .map_err(PresentError::Custom)?;
        }
        self.presented_frames += 1;
        if damage.is_some() {
            self.damage_clipped_frames += 1;
        }
        Ok(())
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), PresentError> {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        let (pw, ph) = self.config.physical_size();
        self.presenter.resize(pw.max(1), ph.max(1));
        Ok(())
    }

    fn surface_size(&self) -> (u32, u32) {
        let (pw, ph) = self.config.physical_size();
        (pw.max(1), ph.max(1))
    }
}

thread_local! {
    static THREAD_WGPU_RENDERER: std::cell::RefCell<Option<Result<WgpuWindowPresenter, String>>> =
        const { std::cell::RefCell::new(None) };
}

/// Explicitly drops any cached thread-local offscreen [`WgpuWindowPresenter`] so wgpu
/// resources are released cleanly before process TLS destruction (`__call_tls_dtors`).
pub fn clear_thread_wgpu_renderer() {
    let _ = THREAD_WGPU_RENDERER.try_with(|slot| {
        if let Ok(mut cell) = slot.try_borrow_mut() {
            let _ = cell.take();
        }
    });
}

/// Renders `scene` into BGRA8 pixels on a cached thread-local `Wgpu3DRenderer` with default 1x MSAA.
///
/// Returns `None` if no wgpu adapter is available in the current environment so callers can
/// transparently fall back to the software `rasterizer3d` path.
pub fn render_scene_3d_wgpu_bgra(scene: &Scene3D, width: u32, height: u32) -> Option<Vec<u8>> {
    render_scene_3d_wgpu_bgra_msaa(scene, width, height, 1)
}

/// Renders `scene` into BGRA8 pixels on a cached thread-local `Wgpu3DRenderer` with the
/// requested MSAA sample count (`1` or `4`, falling back to `1` if unsupported by the adapter).
pub fn render_scene_3d_wgpu_bgra_msaa(
    scene: &Scene3D,
    width: u32,
    height: u32,
    msaa_samples: u32,
) -> Option<Vec<u8>> {
    THREAD_WGPU_RENDERER.with(|slot| {
        let mut cell = slot.borrow_mut();
        if cell.is_none() {
            *cell = Some(WgpuWindowPresenter::new_offscreen(PresentMode::Fifo));
        }
        let Ok(ref mut presenter) = cell.as_mut().unwrap() else {
            return None;
        };
        presenter.set_msaa_samples(msaa_samples);
        presenter
            .render_offscreen_bgra(scene, width.max(1), height.max(1), true)
            .ok()
    })
}
