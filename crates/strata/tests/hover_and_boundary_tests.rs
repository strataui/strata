use std::cell::Cell;
use std::rc::Rc;
use strata::prelude::*;
use strata_dom::View;

#[component]
fn HoverButtonApp() -> View {
    rsx! {
        <div class="flex flex-col w-[400px] h-[300px] bg-black p-4">
            <button class="w-[120px] h-[40px] bg-neutral-900 hover:bg-neutral-800 text-white">
                "Hover Me"
            </button>
        </div>
    }
}

#[test]
fn test_hover_style_activation_and_reversion() {
    let view = HoverButtonApp();
    let mut runtime = AppRuntime::new(view, 400.0, 300.0, 1.0);

    // Initial state: button at (16, 16) with w=120, h=40
    let button_layout = &runtime.layout_root.children[0];
    let neutral_900 = strata_style::types::Color::new(23, 23, 23, 255);
    let neutral_800 = strata_style::types::Color::new(38, 38, 38, 255);

    assert_eq!(button_layout.style.background_color, Some(neutral_900));
    assert_eq!(runtime.current_hover_path, None);

    // Hover over button center (50.0, 30.0)
    let dirty = runtime.update_hover(50.0, 30.0);
    assert!(
        dirty,
        "Hovering over button must report dirty frame rebuild"
    );
    assert!(runtime.current_hover_path.is_some());

    let hovered_button = &runtime.layout_root.children[0];
    assert_eq!(
        hovered_button.style.background_color,
        Some(neutral_800),
        "Hovered button must activate hover:bg-neutral-800"
    );

    // Moving within the same button must not trigger rebuild
    let dirty_same = runtime.update_hover(60.0, 32.0);
    assert!(
        !dirty_same,
        "Moving within same target must not trigger rebuild"
    );

    // Move outside the button (e.g. 350.0, 250.0)
    let dirty_leave = runtime.update_hover(350.0, 250.0);
    assert!(
        dirty_leave,
        "Leaving button must report dirty frame rebuild"
    );

    let unhovered_button = &runtime.layout_root.children[0];
    assert_eq!(
        unhovered_button.style.background_color,
        Some(neutral_900),
        "Unhovered button must revert to base bg-neutral-900"
    );
}

#[component]
fn ColorHoverLinkApp() -> View {
    rsx! {
        <div class="w-[400px] p-4">
            <a class="text-[#0000ff] hover:text-[#ff0000]">"Colored Link"</a>
        </div>
    }
}

#[test]
fn test_color_only_hover_skips_layout_and_repaints_fragments() {
    fn collect_fragments(
        node: &strata::layout::LayoutNode,
        out: &mut Vec<strata_style::types::Color>,
    ) {
        for line in &node.line_boxes {
            for frag in &line.text_fragments {
                out.push(frag.style.color);
            }
        }
        for child in &node.children {
            collect_fragments(child, out);
        }
    }

    let view = ColorHoverLinkApp();
    let mut runtime = AppRuntime::new(view, 400.0, 200.0, 1.0);
    let before = runtime.layout_compute_count();
    let mut fragment_colors_before = Vec::new();
    collect_fragments(&runtime.layout_root, &mut fragment_colors_before);

    let dirty = runtime.update_hover(20.0, 20.0);
    assert!(dirty, "Entering a hover target must request a repaint");
    assert_eq!(
        runtime.layout_compute_count(),
        before,
        "Paint-only hover must not re-run compute_layout"
    );

    let mut fragment_colors_after = Vec::new();
    collect_fragments(&runtime.layout_root, &mut fragment_colors_after);
    assert!(
        !fragment_colors_before.is_empty(),
        "Inline text must produce at least one fragment"
    );
    assert_ne!(
        fragment_colors_before, fragment_colors_after,
        "Inline fragments must pick up the hover text color without relayout"
    );
    assert_eq!(
        fragment_colors_after.first().copied(),
        Some(strata_style::types::Color::new(255, 0, 0, 255))
    );
}

