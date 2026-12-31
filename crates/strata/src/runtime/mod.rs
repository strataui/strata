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
mod display_list;
pub mod dom_hydration;
mod events;
mod hit_test;
mod hover;
mod image;
mod input_hit_test;
mod layout_tree;
#[cfg(feature = "mcp")]
mod mcp;
mod paint_patch;
mod present;
mod profile;
mod queries;
mod reconcile;
mod scroll;
mod scrollbar;
mod selection;
pub mod spatial;
mod step;
mod tailwind;
mod telemetry;
pub mod test_support;
mod update;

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
    /// Cached Top-Layer `<Portal>` command slices recorded on the last full display-list compile.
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
    /// Bounding box of the native hover tooltip rendered into the current display list tail, if any.
    pub(crate) last_hover_tooltip_bounds: Option<strata_layout::Rect>,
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
    /// Cached key `(is_dark_mode, root_classes, root_attrs_hash)` guarding `cached_root_inherited_style`.
    pub(crate) cached_root_style_sig: Option<(bool, u64)>,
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
            last_hover_tooltip_bounds: None,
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
            cached_root_style_sig: None,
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
