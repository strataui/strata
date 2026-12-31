//! End-to-end regression tests for R1–R7 performance, incremental display-list patching,
//! signal-scoped reactive subtrees, size-invariant dirty-subtree layout, and profiler accuracy.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use strata::prelude::*;
use strata_layout::{
    NODE_HAS_ACTIVE_EFFECT, NODE_HAS_GROUP_HOVER_DESCENDANT, NODE_HAS_GROUP_MARKER,
    NODE_HAS_HOVER_BOUNDARY_LISTENER, NODE_HAS_HOVER_EFFECT, NODE_HAS_POINTER_MOVE_LISTENER,
    NODE_HOVER_AFFECTS_LAYOUT, NODE_INTERACTION_FLAGS_VALID,
};
use strata_platform::{PlatformEvent, WindowConfig};
use strata_render::compositor::DrawCommand;
use strata_render::scene3d::{Canvas3D, RetainedCameraUniforms, RetainedScene3D};

fn find_rect(runtime: &AppRuntime, id: &str) -> strata_layout::Rect {
    runtime
        .query_element_rect(id)
        .unwrap_or_else(|| panic!("expected element with id `{id}`"))
}

fn find_layout_node_by_id<'a>(
    bp: &NodeBlueprint,
    ln: &'a strata_layout::LayoutNode,
    target_id: &str,
) -> Option<&'a strata_layout::LayoutNode> {
    if let NodeBlueprint::Element {
        attributes,
        children,
        ..
    } = bp
    {
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key == "id" && value == target_id {
                    return Some(ln);
                }
            }
        }
        let mut flat = Vec::new();
        fn flatten<'b>(n: &'b NodeBlueprint, out: &mut Vec<&'b NodeBlueprint>) {
            match n {
                NodeBlueprint::Fragment(cs) => {
                    for c in cs {
                        flatten(c, out);
                    }
                }
                NodeBlueprint::Empty => {}
                other => out.push(other),
            }
        }
        for c in children {
            flatten(c, &mut flat);
        }
        for (i, child_bp) in flat.iter().enumerate() {
            if let Some(child_ln) = ln.children.get(i) {
                if let Some(found) = find_layout_node_by_id(child_bp, child_ln, target_id) {
                    return Some(found);
                }
            }
        }
    }
    None
}

// ============================================================================
// R1: Signal-aware DomListenerInvoked & HoverListenersPresent
// ============================================================================

#[test]
fn r1_noop_mousemove_and_hover_boundary_listeners_do_not_trigger_rebuilds() {
    let move_hits = Rc::new(Cell::new(0usize));
    let enter_hits = Rc::new(Cell::new(0usize));
    let leave_hits = Rc::new(Cell::new(0usize));

    let mh = Rc::clone(&move_hits);
    let eh = Rc::clone(&enter_hits);
    let lh = Rc::clone(&leave_hits);

    let view = rsx! {
        <div
            id="root"
            class="w-[600px] h-[300px] bg-[#111114] flex flex-row gap-[16px] p-[16px]"
            onmousemove={move |_| {
                // Deliberate no-op listener: touches zero signals and calls no mark_dirty().
                mh.set(mh.get() + 1);
            }}
        >
            <div
                id="card-a"
                class="w-[180px] h-[80px] bg-[#1e1e24] hover:bg-[#2d2d36]"
                onmouseenter={move |_| {
                    eh.set(eh.get() + 1);
                }}
                onmouseleave={move |_| {
                    lh.set(lh.get() + 1);
                }}
            >
                "Card A"
            </div>
            <div
                id="card-b"
                class="w-[180px] h-[80px] bg-[#1e1e24] hover:bg-[#2d2d36]"
            >
                "Card B"
            </div>
        </div>
    };

    let mut rt = AppRuntime::new(view, 600.0, 300.0, 1.0);
    rt.compile_display_list();
    let _ = strata_dom::take_dirty_signals();

    let rect_a = find_rect(&rt, "card-a");
    let rect_b = find_rect(&rt, "card-b");
    let full_rebuilds_before = rt.full_rebuilds_count();
    let layouts_before = rt.layout_compute_count();

    // Move onto card-a: fires onmouseenter + onmousemove (both no-op), should stay on HoverFastPath!
    rt.step_event(&PlatformEvent::MouseMove {
        x: rect_a.x + 20.0,
        y: rect_a.y + 20.0,
    });
    assert_eq!(enter_hits.get(), 1, "onmouseenter must still fire");
    assert_eq!(move_hits.get(), 1, "onmousemove must still fire");
    assert_eq!(
        rt.full_rebuilds_count(),
        full_rebuilds_before,
        "no-op onmouseenter/onmousemove must NOT force full rebuild"
    );
    assert_eq!(
        rt.layout_compute_count(),
        layouts_before,
        "no-op onmouseenter must NOT trigger layout recompute"
    );
    assert!(
        rt.last_hover_fast_path_used(),
        "no-op onmouseenter must stay on HoverFastPath instead of bailing out with HoverListenersPresent"
    );
    assert_eq!(
        rt.last_hover_fast_path_bailout(),
        None,
        "no-op hover listener must not record a HoverListenersPresent bailout"
    );

    // Move within card-a (same target): only no-op onmousemove fires -> step_event returns false
    // (no redraw or rebuild required).
    let needs_redraw = rt.step_event(&PlatformEvent::MouseMove {
        x: rect_a.x + 40.0,
        y: rect_a.y + 25.0,
    });
    assert_eq!(move_hits.get(), 2);
    assert!(
        !needs_redraw,
        "same-target no-op onmousemove must not request redraw or rebuild"
    );
    assert_eq!(rt.full_rebuilds_count(), full_rebuilds_before);

    // Leave card-a onto card-b: onmouseleave fires (no-op) -> still zero full rebuilds.
    rt.step_event(&PlatformEvent::MouseMove {
        x: rect_b.x + 20.0,
        y: rect_b.y + 20.0,
    });
    assert_eq!(leave_hits.get(), 1, "onmouseleave must still fire");
    assert_eq!(rt.full_rebuilds_count(), full_rebuilds_before);
    assert_eq!(rt.layout_compute_count(), layouts_before);
    assert!(rt.last_hover_fast_path_used());
}

