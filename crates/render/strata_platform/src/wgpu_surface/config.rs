//! Swapchain present mode, alpha compositing mode, and 3D cache key helpers.

use crate::surface::PresentMode;
use strata_render::scene3d::Scene3D;

#[inline]
pub(super) fn surface_perf_logging_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("STRATA_PERF_LOG").is_some())
}

/// Maps platform [`PresentMode`] to the best supported [`wgpu::PresentMode`].
pub fn select_wgpu_present_mode_from_modes(
    desired: PresentMode,
    modes: &[wgpu::PresentMode],
) -> wgpu::PresentMode {
    let has = |m: wgpu::PresentMode| modes.contains(&m);
    match desired {
        PresentMode::Immediate => {
            if has(wgpu::PresentMode::Immediate) {
                wgpu::PresentMode::Immediate
            } else if has(wgpu::PresentMode::AutoNoVsync) {
                wgpu::PresentMode::AutoNoVsync
            } else if has(wgpu::PresentMode::Mailbox) {
                wgpu::PresentMode::Mailbox
            } else if has(wgpu::PresentMode::FifoRelaxed) {
                wgpu::PresentMode::FifoRelaxed
            } else {
                wgpu::PresentMode::Fifo
            }
        }
        PresentMode::Mailbox => {
            if has(wgpu::PresentMode::Mailbox) {
                wgpu::PresentMode::Mailbox
            } else {
                wgpu::PresentMode::Fifo
            }
        }
        PresentMode::FifoRelaxed => {
            if has(wgpu::PresentMode::FifoRelaxed) {
                wgpu::PresentMode::FifoRelaxed
            } else {
                wgpu::PresentMode::Fifo
            }
        }
        PresentMode::Fifo => wgpu::PresentMode::Fifo,
    }
}

/// Maps platform [`PresentMode`] to the best supported [`wgpu::PresentMode`].
pub fn select_wgpu_present_mode(
    desired: PresentMode,
    caps: &wgpu::SurfaceCapabilities,
) -> wgpu::PresentMode {
    select_wgpu_present_mode_from_modes(desired, &caps.present_modes)
}

/// Selects the [`wgpu::CompositeAlphaMode`] for a swapchain surface.
///
/// Non-transparent windows always prefer [`wgpu::CompositeAlphaMode::Opaque`] when
/// advertised by the adapter so the OS compositor does not alpha-blend the swapchain
/// against background windows. Transparent windows prefer a compositing alpha mode
/// (`PreMultiplied`, then `PostMultiplied`, then `Inherit`).
pub fn select_wgpu_alpha_mode(
    transparent: bool,
    caps: &wgpu::SurfaceCapabilities,
) -> wgpu::CompositeAlphaMode {
    let has = |m: wgpu::CompositeAlphaMode| caps.alpha_modes.contains(&m);
    if transparent {
        if has(wgpu::CompositeAlphaMode::PreMultiplied) {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if has(wgpu::CompositeAlphaMode::PostMultiplied) {
            wgpu::CompositeAlphaMode::PostMultiplied
        } else if has(wgpu::CompositeAlphaMode::Inherit) {
            wgpu::CompositeAlphaMode::Inherit
        } else {
            caps.alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto)
        }
    } else if has(wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        caps.alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Opaque)
    }
}

pub(super) fn compute_viewports_3d_cache_key(
    viewports: &[([f32; 4], &Scene3D)],
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |acc: &mut u64, v: u64| {
        *acc ^= v;
        *acc = acc.wrapping_mul(0x100_0000_01b3);
    };
    mix(&mut h, width as u64);
    mix(&mut h, height as u64);
    {
        use std::hash::{Hash, Hasher};
        let mut fmt_hasher = std::collections::hash_map::DefaultHasher::new();
        format.hash(&mut fmt_hasher);
        mix(&mut h, fmt_hasher.finish());
    }
    mix(&mut h, viewports.len() as u64);
    for (vp, scene) in viewports {
        for c in vp {
            mix(&mut h, c.to_bits() as u64);
        }
        mix(&mut h, scene.cache_fingerprint());
    }
    h
}
