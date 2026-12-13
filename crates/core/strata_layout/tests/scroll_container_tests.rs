//! Integration Tests: Native Scroll Containers & Overflow Management.
//!
//! Validates `scroll_bounds`, `has_scroll`, `max_scroll`, coordinate clamping,
//! and scroll translation across block and flex containers.

use strata_layout::prelude::*;
use strata_style::prelude::*;

#[test]
fn test_block_scroll_container_vertical_overflow() {
    let mut container = LayoutNode::new(ComputedStyle::default());
    container.style.display = Display::Block;
    container.style.width = Dimension::Px(400.0);
    container.style.height = Dimension::Px(300.0);
    container.style.overflow_y = Overflow::Auto;

    // 4 items of 100px height each -> total content height 400px
    for _ in 0..4 {
        let mut item = LayoutNode::new(ComputedStyle::default());
        item.style.display = Display::Block;
        item.style.width = Dimension::Px(400.0);
        item.style.height = Dimension::Px(100.0);
        container.add_child(item);
    }

    container.compute_layout(800.0, 600.0);

    // Container border box is 400x300
    assert_eq!(container.geometry.border_box.width, 400.0);
    assert_eq!(container.geometry.border_box.height, 300.0);

    // Scroll bounds extend to cover all 4 children (400.0px)
    assert!(container.geometry.scroll_bounds.height >= 400.0);
    assert_eq!(container.geometry.has_scroll, (false, true));

    // Maximum vertical scroll is 400 - 300 = 100px
    let max = container.geometry.max_scroll();
    assert_eq!(max.x, 0.0);
    assert!(max.y >= 100.0);
}

#[test]
fn test_flex_scroll_container_horizontal_overflow() {
    let mut container = LayoutNode::new(ComputedStyle::default());
    container.style.display = Display::Flex;
    container.style.flex_direction = FlexDirection::Row;
    container.style.width = Dimension::Px(500.0);
    container.style.height = Dimension::Px(150.0);
    container.style.overflow_x = Overflow::Scroll;

    // 5 children of 150px width each -> total 750px
    for _ in 0..5 {
        let mut item = LayoutNode::new(ComputedStyle::default());
        item.style.width = Dimension::Px(150.0);
        item.style.height = Dimension::Px(100.0);
        item.style.flex_shrink = 0.0;
        container.add_child(item);
    }

    container.compute_layout(1000.0, 800.0);

    assert_eq!(container.geometry.border_box.width, 500.0);
    assert!(container.geometry.scroll_bounds.width >= 750.0);
    assert!(container.geometry.has_scroll.0);

    let max = container.geometry.max_scroll();
    assert!(max.x >= 250.0);
}

#[test]
fn test_overflow_visible_does_not_activate_scroll() {
    let mut container = LayoutNode::new(ComputedStyle::default());
    container.style.display = Display::Block;
    container.style.width = Dimension::Px(200.0);
    container.style.height = Dimension::Px(200.0);
    container.style.overflow_x = Overflow::Visible;
    container.style.overflow_y = Overflow::Visible;

    let mut item = LayoutNode::new(ComputedStyle::default());
    item.style.width = Dimension::Px(500.0);
    item.style.height = Dimension::Px(500.0);
    container.add_child(item);

    container.compute_layout(800.0, 600.0);

    assert_eq!(container.geometry.has_scroll, (false, false));
    assert!(!container.geometry.is_scroll_container());
}

#[test]
fn test_scroll_offset_clamping() {
    let mut container = LayoutNode::new(ComputedStyle::default());
    container.style.display = Display::Block;
    container.style.width = Dimension::Px(300.0);
    container.style.height = Dimension::Px(300.0);
    container.style.overflow_y = Overflow::Scroll;

    let mut item = LayoutNode::new(ComputedStyle::default());
    item.style.width = Dimension::Px(300.0);
    item.style.height = Dimension::Px(500.0);
    container.add_child(item);

    container.compute_layout(800.0, 600.0);

    let max = container.geometry.max_scroll();
    assert_eq!(max.y, 200.0);

    // Negative offset clamps to 0
    let clamped_neg = container
        .geometry
        .clamp_scroll_offset(Point::new(-20.0, -50.0));
    assert_eq!(clamped_neg, Point::new(0.0, 0.0));

    // Excessive offset clamps to max_scroll
    let clamped_excess = container
        .geometry
        .clamp_scroll_offset(Point::new(100.0, 999.0));
    assert_eq!(clamped_excess, Point::new(0.0, 200.0));

    // In-range offset preserves value
    let clamped_valid = container
        .geometry
        .clamp_scroll_offset(Point::new(0.0, 120.0));
    assert_eq!(clamped_valid, Point::new(0.0, 120.0));
}

