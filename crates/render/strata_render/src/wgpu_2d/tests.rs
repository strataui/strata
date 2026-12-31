use super::*;
use crate::gpu_pipeline::HardwareRenderItem;
use std::sync::Arc;
use strata_layout::Rect;
use crate::compositor::{DisplayList, DrawCommand};
use strata_style::effects::{BackdropFilter, FilterOp};
use strata_style::types::{BorderRadius, Color};

#[test]
fn prefix_hash_ignores_incremental_damage_rect() {
    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(0.0, 0.0, 200.0, 150.0),
        color: Color::rgb(20, 60, 140),
    });
    dl.push(DrawCommand::PushBackdropFilter {
        bounds: Rect::new(20.0, 20.0, 80.0, 60.0),
        radius: BorderRadius::all(8.0),
        filter: BackdropFilter::new(vec![FilterOp::Blur(12.0)]),
    });
    dl.push(DrawCommand::PopBackdropFilter);
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(24.0, 24.0, 12.0, 12.0),
        color: Color::rgb(255, 80, 80),
    });

    let mut collector = crate::gpu_pipeline::UnifiedGpuCollector::new(200.0, 150.0);
    let frame = collector.collect_hardware_frame(&dl, None);
    let first_idx = frame
        .items
        .iter()
        .position(|it| matches!(it, HardwareRenderItem::BackdropFilter { .. }))
        .expect("backdrop filter item present");

    let k_none = Wgpu2DRenderer::hash_2d_items_prefix(
        &frame,
        first_idx,
        200,
        150,
        wgpu::TextureFormat::Bgra8UnormSrgb,
        200.0,
        150.0,
        Some([0.0, 0.0, 0.0, 1.0]),
        None,
        12.0,
    );
    let k_damaged = Wgpu2DRenderer::hash_2d_items_prefix(
        &frame,
        first_idx,
        200,
        150,
        wgpu::TextureFormat::Bgra8UnormSrgb,
        200.0,
        150.0,
        Some([0.0, 0.0, 0.0, 1.0]),
        Some(Rect::new(24.0, 24.0, 12.0, 12.0)),
        12.0,
    );
    assert_eq!(k_none, k_damaged);
}

#[test]
fn gpu_linear_and_radial_gradients_render_non_blank_pixels() {
    use strata_style::types::ColorStop;

    let instance = wgpu::Instance::default();
    let Ok((_adapter, device, queue)) = crate::gpu_wgpu::request_working_adapter_and_device(
        &instance,
        None,
        "strata_render_gradient_test_device",
    ) else {
        eprintln!("Skipping GPU gradient test: no wgpu adapter available");
        return;
    };
    let mut renderer = Wgpu2DRenderer::from_device(
        Arc::new(device),
        Arc::new(queue),
        wgpu::TextureFormat::Rgba8Unorm,
    );
    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawLinearGradient {
        bounds: Rect::new(0.0, 0.0, 64.0, 32.0),
        angle_deg: 90.0,
        stops: vec![
            ColorStop { color: Color::rgb(255, 0, 0), position: Some(0.0) },
            ColorStop { color: Color::rgb(0, 0, 255), position: Some(1.0) },
        ],
        border_radius: BorderRadius::all(0.0),
    });
    dl.push(DrawCommand::DrawRadialGradient {
        bounds: Rect::new(0.0, 32.0, 64.0, 32.0),
        center: (0.5, 0.5),
        stops: vec![
            ColorStop { color: Color::rgb(0, 255, 0), position: Some(0.0) },
            ColorStop { color: Color::rgb(0, 0, 0), position: Some(1.0) },
        ],
        border_radius: BorderRadius::all(0.0),
    });
    let mut collector = crate::gpu_pipeline::UnifiedGpuCollector::new(64.0, 64.0);
    let (_, px) = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl,
            64,
            64,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("gpu gradient offscreen render");
    let lin_l = (16 * 64 + 4) * 4;
    let lin_r = (16 * 64 + 60) * 4;
    let rad_c = (48 * 64 + 32) * 4;
    let rad_e = (48 * 64 + 2) * 4;
    assert!(px[lin_l] > 180 && px[lin_l + 2] < 80, "linear left should be red: {:?}", &px[lin_l..lin_l + 4]);
    assert!(px[lin_r + 2] > 180 && px[lin_r] < 80, "linear right should be blue: {:?}", &px[lin_r..lin_r + 4]);
    assert!(px[rad_c + 1] > 180, "radial center should be green: {:?}", &px[rad_c..rad_c + 4]);
    assert!(px[rad_e + 1] < 60, "radial edge should be dark: {:?}", &px[rad_e..rad_e + 4]);
}
