mod scroll_cull_tests {
    use super::super::{Compositor, DrawCommand};
    use strata_layout::Rect;
    use strata_style::types::Isolation;
    use strata_layout::LayoutNode;
    use strata_style::types::{Color, ComputedStyle, Overflow};

    fn make_rect_node(y: f32, height: f32, color: Color) -> LayoutNode {
        let mut style = ComputedStyle::default();
        style.background_color = Some(color);
        let mut node = LayoutNode::new(style);
        node.geometry.border_box = Rect::new(0.0, y, 100.0, height);
        node.geometry.padding_box = node.geometry.border_box;
        node.geometry.content_box = node.geometry.border_box;
        node
    }

    #[test]
    fn test_scrolled_container_translates_cull_rect_into_unscrolled_content_space() {
        let top_color = Color::rgb(255, 0, 0);
        let visible_scrolled_color = Color::rgb(0, 255, 0);
        let far_below_color = Color::rgb(0, 0, 255);

        for is_stacking_context in [false, true] {
            let mut scroller_style = ComputedStyle::default();
            scroller_style.overflow_y = Overflow::Auto;
            if is_stacking_context {
                scroller_style.isolation = Isolation::Isolate;
            }
            let mut scroller = LayoutNode::new(scroller_style);
            scroller.geometry.border_box = Rect::new(0.0, 0.0, 100.0, 200.0);
            scroller.geometry.padding_box = scroller.geometry.border_box;
            scroller.geometry.content_box = scroller.geometry.border_box;
            scroller.geometry.scroll_offset.y = 150.0;
            // Children remain in unscrolled content space:
            // - top (y=0..40) is scrolled above the visible window [150..350]
            // - mid (y=250..290) is scrolled into view at viewport y=100..140
            // - far (y=500..540) is below the visible window [150..350]
            scroller.children = vec![
                make_rect_node(0.0, 40.0, top_color),
                make_rect_node(250.0, 40.0, visible_scrolled_color),
                make_rect_node(500.0, 40.0, far_below_color),
            ];

            let mut root = LayoutNode::new(ComputedStyle::default());
            root.geometry.border_box = Rect::new(0.0, 0.0, 100.0, 200.0);
            root.geometry.padding_box = root.geometry.border_box;
            root.geometry.content_box = root.geometry.border_box;
            root.children = vec![scroller];

            let list = Compositor::build_display_list_with_viewport(
                &root,
                Some(Rect::new(0.0, 0.0, 100.0, 200.0)),
            );
            let painted_colors: Vec<Color> = list
                .commands
                .iter()
                .filter_map(|cmd| match cmd {
                    DrawCommand::DrawRect { color, .. }
                    | DrawCommand::DrawRoundedRect { color, .. } => Some(*color),
                    _ => None,
                })
                .collect();

            assert!(
                painted_colors.contains(&visible_scrolled_color),
                "is_stacking_context={is_stacking_context}: scrolled-into-view child (y=250..290 with scroll_y=150) must be painted, got {:?}",
                painted_colors
            );
            assert!(
                !painted_colors.contains(&top_color),
                "is_stacking_context={is_stacking_context}: child scrolled above viewport (y=0..40 with scroll_y=150) must be culled"
            );
            assert!(
                !painted_colors.contains(&far_below_color),
                "is_stacking_context={is_stacking_context}: child far below viewport (y=500..540 with scroll_y=150) must be culled"
            );
        }
    }
}

mod coalesce_clip_tests {
    use super::super::{Canvas2DPaintSlot, DisplayList, DrawCommand};
    use strata_layout::Rect;
    use strata_style::types::{BorderRadius, Color};

    fn clip(x: f32) -> DrawCommand {
        DrawCommand::PushClip {
            bounds: Rect::new(x, 0.0, 10.0, 10.0),
            radius: BorderRadius::default(),
        }
    }

    fn draw(x: f32) -> DrawCommand {
        DrawCommand::DrawRect {
            bounds: Rect::new(x, 0.0, 20.0, 20.0),
            color: Color::default(),
        }
    }

    #[test]
    fn nested_identical_clip_runs_are_coalesced() {
        let mut list = DisplayList::new();
        for c in [
            clip(1.0),
            clip(2.0),
            draw(1.0),
            DrawCommand::PopClip,
            DrawCommand::PopClip,
            clip(1.0),
            clip(2.0),
            draw(2.0),
            DrawCommand::PopClip,
            DrawCommand::PopClip,
        ] {
            list.push(c);
        }
        list.coalesce_redundant_clips();
        assert_eq!(
            list.commands,
            vec![
                clip(1.0),
                clip(2.0),
                draw(1.0),
                draw(2.0),
                DrawCommand::PopClip,
                DrawCommand::PopClip
            ]
        );
    }

