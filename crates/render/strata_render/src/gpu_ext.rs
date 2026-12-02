//! Low-level GPU extension API for [`crate::RetainedScene3D`].
//!
//! A [`GpuSceneExtension`] gives downstream crates direct, zero-copy access to the renderer's
//! own `wgpu::Device`, `wgpu::Queue`, and `wgpu::CommandEncoder`. Extensions can run compute
//! work before the scene passes and draw into the live opaque-depth-aware water and
//! transparent passes without extra queue submits, offscreen blits, or CPU readbacks.
//!
//! Frame order inside the renderer's single `CommandEncoder`:
//!
//! 1. [`GpuSceneExtension::encode_compute`] (compute passes: spectra, particle sims, culling)
//! 2. Shadow pass: terrain, shadow-casting geo objects, [`GpuSceneExtension::render_shadow`]
//! 3. Opaque pass: terrain, opaque geo objects, sky, [`GpuSceneExtension::render_opaque`]
//! 4. Depth snapshot: `scene_depth_view` becomes a readable copy of the opaque depth buffer
//! 5. Water + transparent pass (`LoadOp::Load`): [`GpuSceneExtension::render_water`], clouds,
//!    dynamic meshes, transparent geo objects, [`GpuSceneExtension::render_transparent`],
//!    weather particles, and the UI overlay.

use crate::scene3d::RetainedCameraUniforms;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

/// Lightweight, non-owning identity and liveness handle for a renderer's [`wgpu::Device`].
///
/// Downstream [`GpuSceneExtension`] implementations that cache GPU resources (buffers,
/// textures, bind groups, pipelines) should key their cache by [`Self::id`] and prune entries
/// where [`Self::is_alive`] returns `false`. Because `GpuDeviceKey` holds only a [`Weak`]
/// liveness sentinel — never a strong [`wgpu::Device`] clone — dropped secondary renderers
/// (offscreen screenshots, PDF rasterizers, closed windows) are freed immediately and their
/// stale cache entries are reclaimed without ABA collisions.
#[derive(Clone, Debug)]
pub struct GpuDeviceKey {
    id: u64,
    alive: Weak<()>,
}

impl PartialEq for GpuDeviceKey {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for GpuDeviceKey {}

impl Hash for GpuDeviceKey {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl GpuDeviceKey {
    /// Allocates a monotonically unique device key paired with an owned liveness token.
    ///
    /// Dropping the returned `Arc<()>` causes [`Self::is_alive`] to return `false`.
    pub fn alloc() -> (Arc<()>, Self) {
        static NEXT_DEVICE_KEY_ID: AtomicU64 = AtomicU64::new(1);
        let token = Arc::new(());
        let key = Self {
            id: NEXT_DEVICE_KEY_ID.fetch_add(1, Ordering::Relaxed),
            alive: Arc::downgrade(&token),
        };
        (token, key)
    }

    /// Monotonically unique non-zero identifier for this renderer device.
    #[inline]
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Returns `true` while the owning renderer/device is still alive.
    #[inline]
    pub fn is_alive(&self) -> bool {
        self.alive.strong_count() > 0
    }
}

/// Per-frame GPU resources lent to [`GpuSceneExtension::render_shadow`].
pub struct GpuExtensionShadowCtx<'a> {
    /// Non-owning identity and liveness handle for [`Self::device`].
    pub device_key: GpuDeviceKey,
    /// The renderer's logical device.
    pub device: &'a wgpu::Device,
    /// The renderer's queue.
    pub queue: &'a wgpu::Queue,
    /// Depth format of the directional shadow map (`Depth32Float`).
    pub depth_format: wgpu::TextureFormat,
    /// Width and height of the square directional shadow map in texels.
    pub shadow_map_size: u32,
    /// Column-major RTE light view-projection matrix (`world_rel = world - eye_ecef`).
    pub light_view_proj_rte: [[f32; 4]; 4],
    /// Half-width in metres of the orthographic directional shadow frustum.
    pub shadow_radius_m: f32,
    /// The renderer's packed camera uniform buffer.
    pub camera_buffer: &'a wgpu::Buffer,
    /// Live retained camera for this frame.
    pub camera: &'a RetainedCameraUniforms,
    /// Monotonic renderer frame counter.
    pub frame_index: u64,
}

impl GpuExtensionShadowCtx<'_> {
    /// Monotonically unique non-zero identifier for [`Self::device`].
    #[inline]
    pub fn device_id(&self) -> u64 {
        self.device_key.id()
    }
}

