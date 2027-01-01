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

fn encode_test_png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(w, h);
    for px in img.pixels_mut() {
        *px = image::Rgba(rgba);
    }
    let mut buf = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .expect("encode test PNG");
    buf
}

fn encode_test_jpeg(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut img = image::RgbImage::new(w, h);
    for px in img.pixels_mut() {
        *px = image::Rgb(rgb);
    }
    let mut buf = Vec::new();
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Jpeg)
        .expect("encode test JPEG");
    buf
}

fn encode_test_webp(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(w, h);
    for px in img.pixels_mut() {
        *px = image::Rgba(rgba);
    }
    let mut buf = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::WebP)
        .expect("encode test WebP");
    buf
}

#[test]
fn decode_image_dimensions_and_rgba8_support_png_jpeg_and_webp() {
    let png = encode_test_png(8, 4, [240, 20, 30, 255]);
    let jpeg = encode_test_jpeg(8, 4, [20, 230, 30]);
    let webp = encode_test_webp(4, 4, [20, 40, 240, 255]);

    assert_eq!(crate::decode_image_dimensions(&png), Some((8, 4)));
    assert_eq!(crate::decode_image_dimensions(&jpeg), Some((8, 4)));
    assert_eq!(crate::decode_image_dimensions(&webp), Some((4, 4)));

    let (pw, ph, p_rgba) = crate::decode_image_to_rgba8(&png, 8, 4).expect("decode png");
    assert_eq!((pw, ph), (8, 4));
    assert_eq!(&p_rgba[0..4], &[240, 20, 30, 255]);

    let (jw, jh, j_rgba) = crate::decode_image_to_rgba8(&jpeg, 8, 4).expect("decode jpeg");
    assert_eq!((jw, jh), (8, 4));
    assert!(j_rgba[1] > 200 && j_rgba[0] < 50 && j_rgba[2] < 50 && j_rgba[3] == 255);

    let (ww, wh, w_rgba) = crate::decode_image_to_rgba8(&webp, 4, 4).expect("decode webp");
    assert_eq!((ww, wh), (4, 4));
    assert_eq!(&w_rgba[0..4], &[20, 40, 240, 255]);

    // Garbage bytes return None (use a length that does not match raw 2x2 RGB8/RGBA8).
    assert_eq!(crate::decode_image_dimensions(b"not-an-image"), None);
    assert_eq!(crate::decode_image_to_rgba8(b"not-an-image", 3, 3), None);
}

#[test]
fn gpu_draw_image_renders_png_jpeg_webp_with_object_fit_and_clipping() {
    use strata_layout::ImageResource;
    use strata_style::types::ObjectFit;

    let instance = wgpu::Instance::default();
    let Ok((_adapter, device, queue)) = crate::gpu_wgpu::request_working_adapter_and_device(
        &instance,
        None,
        "strata_render_image_test_device",
    ) else {
        eprintln!("Skipping GPU DrawImage test: no wgpu adapter available");
        return;
    };

    let mut renderer = Wgpu2DRenderer::from_device(
        Arc::new(device),
        Arc::new(queue),
        wgpu::TextureFormat::Rgba8Unorm,
    );

    let png_bytes = encode_test_png(8, 4, [240, 16, 16, 255]);
    let jpeg_bytes = encode_test_jpeg(8, 4, [16, 235, 24]);
    let webp_bytes = encode_test_webp(4, 4, [24, 32, 245, 255]);

    let mut dl = DisplayList::new();
    // 1. PNG 8x4 inside 40x40 with ObjectFit::Contain -> occupies y in [10..30], letterboxed top/bottom.
    dl.push(DrawCommand::DrawImage {
        bounds: Rect::new(0.0, 0.0, 40.0, 40.0),
        image: ImageResource {
            data: Arc::new(png_bytes),
            width: 8,
            height: 4,
        },
        object_fit: ObjectFit::Contain,
    });
    // 2. JPEG 8x4 inside 20x40 at x=[50..70] with ObjectFit::Cover -> scaled to 80x40, clipped to [50..70].
    dl.push(DrawCommand::DrawImage {
        bounds: Rect::new(50.0, 0.0, 20.0, 40.0),
        image: ImageResource {
            data: Arc::new(jpeg_bytes),
            width: 8,
            height: 4,
        },
        object_fit: ObjectFit::Cover,
    });
    // 3. WebP 4x4 inside 32x32 at x=[80..112], y=[4..36] with ObjectFit::Fill.
    dl.push(DrawCommand::DrawImage {
        bounds: Rect::new(80.0, 4.0, 32.0, 32.0),
        image: ImageResource {
            data: Arc::new(webp_bytes),
            width: 4,
            height: 4,
        },
        object_fit: ObjectFit::Fill,
    });

    let width = 128u32;
    let height = 40u32;
    let mut collector = crate::gpu_pipeline::UnifiedGpuCollector::new(width as f32, height as f32);
    let (_, px) = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl,
            width,
            height,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("gpu DrawImage offscreen render");

    let at = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };

    // PNG contain: center is red, top/bottom letterbox bars remain black background.
    let png_center = at(20, 20);
    assert!(
        png_center[0] > 200 && png_center[1] < 40 && png_center[2] < 40,
        "PNG contain center should be red, got {png_center:?}"
    );
    let png_top_bar = at(20, 2);
    let png_bot_bar = at(20, 37);
    assert!(
        png_top_bar[0] < 10 && png_top_bar[1] < 10 && png_top_bar[2] < 10,
        "PNG contain top letterbox should remain background, got {png_top_bar:?}"
    );
    assert!(
        png_bot_bar[0] < 10 && png_bot_bar[1] < 10 && png_bot_bar[2] < 10,
        "PNG contain bottom letterbox should remain background, got {png_bot_bar:?}"
    );

    // JPEG cover: inside container is green; outside left/right must be clipped to background.
    let jpeg_center = at(60, 20);
    assert!(
        jpeg_center[1] > 190 && jpeg_center[0] < 60 && jpeg_center[2] < 60,
        "JPEG cover center should be green, got {jpeg_center:?}"
    );
    let jpeg_left_outside = at(46, 20);
    let jpeg_right_outside = at(74, 20);
    assert!(
        jpeg_left_outside[1] < 10 && jpeg_left_outside[0] < 10 && jpeg_left_outside[2] < 10,
        "JPEG cover must clip left overflow, got {jpeg_left_outside:?}"
    );
    assert!(
        jpeg_right_outside[1] < 10 && jpeg_right_outside[0] < 10 && jpeg_right_outside[2] < 10,
        "JPEG cover must clip right overflow, got {jpeg_right_outside:?}"
    );

    // WebP fill: center is blue; outside right remains background.
    let webp_center = at(96, 20);
    assert!(
        webp_center[2] > 200 && webp_center[0] < 50 && webp_center[1] < 60,
        "WebP fill center should be blue, got {webp_center:?}"
    );
    let webp_outside = at(116, 20);
    assert!(
        webp_outside[2] < 10 && webp_outside[0] < 10 && webp_outside[1] < 10,
        "WebP fill outside rect should remain background, got {webp_outside:?}"
    );
}
