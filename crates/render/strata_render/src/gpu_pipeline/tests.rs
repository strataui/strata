use super::*;
use crate::compositor::{DisplayList, DrawCommand};
use strata_layout::Rect;
use strata_primitives::geom::EdgeInsets;
use strata_style::types::{BorderRadius, Color};

#[test]
fn test_gpu_quad_memory_layout() {
    assert_eq!(GpuQuadInstance::BYTE_SIZE, 96);
    assert_eq!(GpuUniforms::BYTE_SIZE, 16);
    assert_eq!(QUAD_VERTICES.len(), 6);

    let quad = GpuQuadInstance::from_rect(
        Rect::new(10.0, 20.0, 100.0, 50.0),
        Color::rgb(255, 0, 0),
        Rect::new(0.0, 0.0, 1920.0, 1080.0),
    );

    let bytes = quad.as_bytes();
    assert_eq!(bytes.len(), 96);

    // Verify bounds at byte offset 0: 10.0, 20.0, 100.0, 50.0
    let b0 = f32::from_ne_bytes(bytes[0..4].try_into().unwrap());
    let b1 = f32::from_ne_bytes(bytes[4..8].try_into().unwrap());
    let b2 = f32::from_ne_bytes(bytes[8..12].try_into().unwrap());
    let b3 = f32::from_ne_bytes(bytes[12..16].try_into().unwrap());
    assert_eq!(b0, 10.0);
    assert_eq!(b1, 20.0);
    assert_eq!(b2, 100.0);
    assert_eq!(b3, 50.0);
}

#[test]
fn test_gpu_batch_compilation_and_scissoring() {
    let mut dl = DisplayList::new();

    // 1. Root background (1920x1080)
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(0.0, 0.0, 1920.0, 1080.0),
        color: Color::rgb(10, 10, 15),
    });

    // 2. Button in top-left (20, 20, 120, 36)
    dl.push(DrawCommand::DrawRoundedRect {
        bounds: Rect::new(20.0, 20.0, 120.0, 36.0),
        color: Color::rgb(59, 130, 246),
        border_radius: BorderRadius::all(6.0),
        border_width: EdgeInsets::ZERO,
        border_color: None,
    });

    // 3. Card in bottom-right (1500, 800, 300, 200)
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(1500.0, 800.0, 300.0, 200.0),
        color: Color::rgb(30, 41, 59),
    });

    // Full compilation
    let full_batch = GpuBatch::from_display_list(&dl, 1920.0, 1080.0);
    assert_eq!(full_batch.len(), 3);
    assert_eq!(full_batch.as_bytes().len(), 3 * 96);

    // Damaged compilation targeting only the button in top-left
    let damage = Rect::new(10.0, 10.0, 140.0, 60.0);
    let damaged_batch = GpuBatch::from_display_list_damaged(&dl, Some(damage), 1920.0, 1080.0);

    // Background (intersects damage) and Button (intersects damage) are included.
    // Card (at 1500, 800) does not intersect damage and is skipped!
    assert_eq!(damaged_batch.len(), 2);
}

#[test]
fn test_presentation_pipeline_compilation() {
    let mut pipeline = GpuPresentationPipeline::new(1920.0, 1080.0);

    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(50.0, 50.0, 200.0, 100.0),
        color: Color::rgb(255, 255, 255),
    });

    let count = pipeline.compile_frame(&dl, None);
    assert_eq!(count, 1);
    assert_eq!(pipeline.compiled_frames, 1);
    assert_eq!(pipeline.instance_bytes().len(), 96);
    assert_eq!(pipeline.uniform_bytes().len(), 16);
}

#[test]
fn test_gpu_path_batch_and_pipeline() {
    let mut path_pipeline = GpuPathPipeline::new(1920.0, 1080.0);

    let mut dl = DisplayList::new();
    // Add DrawGpuPath
    let path = strata_gpu_path::PathBuilder::from_svg("M 0 0 L 100 100 Q 150 50 200 0 Z")
        .with_fill(strata_gpu_path::FillRule::NonZero);

    dl.push(DrawCommand::DrawGpuPath {
        bounds: Rect::new(0.0, 0.0, 200.0, 100.0),
        path,
        stroke: Some(strata_gpu_path::StrokeOptions::new(2.0)),
        fill_color: Some(Color::rgb(16, 185, 129)),
        stroke_color: Some(Color::rgb(5, 150, 105)),
        transform: None,
    });

    // Add DrawSvgPath
    dl.push(DrawCommand::DrawSvgPath {
        bounds: Rect::new(300.0, 300.0, 50.0, 50.0),
        path_data: "M 0 0 L 50 50 Z".to_string(),
        stroke_color: Some(Color::rgb(255, 255, 255)),
        fill_color: None,
        fill_gradient: None,
        stroke_gradient: None,
        stroke_width: 1.5,
        stroke_linecap: strata_layout::StrokeLineCap::Round,
        stroke_linejoin: strata_layout::StrokeLineJoin::Round,
        stroke_dasharray: Vec::new(),
        fill_rule: strata_layout::FillRule::NonZero,
        view_box: (50.0, 50.0),
    });

    let seg_count = path_pipeline.compile_frame(&dl, None);
    assert!(
        seg_count >= 4,
        "Should emit multiple quadratic segments for path + svg"
    );
    assert_eq!(path_pipeline.compiled_frames, 1);
    assert_eq!(path_pipeline.segment_bytes().len(), seg_count * 64);
    assert_eq!(path_pipeline.uniform_bytes().len(), 16);

    // Test damage scissoring: scissoring away the second path
    let damage = Rect::new(0.0, 0.0, 220.0, 120.0);
    let damaged_count = path_pipeline.compile_frame(&dl, Some(damage));
    assert!(
        damaged_count < seg_count,
        "Damaged compilation should skip path outside damage rect"
    );
}

