use super::layouts::{
    build_2d_pipeline, make_gradient_instance_layout, make_image_instance_layout,
    make_path_instance_layout, make_quad_instance_layout, make_slug_instance_layout,
    make_unit_vertex_layout,
};
use super::stencil::{GpuStencilClipPipeline, StencilDepthTarget};
use super::types::Wgpu2DRenderer;
use super::MAX_STENCIL_LAYERS;
use std::sync::Arc;

impl Wgpu2DRenderer {
    #[inline]
    pub fn device(&self) -> &Arc<wgpu::Device> {
        &self.device
    }

    #[inline]
    pub fn queue(&self) -> &Arc<wgpu::Queue> {
        &self.queue
    }

    #[inline]
    pub fn color_format(&self) -> wgpu::TextureFormat {
        self.color_format
    }

    /// Configures how GPU `backdrop-filter` blur passes are executed (`ExactPerPanel` default vs
    /// `SharedQuarterRes` 1/4-resolution Dual-Kawase cached blur).
    #[inline]
    pub fn set_backdrop_blur_mode(&mut self, mode: crate::blur::BackdropBlurMode) {
        if self.backdrop_blur_mode != mode {
            self.backdrop_blur_mode = mode;
            self.shared_backdrop_cache_key = None;
        }
    }

    /// Returns the active [`crate::blur::BackdropBlurMode`].
    #[inline]
    pub fn backdrop_blur_mode(&self) -> crate::blur::BackdropBlurMode {
        self.backdrop_blur_mode
    }

    /// Explicitly invalidates the cached 1/4-resolution shared backdrop blur texture so the
    /// next frame regenerates the Dual-Kawase pyramid.
    #[inline]
    pub fn invalidate_backdrop_blur_cache(&mut self) {
        self.shared_backdrop_cache_key = None;
    }

    /// Returns `(cache_hits, cache_misses)` for the shared 1/4-res backdrop blur pyramid.
    #[inline]
    pub fn backdrop_blur_cache_stats(&self) -> (u64, u64) {
        (self.backdrop_cache_hits, self.backdrop_cache_misses)
    }

    /// Returns the number of `queue.submit()` calls executed on the most recent frame.
    #[inline]
    pub fn last_frame_submit_count(&self) -> u32 {
        self.last_frame_submit_count
    }

    /// Records the frame submit count when an external presenter orchestrates the single frame encoder.
    #[inline]
    pub fn set_last_frame_submit_count(&mut self, count: u32) {
        self.last_frame_submit_count = count;
    }

