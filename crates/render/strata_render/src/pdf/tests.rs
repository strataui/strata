use super::*;
use crate::canvas2d::{Canvas2DContext, CanvasLineCap, CanvasLineJoin};
use strata_layout::Rect;
use strata_style::types::Color;

#[test]
fn pdf_export_emits_native_vector_operators_for_draw_canvas2d() {
    let mut ctx = Canvas2DContext::new(300.0, 200.0);
    ctx.set_css_var("--trace", "#22c55e");
    assert!(ctx.set_fill_style_str("var(--trace, #ff0000)"));
    ctx.fill_rect(10.0, 12.0, 80.0, 40.0);

    ctx.save();
    ctx.set_line_cap(CanvasLineCap::Round);
    ctx.set_line_join(CanvasLineJoin::Bevel);
    ctx.set_line_dash(&[6.0, 3.0]);
    ctx.set_stroke_style(Color::rgb(56, 189, 248));
    ctx.set_line_width(2.5);
    ctx.begin_path();
    ctx.move_to(20.0, 80.0);
    ctx.quadratic_curve_to(90.0, 20.0, 160.0, 80.0);
    ctx.arc(160.0, 110.0, 20.0, 0.0, std::f32::consts::PI, false);
    ctx.close_path();
    ctx.stroke();
    ctx.restore();

    ctx.set_font("bold 14px monospace");
    ctx.set_fill_style(Color::rgb(255, 255, 255));
    ctx.fill_text("VECTOR OK", 25.0, 170.0);

    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawCanvas2D {
        bounds: Rect::new(15.0, 25.0, 300.0, 200.0),
        commands: ctx.finish(),
    });

    let opts = PdfExportOptions {
        compress_streams: false,
        ..Default::default()
    };
    let pdf_bytes = export_display_list_to_pdf(&dl, 400.0, 300.0, &opts);
    let text = String::from_utf8_lossy(&pdf_bytes);

    assert!(text.starts_with("%PDF-1.7"));
    assert!(text.contains("re W n"), "Canvas2D must emit viewport clip");
    assert!(text.contains("re f"), "Canvas2D FillRect must emit re f");
    assert!(text.contains("1 J"), "Round line cap must emit 1 J");
    assert!(text.contains("2 j"), "Bevel line join must emit 2 j");
    assert!(
        text.contains("[6.000 3.000] 0.000 d"),
        "Dash pattern must emit d"
    );
    assert!(
        text.contains(" c\n"),
        "Quadratic/Arc curves must emit cubic c operators"
    );
    assert!(text.contains("h\n"), "ClosePath must emit h");
    assert!(
        text.contains("/F3 14.00 Tf"),
        "Monospace text must select /F3"
    );
    assert!(text.contains("(VECTOR OK) Tj ET"), "FillText must emit Tj");
}
