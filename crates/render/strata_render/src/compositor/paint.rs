use super::slots::SlotRecorder;
use super::{
    Canvas2DPaintSlot, Compositor, DisplayList, DrawCommand, NodePaintSlot, ScrollPaintSlot,
    ScrollbarOverlay,
};
use strata_layout::{LayoutNode, Rect};
use strata_primitives::geom::EdgeInsets;
use strata_style::types::{
    BorderCollapse, BorderRadius, BorderStyle, Display, Overflow, Position,
};

impl Compositor {
    pub(super) fn paint_node_box_decorations(node: &LayoutNode, list: &mut DisplayList) {
        let bounds = node.geometry.border_box;
        let border_radius = node.style.border_radius;
        let has_any_radius = border_radius.top_left > 0.0
            || border_radius.top_right > 0.0
            || border_radius.bottom_left > 0.0
            || border_radius.bottom_right > 0.0;
        let has_any_border_width = node.style.border_width.top > 0.0
            || node.style.border_width.right > 0.0
            || node.style.border_width.bottom > 0.0
            || node.style.border_width.left > 0.0;
        let draw_border_separately = node.style.border_style != BorderStyle::None
            && node.style.border_style != BorderStyle::Hidden
            && has_any_border_width
            && node.style.border_color.is_some()
            && !(node.style.display == Display::TableCell
                && node.style.border_collapse == BorderCollapse::Collapse);
        let rounded_border_color = if draw_border_separately
            || node.style.border_style == BorderStyle::None
            || node.style.border_style == BorderStyle::Hidden
        {
            None
        } else {
            node.style.border_color
        };

        // Outer Box Shadows (rendered behind background)
        for shadow in &node.style.box_shadow {
            if !shadow.inset {
                list.push(DrawCommand::DrawShadow {
                    bounds,
                    shadow: shadow.clone(),
                    border_radius,
                });
            }
        }

        // Solid / Rounded Background
        if let Some(bg_color) = node.style.background_color {
            if has_any_radius {
                list.push(DrawCommand::DrawRoundedRect {
                    bounds,
                    color: bg_color,
                    border_radius,
                    border_width: node.style.border_width,
                    border_color: rounded_border_color,
                });
            } else if bg_color.a > 0 {
                list.push(DrawCommand::DrawRect {
                    bounds,
                    color: bg_color,
                });
            }
        }

        // Gradient Background
        if let Some(ref grad) = node.style.background_gradient {
            match grad {
                strata_style::types::Gradient::Linear { angle_deg, stops } => {
                    list.push(DrawCommand::DrawLinearGradient {
                        bounds,
                        angle_deg: *angle_deg,
                        stops: stops.clone(),
                        border_radius,
                    });
                }
                strata_style::types::Gradient::Radial { center, stops } => {
                    list.push(DrawCommand::DrawRadialGradient {
                        bounds,
                        center: *center,
                        stops: stops.clone(),
                        border_radius,
                    });
                }
                strata_style::types::Gradient::Conic {
                    angle_deg,
                    center: _,
                    stops,
                } => {
                    list.push(DrawCommand::DrawLinearGradient {
                        bounds,
                        angle_deg: *angle_deg,
                        stops: stops.clone(),
                        border_radius,
                    });
                }
            }
        }

        // Inset Box Shadows (rendered over background)
        for shadow in &node.style.box_shadow {
            if shadow.inset {
                list.push(DrawCommand::DrawInsetShadow {
                    bounds,
                    shadow: shadow.clone(),
                    border_radius,
                });
            }
        }

        // Borders emitted independently so the style parser can resolve
        // solid, dashed, dotted, and double strokes.
        if draw_border_separately {
            if let Some(border_color) = node.style.border_color {
                list.push(DrawCommand::DrawBorder {
                    bounds,
                    widths: node.style.border_width,
                    color: border_color,
                    border_radius,
                    style: node.style.border_style,
                });
            }
        }

        // CSS outlines sit at the outside edge of the border box.
        if node.style.outline_width > 0.0 && node.style.outline_style != BorderStyle::None {
            if let Some(outline_color) = node.style.outline_color {
                let offset = node.style.outline_offset;
                let outline_radius = BorderRadius {
                    top_left: (border_radius.top_left + offset).max(0.0),
                    top_right: (border_radius.top_right + offset).max(0.0),
                    bottom_left: (border_radius.bottom_left + offset).max(0.0),
                    bottom_right: (border_radius.bottom_right + offset).max(0.0),
                };
                list.push(DrawCommand::DrawBorder {
                    bounds: Rect::new(
                        bounds.x - offset,
                        bounds.y - offset,
                        bounds.width + offset * 2.0,
                        bounds.height + offset * 2.0,
                    ),
                    widths: EdgeInsets::all(node.style.outline_width),
                    color: outline_color,
                    border_radius: outline_radius,
                    style: node.style.outline_style,
                });
            }
        }
    }

