//! Comprehensive Tests for Complete & Optimized SVG Vector Graphics Engine.

use strata_layout::{
    FillRule, LayoutGeometry, LayoutNode, Rect, StrokeLineCap, StrokeLineJoin, SvgItem,
};
use strata_render::compositor::{Compositor, DrawCommand};
use strata_style::types::{Color, ComputedStyle};

#[test]
fn test_svg_item_creation_and_attributes() {
    let mut item = SvgItem::new("M 0 0 L 100 100".to_string(), (100.0, 100.0));
    item.stroke_color = Some(Color::rgb(255, 0, 0));
    item.fill_color = Some(Color::rgb(0, 255, 0));
    item.stroke_width = 3.5;
    item.stroke_linecap = StrokeLineCap::Round;
    item.stroke_linejoin = StrokeLineJoin::Bevel;
    item.stroke_dasharray = vec![4.0, 2.0];
    item.fill_rule = FillRule::EvenOdd;

    assert_eq!(item.path_data, "M 0 0 L 100 100");
    assert_eq!(item.stroke_color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(item.fill_color, Some(Color::rgb(0, 255, 0)));
    assert_eq!(item.stroke_width, 3.5);
    assert_eq!(item.stroke_linecap, StrokeLineCap::Round);
    assert_eq!(item.stroke_linejoin, StrokeLineJoin::Bevel);
    assert_eq!(item.stroke_dasharray, vec![4.0, 2.0]);
    assert_eq!(item.fill_rule, FillRule::EvenOdd);
    assert_eq!(item.view_box, (100.0, 100.0));
}

#[test]
fn test_svg_compositor_display_list_emission() {
    let style = ComputedStyle::default();
    let mut item = SvgItem::new("M 10 10 H 90 V 90 H 10 Z".to_string(), (100.0, 100.0));
    item.stroke_color = Some(Color::rgb(30, 41, 59));
    item.fill_color = Some(Color::rgb(59, 130, 246));
    item.stroke_width = 2.0;
    item.stroke_linecap = StrokeLineCap::Square;
    item.stroke_linejoin = StrokeLineJoin::Miter;
    item.stroke_dasharray = vec![8.0, 4.0];
    item.fill_rule = FillRule::NonZero;

    let mut node = LayoutNode::with_svg_items(style, vec![item]);
    node.geometry = LayoutGeometry {
        border_box: Rect::new(50.0, 50.0, 200.0, 200.0),
        padding_box: Rect::new(50.0, 50.0, 200.0, 200.0),
        content_box: Rect::new(50.0, 50.0, 200.0, 200.0),
        margin_box: Rect::new(50.0, 50.0, 200.0, 200.0),
        ..Default::default()
    };

    let display_list = Compositor::build_display_list(&node);
    assert_eq!(display_list.commands.len(), 1);

    match &display_list.commands[0] {
        DrawCommand::DrawSvgPath {
            bounds,
            path_data,
            stroke_color,
            fill_color,
            fill_gradient,
            stroke_gradient,
            stroke_width,
            stroke_linecap,
            stroke_linejoin,
            stroke_dasharray,
            fill_rule,
            view_box,
        } => {
            assert_eq!(*bounds, Rect::new(50.0, 50.0, 200.0, 200.0));
            assert_eq!(path_data, "M 10 10 H 90 V 90 H 10 Z");
            assert_eq!(*stroke_color, Some(Color::rgb(30, 41, 59)));
            assert_eq!(*fill_color, Some(Color::rgb(59, 130, 246)));
            assert!(fill_gradient.is_none());
            assert!(stroke_gradient.is_none());
            assert_eq!(*stroke_width, 2.0);
            assert_eq!(*stroke_linecap, StrokeLineCap::Square);
            assert_eq!(*stroke_linejoin, StrokeLineJoin::Miter);
            assert_eq!(*stroke_dasharray, vec![8.0, 4.0]);
            assert_eq!(*fill_rule, FillRule::NonZero);
            assert_eq!(*view_box, (100.0, 100.0));
        }
        other => panic!("Expected DrawSvgPath, found {:?}", other),
    }
}

#[test]
fn test_svg_multi_item_complex_group_compositing() {
    let style = ComputedStyle::default();
    let mut path1 = SvgItem::new("M 0 0 L 50 50".to_string(), (200.0, 200.0));
    path1.stroke_color = Some(Color::rgb(239, 68, 68));

    let mut path2 = SvgItem::new("M 50 50 L 100 0".to_string(), (200.0, 200.0));
    path2.stroke_color = Some(Color::rgb(16, 185, 129));
    path2.stroke_linecap = StrokeLineCap::Round;

    let mut poly = SvgItem::new("M 0 100 L 50 150 L 100 100 Z".to_string(), (200.0, 200.0));
    poly.fill_color = Some(Color::rgb(245, 158, 11));
    poly.fill_rule = FillRule::EvenOdd;

    let mut node = LayoutNode::with_svg_items(style, vec![path1, path2, poly]);
    node.geometry = LayoutGeometry {
        border_box: Rect::new(0.0, 0.0, 200.0, 200.0),
        padding_box: Rect::new(0.0, 0.0, 200.0, 200.0),
        content_box: Rect::new(0.0, 0.0, 200.0, 200.0),
        margin_box: Rect::new(0.0, 0.0, 200.0, 200.0),
        ..Default::default()
    };

    let display_list = Compositor::build_display_list(&node);
    assert_eq!(display_list.commands.len(), 3);

    match &display_list.commands[0] {
        DrawCommand::DrawSvgPath { stroke_color, .. } => {
            assert_eq!(*stroke_color, Some(Color::rgb(239, 68, 68)));
        }
        _ => panic!("Expected first path"),
    }
    match &display_list.commands[1] {
        DrawCommand::DrawSvgPath { stroke_linecap, .. } => {
            assert_eq!(*stroke_linecap, StrokeLineCap::Round);
        }
        _ => panic!("Expected second path"),
    }
    match &display_list.commands[2] {
        DrawCommand::DrawSvgPath {
            fill_color,
            fill_rule,
            ..
        } => {
            assert_eq!(*fill_color, Some(Color::rgb(245, 158, 11)));
            assert_eq!(*fill_rule, FillRule::EvenOdd);
        }
        _ => panic!("Expected third path"),
    }
}

#[test]
fn test_svg_linear_gradient_compositing_suppresses_fallback_stroke() {
    use strata_render::{SvgGradientStop, SvgGradientUnits, SvgLinearGradient, SvgSpreadMethod};

    let style = ComputedStyle {
        color: Color::rgb(255, 255, 255),
        ..Default::default()
    };

    let mut item = SvgItem::new("M 0 0 h 100 v 40 h -100 Z".to_string(), (100.0, 40.0));
    item.fill_gradient = Some(SvgLinearGradient {
        x1: 0.0,
        y1: 0.0,
        x2: 1.0,
        y2: 0.0,
        units: SvgGradientUnits::ObjectBoundingBox,
        spread: SvgSpreadMethod::Pad,
        stops: vec![
            SvgGradientStop {
                offset: 0.0,
                color: Color::rgb(255, 0, 0),
            },
            SvgGradientStop {
                offset: 1.0,
                color: Color::rgb(0, 0, 255),
            },
        ],
    });

    let mut node = LayoutNode::with_svg_items(style, vec![item]);
    node.geometry = LayoutGeometry {
        border_box: Rect::new(0.0, 0.0, 100.0, 40.0),
        padding_box: Rect::new(0.0, 0.0, 100.0, 40.0),
        content_box: Rect::new(0.0, 0.0, 100.0, 40.0),
        margin_box: Rect::new(0.0, 0.0, 100.0, 40.0),
        ..Default::default()
    };

    let display_list = Compositor::build_display_list(&node);
    assert_eq!(display_list.commands.len(), 1);
    match &display_list.commands[0] {
        DrawCommand::DrawSvgPath {
            fill_color,
            stroke_color,
            fill_gradient,
            ..
        } => {
            assert!(fill_color.is_none());
            assert!(
                stroke_color.is_none(),
                "Gradient-filled SVG item must not synthesize a fallback solid stroke"
            );
            let grad = fill_gradient.as_ref().expect("fill_gradient present");
            assert_eq!(grad.stops.len(), 2);
        }
        other => panic!("Expected DrawSvgPath, got {:?}", other),
    }
}

#[test]
fn test_svg_linear_gradient_software_rasterizer_object_bbox_and_user_space() {
    use strata_render::{
        DisplayList, FrameBuffer, SvgGradientStop, SvgGradientUnits, SvgLinearGradient,
        SvgSpreadMethod,
    };

    // 1. ObjectBoundingBox horizontal gradient on an inset rect [20..80, 10..50]
    let mut fb = FrameBuffer::new(100, 60);
    let mut dl = DisplayList::new();
    dl.push(DrawCommand::DrawSvgPath {
        bounds: Rect::new(0.0, 0.0, 100.0, 60.0),
        path_data: "M 20 10 L 80 10 L 80 50 L 20 50 Z".to_string(),
        stroke_color: None,
        fill_color: None,
        fill_gradient: Some(SvgLinearGradient {
            x1: 0.0,
            y1: 0.0,
            x2: 1.0,
            y2: 0.0,
            units: SvgGradientUnits::ObjectBoundingBox,
            spread: SvgSpreadMethod::Pad,
            stops: vec![
                SvgGradientStop {
                    offset: 0.0,
                    color: Color::rgb(255, 0, 0),
                },
                SvgGradientStop {
                    offset: 1.0,
                    color: Color::rgb(0, 0, 255),
                },
            ],
        }),
        stroke_gradient: None,
        stroke_width: 0.0,
        stroke_linecap: StrokeLineCap::Butt,
        stroke_linejoin: StrokeLineJoin::Miter,
        stroke_dasharray: Vec::new(),
        fill_rule: FillRule::NonZero,
        view_box: (100.0, 60.0),
    });
    fb.execute_display_list(&dl);

    let px_left = fb.get_pixel(22, 30);
    let px_mid = fb.get_pixel(50, 30);
    let px_right = fb.get_pixel(78, 30);
    assert!(
        px_left.r > 220 && px_left.b < 40,
        "Left edge of objectBoundingBox rect should be red, got {:?}",
        px_left
    );
    assert!(
        px_mid.r > 100 && px_mid.r < 160 && px_mid.b > 100 && px_mid.b < 160,
        "Midpoint of objectBoundingBox rect should be purple, got {:?}",
        px_mid
    );
    assert!(
        px_right.b > 220 && px_right.r < 40,
        "Right edge of objectBoundingBox rect should be blue, got {:?}",
        px_right
    );

    // 2. UserSpaceOnUse vertical gradient with 3 stops
    let mut fb2 = FrameBuffer::new(40, 80);
    let mut dl2 = DisplayList::new();
    dl2.push(DrawCommand::DrawSvgPath {
        bounds: Rect::new(0.0, 0.0, 40.0, 80.0),
        path_data: "M 0 0 L 40 0 L 40 80 L 0 80 Z".to_string(),
        stroke_color: None,
        fill_color: None,
        fill_gradient: Some(SvgLinearGradient {
            x1: 0.0,
            y1: 0.0,
            x2: 0.0,
            y2: 80.0,
            units: SvgGradientUnits::UserSpaceOnUse,
            spread: SvgSpreadMethod::Pad,
            stops: vec![
                SvgGradientStop {
                    offset: 0.0,
                    color: Color::rgb(255, 0, 0),
                },
                SvgGradientStop {
                    offset: 0.5,
                    color: Color::rgb(0, 255, 0),
                },
                SvgGradientStop {
                    offset: 1.0,
                    color: Color::rgb(0, 0, 255),
                },
            ],
        }),
        stroke_gradient: None,
        stroke_width: 0.0,
        stroke_linecap: StrokeLineCap::Butt,
        stroke_linejoin: StrokeLineJoin::Miter,
        stroke_dasharray: Vec::new(),
        fill_rule: FillRule::NonZero,
        view_box: (40.0, 80.0),
    });
    fb2.execute_display_list(&dl2);

    let top = fb2.get_pixel(20, 2);
    let mid = fb2.get_pixel(20, 40);
    let bot = fb2.get_pixel(20, 77);
    assert!(top.r > 220 && top.g < 40, "Top should be red: {:?}", top);
    assert!(mid.g > 220 && mid.r < 40, "Mid should be green: {:?}", mid);
    assert!(bot.b > 220 && bot.g < 40, "Bot should be blue: {:?}", bot);
}
