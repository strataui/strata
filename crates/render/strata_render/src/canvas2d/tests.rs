use super::{
    parse_canvas_font, rasterize_canvas_commands, Canvas2DContext, Canvas2DPaintCallback,
    CanvasCommand, CanvasLineCap, CanvasLineJoin, CanvasTextAlign, CanvasTextBaseline,
    Transform2D,
};
use crate::rasterizer::FrameBuffer;
use strata_layout::Rect;
use strata_style::types::Color;

#[test]
fn test_transform2d_operations() {
    let mut t = Transform2D::IDENTITY;
    t.translate(100.0, 50.0);
    let p = t.transform_xy(10.0, 20.0);
    assert_eq!(p, (110.0, 70.0));

    let mut s = Transform2D::IDENTITY;
    s.scale_mut(2.0, 3.0);
    let p2 = s.transform_xy(10.0, 10.0);
    assert_eq!(p2, (20.0, 30.0));
}

#[test]
fn test_canvas_context_recording() {
    let mut ctx = Canvas2DContext::new(400.0, 300.0);

    ctx.set_fill_style(Color::rgb(255, 0, 0));
    ctx.fill_rect(10.0, 10.0, 80.0, 50.0);

    ctx.set_stroke_style(Color::rgb(0, 0, 255));
    ctx.set_line_width(2.0);
    ctx.begin_path();
    ctx.move_to(0.0, 0.0);
    ctx.line_to(100.0, 100.0);
    ctx.stroke();

    assert_eq!(ctx.commands().len(), 2);
}

#[test]
fn test_canvas_rasterize_to_framebuffer() {
    let mut fb = FrameBuffer::new(200, 200);
    let mut ctx = Canvas2DContext::new(200.0, 200.0);

    ctx.set_fill_style(Color::rgb(0, 255, 0));
    ctx.fill_rect(20.0, 20.0, 40.0, 40.0);

    ctx.rasterize(&mut fb, 0.0, 0.0, None);

    // Center of rect (40, 40) must be green
    let pixel = fb.get_pixel(40, 40);
    assert_eq!(pixel, Color::rgb(0, 255, 0));

    // Outside rect (5, 5) must be transparent
    assert_eq!(fb.get_pixel(5, 5), Color::TRANSPARENT);
}

#[test]
fn test_canvas_bezier_dash_clip_and_text() {
    let (size, family, weight, italic) =
        parse_canvas_font("italic bold 14px/1.2 'JetBrains Mono', monospace");
    assert!((size - 14.0).abs() < 0.01);
    assert_eq!(family, "JetBrains Mono, monospace");
    assert_eq!(weight, 700);
    assert!(italic);

    // Dashed horizontal line leaves transparent gaps
    let mut fb = FrameBuffer::new(200, 100);
    let mut ctx = Canvas2DContext::new(200.0, 100.0);
    ctx.set_stroke_style(Color::rgb(255, 0, 0));
    ctx.set_line_width(2.0);
    ctx.set_line_dash(&[10.0, 10.0]);
    ctx.begin_path();
    ctx.move_to(0.0, 20.0);
    ctx.line_to(100.0, 20.0);
    ctx.stroke();
    ctx.rasterize(&mut fb, 0.0, 0.0, None);
    assert!(fb.get_pixel(5, 20).r > 200, "dash on-segment must be drawn");
    assert_eq!(
        fb.get_pixel(15, 20),
        Color::TRANSPARENT,
        "dash gap must stay empty"
    );

    // Clip restricts fill_rect, and restore removes clip
    let mut fb_clip = FrameBuffer::new(100, 100);
    let mut c2 = Canvas2DContext::new(100.0, 100.0);
    c2.save();
    c2.begin_path();
    c2.rect(10.0, 10.0, 30.0, 30.0);
    c2.clip();
    c2.set_fill_style(Color::rgb(0, 200, 255));
    c2.fill_rect(0.0, 0.0, 100.0, 100.0);
    c2.restore();
    c2.set_fill_style(Color::rgb(255, 255, 0));
    c2.fill_rect(60.0, 60.0, 20.0, 20.0);
    c2.rasterize(&mut fb_clip, 0.0, 0.0, None);
    assert_eq!(fb_clip.get_pixel(25, 25), Color::rgb(0, 200, 255));
    assert_eq!(fb_clip.get_pixel(5, 5), Color::TRANSPARENT);
    assert_eq!(fb_clip.get_pixel(70, 70), Color::rgb(255, 255, 0));

    // Cubic & quadratic bezier + fill_text + stroke_text
    let mut fb_curve = FrameBuffer::new(160, 120);
    let mut c3 = Canvas2DContext::new(160.0, 120.0);
    c3.set_stroke_style(Color::rgb(50, 255, 50));
    c3.set_line_width(2.0);
    c3.begin_path();
    c3.move_to(10.0, 60.0);
    c3.quadratic_curve_to(50.0, 10.0, 90.0, 60.0);
    c3.bezier_curve_to(110.0, 90.0, 130.0, 90.0, 150.0, 60.0);
    c3.stroke();
    c3.set_font("bold 12px monospace");
    c3.set_text_align(CanvasTextAlign::Left);
    c3.set_text_baseline(CanvasTextBaseline::Top);
    c3.set_fill_style(Color::rgb(255, 255, 255));
    c3.fill_text("CLK_0", 10.0, 5.0);
    c3.stroke_text("OUT", 80.0, 5.0);
    c3.rasterize(&mut fb_curve, 0.0, 0.0, None);

    // Quadratic curve midpoint at t=0.5 is (50, 35)
    assert!(
        fb_curve.get_pixel(50, 35).g > 150,
        "quadratic curve midpoint should be lit"
    );
    // Text region (10..60, 5..20) should have non-transparent white pixels
    let mut lit_text = 0usize;
    for y in 5..22 {
        for x in 10..60 {
            if fb_curve.get_pixel(x, y).a > 0 {
                lit_text += 1;
            }
        }
    }
    assert!(
        lit_text > 5,
        "fill_text should rasterize visible glyph pixels"
    );
}

