//! Live Application Runtime Orchestrator connecting RSX Blueprints, Style Cascade, Layout, and Rendering.

use strata_dom::{NodeBlueprint, Tag, View};
use strata_layout::prelude::*;
use strata_platform::{
    EventLoop, EventLoopControl, LivePlatformWindow, NativeSurfaceWindow, PlatformEvent,
    PlatformWindow, SoftwareSurfacePresenter, SwapchainCompositor, SwapchainFormat, WindowConfig,
};
use strata_render::compositor::DisplayList;
use strata_render::swapchain::{PresentError, SurfacePresenter};
use strata_style::types::{ComputedStyle, Dimension, Display, FlexDirection};

pub mod app;
pub mod edit;
#[cfg(feature = "hot-reload")]
pub mod hmr_bridge;
pub mod launch;
pub mod media_host;
pub mod platforms;
pub mod types;

mod a11y;
mod animation;
mod canvas3d;
pub mod dom_hydration;
mod events;
mod hit_test;
mod hover;
mod image;
mod input_hit_test;
mod layout_tree;
#[cfg(feature = "mcp")]
mod mcp;
mod profile;
mod scroll;
mod scrollbar;
mod selection;
pub mod spatial;
mod tailwind;
pub mod test_support;

pub use app::*;
pub use dom_hydration::*;
pub use edit::*;
#[cfg(feature = "hot-reload")]
pub use hmr_bridge::*;
pub(crate) use image::*;
pub use launch::*;
pub use media_host::*;
pub use platforms::*;
pub use profile::{
    take_frame_heap_alloc_delta, total_heap_alloc_stats, FrameProfile, FrameProfileHistory,
    FrameProfileHook, FrameProfileRecord, PerfPercentileStats, PerfProfileSummary,
    ProfilingAllocator,
};
pub use spatial::*;
pub use test_support::{MatchMode, NodeQuery};
pub use types::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReconcileOutcome {
    Unchanged,
    MutatedInFlow,
    MutatedIsolatedBoundary,
}

/// Cached isolated stacking context slot annotated with its stable tree path and z-index
/// so repeated `update_view()` passes (which mint fresh `EntityId`s) can splice in-place cleanly.
#[derive(Debug, Clone)]
pub(crate) struct RuntimeIsolatedPaintSlot {
    pub(crate) path: Vec<usize>,
    pub(crate) z_index: Option<i32>,
    pub(crate) slot: strata_render::compositor::IsolatedPaintSlot,
}

/// Cached scroll container paint slot annotated with its stable tree path so scroll ticks
/// can splice ONLY that container's draw commands without recompiling clean siblings.
#[derive(Debug, Clone)]
pub(crate) struct RuntimeScrollPaintSlot {
    pub(crate) path: Vec<usize>,
    pub(crate) slot: strata_render::compositor::ScrollPaintSlot,
}

/// Cached Top-Layer `<Portal>` paint slot annotated with its stable tree path so hover and
/// paint-only transition updates inside modals/dropdowns splice ONLY that portal's commands
/// without touching document chrome or underlying 3D viewports.
#[derive(Debug, Clone)]
pub(crate) struct RuntimePortalPaintSlot {
    pub(crate) path: Vec<usize>,
    pub(crate) slot: strata_render::compositor::PortalPaintSlot,
}

/// Cached per-node paint slot annotated with its stable tree path so hover, active, and
/// transition-colors updates patch ONLY the 1–2 affected node slices in place (< 50 us)
/// without recompiling an entire `<Portal>` or full document display list (R4).
#[derive(Debug, Clone)]
pub(crate) struct RuntimeNodePaintSlot {
    pub(crate) path: Vec<usize>,
    pub(crate) slot: strata_render::compositor::NodePaintSlot,
}

/// Coalesced 1:1 continuous/high-resolution scroll delta queued for the next VSync frame.
#[derive(Debug, Clone)]
pub(crate) struct PendingDirectScroll {
    pub(crate) container_path: Vec<usize>,
    pub(crate) container_id: String,
    pub(crate) is_id: bool,
    pub(crate) delta_x: f32,
    pub(crate) delta_y: f32,
}

/// Runtime-internal VSync phase alignment and quantized pixel state accompanying
/// `AppRuntime::active_smooth_scroll` (kept outside `SmoothScrollTracker` to preserve
/// public struct-literal backwards compatibility).
#[derive(Debug, Clone, Default)]
pub(crate) struct SmoothScrollPhaseState {
    pub(crate) last_tick_time: Option<std::time::Instant>,
    pub(crate) vsync_phase_align: bool,
    pub(crate) nominal_frame_dt: f32,
    pub(crate) first_frame_pending: bool,
    pub(crate) rendered_y: f32,
    pub(crate) direct_subpixel_rem_y: f32,
}

/// Live running application instance holding active state, layout tree, and display list.
#[derive(Debug)]
pub struct AppRuntime {
    pub root_blueprint: NodeBlueprint,
    pub ir_graph: strata_dom::UiIrGraph,
    pub layout_root: LayoutNode,
    pub display_list: DisplayList,
    pub spatial_index: SpatialIndex,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub dpr: f32,
    pub frame_count: u64,
    pub active_focus: Option<ActiveInput>,
    pub input_states: std::collections::HashMap<String, strata_dom::text_input::TextInputState>,
    /// Last controlled `value` prop observed on the currently focused input (used to reconcile
    /// programmatic prop updates such as `value=""` clears while keeping focus).
    pub(crate) active_input_last_prop_value: Option<String>,
    /// Last controlled `value` prop observed per blurred input key.
    pub(crate) input_last_prop_values: std::collections::HashMap<String, String>,
    /// Number of layout passes satisfied strictly by isolated boundary relayout (e.g. fixed HUD overlays).
    pub isolated_boundary_layouts: u64,
    /// Number of display-list updates satisfied by splicing isolated boundary slots without a full compile.
    pub isolated_display_list_patches: u64,
    /// Number of scroll frames satisfied by splicing ONLY the scrolled container's display-list slot.
    pub scroll_display_list_patches: u64,
    /// Number of display-list updates satisfied by splicing ONLY Top-Layer `<Portal>` slots without
    /// recompiling the underlying document or 3D viewports.
    pub portal_display_list_patches: u64,
    /// Number of display-list updates satisfied by patching ONLY 1–2 per-node paint slices
    /// (zero-splice in-place overwrite or localized splice) without recompiling portals or the document (R4).
    pub node_display_list_patches: u64,
    /// Cached isolated stacking context command slices recorded on the last full display-list compile.
    pub(crate) isolated_paint_slots: Vec<RuntimeIsolatedPaintSlot>,
    /// Cached scrollable container command slices recorded on the last full display-list compile.
    pub(crate) scroll_paint_slots: Vec<RuntimeScrollPaintSlot>,
    /// Cached Top-Layer `<Portal>` command slices recorded on the last display-list compile.
    pub(crate) portal_paint_slots: Vec<RuntimePortalPaintSlot>,
    /// Cached per-node hoverable/transitionable command slices recorded on the last compile (R4).
    pub(crate) node_paint_slots: Vec<RuntimeNodePaintSlot>,
    /// Localized screen-space dirty rectangles produced by an in-place portal or hover patch
    /// so overlay uploaders and GTK `queue_draw_area` touch only the mutated regions.
    pub(crate) pending_overlay_damage_rects: Option<Vec<strata_layout::Rect>>,
    /// True when the most recent display-list mutation patched ONLY Top-Layer `<Portal>` slots
    /// without altering the underlying document or 3D viewport commands.
    pub(crate) last_repaint_portal_only: bool,
    /// True when the most recent display-list mutation touched only 2D paint/hover/transition/
    /// scroll/portal/Canvas2D state without mutating 3D viewports or document layout (R3).
    pub(crate) last_repaint_2d_paint_only: bool,
    /// Whether the most recent presented frame reused the offscreen 3D scene cache (R3/R7).
    pub(crate) last_overlay_only_reuse_3d: bool,
    /// Display-list compilation/patching mode used for the most recent update (R7).
    pub(crate) last_display_list_patch_mode: &'static str,
    /// Cached callback-driven `<Canvas2D>` draw slots for lightweight in-place re-rasterization.
    pub(crate) canvas_2d_paint_slots: Vec<strata_render::compositor::Canvas2DPaintSlot>,
    /// True when callback-driven `Canvas2D` canvases need lightweight in-place repainting.
    pub(crate) canvas_2d_dirty: bool,
    pub(crate) deferred_rebuild: bool,
    pub(crate) deferred_redraw: bool,
    /// Stable node identity hashes of currently mounted `<input autofocus />` / `<textarea autofocus />` elements.
    pub(crate) mounted_autofocus_keys: std::collections::HashSet<u64>,
    /// Re-entrancy guard while draining programmatic focus commands.
    pub(crate) flushing_focus_commands: bool,
    /// Set when an outside right-button `MouseDown` dismissed a transient portal backdrop so the
    /// immediately paired `ContextMenu` event pierces that backdrop on the first right-click.
    pub(crate) last_pointer_down_dismissed_transient_backdrop: std::cell::Cell<bool>,
    /// Optional pixel-exact scroll blit hint queued for the next software/Cairo overlay present.
    pub(crate) pending_scroll_blit: Option<strata_render::compositor::ScrollBlitHint>,
    /// Coalesced continuous/high-res scroll impulse waiting for the next VSync `AnimationTick`.
    pub(crate) pending_direct_scroll: Option<PendingDirectScroll>,
    /// VSync phase-alignment & quantized pixel state for `active_smooth_scroll` and direct scroll.
    pub(crate) smooth_scroll_phase: SmoothScrollPhaseState,
    /// Index in `display_list.commands` where transient caret/tooltip overlay commands begin.
    pub(crate) display_list_overlay_tail_start: usize,
    /// Deferred accessibility rebuild flag set during isolated boundary ticks when no screen reader is attached.
    pub(crate) a11y_tree_dirty: bool,
    pub caret_blink_epoch: std::time::Instant,
    pub last_caret_blink_state: bool,
    pub current_cursor: strata_platform::window::CursorIcon,
    pub drag_selection_active: bool,
    pub last_click_info: Option<(std::time::Instant, f32, f32, usize)>,
    /// Press origin of a possible window drag started on a `data-app-region="drag"` surface.
    pub pending_window_drag: Option<(f32, f32)>,
    /// Time and position of the previous drag-region press, for double-click maximize toggling.
    pub last_drag_click: Option<(std::time::Instant, f32, f32)>,
    /// Hierarchical index path of the currently hovered element node.
    pub current_hover_path: Option<Vec<usize>>,
    /// Hierarchical index path of the currently focused element node.
    pub current_focus_path: Option<Vec<usize>>,
    /// Tracks the last printable character consumed by a DOM `KeyDown` listener on a non-`<input>`
    /// focus target along with its physical key event ID so a trailing OS `ReceivedCharacter`
    /// duplicate for the same physical key event is suppressed.
    pub(crate) last_dom_keydown_consumed_char: Option<(char, u64)>,
    /// Whether pointer primary button is currently held down.
    pub is_mouse_down: bool,
    /// Whether dark mode is active for theme-dependent utility styling.
    pub is_dark_mode: bool,
    /// Last recorded pointer coordinates.
    pub last_mouse_pos: (f32, f32),
    /// Resolved native tooltip text (`title` or button/image `alt`) for the hovered element.
    pub hover_tooltip_text: Option<String>,
    /// Tree path of the element that owns `hover_tooltip_text`.
    pub hover_tooltip_path: Option<Vec<usize>>,
    /// Pointer coordinates used to anchor the native hover tooltip.
    pub hover_tooltip_anchor: (f32, f32),
    /// Timestamp when pointer dwell began on the current tooltip target.
    pub hover_tooltip_since: Option<std::time::Instant>,
    /// Whether the native hover tooltip popup is currently displayed.
    pub hover_tooltip_visible: bool,
    /// Dwell delay before a native hover tooltip becomes visible.
    pub hover_tooltip_delay: std::time::Duration,
    /// Visual styling and offset configuration for native hover tooltips.
    pub hover_tooltip_style: strata_platform::HoverTooltipStyle,
    /// Maximum pointer travel distance (in logical pixels) between `MouseDown` and `MouseUp`
    /// that still qualifies as a `Click` (default `6.0` px).
    pub click_slop_px: f32,
    /// Scroll offsets keyed by hierarchical tree path (e.g. [0, 1, 0]).
    pub scroll_offsets: std::collections::HashMap<Vec<usize>, (f32, f32)>,
    /// Scroll offsets keyed by element string ID (e.g. "browser-viewport-tab-1").
    pub scroll_offsets_by_id: std::collections::HashMap<String, (f32, f32)>,
    /// Active scrollbars currently visible on screen.
    pub active_scrollbars: Vec<ActiveScrollbar>,
    /// Active drag operation on a scrollbar thumb.
    pub scrollbar_drag: Option<ScrollbarDrag>,
    /// Active kinetic smooth scroll animation tracker.
    pub active_smooth_scroll: Option<SmoothScrollTracker>,
    /// Timestamp of the last scroll interaction (for animated scrollbar thumb fade).
    pub last_scroll_interaction: Option<std::time::Instant>,
    /// Scroll offsets currently applied via translation to the layout tree, keyed by hierarchical tree path.
    pub applied_scroll_offsets: std::collections::HashMap<Vec<usize>, (f32, f32)>,
    /// Anchored top-layer `<Portal>` translations currently applied to the layout tree, keyed by path.
    pub applied_portal_offsets: std::collections::HashMap<Vec<usize>, (f32, f32)>,
    /// Cached flag indicating whether the active layout tree contains any anchored `<Portal>` nodes.
    pub(crate) has_anchored_portals: bool,
    /// Continuous presentation epoch for animation and transition timing.
    pub runtime_start_epoch: std::time::Instant,
    /// Optional deterministic virtual clock override (`None` in live production execution).
    pub(crate) manual_clock: Option<std::time::Instant>,
    /// Coordinator for CSS transition properties across elements.
    pub transition_manager: strata_style::transition::TransitionManager,
    /// Coordinator for CSS keyframe animations across elements.
    pub animation_manager: strata_style::animation::AnimationManager,
    /// Base un-animated computed styles for all layout tree nodes keyed by deterministic node ID.
    pub base_node_styles: std::collections::HashMap<u64, ComputedStyle>,
    /// True cascaded base `color` for non-transitioning descendants (e.g. `<svg stroke="currentColor">`
    /// or text leaves) currently inheriting an ancestor's active `color` transition.
    pub(crate) inherited_color_bases: std::collections::HashMap<u64, strata_style::types::Color>,
    /// Previous frame's computed styles for transition diffing.
    pub previous_node_styles: std::collections::HashMap<u64, ComputedStyle>,
    /// Previous frame's solved border-box `(width, height)` keyed by animation node ID
    /// so `Auto <-> 0px` transitions can interpolate smoothly between concrete pixel sizes.
    pub previous_node_sizes: std::collections::HashMap<u64, (f32, f32)>,
    /// Mapping from deterministic node ID to its hierarchical tree path.
    pub node_paths: std::collections::HashMap<u64, Vec<usize>>,
    /// Mapping from hierarchical tree path to its identity-aware animation node ID.
    pub path_node_ids: std::collections::HashMap<Vec<usize>, u64>,
    /// Coordinator for CSS View Transitions Module snapshots and element morphing.
    pub view_transition_manager: crate::view_transition::ViewTransitionManager,
    /// Whether animations or transitions were active in the prior frame (to allow clean final state settlement).
    pub had_active_animations: bool,
    /// Hardware GPU path compilation pipeline for direct compute shader execution.
    pub gpu_path_pipeline: strata_render::GpuPathPipeline,
    /// Number of full layout computations performed by this runtime (test/profiling hook).
    pub(crate) layout_computations: u64,
    /// True when the most recent hover transition only needed a paint refresh.
    pub(crate) hover_paint_only: bool,
    /// Active MCP emulated cursor state (smooth interpolation, hotspot, fade timer).
    #[cfg(feature = "mcp")]
    pub mcp_cursor: Option<strata_platform::McpCursorState>,
    /// System cursor theme loaded dynamically or from embedded fallback assets (Yaru on Linux).
    pub(crate) cursor_theme: std::sync::OnceLock<strata_platform::CursorTheme>,
    /// Accessibility tree bridge connecting Strata layout and reactive DOM with AccessKit and screen readers.
    pub a11y_bridge: strata_a11y::A11yBridge,
    /// Latest snapshot of the accessible hierarchy.
    pub a11y_tree: Option<strata_a11y::A11yTree>,
    /// Number of accessibility tree synchronizations performed.
    pub a11y_updates_count: u64,
    /// Fine-grained dynamic text bindings mapped directly to layout node paths.
    pub dynamic_text_bindings: Vec<DynamicTextBinding>,
    /// Background channel receiver for live DOM mutations from scripts or browser tabs.
    pub dom_mutation_receiver: Option<std::sync::mpsc::Receiver<strata_js::DomMutationRecord>>,
    #[cfg(feature = "devtools")]
    /// Integrated DevTools diagnostics suite (HUD, Profiler, Heap Tracker, CDP).
    pub devtools: Option<strata_devtools::DevTools>,
    /// Client-Side Decorations (CSD) controller managing titlebar geometry and drag tracking.
    pub csd_controller: strata_platform::CsdController,
    /// Phase timings accumulated since the last presented frame.
    pub(crate) frame_profile: FrameProfile,
    /// True when anything that affects painting changed since the display list was compiled.
    pub(crate) paint_dirty: bool,
    /// True when only retained 3D state changed without invalidating 2D layout or display list.
    pub(crate) viewport_3d_dirty: bool,
    /// Retained 3D scene handles in the compiled display list paired with last presented generations.
    pub(crate) tracked_retained_3d: Vec<(strata_render::scene3d::RetainedScene3D, (u64, u64, u64))>,
    /// Number of display-list compilations skipped because nothing changed.
    pub(crate) compiles_skipped: u64,
    /// Optional observer invoked with the completed profile after each present.
    pub(crate) frame_profile_hook: Option<FrameProfileHook>,
    /// Cached `<style>` stylesheets collected from `root_blueprint`.
    pub(crate) cached_stylesheets: Vec<std::sync::Arc<strata_style::StyleSheet>>,
    /// Cached `(path, css_text_hash)` entries for mounted `<style>` elements enabling O(k)
    /// stylesheet invariance checks without full-tree walks or deep AST equality (R5).
    pub(crate) cached_style_entries: Vec<(Vec<usize>, u64)>,
    /// Precomputed Bloom-filter and exact tag/class/id dependency index over `cached_stylesheets`.
    pub(crate) stylesheet_index: StylesheetSelectorIndex,
    /// Cached document-root inherited style (`:root` / `html` / `body` custom properties & defaults).
    pub(crate) cached_root_inherited_style: Option<ComputedStyle>,
    /// Whether the active rendering backend consumes compiled 2D GPU path segments.
    /// Defaults to `strata_platform::gtk_gpu_2d_enabled()` so Cairo software 2D frames
    /// skip redundant path tessellation.
    pub(crate) gpu_2d_paths_enabled: bool,
    /// Active pointer capture or drag target with stable DOM identity (`EntityId`, `id`, `key`, and ancestor anchors).
    pub pointer_capture_target: Option<PointerCaptureTarget>,
    /// True when the current `root_blueprint` contains any `EventType::Resize` listeners.
    pub(crate) has_resize_listeners: bool,
    /// Last observed `(width, height)` for elements with `onresize` listeners, keyed by node ID.
    pub observed_element_sizes: std::collections::HashMap<u64, (f32, f32)>,
    /// Last pointer position `(x, y)` for computing `movement_x` / `movement_y`.
    pub(crate) last_pointer_pos: Option<(f32, f32)>,
    /// Target `(x, y)` of an in-flight cursor warp so synthetic warp deltas are filtered.
    pub(crate) pending_cursor_warp: Option<(f32, f32)>,
    /// True when the most recent `update_view` call reconciled the existing layout tree in place.
    pub(crate) last_update_reconciled: bool,
    /// Per-update reconciliation subtree reuse and node rebuild counters.
    pub(crate) last_reconcile_stats: ReconcileStats,
    /// Reason the most recent `update_view` fell back to a full layout tree rebuild, if any.
    pub(crate) last_reconcile_bailout: Option<String>,
    /// True when the most recent paint-only hover update succeeded via `restyle_hover_subtrees_fast`.
    pub(crate) last_hover_fast_path_used: bool,
    /// Reason the most recent paint-only hover update bailed out of `restyle_hover_subtrees_fast`, if any.
    pub(crate) last_hover_fast_path_bailout: Option<String>,
    /// Cumulative count of full layout tree rebuilds across the runtime's lifetime.
    pub(crate) full_rebuilds_count: u64,
    /// Cumulative count of incremental reconciled view updates across the runtime's lifetime.
    pub(crate) reconciled_updates_count: u64,
    /// Structured attribution for why the most recent frame ran work.
    pub(crate) last_rebuild_reason: RebuildReason,
    /// Monotonic epoch recorded when this `AppRuntime` was instantiated (anchors Perfetto timestamps).
    pub(crate) runtime_epoch: std::time::Instant,
    /// Rolling ring buffer of real per-frame telemetry records for host HUDs & MCP profiling gates.
    pub(crate) profile_history: FrameProfileHistory,
    /// Previous frame's top-level layout rectangles used to compute real Cumulative Layout Shift (CLS).
    pub(crate) prev_layout_cls_rects: Vec<(f32, f32, f32, f32)>,
    /// Active native DOM drag-and-drop operation (`ondragstart`, `ondragover`, `ondrop`, etc.).
    pub(crate) active_dom_drag: Option<ActiveDomDrag>,
    /// Active OS external file drag hover target path (`PlatformEvent::FileDragOver` / `FileDragLeave`).
    pub(crate) active_os_file_drag_over_path: Option<Vec<usize>>,
    /// Multi-click streak state `(timestamp, x, y, button, detail)` for DOM `PointerDown`/`MouseDown` events.
    pub(crate) last_dom_click: Option<(std::time::Instant, f32, f32, i16, i32)>,
    /// Previous frame's flattened child count per animation node ID for unkeyed list shift detection.
    pub(crate) previous_child_counts: std::collections::HashMap<u64, usize>,
    /// Pending pointer-down click candidate awaiting a matching `MouseUp` within drag tolerance.
    pub(crate) pending_click: Option<PendingMouseClick>,
    /// Value of `is_mouse_down` when `layout_root` was last built/restyled, so `:active` clears on `MouseUp` rebuilds.
    pub(crate) last_built_is_mouse_down: bool,
    /// Hover path active when `layout_root` was last built/reconciled, enabling sibling subtree fast-skip.
    pub(crate) last_built_hover_path: Option<Vec<usize>>,
    /// Focus path active when `layout_root` was last built/reconciled, enabling sibling subtree fast-skip.
    pub(crate) last_built_focus_path: Option<Vec<usize>>,
    /// Monotonically incremented each time `compile_display_list()` produces a new display list.
    pub(crate) display_list_generation: u64,
    /// Application/window-level `pointerup` / `mouseup` listeners guaranteed to fire even if the capturing node unmounts.
    pub(crate) window_pointer_up_listeners: WindowPointerListeners,
    /// Application/window-level `pointercancel` listeners guaranteed to fire on focus loss or gesture cancellation.
    pub(crate) window_pointer_cancel_listeners: WindowPointerListeners,
    /// Set when an active `pointer_capture_target` unmounts mid-press before `MouseUp` arrives.
    pub(crate) capture_lost_while_mouse_down: bool,
    /// Live keyboard modifier state tracked across all desktop/native backends.
    pub current_modifiers: strata_platform::Modifiers,
}

/// Whether opt-in `[perf]` timing output is enabled through `STRATA_PERF_LOG`.
pub(crate) fn perf_logging_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("STRATA_PERF_LOG").is_some())
}

/// Emits a gated duration measurement for the `[perf]` diagnostic channel.
pub(crate) fn perf_log_ms(label: &str, start: std::time::Instant, detail: impl std::fmt::Display) {
    if perf_logging_enabled() {
        eprintln!(
            "[perf] {}: {:.3} ms ({})",
            label,
            start.elapsed().as_secs_f64() * 1000.0,
            detail
        );
    }
}

pub(crate) fn perf_count_layout_nodes(node: &strata_layout::LayoutNode) -> usize {
    let mut count = 0;
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        count += 1;
        for child in &n.children {
            stack.push(child);
        }
    }
    count
}

pub(crate) fn perf_count_blueprint_nodes(node: &NodeBlueprint) -> usize {
    let mut count = 0;
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        count += 1;
        match n {
            NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                for child in children {
                    stack.push(child);
                }
            }
            NodeBlueprint::Text(_) | NodeBlueprint::DynamicText(_) | NodeBlueprint::Empty => {}
        }
    }
    count
}

impl AppRuntime {
    /// Builds a root [`View`] inside an implicit root component scope (when no outer `#[component]`
    /// scope is active) and mounts a new [`AppRuntime`].
    ///
    /// Prefer this over [`Self::new`] when rendering plain closures containing unkeyed top-level
    /// sibling components (`|| rsx! { <> <Child /> <Child /> </> }`) so siblings receive distinct
    /// hook slots and run `use_effect` unmount cleanups when toggled off.
    pub fn from_root<F: FnOnce() -> View>(
        root: F,
        viewport_width: f32,
        viewport_height: f32,
        dpr: f32,
    ) -> Self {
        let root_view = strata_dom::with_root_component_scope(root);
        Self::new(root_view, viewport_width, viewport_height, dpr)
    }