#[test]
fn r1_signal_mutating_hover_and_move_listeners_still_trigger_dirty_rebuild() {
    let hovered_sig = Signal::new(false);
    let move_count = Signal::new(0u32);
    let hovered_sig_cb = hovered_sig.clone();
    let move_count_cb = move_count.clone();

    let view = rsx! {
        <div
            id="root"
            class="w-[400px] h-[200px] bg-[#111114]"
            onmousemove={move |_| {
                move_count_cb.set(move_count_cb.get() + 1);
            }}
        >
            <div
                id="trigger"
                class="w-[140px] h-[60px] bg-[#222228]"
                onmouseenter={move |_| {
                    hovered_sig_cb.set(true);
                }}
            >
                "Trigger"
            </div>
        </div>
    };

    let mut rt = AppRuntime::new(view, 400.0, 200.0, 1.0);
    rt.compile_display_list();
    let _ = strata_dom::take_dirty_signals();

    let trig = find_rect(&rt, "trigger");
    let redraw = rt.step_event(&PlatformEvent::MouseMove {
        x: trig.x + 10.0,
        y: trig.y + 10.0,
    });
    assert!(
        redraw,
        "signal-mutating onmousemove/onmouseenter must still mark frame dirty"
    );
    assert!(hovered_sig.get());
    assert_eq!(move_count.get(), 1);
    assert!(
        strata_dom::has_dirty_signals(),
        "signal mutation during listener must remain visible to reactive rebuild loop"
    );
    let _ = strata_dom::take_dirty_signals();
}

// ============================================================================
// R2: Precomputed interaction bitflags + single shared hit-test per MouseMove
// ============================================================================

#[test]
fn r2_interaction_bitflags_precomputed_and_shared_hit_test_consistent() {
    let view = rsx! {
        <div
            id="root"
            class="w-[600px] h-[300px] flex flex-row gap-[12px] p-[12px] bg-[#09090b]"
            onpointermove={move |_| {}}
        >
            <div
                id="paint-hover"
                class="w-[100px] h-[40px] bg-[#18181b] hover:bg-[#27272a] active:bg-[#3f3f46]"
                onmouseenter={move |_| {}}
            >
                "Paint"
            </div>
            <div
                id="layout-hover"
                class="w-[100px] h-[40px] bg-[#18181b] hover:w-[140px]"
            >
                "Layout"
            </div>
            <div
                id="group-parent"
                class="group w-[120px] h-[40px] bg-[#18181b] flex items-center"
            >
                <span id="group-child" class="text-[#a1a1aa] group-hover:text-[#ffffff]">
                    "Group"
                </span>
            </div>
            <div id="static-plain" class="w-[100px] h-[40px] bg-[#18181b]">
                "Static"
            </div>
        </div>
    };

    let mut rt = AppRuntime::new(view, 600.0, 300.0, 1.0);
    rt.compile_display_list();

    let root_ln = find_layout_node_by_id(&rt.root_blueprint, &rt.layout_root, "root").unwrap();
    assert_ne!(root_ln.interaction_flags & NODE_INTERACTION_FLAGS_VALID, 0);
    assert_ne!(root_ln.interaction_flags & NODE_HAS_POINTER_MOVE_LISTENER, 0);

    let paint_ln =
        find_layout_node_by_id(&rt.root_blueprint, &rt.layout_root, "paint-hover").unwrap();
    assert_ne!(paint_ln.interaction_flags & NODE_INTERACTION_FLAGS_VALID, 0);
    assert_ne!(paint_ln.interaction_flags & NODE_HAS_HOVER_EFFECT, 0);
    assert_eq!(paint_ln.interaction_flags & NODE_HOVER_AFFECTS_LAYOUT, 0);
    assert_ne!(paint_ln.interaction_flags & NODE_HAS_ACTIVE_EFFECT, 0);
    assert_ne!(
        paint_ln.interaction_flags & NODE_HAS_HOVER_BOUNDARY_LISTENER,
        0
    );

    let layout_ln =
        find_layout_node_by_id(&rt.root_blueprint, &rt.layout_root, "layout-hover").unwrap();
    assert_ne!(layout_ln.interaction_flags & NODE_HAS_HOVER_EFFECT, 0);
    assert_ne!(layout_ln.interaction_flags & NODE_HOVER_AFFECTS_LAYOUT, 0);

    let group_ln =
        find_layout_node_by_id(&rt.root_blueprint, &rt.layout_root, "group-parent").unwrap();
    assert_ne!(group_ln.interaction_flags & NODE_HAS_GROUP_MARKER, 0);
    assert_ne!(
        group_ln.interaction_flags & NODE_HAS_GROUP_HOVER_DESCENDANT,
        0
    );

    let static_ln =
        find_layout_node_by_id(&rt.root_blueprint, &rt.layout_root, "static-plain").unwrap();
    assert_ne!(static_ln.interaction_flags & NODE_INTERACTION_FLAGS_VALID, 0);
    assert_eq!(static_ln.interaction_flags & NODE_HAS_HOVER_EFFECT, 0);
    assert_eq!(static_ln.interaction_flags & NODE_HAS_ACTIVE_EFFECT, 0);

    // Shared visual hit-test must match across target_is_retained_canvas3d, cursor, and hover.
    let paint_rect = find_rect(&rt, "paint-hover");
    let px = paint_rect.x + 15.0;
    let py = paint_rect.y + 15.0;
    let shared_hit = rt.hit_test_visual_path(px, py);
    assert!(shared_hit.is_some(), "shared visual hit must resolve paint-hover");
    assert!(!rt.target_is_retained_canvas3d_with_hit(shared_hit.as_deref()));
    let _ = rt.resolved_cursor_at_with_hit(px, py, shared_hit.as_deref());
    assert!(rt.update_hover_with_hit(px, py, shared_hit));
    assert!(rt.last_hover_fast_path_used());
}