    #[test]
    fn different_clips_are_not_merged() {
        let mut list = DisplayList::new();
        for c in [clip(1.0), draw(1.0), DrawCommand::PopClip, clip(2.0), draw(2.0), DrawCommand::PopClip] {
            list.push(c);
        }
        let before = list.commands.clone();
        list.coalesce_redundant_clips();
        assert_eq!(list.commands, before);
    }

    #[test]
    fn elides_empty_superset_and_contained_clips_and_remaps_slots() {
        let mut list = DisplayList::new();
        // 0..2: empty clip
        list.push(DrawCommand::PushClip { bounds: Rect::new(0.0, 0.0, 50.0, 50.0), radius: BorderRadius::default() });
        list.push(DrawCommand::PopClip);
        // 2..7: outer clip (10,10,40,40) containing superset inner clip (0,0,100,100) with overflowing child
        list.push(DrawCommand::PushClip { bounds: Rect::new(10.0, 10.0, 40.0, 40.0), radius: BorderRadius::default() });
        list.push(DrawCommand::PushClip { bounds: Rect::new(0.0, 0.0, 100.0, 100.0), radius: BorderRadius::default() });
        list.push(DrawCommand::DrawRect { bounds: Rect::new(5.0, 5.0, 80.0, 80.0), color: Color::rgb(255, 0, 0) });
        list.push(DrawCommand::PopClip);
        list.push(DrawCommand::PopClip);
        // 7..10: contained-content clip (0,0,50,50) with child inside (10,10,10,10)
        list.push(DrawCommand::PushClip { bounds: Rect::new(0.0, 0.0, 50.0, 50.0), radius: BorderRadius::default() });
        let target_draw_idx = list.commands.len();
        list.push(DrawCommand::DrawRect { bounds: Rect::new(10.0, 10.0, 10.0, 10.0), color: Color::rgb(0, 255, 0) });
        list.push(DrawCommand::PopClip);

        let mut c2d = vec![Canvas2DPaintSlot {
            cmd_idx: target_draw_idx,
            entity_id: strata_primitives::EntityId(1),
            bounds: Rect::new(10.0, 10.0, 10.0, 10.0),
            callback: crate::canvas2d::Canvas2DPaintCallback::new(std::rc::Rc::new(|_, _, _| {})),
            css_vars: Vec::new(),
        }];
        let mut iso = [];
        let mut scroll = [];
        list.coalesce_redundant_clips_with_slots(&mut iso, &mut scroll, &mut c2d);

        // Expected: outer PushClip, red DrawRect, outer PopClip, green DrawRect (4 commands total).
        assert_eq!(list.commands.len(), 4, "got {:?}", list.commands);
        assert!(matches!(list.commands[c2d[0].cmd_idx], DrawCommand::DrawRect { color, .. } if color == Color::rgb(0, 255, 0)));
    }