#[test]
fn test_canvas_measure_text_metrics() {
    let mut ctx = Canvas2DContext::new(400.0, 200.0);
    ctx.set_font("12px monospace");
    let empty = ctx.measure_text("");
    assert_eq!(empty.width, 0.0);
    assert!(empty.height > 0.0);

    let short = ctx.measure_text("VREF");
    let long = ctx.measure_text("VREF_BUFFERED_OUT");
    assert!(short.width > 0.0);
    assert!(long.width > short.width * 2.0);
    assert!(short.font_bounding_box_ascent > 0.0);
    assert!(short.font_bounding_box_descent > 0.0);

    ctx.set_font("24px sans-serif");
    let bigger = ctx.measure_text("VREF");
    assert!(bigger.width > short.width * 1.4);
    assert!(bigger.height > short.height * 1.4);
}

#[test]
fn test_canvas_round_rect_and_clip() {
    let mut fb = FrameBuffer::new(120, 80);
    let mut ctx = Canvas2DContext::new(120.0, 80.0);

    // Huge radius on a 40x20 box clamps to 10px capsule corners cleanly
    ctx.set_fill_style(Color::rgb(20, 180, 240));
    ctx.begin_path();
    ctx.round_rect(10.0, 10.0, 40.0, 20.0, 100.0);
    ctx.fill();

    // Asymmetric radii: sharp TL (0), rounded TR (8), sharp BR (0), rounded BL (8)
    ctx.save();
    ctx.begin_path();
    ctx.round_rect(60.0, 10.0, 40.0, 30.0, [0.0, 8.0, 0.0, 8.0]);
    ctx.clip();
    ctx.set_fill_style(Color::rgb(255, 160, 0));
    ctx.fill_rect(60.0, 10.0, 40.0, 30.0);
    ctx.restore();

    ctx.rasterize(&mut fb, 0.0, 0.0, None);

    // Center of capsule is filled
    assert_eq!(fb.get_pixel(30, 20), Color::rgb(20, 180, 240));
    // Outer corner (10, 10) of capsule is cut away
    assert_eq!(fb.get_pixel(10, 10), Color::TRANSPARENT);

    // Clipped asymmetric rect: sharp TL (60, 10) is filled, rounded TR (99, 10) is clipped
    assert_eq!(fb.get_pixel(60, 10), Color::rgb(255, 160, 0));
    assert_eq!(fb.get_pixel(99, 10), Color::TRANSPARENT);
    assert_eq!(fb.get_pixel(99, 39), Color::rgb(255, 160, 0));
    assert_eq!(fb.get_pixel(60, 39), Color::TRANSPARENT);
}

