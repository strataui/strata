//! Integration tests for responsive CSS Grid `repeat(auto-fill, ...)` and `repeat(auto-fit, ...)`.

use strata_layout::tree::LayoutNode;
use strata_style::parser::parse_grid_tracks;
use strata_style::prelude::*;

fn make_grid_item(height: f32) -> LayoutNode {
    LayoutNode::new(ComputedStyle {
        display: Display::Block,
        height: Dimension::Px(height),
        ..Default::default()
    })
}

#[test]
fn test_auto_fill_minmax_computes_columns_from_container_width_and_gap() {
    let tracks = parse_grid_tracks("repeat(auto-fill, minmax(200px, 1fr))");

    let build_grid = |width: f32| {
        let style = ComputedStyle {
            display: Display::Grid,
            width: Dimension::Px(width),
            gap: 16.0,
            grid_template_columns: tracks.clone(),
            ..Default::default()
        };
        let children = (0..5).map(|_| make_grid_item(50.0)).collect();
        let mut node = LayoutNode::with_children(style, children);
        node.compute_layout(width, 600.0);
        node
    };

    // 632px = 3 * 200 + 2 * 16 -> exact fit for 3 columns
    let g3 = build_grid(632.0);
    assert!((g3.children[0].geometry.border_box.width - 200.0).abs() <= 1.0);
    assert!((g3.children[1].geometry.border_box.x - 216.0).abs() <= 1.0);
    assert!((g3.children[2].geometry.border_box.x - 432.0).abs() <= 1.0);
    assert!(
        g3.children[3].geometry.border_box.y > g3.children[0].geometry.border_box.y + 50.0,
        "4th item must wrap to row 1 when 3 columns fit"
    );
    assert!((g3.children[3].geometry.border_box.x - 0.0).abs() <= 1.0);

    // 631px -> 1px too narrow for 3 columns -> wraps to 2 columns, expanding via 1fr to 307.5px each
    let g2 = build_grid(631.0);
    assert!(
        (g2.children[0].geometry.border_box.width - 307.5).abs() <= 1.0,
        "2-column 1fr track width should be ~307.5px, got {}",
        g2.children[0].geometry.border_box.width
    );
    assert!(
        g2.children[2].geometry.border_box.y > g2.children[0].geometry.border_box.y + 50.0,
        "3rd item must wrap to row 1 when only 2 columns fit"
    );
    assert!(
        g2.children[4].geometry.border_box.y > g2.children[2].geometry.border_box.y + 50.0,
        "5th item must wrap to row 2 when only 2 columns fit"
    );

    // 900px -> fits 4 columns: (900 - 3*16) / 4 = 213px each
    let g4 = build_grid(900.0);
    assert!(
        (g4.children[0].geometry.border_box.width - 213.0).abs() <= 1.0,
        "4-column 1fr track width should be ~213px, got {}",
        g4.children[0].geometry.border_box.width
    );
    assert!(
        (g4.children[3].geometry.border_box.y - g4.children[0].geometry.border_box.y).abs() <= 1.0,
        "4th item must stay on row 0 when 4 columns fit"
    );
    assert!(
        g4.children[4].geometry.border_box.y > g4.children[0].geometry.border_box.y + 50.0,
        "5th item must wrap to row 1"
    );

    // 150px -> narrower than 200px minimum -> clamps to 1 column
    let g1 = build_grid(150.0);
    assert!(
        g1.children[1].geometry.border_box.y > g1.children[0].geometry.border_box.y + 50.0,
        "2nd item must wrap to row 1 when container is narrower than 1 track"
    );
}

#[test]
fn test_auto_fit_collapses_empty_tracks_while_auto_fill_preserves_them() {
    let run = |css: &str| {
        let style = ComputedStyle {
            display: Display::Grid,
            width: Dimension::Px(800.0),
            gap: 10.0,
            grid_template_columns: parse_grid_tracks(css),
            ..Default::default()
        };
        // Only 2 items in an 800px container where 5 x 150px columns fit
        let children = vec![make_grid_item(40.0), make_grid_item(40.0)];
        let mut node = LayoutNode::with_children(style, children);
        node.compute_layout(800.0, 400.0);
        node
    };

    // auto-fill: 5 columns of (800 - 4*10)/5 = 152px each
    let fill_grid = run("repeat(auto-fill, minmax(150px, 1fr))");
    assert!(
        (fill_grid.children[0].geometry.border_box.width - 152.0).abs() <= 1.0,
        "auto-fill must keep empty trailing columns (expected ~152px, got {})",
        fill_grid.children[0].geometry.border_box.width
    );
    assert!(
        (fill_grid.children[1].geometry.border_box.x - 162.0).abs() <= 1.0,
        "2nd auto-fill item x should be 162px, got {}",
        fill_grid.children[1].geometry.border_box.x
    );

    // auto-fit: 3 empty trailing columns collapse -> 2 items stretch to (800 - 10)/2 = 395px each
    let fit_grid = run("repeat(auto-fit, minmax(150px, 1fr))");
    assert!(
        (fit_grid.children[0].geometry.border_box.width - 395.0).abs() <= 1.0,
        "auto-fit must collapse empty trailing columns so 2 items fill ~395px each, got {}",
        fit_grid.children[0].geometry.border_box.width
    );
    assert!(
        (fit_grid.children[1].geometry.border_box.x - 405.0).abs() <= 1.0,
        "2nd auto-fit item x should be 405px, got {}",
        fit_grid.children[1].geometry.border_box.x
    );
    assert!(
        (fit_grid.children[1].geometry.border_box.width - 395.0).abs() <= 1.0,
        "2nd auto-fit item width should be ~395px, got {}",
        fit_grid.children[1].geometry.border_box.width
    );
}