#[test]
fn test_gpu_batch_dashed_stroke_rect() {
    let mut ctx = crate::canvas2d::Canvas2DContext::new(200.0, 200.0);
    ctx.set_stroke_style(Color::rgb(255, 255, 255));
    ctx.set_line_width(2.0);
    ctx.save();
    ctx.set_line_dash(&[10.0, 10.0]);
    // 100x40 perimeter = 280 -> should emit multiple dash quads
    ctx.stroke_rect(10.0, 10.0, 100.0, 40.0);
    ctx.restore();
    // After restore, dash is cleared -> single solid bordered StrokeRect quad
    ctx.stroke_rect(10.0, 70.0, 100.0, 40.0);

    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawCanvas2D {
        bounds: Rect::new(0.0, 0.0, 200.0, 200.0),
        commands: ctx.commands().to_vec(),
    });

    let batch = GpuBatch::from_display_list(&dl, 200.0, 200.0);
    // Perimeter 280 with 10 on / 10 off produces 14 dash instances, plus 1 solid instance after restore = 15
    assert_eq!(batch.instances.len(), 15);
    // Solid last instance carries non-zero border_width
    let last = batch.instances.last().unwrap();
    assert!(last.border_width[0] > 1.5);
    // Dash instances are solid fill rects with border_width == 0
    assert_eq!(batch.instances[0].border_width, [0.0; 4]);
}

#[test]
fn test_gpu_path_pipeline_set_line_cap_and_set_line_join() {
    let build_corner = |cap: crate::canvas2d::CanvasLineCap,
                        join: crate::canvas2d::CanvasLineJoin| {
        let mut ctx = crate::canvas2d::Canvas2DContext::new(200.0, 200.0);
        ctx.set_stroke_style(Color::rgb(0, 255, 128));
        ctx.set_line_width(10.0);
        ctx.save();
        ctx.set_line_cap(cap);
        ctx.set_line_join(join);
        ctx.begin_path();
        ctx.move_to(10.0, 30.0);
        ctx.line_to(50.0, 30.0);
        ctx.line_to(50.0, 70.0);
        ctx.stroke();
        ctx.restore();
        // After restore, caps/joins revert to Butt / Miter
        ctx.begin_path();
        ctx.move_to(10.0, 100.0);
        ctx.line_to(80.0, 100.0);
        ctx.stroke();

        let mut dl = DisplayList::new();
        dl.push(DrawCommand::DrawCanvas2D {
            bounds: Rect::new(0.0, 0.0, 200.0, 200.0),
            commands: ctx.commands().to_vec(),
        });
        let mut pipe = GpuPathPipeline::new(200.0, 200.0);
        pipe.compile_frame(&dl, None);
        pipe.batch.segments
    };

    let segs_butt_miter = build_corner(
        crate::canvas2d::CanvasLineCap::Butt,
        crate::canvas2d::CanvasLineJoin::Miter,
    );
    let segs_round_bevel = build_corner(
        crate::canvas2d::CanvasLineCap::Round,
        crate::canvas2d::CanvasLineJoin::Bevel,
    );
    let segs_square_round = build_corner(
        crate::canvas2d::CanvasLineCap::Square,
        crate::canvas2d::CanvasLineJoin::Round,
    );

    // Butt vs Round vs Square open cap flags on first segment of the polyline
    assert_eq!(
        segs_butt_miter[0].flags & strata_gpu_path::FLAG_CAP_ROUND,
        0
    );
    assert_eq!(
        segs_butt_miter[0].flags & strata_gpu_path::FLAG_CAP_SQUARE,
        0
    );
    assert_ne!(
        segs_butt_miter[0].flags & strata_gpu_path::FLAG_START_OPEN,
        0
    );

    assert_ne!(
        segs_round_bevel[0].flags & strata_gpu_path::FLAG_CAP_ROUND,
        0
    );
    assert_ne!(
        segs_round_bevel[0].flags & strata_gpu_path::FLAG_JOIN_BEVEL,
        0
    );
    assert_ne!(
        segs_square_round[0].flags & strata_gpu_path::FLAG_CAP_SQUARE,
        0
    );
    assert_ne!(
        segs_square_round[0].flags & strata_gpu_path::FLAG_JOIN_ROUND,
        0
    );

    // Miter emits 2 FLAG_TRIANGLE corner wedges reaching apex (55, 25); Bevel emits 1 triangle; Round emits 1 disk
    let miter_tris: Vec<_> = segs_butt_miter
        .iter()
        .filter(|s| (s.flags & strata_gpu_path::FLAG_TRIANGLE) != 0)
        .collect();
    assert_eq!(miter_tris.len(), 2);
    assert!(miter_tris
        .iter()
        .any(|s| s.p2 == [55.0, 25.0] || s.p1 == [55.0, 25.0]));

    let bevel_tris: Vec<_> = segs_round_bevel
        .iter()
        .filter(|s| (s.flags & strata_gpu_path::FLAG_TRIANGLE) != 0)
        .collect();
    assert_eq!(bevel_tris.len(), 1);
    assert_ne!(bevel_tris[0].flags & strata_gpu_path::FLAG_JOIN_BEVEL, 0);

    let round_joins: Vec<_> = segs_square_round
        .iter()
        .filter(|s| s.p0 == [50.0, 30.0] && s.p2 == [50.0, 30.0])
        .collect();
    assert_eq!(round_joins.len(), 1);
    assert_ne!(round_joins[0].flags & strata_gpu_path::FLAG_CAP_ROUND, 0);

    // Restored final line segment must revert to Butt (no Round/Square cap flags)
    let last_line_round_ctx = segs_round_bevel.last().unwrap();
    assert_eq!(
        last_line_round_ctx.flags & strata_gpu_path::FLAG_CAP_ROUND,
        0
    );
    assert_eq!(
        last_line_round_ctx.flags & strata_gpu_path::FLAG_CAP_SQUARE,
        0
    );
}