// ============================================================================
// R3 & R4: 2D paint-only scene3d_cache reuse, damage preservation & per-node slice patching
// ============================================================================

#[test]
fn r3_r4_in_document_hover_uses_inplace_node_patch_and_reuses_3d_scene_cache() {
    let retained = RetainedScene3D::new(RetainedCameraUniforms::default());
    let vp_canvas = Canvas3D::builder()
        .id("viewport-3d")
        .key("viewport-3d")
        .width(640.0)
        .height(480.0)
        .class("w-[640px] h-[480px]")
        .retained(retained.clone())
        .build();

    let view = rsx! {
        <div class="w-[960px] h-[480px] flex flex-row bg-[#09090b]">
            <div id="explorer" class="w-[320px] h-[480px] flex flex-col gap-[6px] p-[12px] bg-[#111114]">
                <div id="row-0" class="w-[296px] h-[36px] bg-[#18181b] hover:bg-[#27272a] rounded-[4px] flex items-center px-[8px]">
                    <span class="text-[#e4e4e7]">"Row 0"</span>
                </div>
                <div id="row-1" class="w-[296px] h-[36px] bg-[#18181b] hover:bg-[#27272a] rounded-[4px] flex items-center px-[8px]">
                    <span class="text-[#e4e4e7]">"Row 1"</span>
                </div>
                <div id="row-2" class="w-[296px] h-[36px] bg-[#18181b] hover:bg-[#27272a] rounded-[4px] flex items-center px-[8px]">
                    <span class="text-[#e4e4e7]">"Row 2"</span>
                </div>
            </div>
            {vp_canvas}
        </div>
    };

    let mut rt = AppRuntime::new(view, 960.0, 480.0, 1.0);
    rt.compile_display_list();
    rt.acknowledge_retained_3d_presented();

    let vp_count_before = rt
        .display_list
        .commands()
        .iter()
        .filter(|c| matches!(c, DrawCommand::DrawViewport3D { .. }))
        .count();
    assert_eq!(vp_count_before, 1);

    let r0 = find_rect(&rt, "row-0");
    let r1 = find_rect(&rt, "row-1");
    let node_patches_before = rt.node_display_list_patches();
    let layouts_before = rt.layout_compute_count();

    // Hover non-portal document row-0.
    let changed = rt.update_hover(r0.x + 20.0, r0.y + 16.0);
    assert!(changed);
    assert_eq!(rt.layout_compute_count(), layouts_before);
    assert!(
        rt.last_repaint_was_2d_paint_only(),
        "R3: non-portal 2D hover must set last_repaint_was_2d_paint_only() == true for scene3d_cache reuse"
    );
    assert!(
        !rt.last_repaint_was_portal_only(),
        "in-document hover is not portal-only, yet still qualifies for 2D paint-only 3D reuse"
    );
    assert!(
        rt.node_display_list_patches() > node_patches_before,
        "R4: hovering a document row must hit per-node display-list slice patching"
    );
    assert_eq!(
        rt.last_display_list_patch_mode(),
        "InPlaceNode",
        "equal-length bg color hover swap must use zero-splice InPlaceNode overwrite"
    );

    // Tight localized damage rect must cover only row-0 (never full 960x480 window).
    let damage = rt
        .take_pending_overlay_damage_rects()
        .expect("R3/R4: hover must produce localized damage_rects");
    assert!(!damage.is_empty());
    let total_area: f32 = damage.iter().map(|d| d.width * d.height).sum();
    assert!(
        total_area < 960.0 * 480.0 * 0.15,
        "hover damage area ({total_area}) must stay tightly bounded around row-0"
    );

    // Move hover from row-0 to row-1 -> patches both old and new node slices in place!
    let prev_patches = rt.node_display_list_patches();
    assert!(rt.update_hover(r1.x + 20.0, r1.y + 16.0));
    assert!(rt.last_repaint_was_2d_paint_only());
    assert!(rt.node_display_list_patches() > prev_patches);
    assert_eq!(rt.last_display_list_patch_mode(), "InPlaceNode");

    // 3D viewport draw command remains completely intact.
    let vp_count_after = rt
        .display_list
        .commands()
        .iter()
        .filter(|c| matches!(c, DrawCommand::DrawViewport3D { .. }))
        .count();
    assert_eq!(vp_count_after, 1);
}