#[test]
fn test_mixed_explicit_and_auto_fill_tracks_and_multi_track_pattern() {
    // 1. Mixed fixed sidebar + auto-fill columns: 100px + 2 * 150px + 2 * 10px = 420px
    let style = ComputedStyle {
        display: Display::Grid,
        width: Dimension::Px(420.0),
        gap: 10.0,
        grid_template_columns: parse_grid_tracks("100px repeat(auto-fill, minmax(150px, 1fr))"),
        ..Default::default()
    };
    let children = (0..4).map(|_| make_grid_item(30.0)).collect();
    let mut node = LayoutNode::with_children(style, children);
    node.compute_layout(420.0, 400.0);

    assert!((node.children[0].geometry.border_box.width - 100.0).abs() <= 1.0);
    assert!((node.children[1].geometry.border_box.width - 150.0).abs() <= 1.0);
    assert!((node.children[2].geometry.border_box.width - 150.0).abs() <= 1.0);
    assert!(
        node.children[3].geometry.border_box.y > node.children[0].geometry.border_box.y + 30.0,
        "4th item should wrap to second row after 100px + 2 auto-fill columns"
    );

    // 2. Multi-track pattern: repeat(auto-fill, 80px 40px) with gap=10 in 270px -> 2 reps (4 cols)
    let style2 = ComputedStyle {
        display: Display::Grid,
        width: Dimension::Px(270.0),
        gap: 10.0,
        grid_template_columns: parse_grid_tracks("repeat(auto-fill, 80px 40px)"),
        ..Default::default()
    };
    let children2 = (0..5).map(|_| make_grid_item(25.0)).collect();
    let mut node2 = LayoutNode::with_children(style2, children2);
    node2.compute_layout(270.0, 400.0);

    assert!((node2.children[0].geometry.border_box.width - 80.0).abs() <= 1.0);
    assert!((node2.children[1].geometry.border_box.width - 40.0).abs() <= 1.0);
    assert!((node2.children[2].geometry.border_box.width - 80.0).abs() <= 1.0);
    assert!((node2.children[3].geometry.border_box.width - 40.0).abs() <= 1.0);
    assert!(
        node2.children[4].geometry.border_box.y > node2.children[0].geometry.border_box.y + 25.0,
        "5th item must wrap to row 1 after 2 repetitions of (80px 40px)"
    );
}

#[test]
fn test_responsive_auto_fill_reflows_on_resize_without_style_mutation() {
    let mut style =
        TailwindEngine::resolve_classes("grid grid-cols-[repeat(auto-fill,minmax(180px,1fr))]");
    style.gap = 12.0;
    let children = (0..6).map(|_| make_grid_item(40.0)).collect();
    let mut node = LayoutNode::with_children(style, children);

    // Wide viewport: 800px -> 4 columns (4*180 + 3*12 = 756 <= 800)
    node.compute_layout(800.0, 600.0);
    assert!(
        (node.children[3].geometry.border_box.y - node.children[0].geometry.border_box.y).abs()
            <= 1.0,
        "At 800px, item 3 must be on row 0 (4 columns)"
    );
    assert!(
        node.children[4].geometry.border_box.y > node.children[0].geometry.border_box.y + 40.0,
        "At 800px, item 4 must wrap to row 1"
    );

    // Narrower viewport: 420px -> 2 columns (2*180 + 12 = 372 <= 420)
    node.compute_layout(420.0, 600.0);
    assert!(
        (node.children[1].geometry.border_box.y - node.children[0].geometry.border_box.y).abs()
            <= 1.0,
        "At 420px, item 1 must be on row 0 (2 columns)"
    );
    assert!(
        node.children[2].geometry.border_box.y > node.children[0].geometry.border_box.y + 40.0,
        "At 420px, item 2 must wrap to row 1"
    );
}