#[test]
fn test_gpu_non_rectangular_clip_path_parity_for_quads_and_paths() {
    // 1. Diagonal triangle clip (0,0) -> (100,0) -> (0,100)
    // AABB is [0,0,100,100], yet any rect with x+y > 100 lies outside the diagonal clip!
    let mut ctx = crate::canvas2d::Canvas2DContext::new(200.0, 200.0);
    ctx.save();
    ctx.begin_path();
    ctx.move_to(0.0, 0.0);
    ctx.line_to(100.0, 0.0);
    ctx.line_to(0.0, 100.0);
    ctx.close_path();
    ctx.clip();

    // Inside AABB [0..100, 0..100], strictly OUTSIDE diagonal triangle -> must be culled!
    ctx.set_fill_style(Color::rgb(255, 0, 0));
    ctx.fill_rect(60.0, 60.0, 30.0, 30.0);

    // Strictly INSIDE diagonal triangle ((5..25) -> max x+y = 50 < 100) -> no stencil mask needed
    ctx.set_fill_style(Color::rgb(0, 255, 0));
    ctx.fill_rect(5.0, 5.0, 20.0, 20.0);

    // Crosses diagonal boundary -> requires triangulated stencil mask
    ctx.set_fill_style(Color::rgb(0, 0, 255));
    ctx.fill_rect(0.0, 0.0, 100.0, 100.0);

    // Line strictly outside triangle -> culled by GpuPathBatch too
    ctx.set_stroke_style(Color::rgb(255, 255, 0));
    ctx.set_line_width(2.0);
    ctx.begin_path();
    ctx.move_to(65.0, 65.0);
    ctx.line_to(90.0, 90.0);
    ctx.stroke();

    // Line inside/crossing triangle -> emitted with clip mask on partial span
    ctx.begin_path();
    ctx.move_to(10.0, 10.0);
    ctx.line_to(80.0, 80.0);
    ctx.stroke();
    ctx.restore();

    // Rectangular clip must NOT allocate stencil masks
    ctx.save();
    ctx.begin_path();
    ctx.rect(110.0, 10.0, 50.0, 50.0);
    ctx.clip();
    ctx.fill_rect(115.0, 15.0, 20.0, 20.0);
    ctx.restore();

    // Circular aperture clip
    ctx.save();
    ctx.begin_path();
    ctx.arc(150.0, 150.0, 30.0, 0.0, std::f32::consts::TAU, false);
    ctx.clip();
    // Corner of circle's AABB [120..180, 120..180] outside radius 30: dist from (150,150) to (122..126) is > 33!
    ctx.fill_rect(121.0, 121.0, 4.0, 4.0);
    // Crossing circle center
    ctx.fill_rect(120.0, 120.0, 60.0, 60.0);
    ctx.restore();

    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawCanvas2D {
        bounds: Rect::new(0.0, 0.0, 200.0, 200.0),
        commands: ctx.commands().to_vec(),
    });

    let batch = GpuBatch::from_display_list(&dl, 200.0, 200.0);
    assert!(batch.has_stencil_clips());
    // Red (60,60) and corner-outside-circle (121,121) were culled -> 4 quads remain!
    assert_eq!(batch.instances.len(), 4);
    // Green (5,5) is strictly inside triangle -> no stencil mask
    assert!(batch.clip_mask_for_instance(0).is_none());
    // Blue (0,0,100,100) crosses diagonal -> stencil mask has vertices and accurate point test
    let diag_mask = batch
        .clip_mask_for_instance(1)
        .expect("crossing quad should have diagonal stencil clip mask");
    assert!(diag_mask.total_stencil_vertices() >= 3);
    assert_eq!(diag_mask.total_stencil_vertices() % 3, 0);
    assert!(diag_mask.contains_point(20.0, 20.0));
    assert!(!diag_mask.contains_point(75.0, 75.0));

    // Rect clip (instance 2) must be unmasked after restore()
    assert!(batch.clip_mask_for_instance(2).is_none());

    // Circular clip (instance 3)
    let circle_mask = batch
        .clip_mask_for_instance(3)
        .expect("circle aperture should bind stencil mask");
    assert!(circle_mask.contains_point(150.0, 150.0));
    assert!(!circle_mask.contains_point(122.0, 122.0));

    // GpuPathBatch also culls outside diagonal & circle clips and compiles stencil shader
    let mut collector = GpuBatchCollector::new(200.0, 200.0);
    let summary = collector.collect(&dl, None);
    assert!(collector.path_batch.has_stencil_clips());
    let mut dev = crate::gpu_context::GpuDevice::new(
        200,
        200,
        crate::swapchain::SwapchainFormat::Rgba8Unorm,
    );
    let dispatched = collector.dispatch(&mut dev, None).expect("dispatch");
    assert_eq!(dispatched.total_draw_calls, summary.total_draw_calls);
    assert!(GpuRenderPipeline::new_stencil_clip_pipeline(200.0, 200.0).is_ok());
}

