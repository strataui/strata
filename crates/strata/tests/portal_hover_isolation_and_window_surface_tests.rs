//! Integration tests covering:
//! - Opaque frameless resize under `WindowDecoration::ClientSideDecorations` without RGBA visuals
//! - Preferring `wgpu::CompositeAlphaMode::Opaque` on non-transparent surfaces
//! - Isolating Top-Layer `<Portal>` hover dirty regions and avoiding full-document / 3D-viewport
//!   repaints during modal chrome hover and CSS hover transitions.

use std::time::Duration;
use strata::prelude::*;
use strata_platform::{WindowConfig, WindowDecoration};
use strata_render::compositor::DrawCommand;
use strata_render::scene3d::{Canvas3D, RetainedCameraUniforms, RetainedScene3D};

fn find_rect(runtime: &AppRuntime, id: &str) -> strata_layout::Rect {
    runtime
        .query_element_rect(id)
        .unwrap_or_else(|| panic!("expected element with id `{id}`"))
}

fn count_viewport_3d_commands(runtime: &AppRuntime) -> usize {
    runtime
        .display_list
        .commands()
        .iter()
        .filter(|c| matches!(c, DrawCommand::DrawViewport3D { .. }))
        .count()
}

#[test]
fn csd_enables_frameless_resize_while_remaining_opaque() {
    let csd = WindowConfig {
        decoration: WindowDecoration::ClientSideDecorations,
        resizable: true,
        transparent: false,
        ..Default::default()
    };
    assert!(
        csd.supports_frameless_resize(),
        "ClientSideDecorations must support frameless resize without requiring FramelessTransparent"
    );
    assert!(
        !csd.uses_transparent_surface(),
        "ClientSideDecorations must stay opaque when transparent == false"
    );

    let frameless_rgba = WindowConfig {
        decoration: WindowDecoration::FramelessTransparent,
        resizable: true,
        transparent: false,
        ..Default::default()
    };
    assert!(frameless_rgba.supports_frameless_resize());
    assert!(frameless_rgba.uses_transparent_surface());

    let native = WindowConfig {
        decoration: WindowDecoration::NativeOs,
        resizable: true,
        transparent: false,
        ..Default::default()
    };
    assert!(!native.supports_frameless_resize());
    assert!(!native.uses_transparent_surface());
}

#[test]
fn non_transparent_wgpu_surfaces_prefer_composite_alpha_opaque() {
    let caps = strata_render::wgpu::SurfaceCapabilities {
        formats: vec![strata_render::wgpu::TextureFormat::Bgra8Unorm],
        present_modes: vec![strata_render::wgpu::PresentMode::Fifo],
        alpha_modes: vec![
            strata_render::wgpu::CompositeAlphaMode::PreMultiplied,
            strata_render::wgpu::CompositeAlphaMode::Inherit,
            strata_render::wgpu::CompositeAlphaMode::Opaque,
        ],
        usages: strata_render::wgpu::TextureUsages::RENDER_ATTACHMENT,
    };

    assert_eq!(
        strata_platform::select_wgpu_alpha_mode(false, &caps),
        strata_render::wgpu::CompositeAlphaMode::Opaque,
        "opaque windows must select CompositeAlphaMode::Opaque over alpha-compositing modes"
    );
    assert_eq!(
        strata_platform::select_wgpu_alpha_mode(true, &caps),
        strata_render::wgpu::CompositeAlphaMode::PreMultiplied,
        "explicitly transparent windows must retain an alpha-compositing mode"
    );
}