#[test]
fn r4_portal_56_item_dropdown_hover_patches_only_affected_item_slice() {
    let items: Vec<NodeBlueprint> = (0..56)
        .map(|i| {
            let item_id = format!("dd-item-{i}");
            let label = format!("Action Item #{i}");
            rsx! {
                <div
                    id={item_id}
                    class="w-[220px] h-[28px] bg-[#18181b] hover:bg-[#2563eb] px-[8px] flex items-center"
                >
                    <span class="text-[12px] text-[#f4f4f5]">{label}</span>
                </div>
            }
            .root
        })
        .collect();

    let portal = create_portal(rsx! {
        <div
            id="dd-menu"
            class="fixed left-[40px] top-[40px] w-[228px] h-[420px] overflow-y-auto bg-[#18181b] border border-[#27272a] p-[4px] flex flex-col gap-[2px]"
        >
            {NodeBlueprint::Fragment(items)}
        </div>
    });

    let view = rsx! {
        <div class="w-[800px] h-[600px] bg-[#09090b]">
            <div id="bg-doc" class="w-[400px] h-[400px] bg-[#111114]">"Document"</div>
            {portal}
        </div>
    };

    let mut rt = AppRuntime::new(view, 800.0, 600.0, 1.0);
    rt.compile_display_list();

    let item3 = find_rect(&rt, "dd-item-3");
    let item4 = find_rect(&rt, "dd-item-4");
    let node_patches_0 = rt.node_display_list_patches();
    let portal_patches_0 = rt.portal_display_list_patches();

    assert!(rt.update_hover(item3.x + 20.0, item3.y + 12.0));
    assert!(
        rt.node_display_list_patches() > node_patches_0,
        "R4: hovering 1 item inside a 56-item <Portal> must patch just that item's node slice"
    );
    assert!(
        rt.portal_display_list_patches() > portal_patches_0,
        "R4: portal-contained node patch must also maintain portal_display_list_patches telemetry"
    );
    assert!(rt.last_repaint_was_portal_only());
    assert!(rt.last_repaint_was_2d_paint_only());
    assert_eq!(rt.last_display_list_patch_mode(), "InPlaceNode");

    // Cross from item 3 to item 4: still O(1) InPlaceNode patch for only those 2 items.
    let node_patches_1 = rt.node_display_list_patches();
    assert!(rt.update_hover(item4.x + 20.0, item4.y + 12.0));
    assert!(rt.node_display_list_patches() > node_patches_1);
    assert!(rt.last_repaint_was_portal_only());
    assert!(rt.last_repaint_was_2d_paint_only());
}

#[test]
fn r3_fallback_compile_preserves_damage_rects_and_2d_paint_only_flag() {
    // Use a transition-colors hover where a fallback compile would previously wipe damage rects.
    let view = rsx! {
        <div class="w-[600px] h-[400px] bg-[#09090b] p-[20px]">
            <button
                id="btn-trans"
                class="w-[140px] h-[36px] bg-[#27272a] hover:bg-[#3b82f6] transition-colors duration-200"
            >
                "Transition"
            </button>
        </div>
    };

    let mut rt = AppRuntime::new(view, 600.0, 400.0, 1.0);
    rt.compile_display_list();
    let btn = find_rect(&rt, "btn-trans");

    assert!(rt.update_hover(btn.x + 20.0, btn.y + 15.0));
    assert!(rt.last_repaint_was_2d_paint_only());
    let _ = rt.take_pending_overlay_damage_rects();

    // Advance CSS transition mid-flight (paint-only animation tick).
    rt.advance_animations(Duration::from_millis(100));
    assert!(
        rt.last_repaint_was_2d_paint_only(),
        "R3: mid-flight color transition tick must remain 2D paint-only for 3D cache reuse"
    );
    let anim_damage = rt
        .take_pending_overlay_damage_rects()
        .expect("R3: mid-flight color transition must preserve tight damage_rects");
    assert!(!anim_damage.is_empty());
    let area: f32 = anim_damage.iter().map(|r| r.width * r.height).sum();
    assert!(
        area < 600.0 * 400.0 * 0.25,
        "transition damage area ({area}) must stay localized around the button"
    );
}

