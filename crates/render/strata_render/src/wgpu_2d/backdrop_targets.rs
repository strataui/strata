use super::types::{
    BackdropBlurUniformData, BackdropCompositeUniformData, BackdropGpuTargets,
    KawaseBlurUniformData, SharedBackdropBlurTargets, Wgpu2DRenderer,
};

impl Wgpu2DRenderer {
    pub(super) fn ensure_backdrop_targets(&mut self, w: u32, h: u32) {
        let w = w.max(1);
        let h = h.max(1);
        let recreate = self
            .backdrop_targets
            .as_ref()
            .is_none_or(|t| t.width != w || t.height != h || t.format != self.color_format);
        if !recreate {
            return;
        }
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let src_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_2d_backdrop_src"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let src_view = src_tex.create_view(&Default::default());
        let ping_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_2d_backdrop_ping"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let ping_view = ping_tex.create_view(&Default::default());
        let pong_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_2d_backdrop_pong"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let pong_view = pong_tex.create_view(&Default::default());

        let blur_size =
            std::num::NonZeroU64::new(std::mem::size_of::<BackdropBlurUniformData>() as u64);
        let comp_size =
            std::num::NonZeroU64::new(std::mem::size_of::<BackdropCompositeUniformData>() as u64);

        let make_bg = |label: &str,
                       ubuf: &wgpu::Buffer,
                       usize_nz: Option<std::num::NonZeroU64>,
                       view: &wgpu::TextureView| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.backdrop_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: ubuf,
                            offset: 0,
                            size: usize_nz,
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.backdrop_sampler),
                    },
                ],
            })
        };

        let src_blur_bg = make_bg(
            "strata_2d_backdrop_src_blur_bg",
            &self.backdrop_blur_ubuf,
            blur_size,
            &src_view,
        );
        let ping_blur_bg = make_bg(
            "strata_2d_backdrop_ping_blur_bg",
            &self.backdrop_blur_ubuf,
            blur_size,
            &ping_view,
        );
        let pong_comp_bg = make_bg(
            "strata_2d_backdrop_pong_comp_bg",
            &self.backdrop_composite_ubuf,
            comp_size,
            &pong_view,
        );
        let src_comp_bg = make_bg(
            "strata_2d_backdrop_src_comp_bg",
            &self.backdrop_composite_ubuf,
            comp_size,
            &src_view,
        );

        self.backdrop_targets = Some(BackdropGpuTargets {
            width: w,
            height: h,
            format: self.color_format,
            src_tex,
            _src_view: src_view,
            _ping_tex: ping_tex,
            ping_view,
            _pong_tex: pong_tex,
            pong_view,
            src_blur_bg,
            ping_blur_bg,
            pong_comp_bg,
            src_comp_bg,
        });
    }

    pub(super) fn ensure_shared_backdrop_targets(&mut self, w: u32, h: u32) {
        let w = w.max(1);
        let h = h.max(1);
        let recreate = self
            .shared_backdrop_targets
            .as_ref()
            .is_none_or(|t| t.width != w || t.height != h || t.format != self.color_format);
        if !recreate {
            return;
        }
        self.shared_backdrop_cache_key = None;

        let half_w = (w / 2).max(1);
        let half_h = (h / 2).max(1);
        let quarter_w = (w / 4).max(1);
        let quarter_h = (h / 4).max(1);
        let eighth_w = (w / 8).max(1);
        let eighth_h = (h / 8).max(1);

        let make_tex = |label: &str, tw: u32, th: u32, usage: wgpu::TextureUsages| {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: tw,
                    height: th,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            (tex, view)
        };

        let rt_usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let (src_tex, src_view) = make_tex(
            "strata_2d_shared_backdrop_src",
            w,
            h,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let (half_tex, half_view) =
            make_tex("strata_2d_shared_backdrop_half", half_w, half_h, rt_usage);
        let (quarter_a_tex, quarter_a_view) = make_tex(
            "strata_2d_shared_backdrop_quarter_a",
            quarter_w,
            quarter_h,
            rt_usage,
        );
        let (eighth_tex, eighth_view) = make_tex(
            "strata_2d_shared_backdrop_eighth",
            eighth_w,
            eighth_h,
            rt_usage,
        );
        let (quarter_blur_tex, quarter_blur_view) = make_tex(
            "strata_2d_shared_backdrop_quarter_blur",
            quarter_w,
            quarter_h,
            rt_usage,
        );

        let kawase_size =
            std::num::NonZeroU64::new(std::mem::size_of::<KawaseBlurUniformData>() as u64);
        let comp_size =
            std::num::NonZeroU64::new(std::mem::size_of::<BackdropCompositeUniformData>() as u64);

        let make_bg = |label: &str,
                       ubuf: &wgpu::Buffer,
                       usize_nz: Option<std::num::NonZeroU64>,
                       view: &wgpu::TextureView| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.backdrop_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: ubuf,
                            offset: 0,
                            size: usize_nz,
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.backdrop_sampler),
                    },
                ],
            })
        };

        let src_down_bg = make_bg(
            "strata_2d_shared_src_down_bg",
            &self.backdrop_kawase_ubuf,
            kawase_size,
            &src_view,
        );
        let half_down_bg = make_bg(
            "strata_2d_shared_half_down_bg",
            &self.backdrop_kawase_ubuf,
            kawase_size,
            &half_view,
        );
        let quarter_down_bg = make_bg(
            "strata_2d_shared_quarter_down_bg",
            &self.backdrop_kawase_ubuf,
            kawase_size,
            &quarter_a_view,
        );
        let eighth_up_bg = make_bg(
            "strata_2d_shared_eighth_up_bg",
            &self.backdrop_kawase_ubuf,
            kawase_size,
            &eighth_view,
        );
        let quarter_up_bg = make_bg(
            "strata_2d_shared_quarter_up_bg",
            &self.backdrop_kawase_ubuf,
            kawase_size,
            &quarter_a_view,
        );
        let shared_comp_bg = make_bg(
            "strata_2d_shared_comp_bg",
            &self.backdrop_composite_ubuf,
            comp_size,
            &quarter_blur_view,
        );
        let src_comp_bg = make_bg(
            "strata_2d_shared_src_comp_bg",
            &self.backdrop_composite_ubuf,
            comp_size,
            &src_view,
        );

        self.shared_backdrop_targets = Some(SharedBackdropBlurTargets {
            width: w,
            height: h,
            half_w,
            half_h,
            quarter_w,
            quarter_h,
            eighth_w,
            eighth_h,
            format: self.color_format,
            src_tex,
            _src_view: src_view,
            _half_tex: half_tex,
            half_view,
            _quarter_a_tex: quarter_a_tex,
            quarter_a_view,
            _eighth_tex: eighth_tex,
            eighth_view,
            _quarter_blur_tex: quarter_blur_tex,
            quarter_blur_view,
            src_down_bg,
            half_down_bg,
            quarter_down_bg,
            eighth_up_bg,
            quarter_up_bg,
            shared_comp_bg,
            src_comp_bg,
        });
    }
}