    /// Creates a reusable bind group for [`Self::record_blit_texture_to_view`].
    pub fn create_blit_bind_group(&self, src_view: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_2d_backdrop_blit_bg"),
            layout: &self.backdrop_blit_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.backdrop_sampler),
                },
            ],
        })
    }

    /// Returns the underlying hardware stencil clip pipeline bound to [`WGSL_STENCIL_CLIP_SHADER`].
    #[inline]
    pub fn stencil_clip_pipeline(&self) -> &GpuStencilClipPipeline {
        &self.stencil_clip_pipeline
    }

    /// Total GPU buffer & render-target memory allocated by this 2D renderer in bytes.
    pub fn gpu_memory_bytes(&self) -> u64 {
        let mut bytes = self.uniform_buffer.size()
            + self.unit_quad_vbuf.size()
            + self.signed_quad_vbuf.size()
            + self.backdrop_blur_ubuf.size()
            + self.backdrop_kawase_ubuf.size()
            + self.backdrop_composite_ubuf.size()
            + self.quad_ibuf_cap_bytes
            + self.gradient_ibuf_cap_bytes
            + self.image_ibuf_cap_bytes
            + self.path_seg_ibuf_cap_bytes
            + self.slug_inst_ibuf_cap_bytes
            + self.slug_curve_sbuf_cap_bytes
            + self.stencil_vbuf_cap_bytes;
        for entry in self.image_cache.values() {
            bytes += entry.byte_size;
        }
        if let Some(ref st) = self.stencil_target {
            bytes += (st.width as u64) * (st.height as u64) * 4;
        }
        if let Some(ref off) = self.offscreen {
            bytes += (off.width as u64) * (off.height as u64) * 4
                + (off.padded_bytes_per_row as u64) * (off.height as u64);
        }
        if let Some(ref bt) = self.backdrop_targets {
            bytes += (bt.width as u64) * (bt.height as u64) * 4 * 3;
        }
        if let Some(ref st) = self.shared_backdrop_targets {
            bytes += (st.width as u64) * (st.height as u64) * 4
                + (st.half_w as u64) * (st.half_h as u64) * 4
                + (st.quarter_w as u64) * (st.quarter_h as u64) * 4 * 2
                + (st.eighth_w as u64) * (st.eighth_h as u64) * 4;
        }
        bytes
    }

    pub(super) fn ensure_stencil_target(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        let valid = self
            .stencil_target
            .as_ref()
            .is_some_and(|t| t.width == w && t.height == h);
        if valid {
            return;
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_2d_depth24_stencil8"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth24PlusStencil8,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.stencil_target = Some(StencilDepthTarget {
            width: w,
            height: h,
            _texture: tex,
            view,
        });
    }

    pub(super) fn ensure_stenciled_pipelines(&mut self, layer_count: usize) {
        let slot = layer_count.clamp(1, MAX_STENCIL_LAYERS) - 1;
        if self.quad_stenciled[slot].is_none() {
            self.quad_stenciled[slot] = Some(build_2d_pipeline(
                &self.device,
                "strata_2d_quad_stenciled_pipeline",
                self.stencil_clip_pipeline.uniform_pipeline_layout(),
                &self.quad_shader,
                &[make_unit_vertex_layout(), make_quad_instance_layout()],
                self.color_format,
                wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
                Some(slot + 1),
            ));
        }
        if self.gradient_stenciled[slot].is_none() {
            self.gradient_stenciled[slot] = Some(build_2d_pipeline(
                &self.device,
                "strata_2d_gradient_stenciled_pipeline",
                self.stencil_clip_pipeline.uniform_pipeline_layout(),
                &self.gradient_shader,
                &[make_unit_vertex_layout(), make_gradient_instance_layout()],
                self.color_format,
                wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
                Some(slot + 1),
            ));
        }
        if self.image_stenciled[slot].is_none() {
            self.image_stenciled[slot] = Some(build_2d_pipeline(
                &self.device,
                "strata_2d_image_stenciled_pipeline",
                &self.image_pl,
                &self.image_shader,
                &[make_unit_vertex_layout(), make_image_instance_layout()],
                self.color_format,
                wgpu::BlendState::ALPHA_BLENDING,
                Some(slot + 1),
            ));
        }
        if self.path_stenciled[slot].is_none() {
            self.path_stenciled[slot] = Some(build_2d_pipeline(
                &self.device,
                "strata_2d_path_stenciled_pipeline",
                self.stencil_clip_pipeline.uniform_pipeline_layout(),
                &self.path_shader,
                &[make_unit_vertex_layout(), make_path_instance_layout()],
                self.color_format,
                wgpu::BlendState::ALPHA_BLENDING,
                Some(slot + 1),
            ));
        }
        if self.slug_stenciled[slot].is_none() {
            self.slug_stenciled[slot] = Some(build_2d_pipeline(
                &self.device,
                "strata_2d_slug_stenciled_pipeline",
                &self.slug_pl,
                &self.slug_shader,
                &[make_unit_vertex_layout(), make_slug_instance_layout()],
                self.color_format,
                wgpu::BlendState::ALPHA_BLENDING,
                Some(slot + 1),
            ));
        }
    }

    /// Returns how many times [`Self::prepare_frame`] reused already-resident 2D VRAM buffers
    /// (e.g., on 3D-only ticks replaying a cached [`Hardware2DFrame`]).
    #[inline]
    pub fn vram_reuse_hits(&self) -> u64 {
        self.vram_reuse_hits
    }
}