#[component]
fn BoundaryEventsApp(
    enter_count: Rc<Cell<usize>>,
    leave_count: Rc<Cell<usize>>,
    over_count: Rc<Cell<usize>>,
    out_count: Rc<Cell<usize>>,
) -> View {
    let on_enter = {
        let c = enter_count.clone();
        move |_: strata_dom::Event| c.set(c.get() + 1)
    };
    let on_leave = {
        let c = leave_count.clone();
        move |_: strata_dom::Event| c.set(c.get() + 1)
    };
    let on_over = {
        let c = over_count.clone();
        move |_: strata_dom::Event| c.set(c.get() + 1)
    };
    let on_out = {
        let c = out_count.clone();
        move |_: strata_dom::Event| c.set(c.get() + 1)
    };

    rsx! {
        <div class="flex flex-col w-[500px] h-[400px] bg-black">
            <button
                class="w-[100px] h-[50px] bg-neutral-900 hover:bg-neutral-800"
                onmouseenter=on_enter
                onmouseleave=on_leave
                onmouseover=on_over
                onmouseout=on_out
            >
                "Action"
            </button>
        </div>
    }
}

#[test]
fn test_hover_boundary_events_enter_and_leave() {
    let enter_count = Rc::new(Cell::new(0));
    let leave_count = Rc::new(Cell::new(0));
    let over_count = Rc::new(Cell::new(0));
    let out_count = Rc::new(Cell::new(0));

    let view = BoundaryEventsApp(
        enter_count.clone(),
        leave_count.clone(),
        over_count.clone(),
        out_count.clone(),
    );
    let mut runtime = AppRuntime::new(view, 500.0, 400.0, 1.0);

    assert_eq!(enter_count.get(), 0);
    assert_eq!(leave_count.get(), 0);
    assert_eq!(over_count.get(), 0);
    assert_eq!(out_count.get(), 0);

    // 1. Move pointer onto button (50.0, 25.0)
    runtime.update_hover(50.0, 25.0);
    assert_eq!(
        enter_count.get(),
        1,
        "mouseenter must fire once on entering button"
    );
    assert_eq!(
        over_count.get(),
        1,
        "mouseover must fire on entering button"
    );
    assert_eq!(leave_count.get(), 0);
    assert_eq!(out_count.get(), 0);

    // 2. Move pointer within button (60.0, 30.0) -> no redundant enter or leave
    runtime.update_hover(60.0, 30.0);
    assert_eq!(enter_count.get(), 1);
    assert_eq!(leave_count.get(), 0);

    // 3. Move pointer outside button (200.0, 200.0)
    runtime.update_hover(200.0, 200.0);
    assert_eq!(
        leave_count.get(),
        1,
        "mouseleave must fire once on leaving button"
    );
    assert_eq!(out_count.get(), 1, "mouseout must fire on leaving button");
    assert_eq!(enter_count.get(), 1);

    // 4. Move pointer back into button
    runtime.update_hover(50.0, 25.0);
    assert_eq!(
        enter_count.get(),
        2,
        "mouseenter must fire again on re-entering"
    );
    assert_eq!(over_count.get(), 2);
    assert_eq!(leave_count.get(), 1);

    // 5. Clear hover (window departure)
    let dirty = runtime.clear_hover();
    assert!(dirty);
    assert_eq!(
        leave_count.get(),
        2,
        "clear_hover must fire mouseleave on departure"
    );
    assert_eq!(out_count.get(), 2);
    assert_eq!(runtime.current_hover_path, None);
}

#[component]
fn AncestorHoverApp() -> View {
    rsx! {
        <div class="flex flex-row w-[500px] h-[300px] bg-black">
            <div class="flex flex-col w-[200px] h-[200px] bg-neutral-950 hover:bg-neutral-900 p-2">
                <button class="w-[100px] h-[50px] bg-neutral-800 hover:bg-neutral-700">
                    "Child Button"
                </button>
            </div>
            <div class="flex flex-col w-[200px] h-[200px] bg-neutral-950 hover:bg-neutral-900 p-2">
                <button class="w-[100px] h-[50px] bg-neutral-800 hover:bg-neutral-700">
                    "Sibling Button"
                </button>
            </div>
        </div>
    }
}