/// Per-frame GPU resources lent to a [`GpuSceneExtension`].
pub struct GpuExtensionFrameCtx<'a> {
    /// Non-owning identity and liveness handle for [`Self::device`].
    pub device_key: GpuDeviceKey,
    /// The renderer's logical device.
    pub device: &'a wgpu::Device,
    /// The renderer's queue (use for small uniform / buffer uploads).
    pub queue: &'a wgpu::Queue,
    /// Color attachment format of the opaque / water / transparent passes.
    pub color_format: wgpu::TextureFormat,
    /// Depth attachment format of the opaque / water / transparent passes (`Depth32Float`).
    pub depth_format: wgpu::TextureFormat,
    /// Active MSAA sample count (`1` or `4`) of the color and depth render targets.
    pub sample_count: u32,
    /// The renderer's packed camera uniform buffer (layout is renderer-private; prefer
    /// building an extension-owned uniform from [`Self::camera`]).
    pub camera_buffer: &'a wgpu::Buffer,
    /// Live retained camera for this frame.
    pub camera: &'a RetainedCameraUniforms,
    /// Viewport size in physical pixels.
    pub viewport_size: [f32; 2],
    /// Full render-target size in physical pixels.
    pub target_size: [u32; 2],
    /// Monotonic renderer frame counter.
    pub frame_index: u64,
    /// Seconds since the previous frame that ran extensions (clamped to `0.0..=0.25`).
    pub dt_s: f32,
    /// Readable snapshot of the opaque-pass depth buffer (`Depth32Float`, full target size).
    /// `None` during [`GpuSceneExtension::encode_compute`] on the very first frame and
    /// during [`GpuSceneExtension::render_opaque`] (before the snapshot copy executes).
    pub scene_depth_view: Option<&'a wgpu::TextureView>,
    /// Directional shadow map view when shadows are active.
    pub shadow_map_view: Option<&'a wgpu::TextureView>,
    /// Comparison sampler matching [`Self::shadow_map_view`].
    pub shadow_sampler: &'a wgpu::Sampler,
    /// The environment land/water mask texture currently bound by the renderer.
    pub land_mask_view: &'a wgpu::TextureView,
    /// Optional full-resolution `R8Unorm` screen-space terrain water mask (`0.0` = land/sky,
    /// `1.0` = sea/water) rendered directly from native terrain imagery tiles + landmass mask
    /// before `opaque_pass`. `None` when no terrain tiles are drawn.
    pub terrain_water_mask_view: Option<&'a wgpu::TextureView>,
}

impl GpuExtensionFrameCtx<'_> {
    /// Monotonically unique non-zero identifier for [`Self::device`].
    #[inline]
    pub fn device_id(&self) -> u64 {
        self.device_key.id()
    }
}

/// A downstream-owned GPU pass set hooked into the retained 3D renderer.
///
/// All methods default to no-ops so an extension implements only the stages it needs.
pub trait GpuSceneExtension: Send {
    /// Human-readable label used for debugging and GPU capture groups.
    fn label(&self) -> &str {
        "strata_gpu_extension"
    }

    /// Records compute work before any render pass of the frame.
    fn encode_compute(
        &mut self,
        _ctx: &GpuExtensionFrameCtx<'_>,
        _encoder: &mut wgpu::CommandEncoder,
    ) {
    }

    /// Draws custom shadow casters into the directional shadow map depth pass (`Depth32Float`,
    /// single-sample, no color attachments).
    ///
    /// Extensions that draw custom shadow geometry should also override [`Self::casts_shadows`]
    /// to return `true` so the renderer runs the shadow pass even when no built-in terrain or
    /// geo casters are present.
    fn render_shadow(
        &mut self,
        _ctx: &GpuExtensionShadowCtx<'_>,
        _pass: &mut wgpu::RenderPass<'_>,
    ) {
    }

