use strata_layout::text::measure_text_bounds_styled_with_family;
use strata_layout::tree::LayoutNode;
use strata_primitives::atom::AtomId;
use strata_render::compositor::{Compositor, DrawCommand};
use strata_render::gpu_pipeline::UnifiedGpuCollector;
use strata_style::{FontStyle, FontWeight, TailwindEngine};

#[test]
fn test_truncate_span_in_wide_flex_does_not_clip_closing_paren_in_slug() {
    // 1. Wide flex container (280px, >100px free space) containing a shrink-wrapped truncate span.
    let parent_style = TailwindEngine::resolve_classes("flex items-center w-[280px] h-[36px] px-3");
    let span_style = TailwindEngine::resolve_classes("whitespace-nowrap truncate text-sm");

    let mut span = LayoutNode::with_text(span_style, "Terrain (0)".to_string());
    span.element_id = Some("truncate-label".to_string());

    let mut root = LayoutNode::new(parent_style);
    root.children.push(span);

    root.compute_layout(280.0, 36.0);

    let span_node = &root.children[0];
    assert!(
        span_node.geometry.content_box.width > 30.0
            && span_node.geometry.content_box.width < 180.0,
        "shrink-wrapped span width should fit text cleanly, got {}",
        span_node.geometry.content_box.width
    );

    // 2. Compile DisplayList and inspect PushClip bounds vs Slug glyph instances.
    let dl = Compositor::build_display_list(&root);
    let mut collector = UnifiedGpuCollector::new(280.0, 36.0);
    let frame = collector.collect_hardware_frame(&dl, None);

    assert!(
        !frame.text.buffer.instances.is_empty(),
        "Slug pipeline should emit glyph instances for Terrain (0)"
    );

    // Verify every emitted glyph's right edge lies inside its clip rect (no 2-3px right clip).
    for inst in &frame.text.buffer.instances {
        let glyph_right = inst.bounds[2];
        let clip_right = inst.clip_rect[2];
        assert!(
            glyph_right <= clip_right + 0.5,
            "closing glyph must not be clipped by its own shrink-wrapped truncate box: glyph_right={glyph_right}, clip_right={clip_right}"
        );
    }

    // 3. Also verify measured text width is pixel-snapped (ceil) in OpenType path.
    let (meas_w, _) = measure_text_bounds_styled_with_family(
        "Terrain (0)",
        14.0,
        1.2,
        None,
        false,
        AtomId::FONT_SANS,
        FontWeight::Normal,
        FontStyle::Normal,
    );
    assert_eq!(
        meas_w,
        meas_w.ceil(),
        "measured width must be ceil()-snapped to whole CSS pixels"
    );
}

#[test]
fn test_truncate_span_in_narrow_container_still_truncates_and_clips_tightly() {
    let parent_style = TailwindEngine::resolve_classes("flex items-center w-[48px] h-[36px]");
    let span_style = TailwindEngine::resolve_classes("whitespace-nowrap truncate text-sm w-[48px]");

    let span = LayoutNode::with_text(span_style, "Terrain (0) Extra Long Label".to_string());
    let mut root = LayoutNode::new(parent_style);
    root.children.push(span);

    root.compute_layout(48.0, 36.0);

    let span_node = &root.children[0];
    let rendered_text: String = span_node
        .line_boxes
        .iter()
        .flat_map(|l| l.text_fragments.iter().map(|f| f.text.as_str()))
        .collect();
    assert!(
        rendered_text.ends_with('\u{2026}'),
        "narrow truncate span should end with ellipsis, got {:?}",
        rendered_text
    );

    let dl = Compositor::build_display_list(&root);
    let max_clip_right = dl
        .commands()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCommand::PushClip { bounds, .. } => Some(bounds.x + bounds.width),
            _ => None,
        })
        .fold(0.0f32, f32::max);
    assert!(
        max_clip_right <= 48.5,
        "overflowing truncate clip must not expand past container width (48px), got {max_clip_right}"
    );
}