#[test]
fn portal_modal_hover_patches_only_portal_slot_and_emits_tight_damage_over_3d_viewport() {
    let retained = RetainedScene3D::new(RetainedCameraUniforms::default());
    let vp_canvas = Canvas3D::builder()
        .id("main-3d-viewport")
        .key("main-3d-viewport")
        .width(960.0)
        .height(640.0)
        .class("w-[960px] h-[640px]")
        .retained(retained.clone())
        .build();

    let modal_portal = create_portal(rsx! {
        <div
            id="modal-backdrop"
            data-portal-backdrop="true"
            class="fixed inset-0 bg-[#000000]/60 flex items-center justify-center"
        >
            <div
                id="modal-card"
                class="w-[420px] h-[180px] bg-[#18181b] border border-[#27272a] rounded-[8px] p-[20px] flex flex-col justify-between"
            >
                <div id="modal-title" class="text-[16px] text-[#f4f4f5]">"Confirm Action"</div>
                <div class="flex flex-row justify-between items-center w-full">
                    <button
                        id="btn-cancel"
                        class="w-[120px] h-[36px] bg-[#27272a] hover:bg-[#3f3f46] rounded-[6px] flex items-center justify-center"
                    >
                        <span id="btn-cancel-label" class="text-[13px] text-[#e4e4e7]">"Cancel"</span>
                    </button>
                    <button
                        id="btn-confirm"
                        class="w-[120px] h-[36px] bg-[#dc2626] hover:bg-[#ef4444] rounded-[6px] flex items-center justify-center"
                    >
                        <span id="btn-confirm-label" class="text-[13px] text-[#ffffff]">"Confirm"</span>
                    </button>
                </div>
            </div>
        </div>
    });

    let view = rsx! {
        <div class="relative w-[960px] h-[640px] bg-[#09090b]">
            {vp_canvas}
            {modal_portal}
        </div>
    };

    let mut runtime = AppRuntime::new(view, 960.0, 640.0, 1.0);
    runtime.compile_display_list();
    runtime.acknowledge_retained_3d_presented();

    assert_eq!(count_viewport_3d_commands(&runtime), 1);
    let initial_layouts = runtime.layout_compute_count();
    let initial_patches = runtime.portal_display_list_patches();
    let initial_doc_prefix_len = runtime
        .display_list
        .commands()
        .iter()
        .position(|c| matches!(c, DrawCommand::DrawViewport3D { .. }))
        .expect("DrawViewport3D present in document display list");

    let title_rect = find_rect(&runtime, "modal-title");
    let cancel_rect = find_rect(&runtime, "btn-cancel");
    let cancel_label_rect = find_rect(&runtime, "btn-cancel-label");
    let confirm_rect = find_rect(&runtime, "btn-confirm");

    // 1. Moving across static modal chrome causes zero repaints and zero portal patches.
    let static_dirty = runtime.update_hover(
        title_rect.x + title_rect.width * 0.5,
        title_rect.y + title_rect.height * 0.5,
    );
    assert!(
        !static_dirty,
        "hovering non-interactive modal title must not trigger repaint"
    );
    assert_eq!(runtime.portal_display_list_patches(), initial_patches);

    // 2. Hovering onto Cancel button's outer padding triggers portal-only slot patch + tight damage.
    let enter_cancel = runtime.update_hover(cancel_rect.x + 4.0, cancel_rect.y + 4.0);
    assert!(enter_cancel, "entering hoverable modal button must repaint");
    assert!(
        runtime.last_hover_fast_path_used(),
        "modal button hover must stay on fast hover path (bailout: {:?})",
        runtime.last_hover_fast_path_bailout()
    );
    assert_eq!(
        runtime.layout_compute_count(),
        initial_layouts,
        "portal chrome hover must never re-run layout"
    );
    assert_eq!(
        runtime.portal_display_list_patches(),
        initial_patches + 1,
        "portal hover must splice ONLY the portal display-list slot"
    );
    assert!(
        runtime.last_repaint_was_portal_only(),
        "repaint must be attributed as portal-only so 3D viewports reuse their cached target"
    );
    assert!(
        !runtime.poll_retained_3d_dirty(),
        "hovering modal chrome must never mark underlying retained 3D scene dirty"
    );

    let dmg_enter = runtime
        .take_pending_overlay_damage_rects()
        .expect("portal hover must emit tight localized overlay damage rects");
    assert_eq!(dmg_enter.len(), 1);
    assert!(
        dmg_enter[0].width < 200.0 && dmg_enter[0].height < 80.0,
        "damage rect must be tightly scoped to the hovered button, got {:?}",
        dmg_enter[0]
    );

    // 3. Moving from Cancel's padding onto its child <span> label keeps Cancel hovered: ZERO repaint.
    let gen_before_inner = runtime.display_list_generation();
    let patches_before_inner = runtime.portal_display_list_patches();
    let move_to_label = runtime.update_hover(
        cancel_label_rect.x + cancel_label_rect.width * 0.5,
        cancel_label_rect.y + cancel_label_rect.height * 0.5,
    );
    assert!(
        !move_to_label,
        "moving from hovered button padding onto its static child label must not trigger a repaint"
    );
    assert_eq!(runtime.display_list_generation(), gen_before_inner);
    assert_eq!(runtime.portal_display_list_patches(), patches_before_inner);

    // 4. Moving from Cancel directly to Confirm patches only the portal slot and emits 2 disjoint rects.
    let switch_to_confirm = runtime.update_hover(
        confirm_rect.x + confirm_rect.width * 0.5,
        confirm_rect.y + confirm_rect.height * 0.5,
    );
    assert!(switch_to_confirm);
    assert_eq!(runtime.portal_display_list_patches(), initial_patches + 2);
    assert!(runtime.last_repaint_was_portal_only());
    assert_eq!(runtime.layout_compute_count(), initial_layouts);
    let dmg_switch = runtime
        .take_pending_overlay_damage_rects()
        .expect("switching between two modal buttons must emit two disjoint damage rects");
    assert_eq!(
        dmg_switch.len(),
        2,
        "disjoint Cancel and Confirm buttons must remain two localized rects, got {:?}",
        dmg_switch
    );

    // Underlying 3D viewport command in the document prefix must remain completely intact.
    assert_eq!(count_viewport_3d_commands(&runtime), 1);
    assert_eq!(
        runtime
            .display_list
            .commands()
            .iter()
            .position(|c| matches!(c, DrawCommand::DrawViewport3D { .. })),
        Some(initial_doc_prefix_len)
    );
}