    pub(super) fn paint_node_foreground_content(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        slots: Option<&mut SlotRecorder<'_>>,
    ) {
        let bounds = node.geometry.border_box;

        // Embedded 3D viewport paints inside the content box at this exact CSS stacking-context layer.
        if let Some(ref handle) = node.scene_3d {
            let vp_bounds = if node.geometry.content_box.width > 0.0
                && node.geometry.content_box.height > 0.0
            {
                node.geometry.content_box
            } else {
                bounds
            };
            if vp_bounds.width > 0.0 && vp_bounds.height > 0.0 {
                // The payload is normally the `Arc<Scene3D>` itself, so this
                // is a refcount bump with no mesh copy.
                if let Ok(scene) =
                    std::sync::Arc::clone(&handle.0).downcast::<crate::scene3d::Scene3D>()
                {
                    list.push(DrawCommand::DrawViewport3D {
                        bounds: vp_bounds,
                        scene,
                    });
                } else if let Some(scene_arc) = handle
                    .0
                    .downcast_ref::<std::sync::Arc<crate::scene3d::Scene3D>>()
                {
                    list.push(DrawCommand::DrawViewport3D {
                        bounds: vp_bounds,
                        scene: std::sync::Arc::clone(scene_arc),
                    });
                } else if let Some(cmds) = handle
                    .0
                    .downcast_ref::<Vec<crate::canvas2d::CanvasCommand>>()
                {
                    list.push(DrawCommand::DrawCanvas2D {
                        bounds: vp_bounds,
                        commands: cmds.clone(),
                    });
                } else if let Some(cmds_arc) = handle
                    .0
                    .downcast_ref::<std::sync::Arc<Vec<crate::canvas2d::CanvasCommand>>>()
                {
                    list.push(DrawCommand::DrawCanvas2D {
                        bounds: vp_bounds,
                        commands: (**cmds_arc).clone(),
                    });
                } else if let Ok(paint_cb) = std::sync::Arc::clone(&handle.0)
                    .downcast::<crate::canvas2d::Canvas2DPaintCallback>()
                {
                    let css_vars = collect_css_vars_from_style(&node.style);
                    let commands =
                        paint_cb.paint_with_css_vars(vp_bounds.width, vp_bounds.height, &css_vars);
                    let cmd_idx = list.commands.len();
                    list.push(DrawCommand::DrawCanvas2D {
                        bounds: vp_bounds,
                        commands,
                    });
                    if let Some(recorder) = slots {
                        recorder.canvas2d.push(Canvas2DPaintSlot {
                            cmd_idx,
                            entity_id: node.entity_id,
                            bounds: vp_bounds,
                            callback: paint_cb,
                            css_vars,
                        });
                    }
                } else if let Some(gpu_cb) = handle
                    .0
                    .downcast_ref::<crate::custom_shader::GpuSurfaceCallback>()
                {
                    list.push(DrawCommand::DrawGpuSurface {
                        bounds: vp_bounds,
                        callback: gpu_cb.clone(),
                    });
                }
            }
        }

        // Replaced raster content paints inside the content box.
        if let Some(ref image) = node.image {
            let image_bounds = if node.geometry.content_box.width > 0.0
                && node.geometry.content_box.height > 0.0
            {
                node.geometry.content_box
            } else {
                bounds
            };
            list.push(DrawCommand::DrawImage {
                bounds: image_bounds,
                image: image.clone(),
                object_fit: node.style.object_fit,
            });
        }

        // Text content on this node
        if !node.line_boxes.is_empty() {
            let mut fragments = Vec::new();
            for line in &node.line_boxes {
                if let Some(c) = cull {
                    if line.bounds.height > 0.0
                        && (line.bounds.y > c.y + c.height
                            || line.bounds.y + line.bounds.height < c.y)
                    {
                        continue;
                    }
                }
                fragments.extend(line.text_fragments.clone());
            }
            if !fragments.is_empty() {
                list.push(DrawCommand::DrawTextFragments { fragments });
            }
        } else if let Some(ref text) = node.text {
            let font_size = node.style.font_size;
            let line_height = node.style.line_height;
            let font_weight = node.style.font_weight;
            let color = node.style.color;
            let is_nowrap = matches!(
                node.style.white_space,
                strata_style::types::WhiteSpace::NoWrap | strata_style::types::WhiteSpace::Pre
            );
            let is_monospace = strata_layout::is_monospace_family(node.style.font_family);
            let text_align = node.style.text_align;
            let effective_text_w = node
                .transition_content_width()
                .map_or(node.geometry.content_box.width, |tw| {
                    node.geometry.content_box.width.max(tw)
                });
            // If layout already determined this single-paragraph text fits on one line
            // within its content box, suppress renderer-side re-wrapping so minor
            // advance deltas between the layout measurer and GPU glyph advances
            // never split an auto-sized flex/inline label onto two lines.
            let single_line_w = if !is_nowrap && effective_text_w > 0.0 && !text.contains('\n') {
                Some(
                    strata_layout::text::measure_text_bounds_styled_with_family(
                        text,
                        font_size,
                        line_height,
                        None,
                        is_monospace,
                        node.style.font_family,
                        font_weight,
                        node.style.font_style,
                    )
                    .0,
                )
            } else {
                None
            };
            let fits_single_line = single_line_w.is_some_and(|tw| tw <= effective_text_w + 0.5);
            let treat_as_single_line = is_nowrap || fits_single_line;
            let bounds_width = if effective_text_w > 0.0 && !treat_as_single_line {
                Some(effective_text_w)
            } else {
                None
            };
            let scroll_x = node.geometry.scroll_offset.x;
            let scroll_y = node.geometry.scroll_offset.y;
            let is_top_aligned = matches!(
                node.style.white_space,
                strata_style::types::WhiteSpace::PreWrap
                    | strata_style::types::WhiteSpace::PreLine
                    | strata_style::types::WhiteSpace::Pre
            ) || scroll_y != 0.0
                || text.contains('\n');
            let bounds_height = if !is_top_aligned && node.geometry.content_box.height > 0.0 {
                Some(node.geometry.content_box.height)
            } else {
                None
            };
            let align_offset = if treat_as_single_line
                && node.geometry.content_box.width > 0.0
                && scroll_x == 0.0
                && !matches!(
                    text_align,
                    strata_style::types::TextAlign::Left | strata_style::types::TextAlign::Justify
                ) {
                let tw = single_line_w.unwrap_or_else(|| {
                    strata_layout::text::measure_text_bounds_styled_with_family(
                        text,
                        font_size,
                        line_height,
                        None,
                        is_monospace,
                        node.style.font_family,
                        font_weight,
                        node.style.font_style,
                    )
                    .0
                });
                match text_align {
                    strata_style::types::TextAlign::Center => {
                        ((node.geometry.content_box.width - tw) / 2.0).max(0.0)
                    }
                    strata_style::types::TextAlign::Right => {
                        (node.geometry.content_box.width - tw).max(0.0)
                    }
                    _ => 0.0,
                }
            } else {
                0.0
            };

            let clip_rect = if node.style.overflow_x != Overflow::Visible
                || node.style.overflow_y != Overflow::Visible
                || scroll_x != 0.0
                || scroll_y != 0.0
            {
                let mut c = if node.geometry.content_box.width > 0.0
                    && node.geometry.content_box.height > 0.0
                {
                    node.geometry.content_box
                } else {
                    bounds
                };
                let overhang_x = Self::non_overflowing_text_clip_overhang_x(node);
                if overhang_x > 0.0 {
                    c.width += overhang_x;
                }
                if c.width > 0.0 && c.height > 0.0 {
                    Some(c)
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(cr) = clip_rect {
                list.push(DrawCommand::PushClip {
                    bounds: cr,
                    radius: BorderRadius::all(0.0),
                });
            }
            list.push(DrawCommand::DrawText {
                origin: (
                    node.geometry.content_box.x + align_offset - scroll_x,
                    node.geometry.content_box.y - scroll_y,
                ),
                bounds_width,
                bounds_height,
                text_align,
                text: text.clone(),
                font_size,
                line_height,
                font_weight,
                color,
                is_monospace,
                font_family: node.style.font_family,
            });
            if clip_rect.is_some() {
                list.push(DrawCommand::PopClip);
            }
        }

        // SVG Vector Path & Text content on this node
        if !node.svg_items.is_empty() {
            for item in &node.svg_items {
                let fill = if item.fill_is_current_color {
                    Some(node.style.color)
                } else {
                    item.fill_color
                };
                let stroke = if item.stroke_is_current_color {
                    Some(node.style.color)
                } else {
                    item.stroke_color.or_else(|| {
                        if fill.is_none()
                            && item.fill_gradient.is_none()
                            && item.stroke_gradient.is_none()
                        {
                            Some(node.style.color)
                        } else {
                            None
                        }
                    })
                };
                if let Some(ref svg_text) = item.text {
                    if !svg_text.content.is_empty() {
                        let scale_x = if item.view_box.0 > 0.0 {
                            bounds.width / item.view_box.0
                        } else {
                            1.0
                        };
                        let scale_y = if item.view_box.1 > 0.0 {
                            bounds.height / item.view_box.1
                        } else {
                            1.0
                        };
                        let avg_scale = ((scale_x + scale_y) * 0.5).max(0.01);
                        let font_size = (svg_text.font_size * avg_scale).max(1.0);
                        let text_color = fill
                            .or_else(|| item.fill_gradient.as_ref().and_then(|g| g.fallback_color()))
                            .or(stroke)
                            .unwrap_or(node.style.color);
                        let est_w = svg_text.content.chars().count() as f32 * font_size * 0.56;
                        let anchor_dx = match svg_text.text_anchor {
                            strata_style::TextAlign::Center => -est_w * 0.5,
                            strata_style::TextAlign::Right => -est_w,
                            _ => 0.0,
                        };
                        let px = bounds.x + svg_text.x * scale_x + anchor_dx;
                        let py = bounds.y + svg_text.y * scale_y - font_size * 0.80;
                        list.push(DrawCommand::DrawText {
                            origin: (px, py),
                            bounds_width: None,
                            bounds_height: None,
                            text_align: strata_style::TextAlign::Left,
                            text: svg_text.content.clone(),
                            font_size,
                            line_height: font_size * 1.2,
                            font_weight: svg_text.font_weight,
                            color: text_color,
                            is_monospace: strata_layout::is_monospace_family(
                                node.style.font_family,
                            ),
                            font_family: node.style.font_family,
                        });
                    }
                }
                if !item.path_data.is_empty() {
                    list.push(DrawCommand::DrawSvgPath {
                        bounds,
                        path_data: item.path_data.clone(),
                        stroke_color: stroke,
                        fill_color: fill,
                        fill_gradient: item.fill_gradient.clone(),
                        stroke_gradient: item.stroke_gradient.clone(),
                        stroke_width: item.stroke_width,
                        stroke_linecap: item.stroke_linecap,
                        stroke_linejoin: item.stroke_linejoin,
                        stroke_dasharray: item.stroke_dasharray.clone(),
                        fill_rule: item.fill_rule,
                        view_box: item.view_box,
                    });
                }
            }
        } else if let Some(ref path_data) = node.svg_path {
            list.push(DrawCommand::DrawSvgPath {
                bounds,
                path_data: path_data.clone(),
                stroke_color: Some(node.style.color),
                fill_color: None,
                fill_gradient: None,
                stroke_gradient: None,
                stroke_width: 2.0,
                stroke_linecap: strata_layout::StrokeLineCap::Round,
                stroke_linejoin: strata_layout::StrokeLineJoin::Round,
                stroke_dasharray: Vec::new(),
                fill_rule: strata_layout::FillRule::NonZero,
                view_box: (24.0, 24.0),
            });
        }
    }

    /// Paints an in-flow non-stacking-context node and its recursive children.
    pub fn paint_node_content(node: &LayoutNode, list: &mut DisplayList) {
        Self::paint_node_content_culled(node, list, None);
    }

    /// Paints an in-flow non-stacking-context node with optional spatial viewport culling.
    pub fn paint_node_content_culled(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
    ) {
        Self::paint_node_content_guarded(node, list, cull, 0);
    }

    /// Paints an in-flow non-stacking-context node with optional spatial viewport culling and active recursion depth guard.
    pub fn paint_node_content_guarded(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        depth: usize,
    ) {
        Self::paint_node_content_inner(node, list, cull, false, &[], depth, None, false);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_node_content_inner(
        node: &LayoutNode,
        list: &mut DisplayList,
        cull: Option<Rect>,
        skip_hoisted: bool,
        scrollbars: &[ScrollbarOverlay],
        depth: usize,
        mut slots: Option<&mut SlotRecorder<'_>>,
        force_node_slot: bool,
    ) {
        if depth >= Self::MAX_COMPOSITOR_DEPTH {
            return;
        }
        if node.style.display == Display::None {
            return;
        }
        if node.style.content_visibility == strata_style::types::ContentVisibility::Hidden {
            return;
        }

        let bounds = node.geometry.border_box;
        let clips_overflow = node.style.overflow_x != Overflow::Visible
            || node.style.overflow_y != Overflow::Visible
            || node.transition_layout_width_px.is_some()
            || node.transition_layout_height_px.is_some();
        let border_radius = node.style.border_radius;
        let has_any_radius = border_radius.top_left > 0.0
            || border_radius.top_right > 0.0
            || border_radius.bottom_left > 0.0
            || border_radius.bottom_right > 0.0;
        let should_clip =
            clips_overflow || (has_any_radius && (node.image.is_some() || node.scene_3d.is_some()));

        let has_scroll_offset = !node.geometry.scroll_offset_applied_to_children
            && (node.geometry.scroll_offset.x != 0.0 || node.geometry.scroll_offset.y != 0.0);
        let child_cull = if clips_overflow
            && bounds.width > 0.0
            && bounds.height > 0.0
            && node.style.position != Position::Fixed
        {
            match cull {
                Some(c) => match bounds.intersect(c) {
                    Some(ic) => Some(ic),
                    None => return,
                },
                None => None,
            }
        } else {
            cull
        };
        let child_cull = if has_scroll_offset {
            child_cull.map(|mut c| {
                c.x += node.geometry.scroll_offset.x;
                c.y += node.geometry.scroll_offset.y;
                c
            })
        } else {
            child_cull
        };

        let is_visible = match cull {
            Some(c) => {
                if node.style.position == Position::Fixed {
                    true
                } else if bounds.width > 0.0 && bounds.height > 0.0 {
                    bounds.intersect(c).is_some()
                } else {
                    true
                }
            }
            None => true,
        };

        let record_scroll = is_visible
            && slots.is_some()
            && node.entity_id.is_valid()
            && !node.is_top_layer
            && Self::has_scrollbar(node, scrollbars)
            && !Self::subtree_has_hoisted_descendants(node);
        let record_node = is_visible
            && slots.is_some()
            && node.entity_id.is_valid()
            && !node.is_top_layer
            && node.scene_3d.is_none()
            && (force_node_slot || Self::should_record_node_paint_slot(node))
            && !Self::has_scrollbar(node, scrollbars)
            && (!skip_hoisted || !Self::subtree_has_escaping_descendants(node, scrollbars));
        let slot_start = if record_scroll || record_node {
            Some(list.commands.len())
        } else {
            None
        };

        if is_visible {
            Self::paint_node_box_decorations(node, list);

            if should_clip {
                let mut clip_bounds = if clips_overflow
                    && node.geometry.padding_box.width > 0.0
                    && node.geometry.padding_box.height > 0.0
                {
                    node.geometry.padding_box
                } else {
                    bounds
                };
                let overhang_x = Self::non_overflowing_text_clip_overhang_x(node);
                if overhang_x > 0.0 {
                    clip_bounds.width += overhang_x;
                }
                list.push(DrawCommand::PushClip {
                    bounds: clip_bounds,
                    radius: border_radius,
                });
            }

            Self::paint_node_foreground_content(node, list, cull, slots.as_deref_mut());
        }

        if has_scroll_offset {
            let mat = strata_primitives::geom::Matrix4x4::translation(
                -node.geometry.scroll_offset.x,
                -node.geometry.scroll_offset.y,
                0.0,
            );
            list.push(DrawCommand::PushTransform { matrix: mat });
        }

        let has_line_boxes = !node.line_boxes.is_empty();
        let parent_display = node.style.display;
        for child in &node.children {
            if child.is_top_layer || child.style.display == Display::None {
                continue;
            }
            if has_line_boxes
                && (child.text.is_some()
                    || (matches!(child.style.display, Display::Inline)
                        && !Self::inline_has_paintable_non_text_content(child)))
            {
                continue;
            }

            let child_is_sc = child.establishes_stacking_context_in(Some(parent_display), false);
            if skip_hoisted && (child_is_sc || child.style.position != Position::Static) {
                continue;
            }

            // In-flow child culling check: if child is strictly outside the cull rect, skip it
            if let Some(c) = child_cull {
                if child.style.position == Position::Static {
                    if child.geometry.border_box.y > c.y + c.height {
                        continue;
                    }
                    if child.geometry.border_box.height > 0.0
                        && child.geometry.border_box.y + child.geometry.border_box.height < c.y
                    {
                        continue;
                    }
                }
            }

            if child_is_sc {
                Self::paint_stacking_context_guarded_with_scrollbars(
                    child,
                    list,
                    child_cull,
                    scrollbars,
                    depth + 1,
                );
            } else {
                Self::paint_node_content_inner(
                    child,
                    list,
                    child_cull,
                    skip_hoisted,
                    scrollbars,
                    depth + 1,
                    slots.as_deref_mut(),
                    false,
                );
            }
        }

        // Collapsed table boundaries paint once above cell content.
        Self::paint_collapsed_table_grid(node, list);

        if has_scroll_offset {
            list.push(DrawCommand::PopTransform);
        }

        if should_clip && is_visible {
            list.push(DrawCommand::PopClip);
        }

        if !skip_hoisted && is_visible {
            Self::emit_node_scrollbar(node, list, scrollbars);
        }

        if let (Some(start), Some(recorder)) = (slot_start, slots) {
            let end = list.commands.len();
            if record_scroll {
                let clip_bounds = if clips_overflow
                    && node.geometry.padding_box.width > 0.0
                    && node.geometry.padding_box.height > 0.0
                {
                    node.geometry.padding_box
                } else {
                    bounds
                };
                recorder.scroll.push(ScrollPaintSlot {
                    entity_id: node.entity_id,
                    start,
                    end,
                    thumb_cmd_idx: None,
                    clip_bounds,
                    clip_radius: border_radius,
                    is_stacking_context: false,
                    cull,
                    root_cull: cull,
                    inherited_steps: Vec::new(),
                    skip_hoisted,
                    depth,
                });
            }
            if record_node {
                recorder.nodes.push(NodePaintSlot {
                    entity_id: node.entity_id,
                    start,
                    end,
                    is_stacking_context: false,
                    cull,
                    root_cull: cull,
                    inherited_steps: Vec::new(),
                    skip_hoisted,
                    depth,
                });
            }
        }
    }
}

fn collect_css_vars_from_style(style: &strata_style::ComputedStyle) -> Vec<(String, String)> {
    let Some(ref map) = style.custom_properties else {
        return Vec::new();
    };
    let mut vars = Vec::with_capacity(map.len());
    for &(k_atom, v_atom) in map.iter() {
        if let (Some(k), Some(v)) = (
            strata_primitives::atom::resolve(k_atom),
            strata_primitives::atom::resolve(v_atom),
        ) {
            vars.push((k, v));
        }
    }
    vars
}