// ============================================================================
// R5: Dirty-subtree layout (MutatedInFlow), memo_view & O(1) stylesheet checks
// ============================================================================

#[test]
fn r5_mutated_in_flow_inside_scrollable_pane_uses_isolated_boundary_layout() {
    let build_view = |label: &str| {
        let rows: Vec<NodeBlueprint> = (0..25)
            .map(|i| {
                let text = if i == 3 {
                    label.to_string()
                } else {
                    format!("Static Inspector Item #{i}")
                };
                rsx! {
                    <div class="w-full h-[28px] px-[8px] flex items-center bg-[#18181b]">
                        <span class="text-[12px] text-[#e4e4e7]">{text}</span>
                    </div>
                }
                .root
            })
            .collect();
        rsx! {
            <div class="w-[900px] h-[500px] flex flex-row bg-[#09090b]">
                <div id="left-pane" class="w-[260px] h-[500px] overflow-y-auto flex flex-col gap-[4px] p-[8px] bg-[#111114]">
                    {NodeBlueprint::Fragment(rows)}
                </div>
                <div id="right-pane" class="flex-1 min-w-0 h-[500px] overflow-hidden flex flex-col p-[16px] bg-[#141418]">
                    <div class="text-[14px] text-[#ffffff]">"Unrelated Sibling Pane"</div>
                    <div class="text-[12px] text-[#a1a1aa]">"Must not force root layout"</div>
                </div>
            </div>
        }
    };

    let mut rt = AppRuntime::new(build_view("Initial Label"), 900.0, 500.0, 1.0);
    rt.compile_display_list();

    // Scroll the left pane first to ensure R5 isolated relayout preserves scroll offsets too.
    assert!(
        rt.scroll_to_by_id("left-pane", 0.0, 60.0),
        "precondition: scroll_to_by_id must scroll left-pane"
    );
    rt.compile_display_list();

    let full_root_layouts_before = rt
        .layout_compute_count()
        .saturating_sub(rt.isolated_boundary_layouts);
    let isolated_before = rt.isolated_boundary_layouts;
    let scroll_y_before = rt
        .scroll_offsets
        .values()
        .map(|&(_, y)| y)
        .fold(0.0_f32, f32::max)
        .max(rt.scroll_offset_by_id("left-pane").1);
    assert!(
        scroll_y_before > 0.0,
        "precondition: left-pane must be scrolled before isolated relayout"
    );

    // Mutate one row inside the clipped/scrollable size-invariant pane.
    rt.update_view(build_view("Updated Label"));

    assert_eq!(
        rt.isolated_boundary_layouts,
        isolated_before + 1,
        "R5: mutation must be promoted to size-invariant boundary isolated relayout"
    );
    assert_eq!(
        rt.layout_compute_count()
            .saturating_sub(rt.isolated_boundary_layouts),
        full_root_layouts_before,
        "R5: in-flow mutation inside fixed/clipped scrollable pane must NOT trigger full-root compute_layout"
    );
    let right_pane =
        find_layout_node_by_id(&rt.root_blueprint, &rt.layout_root, "right-pane").unwrap();
    assert!(
        right_pane.layout_cache.is_valid,
        "R5: sibling right-pane layout cache must remain valid during left-pane isolated relayout"
    );
    let scroll_y_after = rt
        .scroll_offsets
        .values()
        .map(|&(_, y)| y)
        .fold(0.0_f32, f32::max)
        .max(rt.scroll_offset_by_id("left-pane").1);
    assert!(
        scroll_y_after > 0.0,
        "R5: left-pane scroll offset must be preserved across isolated relayout"
    );
    let has_updated_label = rt.display_list.commands().iter().any(|cmd| match cmd {
        DrawCommand::DrawText { text, .. } => text.contains("Updated Label"),
        DrawCommand::DrawTextFragments { fragments, .. } => {
            fragments.iter().any(|f| f.text.contains("Updated Label"))
        }
        _ => false,
    });
    assert!(
        has_updated_label,
        "R5: display list must contain 'Updated Label' after isolated relayout"
    );
    assert!(rt.last_update_reconciled());
}

