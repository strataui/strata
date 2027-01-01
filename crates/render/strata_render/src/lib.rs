//! Strata Render: Display List, Stacking Context Compositor, Analytical SDF GPU Rasterizer, and Unified 3D Engine.
//!
//! # Examples
//!
//! ```rust
//! use strata_render::compositor::DisplayList;
//!
//! let dl = DisplayList::new();
//! assert_eq!(dl.len(), 0);
//! ```

#![allow(
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::field_reassign_with_default,
    clippy::chunks_exact_to_as_chunks,
    clippy::should_implement_trait,
    clippy::collapsible_match
)]

pub mod blur;
pub mod camera64;
pub mod canvas2d;
pub mod compositor;
pub mod custom_shader;
pub mod font;
pub mod geometry3d;
pub mod gpu3d;
pub mod gpu_context;
#[cfg(feature = "wgpu-backend")]
pub mod gpu_ext;
pub mod gpu_pipeline;
#[cfg(feature = "wgpu-backend")]
pub mod gpu_wgpu;
pub mod kinetic_scroll;
pub mod math3d;
pub mod multi_window_compositor;
pub mod orbit_controls;
pub mod overlay3d;
#[cfg(feature = "pdf")]
pub mod pdf;
pub mod rasterizer;
pub mod rasterizer3d;
pub mod scene3d;
pub mod shared_target;
pub mod shm_compositor;
pub mod swapchain;
pub mod terrain3d;
pub mod texture3d;
pub mod texture_atlas;
pub mod tiling;
#[cfg(feature = "wgpu-backend")]
pub mod wgpu_2d;

// Re-exports
pub use blur::BackdropBlurMode;
pub use canvas2d::{
    canvas_verbs_bounds, flatten_canvas_verbs, measure_canvas_text_metrics, parse_canvas_font,
    point_in_subpaths_even_odd, rasterize_canvas_commands, Canvas2DContext, Canvas2DPaintCallback,
    CanvasCommand, CanvasLineCap, CanvasLineJoin, CanvasPathVerb, CanvasTextAlign,
    CanvasTextBaseline, CanvasTextMetrics, IntoRoundRectRadii, Transform2D,
};
pub use compositor::{
    Canvas2DPaintSlot, Compositor, DamageTracker, DisplayList, DrawCommand, NodePaintSlot,
    PortalPaintSlot,
};
pub use custom_shader::{
    CustomShaderPipeline, FaceCullMode, GpuRenderCallback, GpuRenderContext, GpuSurfaceCallback,
    PrimitiveTopology, WgslShaderSource, WGSL_COMPUTE_TELEMETRY_SHADER, WGSL_PBR_3D_SHADER,
};
pub use font::{
    get_glyph, get_glyph_or_fallback, map_common_unicode, FontFallbackChain, GenericFontFamily,
    OsPlatform, SystemFontResolver, FONT_GLYPH_HEIGHT, FONT_GLYPH_WIDTH, TOFU_GLYPH,
};
pub use geometry3d::{
    generate_box, generate_custom, generate_cylinder, generate_plane, generate_sphere, MeshBuffers,
    Vertex3D,
};
#[cfg(feature = "wgpu-backend")]
pub use gpu_ext::{
    GpuDeviceKey, GpuExtensionFrameCtx, GpuExtensionRegistry, GpuExtensionShadowCtx,
    GpuSceneExtension, SharedGpuExtension,
};
pub use gpu_pipeline::{
    rect_relation_to_clip_polys, ClipContainment, GpuBatch, GpuBatchCollector, GpuBatchSummary,
    GpuClipMask, GpuClipSpan, GpuClipVertex, GpuCompareFunction, GpuDepthStencilState,
    GpuImageDraw, GpuPathBatch, GpuPathPipeline, GpuPresentationPipeline, GpuPrimitiveTopology,
    GpuQuadInstance, GpuRenderPipeline, GpuShaderCompiler, GpuShaderModule, GpuSlugTextPipeline,
    GpuUniforms, GpuVertex, GpuVertexAttribute, GpuVertexBufferLayout, GpuVertexFormat,
    GpuVertexStepMode, Hardware2DFrame, HardwareDrawOp, HardwareDrawOpKind, HardwareRenderItem,
    UnifiedGpuCollector, QUAD_VERTICES, SIGNED_QUAD_VERTICES, WGSL_ANALYTICAL_QUAD_SHADER,
    WGSL_STENCIL_CLIP_SHADER,
};
#[cfg(feature = "wgpu-backend")]
pub use gpu_wgpu::{OffscreenRenderTexture, TextureFormat as WgpuTextureFormat, Wgpu3DRenderer};
pub use kinetic_scroll::{
    KineticScrollController, ScrollAxis, DEFAULT_FRICTION, REST_VELOCITY_THRESHOLD,
    RUBBER_BAND_MAX_LIMIT, SPRING_DAMPING, SPRING_STIFFNESS,
};
pub use math3d::{Mat4, Ray3D, Vec3, Vec4};
pub use orbit_controls::{OrbitControls, OrbitInteractionMode, OrbitUpAxis};
#[cfg(feature = "pdf")]
pub use pdf::{export_display_list_to_pdf, PdfExportOptions, PdfPageSize};
pub use rasterizer::{
    decode_image_dimensions, decode_image_to_rgba8, sd_rounded_rect, sdf_coverage, FrameBuffer,
    Rasterizer,
};
pub use scene3d::{
    AlphaMode3D, Camera3D, Geometry3D, Light3D, Material3D, Mesh3D, OffscreenRasterizerHook,
    OffscreenRenderOptions, OffscreenRgbaImage, RetainedGeoInstance, RetainedLineBatch,
    RetainedLineVertex, RetainedScene3D, Scene3D, Transform3D,
};
pub use shared_target::{render_hybrid_frame, SharedRenderTarget};
pub use shm_compositor::{
    CompositorTelemetry, ShmFrameSlot, ShmRingBuffer, SlotState, ZeroCopyCompositor,
};
pub use strata_gpu_path as gpu_path;
pub use strata_layout::{
    FillRule, StrokeLineCap, StrokeLineJoin, SvgGradientStop, SvgGradientUnits, SvgItem,
    SvgLinearGradient, SvgSpreadMethod,
};
pub use swapchain::{
    HardwareBackend, HardwareSwapchainPresenter, PresentError, PresentMode,
    SoftwareSurfacePresenter, SurfacePresenter, SwapchainCompositor, SwapchainFormat,
};
/// Re-export of the exact `wgpu` crate version the renderer links, so extension authors never
/// face a duplicate-`wgpu` type mismatch.
#[cfg(feature = "wgpu-backend")]
pub use wgpu;
#[cfg(feature = "wgpu-backend")]
pub use wgpu_2d::{GpuStencilClipPipeline, Wgpu2DRenderer};