#[test]
fn portal_hover_css_transition_ticks_patch_only_portal_slot() {
    let retained = RetainedScene3D::new(RetainedCameraUniforms::default());
    let vp_canvas = Canvas3D::builder()
        .id("bg-3d")
        .key("bg-3d")
        .width(800.0)
        .height(600.0)
        .class("w-[800px] h-[600px]")
        .retained(retained)
        .build();

    let modal_portal = create_portal(rsx! {
        <div class="fixed inset-0 flex items-center justify-center">
            <button
                id="animated-modal-btn"
                class="w-[140px] h-[40px] bg-[#27272a] hover:bg-[#3b82f6] transition-colors duration-200"
            >
                "Continue"
            </button>
        </div>
    });

    let view = rsx! {
        <div class="relative w-[800px] h-[600px] bg-[#09090b]">
            {vp_canvas}
            {modal_portal}
        </div>
    };

    let mut runtime = AppRuntime::new(view, 800.0, 600.0, 1.0);
    runtime.freeze_clock_at_epoch();
    runtime.compile_display_list();
    let layouts_before = runtime.layout_compute_count();
    let btn_rect = find_rect(&runtime, "animated-modal-btn");

    // Hover button to start a 200ms background-color transition inside the portal.
    assert!(runtime.update_hover(
        btn_rect.x + btn_rect.width * 0.5,
        btn_rect.y + btn_rect.height * 0.5,
    ));
    let patches_after_hover = runtime.portal_display_list_patches();
    assert!(patches_after_hover >= 1);
    assert!(runtime.has_active_transitions());
    let _ = runtime.take_pending_overlay_damage_rects();

    // Advance transition mid-flight (100ms): must splice ONLY the portal slot with tight damage.
    assert!(runtime.advance_animations(Duration::from_millis(100)));
    assert_eq!(
        runtime.portal_display_list_patches(),
        patches_after_hover + 1,
        "portal hover transition tick must patch ONLY the portal display-list slot"
    );
    assert!(runtime.last_repaint_was_portal_only());
    assert_eq!(runtime.layout_compute_count(), layouts_before);
    let tick_damage = runtime
        .take_pending_overlay_damage_rects()
        .expect("portal transition tick must emit localized button damage rect");
    assert!(!tick_damage.is_empty());
    assert!(tick_damage.iter().all(|r| r.width < 240.0 && r.height < 100.0));
}

