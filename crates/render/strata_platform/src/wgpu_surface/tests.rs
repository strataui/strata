use super::*;

fn caps_with_modes(modes: Vec<wgpu::PresentMode>) -> wgpu::SurfaceCapabilities {
    wgpu::SurfaceCapabilities {
        formats: vec![wgpu::TextureFormat::Bgra8Unorm],
        present_modes: modes,
        alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
        usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
    }
}

#[test]
fn test_fifo_and_mailbox_preserve_vsync_on_x11_without_mailbox() {
    // Typical X11 Vulkan driver exposing only [Fifo, Immediate] (no Mailbox).
    let caps = caps_with_modes(vec![wgpu::PresentMode::Fifo, wgpu::PresentMode::Immediate]);
    assert_eq!(
        select_wgpu_present_mode(PresentMode::Fifo, &caps),
        wgpu::PresentMode::Fifo,
        "explicit PresentMode::Fifo must never degrade to Immediate"
    );
    assert_eq!(
        select_wgpu_present_mode(PresentMode::Mailbox, &caps),
        wgpu::PresentMode::Fifo,
        "PresentMode::Mailbox must fall back to tear-free Fifo when Mailbox is unsupported"
    );
    assert_eq!(
        select_wgpu_present_mode(PresentMode::FifoRelaxed, &caps),
        wgpu::PresentMode::Fifo
    );
    assert_eq!(
        select_wgpu_present_mode(PresentMode::Immediate, &caps),
        wgpu::PresentMode::Immediate
    );
}

#[test]
fn test_mailbox_honored_when_supported_and_fifo_never_upgraded() {
    let caps = caps_with_modes(vec![
        wgpu::PresentMode::Fifo,
        wgpu::PresentMode::Mailbox,
        wgpu::PresentMode::Immediate,
    ]);
    assert_eq!(
        select_wgpu_present_mode(PresentMode::Fifo, &caps),
        wgpu::PresentMode::Fifo
    );
    assert_eq!(
        select_wgpu_present_mode(PresentMode::Mailbox, &caps),
        wgpu::PresentMode::Mailbox
    );
}

#[test]
fn test_clear_thread_wgpu_renderer_is_idempotent() {
    clear_thread_wgpu_renderer();
    clear_thread_wgpu_renderer();
}

fn caps_with_alpha_modes(modes: Vec<wgpu::CompositeAlphaMode>) -> wgpu::SurfaceCapabilities {
    wgpu::SurfaceCapabilities {
        formats: vec![wgpu::TextureFormat::Bgra8Unorm],
        present_modes: vec![wgpu::PresentMode::Fifo],
        alpha_modes: modes,
        usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
    }
}

#[test]
fn test_opaque_surface_prefers_composite_alpha_opaque_even_when_not_first() {
    // X11/Wayland drivers frequently advertise PreMultiplied or Inherit ahead of Opaque.
    let caps = caps_with_alpha_modes(vec![
        wgpu::CompositeAlphaMode::PreMultiplied,
        wgpu::CompositeAlphaMode::Inherit,
        wgpu::CompositeAlphaMode::Opaque,
    ]);
    assert_eq!(
        select_wgpu_alpha_mode(false, &caps),
        wgpu::CompositeAlphaMode::Opaque,
        "non-transparent surfaces must prefer CompositeAlphaMode::Opaque"
    );
    assert_eq!(
        select_wgpu_alpha_mode(true, &caps),
        wgpu::CompositeAlphaMode::PreMultiplied,
        "transparent surfaces must prefer an alpha-compositing mode"
    );
}

#[test]
fn test_alpha_mode_fallbacks_when_preferred_mode_absent() {
    let no_opaque = caps_with_alpha_modes(vec![
        wgpu::CompositeAlphaMode::PostMultiplied,
        wgpu::CompositeAlphaMode::Inherit,
    ]);
    assert_eq!(
        select_wgpu_alpha_mode(false, &no_opaque),
        wgpu::CompositeAlphaMode::PostMultiplied
    );
    assert_eq!(
        select_wgpu_alpha_mode(true, &no_opaque),
        wgpu::CompositeAlphaMode::PostMultiplied
    );

    let only_opaque = caps_with_alpha_modes(vec![wgpu::CompositeAlphaMode::Opaque]);
    assert_eq!(
        select_wgpu_alpha_mode(false, &only_opaque),
        wgpu::CompositeAlphaMode::Opaque
    );
    assert_eq!(
        select_wgpu_alpha_mode(true, &only_opaque),
        wgpu::CompositeAlphaMode::Opaque
    );
}