#[test]
fn test_canvas_line_cap_and_line_join_and_save_restore() {
    let mut ctx = Canvas2DContext::new(120.0, 120.0);
    assert_eq!(ctx.line_cap(), CanvasLineCap::Butt);
    assert_eq!(ctx.line_join(), CanvasLineJoin::Miter);

    ctx.save();
    ctx.set_line_cap(CanvasLineCap::Square);
    ctx.set_line_join(CanvasLineJoin::Bevel);
    assert_eq!(ctx.line_cap(), CanvasLineCap::Square);
    assert_eq!(ctx.line_join(), CanvasLineJoin::Bevel);
    ctx.restore();
    assert_eq!(ctx.line_cap(), CanvasLineCap::Butt);
    assert_eq!(ctx.line_join(), CanvasLineJoin::Miter);

    // Caps test: horizontal line (20, 30) -> (60, 30), lw = 10 (half_lw = 5)
    let draw_cap = |cap: CanvasLineCap| {
        let mut fb = FrameBuffer::new(90, 60);
        let mut c = Canvas2DContext::new(90.0, 60.0);
        c.set_stroke_style(Color::rgb(255, 0, 0));
        c.set_line_width(10.0);
        c.set_line_cap(cap);
        c.begin_path();
        c.move_to(20.0, 30.0);
        c.line_to(60.0, 30.0);
        c.stroke();
        c.rasterize(&mut fb, 0.0, 0.0, None);
        fb
    };

    let fb_butt = draw_cap(CanvasLineCap::Butt);
    let fb_round = draw_cap(CanvasLineCap::Round);
    let fb_square = draw_cap(CanvasLineCap::Square);

    // Butt stops at x=20
    assert_eq!(fb_butt.get_pixel(18, 30), Color::TRANSPARENT);
    // Round extends along axis to x=17, but NOT out to corner (15, 26) (dist=5.70 > 5)
    assert!(fb_round.get_pixel(17, 30).a > 200);
    assert_eq!(fb_round.get_pixel(15, 26), Color::TRANSPARENT);
    // Square extends to corner (15, 26) (|-4.5| <= 5, |-3.5| <= 5)
    assert!(fb_square.get_pixel(15, 26).a > 200);

    // Joins test: 90-degree corner at (50, 30) with lw = 10 (half_lw = 5)
    let draw_join = |join: CanvasLineJoin| {
        let mut fb = FrameBuffer::new(90, 90);
        let mut c = Canvas2DContext::new(90.0, 90.0);
        c.set_stroke_style(Color::rgb(0, 255, 0));
        c.set_line_width(10.0);
        c.set_line_join(join);
        c.begin_path();
        c.move_to(10.0, 30.0);
        c.line_to(50.0, 30.0);
        c.line_to(50.0, 70.0);
        c.stroke();
        c.rasterize(&mut fb, 0.0, 0.0, None);
        fb
    };

    let fb_miter = draw_join(CanvasLineJoin::Miter);
    let fb_round_j = draw_join(CanvasLineJoin::Round);
    let fb_bevel = draw_join(CanvasLineJoin::Bevel);

    // Miter reaches outer corner (54, 26), while Round & Bevel do not
    assert!(fb_miter.get_pixel(54, 26).a > 200);
    assert_eq!(fb_round_j.get_pixel(54, 26), Color::TRANSPARENT);
    assert_eq!(fb_bevel.get_pixel(54, 26), Color::TRANSPARENT);

    // Round fills (53, 27) (dist ~4.24 < 5), whereas Bevel chord misses it
    assert!(fb_round_j.get_pixel(53, 27).a > 200);
    assert_eq!(fb_bevel.get_pixel(53, 27), Color::TRANSPARENT);
    // Inside bevel triangle (51, 29) is lit
    assert!(fb_bevel.get_pixel(51, 29).a > 200);
}