#[test]
fn anchored_portal_scroll_container_preserves_scroll_on_hover_and_relayout() {
    let items: Vec<NodeBlueprint> = (0..18)
        .map(|i| {
            let item_id = format!("dd-item-{i}");
            let label = format!("Option {i}");
            rsx! {
                <button
                    id={item_id}
                    class="w-[220px] h-[30px] shrink-0 text-left px-2 bg-[#18181b] hover:bg-[#2563eb] text-white"
                >
                    {label}
                </button>
            }
            .root
        })
        .collect();

    let dropdown = rsx! {
        <div
            data-portal="true"
            data-portal-anchor="dd-trigger"
            data-portal-placement="bottom-start"
            data-portal-min-width="true"
            class="rounded border border-[#3f3f46] bg-[#18181b]"
        >
            <div id="dd-scroll" class="flex flex-col max-h-[150px] overflow-y-auto">
                {NodeBlueprint::Fragment(items)}
            </div>
        </div>
    };

    let view = rsx! {
        <div class="relative w-[800px] h-[600px] bg-[#09090b] p-4">
            <button id="dd-trigger" class="w-[120px] h-[32px] bg-[#27272a] text-white">
                "Open"
            </button>
            {dropdown}
        </div>
    };

    let mut runtime = AppRuntime::new(view, 800.0, 600.0, 1.0);
    runtime.compile_display_list();

    let scroll_rect = find_rect(&runtime, "dd-scroll");
    let px = scroll_rect.x + scroll_rect.width * 0.5;
    let py = scroll_rect.y + scroll_rect.height * 0.5;

    // Scroll down to the bottom of the dropdown list.
    let (_wheel_handled, changed) =
        runtime.dispatch_scroll_input(px, py, 0.0, 1000.0, true, false, Duration::from_millis(16));
    assert!(changed, "dropdown list must scroll");
    let scroll_y_after_wheel = runtime
        .scroll_offsets_by_id
        .get("dd-scroll")
        .copied()
        .map(|(_, y)| y)
        .unwrap_or(0.0);
    assert!(scroll_y_after_wheel > 100.0, "expected scrolled down offset, got {scroll_y_after_wheel}");
    let last_item_y_before = find_rect(&runtime, "dd-item-17").y;

    // Hover over bottom items multiple times (triggers hover fast path / portal patch).
    for idx in [16, 17, 15, 17] {
        let r = find_rect(&runtime, &format!("dd-item-{idx}"));
        let _ = runtime.update_hover(r.x + r.width * 0.5, r.y + r.height * 0.5);
        assert_eq!(
            runtime
                .scroll_offsets_by_id
                .get("dd-scroll")
                .copied()
                .map(|(_, y)| y)
                .unwrap_or(0.0),
            scroll_y_after_wheel,
            "hover on dd-item-{idx} must not alter stored scroll offset"
        );
        let last_y = find_rect(&runtime, "dd-item-17").y;
        assert!(
            (last_y - last_item_y_before).abs() < 0.01,
            "hover on dd-item-{idx} shifted dd-item-17 from {last_item_y_before} to {last_y}"
        );
    }

    // Re-running resolve_top_layer_portals + apply_scroll_offsets must remain strictly idempotent.
    runtime.resolve_top_layer_portals();
    runtime.apply_scroll_offsets();
    let last_y_after_resolve = find_rect(&runtime, "dd-item-17").y;
    assert!(
        (last_y_after_resolve - last_item_y_before).abs() < 0.01,
        "resolve_top_layer_portals/apply_scroll_offsets shifted dd-item-17 from {last_item_y_before} to {last_y_after_resolve}"
    );
    let saved_y = runtime
        .scroll_offsets_by_id
        .get("dd-scroll")
        .copied()
        .map(|(_, y)| y)
        .unwrap_or(0.0);
    assert!((saved_y - scroll_y_after_wheel).abs() < 0.01);

    // Full layout rebuild (e.g. triggered by a hover-layout change or state repaint) also preserves scroll.
    runtime.rebuild_layout_tree();
    let last_y_after_rebuild = find_rect(&runtime, "dd-item-17").y;
    assert!(
        (last_y_after_rebuild - last_item_y_before).abs() < 0.01,
        "rebuild_layout_tree shifted dd-item-17 from {last_item_y_before} to {last_y_after_rebuild}"
    );
}