    /// Returns `true` when this extension draws into [`Self::render_shadow`].
    fn casts_shadows(&self) -> bool {
        false
    }

    /// Draws custom opaque WGSL geometry during the opaque pass **before** the
    /// `scene_depth_copy` snapshot so custom opaque meshes write directly into the hardware
    /// depth snapshot consumed by water and transparent passes.
    fn render_opaque(&mut self, _ctx: &GpuExtensionFrameCtx<'_>, _pass: &mut wgpu::RenderPass<'_>) {
    }

    /// Draws water surfaces after the opaque pass. `ctx.scene_depth_view` is the readable
    /// opaque depth snapshot; the pass depth attachment still holds the live depth for testing.
    fn render_water(&mut self, _ctx: &GpuExtensionFrameCtx<'_>, _pass: &mut wgpu::RenderPass<'_>) {}

    /// Draws alpha-blended content (spray plumes, impostors) after water, clouds and dynamic meshes.
    fn render_transparent(
        &mut self,
        _ctx: &GpuExtensionFrameCtx<'_>,
        _pass: &mut wgpu::RenderPass<'_>,
    ) {
    }

    /// Returns `true` while the extension animates every frame (disables 3D scene caching and
    /// keeps the viewport redrawing without DOM rebuilds).
    fn is_animating(&self) -> bool {
        false
    }
}

/// Shared handle to an attached extension.
pub type SharedGpuExtension = Arc<Mutex<dyn GpuSceneExtension>>;

/// Thread-safe ordered collection of attached extensions.
#[derive(Default)]
pub struct GpuExtensionRegistry {
    list: RwLock<Vec<SharedGpuExtension>>,
    generation: AtomicU64,
}

impl std::fmt::Debug for GpuExtensionRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuExtensionRegistry")
            .field("count", &self.len())
            .field("generation", &self.generation())
            .finish()
    }
}

impl GpuExtensionRegistry {
    /// Appends an extension; it runs after previously attached extensions.
    pub fn attach(&self, ext: SharedGpuExtension) {
        if let Ok(mut list) = self.list.write() {
            list.push(ext);
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Removes every attached extension.
    pub fn clear(&self) {
        if let Ok(mut list) = self.list.write() {
            list.clear();
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Cheap clone of the current extension list.
    pub fn snapshot(&self) -> Vec<SharedGpuExtension> {
        self.list.read().map(|l| l.clone()).unwrap_or_default()
    }

    /// Number of attached extensions.
    pub fn len(&self) -> usize {
        self.list.read().map(|l| l.len()).unwrap_or(0)
    }

    /// `true` when no extension is attached.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Bumped every time the attached set changes.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// `true` if any attached extension reports it animates every frame.
    pub fn any_animating(&self) -> bool {
        self.snapshot()
            .iter()
            .any(|e| e.lock().map(|g| g.is_animating()).unwrap_or(false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Probe {
        animating: bool,
    }
    impl GpuSceneExtension for Probe {
        fn is_animating(&self) -> bool {
            self.animating
        }
    }

    #[test]
    fn registry_attach_clear_and_animation_flag() {
        let reg = GpuExtensionRegistry::default();
        assert!(reg.is_empty());
        let g0 = reg.generation();
        reg.attach(Arc::new(Mutex::new(Probe { animating: false })));
        assert_eq!(reg.len(), 1);
        assert!(reg.generation() > g0);
        assert!(!reg.any_animating());
        reg.attach(Arc::new(Mutex::new(Probe { animating: true })));
        assert!(reg.any_animating());
        assert_eq!(reg.snapshot().len(), 2);
        reg.clear();
        assert!(reg.is_empty());
    }

    #[test]
    fn device_key_uniqueness_and_liveness() {
        let (tok_a, key_a) = GpuDeviceKey::alloc();
        let (tok_b, key_b) = GpuDeviceKey::alloc();
        assert_ne!(key_a.id(), 0);
        assert_ne!(key_b.id(), 0);
        assert_ne!(key_a, key_b);
        assert!(key_a.is_alive());
        assert!(key_b.is_alive());

        drop(tok_a);
        assert!(!key_a.is_alive());
        assert!(key_b.is_alive());

        drop(tok_b);
        assert!(!key_b.is_alive());
    }
}
