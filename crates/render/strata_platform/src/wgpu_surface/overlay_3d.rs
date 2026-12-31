//! Offscreen `Scene3D` color attachment caching, swapchain resize, and 2D UI overlay uploads.

use super::config::compute_viewports_3d_cache_key;
use super::{CachedOverlayTexture, CachedScene3DTarget, WgpuWindowPresenter};
use strata_render::scene3d::Scene3D;

impl WgpuWindowPresenter {
    pub(super) fn ensure_scene3d_cache(&mut self, width: u32, height: u32, format: wgpu::TextureFormat) {
        let w = width.max(1);
        let h = height.max(1);
        let needs_alloc = self
            .scene3d_cache
            .as_ref()
            .map(|c| c.width != w || c.height != h || c.format != format)
            .unwrap_or(true);
        if needs_alloc {
            let texture = self
                .renderer
                .device()
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("strata_cached_scene3d_color_tex"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
            let view = texture.create_view(&Default::default());
            let bind_group = self.renderer.create_overlay_bind_group(&view);
            let blit_bg = self.renderer_2d.create_blit_bind_group(&view);
            self.scene3d_cache = Some(CachedScene3DTarget {
                width: w,
                height: h,
                format,
                _texture: texture,
                view,
                bind_group,
                blit_bg,
                cache_key: 0,
            });
        }
    }

    /// Pre-renders `viewports` into the offscreen `Scene3D` color attachment cache so a
    /// subsequent swapchain present (for example immediately after mapping an X11 child window)
    /// can blit the cached 3D target + 2D overlay atomically with sub-millisecond latency.
    pub fn warm_viewports_3d_cache(&mut self, viewports: &[([f32; 4], &Scene3D)]) -> bool {
        if viewports.is_empty() {
            return false;
        }
        let Some((w, h, format)) = self
            .surface_config
            .as_ref()
            .map(|c| (c.width.max(1), c.height.max(1), c.format))
        else {
            return false;
        };
        let key = compute_viewports_3d_cache_key(viewports, w, h, format);
        let already_warm = self.scene3d_cache.as_ref().is_some_and(|c| {
            c.width == w && c.height == h && c.format == format && c.cache_key == key
        });
        if already_warm {
            return true;
        }
        self.ensure_scene3d_cache(w, h, format);
        if let Some(ref mut cache) = self.scene3d_cache {
            if viewports.len() == 1 {
                let (vp, scene) = viewports[0];
                self.renderer.render_scene_and_overlay_to_view(
                    scene,
                    &cache.view,
                    w,
                    h,
                    Some(vp),
                    false,
                    None,
                );
            } else {
                self.renderer.render_viewports_and_overlay_to_view(
                    viewports,
                    &cache.view,
                    w,
                    h,
                    false,
                    None,
                );
            }
            cache.cache_key = key;
            self.scene3d_cache_misses += 1;
            true
        } else {
            false
        }
    }

    /// Renders `viewports` using the offscreen `Scene3D` color attachment cache into `target_view`
    /// and composites the optional 2D UI overlay on top. Returns `true` on a 3D cache hit.
    pub fn render_viewports_cached_to_view(
        &mut self,
        viewports: &[([f32; 4], &Scene3D)],
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
        draw_overlay: bool,
    ) -> bool {
        self.render_viewports_cached_to_view_with_hint(
            viewports,
            target_view,
            width,
            height,
            format,
            draw_overlay,
            false,
        )
    }

    /// Renders `viewports` using the offscreen `Scene3D` cache, optionally reusing (or populating)
    /// the cached 3D target even for scenes with animated GPU extensions when only a 2D overlay
    /// (such as a top-layer `<Portal>` hover) changed.
    #[allow(clippy::too_many_arguments)]
    pub fn render_viewports_cached_to_view_with_hint(
        &mut self,
        viewports: &[([f32; 4], &Scene3D)],
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
        draw_overlay: bool,
        overlay_only_reuse_3d: bool,
    ) -> bool {
        let w = width.max(1);
        let h = height.max(1);
        // Animated GPU extensions (water, spray, impostors) change every live 3D tick, so on
        // regular ticks bypass the offscreen cache and draw straight to the swapchain. When only
        // a top-layer 2D overlay (e.g., modal hover) changed, keep using the offscreen 3D cache so
        // pointer motion over modal chrome never forces full 3D viewport re-renders.
        let animated_extensions = viewports.iter().any(|(_, scene)| {
            scene
                .retained_handle()
                .is_some_and(|h| h.gpu_extensions_animating())
        });
        if animated_extensions && !overlay_only_reuse_3d {
            if let Some(ref mut cache) = self.scene3d_cache {
                cache.cache_key = 0;
            }
            let ov_bg = if draw_overlay {
                self.ui_overlay.as_ref().map(|ov| &ov.bind_group)
            } else {
                None
            };
            if viewports.len() == 1 {
                let (vp, scene) = viewports[0];
                self.renderer.render_scene_and_overlay_to_view(
                    scene,
                    target_view,
                    w,
                    h,
                    Some(vp),
                    false,
                    ov_bg,
                );
            } else {
                self.renderer.render_viewports_and_overlay_to_view(
                    viewports,
                    target_view,
                    w,
                    h,
                    false,
                    ov_bg,
                );
            }
            self.scene3d_cache_misses += 1;
            return false;
        }
        let key = compute_viewports_3d_cache_key(viewports, w, h, format);
        let cache_hit = self.scene3d_cache.as_ref().is_some_and(|c| {
            c.width == w && c.height == h && c.format == format && c.cache_key == key
        });
        if cache_hit {
            self.scene3d_cache_hits += 1;
        } else {
            self.scene3d_cache_misses += 1;
            self.ensure_scene3d_cache(w, h, format);
            if let Some(ref mut cache) = self.scene3d_cache {
                if viewports.len() == 1 {
                    let (vp, scene) = viewports[0];
                    self.renderer.render_scene_and_overlay_to_view(
                        scene,
                        &cache.view,
                        w,
                        h,
                        Some(vp),
                        false,
                        None,
                    );
                } else {
                    self.renderer.render_viewports_and_overlay_to_view(
                        viewports,
                        &cache.view,
                        w,
                        h,
                        false,
                        None,
                    );
                }
                cache.cache_key = key;
            }
        }
        let ov_bg = if draw_overlay {
            self.ui_overlay.as_ref().map(|ov| &ov.bind_group)
        } else {
            None
        };
        if let Some(ref cache) = self.scene3d_cache {
            self.renderer.composite_cached_scene_and_overlay_to_view(
                target_view,
                &cache.bind_group,
                ov_bg,
            );
        }
        cache_hit
    }

    pub fn surface_size(&self) -> (u32, u32) {
        self.surface_config
            .as_ref()
            .map(|c| (c.width, c.height))
            .unwrap_or((0, 0))
    }

    pub fn has_surface(&self) -> bool {
        self.surface.is_some()
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if let (Some(surface), Some(cfg)) = (&self.surface, &mut self.surface_config) {
            if cfg.width == w && cfg.height == h {
                return;
            }
            cfg.width = w;
            cfg.height = h;
            surface.configure(self.renderer.device(), cfg);
            self.cached_hybrid_frame = None;
        }
    }

    /// Uploads a new cached 2D UI HUD overlay (BGRA8 pixels matching Cairo `ARgb32`).
    ///
    /// Called only when 2D layout/DOM `paint_dirty` repaints; unchanged camera-only 3D frames
    /// reuse this GPU texture with zero CPU work.
    pub fn upload_ui_overlay_bgra(&mut self, width: u32, height: u32, bgra: &[u8]) {
        let w = width.max(1);
        let h = height.max(1);
        if bgra.len() < (w * h * 4) as usize {
            return;
        }
        let recreate = self
            .ui_overlay
            .as_ref()
            .map(|o| o.width != w || o.height != h)
            .unwrap_or(true);
        if recreate {
            let tex = self
                .renderer
                .device()
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("strata_2d_ui_overlay_bgra"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
            let view = tex.create_view(&Default::default());
            let bind_group = self.renderer.create_overlay_bind_group(&view);
            self.ui_overlay = Some(CachedOverlayTexture {
                width: w,
                height: h,
                texture: tex,
                bind_group,
            });
        }
        if let Some(ref ov) = self.ui_overlay {
            self.renderer.queue().write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &ov.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &bgra[..(w * h * 4) as usize],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    /// Uploads only damaged sub-rectangles of the 2D UI HUD overlay texture, avoiding full-frame
    /// 8 MB CPU-to-GPU transfers when only small labels or HUD counters changed.
    #[allow(clippy::too_many_arguments)]
    pub fn upload_ui_overlay_bgra_rects(
        &mut self,
        width: u32,
        height: u32,
        stride: usize,
        bgra: &[u8],
        rects: &[(u32, u32, u32, u32)],
        scratch: &mut Vec<u8>,
    ) {
        let w = width.max(1);
        let h = height.max(1);
        if stride < (w as usize) * 4 || bgra.len() < stride * (h as usize) {
            return;
        }
        let recreate = self
            .ui_overlay
            .as_ref()
            .map(|o| o.width != w || o.height != h)
            .unwrap_or(true);
        if recreate {
            if stride == (w as usize) * 4 {
                self.upload_ui_overlay_bgra(w, h, bgra);
            } else {
                scratch.resize((w * h * 4) as usize, 0);
                let row_bytes = (w as usize) * 4;
                for row in 0..(h as usize) {
                    scratch[row * row_bytes..(row + 1) * row_bytes]
                        .copy_from_slice(&bgra[row * stride..row * stride + row_bytes]);
                }
                self.upload_ui_overlay_bgra(w, h, scratch);
            }
            return;
        }
        let Some(ref ov) = self.ui_overlay else {
            return;
        };
        let queue = self.renderer.queue();
        for &(rx, ry, rw, rh) in rects {
            if rx >= w || ry >= h || rw == 0 || rh == 0 {
                continue;
            }
            let cw = rw.min(w - rx);
            let ch = rh.min(h - ry);
            let row_bytes = (cw as usize) * 4;
            let total_bytes = row_bytes * (ch as usize);
            scratch.resize(total_bytes, 0);
            for r in 0..(ch as usize) {
                let src_off = ((ry as usize) + r) * stride + (rx as usize) * 4;
                let dst_off = r * row_bytes;
                scratch[dst_off..dst_off + row_bytes]
                    .copy_from_slice(&bgra[src_off..src_off + row_bytes]);
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &ov.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: rx, y: ry, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &scratch[..total_bytes],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(cw * 4),
                    rows_per_image: Some(ch),
                },
                wgpu::Extent3d {
                    width: cw,
                    height: ch,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}