#[test]
fn test_unified_gpu_collector_hardware_frame_ordering_and_stencil_masks() {
    let mut collector = UnifiedGpuCollector::new(240.0, 240.0);

    let mut canvas = crate::canvas2d::Canvas2DContext::new(240.0, 240.0);
    canvas.set_fill_style(Color::rgb(20, 40, 80));
    canvas.fill_rect(0.0, 0.0, 240.0, 240.0);
    canvas.save();
    canvas.set_stroke_style(Color::rgb(255, 200, 0));
    canvas.set_line_width(6.0);
    canvas.set_line_cap(crate::canvas2d::CanvasLineCap::Round);
    canvas.set_line_join(crate::canvas2d::CanvasLineJoin::Bevel);
    canvas.begin_path();
    canvas.move_to(20.0, 40.0);
    canvas.line_to(100.0, 40.0);
    canvas.line_to(100.0, 120.0);
    canvas.stroke();
    canvas.restore();
    canvas.set_fill_style(Color::rgb(12, 12, 16));
    canvas.fill_rect(60.0, 30.0, 60.0, 24.0);
    canvas.set_fill_style(Color::WHITE);
    canvas.fill_text("A", 70.0, 46.0);

    let scene = crate::scene3d::Scene3D::new();
    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(0.0, 0.0, 240.0, 240.0),
        color: Color::rgb(10, 12, 18),
    });
    dl.push(DrawCommand::DrawViewport3D {
        bounds: Rect::new(120.0, 20.0, 100.0, 100.0),
        scene: std::sync::Arc::new(scene),
    });
    dl.push(DrawCommand::DrawCanvas2D {
        bounds: Rect::new(0.0, 0.0, 240.0, 240.0),
        commands: canvas.commands().to_vec(),
    });

    let frame = collector.collect_hardware_frame(&dl, None);
    // Order: bg DrawRect (Quads) -> Viewport3D -> FillRect (Quads) -> Path stroke (Paths) -> badge FillRect (Quads) -> FillText (Text)
    assert!(frame.items.len() >= 6);
    assert!(matches!(
        frame.items[0],
        HardwareRenderItem::Batch(HardwareDrawOp {
            kind: HardwareDrawOpKind::Quads,
            ..
        })
    ));
    assert!(matches!(
        frame.items[1],
        HardwareRenderItem::Viewport3D { .. }
    ));
    // Capped path stroke is preserved strictly between FillRect #1 and badge FillRect #2!
    let path_pos = frame
        .items
        .iter()
        .position(|it| {
            matches!(
                it,
                HardwareRenderItem::Batch(HardwareDrawOp {
                    kind: HardwareDrawOpKind::Paths,
                    ..
                })
            )
        })
        .expect("path stroke op");
    let text_pos = frame
        .items
        .iter()
        .position(|it| {
            matches!(
                it,
                HardwareRenderItem::Batch(HardwareDrawOp {
                    kind: HardwareDrawOpKind::Text,
                    ..
                })
            )
        })
        .expect("slug text op");
    assert!(path_pos < text_pos);
    // Canvas FillRect must NOT emit duplicate segments in paths batch
    assert!(!frame.paths.segments.is_empty());
    assert_eq!(
        frame.quads.len(),
        3,
        "bg rect + canvas FillRect + badge FillRect"
    );
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_wgpu_2d_renderer_stencil_clip_dashed_stroke_caps_joins_and_slug_pixels() {
    let instance = wgpu::Instance::default();
    let Ok((_adapter, device, queue)) = crate::gpu_wgpu::request_working_adapter_and_device(
        &instance,
        None,
        "strata_render_2d_test_device",
    ) else {
        return;
    };

    let mut renderer = Wgpu2DRenderer::from_device(
        std::sync::Arc::new(device),
        std::sync::Arc::new(queue),
        wgpu::TextureFormat::Rgba8Unorm,
    );
    let mut collector = UnifiedGpuCollector::new(240.0, 240.0);

    let mut ctx = crate::canvas2d::Canvas2DContext::new(240.0, 240.0);
    // 1. Diagonal triangle clip (0,0)-(100,0)-(0,100) + crossing blue FillRect
    ctx.save();
    ctx.begin_path();
    ctx.move_to(0.0, 0.0);
    ctx.line_to(100.0, 0.0);
    ctx.line_to(0.0, 100.0);
    ctx.close_path();
    ctx.clip();
    ctx.set_fill_style(Color::rgb(0, 120, 255));
    ctx.fill_rect(0.0, 0.0, 100.0, 100.0);
    ctx.restore();

    // 2. Circular clip aperture at (170, 55), radius 30 + full AABB green FillRect
    ctx.save();
    ctx.begin_path();
    ctx.arc(170.0, 55.0, 30.0, 0.0, std::f32::consts::TAU, false);
    ctx.clip();
    ctx.set_fill_style(Color::rgb(0, 220, 80));
    ctx.fill_rect(140.0, 25.0, 60.0, 60.0);
    ctx.restore();

    // 3. Dashed StrokeRect [12, 12] from x=20..120 at y=140, width=4 (dash on [20..32], gap on [36..42])
    ctx.save();
    ctx.set_stroke_style(Color::rgb(255, 60, 60));
    ctx.set_line_width(4.0);
    ctx.set_line_dash(&[12.0, 12.0]);
    ctx.stroke_rect(20.0, 140.0, 100.0, 30.0);
    ctx.restore();

    // 4. Straight horizontal+vertical stroke with Round cap + Miter join
    ctx.save();
    ctx.set_stroke_style(Color::rgb(255, 220, 0));
    ctx.set_line_width(10.0);
    ctx.set_line_cap(crate::canvas2d::CanvasLineCap::Round);
    ctx.set_line_join(crate::canvas2d::CanvasLineJoin::Miter);
    ctx.begin_path();
    ctx.move_to(150.0, 150.0);
    ctx.line_to(200.0, 150.0);
    ctx.line_to(200.0, 200.0);
    ctx.stroke();
    ctx.restore();

    // 5. Slug glyph "H" rendered in bright cyan
    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawCanvas2D {
        bounds: Rect::new(0.0, 0.0, 240.0, 240.0),
        commands: ctx.commands().to_vec(),
    });
    dl.push(DrawCommand::DrawText {
        origin: (20.0, 195.0),
        bounds_width: None,
        bounds_height: None,
        text_align: strata_style::TextAlign::Left,
        text: "H".to_string(),
        font_size: 24.0,
        line_height: 1.2,
        font_weight: strata_style::FontWeight::Bold,
        color: Color::rgb(0, 240, 240),
        is_monospace: false,
        font_family: strata_primitives::atom::AtomId::NULL,
    });

    let (summary, pixels) = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl,
            240,
            240,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("wgpu 2D offscreen render");
    assert!(summary.quad_instances >= 10);
    assert!(summary.path_segments > 0);
    assert!(summary.slug_glyphs > 0);

    let px = |x: usize, y: usize| -> [u8; 4] {
        let idx = (y * 240 + x) * 4;
        [
            pixels[idx],
            pixels[idx + 1],
            pixels[idx + 2],
            pixels[idx + 3],
        ]
    };

    // Diagonal triangle clip: (20,20) inside (blue), (75,75) inside AABB but outside diagonal (black!)
    let diag_in = px(20, 20);
    assert!(
        diag_in[2] > 200 && diag_in[0] < 20,
        "inside diagonal clip should be blue: {:?}",
        diag_in
    );
    let diag_out = px(75, 75);
    assert_eq!(
        diag_out,
        [0, 0, 0, 255],
        "outside diagonal clip must remain cleared background via stencil"
    );

    // Circular clip: (170,55) inside (green), (143,28) in circle AABB corner outside radius 30 (black!)
    let circ_in = px(170, 55);
    assert!(
        circ_in[1] > 180 && circ_in[0] < 20,
        "inside circular clip should be green: {:?}",
        circ_in
    );
    let circ_corner = px(143, 28);
    assert_eq!(
        circ_corner,
        [0, 0, 0, 255],
        "outside circular clip must remain black via stencil"
    );

    // Dashed StrokeRect: dash on [20..32] at (25, 140) is red; gap [32..44] at (38, 140) is black
    let dash_on = px(25, 140);
    assert!(
        dash_on[0] > 200 && dash_on[1] < 80,
        "dash segment should be red: {:?}",
        dash_on
    );
    assert_eq!(px(38, 140), [0, 0, 0, 255], "dash gap must stay background");

    // Round cap + Miter join stroke: midpoint (175, 150) & miter apex (203, 147) & round cap tail (147, 150)
    assert!(
        px(175, 150)[0] > 200 && px(175, 150)[1] > 180,
        "straight segment midpoint must be filled"
    );
    assert!(
        px(147, 150)[0] > 150,
        "Round cap extends past x=150: {:?}",
        px(147, 150)
    );
    assert!(
        px(203, 147)[0] > 150,
        "Miter outer corner reaches outside corner apex: {:?}",
        px(203, 147)
    );

    // Slug glyph "H" should light up at least one cyan pixel inside [20..44, 195..220]
    let mut lit_glyph = false;
    for y in 195..220 {
        for x in 20..44 {
            let p = px(x, y);
            if p[1] > 150 && p[2] > 150 {
                lit_glyph = true;
                break;
            }
        }
    }
    assert!(
        lit_glyph,
        "Slug font shader should rasterize visible glyph pixels"
    );
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_wgpu_2d_backdrop_filter_blur_vibrancy_and_rounded_clip() {
    use strata_style::effects::{BackdropFilter, FilterOp};
    use strata_style::types::BorderRadius;

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let Some(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
    else {
        return;
    };
    let Ok((device, queue)) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
    else {
        return;
    };

    let mut renderer = Wgpu2DRenderer::from_device(
        std::sync::Arc::new(device),
        std::sync::Arc::new(queue),
        wgpu::TextureFormat::Rgba8Unorm,
    );
    let mut collector = UnifiedGpuCollector::new(200.0, 160.0);

    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(0.0, 0.0, 100.0, 160.0),
        color: Color::rgb(40, 120, 100),
    });
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(100.0, 0.0, 100.0, 160.0),
        color: Color::WHITE,
    });
    dl.push(DrawCommand::PushBackdropFilter {
        bounds: Rect::new(40.0, 30.0, 120.0, 100.0),
        radius: BorderRadius::all(28.0),
        filter: BackdropFilter::new(vec![
            FilterOp::Blur(12.0),
            FilterOp::Saturate(1.8),
            FilterOp::Brightness(1.1),
            FilterOp::Contrast(1.05),
        ]),
    });
    dl.push(DrawCommand::PopBackdropFilter);

    let (_, rgba) = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl,
            200,
            160,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("GPU offscreen backdrop render must succeed");

    let px = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 200 + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    };

    // 1. Outside card (y = 10): razor-sharp teal/white split
    assert_eq!(px(98, 10), [40, 120, 100, 255]);
    assert_eq!(px(102, 10), [255, 255, 255, 255]);

    // 2. Rectangular corner outside 28px rounded arc at (42, 32): untouched teal (zero bleed)
    assert_eq!(
        px(42, 32),
        [40, 120, 100, 255],
        "GPU rounded corner exterior must not be blurred"
    );

    // 3. Inside card near split (x = 97 and x = 103, y = 80): blurred transition
    let l_in = px(97, 80);
    let r_in = px(103, 80);
    assert!(
        l_in[0] > 60 && l_in[0] < 220,
        "GPU left of split inside blurred card should blend across edge, got {:?}",
        l_in
    );
    assert!(
        r_in[0] > 90 && r_in[0] < 240,
        "GPU right of split inside blurred card should blend across edge, got {:?}",
        r_in
    );

    // 4. Inside teal half (x = 65, y = 80): vibrancy boosts green chroma
    let vib = px(65, 80);
    assert!(
        vib[1] > 135 && vib[1] > vib[0] + 70,
        "GPU vibrancy saturate(1.8)+brightness(1.1) must boost teal chroma, got {:?}",
        vib
    );
    assert_eq!(
        renderer.last_frame_submit_count(),
        1,
        "ExactPerPanel backdrop filter must execute in a single queue.submit()"
    );
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_wgpu_2d_shared_quarter_res_backdrop_blur_multi_panel_and_cache_lifecycle() {
    use crate::BackdropBlurMode;
    use strata_style::effects::{BackdropFilter, FilterOp};
    use strata_style::types::BorderRadius;

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let Some(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
    else {
        return;
    };
    let Ok((device, queue)) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
    else {
        return;
    };

    let mut renderer = Wgpu2DRenderer::from_device(
        std::sync::Arc::new(device),
        std::sync::Arc::new(queue),
        wgpu::TextureFormat::Rgba8Unorm,
    );
    renderer.set_backdrop_blur_mode(BackdropBlurMode::SharedQuarterRes);
    assert_eq!(
        renderer.backdrop_blur_mode(),
        BackdropBlurMode::SharedQuarterRes
    );

    let build_dl = |left_bg: Color, panel_accent: Color, w: f32, h: f32| -> DisplayList {
        let mut dl = DisplayList::new();
        // Underlying split 2D background
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 0.0, w * 0.5, h),
            color: left_bg,
        });
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(w * 0.5, 0.0, w * 0.5, h),
            color: Color::WHITE,
        });
        // 4 docked translucent panels with distinct border radii & vibrancy
        let panels = [
            (Rect::new(20.0, 20.0, 120.0, 60.0), 20.0, 14.0, 1.7, 1.08),
            (Rect::new(145.0, 20.0, 75.0, 60.0), 12.0, 12.0, 1.3, 1.0),
            (Rect::new(20.0, 90.0, 120.0, 60.0), 24.0, 16.0, 1.5, 1.05),
            (Rect::new(145.0, 90.0, 75.0, 60.0), 8.0, 10.0, 1.2, 1.0),
        ];
        for (bounds, r, blur_px, sat, bright) in panels {
            dl.push(DrawCommand::PushBackdropFilter {
                bounds,
                radius: BorderRadius::all(r),
                filter: BackdropFilter::new(vec![
                    FilterOp::Blur(blur_px),
                    FilterOp::Saturate(sat),
                    FilterOp::Brightness(bright),
                ]),
            });
            dl.push(DrawCommand::PopBackdropFilter);
            // Foreground panel chrome drawn after backdrop
            dl.push(DrawCommand::DrawRect {
                bounds: Rect::new(bounds.x + 4.0, bounds.y + 4.0, 10.0, 6.0),
                color: panel_accent,
            });
        }
        dl
    };

    let mut collector = UnifiedGpuCollector::new(240.0, 160.0);

    // Frame 1: cold cache -> miss (0, 1), single submit
    let dl1 = build_dl(Color::rgb(30, 120, 100), Color::rgb(220, 60, 60), 240.0, 160.0);
    let (_, rgba1) = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl1,
            240,
            160,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("frame 1 shared backdrop blur");
    assert_eq!(renderer.last_frame_submit_count(), 1);
    assert_eq!(renderer.backdrop_blur_cache_stats(), (0, 1));

    let px1 = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 240 + x) * 4;
        [rgba1[i], rgba1[i + 1], rgba1[i + 2], rgba1[i + 3]]
    };
    // Outside panels (y = 5): crisp split
    assert_eq!(px1(118, 5), [30, 120, 100, 255]);
    assert_eq!(px1(122, 5), [255, 255, 255, 255]);
    // Rounded corner exterior at (22, 22) outside 20px arc: untouched background
    assert_eq!(px1(22, 22), [30, 120, 100, 255]);
    // Inside first panel crossing x=120 split (x=118, y=50): blended across split
    let blended = px1(118, 50);
    assert!(
        blended[0] > 45 && blended[0] < 245,
        "SharedQuarterRes Dual-Kawase blur must blend across edge, got {:?}",
        blended
    );

    // Frame 2: only panel foreground chrome changes -> cache HIT (1, 1), single submit
    let dl2 = build_dl(Color::rgb(30, 120, 100), Color::rgb(60, 180, 240), 240.0, 160.0);
    let _ = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl2,
            240,
            160,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("frame 2 shared backdrop blur hit");
    assert_eq!(renderer.last_frame_submit_count(), 1);
    assert_eq!(renderer.backdrop_blur_cache_stats(), (1, 1));

    // Frame 3: underlying 2D background changes -> cache MISS (1, 2), single submit
    let dl3 = build_dl(Color::rgb(210, 40, 40), Color::rgb(60, 180, 240), 240.0, 160.0);
    let (_, rgba3) = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl3,
            240,
            160,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("frame 3 shared backdrop blur bg change");
    assert_eq!(renderer.last_frame_submit_count(), 1);
    assert_eq!(renderer.backdrop_blur_cache_stats(), (1, 2));
    let p3 = {
        let i = (50 * 240 + 60) * 4;
        [rgba3[i], rgba3[i + 1], rgba3[i + 2], rgba3[i + 3]]
    };
    assert!(
        p3[0] > 180 && p3[0] > p3[1] + 80,
        "Background change must refresh shared blur pyramid to warm red, got {:?}",
        p3
    );

    // Frame 4: resize -> cache MISS (1, 3), single submit
    let dl4 = build_dl(Color::rgb(210, 40, 40), Color::rgb(60, 180, 240), 256.0, 160.0);
    let _ = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl4,
            256,
            160,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("frame 4 shared backdrop blur resize");
    assert_eq!(renderer.last_frame_submit_count(), 1);
    assert_eq!(renderer.backdrop_blur_cache_stats(), (1, 3));

    // Frame 5: explicit invalidation -> cache MISS (1, 4), single submit
    renderer.invalidate_backdrop_blur_cache();
    let _ = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl4,
            256,
            160,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("frame 5 shared backdrop blur explicit invalidate");
    assert_eq!(renderer.last_frame_submit_count(), 1);
    assert_eq!(renderer.backdrop_blur_cache_stats(), (1, 4));
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_wgpu_2d_exact_per_panel_multi_panel_single_submit() {
    use crate::BackdropBlurMode;
    use strata_style::effects::{BackdropFilter, FilterOp};
    use strata_style::types::BorderRadius;

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let Some(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
    else {
        return;
    };
    let Ok((device, queue)) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
    else {
        return;
    };

    let mut renderer = Wgpu2DRenderer::from_device(
        std::sync::Arc::new(device),
        std::sync::Arc::new(queue),
        wgpu::TextureFormat::Rgba8Unorm,
    );
    assert_eq!(renderer.backdrop_blur_mode(), BackdropBlurMode::ExactPerPanel);

    let mut collector = UnifiedGpuCollector::new(200.0, 160.0);
    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(0.0, 0.0, 100.0, 160.0),
        color: Color::rgb(40, 120, 180),
    });
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(100.0, 0.0, 100.0, 160.0),
        color: Color::WHITE,
    });
    for i in 0..4 {
        let y = 10.0 + i as f32 * 36.0;
        dl.push(DrawCommand::PushBackdropFilter {
            bounds: Rect::new(20.0, y, 160.0, 28.0),
            radius: BorderRadius::all(8.0),
            filter: BackdropFilter::new(vec![
                FilterOp::Blur(8.0 + i as f32 * 2.0),
                FilterOp::Saturate(1.4),
            ]),
        });
        dl.push(DrawCommand::PopBackdropFilter);
    }

    let _ = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl,
            200,
            160,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("multi-panel ExactPerPanel must succeed");
    assert_eq!(
        renderer.last_frame_submit_count(),
        1,
        "Multi-panel ExactPerPanel must record into 1 CommandEncoder and 1 queue.submit()"
    );
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_wgpu_2d_shared_quarter_res_color_only_panel_stays_sharp() {
    use crate::BackdropBlurMode;
    use strata_style::effects::{BackdropFilter, FilterOp};
    use strata_style::types::BorderRadius;

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let Some(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
    else {
        return;
    };
    let Ok((device, queue)) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
    else {
        return;
    };

    let mut renderer = Wgpu2DRenderer::from_device(
        std::sync::Arc::new(device),
        std::sync::Arc::new(queue),
        wgpu::TextureFormat::Rgba8Unorm,
    );
    renderer.set_backdrop_blur_mode(BackdropBlurMode::SharedQuarterRes);
    let mut collector = UnifiedGpuCollector::new(200.0, 120.0);

    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(0.0, 0.0, 100.0, 120.0),
        color: Color::rgb(40, 120, 100),
    });
    dl.push(DrawCommand::DrawRect {
        bounds: Rect::new(100.0, 0.0, 100.0, 120.0),
        color: Color::WHITE,
    });
    // Panel 1: blurred panel so shared pyramid is generated
    dl.push(DrawCommand::PushBackdropFilter {
        bounds: Rect::new(20.0, 10.0, 160.0, 40.0),
        radius: BorderRadius::all(6.0),
        filter: BackdropFilter::new(vec![FilterOp::Blur(12.0)]),
    });
    dl.push(DrawCommand::PopBackdropFilter);
    // Panel 2: color-only (blur == 0) panel straddling the x=100 split
    dl.push(DrawCommand::PushBackdropFilter {
        bounds: Rect::new(20.0, 65.0, 160.0, 45.0),
        radius: BorderRadius::all(0.0),
        filter: BackdropFilter::new(vec![FilterOp::Saturate(2.0)]),
    });
    dl.push(DrawCommand::PopBackdropFilter);

    let (_, rgba) = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl,
            200,
            120,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("color-only panel in SharedQuarterRes mode must succeed");

    let px = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 200 + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    };
    // Immediately left and right of x=100 inside color-only panel (y=85) must remain sharp
    let left = px(99, 85);
    let right = px(101, 85);
    assert!(
        left[0] < 40 && left[1] > 125,
        "Left of split inside color-only panel should stay saturated teal without blur bleed, got {:?}",
        left
    );
    assert_eq!(
        right,
        [255, 255, 255, 255],
        "Right of split inside color-only panel should remain crisp white"
    );
    assert_eq!(renderer.last_frame_submit_count(), 1);
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_wgpu_2d_slug_truetype_glyphs_render_crisp_non_tofu_shapes() {
    use crate::wgpu_2d::Wgpu2DRenderer;

    // Skip if no system TrueType font is installed in this environment
    let has_ttf = strata_layout::typography::opentype::lookup_font_for_style(
        strata_primitives::AtomId::FONT_SANS,
        strata_style::FontWeight::Normal,
        strata_style::FontStyle::Normal,
    )
    .map(|f| f.has_truetype_outlines())
    .unwrap_or(false);
    if !has_ttf {
        return;
    }

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let Some(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
    else {
        return;
    };
    let Ok((device, queue)) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
    else {
        return;
    };

    let mut renderer = Wgpu2DRenderer::from_device(
        std::sync::Arc::new(device),
        std::sync::Arc::new(queue),
        wgpu::TextureFormat::Rgba8Unorm,
    );
    let mut collector = UnifiedGpuCollector::new(240.0, 96.0);

    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawText {
        origin: (24.0, 16.0),
        bounds_width: None,
        bounds_height: None,
        text_align: strata_style::TextAlign::Left,
        text: "o e".to_string(),
        font_size: 64.0,
        line_height: 1.2,
        font_weight: strata_style::FontWeight::Normal,
        color: Color::WHITE,
        is_monospace: false,
        font_family: strata_primitives::AtomId::FONT_SANS,
    });

    let mut tp = GpuSlugTextPipeline::new();
    tp.compile_display_list(&dl, 240.0, 96.0, None);
    let (_, rgba) = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl,
            240,
            96,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("Slug TrueType offscreen render must succeed");

    let px = |x: usize, y: usize| -> u8 { rgba[(y * 240 + x) * 4] };

    // 1. Inspect the rendered 'o' glyph bounding box from the compiled Slug instance
    let o_inst = tp.buffer.instances[0];
    let o_cx = (o_inst.bounds[0] + o_inst.bounds[2] * 0.5) as usize;
    let o_cy = (o_inst.bounds[1] + o_inst.bounds[3] * 0.5) as usize;
    // 'o' must have a hollow center (black background)
    assert!(
        px(o_cx, o_cy) < 20,
        "Center of 'o' at ({o_cx},{o_cy}) must be hollow background, got {}",
        px(o_cx, o_cy)
    );
    // And bright ink along the top and bottom arcs of 'o'
    let o_top_lit = (o_inst.bounds[1] as usize..o_cy).any(|y| px(o_cx, y) > 200);
    let o_bot_lit = (o_cy..(o_inst.bounds[1] + o_inst.bounds[3]) as usize)
        .any(|y| px(o_cx, y) > 200);
    assert!(o_top_lit && o_bot_lit, "'o' must have bright top & bottom strokes");

    // 2. Inspect the rendered 'e' glyph (index 2, after space)
    let e_inst = tp.buffer.instances[2];
    let e_cx = (e_inst.bounds[0] + e_inst.bounds[2] * 0.5) as usize;
    let e_cy = (e_inst.bounds[1] + e_inst.bounds[3] * 0.5) as usize;
    // 'e' has a horizontal crossbar near its vertical center
    let e_mid_lit = ((e_cy.saturating_sub(4))..=(e_cy + 4)).any(|y| px(e_cx, y) > 200);
    assert!(
        e_mid_lit,
        "'e' must have a lit horizontal crossbar near center ({e_cx},{e_cy})"
    );

    // 3. Zero horizontal scanline streaks in left margin (x = 4) and right margin (x = 230)
    for y in 0..96 {
        assert_eq!(
            px(4, y),
            0,
            "Unexpected horizontal scanline streak at left margin (4, {y})"
        );
        assert_eq!(
            px(230, y),
            0,
            "Unexpected horizontal scanline streak at right margin (230, {y})"
        );
    }
}