#[test]
fn r5_memo_view_skips_unrelated_rerender_and_tracks_signal_reads() {
    clear_memo_views();

    let sig_a = Signal::new(1i32);
    let sig_b = Signal::new(100i32);
    let pane_a_renders = Rc::new(Cell::new(0usize));
    let pane_b_renders = Rc::new(Cell::new(0usize));

    let make_root = || {
        let a_cnt = Rc::clone(&pane_a_renders);
        let b_cnt = Rc::clone(&pane_b_renders);
        let sa = sig_a.clone();
        let sb = sig_b.clone();
        let pane_a = memo_view("r5-pane-a", move || {
            a_cnt.set(a_cnt.get() + 1);
            let v = sa.get();
            rsx! {
                <div id="pane-a" class="w-[200px] h-[60px] bg-[#18181b]">
                    {format!("Pane A: {v}")}
                </div>
            }
        });
        let pane_b = memo_view("r5-pane-b", move || {
            b_cnt.set(b_cnt.get() + 1);
            let v = sb.get();
            rsx! {
                <div id="pane-b" class="w-[200px] h-[60px] bg-[#18181b]">
                    {format!("Pane B: {v}")}
                </div>
            }
        });
        rsx! {
            <div class="w-[500px] h-[100px] flex flex-row gap-[8px]">
                {pane_a}
                {pane_b}
            </div>
        }
    };

    let mut rt = AppRuntime::new(make_root(), 500.0, 100.0, 1.0);
    rt.compile_display_list();
    assert_eq!(pane_a_renders.get(), 1);
    assert_eq!(pane_b_renders.get(), 1);

    // Mutate only sig_a -> pane_b closure must NOT re-run, and pane_b reconciles in O(1) via stamp!
    sig_a.set(2);
    rt.update_view(make_root());
    assert_eq!(pane_a_renders.get(), 2, "pane_a tracks sig_a and must re-render");
    assert_eq!(
        pane_b_renders.get(),
        1,
        "R5: memo_view pane_b must skip view closure when only unrelated sig_a changed"
    );
    assert!(rt.last_update_reconciled());

    // Mutate only sig_b -> pane_a closure must NOT re-run!
    sig_b.set(200);
    rt.update_view(make_root());
    assert_eq!(pane_a_renders.get(), 2, "pane_a must remain cached");
    assert_eq!(pane_b_renders.get(), 2, "pane_b must re-render on sig_b change");

    clear_memo_views();
}

#[test]
fn r5_stylesheet_invariance_fast_path_and_mutation_detection() {
    let build_view = |css: &str, text: &str| {
        let css_str = css.to_string();
        let text_str = text.to_string();
        rsx! {
            <div class="w-[400px] h-[200px]">
                <style>{css_str}</style>
                <div id="styled-box" class="custom-box w-[120px] h-[40px]">
                    {text_str}
                </div>
            </div>
        }
    };

    let css_v1 = ".custom-box { background-color: #ef4444; }";
    let css_v2 = ".custom-box { background-color: #22c55e; }";

    let mut rt = AppRuntime::new(build_view(css_v1, "Hello"), 400.0, 200.0, 1.0);
    rt.compile_display_list();
    let box_v1 = find_layout_node_by_id(&rt.root_blueprint, &rt.layout_root, "styled-box").unwrap();
    assert_eq!(
        box_v1.style.background_color,
        Some(strata_style::types::Color::rgb(239, 68, 68))
    );

    // Steady-state update with identical `<style>`: O(k) path/hash check passes cleanly.
    let full_before = rt.full_rebuilds_count();
    rt.update_view(build_view(css_v1, "World"));
    assert!(rt.last_update_reconciled());
    assert_eq!(rt.full_rebuilds_count(), full_before);

    // Mutate `<style>` text: O(k) hash check immediately catches the change and applies new CSS!
    rt.update_view(build_view(css_v2, "World"));
    let box_v2 = find_layout_node_by_id(&rt.root_blueprint, &rt.layout_root, "styled-box").unwrap();
    assert_eq!(
        box_v2.style.background_color,
        Some(strata_style::types::Color::rgb(34, 197, 94)),
        "R5: modifying <style> text must invalidate cached stylesheet and apply new rule"
    );
}

// ============================================================================
// R6 & R7: WindowConfig::with_gpu_2d + Profiler 0/0 fixes & split input_dispatch_us
// ============================================================================

#[test]
fn r6_window_config_gpu_2d_builder_sets_override() {
    let default_cfg = WindowConfig::default();
    assert_eq!(default_cfg.gpu_2d, None);
    let enabled_cfg = WindowConfig::default().with_gpu_2d(true);
    assert_eq!(enabled_cfg.gpu_2d, Some(true));
    let disabled_cfg = WindowConfig::default().with_gpu_2d(false);
    assert_eq!(disabled_cfg.gpu_2d, Some(false));
}