    /// Creates and mounts a new application runtime from a root view.
    pub fn new(root_view: View, viewport_width: f32, viewport_height: f32, dpr: f32) -> Self {
        static REGISTER_JS_FETCH: std::sync::Once = std::sync::Once::new();
        REGISTER_JS_FETCH.call_once(|| {
            strata_js::web::set_global_fetch_handler(std::sync::Arc::new(|req| {
                let mut web_req = strata_web_api::fetch::RequestInit {
                    method: req.method,
                    ..Default::default()
                };
                for (k, v) in req.headers {
                    web_req.headers.set(&k, &v);
                }
                if let Some(body) = req.body {
                    web_req = web_req.body(body);
                }
                let resp = strata_web_api::fetch::fetch(&req.url, Some(web_req))
                    .map_err(|e| e.to_string())?;
                Ok(strata_js::web::FetchResponse {
                    status: resp.status,
                    status_text: resp.status_text.clone(),
                    headers: resp
                        .headers
                        .all_entries()
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                    body: resp.bytes().to_vec(),
                })
            }));
        });

        #[cfg(target_os = "linux")]
        strata_platform::init_pango_text_measurement();

        let mut root_blueprint = root_view.root.flatten_fragments();
        root_blueprint.ensure_entity_ids();
        let mut ir_graph = Self::build_ir_graph(&root_blueprint);

        let build_start = std::time::Instant::now();
        let mut layout_root = Self::build_layout_tree(&root_blueprint);
        if perf_logging_enabled() {
            perf_log_ms(
                "build_layout_tree_initial",
                build_start,
                format!("{} layout nodes", perf_count_layout_nodes(&layout_root)),
            );
        }

        let compute_start = std::time::Instant::now();
        layout_root.compute_layout(viewport_width, viewport_height);
        Self::sync_layout_to_ir(&layout_root, &mut ir_graph);
        let mut spatial_index = SpatialIndex::new();
        spatial_index.rebuild(&root_blueprint, &layout_root);
        if perf_logging_enabled() {
            perf_log_ms(
                "compute_layout_initial",
                compute_start,
                format!("{}x{}", viewport_width, viewport_height),
            );
        }

        let mut dynamic_text_bindings = Vec::new();
        let mut path_buf = Vec::new();
        Self::collect_dynamic_text_bindings(
            &root_blueprint,
            &mut path_buf,
            &mut dynamic_text_bindings,
        );

        edit::ensure_clipboard_bridge_registered();
        let init_now = std::time::Instant::now();
        let mut runtime = Self {
            root_blueprint,
            ir_graph,
            layout_root,
            display_list: DisplayList::new(),
            spatial_index,
            viewport_width,
            viewport_height,
            dpr,
            frame_count: 0,
            active_focus: None,
            input_states: std::collections::HashMap::new(),
            active_input_last_prop_value: None,
            input_last_prop_values: std::collections::HashMap::new(),
            isolated_boundary_layouts: 0,
            isolated_display_list_patches: 0,
            scroll_display_list_patches: 0,
            portal_display_list_patches: 0,
            node_display_list_patches: 0,
            isolated_paint_slots: Vec::new(),
            scroll_paint_slots: Vec::new(),
            portal_paint_slots: Vec::new(),
            node_paint_slots: Vec::new(),
            pending_overlay_damage_rects: None,
            last_repaint_portal_only: false,
            last_repaint_2d_paint_only: false,
            last_overlay_only_reuse_3d: false,
            last_display_list_patch_mode: "None",
            canvas_2d_paint_slots: Vec::new(),
            canvas_2d_dirty: false,
            deferred_rebuild: false,
            deferred_redraw: false,
            mounted_autofocus_keys: std::collections::HashSet::new(),
            flushing_focus_commands: false,
            last_pointer_down_dismissed_transient_backdrop: std::cell::Cell::new(false),
            pending_scroll_blit: None,
            pending_direct_scroll: None,
            smooth_scroll_phase: SmoothScrollPhaseState::default(),
            display_list_overlay_tail_start: 0,
            a11y_tree_dirty: false,
            caret_blink_epoch: init_now,
            last_caret_blink_state: true,
            current_cursor: strata_platform::window::CursorIcon::Default,
            drag_selection_active: false,
            last_click_info: None,
            pending_window_drag: None,
            last_drag_click: None,
            current_hover_path: None,
            current_focus_path: None,
            last_dom_keydown_consumed_char: None,
            is_mouse_down: false,
            is_dark_mode: false,
            last_mouse_pos: (0.0, 0.0),
            hover_tooltip_text: None,
            hover_tooltip_path: None,
            hover_tooltip_anchor: (0.0, 0.0),
            hover_tooltip_since: None,
            hover_tooltip_visible: false,
            hover_tooltip_delay: std::time::Duration::from_millis(450),
            hover_tooltip_style: strata_platform::HoverTooltipStyle::default(),
            click_slop_px: CLICK_DRAG_TOLERANCE_PX,
            scroll_offsets: std::collections::HashMap::new(),
            scroll_offsets_by_id: std::collections::HashMap::new(),
            active_scrollbars: Vec::new(),
            scrollbar_drag: None,
            active_smooth_scroll: None,
            last_scroll_interaction: None,
            applied_scroll_offsets: std::collections::HashMap::new(),
            applied_portal_offsets: std::collections::HashMap::new(),
            has_anchored_portals: false,
            runtime_start_epoch: init_now,
            manual_clock: None,
            transition_manager: strata_style::transition::TransitionManager::new(),
            animation_manager: strata_style::animation::AnimationManager::new(),
            base_node_styles: std::collections::HashMap::new(),
            inherited_color_bases: std::collections::HashMap::new(),
            previous_node_styles: std::collections::HashMap::new(),
            previous_node_sizes: std::collections::HashMap::new(),
            node_paths: std::collections::HashMap::new(),
            path_node_ids: std::collections::HashMap::new(),
            view_transition_manager: crate::view_transition::ViewTransitionManager::new(),
            had_active_animations: false,
            gpu_path_pipeline: strata_render::GpuPathPipeline::new(viewport_width, viewport_height),
            layout_computations: 1,
            hover_paint_only: false,
            #[cfg(feature = "mcp")]
            mcp_cursor: None,
            cursor_theme: std::sync::OnceLock::new(),
            a11y_bridge: strata_a11y::A11yBridge::new(),
            a11y_tree: None,
            a11y_updates_count: 0,
            dynamic_text_bindings,
            dom_mutation_receiver: None,
            #[cfg(feature = "devtools")]
            devtools: None,
            csd_controller: strata_platform::CsdController::default(),
            frame_profile: FrameProfile::default(),
            paint_dirty: true,
            viewport_3d_dirty: false,
            tracked_retained_3d: Vec::new(),
            compiles_skipped: 0,
            frame_profile_hook: None,
            cached_stylesheets: Vec::new(),
            cached_style_entries: Vec::new(),
            stylesheet_index: StylesheetSelectorIndex::default(),
            cached_root_inherited_style: None,
            gpu_2d_paths_enabled: strata_platform::gtk_gpu_2d_enabled(),
            pointer_capture_target: None,
            has_resize_listeners: false,
            observed_element_sizes: std::collections::HashMap::new(),
            last_pointer_pos: None,
            pending_cursor_warp: None,
            last_update_reconciled: false,
            last_reconcile_stats: ReconcileStats::default(),
            last_reconcile_bailout: None,
            last_hover_fast_path_used: false,
            last_hover_fast_path_bailout: None,
            full_rebuilds_count: 1,
            reconciled_updates_count: 0,
            last_rebuild_reason: RebuildReason::InitialMount,
            runtime_epoch: init_now,
            profile_history: FrameProfileHistory::default(),
            prev_layout_cls_rects: Vec::new(),
            active_dom_drag: None,
            active_os_file_drag_over_path: None,
            last_dom_click: None,
            previous_child_counts: std::collections::HashMap::new(),
            pending_click: None,
            last_built_is_mouse_down: false,
            last_built_hover_path: None,
            last_built_focus_path: None,
            display_list_generation: 0,
            window_pointer_up_listeners: WindowPointerListeners::default(),
            window_pointer_cancel_listeners: WindowPointerListeners::default(),
            capture_lost_while_mouse_down: false,
            current_modifiers: strata_platform::Modifiers::default(),
        };

        runtime.has_resize_listeners =
            Self::blueprint_has_resize_listeners(&runtime.root_blueprint);
        let (initial_sheets, initial_style_entries) =
            Self::collect_stylesheets_with_paths(&runtime.root_blueprint);
        for sheet in &initial_sheets {
            runtime.register_keyframes_stylesheet(sheet);
        }
        runtime.stylesheet_index = StylesheetSelectorIndex::from_stylesheets(&initial_sheets);
        runtime.cached_root_inherited_style = if !initial_sheets.is_empty() {
            let ctx = runtime.interaction_context();
            Some(Self::resolve_document_root_inherited_style(
                &runtime.root_blueprint,
                &initial_sheets,
                &ctx,
            ))
        } else {
            None
        };
        runtime.cached_stylesheets = initial_sheets;
        runtime.cached_style_entries = initial_style_entries;
        runtime.sync_tree_animations(0.0);
        runtime.apply_viewport_clamps();
        runtime.apply_scroll_offsets();
        runtime.dispatch_resize_observers();
        runtime
            .spatial_index
            .rebuild(&runtime.root_blueprint, &runtime.layout_root);
        runtime.update_accessibility_tree();
        runtime.compile_display_list();
        runtime.apply_initial_mount_autofocus();
        runtime.flush_pending_focus_commands();
        runtime
    }

    /// Updates `current_modifiers` from keyboard/focus platform events so pointer events
    /// on every backend (Win32, macOS, X11, Wayland, GTK, and headless tests) carry live modifiers.
    pub fn sync_modifiers_from_event(&mut self, event: &strata_platform::PlatformEvent) {
        match event {
            strata_platform::PlatformEvent::KeyDown { modifiers, .. }
            | strata_platform::PlatformEvent::KeyUp { modifiers, .. } => {
                self.current_modifiers = *modifiers;
            }
            strata_platform::PlatformEvent::WindowFocused(false) => {
                self.current_modifiers = strata_platform::Modifiers::default();
            }
            _ => {}
        }
    }

    /// Returns the live keyboard modifier state by merging runtime-tracked modifiers with
    /// the host OS query when available.
    pub fn live_modifiers(&self) -> strata_platform::Modifiers {
        let os = strata_platform::current_modifiers();
        strata_platform::Modifiers {
            shift: self.current_modifiers.shift || os.shift,
            ctrl: self.current_modifiers.ctrl || os.ctrl,
            alt: self.current_modifiers.alt || os.alt,
            meta: self.current_modifiers.meta || os.meta,
        }
    }

    /// Returns the active runtime timestamp (`manual_clock` when frozen, otherwise `Instant::now()`).
    #[inline(always)]
    pub fn now(&self) -> std::time::Instant {
        self.manual_clock.unwrap_or_else(std::time::Instant::now)
    }

    /// Returns milliseconds elapsed since `runtime_start_epoch` on the active runtime clock.
    #[inline(always)]
    pub fn now_ms(&self) -> f64 {
        self.now()
            .saturating_duration_since(self.runtime_start_epoch)
            .as_secs_f64()
            * 1000.0
    }

    /// Returns duration elapsed since `since` according to the active runtime clock.
    #[inline(always)]
    pub fn elapsed_since(&self, since: std::time::Instant) -> std::time::Duration {
        self.now().saturating_duration_since(since)
    }

    /// Freezes the runtime clock at its current instant for deterministic testing and stepping.
    pub fn freeze_clock(&mut self) -> std::time::Instant {
        let now = self.now();
        self.manual_clock = Some(now);
        strata_dom::timers::set_timer_clock(self.manual_clock);
        now
    }

    /// Freezes the runtime clock at `runtime_start_epoch` (`now_ms() == 0.0`).
    pub fn freeze_clock_at_epoch(&mut self) -> std::time::Instant {
        self.manual_clock = Some(self.runtime_start_epoch);
        strata_dom::timers::set_timer_clock(self.manual_clock);
        self.runtime_start_epoch
    }

    /// Sets the deterministic virtual clock to an explicit monotonic `Instant`.
    pub fn set_clock(&mut self, instant: std::time::Instant) {
        self.manual_clock = Some(instant);
        strata_dom::timers::set_timer_clock(self.manual_clock);
    }

    /// Advances the virtual clock by `dt`, implicitly freezing from live time if currently unfrozen.
    pub fn advance_clock(&mut self, dt: std::time::Duration) -> std::time::Instant {
        let next = self.now() + dt;
        self.manual_clock = Some(next);
        strata_dom::timers::set_timer_clock(self.manual_clock);
        next
    }

    /// Restores live wall-clock timing (`Instant::now()`).
    pub fn use_live_clock(&mut self) {
        self.manual_clock = None;
        strata_dom::timers::set_timer_clock(None);
    }

    /// Returns the remaining duration until the next scheduled DOM timer is due.
    #[inline]
    pub fn next_dom_timer_due_in(&self) -> Option<std::time::Duration> {
        strata_dom::timers::next_dom_timer_due_in(self.now())
    }

    /// Polls scheduled DOM timers against `self.now()`, returning `true` if any fired or dirtied signals.
    pub fn poll_dom_timers(&mut self) -> bool {
        let now = self.now();
        self.poll_dom_timers_at(now)
    }

    /// Polls scheduled DOM timers against an explicit timestamp `now`.
    pub fn poll_dom_timers_at(&mut self, now: std::time::Instant) -> bool {
        strata_dom::timers::set_timer_clock(self.manual_clock);
        let fired = strata_dom::timers::poll_dom_timers_at(now);
        if fired > 0 {
            self.paint_dirty = true;
            true
        } else {
            false
        }
    }

    /// Applies runtime-relevant preferences from a [`WindowConfig`] (such as native hover
    /// tooltip dwell delay, tooltip styling, and click pointer-movement tolerance).
    pub fn apply_window_config(&mut self, config: &WindowConfig) -> &mut Self {
        self.hover_tooltip_delay = config.tooltip_delay;
        self.hover_tooltip_style = config.tooltip_style;
        self.set_click_slop_px(config.click_slop_px);
        if self.hover_tooltip_visible {
            self.paint_dirty = true;
        }
        self
    }