pub use blur::{BackdropFilterPipeline, WGSL_SEPARABLE_GAUSSIAN_BLUR_SHADER};
pub use gpu3d::{Gpu3DPipeline, Gpu3DUniforms, Gpu3DVertex, WGSL_3D_STANDARD_SHADER};
pub use gpu_context::{
    GpuAdapter, GpuBackend, GpuBufferHandle, GpuBufferUsage, GpuCommandEncoder, GpuContext,
    GpuDevice, GpuDeviceType, GpuFeatures, GpuLimits, GpuMemoryLocation, GpuOffscreenSurface,
    GpuPresentMode, GpuQueue, GpuRenderPassDescriptor, GpuSurfacePresenter, GpuSwapchain,
    GpuTextureHandle,
};
pub use multi_window_compositor::{MultiWindowCompositor, WindowSwapchainState};
pub use texture_atlas::{AtlasRegion, GpuTextureAtlas};
pub use tiling::{OcclusionTracker, Tile, TileCoord, TilingSet, DEFAULT_TILE_SIZE};

pub mod prelude {
    pub use crate::blur::BackdropFilterPipeline;
    pub use crate::canvas2d::Canvas2DContext;
    pub use crate::compositor::{Compositor, DamageTracker, DisplayList, DrawCommand};
    pub use crate::custom_shader::{CustomShaderPipeline, GpuRenderContext};
    pub use crate::geometry3d::{
        generate_box, generate_custom, generate_cylinder, generate_plane, generate_sphere,
        MeshBuffers, Vertex3D,
    };
    pub use crate::gpu3d::{Gpu3DPipeline, WGSL_3D_STANDARD_SHADER};
    pub use crate::gpu_context::{
        GpuAdapter, GpuBackend, GpuDevice, GpuDeviceType, GpuPresentMode, GpuSurfacePresenter,
        GpuSwapchain,
    };
    pub use crate::gpu_pipeline::GpuSlugTextPipeline;
    #[cfg(feature = "wgpu-backend")]
    pub use crate::gpu_wgpu::{
        OffscreenRenderTexture, TextureFormat as WgpuTextureFormat, Wgpu3DRenderer,
    };
    pub use crate::kinetic_scroll::KineticScrollController;
    pub use crate::math3d::{Mat4, Ray3D, Vec3, Vec4};
    pub use crate::multi_window_compositor::MultiWindowCompositor;
    pub use crate::orbit_controls::OrbitControls;
    pub use crate::rasterizer::{FrameBuffer, Rasterizer};
    pub use crate::scene3d::*;
    pub use crate::shared_target::SharedRenderTarget;
    pub use crate::shm_compositor::{
        CompositorTelemetry, ShmFrameSlot, ShmRingBuffer, ZeroCopyCompositor,
    };
    pub use crate::swapchain::{
        PresentError, SoftwareSurfacePresenter, SurfacePresenter, SwapchainCompositor,
        SwapchainFormat,
    };
    pub use crate::texture_atlas::GpuTextureAtlas;
}