#[test]
fn test_update_scroll_metrics_preserves_bounds_when_children_already_scrolled() {
    let mut container = LayoutNode::new(ComputedStyle {
        display: Display::Block,
        width: Dimension::Px(240.0),
        height: Dimension::Px(200.0),
        overflow_x: Overflow::Auto,
        overflow_y: Overflow::Auto,
        ..Default::default()
    });

    for _ in 0..15 {
        container.add_child(LayoutNode::new(ComputedStyle {
            display: Display::Block,
            width: Dimension::Px(360.0),
            height: Dimension::Px(40.0),
            ..Default::default()
        }));
    }

    container.compute_layout(800.0, 600.0);
    let baseline_bounds = container.geometry.scroll_bounds;
    let baseline_max = container.geometry.max_scroll();
    assert_eq!(baseline_bounds.width, 360.0);
    assert_eq!(baseline_bounds.height, 600.0);
    assert_eq!(baseline_max.x, 120.0);
    assert_eq!(baseline_max.y, 400.0);

    // Simulate an already-scrolled container: children shifted by -(60, 220)
    let scroll_x = 60.0;
    let scroll_y = 220.0;
    for child in &mut container.children {
        child.translate(-scroll_x, -scroll_y);
    }
    container.geometry.scroll_offset = Point::new(scroll_x, scroll_y);

    // Calling update_scroll_metrics repeatedly while scrolled must NOT shrink scroll_bounds
    for _ in 0..3 {
        container.update_scroll_metrics();
        assert_eq!(
            container.geometry.scroll_bounds, baseline_bounds,
            "update_scroll_metrics must compensate for scroll_offset and preserve unshifted scroll_bounds"
        );
        assert_eq!(
            container.geometry.max_scroll(),
            baseline_max,
            "max_scroll() must not shrink when update_scroll_metrics runs on an already-scrolled container"
        );
        assert_eq!(container.geometry.has_scroll, (true, true));
        assert_eq!(
            container.geometry.scroll_offset,
            Point::new(scroll_x, scroll_y)
        );
    }
}

#[test]
fn test_scrollbar_gutter_stable_reserves_right_track_without_overlapping_content() {
    use strata_style::parser::parse_declarations;
    use strata_style::{CascadeSolver, ScrollbarGutter, TailwindEngine};

    // 1. CSS cascade & Tailwind parsing
    let mut css_style = ComputedStyle::default();
    for d in parse_declarations("overflow-y: auto; scrollbar-gutter: stable;") {
        CascadeSolver::apply_declaration(&mut css_style, &d);
    }
    assert_eq!(css_style.scrollbar_gutter, ScrollbarGutter::Stable);
    assert_eq!(
        css_style.effective_scrollbar_gutter_h(),
        (0.0, ComputedStyle::SCROLLBAR_GUTTER_PX)
    );

    let mut both_style = ComputedStyle::default();
    for d in parse_declarations("overflow-y: scroll; scrollbar-gutter: stable both-edges;") {
        CascadeSolver::apply_declaration(&mut both_style, &d);
    }
    assert_eq!(both_style.scrollbar_gutter, ScrollbarGutter::StableBothEdges);
    assert_eq!(
        both_style.effective_scrollbar_gutter_h(),
        (
            ComputedStyle::SCROLLBAR_GUTTER_PX,
            ComputedStyle::SCROLLBAR_GUTTER_PX
        )
    );

    let non_scroll = TailwindEngine::resolve_classes("overflow-hidden scrollbar-gutter-stable");
    assert_eq!(
        non_scroll.effective_scrollbar_gutter_h(),
        (0.0, 0.0),
        "scrollbar-gutter must only reserve space when overflow-y is auto or scroll"
    );

    // 2. Flex column list with tight px-2 (8px) padding + scrollbar-gutter: stable
    let mut list_style =
        TailwindEngine::resolve_classes("flex flex-col overflow-y-auto px-2 scrollbar-gutter-stable");
    list_style.width = Dimension::Px(240.0);
    list_style.height = Dimension::Px(120.0);

    let mut list = LayoutNode::new(list_style);
    for _ in 0..8 {
        let mut row_style = TailwindEngine::resolve_classes("flex justify-between w-full");
        row_style.height = Dimension::Px(30.0);
        let mut row = LayoutNode::new(row_style);
        row.add_child(LayoutNode::new(ComputedStyle {
            display: Display::Block,
            width: Dimension::Px(80.0),
            height: Dimension::Px(20.0),
            ..Default::default()
        }));
        row.add_child(LayoutNode::new(ComputedStyle {
            display: Display::Block,
            width: Dimension::Px(40.0),
            height: Dimension::Px(20.0),
            ..Default::default()
        }));
        list.add_child(row);
    }

    list.compute_layout(800.0, 600.0);

    // padding_box spans full [0..240]; scrollbar track occupies [230..240]
    let track_x = list.geometry.padding_box.max_x() - ComputedStyle::SCROLLBAR_GUTTER_PX;
    assert_eq!(track_x, 230.0);

    // content_box reserves 8px left + (8px + 10px) right = 214px width -> [8..222]
    assert_eq!(list.geometry.content_box.x, 8.0);
    assert_eq!(list.geometry.content_box.width, 214.0);

    // Right-aligned badge in row 0 must end at 222px (8px clear of the 230px scrollbar track)
    let badge = &list.children[0].children[1];
    assert!(
        badge.geometry.border_box.max_x() <= track_x - 8.0 + 0.5,
        "Right-aligned badge max_x={} must stay clear of scrollbar track_x={}",
        badge.geometry.border_box.max_x(),
        track_x
    );

    // 3. stable both-edges reserves 10px on both left and right edges symmetrically
    let mut sym_style =
        TailwindEngine::resolve_classes("block overflow-y-auto px-2 scrollbar-gutter-both");
    sym_style.width = Dimension::Px(240.0);
    sym_style.height = Dimension::Px(120.0);
    let mut sym = LayoutNode::new(sym_style);
    sym.add_child(LayoutNode::new(ComputedStyle {
        display: Display::Block,
        height: Dimension::Px(200.0),
        ..Default::default()
    }));
    sym.compute_layout(800.0, 600.0);
    assert_eq!(sym.geometry.content_box.x, 18.0);
    assert_eq!(sym.geometry.content_box.width, 204.0);
    assert_eq!(sym.children[0].geometry.border_box.x, 18.0);
    assert_eq!(sym.children[0].geometry.border_box.width, 204.0);
}