#[cfg(feature = "wgpu-backend")]
#[test]
fn test_wgpu_2d_per_side_border_widths_only_draw_requested_sides() {
    use crate::wgpu_2d::Wgpu2DRenderer;

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let Some(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
    else {
        return;
    };
    let Ok((device, queue)) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
    else {
        return;
    };

    let mut renderer = Wgpu2DRenderer::from_device(
        std::sync::Arc::new(device),
        std::sync::Arc::new(queue),
        wgpu::TextureFormat::Rgba8Unorm,
    );
    let mut collector = UnifiedGpuCollector::new(200.0, 120.0);

    let mut dl = DisplayList::new();
    // Box 1: border-bottom only (2px red) at (10, 10, 60, 40)
    dl.push(DrawCommand::DrawBorder {
        bounds: Rect::new(10.0, 10.0, 60.0, 40.0),
        widths: EdgeInsets::new(0.0, 0.0, 2.0, 0.0),
        color: Color::rgb(255, 0, 0),
        border_radius: BorderRadius::ZERO,
        style: strata_style::types::BorderStyle::Solid,
    });
    // Box 2: border-left only (3px green) at (90, 10, 60, 40)
    dl.push(DrawCommand::DrawBorder {
        bounds: Rect::new(90.0, 10.0, 60.0, 40.0),
        widths: EdgeInsets::new(0.0, 0.0, 0.0, 3.0),
        color: Color::rgb(0, 255, 0),
        border_radius: BorderRadius::ZERO,
        style: strata_style::types::BorderStyle::Solid,
    });
    // Box 3: border-top (2px) + border-right (4px) blue at (10, 65, 60, 40)
    dl.push(DrawCommand::DrawBorder {
        bounds: Rect::new(10.0, 65.0, 60.0, 40.0),
        widths: EdgeInsets::new(2.0, 4.0, 0.0, 0.0),
        color: Color::rgb(0, 0, 255),
        border_radius: BorderRadius::ZERO,
        style: strata_style::types::BorderStyle::Solid,
    });

    let (_, rgba) = renderer
        .render_display_list_offscreen(
            &mut collector,
            &dl,
            200,
            120,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            None,
            true,
        )
        .expect("Per-side border offscreen render must succeed");

    let px = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * 200 + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    };

    // Box 1: bottom edge (y=49) is red; top (y=10), left (x=10), right (x=69), center are black
    assert_eq!(px(40, 49), [255, 0, 0, 255], "Box 1 bottom border must be red");
    assert_eq!(px(40, 10), [0, 0, 0, 255], "Box 1 top edge must have no border");
    assert_eq!(px(10, 30), [0, 0, 0, 255], "Box 1 left edge must have no border");
    assert_eq!(px(69, 30), [0, 0, 0, 255], "Box 1 right edge must have no border");
    assert_eq!(px(40, 30), [0, 0, 0, 255], "Box 1 interior must remain transparent/black");

    // Box 2: left edge (x=91) is green; top (y=10), right (x=149), bottom (y=49) are black
    assert_eq!(px(91, 30), [0, 255, 0, 255], "Box 2 left border must be green");
    assert_eq!(px(120, 10), [0, 0, 0, 255], "Box 2 top edge must have no border");
    assert_eq!(px(149, 30), [0, 0, 0, 255], "Box 2 right edge must have no border");
    assert_eq!(px(120, 49), [0, 0, 0, 255], "Box 2 bottom edge must have no border");

    // Box 3: top (y=65) & right (x=68) are blue; left (x=10) & bottom (y=104) are black
    assert_eq!(px(40, 65), [0, 0, 255, 255], "Box 3 top border must be blue");
    assert_eq!(px(68, 85), [0, 0, 255, 255], "Box 3 right border must be blue");
    assert_eq!(px(10, 85), [0, 0, 0, 255], "Box 3 left edge must have no border");
    assert_eq!(px(40, 104), [0, 0, 0, 255], "Box 3 bottom edge must have no border");
}