    #[test]
    fn preserves_clip_around_transformed_geometry_and_svg_paths() {
        // 1. PushClip wrapping PushTransform + rotated DrawRect whose pre-transform rect fits inside clip.
        let mut list = DisplayList::new();
        list.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 0.0, 100.0, 100.0),
            radius: BorderRadius::default(),
        });
        list.push(DrawCommand::PushTransform {
            matrix: strata_primitives::geom::Matrix4x4::rotation_z(0.785),
        });
        list.push(DrawCommand::DrawRect {
            bounds: Rect::new(10.0, 10.0, 60.0, 60.0),
            color: Color::rgb(0, 128, 255),
        });
        list.push(DrawCommand::PopTransform);
        list.push(DrawCommand::PopClip);
        list.coalesce_redundant_clips();
        assert!(
            matches!(list.commands.first(), Some(DrawCommand::PushClip { .. }))
                && matches!(list.commands.last(), Some(DrawCommand::PopClip)),
            "clip around transformed draw must never be elided: {:?}",
            list.commands
        );

        // 2. PushClip wrapping DrawSvgPath whose un-inflated bounds fit inside clip.
        let mut svg_list = DisplayList::new();
        svg_list.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 0.0, 100.0, 100.0),
            radius: BorderRadius::default(),
        });
        svg_list.push(DrawCommand::DrawSvgPath {
            bounds: Rect::new(10.0, 10.0, 40.0, 40.0),
            path_data: "M 0 0 L 40 40".to_string(),
            stroke_color: Some(Color::rgb(255, 255, 255)),
            fill_color: None,
            fill_gradient: None,
            stroke_gradient: None,
            stroke_width: 4.0,
            stroke_linecap: strata_layout::StrokeLineCap::Round,
            stroke_linejoin: strata_layout::StrokeLineJoin::Round,
            stroke_dasharray: Vec::new(),
            fill_rule: strata_layout::FillRule::NonZero,
            view_box: (40.0, 40.0),
        });
        svg_list.push(DrawCommand::PopClip);
        svg_list.coalesce_redundant_clips();
        assert!(
            matches!(svg_list.commands.first(), Some(DrawCommand::PushClip { .. }))
                && matches!(svg_list.commands.last(), Some(DrawCommand::PopClip)),
            "clip around DrawSvgPath must never be elided: {:?}",
            svg_list.commands
        );
    }

    #[test]
    fn preserves_smaller_nested_scroll_clip_around_transformed_content() {
        let outer_bounds = Rect::new(0.0, 0.0, 400.0, 600.0);
        let inner_bounds = Rect::new(0.0, 80.0, 400.0, 520.0);
        let mut list = DisplayList::new();
        list.push(DrawCommand::PushClip {
            bounds: outer_bounds,
            radius: BorderRadius::default(),
        });
        list.push(DrawCommand::PushClip {
            bounds: inner_bounds,
            radius: BorderRadius::default(),
        });
        list.push(DrawCommand::PushTransform {
            matrix: strata_primitives::geom::Matrix4x4::translation(0.0, -60.0, 0.0),
        });
        list.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 80.0, 400.0, 800.0),
            color: Color::rgb(64, 128, 255),
        });
        list.push(DrawCommand::PopTransform);
        list.push(DrawCommand::PopClip);
        list.push(DrawCommand::PopClip);

        let before = list.commands.clone();
        let mut iso = [];
        let mut scroll = [];
        let mut c2d = [];
        list.coalesce_redundant_clips_with_slots(&mut iso, &mut scroll, &mut c2d);

        assert_eq!(
            list.commands, before,
            "smaller nested scroll PushClip must not be elided as a superset of outer clip"
        );
        assert!(
            list.commands.iter().any(|cmd| matches!(
                cmd,
                DrawCommand::PushClip { bounds, .. } if *bounds == inner_bounds
            )),
            "inner scroll clip {:?} must be preserved: {:?}",
            inner_bounds,
            list.commands
        );
    }

    #[test]
    fn preserves_smaller_nested_clip_with_overflowing_child_and_elides_true_superset() {
        // 1. Smaller nested clip around an overflowing untransformed DrawRect must be preserved.
        let mut nested = DisplayList::new();
        nested.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 0.0, 400.0, 600.0),
            radius: BorderRadius::default(),
        });
        nested.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 80.0, 400.0, 520.0),
            radius: BorderRadius::default(),
        });
        nested.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 20.0, 400.0, 700.0),
            color: Color::rgb(255, 128, 0),
        });
        nested.push(DrawCommand::PopClip);
        nested.push(DrawCommand::PopClip);

        let nested_before = nested.commands.clone();
        nested.coalesce_redundant_clips();
        assert_eq!(
            nested.commands, nested_before,
            "smaller nested clip around overflowing content must be preserved"
        );

        // 2. True zero-radius superset inner clip (strictly larger than outer) IS elided,
        // even when its child overflows the inner clip itself.
        let mut superset = DisplayList::new();
        superset.push(DrawCommand::PushClip {
            bounds: Rect::new(50.0, 50.0, 100.0, 100.0),
            radius: BorderRadius::default(),
        });
        superset.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 0.0, 200.0, 200.0),
            radius: BorderRadius::default(),
        });
        superset.push(DrawCommand::DrawRect {
            bounds: Rect::new(-50.0, -50.0, 400.0, 400.0),
            color: Color::rgb(255, 0, 0),
        });
        superset.push(DrawCommand::PopClip);
        superset.push(DrawCommand::PopClip);

        superset.coalesce_redundant_clips();
        assert_eq!(
            superset.commands.len(),
            3,
            "true zero-radius superset inner clip should be elided: {:?}",
            superset.commands
        );
        assert!(matches!(
            superset.commands[0],
            DrawCommand::PushClip { bounds, .. } if bounds == Rect::new(50.0, 50.0, 100.0, 100.0)
        ));

        // 3. Rounded superset inner clip (non-zero radius) must NOT be elided.
        let mut rounded = DisplayList::new();
        rounded.push(DrawCommand::PushClip {
            bounds: Rect::new(50.0, 50.0, 100.0, 100.0),
            radius: BorderRadius::default(),
        });
        rounded.push(DrawCommand::PushClip {
            bounds: Rect::new(0.0, 0.0, 200.0, 200.0),
            radius: BorderRadius::all(12.0),
        });
        rounded.push(DrawCommand::DrawRect {
            bounds: Rect::new(-50.0, -50.0, 400.0, 400.0),
            color: Color::rgb(0, 255, 0),
        });
        rounded.push(DrawCommand::PopClip);
        rounded.push(DrawCommand::PopClip);

        let rounded_before = rounded.commands.clone();
        rounded.coalesce_redundant_clips();
        assert_eq!(
            rounded.commands, rounded_before,
            "non-zero radius inner clip must not be elided as a rectangular superset"
        );
    }
}