#[test]
fn test_ancestor_hover_propagation_and_sibling_isolation() {
    let view = AncestorHoverApp();
    let mut runtime = AppRuntime::new(view, 500.0, 300.0, 1.0);

    let neutral_950 = strata_style::types::Color::new(10, 10, 10, 255);
    let neutral_900 = strata_style::types::Color::new(23, 23, 23, 255);
    let neutral_800 = strata_style::types::Color::new(38, 38, 38, 255);
    let neutral_700 = strata_style::types::Color::new(64, 64, 64, 255);

    // Initial state: both containers and buttons are unhovered
    assert_eq!(
        runtime.layout_root.children[0].style.background_color,
        Some(neutral_950)
    );
    assert_eq!(
        runtime.layout_root.children[0].children[0]
            .style
            .background_color,
        Some(neutral_800)
    );
    assert_eq!(
        runtime.layout_root.children[1].style.background_color,
        Some(neutral_950)
    );
    assert_eq!(
        runtime.layout_root.children[1].children[0]
            .style
            .background_color,
        Some(neutral_800)
    );

    // Hover over child button inside container 0: position (50, 30)
    runtime.update_hover(50.0, 30.0);

    // Container 0 (ancestor of hovered button) must receive :hover
    assert_eq!(
        runtime.layout_root.children[0].style.background_color,
        Some(neutral_900),
        "Ancestor container must receive :hover when child is hovered"
    );
    // Button 0 (hover target) must receive :hover
    assert_eq!(
        runtime.layout_root.children[0].children[0]
            .style
            .background_color,
        Some(neutral_700),
        "Hovered button must receive :hover"
    );

    // Container 1 (sibling) must NOT receive :hover
    assert_eq!(
        runtime.layout_root.children[1].style.background_color,
        Some(neutral_950),
        "Sibling container must remain unhovered"
    );
    // Button 1 (sibling's child) must NOT receive :hover
    assert_eq!(
        runtime.layout_root.children[1].children[0]
            .style
            .background_color,
        Some(neutral_800),
        "Sibling button must remain unhovered"
    );
}

#[test]
fn hover_tooltip_adds_width_slack_and_expands_box_height_on_wrap() {
    let view = View::new(NodeBlueprint::element(
        Tag::Div,
        "w-[400px] h-[200px]",
        Vec::new(),
        Vec::new(),
    ));
    let mut rt = AppRuntime::new(view, 400.0, 200.0, 1.0);
    rt.hover_tooltip_visible = true;
    rt.hover_tooltip_anchor = (40.0, 40.0);

    // 1. Single-line tooltip gets >= 2px width slack above measured text width so the last word
    //    cannot spuriously wrap onto a second line.
    let label = "Enable as Pluggable Input Pin";
    rt.hover_tooltip_text = Some(label.to_string());
    let style = rt.hover_tooltip_style;
    let (tw, _th) = strata_layout::measure_text_bounds_styled_with_family(
        label,
        style.font_size.max(6.0),
        style.line_height.max(1.0),
        Some(style.max_width.max(24.0)),
        false,
        strata_primitives::AtomId::FONT_SANS,
        strata_style::types::FontWeight::Normal,
        strata_style::types::FontStyle::Normal,
    );
    rt.display_list.clear();
    rt.render_hover_tooltip();
    let mut single_box_h = 0.0_f32;
    let mut single_text_bw = 0.0_f32;
    for cmd in &rt.display_list.commands {
        match cmd {
            strata_render::compositor::DrawCommand::DrawRoundedRect { bounds, .. } => {
                single_box_h = bounds.height;
            }
            strata_render::compositor::DrawCommand::DrawText { bounds_width, .. } => {
                single_text_bw = bounds_width.unwrap_or(0.0);
            }
            _ => {}
        }
    }
    assert!(
        single_text_bw >= tw + 2.0 - 0.01,
        "single-line tooltip DrawText bounds_width ({single_text_bw}) must include +2px slack over measured width ({tw})"
    );

    // 2. Genuinely wrapping multi-line tooltip expands box_h beyond single-line height.
    rt.hover_tooltip_text = Some(
        "This is a genuinely long tooltip description that must wrap across multiple lines inside the maximum tooltip width."
            .to_string(),
    );
    rt.display_list.clear();
    rt.render_hover_tooltip();
    let mut wrapped_box_h = 0.0_f32;
    let mut wrapped_text_bh = 0.0_f32;
    for cmd in &rt.display_list.commands {
        match cmd {
            strata_render::compositor::DrawCommand::DrawRoundedRect { bounds, .. } => {
                wrapped_box_h = bounds.height;
            }
            strata_render::compositor::DrawCommand::DrawText { bounds_height, .. } => {
                wrapped_text_bh = bounds_height.unwrap_or(0.0);
            }
            _ => {}
        }
    }
    assert!(
        wrapped_box_h > single_box_h + style.font_size * 0.8,
        "wrapping tooltip box_h ({wrapped_box_h}) must expand beyond single-line height ({single_box_h})"
    );
    assert!(
        wrapped_box_h >= wrapped_text_bh + style.padding_y * 2.0 - 0.01,
        "rounded tooltip background ({wrapped_box_h}) must enclose wrapped DrawText height ({wrapped_text_bh})"
    );
}