#[test]
fn test_canvas2d_css_custom_property_resolution() {
    let mut ctx = Canvas2DContext::new(64.0, 64.0);
    ctx.set_css_var("--theme-accent", "#38bdf8");
    ctx.set_css_var("--theme-stroke", "var(--theme-accent)");
    ctx.set_css_var("--theme-cycle-a", "var(--theme-cycle-b)");
    ctx.set_css_var("--theme-cycle-b", "var(--theme-cycle-a, #00ff00)");

    assert_eq!(
        ctx.resolve_css_color("var(--theme-accent)"),
        Some(Color::rgb(0x38, 0xbd, 0xf8))
    );
    assert_eq!(
        ctx.resolve_css_color("var(--theme-stroke)"),
        Some(Color::rgb(0x38, 0xbd, 0xf8))
    );
    assert_eq!(
        ctx.resolve_css_color("var(--missing, #ff0088)"),
        Some(Color::rgb(0xff, 0x00, 0x88))
    );
    assert_eq!(
        ctx.resolve_css_color("var(--missing, var(--theme-accent, #112233))"),
        Some(Color::rgb(0x38, 0xbd, 0xf8))
    );
    // Cycle terminates safely without infinite recursion
    let _ = ctx.resolve_css_color("var(--theme-cycle-a)");

    assert!(ctx.set_fill_style_str("var(--theme-accent)"));
    assert!(ctx.set_stroke_style_str("var(--missing, #22c55e)"));
    assert!(!ctx.set_fill_style_str("var(--still-missing)"));

    ctx.fill_rect(0.0, 0.0, 10.0, 10.0);
    let cmds = ctx.finish();
    assert!(matches!(
        cmds.first(),
        Some(CanvasCommand::FillRect { color, .. }) if *color == Color::rgb(0x38, 0xbd, 0xf8)
    ));

    // Verify paint_with_style propagates ComputedStyle::custom_properties
    let mut style = strata_style::ComputedStyle::default();
    let k = strata_primitives::atom::intern("--surface-ink");
    let v = strata_primitives::atom::intern("#f43f5e");
    style.custom_properties = Some(std::sync::Arc::new(vec![(k, v)]));

    let cb = Canvas2DPaintCallback::new(std::rc::Rc::new(|c, w, h| {
        assert!(c.set_fill_style_str("var(--surface-ink, #000000)"));
        c.fill_rect(0.0, 0.0, w, h);
    }));
    let styled_cmds = cb.paint_with_style(32.0, 16.0, &style);
    assert!(matches!(
        styled_cmds.first(),
        Some(CanvasCommand::FillRect { color, .. }) if *color == Color::rgb(0xf4, 0x3f, 0x5e)
    ));
}

#[test]
fn canvas_linear_gradient_renders_ramp_and_compiles_to_single_gpu_instance() {
    let mut ctx = Canvas2DContext::new(64.0, 16.0);
    let mut grad = ctx.create_linear_gradient(0.0, 0.0, 64.0, 0.0);
    grad.add_color_stop(0.0, Color::rgb(0, 0, 255));
    grad.add_color_stop(1.0, Color::rgb(255, 0, 0));
    ctx.fill_gradient_rect(0.0, 0.0, 64.0, 16.0, &grad);
    let cmds = ctx.finish();
    assert_eq!(cmds.len(), 1);

    let mut fb = FrameBuffer::new(64, 16);
    rasterize_canvas_commands(&mut fb, &cmds, 0.0, 0.0, None);
    let left = (8 * 64 + 1) * 4;
    let mid = (8 * 64 + 32) * 4;
    let right = (8 * 64 + 62) * 4;
    assert!(fb.pixels[left + 2] > fb.pixels[left]);
    assert!(fb.pixels[right] > fb.pixels[right + 2]);
    assert!(fb.pixels[mid] > 80 && fb.pixels[mid + 2] > 80);

    let mut dl = crate::compositor::DisplayList::new();
    dl.push(crate::compositor::DrawCommand::DrawCanvas2D {
        bounds: Rect::new(0.0, 0.0, 64.0, 16.0),
        commands: cmds,
    });
    let mut collector = crate::gpu_pipeline::UnifiedGpuCollector::new(64.0, 16.0);
    let frame = collector.collect_hardware_frame(&dl, None);
    assert_eq!(frame.gradients.len(), 1);
}