#[test]
fn r7_profiler_eliminates_zero_over_zero_blind_spots_and_splits_input_subphases() {
    let view = rsx! {
        <div class="w-[500px] h-[300px] bg-[#09090b] p-[12px]">
            <div id="hover-btn" class="w-[140px] h-[40px] bg-[#18181b] hover:bg-[#27272a]">
                "Hover"
            </div>
        </div>
    };

    let mut rt = AppRuntime::new(view, 500.0, 300.0, 1.0);
    rt.compile_display_list();

    // Case 1: Full-frame raster fallback where raster_us > 0 and tiles_total == 0,
    // and 3D work ran (wgpu_3d_submit > 0) with 0/0 cache counters -> MUST report 0.0%, never 100.0%!
    rt.record_raster_time(Duration::from_micros(1590));
    rt.record_wgpu_3d_submit_time(Duration::from_micros(1580));
    rt.set_last_overlay_only_reuse_3d(false);

    let fallback_rec = rt.finalize_frame_telemetry("Presented");
    assert_eq!(fallback_rec.tiles_total, 0);
    assert!(fallback_rec.raster_us >= 1590);
    assert_eq!(
        fallback_rec.tile_cache_hit_pct, 0.0,
        "R7: tiles_total == 0 with raster_us > 0 must report 0% hit rate (not 100%)"
    );
    assert_eq!(
        fallback_rec.scene3d_cache_hit_pct, 0.0,
        "R7: s3d_total == 0 with wgpu_3d_submit_us > 0 must report 0% hit rate (not 100%)"
    );
    assert!(!fallback_rec.overlay_only_reuse_3d);

    // Case 2: Hover MouseMove splits input_dispatch into hit_test, dom_listener, hover_restyle
    // and reports overlay_only_reuse_3d + display_list_patch_mode in FrameProfileRecord & summary.
    let btn = find_rect(&rt, "hover-btn");
    rt.step_event(&PlatformEvent::MouseMove {
        x: btn.x + 12.0,
        y: btn.y + 12.0,
    });
    rt.set_last_overlay_only_reuse_3d(true);
    let hover_rec = rt.finalize_frame_telemetry("Presented");
    assert!(hover_rec.overlay_only_reuse_3d);
    assert_eq!(hover_rec.display_list_patch_mode, "InPlaceNode");
    assert!(
        hover_rec.hit_test_us + hover_rec.dom_listener_us + hover_rec.hover_restyle_us
            <= hover_rec.input_dispatch_us.saturating_add(50),
        "R7: split input sub-phases should sum cleanly within input_dispatch_us"
    );

    let summary = rt.perf_profile_summary();
    assert!(summary.window_frames >= 2);
    assert!(summary.hit_test.max_us >= hover_rec.hit_test_us);
    assert!(summary.hover_restyle.max_us >= hover_rec.hover_restyle_us);
}

#[test]
fn f1_hover_fast_path_allows_overlay_only_reuse_3d_even_when_dl_gen_advances() {
    let view = rsx! {
        <div class="w-[500px] h-[300px] bg-[#09090b] p-[12px]">
            <div id="hover-btn" class="w-[140px] h-[40px] bg-[#18181b] hover:bg-[#27272a]">
                "Hover"
            </div>
        </div>
    };
    let mut rt = AppRuntime::new(view, 500.0, 300.0, 1.0);
    rt.compile_display_list();
    let gen0 = rt.display_list_generation();
    let btn = find_rect(&rt, "hover-btn");
    assert!(rt.update_hover(btn.x + 12.0, btn.y + 12.0));
    assert_ne!(rt.display_list_generation(), gen0);
    assert!(!rt.is_paint_dirty());
    assert!(rt.last_repaint_was_2d_paint_only());
    // Exact F1 gating predicate from gtk_draw.rs (without `&& !rebuild_done`).
    let dl_recompiled = false;
    let overlay_dirty = true;
    let dl_changed = true;
    let mcp_active = false;
    let eval = |retained_3d_changed: bool| {
        overlay_dirty
            && !retained_3d_changed
            && (!dl_recompiled
                || rt.last_repaint_was_2d_paint_only()
                || rt.last_repaint_was_portal_only()
                || (!dl_changed && mcp_active))
            && (rt.last_repaint_was_2d_paint_only()
                || rt.last_repaint_was_portal_only()
                || (!dl_changed && mcp_active))
    };
    assert!(eval(false));
    assert!(!eval(true));
}

