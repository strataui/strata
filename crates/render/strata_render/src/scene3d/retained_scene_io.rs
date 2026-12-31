use super::*;

impl RetainedScene3D {
    pub fn set_fallback_scene(&self, scene: std::sync::Arc<Scene3D>) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.fallback_scene = Some(scene);
            guard.cached_canvas_scene = None;
        }
        self.inner
            .overlay_generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    #[inline]
    pub fn camera_generation(&self) -> u64 {
        self.inner
            .camera_generation
            .load(std::sync::atomic::Ordering::Acquire)
    }

    #[inline]
    pub fn geometry_generation(&self) -> u64 {
        self.inner
            .geometry_generation
            .load(std::sync::atomic::Ordering::Acquire)
    }

    #[inline]
    pub fn overlay_generation(&self) -> u64 {
        self.inner
            .overlay_generation
            .load(std::sync::atomic::Ordering::Acquire)
    }

    #[inline]
    pub fn generations(&self) -> (u64, u64, u64) {
        (
            self.camera_generation(),
            self.geometry_generation(),
            self.overlay_generation(),
        )
    }

    pub fn camera(&self) -> RetainedCameraUniforms {
        self.inner
            .state
            .read()
            .map(|g| g.camera)
            .unwrap_or_default()
    }

    pub fn snapshot_terrain(&self) -> Option<std::sync::Arc<RetainedTerrainFrame>> {
        self.inner.state.read().ok().and_then(|g| g.terrain.clone())
    }

    pub fn fallback_scene(&self) -> Option<std::sync::Arc<Scene3D>> {
        self.inner
            .state
            .read()
            .ok()
            .and_then(|g| g.fallback_scene.clone())
    }

    /// Returns a cached `Arc<Scene3D>` wrapper bound to this retained handle, reusing the exact
    /// same `Arc` pointer across consecutive `Canvas3DBuilder::build()` calls while live in the
    /// blueprint/layout tree (avoiding per-render allocations and preserving `Arc::ptr_eq`
    /// reconciliation stability without creating a strong reference cycle).
    pub fn canvas_scene_arc(&self) -> std::sync::Arc<Scene3D> {
        if let Ok(guard) = self.inner.state.read() {
            if let Some(existing) = guard.cached_canvas_scene.as_ref().and_then(|w| w.upgrade()) {
                return existing;
            }
        }
        if let Ok(mut guard) = self.inner.state.write() {
            if let Some(existing) = guard.cached_canvas_scene.as_ref().and_then(|w| w.upgrade()) {
                return existing;
            }
            let mut scene = guard
                .fallback_scene
                .as_ref()
                .map(|s| (**s).clone())
                .unwrap_or_default();
            scene.set_retained_handle(Some(self.clone()));
            let arc = std::sync::Arc::new(scene);
            guard.cached_canvas_scene = Some(std::sync::Arc::downgrade(&arc));
            return arc;
        }
        let mut scene = Scene3D::default();
        scene.set_retained_handle(Some(self.clone()));
        std::sync::Arc::new(scene)
    }

    /// Returns `true` if `self` and `other` point to the exact same retained 3D scene allocation.
    #[inline]
    pub fn ptr_eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Stable process-unique pointer identity of this retained scene handle.
    #[inline]
    pub fn identity_id(&self) -> usize {
        std::sync::Arc::as_ptr(&self.inner) as usize
    }

    /// Registers (or clears) a host-provided offscreen rasterization hook used by
    /// [`Self::render_to_rgba8`].
    ///
    /// Window presenters or custom GPU hosts can register a hook backed by their active
    /// [`crate::gpu_wgpu::Wgpu3DRenderer`] so high-DPI snapshots reuse live GPU pipelines,
    /// meshes, and texture atlases without spinning up a secondary device.
    pub fn set_offscreen_rasterizer_hook(&self, hook: Option<OffscreenRasterizerHook>) {
        if let Ok(mut guard) = self.inner.state.write() {
            guard.offscreen_hook = hook;
        }
    }

    /// Returns `true` when an explicit [`OffscreenRasterizerHook`] is registered on this scene.
    pub fn has_offscreen_rasterizer_hook(&self) -> bool {
        self.inner
            .state
            .read()
            .ok()
            .is_some_and(|g| g.offscreen_hook.is_some())
    }

    /// Captures a straight-alpha RGBA8 snapshot directly from this active [`RetainedScene3D`]
    /// with configurable supersampling (`1..=4`), MSAA (`1` or `4`), and optional transparent
    /// background, without mutating live scene state or duplicating pipeline setup.
    ///
    /// If a host [`OffscreenRasterizerHook`] was registered via
    /// [`Self::set_offscreen_rasterizer_hook`], that hook services the capture directly; otherwise,
    /// when `wgpu-backend` is enabled, a shared headless [`crate::gpu_wgpu::Wgpu3DRenderer`]
    /// renders and downsamples the scene on the GPU.
    pub fn render_to_rgba8(
        &self,
        options: &OffscreenRenderOptions,
    ) -> Result<OffscreenRgbaImage, String> {
        let hook = self
            .inner
            .state
            .read()
            .ok()
            .and_then(|g| g.offscreen_hook.clone());
        if let Some(hook) = hook {
            return hook(self, options);
        }
        #[cfg(feature = "wgpu-backend")]
        {
            crate::gpu_wgpu::Wgpu3DRenderer::render_retained_rgba8_shared(self, options)
        }
        #[cfg(not(feature = "wgpu-backend"))]
        {
            Err("RetainedScene3D::render_to_rgba8 requires the `wgpu-backend` feature or a registered OffscreenRasterizerHook".to_string())
        }
    }

    /// Renders this active [`RetainedScene3D`] into a straight-alpha RGBA8 snapshot on an existing
    /// [`crate::gpu_wgpu::Wgpu3DRenderer`], reusing its GPU device, pipelines, and uploaded mesh /
    /// texture caches without mutating the live scene or perturbing the renderer's MSAA setting.
    #[cfg(feature = "wgpu-backend")]
    pub fn render_to_rgba8_with_renderer(
        &self,
        renderer: &mut crate::gpu_wgpu::Wgpu3DRenderer,
        options: &OffscreenRenderOptions,
    ) -> Result<OffscreenRgbaImage, String> {
        renderer.render_retained_rgba8(self, options)
    }

    /// Renders this active [`RetainedScene3D`] into a GPU-resident [`crate::gpu_wgpu::OffscreenRenderTexture`]
    /// (`wgpu::Texture` + `wgpu::TextureView`) on an existing [`crate::gpu_wgpu::Wgpu3DRenderer`]
    /// without performing a CPU readback.
    #[cfg(feature = "wgpu-backend")]
    pub fn render_to_texture_with_renderer(
        &self,
        renderer: &mut crate::gpu_wgpu::Wgpu3DRenderer,
        options: &OffscreenRenderOptions,
    ) -> Result<crate::gpu_wgpu::OffscreenRenderTexture, String> {
        renderer.render_retained_to_texture(self, options)
    }

    /// Releases the shared headless [`crate::gpu_wgpu::Wgpu3DRenderer`] cached for
    /// [`Self::render_to_rgba8`] calls, immediately freeing its GPU resources.
    #[cfg(feature = "wgpu-backend")]
    pub fn release_shared_offscreen_renderer() {
        crate::gpu_wgpu::Wgpu3DRenderer::release_shared_offscreen_renderer();
    }
}