#[test]
fn short_multi_word_tooltip_stays_single_line_inside_background() {
    let view = View::new(NodeBlueprint::element(
        Tag::Div,
        "w-[640px] h-[200px]",
        Vec::new(),
        Vec::new(),
    ));
    let mut rt = AppRuntime::new(view, 640.0, 200.0, 1.0);
    rt.hover_tooltip_visible = true;
    rt.hover_tooltip_anchor = (40.0, 40.0);
    let label = "Vertical Z-Translate (Z)";
    rt.hover_tooltip_text = Some(label.to_string());
    let style = rt.hover_tooltip_style;
    rt.display_list.clear();
    rt.render_hover_tooltip();

    let mut box_w = 0.0_f32;
    let mut text_bw = None;
    for cmd in &rt.display_list.commands {
        match cmd {
            strata_render::compositor::DrawCommand::DrawRoundedRect { bounds, .. } => {
                box_w = bounds.width;
            }
            strata_render::compositor::DrawCommand::DrawText { bounds_width, .. } => {
                text_bw = *bounds_width;
            }
            _ => {}
        }
    }
    let scale = (style.font_size.max(6.0) / 16.0).max(0.65);
    let cpu_w: f32 = label
        .chars()
        .map(|ch| strata_render::font::proportional_glyph_advance(ch, scale))
        .sum();
    let (lines, _) = strata_render::compositor::layout_draw_text_lines(
        label,
        text_bw,
        None,
        style.font_size.max(6.0),
        style.line_height.max(1.0),
        strata_style::TextAlign::Left,
        |ch| strata_render::font::proportional_glyph_advance(ch, scale),
    );
    assert_eq!(
        lines.len(),
        1,
        "short tooltip {label:?} must not wrap trailing token onto a second line (got {lines:?})"
    );
    assert!(
        box_w >= cpu_w + style.padding_x * 2.0,
        "tooltip background width ({box_w}) must enclose rendered text width ({cpu_w}) + padding"
    );
}

#[test]
fn double_click_cancels_pending_click_and_does_not_click_replacement_element() {
    use std::cell::Cell;
    use std::rc::Rc;

    let replaced = Rc::new(Cell::new(false));
    let dbl_count = Rc::new(Cell::new(0usize));
    let b_click_count = Rc::new(Cell::new(0usize));

    let make_view = {
        let replaced = Rc::clone(&replaced);
        let dbl_count = Rc::clone(&dbl_count);
        let b_click_count = Rc::clone(&b_click_count);
        move || {
            if !replaced.get() {
                let rep = Rc::clone(&replaced);
                let dbl = Rc::clone(&dbl_count);
                View::new(NodeBlueprint::element(
                    Tag::Div,
                    "w-[200px] h-[60px]",
                    vec![
                        Attribute::property("id", "item-a"),
                        Attribute::event_listener(EventType::DblClick, move |_| {
                            dbl.set(dbl.get() + 1);
                            rep.set(true);
                        }),
                    ],
                    vec![NodeBlueprint::text("Item A")],
                ))
            } else {
                let clk = Rc::clone(&b_click_count);
                View::new(NodeBlueprint::element(
                    Tag::Div,
                    "w-[200px] h-[60px]",
                    vec![
                        Attribute::property("id", "item-b"),
                        Attribute::event_listener(EventType::Click, move |_| {
                            clk.set(clk.get() + 1);
                        }),
                    ],
                    vec![NodeBlueprint::text("Item B")],
                ))
            }
        }
    };

    let mut rt = AppRuntime::from_root(&make_view, 200.0, 60.0, 1.0);

    // 1. First click
    rt.step_event(&strata_platform::PlatformEvent::MouseDown {
        x: 50.0,
        y: 25.0,
        button: strata_platform::MouseButton::Left,
    });
    rt.step_event(&strata_platform::PlatformEvent::MouseUp {
        x: 50.0,
        y: 25.0,
        button: strata_platform::MouseButton::Left,
    });

    // 2. Second press arms `pending_click`, then native DoubleClick arrives before MouseUp
    //    and replaces `#item-a` with `#item-b`.
    rt.step_event(&strata_platform::PlatformEvent::MouseDown {
        x: 50.0,
        y: 25.0,
        button: strata_platform::MouseButton::Left,
    });
    rt.step_event(&strata_platform::PlatformEvent::DoubleClick {
        x: 50.0,
        y: 25.0,
        button: strata_platform::MouseButton::Left,
    });
    rt.update_root(&make_view);
    rt.step_event(&strata_platform::PlatformEvent::MouseUp {
        x: 50.0,
        y: 25.0,
        button: strata_platform::MouseButton::Left,
    });

    assert_eq!(dbl_count.get(), 1, "DoubleClick must fire on #item-a");
    assert_eq!(
        b_click_count.get(),
        0,
        "MouseUp after DoubleClick must not fire spurious onclick on replacement #item-b"
    );
}