    /// Sets the pointer-movement tolerance (in logical pixels) for `Click` synthesis.
    pub fn set_click_slop_px(&mut self, slop_px: f32) -> &mut Self {
        self.click_slop_px = if slop_px.is_finite() {
            slop_px.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Returns the configured pointer-movement tolerance (in logical pixels) for `Click` synthesis.
    pub fn click_slop_px(&self) -> f32 {
        self.click_slop_px
    }

    /// Sets the pointer dwell delay before native hover tooltips (`title` / `alt`) become visible.
    pub fn set_hover_tooltip_delay(&mut self, delay: std::time::Duration) -> &mut Self {
        self.hover_tooltip_delay = delay;
        self
    }

    /// Sets the pointer dwell delay in milliseconds before native hover tooltips become visible.
    pub fn set_hover_tooltip_delay_ms(&mut self, delay_ms: u64) -> &mut Self {
        self.hover_tooltip_delay = std::time::Duration::from_millis(delay_ms);
        self
    }

    /// Returns the configured pointer dwell delay for native hover tooltips.
    pub fn hover_tooltip_delay(&self) -> std::time::Duration {
        self.hover_tooltip_delay
    }

    /// Sets visual styling and offset configuration for native hover tooltips.
    pub fn set_hover_tooltip_style(
        &mut self,
        style: strata_platform::HoverTooltipStyle,
    ) -> &mut Self {
        self.hover_tooltip_style = style;
        if self.hover_tooltip_visible {
            self.paint_dirty = true;
        }
        self
    }

    /// Returns the active visual styling configuration for native hover tooltips.
    pub fn hover_tooltip_style(&self) -> strata_platform::HoverTooltipStyle {
        self.hover_tooltip_style
    }

    /// Re-evaluates layout and compiles display commands for the current frame.
    pub fn tick_frame(&mut self) -> &DisplayList {
        self.pending_scroll_blit = None;
        self.frame_count += 1;
        self.unapply_scroll_offsets();
        let compute_start = std::time::Instant::now();
        self.layout_root
            .compute_layout(self.viewport_width, self.viewport_height);
        Self::sync_layout_to_ir(&self.layout_root, &mut self.ir_graph);
        self.layout_computations += 1;
        self.frame_profile.layout += compute_start.elapsed();
        if perf_logging_enabled() {
            perf_log_ms(
                "compute_layout_tick",
                compute_start,
                format!(
                    "{} layout nodes",
                    perf_count_layout_nodes(&self.layout_root)
                ),
            );
        }
        self.apply_viewport_clamps();
        self.apply_scroll_offsets();
        self.sync_active_input_layout();
        self.dispatch_resize_observers();
        self.spatial_index
            .rebuild(&self.root_blueprint, &self.layout_root);
        self.update_accessibility_tree();
        self.compile_display_list();
        self.flush_pending_focus_commands();
        &self.display_list
    }

    fn subtree_has_top_layer_portal(node: &LayoutNode) -> bool {
        let mut stack = vec![node];
        while let Some(curr) = stack.pop() {
            if curr.is_top_layer {
                return true;
            }
            for child in &curr.children {
                stack.push(child);
            }
        }
        false
    }

    fn subtree_has_scrollable(node: &LayoutNode) -> bool {
        let mut stack = vec![node];
        while let Some(curr) = stack.pop() {
            if matches!(
                curr.style.overflow_x,
                strata_style::types::Overflow::Scroll | strata_style::types::Overflow::Auto
            ) || matches!(
                curr.style.overflow_y,
                strata_style::types::Overflow::Scroll | strata_style::types::Overflow::Auto
            ) {
                return true;
            }
            for child in &curr.children {
                stack.push(child);
            }
        }
        false
    }

    fn subtree_has_scene_3d(node: &LayoutNode) -> bool {
        let mut stack = vec![node];
        while let Some(curr) = stack.pop() {
            if curr.scene_3d.is_some() {
                return true;
            }
            for child in &curr.children {
                stack.push(child);
            }
        }
        false
    }

    /// Resolves raw compositor `IsolatedPaintSlot`s (keyed by current-frame `EntityId`) into
    /// path- and z-index-annotated runtime slots so subsequent `update_view()` passes (which mint
    /// fresh `EntityId`s) still match every isolated boundary deterministically.
    fn bind_isolated_paint_slots(
        root: &LayoutNode,
        prefix: &[usize],
        raw_slots: Vec<strata_render::compositor::IsolatedPaintSlot>,
    ) -> Vec<RuntimeIsolatedPaintSlot> {
        if raw_slots.is_empty() {
            return Vec::new();
        }
        let mut by_eid: std::collections::HashMap<strata_primitives::EntityId, Vec<usize>> =
            std::collections::HashMap::with_capacity(raw_slots.len());
        for (idx, s) in raw_slots.iter().enumerate() {
            if s.entity_id.is_valid() {
                by_eid.entry(s.entity_id).or_default().push(idx);
            }
        }
        if by_eid.is_empty() {
            return Vec::new();
        }
        let mut resolved: Vec<Option<(Vec<usize>, Option<i32>)>> = vec![None; raw_slots.len()];
        let mut path_buf = prefix.to_vec();
        fn walk(
            node: &LayoutNode,
            path_buf: &mut Vec<usize>,
            by_eid: &std::collections::HashMap<strata_primitives::EntityId, Vec<usize>>,
            resolved: &mut [Option<(Vec<usize>, Option<i32>)>],
        ) {
            if node.entity_id.is_valid() {
                if let Some(indices) = by_eid.get(&node.entity_id) {
                    for &slot_idx in indices {
                        resolved[slot_idx] = Some((path_buf.clone(), node.style.z_index));
                    }
                }
            }
            for (i, child) in node.children.iter().enumerate() {
                path_buf.push(i);
                walk(child, path_buf, by_eid, resolved);
                path_buf.pop();
            }
        }
        walk(root, &mut path_buf, &by_eid, &mut resolved);
        raw_slots
            .into_iter()
            .zip(resolved)
            .filter_map(|(slot, info)| {
                info.map(|(path, z_index)| RuntimeIsolatedPaintSlot {
                    path,
                    z_index,
                    slot,
                })
            })
            .collect()
    }

    /// Splices freshly painted draw commands strictly for the dirty isolated stacking-context
    /// boundaries (`roots`) into `self.display_list` without re-walking clean siblings.
    ///
    /// Returns `true` when all boundaries were patched in place, or `false` when a full
    /// [`Self::compile_display_list`] pass is required.
    fn patch_display_list_for_isolated_boundaries(&mut self, roots: &[&[usize]]) -> bool {
        if self.gpu_2d_paths_enabled
            || self.isolated_paint_slots.is_empty()
            || roots.is_empty()
            || self.display_list_overlay_tail_start > self.display_list.commands.len()
        {
            return false;
        }

        // Pre-validate every boundary root has a unique, valid, non-3D, same-z-index slot.
        let mut targets: Vec<(usize, &[usize])> = Vec::with_capacity(roots.len());
        for &bp_path in roots {
            let Some(node) = Self::get_layout_node(&self.layout_root, bp_path) else {
                return false;
            };
            if Self::subtree_has_scene_3d(node) {
                return false;
            }
            let mut matched_start: Option<usize> = None;
            let mut match_count = 0usize;
            for rslot in &self.isolated_paint_slots {
                if rslot.path.as_slice() == bp_path {
                    match_count += 1;
                    if rslot.z_index == node.style.z_index
                        && rslot.slot.start <= rslot.slot.end
                        && rslot.slot.end <= self.display_list_overlay_tail_start
                    {
                        matched_start = Some(rslot.slot.start);
                    }
                }
            }
            let Some(start) = matched_start else {
                return false;
            };
            if match_count != 1 {
                return false;
            }
            targets.push((start, bp_path));
        }

        // Patch right-to-left (descending start index) so splicing never invalidates earlier slots.
        targets.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));

        let compile_start = std::time::Instant::now();
        for (_orig_start, bp_path) in targets {
            let Some(slot_pos) = self
                .isolated_paint_slots
                .iter()
                .position(|s| s.path.as_slice() == bp_path)
            else {
                return false;
            };
            let rslot = self.isolated_paint_slots[slot_pos].clone();
            let Some(boundary_node) = Self::get_layout_node(&self.layout_root, bp_path) else {
                return false;
            };

            let (
                sub_list,
                mut new_sub_slots,
                mut new_scroll_slots,
                mut new_canvas2d_slots,
                mut new_node_slots,
            ) = strata_render::compositor::Compositor::paint_isolated_slot_with_all_slots(
                boundary_node,
                &rslot.slot,
                &[],
            );

            let old_start = rslot.slot.start;
            let old_end = rslot.slot.end;
            let old_len = old_end - old_start;
            let new_len = sub_list.commands.len();
            let delta = new_len as isize - old_len as isize;

            self.display_list
                .commands
                .splice(old_start..old_end, sub_list.commands);

            // Drop replaced slots within [old_start..old_end], adjust enclosing and trailing slots.
            self.isolated_paint_slots
                .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
            for s in &mut self.isolated_paint_slots {
                if s.slot.start >= old_end {
                    s.slot.start = (s.slot.start as isize + delta) as usize;
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                } else if s.slot.start <= old_start && s.slot.end >= old_end {
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                }
            }
            self.scroll_paint_slots
                .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
            for s in &mut self.scroll_paint_slots {
                if s.slot.start >= old_end {
                    s.slot.start = (s.slot.start as isize + delta) as usize;
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                } else if s.slot.start <= old_start && s.slot.end >= old_end {
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                }
                if let Some(ref mut tidx) = s.slot.thumb_cmd_idx {
                    if *tidx >= old_end {
                        *tidx = (*tidx as isize + delta) as usize;
                    }
                }
            }
            for s in &mut new_scroll_slots {
                s.start += old_start;
                s.end += old_start;
                if let Some(ref mut tidx) = s.thumb_cmd_idx {
                    *tidx += old_start;
                }
            }
            let bound_scroll = Self::bind_scroll_paint_slots(boundary_node, bp_path, new_scroll_slots);
            self.scroll_paint_slots.extend(bound_scroll);

            self.canvas_2d_paint_slots
                .retain(|s| !(s.cmd_idx >= old_start && s.cmd_idx < old_end));
            for s in &mut self.canvas_2d_paint_slots {
                if s.cmd_idx >= old_end {
                    s.cmd_idx = (s.cmd_idx as isize + delta) as usize;
                }
            }
            for s in &mut new_canvas2d_slots {
                s.cmd_idx += old_start;
            }
            self.canvas_2d_paint_slots.extend(new_canvas2d_slots);
            for s in &mut new_sub_slots {
                s.start += old_start;
                s.end += old_start;
            }
            let bound_sub_slots =
                Self::bind_isolated_paint_slots(boundary_node, bp_path, new_sub_slots);
            self.isolated_paint_slots.extend(bound_sub_slots);
            self.node_paint_slots
                .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
            for s in &mut self.node_paint_slots {
                if s.slot.start >= old_end {
                    s.slot.start = (s.slot.start as isize + delta) as usize;
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                } else if s.slot.start <= old_start && s.slot.end >= old_end {
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                }
            }
            for s in &mut new_node_slots {
                s.start += old_start;
                s.end += old_start;
            }
            let bound_nodes = Self::bind_node_paint_slots(boundary_node, bp_path, new_node_slots);
            self.node_paint_slots.extend(bound_nodes);
            for s in &mut self.portal_paint_slots {
                if s.slot.start >= old_end {
                    s.slot.start = (s.slot.start as isize + delta) as usize;
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                } else if s.slot.start <= old_start && s.slot.end >= old_end {
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                }
            }
            self.display_list_overlay_tail_start =
                (self.display_list_overlay_tail_start as isize + delta) as usize;
        }

        // Refresh transient top-of-list caret / hover tooltip tail commands cleanly.
        if self.active_focus.is_some()
            || self.hover_tooltip_visible
            || self.display_list.commands.len() > self.display_list_overlay_tail_start
        {
            self.display_list
                .commands
                .truncate(self.display_list_overlay_tail_start);
            self.render_active_input_caret();
            self.render_hover_tooltip();
        }

        self.pending_scroll_blit = None;
        self.pending_overlay_damage_rects = None;
        self.last_repaint_portal_only = false;
        self.last_repaint_2d_paint_only = true;
        self.last_display_list_patch_mode = "IsolatedSlice";
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);
        self.isolated_display_list_patches += 1;
        true
    }

    /// Returns `true` when a newly dispatched scroll impulse (discrete or continuous) is waiting
    /// to paint its first VSync-aligned frame.
    #[inline]
    pub fn has_pending_scroll_frame(&self) -> bool {
        self.smooth_scroll_phase.first_frame_pending || self.pending_direct_scroll.is_some()
    }

    /// Consumes and returns the pending pixel-exact Cairo scroll blit hint, if any.
    #[inline]
    pub fn take_pending_scroll_blit(
        &mut self,
    ) -> Option<strata_render::compositor::ScrollBlitHint> {
        self.pending_scroll_blit.take()
    }

    /// Clears any pending scroll blit hint when a non-scroll display-list mutation occurs.
    #[inline]
    pub(crate) fn clear_pending_scroll_blit(&mut self) {
        self.pending_scroll_blit = None;
    }

    /// Resolves raw compositor `ScrollPaintSlot`s (keyed by current-frame `EntityId`) into
    /// path-annotated runtime slots.
    fn bind_scroll_paint_slots(
        root: &LayoutNode,
        prefix: &[usize],
        raw_slots: Vec<strata_render::compositor::ScrollPaintSlot>,
    ) -> Vec<RuntimeScrollPaintSlot> {
        if raw_slots.is_empty() {
            return Vec::new();
        }
        let mut by_eid: std::collections::HashMap<strata_primitives::EntityId, Vec<usize>> =
            std::collections::HashMap::with_capacity(raw_slots.len());
        for (idx, s) in raw_slots.iter().enumerate() {
            if s.entity_id.is_valid() {
                by_eid.entry(s.entity_id).or_default().push(idx);
            }
        }
        if by_eid.is_empty() {
            return Vec::new();
        }
        let mut resolved: Vec<Option<Vec<usize>>> = vec![None; raw_slots.len()];
        let mut path_buf = prefix.to_vec();
        fn walk(
            node: &LayoutNode,
            path_buf: &mut Vec<usize>,
            by_eid: &std::collections::HashMap<strata_primitives::EntityId, Vec<usize>>,
            resolved: &mut [Option<Vec<usize>>],
        ) {
            if node.entity_id.is_valid() {
                if let Some(indices) = by_eid.get(&node.entity_id) {
                    for &slot_idx in indices {
                        resolved[slot_idx] = Some(path_buf.clone());
                    }
                }
            }
            for (i, child) in node.children.iter().enumerate() {
                path_buf.push(i);
                walk(child, path_buf, by_eid, resolved);
                path_buf.pop();
            }
        }
        walk(root, &mut path_buf, &by_eid, &mut resolved);
        raw_slots
            .into_iter()
            .zip(resolved)
            .filter_map(|(slot, path_opt)| {
                path_opt.map(|path| RuntimeScrollPaintSlot { path, slot })
            })
            .collect()
    }

    /// Splices freshly painted draw commands strictly for a single scrolled container (`path`)
    /// into `self.display_list` without recompiling clean siblings, HUD overlays, or 3D viewports.
    ///
    /// Returns `true` when patched cleanly in-place, or `false` when a full
    /// [`Self::compile_display_list`] pass is required.
    pub(crate) fn patch_display_list_for_scroll(
        &mut self,
        path: &[usize],
        updated_thumb_bounds: Option<strata_layout::Rect>,
    ) -> bool {
        if self.gpu_2d_paths_enabled
            || self.has_anchored_portals
            || self.scroll_paint_slots.is_empty()
            || self.display_list_overlay_tail_start > self.display_list.commands.len()
        {
            return false;
        }
        let mut matched_pos: Option<usize> = None;
        let mut match_count = 0usize;
        for (idx, rslot) in self.scroll_paint_slots.iter().enumerate() {
            if rslot.path.as_slice() == path {
                match_count += 1;
                if rslot.slot.start <= rslot.slot.end
                    && rslot.slot.end <= self.display_list_overlay_tail_start
                {
                    matched_pos = Some(idx);
                }
            }
        }
        if match_count != 1 {
            return false;
        }
        let Some(slot_pos) = matched_pos else {
            return false;
        };
        let rslot = self.scroll_paint_slots[slot_pos].clone();
        // If this is a non-stacking-context slot whose thumb was hoisted into Layer 6,
        // require a valid thumb_cmd_idx so we never leave a stale scrollbar thumb behind.
        if !rslot.slot.is_stacking_context
            && rslot.slot.skip_hoisted
            && updated_thumb_bounds.is_some()
        {
            let Some(tidx) = rslot.slot.thumb_cmd_idx else {
                return false;
            };
            if tidx >= self.display_list_overlay_tail_start
                || !matches!(
                    self.display_list.commands.get(tidx),
                    Some(strata_render::compositor::DrawCommand::DrawRoundedRect { .. })
                )
            {
                return false;
            }
        }

        let Some(scroll_node) = Self::get_layout_node(&self.layout_root, path) else {
            return false;
        };
        if Self::subtree_has_scene_3d(scroll_node) {
            return false;
        }

        let compile_start = std::time::Instant::now();
        let target_ptr = scroll_node as *const LayoutNode as usize;
        let target_overlay = self
            .build_scrollbar_overlays()
            .into_iter()
            .find(|b| b.node_ptr == target_ptr);
        let local_scrollbars = if rslot.slot.is_stacking_context || !rslot.slot.skip_hoisted {
            target_overlay.iter().cloned().collect::<Vec<_>>()
        } else {
            Vec::new()
        };

        let (
            sub_list,
            mut new_iso_slots,
            mut new_scroll_slots,
            mut new_canvas2d_slots,
            mut new_node_slots,
        ) = strata_render::compositor::Compositor::paint_scroll_slot_with_all_slots(
            scroll_node,
            &rslot.slot,
            &local_scrollbars,
        );

        let old_start = rslot.slot.start;
        let old_end = rslot.slot.end;
        let old_len = old_end - old_start;
        let new_len = sub_list.commands.len();
        let delta = new_len as isize - old_len as isize;
        let shifted_thumb_idx = rslot.slot.thumb_cmd_idx.map(|tidx| {
            if tidx >= old_end {
                (tidx as isize + delta) as usize
            } else {
                tidx
            }
        });

        self.display_list
            .commands
            .splice(old_start..old_end, sub_list.commands);

        // Update hoisted Layer-6 scrollbar thumb bounds, color, and radius in-place if present.
        if let Some(tidx) = shifted_thumb_idx {
            if let Some(strata_render::compositor::DrawCommand::DrawRoundedRect {
                bounds,
                color,
                border_radius,
                ..
            }) = self.display_list.commands.get_mut(tidx)
            {
                if let Some(ref ov) = target_overlay {
                    *bounds = ov.thumb_bounds;
                    *color = ov.color;
                    *border_radius = ov.thumb_radius;
                } else if let Some(new_tb) = updated_thumb_bounds {
                    *bounds = new_tb;
                }
            }
        }

        // Adjust isolated_paint_slots.
        self.isolated_paint_slots
            .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
        for s in &mut self.isolated_paint_slots {
            if s.slot.start >= old_end {
                s.slot.start = (s.slot.start as isize + delta) as usize;
                s.slot.end = (s.slot.end as isize + delta) as usize;
            } else if s.slot.start <= old_start && s.slot.end >= old_end {
                s.slot.end = (s.slot.end as isize + delta) as usize;
            }
        }
        for s in &mut new_iso_slots {
            s.start += old_start;
            s.end += old_start;
        }
        let bound_iso = Self::bind_isolated_paint_slots(scroll_node, path, new_iso_slots);
        self.isolated_paint_slots.extend(bound_iso);

        // Adjust canvas_2d_paint_slots.
        self.canvas_2d_paint_slots
            .retain(|s| !(s.cmd_idx >= old_start && s.cmd_idx < old_end));
        for s in &mut self.canvas_2d_paint_slots {
            if s.cmd_idx >= old_end {
                s.cmd_idx = (s.cmd_idx as isize + delta) as usize;
            }
        }
        for s in &mut new_canvas2d_slots {
            s.cmd_idx += old_start;
        }
        self.canvas_2d_paint_slots.extend(new_canvas2d_slots);

        // Adjust scroll_paint_slots.
        self.scroll_paint_slots
            .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
        for s in &mut self.scroll_paint_slots {
            if s.slot.start >= old_end {
                s.slot.start = (s.slot.start as isize + delta) as usize;
                s.slot.end = (s.slot.end as isize + delta) as usize;
            } else if s.slot.start <= old_start && s.slot.end >= old_end {
                s.slot.end = (s.slot.end as isize + delta) as usize;
            }
            if let Some(ref mut tidx) = s.slot.thumb_cmd_idx {
                if *tidx >= old_end {
                    *tidx = (*tidx as isize + delta) as usize;
                }
            }
        }
        for s in &mut new_scroll_slots {
            s.start += old_start;
            s.end += old_start;
            if let Some(ref mut tidx) = s.thumb_cmd_idx {
                *tidx += old_start;
            }
        }
        let mut bound_scroll = Self::bind_scroll_paint_slots(scroll_node, path, new_scroll_slots);
        if let Some(tidx) = shifted_thumb_idx {
            if let Some(self_slot) = bound_scroll.iter_mut().find(|s| s.path.as_slice() == path) {
                self_slot.slot.thumb_cmd_idx = Some(tidx);
            }
        }
        self.scroll_paint_slots.extend(bound_scroll);

        self.node_paint_slots
            .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
        for s in &mut self.node_paint_slots {
            if s.slot.start >= old_end {
                s.slot.start = (s.slot.start as isize + delta) as usize;
                s.slot.end = (s.slot.end as isize + delta) as usize;
            } else if s.slot.start <= old_start && s.slot.end >= old_end {
                s.slot.end = (s.slot.end as isize + delta) as usize;
            }
        }
        for s in &mut new_node_slots {
            s.start += old_start;
            s.end += old_start;
        }
        let bound_nodes = Self::bind_node_paint_slots(scroll_node, path, new_node_slots);
        self.node_paint_slots.extend(bound_nodes);

        for s in &mut self.portal_paint_slots {
            if s.slot.start >= old_end {
                s.slot.start = (s.slot.start as isize + delta) as usize;
                s.slot.end = (s.slot.end as isize + delta) as usize;
            } else if s.slot.start <= old_start && s.slot.end >= old_end {
                s.slot.end = (s.slot.end as isize + delta) as usize;
            }
        }

        self.display_list_overlay_tail_start =
            (self.display_list_overlay_tail_start as isize + delta) as usize;

        // Refresh transient caret / hover tooltip tail commands cleanly.
        if self.active_focus.is_some()
            || self.hover_tooltip_visible
            || self.display_list.commands.len() > self.display_list_overlay_tail_start
        {
            self.display_list
                .commands
                .truncate(self.display_list_overlay_tail_start);
            self.render_active_input_caret();
            self.render_hover_tooltip();
        }

        self.pending_overlay_damage_rects = None;
        self.last_repaint_portal_only = false;
        self.last_repaint_2d_paint_only = true;
        self.last_display_list_patch_mode = "ScrollSlice";
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);
        self.scroll_display_list_patches += 1;
        true
    }

    /// Resolves raw compositor [`PortalPaintSlot`]s into tree-path-annotated runtime slots.
    fn bind_portal_paint_slots(
        root: &LayoutNode,
        prefix: &[usize],
        raw_slots: Vec<strata_render::compositor::PortalPaintSlot>,
    ) -> Vec<RuntimePortalPaintSlot> {
        if raw_slots.is_empty() {
            return Vec::new();
        }
        let mut by_eid: std::collections::HashMap<strata_primitives::EntityId, Vec<usize>> =
            std::collections::HashMap::with_capacity(raw_slots.len());
        for (idx, s) in raw_slots.iter().enumerate() {
            if s.entity_id.is_valid() {
                by_eid.entry(s.entity_id).or_default().push(idx);
            }
        }
        if by_eid.is_empty() {
            return Vec::new();
        }
        let mut resolved: Vec<Option<Vec<usize>>> = vec![None; raw_slots.len()];
        let mut path_buf = prefix.to_vec();
        fn walk(
            node: &LayoutNode,
            path_buf: &mut Vec<usize>,
            by_eid: &std::collections::HashMap<strata_primitives::EntityId, Vec<usize>>,
            resolved: &mut [Option<Vec<usize>>],
        ) {
            if node.entity_id.is_valid() {
                if let Some(indices) = by_eid.get(&node.entity_id) {
                    for &slot_idx in indices {
                        resolved[slot_idx] = Some(path_buf.clone());
                    }
                }
            }
            for (i, child) in node.children.iter().enumerate() {
                path_buf.push(i);
                walk(child, path_buf, by_eid, resolved);
                path_buf.pop();
            }
        }
        walk(root, &mut path_buf, &by_eid, &mut resolved);
        raw_slots
            .into_iter()
            .zip(resolved)
            .filter_map(|(slot, path_opt)| {
                path_opt.map(|path| RuntimePortalPaintSlot { path, slot })
            })
            .collect()
    }

    /// Returns the path of the deepest Top-Layer `<Portal>` root containing `path`, if any.
    pub(crate) fn owning_top_layer_portal_path(&self, path: &[usize]) -> Option<Vec<usize>> {
        let mut cur = &self.layout_root;
        let mut deepest_portal_len: Option<usize> = None;
        for (depth, &idx) in path.iter().enumerate() {
            cur = cur.children.get(idx)?;
            if cur.is_top_layer {
                deepest_portal_len = Some(depth + 1);
            }
        }
        deepest_portal_len.map(|len| path[..len].to_vec())
    }

    /// Computes a conservative screen-space paint damage rectangle for `node`, returning `None`
    /// if transforms may paint outside `node`'s local bounds.
    pub(crate) fn compute_node_paint_damage_rect(node: &LayoutNode) -> Option<strata_layout::Rect> {
        if !node.style.transform.is_empty()
            || (node.subtree_hit_flags & strata_layout::tree::SUBTREE_HAS_TRANSFORM) != 0
        {
            return None;
        }
        let mut rect = node.geometry.border_box;
        if (node.subtree_hit_flags & strata_layout::tree::SUBTREE_META_VALID) != 0
            && node.subtree_bounds.width > 0.0
            && node.subtree_bounds.height > 0.0
        {
            let x1 = rect.x.min(node.subtree_bounds.x);
            let y1 = rect.y.min(node.subtree_bounds.y);
            let x2 = (rect.x + rect.width).max(node.subtree_bounds.x + node.subtree_bounds.width);
            let y2 = (rect.y + rect.height).max(node.subtree_bounds.y + node.subtree_bounds.height);
            rect = strata_layout::Rect::new(x1, y1, (x2 - x1).max(0.0), (y2 - y1).max(0.0));
        }
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return None;
        }
        let mut pad_l = 4.0f32;
        let mut pad_t = 4.0f32;
        let mut pad_r = 4.0f32;
        let mut pad_b = 4.0f32;
        for sh in &node.style.box_shadow {
            if !sh.inset {
                let blur_spread = sh.blur_radius * 2.5 + sh.spread_radius.max(0.0) + 2.0;
                pad_l = pad_l.max((blur_spread - sh.offset_x).max(0.0));
                pad_r = pad_r.max((blur_spread + sh.offset_x).max(0.0));
                pad_t = pad_t.max((blur_spread - sh.offset_y).max(0.0));
                pad_b = pad_b.max((blur_spread + sh.offset_y).max(0.0));
            }
        }
        if node.style.outline_width > 0.0 {
            let out_pad = node.style.outline_width + node.style.outline_offset.max(0.0) + 2.0;
            pad_l = pad_l.max(out_pad);
            pad_t = pad_t.max(out_pad);
            pad_r = pad_r.max(out_pad);
            pad_b = pad_b.max(out_pad);
        }
        let expand_filter_padding = |filter: &strata_style::effects::BackdropFilter,
                                     pad_l: &mut f32,
                                     pad_t: &mut f32,
                                     pad_r: &mut f32,
                                     pad_b: &mut f32| {
            for op in &filter.operations {
                match *op {
                    strata_style::effects::FilterOp::Blur(r) => {
                        let b = r.max(0.0).ceil() * 3.0 + 4.0;
                        *pad_l = pad_l.max(b);
                        *pad_t = pad_t.max(b);
                        *pad_r = pad_r.max(b);
                        *pad_b = pad_b.max(b);
                    }
                    strata_style::effects::FilterOp::DropShadow {
                        offset_x,
                        offset_y,
                        blur_radius,
                        ..
                    } => {
                        let b = blur_radius.max(0.0).ceil() * 3.0 + 4.0;
                        *pad_l = pad_l.max((b - offset_x).max(0.0));
                        *pad_r = pad_r.max((b + offset_x).max(0.0));
                        *pad_t = pad_t.max((b - offset_y).max(0.0));
                        *pad_b = pad_b.max((b + offset_y).max(0.0));
                    }
                    _ => {}
                }
            }
        };
        if let Some(ref filter) = node.style.filter {
            expand_filter_padding(filter, &mut pad_l, &mut pad_t, &mut pad_r, &mut pad_b);
        }
        if let Some(ref backdrop_filter) = node.style.backdrop_filter {
            expand_filter_padding(
                backdrop_filter,
                &mut pad_l,
                &mut pad_t,
                &mut pad_r,
                &mut pad_b,
            );
        }
        Some(strata_layout::Rect::new(
            rect.x - pad_l,
            rect.y - pad_t,
            rect.width + pad_l + pad_r,
            rect.height + pad_t + pad_b,
        ))
    }

    /// Resolves raw compositor [`NodePaintSlot`]s into tree-path-annotated runtime slots (R4).
    fn bind_node_paint_slots(
        root: &LayoutNode,
        prefix: &[usize],
        raw_slots: Vec<strata_render::compositor::NodePaintSlot>,
    ) -> Vec<RuntimeNodePaintSlot> {
        if raw_slots.is_empty() {
            return Vec::new();
        }
        let mut by_eid: std::collections::HashMap<strata_primitives::EntityId, Vec<usize>> =
            std::collections::HashMap::with_capacity(raw_slots.len());
        for (idx, s) in raw_slots.iter().enumerate() {
            if s.entity_id.is_valid() {
                by_eid.entry(s.entity_id).or_default().push(idx);
            }
        }
        if by_eid.is_empty() {
            return Vec::new();
        }
        let mut resolved: Vec<Option<Vec<usize>>> = vec![None; raw_slots.len()];
        let mut path_buf = prefix.to_vec();
        fn walk(
            node: &LayoutNode,
            path_buf: &mut Vec<usize>,
            by_eid: &std::collections::HashMap<strata_primitives::EntityId, Vec<usize>>,
            resolved: &mut [Option<Vec<usize>>],
        ) {
            if node.entity_id.is_valid() {
                if let Some(indices) = by_eid.get(&node.entity_id) {
                    for &slot_idx in indices {
                        resolved[slot_idx] = Some(path_buf.clone());
                    }
                }
            }
            for (i, child) in node.children.iter().enumerate() {
                path_buf.push(i);
                walk(child, path_buf, by_eid, resolved);
                path_buf.pop();
            }
        }
        walk(root, &mut path_buf, &by_eid, &mut resolved);
        raw_slots
            .into_iter()
            .zip(resolved)
            .filter_map(|(slot, path_opt)| {
                path_opt.map(|path| RuntimeNodePaintSlot { path, slot })
            })
            .collect()
    }

    /// Patches ONLY the 1–2 mutated [`RuntimeNodePaintSlot`] command slices in `self.display_list`
    /// without recompiling an entire `<Portal>` or full document (R4).
    ///
    /// When a node's repainted command slice has the exact same length as its recorded slice (the
    /// common case for `hover:bg-*`, `hover:text-*`, `active:*`, and `transition-colors`), this
    /// overwrites the commands strictly in place with zero `Vec::splice` shifting (`"InPlaceNode"`).
    /// Otherwise it splices only that node's slice (`"NodeSlice"`) and remaps affected slots.
    pub(crate) fn patch_display_list_for_nodes(
        &mut self,
        paths: &[Vec<usize>],
        damage_rects: Option<Vec<strata_layout::Rect>>,
    ) -> bool {
        if self.node_paint_slots.is_empty()
            || paths.is_empty()
            || self.display_list_overlay_tail_start > self.display_list.commands.len()
        {
            return false;
        }

        // Collapse nested paths so we never patch both an ancestor and its descendant slice.
        let mut sorted: Vec<&[usize]> = paths.iter().map(|p| p.as_slice()).collect();
        sorted.sort_unstable();
        let mut collapsed: Vec<&[usize]> = Vec::with_capacity(sorted.len());
        for p in sorted {
            if p.is_empty() {
                return false;
            }
            if collapsed.last().is_some_and(|prev| p.starts_with(prev)) {
                continue;
            }
            collapsed.push(p);
        }

        let mut targets: Vec<(usize, usize, &[usize])> = Vec::with_capacity(collapsed.len());
        for &n_path in &collapsed {
            let Some(node) = Self::get_layout_node(&self.layout_root, n_path) else {
                return false;
            };
            if node.is_top_layer || Self::subtree_has_scene_3d(node) {
                return false;
            }
            let mut matched: Option<(usize, usize)> = None;
            let mut match_count = 0usize;
            for rslot in &self.node_paint_slots {
                if rslot.path.as_slice() == n_path {
                    match_count += 1;
                    if rslot.slot.start <= rslot.slot.end
                        && rslot.slot.end <= self.display_list_overlay_tail_start
                    {
                        matched = Some((rslot.slot.start, rslot.slot.end));
                    }
                }
            }
            let Some((start, end)) = matched else {
                return false;
            };
            if match_count != 1 {
                return false;
            }
            targets.push((start, end, n_path));
        }

        // Sort descending by start index so disjoint slices are patched right-to-left safely.
        targets.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
        // Ensure target command ranges are strictly disjoint (no overlapping slices).
        for win in targets.windows(2) {
            // Since sorted descending: win[0].start >= win[1].start; disjoint requires win[1].end <= win[0].start
            if win[1].1 > win[0].0 {
                return false;
            }
        }

        let compile_start = std::time::Instant::now();
        let scrollbar_overlays = self.build_scrollbar_overlays();
        let mut all_in_place = true;

        for (_orig_start, _orig_end, n_path) in targets {
            let Some(slot_pos) = self
                .node_paint_slots
                .iter()
                .position(|s| s.path.as_slice() == n_path)
            else {
                return false;
            };
            let rslot = self.node_paint_slots[slot_pos].clone();
            let Some(node) = Self::get_layout_node(&self.layout_root, n_path) else {
                return false;
            };

            let (
                sub_list,
                mut new_iso_slots,
                mut new_scroll_slots,
                mut new_canvas2d_slots,
                mut new_node_slots,
            ) = strata_render::compositor::Compositor::paint_node_slot_full(
                node,
                &rslot.slot,
                &scrollbar_overlays,
            );

            let old_start = rslot.slot.start;
            let old_end = rslot.slot.end;
            let old_len = old_end - old_start;
            let new_len = sub_list.commands.len();

            if new_len == old_len {
                // Fast path: zero-splice in-place command overwrite (no Vec memmove or slot shift!).
                for (dst, src) in self.display_list.commands[old_start..old_end]
                    .iter_mut()
                    .zip(sub_list.commands)
                {
                    *dst = src;
                }
                if !new_canvas2d_slots.is_empty() {
                    self.canvas_2d_paint_slots
                        .retain(|s| !(s.cmd_idx >= old_start && s.cmd_idx < old_end));
                    for s in &mut new_canvas2d_slots {
                        s.cmd_idx += old_start;
                    }
                    self.canvas_2d_paint_slots.extend(new_canvas2d_slots);
                }
                if new_node_slots.len() > 1 {
                    self.node_paint_slots
                        .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
                    for s in &mut new_node_slots {
                        s.start += old_start;
                        s.end += old_start;
                    }
                    let bound = Self::bind_node_paint_slots(node, n_path, new_node_slots);
                    self.node_paint_slots.extend(bound);
                }
            } else {
                all_in_place = false;
                let delta = new_len as isize - old_len as isize;
                self.display_list
                    .commands
                    .splice(old_start..old_end, sub_list.commands);

                // Update node_paint_slots
                self.node_paint_slots
                    .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
                for s in &mut self.node_paint_slots {
                    if s.slot.start >= old_end {
                        s.slot.start = (s.slot.start as isize + delta) as usize;
                        s.slot.end = (s.slot.end as isize + delta) as usize;
                    } else if s.slot.start <= old_start && s.slot.end >= old_end {
                        s.slot.end = (s.slot.end as isize + delta) as usize;
                    }
                }
                for s in &mut new_node_slots {
                    s.start += old_start;
                    s.end += old_start;
                }
                let bound_nodes = Self::bind_node_paint_slots(node, n_path, new_node_slots);
                self.node_paint_slots.extend(bound_nodes);

                // Update portal_paint_slots
                for s in &mut self.portal_paint_slots {
                    if s.slot.start >= old_end {
                        s.slot.start = (s.slot.start as isize + delta) as usize;
                        s.slot.end = (s.slot.end as isize + delta) as usize;
                    } else if s.slot.start <= old_start && s.slot.end >= old_end {
                        s.slot.end = (s.slot.end as isize + delta) as usize;
                    }
                }

                // Update isolated_paint_slots
                self.isolated_paint_slots
                    .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
                for s in &mut self.isolated_paint_slots {
                    if s.slot.start >= old_end {
                        s.slot.start = (s.slot.start as isize + delta) as usize;
                        s.slot.end = (s.slot.end as isize + delta) as usize;
                    } else if s.slot.start <= old_start && s.slot.end >= old_end {
                        s.slot.end = (s.slot.end as isize + delta) as usize;
                    }
                }
                for s in &mut new_iso_slots {
                    s.start += old_start;
                    s.end += old_start;
                }
                let bound_iso = Self::bind_isolated_paint_slots(node, n_path, new_iso_slots);
                self.isolated_paint_slots.extend(bound_iso);

                // Update scroll_paint_slots
                self.scroll_paint_slots
                    .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
                for s in &mut self.scroll_paint_slots {
                    if s.slot.start >= old_end {
                        s.slot.start = (s.slot.start as isize + delta) as usize;
                        s.slot.end = (s.slot.end as isize + delta) as usize;
                    } else if s.slot.start <= old_start && s.slot.end >= old_end {
                        s.slot.end = (s.slot.end as isize + delta) as usize;
                    }
                    if let Some(ref mut tidx) = s.slot.thumb_cmd_idx {
                        if *tidx >= old_end {
                            *tidx = (*tidx as isize + delta) as usize;
                        }
                    }
                }
                for s in &mut new_scroll_slots {
                    s.start += old_start;
                    s.end += old_start;
                    if let Some(ref mut tidx) = s.thumb_cmd_idx {
                        *tidx += old_start;
                    }
                }
                let bound_scroll = Self::bind_scroll_paint_slots(node, n_path, new_scroll_slots);
                self.scroll_paint_slots.extend(bound_scroll);

                // Update canvas_2d_paint_slots
                self.canvas_2d_paint_slots
                    .retain(|s| !(s.cmd_idx >= old_start && s.cmd_idx < old_end));
                for s in &mut self.canvas_2d_paint_slots {
                    if s.cmd_idx >= old_end {
                        s.cmd_idx = (s.cmd_idx as isize + delta) as usize;
                    }
                }
                for s in &mut new_canvas2d_slots {
                    s.cmd_idx += old_start;
                }
                self.canvas_2d_paint_slots.extend(new_canvas2d_slots);

                self.display_list_overlay_tail_start =
                    (self.display_list_overlay_tail_start as isize + delta) as usize;
            }
        }

        // Refresh transient top-of-list caret / hover tooltip tail commands cleanly.
        if self.active_focus.is_some()
            || self.hover_tooltip_visible
            || self.display_list.commands.len() > self.display_list_overlay_tail_start
        {
            self.display_list
                .commands
                .truncate(self.display_list_overlay_tail_start);
            self.render_active_input_caret();
            self.render_hover_tooltip();
        }

        if self.gpu_2d_paths_enabled {
            self.gpu_path_pipeline
                .resize(self.viewport_width, self.viewport_height);
            self.gpu_path_pipeline
                .compile_frame(&self.display_list, None);
        }

        let all_in_portals = collapsed
            .iter()
            .all(|p| self.owning_top_layer_portal_path(p).is_some());
        self.pending_scroll_blit = None;
        self.pending_overlay_damage_rects = damage_rects;
        self.last_repaint_portal_only = all_in_portals;
        self.last_repaint_2d_paint_only = true;
        self.last_display_list_patch_mode = if all_in_place {
            "InPlaceNode"
        } else {
            "NodeSlice"
        };
        if all_in_portals {
            self.portal_display_list_patches += 1;
        }
        self.node_display_list_patches += 1;
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);
        true
    }

    /// Splices freshly painted draw commands strictly for the specified Top-Layer `<Portal>` root
    /// slots into `self.display_list` without touching document chrome or underlying 3D viewports.
    pub(crate) fn patch_display_list_for_portals(
        &mut self,
        portal_paths: &[Vec<usize>],
        damage_rects: Option<Vec<strata_layout::Rect>>,
    ) -> bool {
        if self.portal_paint_slots.is_empty()
            || portal_paths.is_empty()
            || self.display_list_overlay_tail_start > self.display_list.commands.len()
        {
            return false;
        }

        let mut targets: Vec<(usize, &[usize])> = Vec::with_capacity(portal_paths.len());
        for p_path in portal_paths {
            let Some(node) = Self::get_layout_node(&self.layout_root, p_path) else {
                return false;
            };
            if !node.is_top_layer || Self::subtree_has_scene_3d(node) {
                return false;
            }
            let mut matched_start: Option<usize> = None;
            let mut match_count = 0usize;
            for rslot in &self.portal_paint_slots {
                if rslot.path.as_slice() == p_path.as_slice() {
                    match_count += 1;
                    if rslot.slot.start <= rslot.slot.end
                        && rslot.slot.end <= self.display_list_overlay_tail_start
                    {
                        matched_start = Some(rslot.slot.start);
                    }
                }
            }
            let Some(start) = matched_start else {
                return false;
            };
            if match_count != 1 {
                return false;
            }
            targets.push((start, p_path.as_slice()));
        }

        // Patch right-to-left (descending start index) so splicing never invalidates earlier slots.
        targets.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));

        let compile_start = std::time::Instant::now();
        let scrollbar_overlays = self.build_scrollbar_overlays();
        for (_orig_start, p_path) in targets {
            let Some(slot_pos) = self
                .portal_paint_slots
                .iter()
                .position(|s| s.path.as_slice() == p_path)
            else {
                return false;
            };
            let rslot = self.portal_paint_slots[slot_pos].clone();
            let Some(portal_node) = Self::get_layout_node(&self.layout_root, p_path) else {
                return false;
            };

            let (
                sub_list,
                mut new_iso_slots,
                mut new_scroll_slots,
                mut new_canvas2d_slots,
                mut new_node_slots,
            ) = strata_render::compositor::Compositor::paint_portal_slot_full_with_nodes(
                portal_node,
                &rslot.slot,
                &scrollbar_overlays,
            );

            let old_start = rslot.slot.start;
            let old_end = rslot.slot.end;
            let old_len = old_end - old_start;
            let new_len = sub_list.commands.len();
            let delta = new_len as isize - old_len as isize;

            self.display_list
                .commands
                .splice(old_start..old_end, sub_list.commands);

            // Update this portal's end and shift any trailing portal slots.
            self.portal_paint_slots[slot_pos].slot.end = (old_end as isize + delta) as usize;
            for (idx, s) in self.portal_paint_slots.iter_mut().enumerate() {
                if idx != slot_pos && s.slot.start >= old_end {
                    s.slot.start = (s.slot.start as isize + delta) as usize;
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                }
            }
            self.isolated_paint_slots
                .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
            for s in &mut self.isolated_paint_slots {
                if s.slot.start >= old_end {
                    s.slot.start = (s.slot.start as isize + delta) as usize;
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                } else if s.slot.start <= old_start && s.slot.end >= old_end {
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                }
            }
            for s in &mut new_iso_slots {
                s.start += old_start;
                s.end += old_start;
            }
            let bound_iso = Self::bind_isolated_paint_slots(portal_node, p_path, new_iso_slots);
            self.isolated_paint_slots.extend(bound_iso);

            self.scroll_paint_slots
                .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
            for s in &mut self.scroll_paint_slots {
                if s.slot.start >= old_end {
                    s.slot.start = (s.slot.start as isize + delta) as usize;
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                } else if s.slot.start <= old_start && s.slot.end >= old_end {
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                }
                if let Some(ref mut tidx) = s.slot.thumb_cmd_idx {
                    if *tidx >= old_end {
                        *tidx = (*tidx as isize + delta) as usize;
                    }
                }
            }
            for s in &mut new_scroll_slots {
                s.start += old_start;
                s.end += old_start;
                if let Some(ref mut tidx) = s.thumb_cmd_idx {
                    *tidx += old_start;
                }
            }
            let bound_scroll = Self::bind_scroll_paint_slots(portal_node, p_path, new_scroll_slots);
            self.scroll_paint_slots.extend(bound_scroll);

            self.canvas_2d_paint_slots
                .retain(|s| !(s.cmd_idx >= old_start && s.cmd_idx < old_end));
            for s in &mut self.canvas_2d_paint_slots {
                if s.cmd_idx >= old_end {
                    s.cmd_idx = (s.cmd_idx as isize + delta) as usize;
                }
            }
            for s in &mut new_canvas2d_slots {
                s.cmd_idx += old_start;
            }
            self.canvas_2d_paint_slots.extend(new_canvas2d_slots);
            self.node_paint_slots
                .retain(|s| !(s.slot.start >= old_start && s.slot.end <= old_end));
            for s in &mut self.node_paint_slots {
                if s.slot.start >= old_end {
                    s.slot.start = (s.slot.start as isize + delta) as usize;
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                } else if s.slot.start <= old_start && s.slot.end >= old_end {
                    s.slot.end = (s.slot.end as isize + delta) as usize;
                }
            }
            for s in &mut new_node_slots {
                s.start += old_start;
                s.end += old_start;
            }
            let bound_nodes = Self::bind_node_paint_slots(portal_node, p_path, new_node_slots);
            self.node_paint_slots.extend(bound_nodes);
            self.display_list_overlay_tail_start =
                (self.display_list_overlay_tail_start as isize + delta) as usize;
        }

        // Refresh transient top-of-list caret / hover tooltip tail commands cleanly.
        if self.active_focus.is_some()
            || self.hover_tooltip_visible
            || self.display_list.commands.len() > self.display_list_overlay_tail_start
        {
            self.display_list
                .commands
                .truncate(self.display_list_overlay_tail_start);
            self.render_active_input_caret();
            self.render_hover_tooltip();
        }

        if self.gpu_2d_paths_enabled {
            self.gpu_path_pipeline
                .resize(self.viewport_width, self.viewport_height);
            self.gpu_path_pipeline
                .compile_frame(&self.display_list, None);
        }

        self.pending_scroll_blit = None;
        self.pending_overlay_damage_rects = damage_rects;
        self.last_repaint_portal_only = true;
        self.last_repaint_2d_paint_only = true;
        self.last_display_list_patch_mode = "PortalSlice";
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);
        self.portal_display_list_patches += 1;
        true
    }

    /// Attempts to satisfy a paint-only restyle of `paths` by patching ONLY the 1–2 affected
    /// per-node slices (R4), falling back to Top-Layer `<Portal>` slots or isolated stacking-context
    /// slots before running a full document display-list compile.
    pub(crate) fn try_patch_display_list_for_restyled_paths(
        &mut self,
        paths: &[Vec<usize>],
        damage_rects: Option<Vec<strata_layout::Rect>>,
    ) -> bool {
        if paths.is_empty() {
            return false;
        }
        // 0. Priority fast path (R4): per-node display-list slice patching (zero-splice in-place
        //    overwrite when command count is unchanged, eliminating full portal & document recompiles).
        if self.patch_display_list_for_nodes(paths, damage_rects.clone()) {
            return true;
        }

        // 1. Check if EVERY mutated path belongs to a Top-Layer `<Portal>`.
        let mut portal_roots: Vec<Vec<usize>> = Vec::with_capacity(paths.len());
        let mut all_in_portals = true;
        for p in paths {
            if let Some(p_root) = self.owning_top_layer_portal_path(p) {
                if !portal_roots.contains(&p_root) {
                    portal_roots.push(p_root);
                }
            } else {
                all_in_portals = false;
                break;
            }
        }
        if all_in_portals
            && !portal_roots.is_empty()
            && self.patch_display_list_for_portals(&portal_roots, damage_rects.clone())
        {
            return true;
        }

        // 2. Otherwise check if EVERY mutated path sits inside a cached isolated stacking context
        //    (e.g., `position: fixed` HUD panel) without touching the rest of the document.
        if !self.isolated_paint_slots.is_empty() {
            let mut iso_roots: Vec<Vec<usize>> = Vec::with_capacity(paths.len());
            let mut all_isolated = true;
            for p in paths {
                let mut best: Option<&[usize]> = None;
                for slot in &self.isolated_paint_slots {
                    if p.starts_with(slot.path.as_slice())
                        && best.is_none_or(|b| slot.path.len() > b.len())
                    {
                        best = Some(slot.path.as_slice());
                    }
                }
                if let Some(b) = best {
                    let owned = b.to_vec();
                    if !iso_roots.contains(&owned) {
                        iso_roots.push(owned);
                    }
                } else {
                    all_isolated = false;
                    break;
                }
            }
            if all_isolated && !iso_roots.is_empty() {
                let root_slices: Vec<&[usize]> = iso_roots.iter().map(|v| v.as_slice()).collect();
                if self.patch_display_list_for_isolated_boundaries(&root_slices) {
                    self.pending_overlay_damage_rects = damage_rects;
                    return true;
                }
            }
        }

        false
    }

    /// Consumes localized screen-space dirty rectangles queued by the most recent in-place
    /// portal or isolated hover patch, if any.
    #[inline]
    pub fn take_pending_overlay_damage_rects(&mut self) -> Option<Vec<strata_layout::Rect>> {
        self.pending_overlay_damage_rects.take()
    }

    /// Peeks at localized screen-space dirty rectangles queued by the most recent in-place
    /// portal or isolated hover patch without consuming them.
    #[inline]
    pub fn peek_pending_overlay_damage_rects(&self) -> Option<&[strata_layout::Rect]> {
        self.pending_overlay_damage_rects.as_deref()
    }

    /// Returns `true` when the most recent display-list repaint patched ONLY Top-Layer `<Portal>`
    /// slots without recompiling the underlying document or 3D viewports.
    #[inline]
    pub fn last_repaint_was_portal_only(&self) -> bool {
        self.last_repaint_portal_only
    }

    /// Number of display-list updates satisfied by splicing ONLY Top-Layer `<Portal>` slots.
    #[inline]
    pub fn portal_display_list_patches(&self) -> u64 {
        self.portal_display_list_patches
    }

    /// Recomputes layout and post-layout passes strictly for isolated boundary subtrees (such as
    /// `position: fixed` HUD overlays or `contain: strict` panels) without invalidating or
    /// running full root layout, spatial, IR, accessibility, or display-list passes across clean
    /// siblings.
    ///
    /// Returns `true` when all boundaries were relaid out cleanly in isolation, or `false`
    /// when a fallback to full [`Self::tick_frame`] is required.
    /// Returns `true` when the most recent display-list mutation touched only 2D paint/hover/
    /// transition/scroll/portal/Canvas2D state without modifying 3D viewports or layout (R3).
    #[inline]
    pub fn last_repaint_was_2d_paint_only(&self) -> bool {
        self.last_repaint_2d_paint_only
    }

    /// Number of display-list updates satisfied by per-node slice/in-place patching (R4).
    #[inline]
    pub fn node_display_list_patches(&self) -> u64 {
        self.node_display_list_patches
    }

    /// Display-list compilation/patching mode recorded for the most recent frame (R7).
    #[inline]
    pub fn last_display_list_patch_mode(&self) -> &'static str {
        self.last_display_list_patch_mode
    }

    /// Records whether the current presented frame reused the offscreen 3D scene cache (R3/R7).
    #[inline]
    pub fn set_last_overlay_only_reuse_3d(&mut self, reuse: bool) {
        self.last_overlay_only_reuse_3d = reuse;
    }

    /// Recomputes layout strictly for the specified isolated / size-invariant boundaries (e.g.
    /// `position: fixed` HUD overlays, `contain: strict` panels, or clipped/scrollable
    /// size-invariant panes) without invalidating or running full root layout across clean siblings.
    ///
    /// Returns `true` when all boundaries were relaid out cleanly in isolation, or `false`
    /// when a fallback to full [`Self::tick_frame`] is required.
    pub(crate) fn tick_isolated_boundaries(&mut self, boundaries: &[Vec<usize>]) -> bool {
        if boundaries.is_empty() {
            return false;
        }

        // Deduplicate and collapse nested boundaries to their outermost isolated root.
        let mut sorted: Vec<&[usize]> = boundaries.iter().map(|p| p.as_slice()).collect();
        sorted.sort_unstable();
        let mut roots: Vec<&[usize]> = Vec::with_capacity(sorted.len());
        for path in sorted {
            if path.is_empty() {
                return false;
            }
            if roots.last().is_some_and(|prev| path.starts_with(prev)) {
                continue;
            }
            roots.push(path);
        }

        // Pre-validate every boundary so we never partially mutate before falling back.
        let mut any_scrollable = false;
        for &bp_path in &roots {
            if self
                .applied_portal_offsets
                .keys()
                .any(|p| p.starts_with(bp_path))
            {
                return false;
            }
            let Some(node) = Self::get_layout_node(&self.layout_root, bp_path) else {
                return false;
            };
            if Self::subtree_has_top_layer_portal(node) {
                return false;
            }
            if !node.is_isolated_relayout_root()
                && !self.layout_root.is_size_invariant_boundary_at_path(bp_path)
            {
                return false;
            }
            if Self::subtree_has_scrollable(node)
                || self
                    .applied_scroll_offsets
                    .keys()
                    .any(|p| p.starts_with(bp_path))
            {
                any_scrollable = true;
            }
        }

        let compute_start = std::time::Instant::now();
        for &bp_path in &roots {
            if any_scrollable {
                self.unapply_scroll_offsets_for_prefix(bp_path);
            }
            if !self.layout_root.recompute_isolated_boundary_at_path(
                bp_path,
                self.viewport_width,
                self.viewport_height,
            ) {
                if any_scrollable {
                    self.apply_scroll_offsets_for_prefix(bp_path);
                    self.rebuild_active_scrollbars();
                }
                return false;
            }
            if let (Some(bp), Some(layout_node)) = (
                Self::find_blueprint_at_path(&self.root_blueprint, bp_path),
                Self::get_layout_node_mut(&mut self.layout_root, bp_path),
            ) {
                Self::clamp_walk(bp, layout_node, self.viewport_width, self.viewport_height);
            }
            if any_scrollable {
                self.apply_scroll_offsets_for_prefix(bp_path);
            }
        }
        if any_scrollable {
            self.rebuild_active_scrollbars();
        }
        if self.has_anchored_portals {
            self.resolve_top_layer_portals();
        }

        self.frame_count += 1;
        self.layout_computations += 1;
        self.isolated_boundary_layouts += 1;

        // Scoped IR geometry sync strictly inside dirty boundaries (falls back if topology changed).
        let mut ir_synced_in_place = true;
        for &bp_path in &roots {
            if !Self::sync_layout_to_ir_for_path(&self.layout_root, &mut self.ir_graph, bp_path) {
                ir_synced_in_place = false;
                break;
            }
        }
        if !ir_synced_in_place {
            self.ir_graph = Self::build_ir_graph(&self.root_blueprint);
            Self::sync_layout_to_ir(&self.layout_root, &mut self.ir_graph);
        }

        self.frame_profile.layout += compute_start.elapsed();
        if perf_logging_enabled() {
            perf_log_ms(
                "compute_layout_isolated_boundary",
                compute_start,
                format!("{} boundary subtree(s)", roots.len()),
            );
        }
        if self.active_focus.is_some() {
            self.sync_active_input_layout();
        }
        if self.has_resize_listeners {
            self.dispatch_resize_observers();
        }
        if !self.spatial_index.update_isolated_boundaries(
            &self.root_blueprint,
            &self.layout_root,
            &roots,
        ) {
            self.spatial_index
                .rebuild(&self.root_blueprint, &self.layout_root);
        }
        self.update_accessibility_tree_for_isolated_boundaries();
        if !self.patch_display_list_for_isolated_boundaries(&roots) {
            if roots.len() != 1 || !self.patch_display_list_for_scroll(roots[0], None) {
                self.compile_display_list();
            }
        }
        true
    }

    /// Returns the current interaction context.
    pub fn interaction_context(&self) -> InteractionContext<'_> {
        InteractionContext {
            hovered_path: self.current_hover_path.as_deref(),
            focused_path: self.current_focus_path.as_deref(),
            is_mouse_down: self.is_mouse_down,
            is_dark_mode: self.is_dark_mode,
        }
    }

    /// Sets the active dark mode state and triggers a layout and style recomputation if changed.
    pub fn set_dark_mode(&mut self, is_dark: bool) -> bool {
        if self.is_dark_mode != is_dark {
            self.is_dark_mode = is_dark;
            self.rebuild_layout_tree();
            true
        } else {
            false
        }
    }

    /// Sets the active focused element path and triggers a layout and style recomputation if changed.
    pub fn set_focus_path(&mut self, path: Option<Vec<usize>>) -> bool {
        if self.current_focus_path != path {
            self.current_focus_path = path;
            self.last_dom_keydown_consumed_char = None;
            self.rebuild_layout_tree();
            true
        } else {
            false
        }
    }

    /// Returns `true` when keyboard focus currently resides in a text input, `<textarea>`,
    /// `contenteditable` element, or code editor widget (`role="textbox"` / `data-strata-code-editor="true"`).
    pub fn is_text_input_focused(&self) -> bool {
        if self.active_focus.is_some() {
            return true;
        }
        let Some(ref path) = self.current_focus_path else {
            return false;
        };
        let Some(bp) = Self::find_blueprint_at_path(&self.root_blueprint, path) else {
            return false;
        };
        if let NodeBlueprint::Element {
            tag, attributes, ..
        } = bp
        {
            if matches!(tag, Tag::Input | Tag::Textarea) {
                return true;
            }
            for attr in attributes {
                if let strata_dom::Attribute::Property { key, value } = attr {
                    if (key == "role" && value.eq_ignore_ascii_case("textbox"))
                        || (key == "data-strata-code-editor"
                            && !matches!(
                                value.to_ascii_lowercase().as_str(),
                                "false" | "0" | "no" | "off"
                            ))
                        || (key.eq_ignore_ascii_case("contenteditable")
                            && !matches!(
                                value.to_ascii_lowercase().as_str(),
                                "false" | "0" | "no" | "off"
                            ))
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Clears and rebuilds the spatial acceleration index.
    pub fn rebuild_spatial_index(&mut self) {
        self.spatial_index
            .rebuild(&self.root_blueprint, &self.layout_root);
    }

    /// Queries the front-most EntityId at point (px, py).
    pub fn query_entity_at_point(&self, px: f32, py: f32) -> Option<strata_primitives::EntityId> {
        self.spatial_index.query_entity_at_point(px, py)
    }

    /// Queries the front-most event listener registered for `event_type` at point (px, py).
    pub fn query_event_at_point(
        &self,
        px: f32,
        py: f32,
        event_type: strata_dom::EventType,
    ) -> Option<(
        strata_primitives::EntityId,
        std::rc::Rc<dyn Fn(strata_dom::Event)>,
        strata_layout::Rect,
    )> {
        self.spatial_index.query_event_at_point(px, py, event_type)
    }

    /// Recursively locates a layout node by its EntityId.
    pub fn find_layout_by_entity(
        &self,
        entity_id: strata_primitives::EntityId,
    ) -> Option<&LayoutNode> {
        self.layout_root.find_by_entity_id(entity_id)
    }

    /// Recursively locates a mutable layout node by its EntityId.
    pub fn find_layout_mut_by_entity(
        &mut self,
        entity_id: strata_primitives::EntityId,
    ) -> Option<&mut LayoutNode> {
        self.layout_root.find_by_entity_id_mut(entity_id)
    }

    /// Recursively locates a blueprint node by its EntityId.
    pub fn find_blueprint_by_entity(
        &self,
        entity_id: strata_primitives::EntityId,
    ) -> Option<&NodeBlueprint> {
        self.root_blueprint.find_by_entity_id(entity_id)
    }

    /// Queries the laid-out border-box rectangle `(x, y, width, height)` for an element by `id`.
    pub fn query_element_rect(&self, element_id: &str) -> Option<strata_layout::Rect> {
        fn find_rec(node: &LayoutNode, target_id: &str) -> Option<strata_layout::Rect> {
            if node.element_id.as_deref() == Some(target_id) {
                return Some(node.geometry.border_box);
            }
            for child in &node.children {
                if let Some(rect) = find_rec(child, target_id) {
                    return Some(rect);
                }
            }
            None
        }
        find_rec(&self.layout_root, element_id)
    }

    /// Warps the OS pointer to window-local `(x, y)` and records the target so the
    /// resulting synthetic motion delta is filtered from `movement_x` / `movement_y`.
    pub fn warp_cursor(&mut self, x: f32, y: f32) {
        self.last_pointer_pos = Some((x, y));
        self.pending_cursor_warp = Some((x, y));
        #[cfg(target_os = "linux")]
        strata_platform::gtk_warp_cursor(x as f64, y as f64);
    }

    /// Alias for [`AppRuntime::warp_cursor`].
    pub fn set_cursor_position(&mut self, x: f32, y: f32) {
        self.warp_cursor(x, y);
    }

    /// Updates `flex_grow`, `flex_shrink`, and optional `flex_basis` on the layout node
    /// matching `element_id` in-place, invalidating only its ancestor chain's layout cache.
    pub fn update_element_flex(
        &mut self,
        element_id: &str,
        flex_grow: f32,
        flex_shrink: f32,
        flex_basis: Option<strata_style::types::Dimension>,
    ) -> bool {
        fn update_rec(
            node: &mut LayoutNode,
            target_id: &str,
            flex_grow: f32,
            flex_shrink: f32,
            flex_basis: Option<strata_style::types::Dimension>,
        ) -> bool {
            if node.element_id.as_deref() == Some(target_id) {
                node.style.flex_grow = flex_grow;
                node.style.flex_shrink = flex_shrink;
                if let Some(basis) = flex_basis {
                    node.style.flex_basis = basis;
                }
                node.invalidate_self_caches();
                return true;
            }
            let mut changed = false;
            for child in &mut node.children {
                if update_rec(child, target_id, flex_grow, flex_shrink, flex_basis) {
                    changed = true;
                }
            }
            if changed {
                node.invalidate_self_caches();
            }
            changed
        }
        update_rec(
            &mut self.layout_root,
            element_id,
            flex_grow,
            flex_shrink,
            flex_basis,
        )
    }

    /// Updates `flex_grow` ratios for multiple `element_id`s in-place and runs an isolated
    /// layout-only pass without rebuilding the DOM, stylesheets, or IR graph.
    pub fn update_split_ratios(&mut self, updates: &[(&str, f32)]) -> bool {
        let mut any_changed = false;
        for &(id, ratio) in updates {
            if self.update_element_flex(id, ratio, 1.0, None) {
                any_changed = true;
            }
        }
        if any_changed {
            self.relayout_in_place();
        }
        any_changed
    }

    /// Recomputes layout, scroll/viewport clamps, resize observers, spatial index, and
    /// display list in-place without rebuilding `layout_root` or `ir_graph`.
    pub fn relayout_in_place(&mut self) {
        self.unapply_scroll_offsets();
        let compute_start = std::time::Instant::now();
        self.layout_root
            .compute_layout(self.viewport_width, self.viewport_height);
        self.layout_computations += 1;
        self.frame_profile.layout += compute_start.elapsed();
        self.apply_viewport_clamps();
        self.apply_scroll_offsets();
        self.dispatch_resize_observers();
        self.spatial_index
            .rebuild(&self.root_blueprint, &self.layout_root);
        self.paint_dirty = true;
        self.compile_display_list();
    }

    /// Returns true if any element in `bp` registers an `EventType::Resize` listener.
    pub(crate) fn blueprint_has_resize_listeners(bp: &NodeBlueprint) -> bool {
        match bp {
            NodeBlueprint::Element {
                attributes,
                children,
                ..
            } => {
                attributes.iter().any(|a| {
                    matches!(
                        a,
                        strata_dom::Attribute::EventListener {
                            event: strata_dom::EventType::Resize,
                            ..
                        }
                    )
                }) || children.iter().any(Self::blueprint_has_resize_listeners)
            }
            NodeBlueprint::Fragment(children) => {
                children.iter().any(Self::blueprint_has_resize_listeners)
            }
            _ => false,
        }
    }

    /// Dispatches `EventType::Resize` (`onresize`) callbacks for any element whose laid-out
    /// `(width, height)` changed since the last observation. Returns `true` if any callback fired.
    pub fn dispatch_resize_observers(&mut self) -> bool {
        if !self.has_resize_listeners {
            return false;
        }
        let mut pending: Vec<(std::rc::Rc<dyn Fn(strata_dom::Event)>, strata_layout::Rect)> =
            Vec::new();
        let mut active_ids = std::collections::HashSet::new();
        let mut path = Vec::new();

        #[allow(clippy::too_many_arguments)]
        fn collect_rec(
            bp: &NodeBlueprint,
            layout: &LayoutNode,
            path: &mut Vec<usize>,
            path_node_ids: &std::collections::HashMap<Vec<usize>, u64>,
            observed: &mut std::collections::HashMap<u64, (f32, f32)>,
            active_ids: &mut std::collections::HashSet<u64>,
            pending: &mut Vec<(std::rc::Rc<dyn Fn(strata_dom::Event)>, strata_layout::Rect)>,
        ) {
            match bp {
                NodeBlueprint::Element {
                    attributes,
                    children,
                    ..
                } => {
                    let node_id = path_node_ids
                        .get(path)
                        .copied()
                        .unwrap_or_else(|| path_to_node_id(path));
                    let mut resize_handlers = Vec::new();
                    for attr in attributes {
                        if let strata_dom::Attribute::EventListener {
                            event: strata_dom::EventType::Resize,
                            handler,
                        } = attr
                        {
                            resize_handlers.push(handler.clone());
                        }
                    }
                    if !resize_handlers.is_empty() {
                        active_ids.insert(node_id);
                        let w = layout.geometry.border_box.width;
                        let h = layout.geometry.border_box.height;
                        let changed = match observed.get(&node_id) {
                            Some(&(pw, ph)) => (w - pw).abs() > 0.25 || (h - ph).abs() > 0.25,
                            None => true,
                        };
                        if changed {
                            observed.insert(node_id, (w, h));
                            for handler in resize_handlers {
                                pending.push((handler, layout.geometry.border_box));
                            }
                        }
                    }
                    let mut flat = Vec::new();
                    for c in children {
                        AppRuntime::flatten_blueprints(c, &mut flat);
                    }
                    for (idx, child_layout) in layout.children.iter().enumerate() {
                        if let Some(&child_bp) = flat.get(idx) {
                            path.push(idx);
                            collect_rec(
                                child_bp,
                                child_layout,
                                path,
                                path_node_ids,
                                observed,
                                active_ids,
                                pending,
                            );
                            path.pop();
                        }
                    }
                }
                NodeBlueprint::Fragment(children) => {
                    let mut flat = Vec::new();
                    for c in children {
                        AppRuntime::flatten_blueprints(c, &mut flat);
                    }
                    for (idx, child_layout) in layout.children.iter().enumerate() {
                        if let Some(&child_bp) = flat.get(idx) {
                            path.push(idx);
                            collect_rec(
                                child_bp,
                                child_layout,
                                path,
                                path_node_ids,
                                observed,
                                active_ids,
                                pending,
                            );
                            path.pop();
                        }
                    }
                }
                _ => {}
            }
        }

        collect_rec(
            &self.root_blueprint,
            &self.layout_root,
            &mut path,
            &self.path_node_ids,
            &mut self.observed_element_sizes,
            &mut active_ids,
            &mut pending,
        );
        self.observed_element_sizes
            .retain(|id, _| active_ids.contains(id));

        if pending.is_empty() {
            return false;
        }
        for (handler, rect) in pending {
            let mut ev = strata_dom::Event::new(strata_dom::EventType::Resize);
            ev.client_x = rect.x as f64;
            ev.client_y = rect.y as f64;
            ev.offset_x = rect.width as f64;
            ev.offset_y = rect.height as f64;
            ev.width = rect.width as f64;
            ev.height = rect.height as f64;
            handler(ev);
        }
        true
    }

    fn element_attr_value<'a>(
        attrs: &'a [strata_dom::Attribute],
        key_name: &str,
    ) -> Option<&'a str> {
        attrs.iter().find_map(|a| match a {
            strata_dom::Attribute::Property { key, value } if key == key_name => {
                Some(value.as_str())
            }
            _ => None,
        })
    }

    fn scene_payloads_share_retained_handle(
        s1: &std::sync::Arc<dyn std::any::Any + Send + Sync>,
        s2: &std::sync::Arc<dyn std::any::Any + Send + Sync>,
    ) -> bool {
        fn extract(
            any: &std::sync::Arc<dyn std::any::Any + Send + Sync>,
        ) -> Option<&strata_render::scene3d::Scene3D> {
            any.downcast_ref::<strata_render::scene3d::Scene3D>()
                .or_else(|| {
                    any.downcast_ref::<std::sync::Arc<strata_render::scene3d::Scene3D>>()
                        .map(|a| a.as_ref())
                })
        }
        let (Some(a), Some(b)) = (extract(s1), extract(s2)) else {
            return false;
        };
        let (Some(h1), Some(h2)) = (a.retained_handle(), b.retained_handle()) else {
            return false;
        };
        h1.ptr_eq(h2)
            && a.meshes.len() == b.meshes.len()
            && a.lights.len() == b.lights.len()
            && a.retained_terrain().is_none()
            && b.retained_terrain().is_none()
            && (a.meshes.is_empty() && a.lights.is_empty()
                || a.cache_fingerprint() == b.cache_fingerprint())
    }

    fn attributes_visually_equal(a: &[strata_dom::Attribute], b: &[strata_dom::Attribute]) -> bool {
        let mut iter_a = a.iter().filter(|attr| {
            !matches!(
                attr,
                strata_dom::Attribute::EventListener { .. } | strata_dom::Attribute::Entity(_)
            )
        });
        let mut iter_b = b.iter().filter(|attr| {
            !matches!(
                attr,
                strata_dom::Attribute::EventListener { .. } | strata_dom::Attribute::Entity(_)
            )
        });
        loop {
            match (iter_a.next(), iter_b.next()) {
                (None, None) => return true,
                (Some(x), Some(y)) => match (x, y) {
                    (
                        strata_dom::Attribute::Property { key: k1, value: v1 },
                        strata_dom::Attribute::Property { key: k2, value: v2 },
                    ) if k1 == k2 && v1 == v2 => {}
                    (
                        strata_dom::Attribute::DirectStyle(d1),
                        strata_dom::Attribute::DirectStyle(d2),
                    ) if std::rc::Rc::ptr_eq(d1, d2) => {}
                    (
                        strata_dom::Attribute::ScenePayload(s1),
                        strata_dom::Attribute::ScenePayload(s2),
                    ) if std::sync::Arc::ptr_eq(s1, s2)
                        || Self::scene_payloads_share_retained_handle(s1, s2) => {}
                    _ => return false,
                },
                _ => return false,
            }
        }
    }

    fn inherited_style_equal(
        a: &strata_style::ComputedStyle,
        b: &strata_style::ComputedStyle,
    ) -> bool {
        a.color == b.color
            && a.font_family == b.font_family
            && a.font_size == b.font_size
            && a.root_font_size == b.root_font_size
            && a.font_weight == b.font_weight
            && a.font_style == b.font_style
            && a.text_align == b.text_align
            && a.line_height == b.line_height
            && a.letter_spacing == b.letter_spacing
            && a.text_decoration == b.text_decoration
            && a.text_transform == b.text_transform
            && a.text_overflow == b.text_overflow
            && a.white_space == b.white_space
            && a.cursor == b.cursor
            && a.user_select == b.user_select
            && a.pointer_events == b.pointer_events
            && a.visibility == b.visibility
            && a.caret_color == b.caret_color
            && a.border_collapse == b.border_collapse
            && a.border_spacing == b.border_spacing
            && a.caption_side == b.caption_side
            && a.custom_properties == b.custom_properties
    }

    fn blueprint_visually_equal(a: &NodeBlueprint, b: &NodeBlueprint) -> bool {
        match (a, b) {
            (NodeBlueprint::Text(t1), NodeBlueprint::Text(t2)) => t1 == t2,
            (NodeBlueprint::Empty, NodeBlueprint::Empty) => true,
            (
                NodeBlueprint::Element {
                    tag: t1,
                    classes: cls1,
                    attributes: a1,
                    children: c1,
                },
                NodeBlueprint::Element {
                    tag: t2,
                    classes: cls2,
                    attributes: a2,
                    children: c2,
                },
            ) => {
                t1 == t2
                    && cls1 == cls2
                    && c1.len() == c2.len()
                    && Self::attributes_visually_equal(a1, a2)
                    && c1
                        .iter()
                        .zip(c2.iter())
                        .all(|(x, y)| Self::blueprint_visually_equal(x, y))
            }
            _ => false,
        }
    }

    /// Reconciles `layout_node` in-place from `old_bp` to `new_bp`, preserving W3C CSS property
    /// inheritance top-down from `parent_style`.
    /// Returns `None` if a structural mismatch requires a full subtree rebuild,
    /// `Some(true)` if any layout cache in this subtree was invalidated, or
    /// Materializes `CascadeElementMeta` for a single blueprint element at `node_path` on demand
    /// (called only when a node actually needs style re-resolution during reconciliation or fast hover).
    pub(crate) fn materialize_cascade_meta(
        bp: &NodeBlueprint,
        node_path: &[usize],
        ctx: &crate::runtime::InteractionContext,
        group_state: (bool, bool, bool),
    ) -> Option<CascadeElementMeta> {
        let NodeBlueprint::Element {
            tag,
            classes,
            attributes,
            ..
        } = bp
        else {
            return None;
        };
        if Self::is_style_tag(tag) {
            return None;
        }
        let is_hovered = ctx.hovered_path.is_some_and(|h| h.starts_with(node_path));
        let is_focused = ctx.focused_path.is_some_and(|f| f.starts_with(node_path));
        let is_active = is_hovered && ctx.is_mouse_down;
        let is_disabled = attributes.iter().any(|attr| match attr {
            strata_dom::Attribute::Property { key, value } => {
                key.eq_ignore_ascii_case("disabled") && !value.eq_ignore_ascii_case("false")
            }
            _ => false,
        });
        let (class_vec, id_val, attr_vec) =
            Self::extract_element_selector_meta(classes, attributes);
        Some(CascadeElementMeta {
            tag: Self::tag_as_str(tag),
            classes: class_vec,
            id: id_val,
            attributes: attr_vec,
            pseudo_state: strata_style::selector::PseudoState {
                is_hovered,
                is_focused,
                is_active,
                is_disabled,
                is_dark: ctx.is_dark_mode,
                is_group_hovered: group_state.0,
                is_group_focused: group_state.1,
                is_group_active: group_state.2,
            },
        })
    }

    pub(crate) fn materialize_ancestor_metas(
        ancestor_stack: &[(&NodeBlueprint, (bool, bool, bool))],
        path_buf: &[usize],
        ctx: &crate::runtime::InteractionContext,
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: &StylesheetSelectorIndex,
    ) -> Vec<CascadeElementMeta> {
        if stylesheets.is_empty() || !sheet_index.has_descendant_combinator_rules {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(ancestor_stack.len());
        for (depth_idx, &(anc_bp, anc_group)) in ancestor_stack.iter().enumerate() {
            let anc_path = &path_buf[..depth_idx.min(path_buf.len())];
            if let Some(meta) = Self::materialize_cascade_meta(anc_bp, anc_path, ctx, anc_group) {
                out.push(meta);
            }
        }
        out
    }

    pub(crate) fn materialize_preceding_sibling_metas(
        siblings: &[NodeBlueprint],
        child_idx: usize,
        parent_path: &[usize],
        ctx: &crate::runtime::InteractionContext,
        group_state: (bool, bool, bool),
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: &StylesheetSelectorIndex,
    ) -> Vec<CascadeElementMeta> {
        if stylesheets.is_empty()
            || !sheet_index.has_sibling_combinator_or_positional_rules
            || child_idx == 0
        {
            return Vec::new();
        }
        let mut sib_path = Vec::with_capacity(parent_path.len() + 1);
        sib_path.extend_from_slice(parent_path);
        sib_path.push(0);
        let mut out = Vec::with_capacity(child_idx);
        for (j, sib_bp) in siblings[..child_idx].iter().enumerate() {
            if let Some(last) = sib_path.last_mut() {
                *last = j;
            }
            if let Some(meta) = Self::materialize_cascade_meta(sib_bp, &sib_path, ctx, group_state)
            {
                out.push(meta);
            }
        }
        out
    }

    /// Incrementally reconciles `layout_node` in place against `old_bp` and `new_bp`.
    ///
    /// Supports static `<style>` sheets (`:root` variables, class/tag/combinator rules),
    /// active `:focus`/`:hover` interaction paths, `group-*` markers, and isolated relayout
    /// boundaries (`position: fixed` overlays and CSS containment containers) while keeping
    /// unchanged subtrees O(1) zero-allocation.
    ///
    /// Returns:
    /// - `None` if this node cannot be reconciled in place (caller should rebuild it),
    /// - `Some(ReconcileOutcome::Unchanged)` if the entire subtree is visually identical,
    /// - `Some(ReconcileOutcome::MutatedIsolatedBoundary)` if all mutations were confined
    ///   inside one or more isolated relayout roots appended to `isolated_boundaries` (ancestor
    ///   layout caches are preserved intact!),
    /// - `Some(ReconcileOutcome::MutatedInFlow)` if normal-flow layout caches must be invalidated.
    #[allow(clippy::too_many_arguments)]
    fn sync_entity_ids_recursive(new_bp: &NodeBlueprint, layout_node: &mut LayoutNode) -> u32 {
        if let Some(eid) = new_bp.entity_id() {
            layout_node.entity_id = eid;
        }
        let mut count = 1u32;
        if let NodeBlueprint::Element { children, .. } = new_bp {
            for (c_bp, c_lo) in children.iter().zip(layout_node.children.iter_mut()) {
                count += Self::sync_entity_ids_recursive(c_bp, c_lo);
            }
        }
        count
    }

    #[allow(clippy::too_many_arguments)]
    fn reconcile_layout_subtree<'a>(
        old_bp: &NodeBlueprint,
        new_bp: &'a NodeBlueprint,
        layout_node: &mut LayoutNode,
        parent_style: Option<&strata_style::ComputedStyle>,
        parent_inherited_changed: bool,
        ancestor_selector_changed: bool,
        force_restyle_self: bool,
        active_state_changed: bool,
        old_hover: Option<&[usize]>,
        old_focus: Option<&[usize]>,
        path_buf: &mut Vec<usize>,
        ancestor_stack: &mut Vec<(&'a NodeBlueprint, (bool, bool, bool))>,
        sibling_bps: &[NodeBlueprint],
        sibling_idx: usize,
        is_last_element_child: bool,
        group_state: (bool, bool, bool),
        stylesheets: &[std::sync::Arc<strata_style::StyleSheet>],
        sheet_index: &StylesheetSelectorIndex,
        ctx: &crate::runtime::InteractionContext,
        stats: &mut ReconcileStats,
        isolated_boundaries: &mut Vec<Vec<usize>>,
        mutated_in_flow_paths: &mut Vec<(Vec<usize>, bool)>,
        style_tag_mutated: &mut bool,
    ) -> Option<ReconcileOutcome> {
        let active_restyle_self =
            active_state_changed && ctx.hovered_path.is_some_and(|h| h.starts_with(path_buf));
        let force_restyle_self = force_restyle_self || active_restyle_self;
        match (old_bp, new_bp) {
            (NodeBlueprint::Text(t1), NodeBlueprint::Text(t2)) => {
                if t1 == t2 && !parent_inherited_changed && !force_restyle_self {
                    stats.reused_subtrees += 1;
                    Some(ReconcileOutcome::Unchanged)
                } else {
                    *layout_node = Self::build_text_leaf_layout_node(t2.clone(), parent_style);
                    stats.rebuilt_nodes += 1;
                    mutated_in_flow_paths.push((path_buf.clone(), false));
                    Some(ReconcileOutcome::MutatedInFlow)
                }
            }
            (NodeBlueprint::Empty, NodeBlueprint::Empty) => {
                stats.reused_subtrees += 1;
                Some(ReconcileOutcome::Unchanged)
            }
            (
                NodeBlueprint::Element {
                    tag: t1,
                    children: c1,
                    ..
                },
                NodeBlueprint::Element {
                    tag: t2,
                    children: c2,
                    ..
                },
            ) if t1 == t2 && Self::is_style_tag(t1) => {
                if Self::hash_style_element_children(c1) != Self::hash_style_element_children(c2) {
                    *style_tag_mutated = true;
                }
                if let Some(eid) = new_bp.entity_id() {
                    layout_node.entity_id = eid;
                }
                stats.reused_subtrees += 1;
                Some(ReconcileOutcome::Unchanged)
            }
            (NodeBlueprint::Element { tag: t1, .. }, NodeBlueprint::Element { tag: t2, .. })
                if t1 == t2
                    && matches!(
                        t1,
                        strata_dom::Tag::Svg
                            | strata_dom::Tag::Path
                            | strata_dom::Tag::Input
                            | strata_dom::Tag::Textarea
                            | strata_dom::Tag::Img
                            | strata_dom::Tag::Canvas
                            | strata_dom::Tag::Custom("Canvas3D")
                    ) =>
            {
                if !parent_inherited_changed
                    && !ancestor_selector_changed
                    && !force_restyle_self
                    && Self::blueprint_visually_equal(old_bp, new_bp)
                {
                    if let Some(eid) = new_bp.entity_id() {
                        layout_node.entity_id = eid;
                    }
                    stats.reused_subtrees += 1;
                    Some(ReconcileOutcome::Unchanged)
                } else {
                    None
                }
            }
            (
                NodeBlueprint::Element {
                    tag: t1,
                    classes: cls1,
                    attributes: a1,
                    children: c1,
                },
                NodeBlueprint::Element {
                    tag: t2,
                    classes: cls2,
                    attributes: a2,
                    children: c2,
                },
            ) if t1 == t2
                && !layout_node.is_top_layer
                && layout_node.children.len() == c1.len()
                && Self::element_attr_value(a1, "key") == Self::element_attr_value(a2, "key")
                && Self::element_attr_value(a1, "id") == Self::element_attr_value(a2, "id") =>
            {
                let was_isolated_fixed = !path_buf.is_empty()
                    && layout_node.style.position == strata_style::types::Position::Fixed
                    && layout_node.style.display != strata_style::types::Display::None
                    && !layout_node.is_top_layer;
                let interaction_inside =
                    |p: Option<&[usize]>| p.is_some_and(|x| x.starts_with(path_buf));
                let hover_unchanged_here = (!interaction_inside(old_hover)
                    && !interaction_inside(ctx.hovered_path))
                    || old_hover == ctx.hovered_path;
                let focus_unchanged_here = (!interaction_inside(old_focus)
                    && !interaction_inside(ctx.focused_path))
                    || old_focus == ctx.focused_path;
                // R5: O(1) fast-path skip for unchanged signal-scoped `memo_view` subtrees
                // (avoids recursive `blueprint_visually_equal` and `sync_entity_ids_recursive` walks).
                if !parent_inherited_changed
                    && !ancestor_selector_changed
                    && !force_restyle_self
                    && !active_state_changed
                    && hover_unchanged_here
                    && focus_unchanged_here
                {
                    if let (Some(s1), Some(s2)) = (
                        Self::element_attr_value(a1, strata_dom::STRATA_MEMO_STAMP_ATTR),
                        Self::element_attr_value(a2, strata_dom::STRATA_MEMO_STAMP_ATTR),
                    ) {
                        if s1 == s2 && c1.len() == c2.len() {
                            stats.reused_subtrees += 1 + layout_node.children.len() as u32;
                            return Some(ReconcileOutcome::Unchanged);
                        }
                    }
                }
                let self_props_changed = cls1 != cls2 || !Self::attributes_visually_equal(a1, a2);
                if !self_props_changed
                    && !parent_inherited_changed
                    && !ancestor_selector_changed
                    && !force_restyle_self
                    && !active_state_changed
                    && hover_unchanged_here
                    && focus_unchanged_here
                    && c1.len() == c2.len()
                    && Self::blueprint_visually_equal(old_bp, new_bp)
                {
                    stats.reused_subtrees += Self::sync_entity_ids_recursive(new_bp, layout_node);
                    return Some(ReconcileOutcome::Unchanged);
                }
                let single_text_changed = c1.len() == 1
                    && c2.len() == 1
                    && matches!(
                        (&c1[0], &c2[0]),
                        (NodeBlueprint::Text(x), NodeBlueprint::Text(y)) if x != y
                    );

                let (self_rewritten, child_inherited_changed) = if self_props_changed
                    || parent_inherited_changed
                    || ancestor_selector_changed
                    || force_restyle_self
                    || single_text_changed
                {
                    let shallow_bp = NodeBlueprint::Element {
                        tag: *t2,
                        classes: cls2.clone(),
                        attributes: a2.clone(),
                        children: Vec::new(),
                    };
                    let mut ancestors_meta = Self::materialize_ancestor_metas(
                        ancestor_stack,
                        path_buf,
                        ctx,
                        stylesheets,
                        sheet_index,
                    );
                    let parent_path_len = path_buf.len().saturating_sub(1);
                    let preceding_sibs = if !path_buf.is_empty() {
                        Self::materialize_preceding_sibling_metas(
                            sibling_bps,
                            sibling_idx,
                            &path_buf[..parent_path_len],
                            ctx,
                            group_state,
                            stylesheets,
                            sheet_index,
                        )
                    } else {
                        Vec::new()
                    };
                    let mut updated = Self::build_layout_tree_full(
                        &shallow_bp,
                        parent_style,
                        path_buf,
                        ctx,
                        stylesheets,
                        &mut ancestors_meta,
                        &preceding_sibs,
                        is_last_element_child,
                        group_state,
                    );
                    Self::apply_single_text_inline_intrinsic_sizing(&mut updated.style, c2);
                    if let Some(eid) = new_bp.entity_id() {
                        updated.entity_id = eid;
                    }
                    let inh_changed =
                        !Self::inherited_style_equal(&layout_node.style, &updated.style);
                    updated.children = std::mem::take(&mut layout_node.children);
                    *layout_node = updated;
                    stats.rebuilt_nodes += 1;
                    (true, inh_changed)
                } else {
                    if let Some(eid) = new_bp.entity_id() {
                        layout_node.entity_id = eid;
                    }
                    (false, false)
                };

                let child_group_state = if Self::classes_have_group_marker(cls2) {
                    let self_hovered = ctx.hovered_path.is_some_and(|h| h.starts_with(path_buf));
                    let self_focused = ctx.focused_path.is_some_and(|f| f.starts_with(path_buf));
                    let self_active = self_hovered && ctx.is_mouse_down;
                    (
                        group_state.0 || self_hovered,
                        group_state.1 || self_focused,
                        group_state.2 || self_active,
                    )
                } else {
                    group_state
                };
                let old_group_marker = Self::classes_have_group_marker(cls1);
                let group_marker_changed =
                    old_group_marker != Self::classes_have_group_marker(cls2);
                let next_ancestor_selector_changed = ancestor_selector_changed
                    || group_marker_changed
                    || (self_props_changed && sheet_index.has_descendant_combinator_rules);

                let parent_style_for_children = &layout_node.style;
                let layout_children = &mut layout_node.children;
                let child_count_changed = c1.len() != c2.len();
                let mut children_mutated_in_flow = child_count_changed;
                let mut children_mutated_isolated = false;
                let common = c1.len().min(c2.len());
                let last_elem_idx = if !stylesheets.is_empty()
                    && sheet_index.has_sibling_combinator_or_positional_rules
                {
                    c2.iter().rposition(|bp| {
                        matches!(bp, NodeBlueprint::Element { tag, .. } if !Self::is_style_tag(tag))
                    })
                } else {
                    None
                };

                ancestor_stack.push((new_bp, group_state));
                let mut preceding_sibling_mutated = false;

                for i in 0..common {
                    path_buf.push(i);
                    let is_last_child = last_elem_idx.map_or(i + 1 == c2.len(), |l| l == i);
                    // If child count changed and a hover/focus path runs through this child,
                    // force re-style so shifted indices never keep stale pseudo styles.
                    let interaction_shifted = child_count_changed
                        && (ctx.hovered_path.is_some_and(|h| h.starts_with(path_buf))
                            || ctx.focused_path.is_some_and(|f| f.starts_with(path_buf)));
                    let positional_affected = sheet_index
                        .has_sibling_combinator_or_positional_rules
                        && (preceding_sibling_mutated
                            || (child_count_changed && (i + 1 == common || is_last_child)));
                    let child_force_restyle = interaction_shifted || positional_affected;

                    match Self::reconcile_layout_subtree(
                        &c1[i],
                        &c2[i],
                        &mut layout_children[i],
                        Some(parent_style_for_children),
                        child_inherited_changed,
                        next_ancestor_selector_changed,
                        child_force_restyle,
                        active_state_changed,
                        old_hover,
                        old_focus,
                        path_buf,
                        ancestor_stack,
                        c2,
                        i,
                        is_last_child,
                        child_group_state,
                        stylesheets,
                        sheet_index,
                        ctx,
                        stats,
                        isolated_boundaries,
                        mutated_in_flow_paths,
                        style_tag_mutated,
                    ) {
                        Some(ReconcileOutcome::Unchanged) => {}
                        Some(ReconcileOutcome::MutatedIsolatedBoundary) => {
                            children_mutated_isolated = true;
                        }
                        Some(ReconcileOutcome::MutatedInFlow) => {
                            children_mutated_in_flow = true;
                            if sheet_index.has_sibling_combinator_or_positional_rules {
                                preceding_sibling_mutated = true;
                            }
                        }
                        None => {
                            if Self::subtree_contains_style_tag(&c1[i])
                                || Self::subtree_contains_style_tag(&c2[i])
                            {
                                *style_tag_mutated = true;
                            }
                            let mut ancestors_meta = Self::materialize_ancestor_metas(
                                ancestor_stack,
                                path_buf,
                                ctx,
                                stylesheets,
                                sheet_index,
                            );
                            let parent_path_len = path_buf.len().saturating_sub(1);
                            let preceding_sibs = Self::materialize_preceding_sibling_metas(
                                c2,
                                i,
                                &path_buf[..parent_path_len],
                                ctx,
                                child_group_state,
                                stylesheets,
                                sheet_index,
                            );
                            layout_children[i] = Self::build_layout_tree_full(
                                &c2[i],
                                Some(parent_style_for_children),
                                path_buf,
                                ctx,
                                stylesheets,
                                &mut ancestors_meta,
                                &preceding_sibs,
                                is_last_child,
                                child_group_state,
                            );
                            stats.rebuilt_nodes += 1;
                            children_mutated_in_flow = true;
                            mutated_in_flow_paths.push((path_buf.clone(), false));
                            if sheet_index.has_sibling_combinator_or_positional_rules {
                                preceding_sibling_mutated = true;
                            }
                        }
                    }
                    path_buf.pop();
                }

                if c2.len() < c1.len() {
                    if c1[common..].iter().any(Self::subtree_contains_style_tag) {
                        *style_tag_mutated = true;
                    }
                    layout_children.truncate(c2.len());
                } else if c2.len() > c1.len() {
                    for (offset, nc) in c2[common..].iter().enumerate() {
                        if Self::subtree_contains_style_tag(nc) {
                            *style_tag_mutated = true;
                        }
                        let idx = common + offset;
                        path_buf.push(idx);
                        let is_last_child = last_elem_idx.map_or(idx + 1 == c2.len(), |l| l == idx);
                        let mut ancestors_meta = Self::materialize_ancestor_metas(
                            ancestor_stack,
                            path_buf,
                            ctx,
                            stylesheets,
                            sheet_index,
                        );
                        let parent_path_len = path_buf.len().saturating_sub(1);
                        let preceding_sibs = Self::materialize_preceding_sibling_metas(
                            c2,
                            idx,
                            &path_buf[..parent_path_len],
                            ctx,
                            child_group_state,
                            stylesheets,
                            sheet_index,
                        );
                        layout_children.push(Self::build_layout_tree_full(
                            nc,
                            Some(parent_style_for_children),
                            path_buf,
                            ctx,
                            stylesheets,
                            &mut ancestors_meta,
                            &preceding_sibs,
                            is_last_child,
                            child_group_state,
                        ));
                        stats.rebuilt_nodes += 1;
                        path_buf.pop();
                    }
                }
                ancestor_stack.pop();

                if self_rewritten || children_mutated_in_flow {
                    // Refresh bottom-up group-hover descendant flag after child reconciliation.
                    if (layout_node.interaction_flags & strata_layout::NODE_INTERACTION_FLAGS_VALID)
                        != 0
                    {
                        let child_has_gh = layout_node.children.iter().any(|c| {
                            (c.interaction_flags & strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT)
                                != 0
                        });
                        if child_has_gh
                            || (layout_node.interaction_flags & strata_layout::NODE_SELF_GROUP_HOVER)
                                != 0
                        {
                            layout_node.interaction_flags |=
                                strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT;
                            if (layout_node.interaction_flags & strata_layout::NODE_HAS_GROUP_MARKER)
                                != 0
                                && child_has_gh
                            {
                                layout_node.interaction_flags |=
                                    strata_layout::NODE_HAS_HOVER_EFFECT;
                            }
                        } else {
                            layout_node.interaction_flags &=
                                !strata_layout::NODE_HAS_GROUP_HOVER_DESCENDANT;
                        }
                    }

                    layout_node.inline_items.clear();
                    layout_node.line_boxes.clear();
                    layout_node.invalidate_self_caches();

                    let is_isolated_fixed_mutation = was_isolated_fixed
                        && layout_node.is_isolated_relayout_root()
                        && layout_node.style.position == strata_style::types::Position::Fixed
                        && (!self_props_changed
                            || !sheet_index.has_sibling_combinator_or_positional_rules);
                    let is_isolated_containment_mutation = !path_buf.is_empty()
                        && !self_rewritten
                        && layout_node.is_layout_boundary()
                        && !layout_node.is_top_layer;
                    if is_isolated_fixed_mutation || is_isolated_containment_mutation {
                        // Remove descendant in-flow mutation markers now subsumed by this boundary.
                        mutated_in_flow_paths
                            .retain(|(p, _)| !p.starts_with(path_buf.as_slice()));
                        isolated_boundaries.push(path_buf.clone());
                        Some(ReconcileOutcome::MutatedIsolatedBoundary)
                    } else {
                        if self_rewritten {
                            mutated_in_flow_paths.push((path_buf.clone(), false));
                        } else if child_count_changed {
                            mutated_in_flow_paths.push((path_buf.clone(), true));
                        }
                        Some(ReconcileOutcome::MutatedInFlow)
                    }
                } else if children_mutated_isolated {
                    // Mutations happened strictly inside isolated descendant boundaries; keep
                    // this ancestor's layout cache valid so clean siblings are never relaid out.
                    Some(ReconcileOutcome::MutatedIsolatedBoundary)
                } else {
                    stats.reused_subtrees += 1;
                    Some(ReconcileOutcome::Unchanged)
                }
            }
            _ => None,
        }
    }

    /// Re-evaluates a root [`View`] closure inside an implicit root component scope (when no outer
    /// `#[component]` scope is active) and updates the runtime tree cleanly, preserving top-level
    /// unkeyed sibling isolation and triggering unmount cleanups.
    pub fn update_root<F: FnOnce() -> View>(&mut self, root: F) {
        let view_start = std::time::Instant::now();
        let new_view = strata_dom::with_root_component_scope(root);
        self.frame_profile.view_render += view_start.elapsed();
        self.update_view(new_view);
    }

    /// Updates the application root view, incrementally reconciling unchanged subtrees
    /// and compiling a new display list.
    pub fn update_view(&mut self, new_view: View) {
        let animations_were_active = self.had_active_animations || self.has_active_animations();
        if animations_were_active {
            self.unapply_scroll_offsets();
            self.applied_scroll_offsets.clear();
            self.applied_portal_offsets.clear();
            self.restore_base_styles_to_layout_tree();
        }
        let mut next_blueprint = new_view.root.flatten_fragments();
        next_blueprint.ensure_entity_ids();
        let old_blueprint = std::mem::replace(&mut self.root_blueprint, next_blueprint);

        // If the focused or hovered element carried a stable explicit `id` (or `key` on a
        // `<Canvas3D>`), remap its positional tree path across ancestor wrapping/unwrapping so
        // focus/hover state survives layout topology changes without losing the target.
        if let Some(ref old_focus) = self.current_focus_path {
            if let Some(remapped) =
                Self::remap_path_by_stable_identity(&old_blueprint, &self.root_blueprint, old_focus)
            {
                self.current_focus_path = Some(remapped);
            }
        }
        if let Some(ref old_hover) = self.current_hover_path {
            if let Some(remapped) =
                Self::remap_path_by_stable_identity(&old_blueprint, &self.root_blueprint, old_hover)
            {
                self.current_hover_path = Some(remapped);
            }
        }

        // R5: O(k) stylesheet invariance verification at cached `<style>` paths (zero full-tree
        // DOM walk or deep `StyleSheet::eq` AST comparison on steady-state frames).
        let fast_sheets_ok =
            Self::cached_stylesheets_match_at_paths(&self.root_blueprint, &self.cached_style_entries);
        let mut sheets_unchanged = fast_sheets_ok;
        if !fast_sheets_ok {
            let (sheets, style_entries) = Self::collect_stylesheets_with_paths(&self.root_blueprint);
            sheets_unchanged = Self::stylesheets_arc_eq(&self.cached_stylesheets, &sheets);
            self.cached_style_entries = style_entries;
            if !sheets_unchanged {
                for sheet in &sheets {
                    self.register_keyframes_stylesheet(sheet);
                }
                self.stylesheet_index = StylesheetSelectorIndex::from_stylesheets(&sheets);
                self.cached_stylesheets = sheets;
            }
        }
        self.capture_previous_node_sizes();
        let build_start = std::time::Instant::now();
        let mut stats = ReconcileStats::default();
        let mut bailout_reason: Option<String> = None;
        let mut isolated_boundaries: Vec<Vec<usize>> = Vec::new();
        let mut mutated_in_flow_paths: Vec<(Vec<usize>, bool)> = Vec::new();
        let mut style_tag_mutated = false;

        let hovered_owned = self.current_hover_path.clone();
        let focused_owned = self.current_focus_path.clone();
        let active_state_changed = self.is_mouse_down != self.last_built_is_mouse_down;
        let ctx = crate::runtime::InteractionContext {
            hovered_path: hovered_owned.as_deref(),
            focused_path: focused_owned.as_deref(),
            is_mouse_down: self.is_mouse_down,
            is_dark_mode: self.is_dark_mode,
        };
        let next_root_inherited = if !self.cached_stylesheets.is_empty() {
            Some(Self::resolve_document_root_inherited_style(
                &self.root_blueprint,
                &self.cached_stylesheets,
                &ctx,
            ))
        } else {
            None
        };
        let root_inherited_changed = match (&self.cached_root_inherited_style, &next_root_inherited)
        {
            (Some(a), Some(b)) => !Self::inherited_style_equal(a, b),
            (None, None) => false,
            _ => true,
        };

        let mut reconcile_outcome = if sheets_unchanged {
            let mut path_buf = Vec::new();
            let mut ancestor_stack = Vec::new();
            let old_hover = self.last_built_hover_path.clone();
            let old_focus = self.last_built_focus_path.clone();
            let outcome = Self::reconcile_layout_subtree(
                &old_blueprint,
                &self.root_blueprint,
                &mut self.layout_root,
                next_root_inherited.as_ref(),
                root_inherited_changed,
                false,
                false,
                active_state_changed,
                old_hover.as_deref(),
                old_focus.as_deref(),
                &mut path_buf,
                &mut ancestor_stack,
                &[],
                0,
                true,
                (false, false, false),
                &self.cached_stylesheets,
                &self.stylesheet_index,
                &ctx,
                &mut stats,
                &mut isolated_boundaries,
                &mut mutated_in_flow_paths,
                &mut style_tag_mutated,
            );
            if outcome.is_none() {
                bailout_reason = Some("RootStructuralMismatch".to_string());
            }
            outcome
        } else {
            bailout_reason = Some("StylesheetsChanged".to_string());
            None
        };

        // If a newly inserted, removed, or modified `<style>` element was discovered during
        // reconciliation, re-collect stylesheets and force a full rebuild when sheets actually differ.
        if style_tag_mutated {
            let (sheets, style_entries) = Self::collect_stylesheets_with_paths(&self.root_blueprint);
            let same = Self::stylesheets_arc_eq(&self.cached_stylesheets, &sheets);
            self.cached_style_entries = style_entries;
            if !same {
                for sheet in &sheets {
                    self.register_keyframes_stylesheet(sheet);
                }
                self.stylesheet_index = StylesheetSelectorIndex::from_stylesheets(&sheets);
                self.cached_stylesheets = sheets;
                reconcile_outcome = None;
                bailout_reason = Some("StylesheetsChanged".to_string());
            }
        }

        // R5: Promote in-flow mutations strictly contained inside size-invariant layout boundaries
        // (e.g. clipped/scrollable `flex-1 min-h-0 overflow-y-auto` panes and fixed sidebars)
        // into isolated boundary relayouts so clean sibling panes skip full root layout.
        if matches!(reconcile_outcome, Some(ReconcileOutcome::MutatedInFlow))
            && !mutated_in_flow_paths.is_empty()
            && !root_inherited_changed
            && !active_state_changed
            && !animations_were_active
            && !self.had_active_animations
            && !self.has_active_animations()
        {
            let mut promoted: Vec<Vec<usize>> = Vec::with_capacity(mutated_in_flow_paths.len());
            let mut all_contained = true;
            for (p, inclusive) in &mutated_in_flow_paths {
                let search_path: &[usize] = if *inclusive {
                    p.as_slice()
                } else if p.is_empty() {
                    &[]
                } else {
                    &p[..p.len() - 1]
                };
                if let Some(boundary) = self
                    .layout_root
                    .find_size_invariant_layout_boundary_path(search_path)
                {
                    let owned = boundary.to_vec();
                    if !promoted.contains(&owned) {
                        promoted.push(owned);
                    }
                } else {
                    all_contained = false;
                    break;
                }
            }
            if all_contained && !promoted.is_empty() {
                for bp in promoted {
                    if !isolated_boundaries.contains(&bp) {
                        isolated_boundaries.push(bp);
                    }
                }
                reconcile_outcome = Some(ReconcileOutcome::MutatedIsolatedBoundary);
            }
        }
        let reconciled = reconcile_outcome.is_some();
        self.cached_root_inherited_style = next_root_inherited;

        if !reconciled {
            self.applied_scroll_offsets.clear();
            self.applied_portal_offsets.clear();
            let ctx = self.interaction_context();
            self.layout_root = Self::build_layout_tree_with_interaction(&self.root_blueprint, &ctx);
            self.full_rebuilds_count += 1;
            if let Some(ref reason) = bailout_reason {
                self.last_rebuild_reason = RebuildReason::LayoutReconcileBailout(reason.clone());
            }
        } else {
            self.reconciled_updates_count += 1;
        }
        self.last_built_is_mouse_down = self.is_mouse_down;
        self.last_built_hover_path = self.current_hover_path.clone();
        self.last_built_focus_path = self.current_focus_path.clone();
        self.last_update_reconciled = reconciled;
        self.last_reconcile_stats = stats;
        self.last_reconcile_bailout = bailout_reason;
        self.frame_profile.reconcile += build_start.elapsed();
        if perf_logging_enabled() {
            perf_log_ms(
                "build_layout_tree_update",
                build_start,
                format!(
                    "{} blueprint nodes -> {} layout nodes (reconciled={}, reused={}, rebuilt={}, isolated={})",
                    perf_count_blueprint_nodes(&self.root_blueprint),
                    perf_count_layout_nodes(&self.layout_root),
                    reconciled,
                    stats.reused_subtrees,
                    stats.rebuilt_nodes,
                    isolated_boundaries.len()
                ),
            );
        }
        let active_input_reconciled = self.reconcile_active_input_from_blueprint();
        self.sync_active_input_layout();

        if matches!(reconcile_outcome, Some(ReconcileOutcome::Unchanged))
            && !root_inherited_changed
            && !active_state_changed
            && !animations_were_active
            && !self.had_active_animations
            && !self.has_active_animations()
            && !active_input_reconciled
        {
            self.reconcile_pointer_capture_after_view_update();
            self.refresh_hover_tooltip_after_view_update();
            self.apply_initial_mount_autofocus();
            self.flush_pending_focus_commands();
            return;
        }

        let can_try_isolated = matches!(
            reconcile_outcome,
            Some(ReconcileOutcome::MutatedIsolatedBoundary)
        ) && !isolated_boundaries.is_empty()
            && !root_inherited_changed
            && !active_state_changed
            && !animations_were_active
            && !self.had_active_animations
            && !self.has_active_animations()
            && !active_input_reconciled;

        let now_ms = self.now_ms();
        let mut isolated_anim_synced = false;
        let mut post_reconcile_updated = false;
        if can_try_isolated {
            if !self.has_resize_listeners {
                for bp_path in &isolated_boundaries {
                    if let Some(bp) = Self::find_blueprint_at_path(&self.root_blueprint, bp_path) {
                        if Self::blueprint_has_resize_listeners(bp) {
                            self.has_resize_listeners = true;
                            break;
                        }
                    }
                }
            }
            self.dynamic_text_bindings
                .retain(|b| !isolated_boundaries.iter().any(|bp| b.path.starts_with(bp)));
            for bp_path in &isolated_boundaries {
                if let Some(bp) = Self::find_blueprint_at_path(&self.root_blueprint, bp_path) {
                    let mut path_buf = bp_path.clone();
                    Self::collect_dynamic_text_bindings(
                        bp,
                        &mut path_buf,
                        &mut self.dynamic_text_bindings,
                    );
                }
            }
            let sync_start = std::time::Instant::now();
            isolated_anim_synced =
                self.sync_tree_animations_for_boundaries(&isolated_boundaries, now_ms);
            if perf_logging_enabled() {
                perf_log_ms(
                    "sync_tree_animations_isolated",
                    sync_start,
                    format!(
                        "{} boundary(s), synced={}",
                        isolated_boundaries.len(),
                        isolated_anim_synced
                    ),
                );
            }
            if isolated_anim_synced && !self.had_active_animations && !self.has_active_animations()
            {
                self.reconcile_pointer_capture_after_view_update();
                self.refresh_hover_tooltip_after_view_update();
                post_reconcile_updated = true;
                if self.tick_isolated_boundaries(&isolated_boundaries) {
                    self.apply_initial_mount_autofocus();
                    self.flush_pending_focus_commands();
                    return;
                }
            }
        }

        // Full fallback path (non-isolated mutation, new animations, or isolated tick bailout).
        self.has_resize_listeners = Self::blueprint_has_resize_listeners(&self.root_blueprint);
        self.ir_graph = Self::build_ir_graph(&self.root_blueprint);
        self.dynamic_text_bindings.clear();
        let mut path_buf = Vec::new();
        Self::collect_dynamic_text_bindings(
            &self.root_blueprint,
            &mut path_buf,
            &mut self.dynamic_text_bindings,
        );
        if !isolated_anim_synced {
            let sync_start = std::time::Instant::now();
            self.sync_tree_animations(now_ms);
            if perf_logging_enabled() {
                perf_log_ms("sync_tree_animations", sync_start, "update_view");
            }
        }
        if self.had_active_animations || self.has_active_animations() {
            strata_layout::box_model::refresh_inline_fragment_styles(&mut self.layout_root);
        }
        if !post_reconcile_updated {
            self.reconcile_pointer_capture_after_view_update();
            self.refresh_hover_tooltip_after_view_update();
        }

        if matches!(
            reconcile_outcome,
            Some(ReconcileOutcome::MutatedIsolatedBoundary)
        ) {
            for bp_path in &isolated_boundaries {
                self.layout_root.invalidate_ancestors(bp_path);
            }
        }
        // Defer pending focus command flushing until after `apply_initial_mount_autofocus`
        // so explicit `request_focus_by_id(...)` always wins over `autofocus`.
        let prev_flushing = self.flushing_focus_commands;
        self.flushing_focus_commands = true;
        self.tick_frame();
        self.flushing_focus_commands = prev_flushing;
        self.apply_initial_mount_autofocus();
        self.flush_pending_focus_commands();
    }

    fn remap_path_by_stable_identity(
        old_root: &NodeBlueprint,
        new_root: &NodeBlueprint,
        old_path: &[usize],
    ) -> Option<Vec<usize>> {
        let old_node = Self::find_blueprint_at_path(old_root, old_path)?;
        let NodeBlueprint::Element { attributes, .. } = old_node else {
            return None;
        };
        let mut id_val: Option<&str> = None;
        let mut key_val: Option<&str> = None;
        let mut is_canvas3d = false;
        for attr in attributes {
            if let strata_dom::Attribute::Property { key, value } = attr {
                if key == "id" && !value.is_empty() {
                    id_val = Some(value.as_str());
                } else if (key == "key" || key == "data-key") && !value.is_empty() {
                    key_val = Some(value.as_str());
                } else if key == "data-strata-canvas3d" && value == "true" {
                    is_canvas3d = true;
                }
            }
        }
        fn find_by_attr(
            bp: &NodeBlueprint,
            attr_keys: &[&str],
            target: &str,
            require_canvas3d: bool,
            cur: &mut Vec<usize>,
            depth: usize,
        ) -> Option<Vec<usize>> {
            if depth >= 256 {
                return None;
            }
            if let NodeBlueprint::Element {
                attributes,
                children,
                ..
            } = bp
            {
                let mut matched = false;
                let mut has_c3d = !require_canvas3d;
                for attr in attributes {
                    if let strata_dom::Attribute::Property { key, value } = attr {
                        if attr_keys.contains(&key.as_str()) && value == target {
                            matched = true;
                        } else if key == "data-strata-canvas3d" && value == "true" {
                            has_c3d = true;
                        }
                    }
                }
                if matched && has_c3d {
                    return Some(cur.clone());
                }
                for (i, child) in children.iter().enumerate() {
                    cur.push(i);
                    if let Some(found) =
                        find_by_attr(child, attr_keys, target, require_canvas3d, cur, depth + 1)
                    {
                        return Some(found);
                    }
                    cur.pop();
                }
            }
            None
        }
        let mut buf = Vec::new();
        if let Some(id) = id_val {
            return find_by_attr(new_root, &["id"], id, false, &mut buf, 0);
        }
        if is_canvas3d {
            if let Some(k) = key_val {
                return find_by_attr(new_root, &["key", "data-key"], k, true, &mut buf, 0);
            }
        }
        None
    }

    /// Evaluates registered fine-grained dynamic text closures and updates target layout nodes
    /// directly in-place without rebuilding the blueprint tree or calling root view functions.
    /// Returns true if any text value changed and triggered a frame update.
    pub fn sync_dynamic_text(&mut self) -> bool {
        if self.dynamic_text_bindings.is_empty() {
            return false;
        }

        let mut mutated_paths: Vec<Vec<usize>> = Vec::new();
        for binding in &mut self.dynamic_text_bindings {
            let new_text = (binding.closure)();
            if new_text != binding.last_value {
                binding.last_value = new_text.clone();
                if let Some(node) = Self::find_layout_node_mut(&mut self.layout_root, &binding.path)
                {
                    let is_mono = strata_layout::is_monospace_family(node.style.font_family);
                    let (w, h) = strata_layout::measure_text_bounds_styled_with_family(
                        &new_text,
                        node.style.font_size,
                        node.style.line_height,
                        None,
                        is_mono,
                        node.style.font_family,
                        node.style.font_weight,
                        node.style.font_style,
                    );
                    node.style.width = strata_style::types::Dimension::Px(w);
                    node.style.height = strata_style::types::Dimension::Px(h);
                    node.geometry.content_box.width = w;
                    node.geometry.content_box.height = h;
                    node.text = Some(new_text);
                    mutated_paths.push(binding.path.clone());
                }
            }
        }

        if mutated_paths.is_empty() {
            return false;
        }

        let mut isolated_boundaries: Vec<Vec<usize>> = Vec::new();
        let mut all_isolated = true;
        for path in &mutated_paths {
            if let Some(boundary) = self.layout_root.find_isolated_relayout_boundary_path(path) {
                isolated_boundaries.push(boundary.to_vec());
            } else {
                all_isolated = false;
                break;
            }
        }

        if all_isolated && !isolated_boundaries.is_empty() {
            for (path, boundary) in mutated_paths.iter().zip(isolated_boundaries.iter()) {
                self.layout_root.invalidate_ancestors_within(boundary, path);
            }
            if self.tick_isolated_boundaries(&isolated_boundaries) {
                return true;
            }
        }

        for path in &mutated_paths {
            self.layout_root.invalidate_ancestors(path);
        }
        self.tick_frame();
        true
    }

    /// System cursor theme, loaded on first use. Reading cursor files from disk costs
    /// several milliseconds and only the MCP cursor overlay needs it.
    pub fn cursor_theme(&self) -> &strata_platform::CursorTheme {
        self.cursor_theme
            .get_or_init(strata_platform::CursorTheme::load_active)
    }

    /// Marks only 3D viewports dirty without invalidating 2D layout or recompiling the display list.
    pub fn mark_viewport_3d_dirty(&mut self) {
        self.viewport_3d_dirty = true;
    }

    /// Marks callback-driven `Canvas2D` elements dirty for lightweight in-place repainting
    /// without rebuilding the DOM tree or running flex layout.
    pub fn mark_canvas2d_dirty(&mut self) {
        self.canvas_2d_dirty = true;
    }

    /// Returns `true` when any callback-driven `Canvas2D` has been marked dirty via
    /// [`Self::mark_canvas2d_dirty`], [`strata_dom::mark_canvas2d_dirty`], or `FrameOutcome`.
    pub fn poll_canvas2d_dirty(&self) -> bool {
        self.canvas_2d_dirty || strata_dom::has_canvas2d_dirty()
    }

    /// Marks a DOM/signal rebuild as deferred to the next VSync `AnimationTick` (or discrete event).
    #[inline]
    pub(crate) fn mark_deferred_rebuild(&mut self) {
        self.deferred_rebuild = true;
    }

    /// Marks a paint-only redraw as deferred to the next VSync `AnimationTick` (or discrete event).
    #[inline]
    pub(crate) fn mark_deferred_redraw(&mut self) {
        self.deferred_redraw = true;
    }

    /// Returns `true` when a high-frequency pointer/wheel event deferred a rebuild or redraw.
    #[inline]
    pub(crate) fn has_pending_deferred_commit(&self) -> bool {
        self.deferred_rebuild || self.deferred_redraw
    }

    /// Drains and returns `(deferred_rebuild, deferred_redraw)` flags.
    #[inline]
    pub(crate) fn take_deferred_commit(&mut self) -> (bool, bool) {
        let out = (self.deferred_rebuild, self.deferred_redraw);
        self.deferred_rebuild = false;
        self.deferred_redraw = false;
        out
    }

    /// Re-invokes all recorded callback-driven `Canvas2D` paint closures and patches their
    /// `DrawCommand::DrawCanvas2D` entries inside `self.display_list` in place without rebuilding
    /// the DOM tree or recalculating layout.
    ///
    /// Returns the dirty bounding rectangles of every patched canvas so software and GPU tile
    /// presenters can re-rasterize strictly the affected canvas regions.
    pub fn repaint_canvas2d_in_place(&mut self) -> Vec<strata_layout::Rect> {
        self.canvas_2d_dirty = false;
        let _ = strata_dom::take_canvas2d_dirty();
        let mut dirty_rects = Vec::with_capacity(self.canvas_2d_paint_slots.len());
        let compile_start = std::time::Instant::now();
        for slot in &self.canvas_2d_paint_slots {
            if let Some(strata_render::compositor::DrawCommand::DrawCanvas2D { bounds, commands }) =
                self.display_list.commands.get_mut(slot.cmd_idx)
            {
                let new_cmds = slot.callback.paint_with_css_vars(
                    slot.bounds.width,
                    slot.bounds.height,
                    &slot.css_vars,
                );
                *bounds = slot.bounds;
                *commands = new_cmds;
                dirty_rects.push(slot.bounds);
            }
        }
        if !dirty_rects.is_empty() {
            if self.gpu_2d_paths_enabled {
                self.gpu_path_pipeline
                    .resize(self.viewport_width, self.viewport_height);
                self.gpu_path_pipeline
                    .compile_frame(&self.display_list, None);
            }
            self.pending_scroll_blit = None;
            self.pending_overlay_damage_rects = Some(dirty_rects.clone());
            self.last_repaint_2d_paint_only = true;
            self.last_display_list_patch_mode = "Canvas2DInPlace";
            self.display_list_generation = self.display_list_generation.wrapping_add(1);
            self.frame_profile.compile += compile_start.elapsed();
        }
        dirty_rects
    }

    /// Returns `true` when any retained 3D viewport has newer camera/geometry/overlay generations
    /// than what was last presented, or when `viewport_3d_dirty` was set explicitly.
    pub fn poll_retained_3d_dirty(&self) -> bool {
        if self.viewport_3d_dirty {
            return true;
        }
        self.tracked_retained_3d
            .iter()
            .any(|(handle, last_gens)| handle.generations() != *last_gens)
    }

    /// Records the current generations of all tracked [`RetainedScene3D`] handles as presented.
    pub fn acknowledge_retained_3d_presented(&mut self) {
        self.viewport_3d_dirty = false;
        for (handle, last_gens) in &mut self.tracked_retained_3d {
            *last_gens = handle.generations();
        }
    }

    /// Returns `true` if any `<Canvas3D>` in the current blueprint opted into uncapped presentation.
    pub fn has_uncapped_canvas3d(&self) -> bool {
        fn walk(node: &NodeBlueprint) -> bool {
            if let NodeBlueprint::Element {
                attributes,
                children,
                ..
            } = node
            {
                if attributes.iter().any(|a| {
                    matches!(
                        a,
                        strata_dom::Attribute::Property { key, value }
                            if key == "data-strata-uncapped" && value == "true"
                    )
                }) {
                    return true;
                }
                if children.iter().any(walk) {
                    return true;
                }
            }
            false
        }
        walk(&self.root_blueprint)
    }

    /// Marks the compiled display list stale so the next dirty-gated compile rebuilds it.
    pub fn mark_paint_dirty(&mut self) {
        self.paint_dirty = true;
    }

    /// Whether the display list is stale relative to runtime state.
    pub fn is_paint_dirty(&self) -> bool {
        self.paint_dirty
    }

    /// Number of dirty-gated compiles that were skipped as unchanged.
    pub fn compiles_skipped(&self) -> u64 {
        self.compiles_skipped
    }

    /// Compiles the display list only when something changed since the last compile.
    /// Returns true when a compile ran.
    pub fn compile_display_list_if_dirty(&mut self) -> bool {
        if !self.paint_dirty {
            self.compiles_skipped += 1;
            return false;
        }
        self.compile_display_list();
        true
    }

    /// Generates draw commands for all computed layout rectangles using the 7-layer CSS compositor with spatial viewport scissoring.
    pub fn compile_display_list(&mut self) {
        self.compile_display_list_preserving_damage(None, false);
    }

    /// Compiles a full display list while optionally preserving localized overlay `damage_rects`
    /// and marking `last_repaint_2d_paint_only` (R3) so pure 2D hover/transition fallbacks still
    /// reuse the offscreen 3D scene cache and localize 2D rasterization to the dirty rects.
    pub(crate) fn compile_display_list_preserving_damage(
        &mut self,
        preserved_damage: Option<Vec<strata_layout::Rect>>,
        is_2d_paint_only: bool,
    ) {
        let compile_start = std::time::Instant::now();
        let viewport = if self.viewport_width > 0.0 && self.viewport_height > 0.0 {
            Some(strata_layout::Rect::new(
                0.0,
                0.0,
                self.viewport_width,
                self.viewport_height,
            ))
        } else {
            None
        };
        let scrollbar_overlays = self.build_scrollbar_overlays();
        let (
            display_list,
            raw_slots,
            raw_scroll_slots,
            mut raw_canvas2d_slots,
            mut raw_node_slots,
        ) = strata_render::compositor::Compositor::build_document_display_list_with_all_slots_and_nodes(
            &self.layout_root,
            viewport,
            &scrollbar_overlays,
        );
        self.display_list = display_list;
        self.isolated_paint_slots =
            Self::bind_isolated_paint_slots(&self.layout_root, &[], raw_slots);
        self.scroll_paint_slots =
            Self::bind_scroll_paint_slots(&self.layout_root, &[], raw_scroll_slots);
        let raw_portal_slots =
            strata_render::compositor::Compositor::append_top_layer_portals_with_all_slots(
                &self.layout_root,
                &mut self.display_list,
                viewport,
                &scrollbar_overlays,
                &mut raw_canvas2d_slots,
                &mut raw_node_slots,
            );
        self.portal_paint_slots =
            Self::bind_portal_paint_slots(&self.layout_root, &[], raw_portal_slots);
        self.node_paint_slots = Self::bind_node_paint_slots(&self.layout_root, &[], raw_node_slots);
        self.pending_overlay_damage_rects = preserved_damage;
        self.last_repaint_portal_only = false;
        self.last_repaint_2d_paint_only = is_2d_paint_only;
        self.last_display_list_patch_mode = "FullCompile";
        self.canvas_2d_paint_slots = raw_canvas2d_slots;
        self.canvas_2d_dirty = false;
        let _ = strata_dom::take_canvas2d_dirty();
        self.tracked_retained_3d.clear();
        for cmd in &self.display_list.commands {
            if let strata_render::compositor::DrawCommand::DrawViewport3D { scene, .. } = cmd {
                if let Some(handle) = scene.retained_handle() {
                    self.tracked_retained_3d
                        .push((handle.clone(), handle.generations()));
                }
            }
        }
        self.display_list_overlay_tail_start = self.display_list.commands.len();
        self.render_active_input_caret();
        self.render_hover_tooltip();
        if self.gpu_2d_paths_enabled {
            self.gpu_path_pipeline
                .resize(self.viewport_width, self.viewport_height);
            self.gpu_path_pipeline
                .compile_frame(&self.display_list, None);
        }
        self.frame_profile.compile += compile_start.elapsed();
        self.paint_dirty = false;
        self.display_list_generation = self.display_list_generation.wrapping_add(1);

        static COMPILE_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let frame = COMPILE_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if frame < 6 || frame.is_multiple_of(120) {
            perf_log_ms(
                "compile_display_list",
                compile_start,
                format!(
                    "frame {} {}x{} {} commands (gpu_2d_paths={})",
                    frame,
                    self.viewport_width,
                    self.viewport_height,
                    self.display_list.commands.len(),
                    self.gpu_2d_paths_enabled
                ),
            );
        }
    }

    /// Monotonically increasing counter bumped whenever [`Self::compile_display_list`] produces
    /// a new display list (including during in-place relayouts such as split-pane drags).
    pub fn display_list_generation(&self) -> u64 {
        self.display_list_generation
    }

    /// Controls whether [`Self::compile_display_list`] tessellates 2D GPU path segments.
    /// Backends that rasterize 2D UI via Cairo software should leave this `false` unless
    /// `STRATA_GPU_2D=1` is active.
    pub fn set_gpu_2d_paths_enabled(&mut self, enabled: bool) {
        self.gpu_2d_paths_enabled = enabled;
    }

    /// Returns whether 2D GPU path compilation is active during display-list builds.
    pub fn gpu_2d_paths_enabled(&self) -> bool {
        self.gpu_2d_paths_enabled
    }

    /// Explicitly compiles 2D GPU path segments from the current display list on demand.
    pub fn compile_gpu_paths_now(&mut self) -> usize {
        self.gpu_path_pipeline
            .resize(self.viewport_width, self.viewport_height);
        self.gpu_path_pipeline
            .compile_frame(&self.display_list, None)
    }

    /// Returns the compiled GPU path segments from the latest frame.
    #[inline]
    pub fn gpu_path_segments(&self) -> &[strata_render::gpu_path::GpuPathSegment] {
        &self.gpu_path_pipeline.batch.segments
    }

    /// Returns the raw uniform bytes for the GPU path compute pipeline.
    #[inline]
    pub fn gpu_path_uniform_bytes(&self) -> &[u8] {
        self.gpu_path_pipeline.uniform_bytes()
    }

    /// Processes an incoming platform event, updating viewport/scale or dispatching synthetic events.
    /// Returns true if a dirty layout or presentation redraw was triggered.
    pub fn step_event(&mut self, event: &PlatformEvent) -> bool {
        strata_dom::timers::set_timer_clock(self.manual_clock);
        let input_start = std::time::Instant::now();
        #[cfg(feature = "devtools")]
        if let Some(ref mut dt) = self.devtools {
            if strata_devtools::DevToolsEventInterceptor::intercept(&mut dt.hud, event) {
                self.frame_profile.input_dispatch += input_start.elapsed();
                return true;
            }
        }

        let mut needs_redraw = match event {
            PlatformEvent::WindowResized { width, height } => {
                self.viewport_width = *width as f32;
                self.viewport_height = *height as f32;
                #[cfg(feature = "devtools")]
                if let Some(ref mut dt) = self.devtools {
                    dt.hud
                        .update_bounds(self.viewport_width, self.viewport_height);
                }
                self.tick_frame();
                true
            }
            PlatformEvent::ScaleFactorChanged { scale_factor } => {
                self.dpr = *scale_factor;
                self.tick_frame();
                true
            }
            PlatformEvent::WindowFocused(false) => {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let cancelled = self.cancel_active_pointer_gesture("window_blur");
                let dynamic_updated = self.sync_dynamic_text();
                let changed = if (!signals_before && strata_dom::reactive::has_dirty_signals())
                    || dynamic_updated
                {
                    self.rebuild_layout_tree();
                    true
                } else {
                    cancelled
                };
                self.current_cursor =
                    self.resolved_cursor_at(self.last_mouse_pos.0, self.last_mouse_pos.1);
                changed
            }
            PlatformEvent::PointerCancel => {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let cancelled = self.cancel_active_pointer_gesture("grab_broken");
                let dynamic_updated = self.sync_dynamic_text();
                let changed = if (!signals_before && strata_dom::reactive::has_dirty_signals())
                    || dynamic_updated
                {
                    self.rebuild_layout_tree();
                    true
                } else {
                    cancelled
                };
                self.current_cursor =
                    self.resolved_cursor_at(self.last_mouse_pos.0, self.last_mouse_pos.1);
                changed
            }
            PlatformEvent::WindowFocused(true) => false,
            PlatformEvent::WindowCloseRequested => false,
            PlatformEvent::Scroll {
                delta_x,
                delta_y,
                is_momentum,
            } => {
                let tooltip_dismissed = self.dismiss_hover_tooltip_and_repaint();
                let (wheel_handled, scroll_changed) = self.dispatch_scroll_input(
                    self.last_mouse_pos.0,
                    self.last_mouse_pos.1,
                    *delta_x,
                    *delta_y,
                    *is_momentum,
                    false,
                    std::time::Duration::from_millis(16),
                );
                if wheel_handled {
                    self.rebuild_layout_tree();
                    true
                } else {
                    scroll_changed || tooltip_dismissed
                }
            }
            PlatformEvent::AnimationTick => {
                let scroll_changed = self.poll_smooth_scroll();
                let anim_changed = self.poll_animations();
                let caret_changed = self.poll_caret_blink();
                let tooltip_changed = self.poll_hover_tooltip();
                let dom_timers_changed = self.poll_dom_timers();
                scroll_changed
                    || anim_changed
                    || caret_changed
                    || tooltip_changed
                    || dom_timers_changed
            }
            PlatformEvent::MouseMove { x, y } => {
                self.last_mouse_pos = (*x, *y);
                self.mark_pending_click_dragged_if_moved(*x, *y);
                let hit_start = std::time::Instant::now();
                let shared_hit = self.hit_test_visual_path(*x, *y);
                self.record_hit_test_time(hit_start.elapsed());
                let is_retained_canvas =
                    self.target_is_retained_canvas3d_with_hit(shared_hit.as_deref());
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let focus_before = strata_dom::has_pending_focus_commands();
                let dom_start = std::time::Instant::now();
                let move_action =
                    self.dispatch_pointer_move_action_with_hit(*x, *y, shared_hit.as_deref());
                self.record_dom_listener_time(dom_start.elapsed());
                let signals_changed = !signals_before && strata_dom::reactive::has_dirty_signals();
                let focus_changed = !focus_before && strata_dom::has_pending_focus_commands();
                let dynamic_changed = self.sync_dynamic_text();
                let move_changed = if move_action == PointerMoveAction::DomListenerInvoked {
                    if !signals_changed && is_retained_canvas {
                        self.mark_viewport_3d_dirty();
                        true
                    } else if !signals_changed && strata_dom::has_canvas2d_dirty() {
                        self.mark_canvas2d_dirty();
                        true
                    } else if signals_changed || focus_changed || dynamic_changed {
                        true
                    } else if self.poll_retained_3d_dirty() {
                        self.mark_viewport_3d_dirty();
                        true
                    } else {
                        false
                    }
                } else {
                    move_action.needs_redraw()
                };
                let hover_changed = self.update_hover_with_hit(*x, *y, shared_hit.clone());
                self.current_cursor =
                    self.resolved_cursor_at_with_hit(*x, *y, shared_hit.as_deref());
                move_changed || hover_changed
            }
            PlatformEvent::Touch {
                touch_id,
                phase: strata_platform::TouchPhase::Cancelled,
                x,
                y,
            } => {
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let cancelled = self.dispatch_pointer_cancel_with_meta(
                    *x,
                    *y,
                    *touch_id as i32,
                    "touch",
                    0,
                    "touch_cancelled",
                );
                let dynamic_updated = self.sync_dynamic_text();
                let changed = if (!signals_before && strata_dom::reactive::has_dirty_signals())
                    || dynamic_updated
                {
                    self.rebuild_layout_tree();
                    true
                } else {
                    cancelled
                };
                self.current_cursor = self.resolved_cursor_at(*x, *y);
                changed
            }
            PlatformEvent::Stylus {
                phase,
                pointer_id,
                tool,
                x,
                y,
                pressure,
                tilt_x,
                tilt_y,
                twist,
                tangential_pressure,
                hovering,
                buttons,
            } => {
                self.last_mouse_pos = (*x, *y);
                let hover_changed = self.update_hover(*x, *y);
                let dom_ev_type = match phase {
                    strata_platform::StylusPhase::Down => strata_dom::EventType::PointerDown,
                    strata_platform::StylusPhase::Move | strata_platform::StylusPhase::Hover => {
                        strata_dom::EventType::PointerMove
                    }
                    strata_platform::StylusPhase::Up => strata_dom::EventType::PointerUp,
                    strata_platform::StylusPhase::Cancel => strata_dom::EventType::PointerCancel,
                };
                let effective_pressure = if *hovering { 0.0 } else { *pressure };
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let outcome =
                    self.dispatch_bubbling_event_detailed_at(dom_ev_type, *x, *y, 0, 1, |ev| {
                        ev.pointer_id = *pointer_id as i32;
                        ev.pointer_type = tool.as_w3c_str();
                        ev.pressure = effective_pressure;
                        ev.tilt_x = *tilt_x;
                        ev.tilt_y = *tilt_y;
                        ev.twist = *twist;
                        ev.tangential_pressure = *tangential_pressure;
                        ev.buttons = *buttons;
                        ev.is_primary = true;
                    });
                if matches!(phase, strata_platform::StylusPhase::Up) {
                    let mut up_ev = self.create_mouse_event(
                        strata_dom::EventType::PointerUp,
                        *x,
                        *y,
                        0,
                        1,
                        None,
                    );
                    up_ev.pointer_id = *pointer_id as i32;
                    up_ev.pointer_type = tool.as_w3c_str();
                    up_ev.pressure = effective_pressure;
                    up_ev.buttons = *buttons;
                    let _ = self.dispatch_window_and_global_pointer_up(&up_ev);
                } else if matches!(phase, strata_platform::StylusPhase::Cancel) {
                    self.pointer_capture_target = None;
                    let mut cancel_ev = self.create_mouse_event(
                        strata_dom::EventType::PointerCancel,
                        *x,
                        *y,
                        0,
                        0,
                        None,
                    );
                    cancel_ev.pointer_id = *pointer_id as i32;
                    cancel_ev.pointer_type = tool.as_w3c_str();
                    cancel_ev.pressure = effective_pressure;
                    cancel_ev.buttons = *buttons;
                    cancel_ev.data = Some("stylus_cancelled".to_string());
                    let _ = self.dispatch_window_and_global_pointer_cancel(&cancel_ev);
                }
                let dynamic_updated = self.sync_dynamic_text();
                if outcome.handled
                    || (!signals_before && strata_dom::reactive::has_dirty_signals())
                    || dynamic_updated
                {
                    self.rebuild_layout_tree();
                    true
                } else {
                    hover_changed
                }
            }
            PlatformEvent::MouseDown { button, x, y } => {
                self.last_mouse_pos = (*x, *y);
                let tooltip_dismissed = self.dismiss_hover_tooltip_and_repaint();
                let btn_idx = button.to_button_index();
                if *button == strata_platform::MouseButton::Left {
                    self.is_mouse_down = true;
                }
                if *button != strata_platform::MouseButton::Right {
                    self.record_pending_click(btn_idx, *x, *y);
                }
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let action = self.dispatch_pointer_down_action_with_button_and_modifiers(
                    *x,
                    *y,
                    btn_idx,
                    Default::default(),
                );
                let retained_canvas = action == PointerDownAction::DomListenerInvoked
                    && !signals_before
                    && !strata_dom::reactive::has_dirty_signals()
                    && self.target_is_retained_canvas3d(*x, *y);
                if retained_canvas {
                    self.mark_viewport_3d_dirty();
                }
                let ctx_invoked = if *button == strata_platform::MouseButton::Right {
                    self.dispatch_context_menu(*x, *y)
                } else {
                    false
                };
                let dynamic_updated = self.sync_dynamic_text();
                let changed = if (!retained_canvas && action.needs_rebuild())
                    || ctx_invoked
                    || dynamic_updated
                {
                    self.rebuild_layout_tree();
                    true
                } else {
                    retained_canvas
                        || tooltip_dismissed
                        || action.needs_redraw()
                        || self.restyle_for_active_change()
                };
                self.current_cursor = self.resolved_cursor_at(*x, *y);
                changed
            }
            PlatformEvent::MouseUp { button, x, y } => {
                self.last_mouse_pos = (*x, *y);
                let btn_idx = button.to_button_index();
                let was_mouse_down = self.is_mouse_down;
                if *button == strata_platform::MouseButton::Left {
                    self.is_mouse_down = false;
                }
                let suppressed_by_drag = self.is_pointer_drag_suppressing_click();
                let signals_before = strata_dom::reactive::has_dirty_signals();
                let was_retained_canvas = self.target_is_retained_canvas3d(*x, *y);
                let action = self.dispatch_pointer_up_action_with_button(*x, *y, btn_idx);
                let retained_canvas = action == PointerUpAction::DomListenerInvoked
                    && !signals_before
                    && !strata_dom::reactive::has_dirty_signals()
                    && was_retained_canvas;
                if retained_canvas {
                    self.mark_viewport_3d_dirty();
                }
                let click_invoked = if *button != strata_platform::MouseButton::Right {
                    self.dispatch_click_on_mouse_up(btn_idx, *x, *y, suppressed_by_drag)
                } else {
                    false
                };
                let dynamic_updated = self.sync_dynamic_text();
                let changed = if (!retained_canvas && action.needs_rebuild())
                    || click_invoked
                    || dynamic_updated
                {
                    self.rebuild_layout_tree();
                    true
                } else if was_mouse_down {
                    retained_canvas || action.needs_redraw() || self.restyle_for_active_change()
                } else {
                    retained_canvas || action.needs_redraw()
                };
                self.current_cursor = self.resolved_cursor_at(*x, *y);
                changed
            }
            PlatformEvent::CursorLeft => {
                if !self.has_active_pointer_capture_or_drag() {
                    self.is_mouse_down = false;
                }
                self.cancel_pending_click();
                let dom_override = strata_dom::hooks::current_cursor();
                self.current_cursor = if dom_override != strata_dom::hooks::CursorIcon::Default
                    || self.pointer_capture_target.is_some()
                {
                    self.resolved_cursor_at(self.last_mouse_pos.0, self.last_mouse_pos.1)
                } else {
                    strata_platform::window::CursorIcon::Default
                };
                self.clear_hover()
            }
            PlatformEvent::KeyDown { .. }
            | PlatformEvent::KeyUp { .. }
            | PlatformEvent::ReceivedCharacter(_)
            | PlatformEvent::ImePreedit { .. }
            | PlatformEvent::ImeCommit(_) => {
                let tooltip_dismissed = matches!(event, PlatformEvent::KeyDown { .. })
                    && self.dismiss_hover_tooltip_and_repaint();
                let res = self.dispatch_key_event(event);
                let dynamic_updated = self.sync_dynamic_text();
                tooltip_dismissed || res.needs_redraw() || dynamic_updated
            }
            PlatformEvent::DoubleClick { x, y, .. } => {
                self.last_mouse_pos = (*x, *y);
                let tooltip_dismissed = self.dismiss_hover_tooltip_and_repaint();
                let dbl_handled = self.dispatch_dblclick(*x, *y);
                if dbl_handled {
                    self.cancel_pending_click();
                }
                let dynamic_updated = self.sync_dynamic_text();
                if dbl_handled || dynamic_updated {
                    self.rebuild_layout_tree();
                    true
                } else {
                    tooltip_dismissed
                }
            }
            PlatformEvent::FileDragOver { x, y } => {
                let hover_handled = self.dispatch_file_drag_over(*x, *y);
                let dynamic_updated = self.sync_dynamic_text();
                if hover_handled || dynamic_updated {
                    self.rebuild_layout_tree();
                    true
                } else {
                    false
                }
            }
            PlatformEvent::FileDragLeave => {
                let leave_handled = self.dispatch_file_drag_leave();
                let dynamic_updated = self.sync_dynamic_text();
                if leave_handled || dynamic_updated {
                    self.rebuild_layout_tree();
                    true
                } else {
                    false
                }
            }
            PlatformEvent::FileDrop(paths) => {
                let tooltip_dismissed = self.dismiss_hover_tooltip_and_repaint();
                let drop_handled = self.dispatch_file_drop(paths.clone());
                let dynamic_updated = self.sync_dynamic_text();
                if drop_handled || dynamic_updated {
                    self.rebuild_layout_tree();
                    true
                } else {
                    tooltip_dismissed
                }
            }
            _ => false,
        };

        if self.poll_dom_mutations(None) {
            needs_redraw = true;
        }
        if strata_dom::has_pending_focus_commands() && self.flush_pending_focus_commands() {
            needs_redraw = true;
        }

        if needs_redraw {
            self.paint_dirty = true;
        }
        self.frame_profile.input_dispatch += input_start.elapsed();
        needs_redraw
    }

    /// Number of full layout computations performed by this runtime.
    pub fn layout_computations(&self) -> u64 {
        self.layout_computations
    }

    /// True when the most recent `update_view` reconciled the existing layout tree in place.
    pub fn last_update_reconciled(&self) -> bool {
        self.last_update_reconciled
    }

    /// Per-update reconciliation statistics (reused subtrees vs rebuilt nodes).
    pub fn last_reconcile_stats(&self) -> ReconcileStats {
        self.last_reconcile_stats
    }

    /// Reason the most recent `update_view` bailed out of incremental reconciliation, if any.
    pub fn last_reconcile_bailout(&self) -> Option<&str> {
        self.last_reconcile_bailout.as_deref()
    }

    /// True when the most recent paint-only hover update succeeded via `restyle_hover_subtrees_fast`.
    pub fn last_hover_fast_path_used(&self) -> bool {
        self.last_hover_fast_path_used
    }

    /// Reason the most recent paint-only hover update bailed out of `restyle_hover_subtrees_fast`, if any.
    pub fn last_hover_fast_path_bailout(&self) -> Option<&str> {
        self.last_hover_fast_path_bailout.as_deref()
    }

    /// Cumulative number of full layout tree rebuilds performed by this runtime.
    pub fn full_rebuilds_count(&self) -> u64 {
        self.full_rebuilds_count
    }

    /// Cumulative number of incremental reconciled updates performed by this runtime.
    pub fn reconciled_updates_count(&self) -> u64 {
        self.reconciled_updates_count
    }

    /// Structured reason attributing why the latest frame ran work.
    pub fn last_rebuild_reason(&self) -> &RebuildReason {
        &self.last_rebuild_reason
    }

    /// Records the primary reason why the current frame was triggered.
    pub fn set_rebuild_reason(&mut self, reason: RebuildReason) {
        self.last_rebuild_reason = reason;
    }

    /// Phase timings accumulated since the last presented frame.
    pub fn frame_profile(&self) -> FrameProfile {
        self.frame_profile
    }

    /// Most recent completed per-frame telemetry record (for host HUDs & profiling overlays).
    pub fn last_frame_profile(&self) -> Option<&FrameProfileRecord> {
        self.profile_history.last()
    }

    /// Rolling p50/p95/p99 performance distribution and cache hit summary over recent frames.
    pub fn perf_profile_summary(&self) -> PerfProfileSummary {
        self.profile_history.summary(
            self.frame_count,
            self.full_rebuilds_count,
            self.reconciled_updates_count,
        )
    }

    /// Registers an observer called with each completed [`FrameProfile`].
    pub fn set_frame_profile_hook(&mut self, hook: Option<Box<dyn FnMut(&FrameProfile)>>) {
        self.frame_profile_hook = hook.map(FrameProfileHook);
    }

    /// Adds time spent dispatching platform or MCP input events.
    pub fn record_input_dispatch_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.input_dispatch += elapsed;
    }

    /// Adds time spent in visual hit-testing (sub-phase of `input_dispatch`, R7).
    pub fn record_hit_test_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.hit_test += elapsed;
    }

    /// Adds time spent invoking DOM pointer/mouse/boundary listeners (sub-phase of `input_dispatch`, R7).
    pub fn record_dom_listener_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.dom_listener += elapsed;
    }

    /// Adds time spent in hover restyle checks & subtree restyling (sub-phase of `input_dispatch`, R7).
    pub fn record_hover_restyle_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.hover_restyle += elapsed;
    }

    /// Adds time spent draining reactive signals and flushing subscribers.
    pub fn record_signal_drain_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.signal_drain += elapsed;
    }

    /// Adds time spent evaluating the host RSX view closure.
    pub fn record_view_render_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.view_render += elapsed;
    }

    /// Adds time spent rasterizing, for presenting backends that rasterize outside the runtime.
    pub fn record_raster_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.raster += elapsed;
    }

    /// Adds CPU time spent submitting wgpu 3D passes and compositing commands.
    pub fn record_wgpu_3d_submit_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.wgpu_3d_submit += elapsed;
    }

    /// Adds time spent presenting, for backends that present outside the runtime.
    pub fn record_present_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.present += elapsed;
    }

    /// Computes a real Cumulative Layout Shift (CLS) score against the previous frame's
    /// top-level layout rectangles and updates `self.prev_layout_cls_rects`.
    fn compute_real_layout_shift_score(&mut self) -> f32 {
        let mut cur_rects: Vec<(f32, f32, f32, f32)> = Vec::new();
        for child in self.layout_root.children.iter().take(32) {
            let b = child.geometry.border_box;
            cur_rects.push((b.x, b.y, b.width, b.height));
        }
        let mut max_shift = 0.0f32;
        let vw = self.viewport_width.max(1.0);
        let vh = self.viewport_height.max(1.0);
        let max_dim = vw.max(vh);
        let vp_area = (vw * vh).max(1.0);
        for (prev, cur) in self.prev_layout_cls_rects.iter().zip(cur_rects.iter()) {
            let dx = (cur.0 - prev.0).abs();
            let dy = (cur.1 - prev.1).abs();
            if dx > 0.5 || dy > 0.5 {
                let dist = (dx.max(dy) / max_dim).clamp(0.0, 1.0);
                let impact = ((prev.2 * prev.3).max(cur.2 * cur.3) / vp_area).clamp(0.0, 1.0);
                max_shift = max_shift.max(impact * dist);
            }
        }
        self.prev_layout_cls_rects = cur_rects;
        max_shift
    }

    /// Publishes the accumulated profile to the hook and starts a fresh frame.
    /// Returns the profile that was completed.
    pub fn finish_frame_profile(&mut self) -> FrameProfile {
        let done = std::mem::take(&mut self.frame_profile);
        if let Some(hook) = self.frame_profile_hook.as_mut() {
            (hook.0)(&done);
        }
        done
    }

    /// Finalizes a presented frame: snapshots all real monotonic CPU phase timings, GPU hardware
    /// timestamp queries, 64x64 tile cache stats, Scene3D offscreen cache stats, text/glyph cache
    /// hit rate, heap allocation deltas, and DevTools live HUD / Time-Travel / Perfetto state.
    pub fn finalize_frame_telemetry(&mut self, outcome: &'static str) -> FrameProfileRecord {
        let gpu_tel = strata_platform::gtk_last_gpu_telemetry();
        let (tiles_dirty, tiles_total) = strata_platform::gtk_last_tile_cache_stats();
        let (text_hits, text_misses) = strata_layout::text_measure_cache_stats();
        let text_total = text_hits + text_misses;
        let glyph_atlas_hit_pct = if text_total > 0 {
            (text_hits as f32 / text_total as f32) * 100.0
        } else {
            100.0
        };

        self.frame_profile.gpu_3d_us = gpu_tel
            .gpu_shadow_pass_us
            .saturating_add(gpu_tel.gpu_3d_pass_us);
        self.frame_profile.gpu_2d_overlay_us = gpu_tel.gpu_2d_overlay_pass_us;
        self.frame_profile.gpu_timestamps_valid = gpu_tel.gpu_timestamps_supported;

        let done = self.finish_frame_profile();
        let cls_score = self.compute_real_layout_shift_score();
        let timestamp_us = self.runtime_epoch.elapsed().as_micros() as u64;
        let (heap_alloc_count, heap_alloc_bytes) = profile::take_frame_heap_alloc_delta();

        let dom_nodes = perf_count_blueprint_nodes(&self.root_blueprint);
        let layout_nodes = perf_count_layout_nodes(&self.layout_root);
        let display_cmds = self.display_list.len();

        let reconcile_us = if !done.reconcile.is_zero() {
            done.reconcile.as_micros() as u32
        } else {
            done.rebuild.as_micros() as u32
        };
        let style_cascade_us = done.style_cascade.as_micros() as u32;
        let input_dispatch_us = done.input_dispatch.as_micros() as u32;
        let hit_test_us = done.hit_test.as_micros() as u32;
        let dom_listener_us = done.dom_listener.as_micros() as u32;
        let hover_restyle_us = done.hover_restyle.as_micros() as u32;
        let signal_drain_us = done.signal_drain.as_micros() as u32;
        let view_render_us = done.view_render.as_micros() as u32;
        let layout_us = done.layout.as_micros() as u32;
        let display_list_build_us = done.compile.as_micros() as u32;
        let raster_us = done.raster.as_micros() as u32;
        let wgpu_3d_submit_us = done.wgpu_3d_submit.as_micros() as u32;
        let present_us = done.present.as_micros() as u32;
        let total_cpu_us = done.total().as_micros() as u32;

        // R7: Eliminate 0/0 = 100% blind spots when rasterization or 3D work ran without cache hits.
        let tile_cache_hit_pct = if tiles_total > 0 {
            ((tiles_total.saturating_sub(tiles_dirty)) as f32 / tiles_total as f32) * 100.0
        } else if raster_us > 0 {
            0.0
        } else {
            100.0
        };
        let s3d_total = gpu_tel.scene3d_cache_hits + gpu_tel.scene3d_cache_misses;
        let scene3d_cache_hit_pct = if s3d_total > 0 {
            (gpu_tel.scene3d_cache_hits as f32 / s3d_total as f32) * 100.0
        } else if done.gpu_3d_us > 0 || wgpu_3d_submit_us > 0 {
            0.0
        } else {
            100.0
        };

        let overlay_only_reuse_3d = self.last_overlay_only_reuse_3d;
        let display_list_patch_mode = self.last_display_list_patch_mode.to_string();
        self.last_overlay_only_reuse_3d = false;
        self.last_display_list_patch_mode = "None";

        let reason_str = self.last_rebuild_reason.to_string();
        let record = FrameProfileRecord {
            frame_index: self.frame_count,
            timestamp_us,
            rebuild_reason: reason_str.clone(),
            outcome: outcome.to_string(),
            input_dispatch_us,
            hit_test_us,
            dom_listener_us,
            hover_restyle_us,
            signal_drain_us,
            view_render_us,
            reconcile_us,
            style_cascade_us,
            layout_us,
            display_list_build_us,
            raster_us,
            wgpu_3d_submit_us,
            present_us,
            total_cpu_us,
            gpu_3d_us: done.gpu_3d_us,
            gpu_2d_overlay_us: done.gpu_2d_overlay_us,
            gpu_timestamps_valid: done.gpu_timestamps_valid,
            dom_nodes: dom_nodes as u32,
            layout_nodes: layout_nodes as u32,
            display_cmds: display_cmds as u32,
            tiles_dirty,
            tiles_total,
            tile_cache_hit_pct,
            reconciled_subtrees: self.last_reconcile_stats.reused_subtrees,
            rebuilt_nodes: self.last_reconcile_stats.rebuilt_nodes,
            full_rebuilds: self.full_rebuilds_count,
            reconciled: self.last_update_reconciled,
            hover_fast_path_used: self.last_hover_fast_path_used,
            hover_fast_path_bailout: self.last_hover_fast_path_bailout.clone(),
            reconcile_bailout: self.last_reconcile_bailout.clone(),
            overlay_only_reuse_3d,
            display_list_patch_mode,
            scene3d_cache_hits: gpu_tel.scene3d_cache_hits,
            scene3d_cache_misses: gpu_tel.scene3d_cache_misses,
            scene3d_cache_hit_pct,
            glyph_atlas_hit_pct,
            gpu_memory_bytes: gpu_tel.gpu_memory_bytes,
            heap_alloc_count,
            heap_alloc_bytes,
            layout_shift_score: cls_score,
        };
        self.profile_history.push(record.clone());

        #[cfg(feature = "devtools")]
        if let Some(ref mut dt) = self.devtools {
            let ui_tid = strata_devtools::current_thread_id_u64();
            let gpu_tid = ui_tid.wrapping_add(1).max(2);
            let gpu_total_hw = gpu_tel
                .gpu_shadow_pass_us
                .saturating_add(gpu_tel.gpu_3d_pass_us)
                .saturating_add(gpu_tel.gpu_2d_overlay_pass_us);
            let sample = strata_devtools::FrameTimingSample {
                frame_index: self.frame_count,
                timestamp_us,
                pid: std::process::id(),
                ui_thread_id: ui_tid,
                worker_thread_id: 0,
                gpu_thread_id: gpu_tid,
                vsync_wait_us: 0,
                input_dispatch_us,
                signal_drain_us,
                view_render_us,
                parallel_reconcile_us: reconcile_us,
                style_cascade_us,
                layout_solve_us: layout_us,
                display_list_build_us,
                raster_2d_us: raster_us,
                gpu_submit_us: wgpu_3d_submit_us,
                present_us,
                gpu_raster_duration_us: if gpu_tel.gpu_timestamps_supported {
                    gpu_total_hw
                } else {
                    raster_us.saturating_add(wgpu_3d_submit_us)
                },
                gpu_shadow_pass_us: gpu_tel.gpu_shadow_pass_us,
                gpu_3d_pass_us: gpu_tel.gpu_3d_pass_us,
                gpu_2d_overlay_pass_us: gpu_tel.gpu_2d_overlay_pass_us,
                gpu_timestamps_valid: gpu_tel.gpu_timestamps_supported,
                total_cpu_frame_us: total_cpu_us,
                frame_budget_us: dt.profiler.frame_budget_us(),
                layout_shift_score: cls_score,
            };
            dt.profiler.record_sample(sample);

            let react_snap = strata_dom::reactive_telemetry_snapshot();
            let arena_est_bytes = dom_nodes
                .saturating_mul(std::mem::size_of::<NodeBlueprint>())
                .saturating_add(
                    layout_nodes.saturating_mul(std::mem::size_of::<strata_layout::LayoutNode>()),
                )
                .saturating_add(
                    display_cmds.saturating_mul(std::mem::size_of::<strata_render::DrawCommand>()),
                );
            let arena_cap_bytes = (arena_est_bytes.max(64 * 1024)).next_power_of_two();
            dt.arena_inspector
                .record_sample(strata_devtools::ArenaTelemetrySample::new(
                    0,
                    arena_est_bytes,
                    arena_cap_bytes,
                    arena_est_bytes,
                    self.frame_count,
                ));
            if heap_alloc_bytes > 0 {
                dt.heap_tracker.record_allocation(heap_alloc_bytes as usize);
            }
            dt.live_telemetry = strata_devtools::HudLiveTelemetry {
                reactive_active_signals: react_snap.active_signals,
                reactive_active_subscribers: react_snap.active_subscribers,
                reactive_total_reads: react_snap.total_reads,
                reactive_total_writes: react_snap.total_writes,
                reactive_total_flushes: react_snap.total_flushes,
                reactive_cycle_guard_trips: react_snap.cycle_guard_trips,
                last_rebuild_reason: reason_str.clone(),
                dirty_signal_names: react_snap.dirty_signal_names,
                top_signals: react_snap
                    .signals
                    .iter()
                    .take(8)
                    .map(|s| {
                        (
                            s.name.clone(),
                            s.write_count,
                            s.read_count,
                            s.subscriber_count,
                        )
                    })
                    .collect(),
                dom_node_count: dom_nodes,
                layout_node_count: layout_nodes,
                display_cmd_count: display_cmds,
                arena_allocated_bytes: arena_est_bytes,
                arena_capacity_bytes: arena_cap_bytes,
                heap_alloc_bytes,
                heap_alloc_count,
                gpu_memory_bytes: gpu_tel.gpu_memory_bytes,
                tiles_dirty,
                tiles_total,
                tile_cache_hit_pct,
                scene3d_cache_hit_pct,
                glyph_cache_hit_pct: glyph_atlas_hit_pct,
                reconciled_updates: self.reconciled_updates_count,
                full_rebuilds: self.full_rebuilds_count,
            };

            if outcome == "Dirty" || dt.time_travel.is_empty() {
                let mut ir_hash: u64 = 0xcbf2_9ce4_8422_2325;
                ir_hash ^= (dom_nodes as u64).wrapping_mul(0x100_0000_01b3);
                ir_hash ^= (layout_nodes as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                ir_hash ^= (display_cmds as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
                ir_hash ^= self.layout_computations;
                let sig_values: Vec<(usize, String)> = react_snap
                    .signals
                    .iter()
                    .take(16)
                    .map(|s| {
                        (
                            s.signal_id,
                            format!("{}:w{}r{}", s.name, s.write_count, s.read_count),
                        )
                    })
                    .collect();
                dt.time_travel
                    .record_snapshot(timestamp_us, reason_str, sig_values, ir_hash);
            }
            dt.cdp_dispatcher.update_from_ir(
                &self.ir_graph,
                &self.base_node_styles,
                self.frame_count,
                self.layout_computations,
            );
        }

        record
    }

    /// Renders the current frame and presents it to the given surface presenter via the swapchain compositor.
    pub fn render_frame<P: SurfacePresenter>(
        &mut self,
        compositor: &mut SwapchainCompositor,
        presenter: &mut P,
        force_redraw: bool,
    ) -> Result<bool, PresentError> {
        let retained_3d_dirty = self.poll_retained_3d_dirty();
        let canvas_2d_dirty = self.poll_canvas2d_dirty();
        let did_dirty_tick = self.paint_dirty || self.frame_count == 0 || force_redraw;
        let mut canvas_2d_repainted = false;
        if did_dirty_tick {
            self.tick_frame();
        } else {
            self.compiles_skipped += 1;
            if canvas_2d_dirty {
                let dirty_rects = self.repaint_canvas2d_in_place();
                for rect in dirty_rects {
                    compositor.damage_tracker.add_damage(rect);
                    canvas_2d_repainted = true;
                }
            }
            if retained_3d_dirty || canvas_2d_repainted {
                self.frame_count += 1;
            }
        }

        #[cfg(feature = "devtools")]
        if let Some(ref mut dt) = self.devtools {
            if dt.hud.state.is_visible {
                dt.render_hud_overlay(&mut self.display_list);
            }
        }

        let present_start = std::time::Instant::now();
        let res = compositor.render_and_present(
            &self.display_list,
            presenter,
            force_redraw || retained_3d_dirty,
        );
        self.acknowledge_retained_3d_presented();
        self.frame_profile.present += present_start.elapsed();

        let outcome = if did_dirty_tick {
            "Dirty"
        } else if canvas_2d_repainted && retained_3d_dirty {
            "RepaintCanvases"
        } else if canvas_2d_repainted {
            "RepaintCanvas2D"
        } else if retained_3d_dirty {
            "RepaintCanvas3D"
        } else {
            "Clean"
        };
        self.finalize_frame_telemetry(outcome);

        res
    }

    #[cfg(feature = "devtools")]
    /// Initializes and mounts the in-process DevTools diagnostics suite.
    pub fn enable_devtools(&mut self) -> &mut strata_devtools::DevTools {
        if self.devtools.is_none() {
            let mut dt = strata_devtools::DevTools::new();
            dt.hud
                .update_bounds(self.viewport_width, self.viewport_height);
            self.devtools = Some(dt);
        }
        self.devtools.as_mut().unwrap()
    }

    #[cfg(feature = "devtools")]
    /// Returns reference to DevTools diagnostics suite if active.
    pub fn devtools(&self) -> Option<&strata_devtools::DevTools> {
        self.devtools.as_ref()
    }

    #[cfg(feature = "devtools")]
    /// Returns mutable reference to DevTools diagnostics suite if active.
    pub fn devtools_mut(&mut self) -> Option<&mut strata_devtools::DevTools> {
        self.devtools.as_mut()
    }

    /// Runs the reactive event loop against a live platform window and surface presenter.
    pub fn run_with_window<W, E, P>(
        &mut self,
        window: &mut W,
        event_loop: &mut E,
        compositor: &mut SwapchainCompositor,
        presenter: &mut P,
    ) where
        W: PlatformWindow,
        E: EventLoop,
        P: SurfacePresenter,
    {
        // Initial frame presentation
        let _ = self.render_frame(compositor, presenter, true);

        event_loop.run(|event, control| {
            match event {
                PlatformEvent::WindowResized { width, height } => {
                    compositor.resize(width, height, self.dpr);
                    let _ = presenter.resize(width, height);
                }
                PlatformEvent::ScaleFactorChanged { scale_factor } => {
                    compositor.resize(
                        self.viewport_width as u32,
                        self.viewport_height as u32,
                        scale_factor,
                    );
                }
                PlatformEvent::WindowCloseRequested => {
                    *control = EventLoopControl::Exit;
                    return;
                }
                _ => {}
            }

            let needs_redraw = self.step_event(&event);
            window.set_cursor(self.current_cursor());

            if needs_redraw || window.is_redraw_requested() {
                let _ = self.render_frame(compositor, presenter, false);
            }

            // Power-saving sleep mode: if no events pending, wait for next input
            *control = EventLoopControl::Wait;
        });
    }

    /// Rasterizes the current application frame to an offscreen headless FrameBuffer.
    pub fn render_to_framebuffer(&mut self) -> strata_render::rasterizer::FrameBuffer {
        self.tick_frame();
        let width = (self.viewport_width * self.dpr).max(1.0).ceil() as usize;
        let height = (self.viewport_height * self.dpr).max(1.0).ceil() as usize;
        let mut fb = strata_render::rasterizer::FrameBuffer::new(width, height);
        fb.execute_display_list(&self.display_list);
        fb
    }

    /// Captures a headless screenshot of the current application state and writes it to a PNG file.
    pub fn export_png<P: AsRef<std::path::Path>>(&mut self, path: P) -> Result<(), String> {
        let fb = self.render_to_framebuffer();
        fb.export_png(path).map_err(|e| e.to_string())
    }

    #[cfg(feature = "pdf")]
    /// Compiles the current `AppRuntime` vector [`DisplayList`] directly into a PDF 1.7 byte buffer.
    pub fn export_pdf_bytes(&mut self, options: &strata_render::PdfExportOptions) -> Vec<u8> {
        self.compile_display_list();
        strata_render::export_display_list_to_pdf(
            &self.display_list,
            self.viewport_width,
            self.viewport_height,
            options,
        )
    }

    #[cfg(feature = "pdf")]
    /// Exports the current `AppRuntime` UI directly to a lossless Vector PDF 1.7 file on disk.
    pub fn export_pdf<P: AsRef<std::path::Path>>(
        &mut self,
        path: P,
        options: &strata_render::PdfExportOptions,
    ) -> Result<(), String> {
        let bytes = self.export_pdf_bytes(options);
        std::fs::write(path, bytes).map_err(|e| e.to_string())
    }

    #[cfg(feature = "devtools")]
    /// Synchronizes the current live DOM tree, computed styles, and frame metrics to a Chrome DevTools dispatcher.
    pub fn sync_to_devtools(&self, dispatcher: &strata_devtools::cdp::CdpDispatcher) {
        dispatcher.update_from_ir(
            &self.ir_graph,
            &self.base_node_styles,
            self.frame_count,
            self.layout_computations,
        );
    }
}

#[cfg(test)]
mod backdrop_damage_tests {
    use super::*;
    use strata_style::effects::{BackdropFilter, FilterOp};

    #[test]
    fn backdrop_filter_node_returns_bounded_blur_expanded_damage_rect() {
        let mut style = ComputedStyle::default();
        style.backdrop_filter = Some(BackdropFilter::new(vec![FilterOp::Blur(10.0)]));
        let mut node = LayoutNode::new(style);
        node.geometry.border_box = strata_layout::Rect::new(100.0, 80.0, 200.0, 120.0);

        let rect = AppRuntime::compute_node_paint_damage_rect(&node)
            .expect("backdrop-filter node should yield bounded damage rect");
        let pad = 10.0f32.ceil() * 3.0 + 4.0;
        assert_eq!(rect.x, 100.0 - pad);
        assert_eq!(rect.y, 80.0 - pad);
        assert_eq!(rect.width, 200.0 + pad * 2.0);
        assert_eq!(rect.height, 120.0 + pad * 2.0);
    }

    #[test]
    fn transformed_node_still_returns_none_for_damage_rect() {
        let mut style = ComputedStyle::default();
        style.transform = vec![strata_style::types::TransformOp::Translate(
            strata_style::Dimension::Px(12.0),
            strata_style::Dimension::Px(0.0),
        )];
        let mut node = LayoutNode::new(style);
        node.geometry.border_box = strata_layout::Rect::new(10.0, 10.0, 50.0, 50.0);

        assert!(AppRuntime::compute_node_paint_damage_rect(&node).is_none());
    }

    #[test]
    fn hovering_pane_a_reuses_unchanged_sibling_pane_b_subtree() {
        let make_view = || {
            let pane_a = NodeBlueprint::element(
                strata_dom::Tag::Div,
                "w-[100px] h-[40px]",
                vec![strata_dom::Attribute::property("id", "pane-a")],
                vec![NodeBlueprint::element(
                    strata_dom::Tag::Div,
                    "w-[80px] h-[20px] hover:bg-[#333]",
                    vec![strata_dom::Attribute::property("id", "btn-a")],
                    vec![NodeBlueprint::text("A")],
                )],
            );
            let pane_b = NodeBlueprint::element(
                strata_dom::Tag::Div,
                "w-[100px] h-[40px]",
                vec![strata_dom::Attribute::property("id", "pane-b")],
                vec![NodeBlueprint::element(
                    strata_dom::Tag::Div,
                    "w-[80px] h-[20px]",
                    vec![strata_dom::Attribute::property("id", "lbl-b")],
                    vec![NodeBlueprint::text("B")],
                )],
            );
            View::new(NodeBlueprint::element(
                strata_dom::Tag::Div,
                "flex flex-row w-[220px] h-[40px]",
                Vec::new(),
                vec![pane_a, pane_b],
            ))
        };

        let mut rt = AppRuntime::new(make_view(), 220.0, 40.0, 1.0);
        // Hover over btn-a inside Pane A (`[0, 0]`) while leaving Pane B (`[1]`) untouched.
        rt.current_hover_path = Some(vec![0, 0]);
        rt.update_view(make_view());
        assert!(rt.last_update_reconciled);
        assert!(
            rt.last_reconcile_stats.reused_subtrees >= 1,
            "expected Pane B subtree reused, stats={:?}",
            rt.last_reconcile_stats
        );
        // Confirm Pane B's child was never rebuilt (only root/pane-a/btn-a).
        assert_eq!(rt.last_reconcile_stats.rebuilt_nodes, 0, "no full node rebuilds needed when hover only affects pane-a? stats={:?}", rt.last_reconcile_stats);
    }
}