#[test]
fn f2_node_slot_patches_cards_with_relative_and_absolute_badge_and_tooltip_uses_overlay_tail() {
    let view = rsx! {
        <div class="w-[500px] h-[300px] bg-[#09090b] p-[12px] flex flex-col gap-[8px]">
            <div id="card" class="group w-[200px] h-[48px] flex flex-row items-center bg-[#18181b] hover:bg-[#27272a]">
                <div class="relative w-[24px] h-[24px]">
                    <div id="badge" class="absolute top-[0px] left-[0px] w-[10px] h-[10px] bg-[#3b82f6] group-hover:bg-[#ef4444]" />
                </div>
                <span class="text-[#e4e4e7]">"Row"</span>
            </div>
            <div id="tip-a" title="First Tooltip" class="w-[100px] h-[28px] bg-[#18181b]">"A"</div>
            <div id="tip-b" title="Second Tooltip" class="w-[100px] h-[28px] bg-[#18181b]">"B"</div>
        </div>
    };
    let mut rt = AppRuntime::new(view, 500.0, 300.0, 1.0);
    rt.compile_display_list();
    let card = find_rect(&rt, "card");
    rt.step_event(&PlatformEvent::MouseMove {
        x: card.x + 10.0,
        y: card.y + 10.0,
    });
    assert!(
        matches!(
            rt.last_display_list_patch_mode(),
            "InPlaceNode" | "NodeSlice"
        ),
        "expected per-node patch for card with relative/absolute badge, got {}",
        rt.last_display_list_patch_mode()
    );
    let patched_cmds = rt.display_list.commands.clone();
    rt.compile_display_list();
    assert_eq!(
        patched_cmds.len(),
        rt.display_list.commands.len(),
        "patched DisplayList length must match fresh full compile"
    );

    // Moving between two titled elements before dwell expires must NOT recompile DisplayList.
    let tip_a = find_rect(&rt, "tip-a");
    let tip_b = find_rect(&rt, "tip-b");
    rt.step_event(&PlatformEvent::MouseMove {
        x: tip_a.x + 10.0,
        y: tip_a.y + 10.0,
    });
    let gen_before_tip_swap = rt.display_list_generation();
    rt.step_event(&PlatformEvent::MouseMove {
        x: tip_b.x + 10.0,
        y: tip_b.y + 10.0,
    });
    assert_eq!(
        rt.display_list_generation(),
        gen_before_tip_swap,
        "swapping hidden tooltip target before dwell must not trigger FullCompile"
    );
    assert!(rt.advance_clock(Duration::from_millis(600)) == rt.now());
    assert!(rt.poll_hover_tooltip());
    assert_eq!(rt.last_display_list_patch_mode(), "OverlayTail");
    assert!(rt.dismiss_hover_tooltip_and_repaint());
    assert_eq!(rt.last_display_list_patch_mode(), "OverlayTail");
}

#[cfg(feature = "mcp")]
#[test]
fn f4_mcp_move_pointer_uses_shared_r1_r2_r7_path_and_preserves_in_place_patch() {
    let move_calls = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let mc = move_calls.clone();
    let view = rsx! {
        <div class="w-[500px] h-[300px] bg-[#09090b] p-[12px]" onmousemove={move |_| { mc.set(mc.get() + 1); }}>
            <div id="hover-btn" class="w-[140px] h-[40px] bg-[#18181b] hover:bg-[#27272a]">
                "Hover"
            </div>
        </div>
    };
    let mut rt = AppRuntime::new(view, 500.0, 300.0, 1.0);
    rt.compile_display_list();
    let btn = find_rect(&rt, "hover-btn");
    let (needs_rebuild, needs_redraw) =
        rt.mcp_move_pointer_outcome(btn.x + 12.0, btn.y + 12.0, false);
    assert!(!needs_rebuild, "no-op onmousemove via MCP must not request rebuild");
    assert!(needs_redraw);
    assert!(!rt.is_paint_dirty(), "MCP hover must preserve in-place patch without forcing FullCompile");
    assert_eq!(move_calls.get(), 1);
    assert!(rt.frame_profile().hit_test > Duration::ZERO);
}

#[test]
fn f5_localized_mutation_with_stylesheet_and_paint_transition_stays_isolated() {
    let (count, set_count) = strata_dom::create_signal(0u32);
    let make_view = move || {
        let val = count.get();
        rsx! {
            <div class="w-[800px] h-[400px] flex flex-row bg-[#09090b]">
                <style>
                    ".row-btn { color: #e4e4e7; } .row-btn:hover { background-color: #27272a; } .other-btn:hover { color: #38bdf8; }"
                </style>
                <div class="w-[240px] h-[400px] overflow-y-auto flex flex-col">
                    <div id="anim-btn" class="w-[200px] h-[32px] bg-[#18181b] hover:bg-[#3f3f46] transition-colors duration-300">
                        "Animated"
                    </div>
                </div>
                <div class="flex-1 min-w-0 h-[400px] overflow-y-auto flex flex-col">
                    <div id="mut-label" class="row-btn w-[200px] h-[32px]">
                        {format!("Count: {val}")}
                    </div>
                </div>
            </div>
        }
    };
    let mut rt = AppRuntime::new(make_view(), 800.0, 400.0, 1.0);
    rt.compile_display_list();
    let anim_btn = find_rect(&rt, "anim-btn");
    rt.step_event(&PlatformEvent::MouseMove {
        x: anim_btn.x + 10.0,
        y: anim_btn.y + 10.0,
    });
    let full_layouts_before = rt.layout_compute_count();
    let isolated_before = rt.isolated_boundary_layouts;
    set_count.set(1);
    rt.update_view(make_view());
    assert!(rt.last_update_reconciled());
    assert!(
        rt.last_reconcile_stats().rebuilt_nodes <= 4,
        "expected localized rebuild, got {:?}",
        rt.last_reconcile_stats()
    );
    assert_eq!(
        rt.isolated_boundary_layouts,
        isolated_before + 1,
        "paint-only transition on sibling pane must not block isolated boundary layout (layouts before={full_layouts_before}, after={})",
        rt.layout_compute_count()
    );
}