#[test]
fn unhandled_double_click_preserves_pending_click_for_single_click_controls() {
    use std::cell::Cell;
    use std::rc::Rc;

    let click_count = Rc::new(Cell::new(0usize));
    let make_view = {
        let click_count = Rc::clone(&click_count);
        move || {
            let clk = Rc::clone(&click_count);
            View::new(NodeBlueprint::element(
                Tag::Div,
                "w-[200px] h-[60px]",
                vec![
                    Attribute::property("id", "checkbox"),
                    Attribute::event_listener(EventType::Click, move |_| {
                        clk.set(clk.get() + 1);
                    }),
                ],
                vec![NodeBlueprint::text("Toggle")],
            ))
        }
    };

    let mut rt = AppRuntime::from_root(&make_view, 200.0, 60.0, 1.0);
    let left = strata_platform::MouseButton::Left;
    let down = || strata_platform::PlatformEvent::MouseDown {
        x: 50.0,
        y: 25.0,
        button: left,
    };
    let up = || strata_platform::PlatformEvent::MouseUp {
        x: 50.0,
        y: 25.0,
        button: left,
    };

    // Click 1
    rt.step_event(&down());
    rt.step_event(&up());
    // Click 2 (native DoubleClick arrives on the second press; nothing handles it)
    rt.step_event(&down());
    rt.step_event(&strata_platform::PlatformEvent::DoubleClick {
        x: 50.0,
        y: 25.0,
        button: left,
    });
    rt.step_event(&up());
    // Click 3
    rt.step_event(&down());
    rt.step_event(&up());

    assert_eq!(
        click_count.get(),
        3,
        "unhandled DoubleClick must not swallow the second onclick"
    );
}

#[test]
fn mouse_up_does_not_click_replaced_element_with_different_id() {
    use std::cell::Cell;
    use std::rc::Rc;

    let b_click_count = Rc::new(Cell::new(0usize));
    let mut rt = AppRuntime::new(
        View::new(NodeBlueprint::element(
            Tag::Div,
            "w-[200px] h-[60px]",
            vec![Attribute::property("id", "btn-a")],
            vec![NodeBlueprint::text("A")],
        )),
        200.0,
        60.0,
        1.0,
    );

    rt.step_event(&strata_platform::PlatformEvent::MouseDown {
        x: 40.0,
        y: 20.0,
        button: strata_platform::MouseButton::Left,
    });

    let clk = Rc::clone(&b_click_count);
    rt.update_view(View::new(NodeBlueprint::element(
        Tag::Div,
        "w-[200px] h-[60px]",
        vec![
            Attribute::property("id", "btn-b"),
            Attribute::event_listener(EventType::Click, move |_| {
                clk.set(clk.get() + 1);
            }),
        ],
        vec![NodeBlueprint::text("B")],
    )));

    rt.step_event(&strata_platform::PlatformEvent::MouseUp {
        x: 40.0,
        y: 20.0,
        button: strata_platform::MouseButton::Left,
    });

    assert_eq!(
        b_click_count.get(),
        0,
        "MouseUp must not fire onclick on a newly-mounted element whose id changed since MouseDown"
    );
}
