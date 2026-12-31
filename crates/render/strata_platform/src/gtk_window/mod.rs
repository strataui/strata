//! High-Fidelity Native GTK3 and Cairo Presentation Backend for Linux.
//!
//! Connects Strata's DisplayList directly to Cairo graphics context with system typography,
//! FreeType/HarfBuzz font shaping, and subpixel anti-aliased vector geometry.

mod cairo_capture;
mod cairo_clip;
mod cairo_effects;
mod cairo_primitives;
mod cairo_render;
mod gpu_api;
#[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
mod gtk_gpu_x11;
mod input_drag;
mod keymap_scroll;
mod launch;
mod pango_metrics;
mod svg_path;
mod viewport_3d_cache;
mod window_registry;
mod window_setup;

#[cfg(test)]
#[path = "tests.rs"]
mod frameless_resize_tests;

use strata_render::compositor::{DisplayList, DrawCommand};
use strata_render::{FillRule, StrokeLineCap, StrokeLineJoin};
use strata_style::types::{BorderStyle, FontStyle, FontWeight, TextDecoration};

pub use cairo_primitives::{cairo_rounded_rect, cairo_rounded_rect_radii, cairo_draw_shadow, cairo_draw_inset_shadow, cairo_draw_linear_gradient, cairo_draw_radial_gradient};
pub use cairo_effects::{cairo_apply_backdrop_filter};
pub use svg_path::{cairo_interpret_svg_path, blend_mode_to_cairo_operator};
pub use cairo_clip::{render_display_list_to_cairo};
pub(crate) use cairo_clip::{filter_padding_insets};
pub use cairo_capture::{render_to_png, render_to_captured_buffer, render_to_png_bytes};
pub use window_registry::{gtk_live_window_count, gtk_active_window_id, gtk_register_window, gtk_set_window_title, gtk_set_title, gtk_minimize_window, gtk_minimize, gtk_toggle_maximize_window, gtk_toggle_maximize, gtk_is_window_maximized, gtk_is_maximized, gtk_toggle_window_fullscreen, gtk_toggle_fullscreen, gtk_is_window_fullscreen, gtk_is_fullscreen, gtk_focus_window_by_id, gtk_focus_window, gtk_notify_all_windows_dirty, gtk_set_pending_overlay_damage, gtk_set_pending_cairo_damage};
pub use gpu_api::{try_present_display_list_gpu_timed, try_present_display_list_gpu, gtk_present_active_gpu_surface_now_timed, gtk_present_active_gpu_surface_now, gtk_gpu_surface_is_active, gtk_current_physical_key_event_id, gtk_current_physical_key_char, gtk_set_present_mode, gtk_active_present_mode_is_vsync, gtk_active_msaa_samples, gtk_destroy_gpu_state, gtk_set_gpu_2d_enabled, gtk_gpu_2d_enabled, gtk_last_tile_cache_stats, gtk_last_gpu_telemetry, post_platform_event};
pub(crate) use gpu_api::{GpuSurfaceMapLifecycle, GpuSurfaceTransitionAction, should_use_gtk_x11_gpu_swapchain, record_tile_cache_stats, record_gpu_telemetry};
pub use input_drag::{gtk_current_modifiers, gtk_begin_window_drag_by_id, gtk_begin_window_drag, gtk_prev_tick_vsync_presented, gtk_take_scroll_pointer_pos, gtk_take_scroll_is_continuous, gtk_set_pending_scroll_blit, gtk_is_closing, gtk_close_window, gtk_close, gtk_get_clipboard_text, gtk_set_clipboard_text, gtk_warp_cursor, set_cursor_position, warp_cursor, gtk_set_cursor, gtk_set_ime_cursor_location, gtk_set_ime_surrounding_text, gtk_reset_ime, frameless_resize_edge};
pub use launch::{gtk_primary_refresh_interval, launch_gtk_window, launch_gtk_window_with_config, gtk_spawn_secondary_window, launch_gtk_window_with_scheduler};
pub use pango_metrics::{resolved_font_family, pango_measure_text, pango_measure_styled_text, pango_measure_text_family, pango_measure_styled_text_family, pango_font_metrics, init_pango_text_measurement};

use cairo_primitives::{gtk_perf_logging_enabled, inset_border_radius, stroke_uniform_border, stroke_border_side};
use viewport_3d_cache::{IN_LIVE_GTK_DRAW, CURRENT_DRAWING_AREA, VIEWPORT_3D_CACHE, schedule_viewport_3d_debounced_redraw, viewport_3d_surface_with_fallback};
use cairo_clip::{compute_opacity_group_clip, compute_isolation_group_clip, compute_filter_group_clip, rect_overlaps_dirty_tiles, command_paint_rect, transform_paint_rect, cached_png_cairo_surface};
use cairo_render::{render_display_list_to_cairo_impl, render_display_list_to_cairo_with_dirty_tiles};
use window_registry::{GtkWindowSlot, CURRENT_GTK_WINDOW, IS_MAXIMIZED_TRACKER, IS_WINDOW_DOCKED, WINDOW_NORMAL_GEOMETRY, WINDOW_REGISTRY, ACTIVE_WINDOW_ID, NEXT_WINDOW_ID, EVENT_DISPATCH_CALLBACK, DRAWING_AREA_HANDLE, ACTIVE_PRESENT_MODE, ACTIVE_PHYSICAL_KEY_EVENT_ID, ACTIVE_PHYSICAL_KEY_CHAR, NEXT_PHYSICAL_KEY_EVENT_ID, ACTIVE_MSAA_SAMPLES, ACTIVE_BACKDROP_BLUR_MODE, GPU_2D_ENABLED, PENDING_OVERLAY_DAMAGE, PENDING_CAIRO_DAMAGE, alloc_secondary_window_id, set_active_gtk_window, active_or_primary_window_id, queue_draw_with_pending_damage, normalize_msaa_samples};
use gpu_api::{gtk_force_cairo_2d_enabled};
#[cfg(test)]
use input_drag::WindowDragState;
use input_drag::{LAST_PRESS, DRAG_STATE, CURRENT_MODIFIERS, IS_CLOSING, LAST_SCROLL_POINTER_POS, LAST_SCROLL_IS_CONTINUOUS, PENDING_SCROLL_BLIT, CURR_TICK_VSYNC_PRESENTED, PREV_TICK_VSYNC_PRESENTED, FRAME_CLOCK_EMPIRICAL_SLOW, CURRENT_CURSOR, PENDING_CURSOR_WARP, CURRENT_IM_CONTEXT, IME_SURROUNDING_TEXT, step_window_drag_motion, gdk_frame_clock_matches_monitor_refresh, should_use_vsync_idle_pacing};
use keymap_scroll::{resolve_gtk_keycode, classify_gtk_scroll_event, should_dedup_discrete_scroll_event};
#[cfg(test)]
use keymap_scroll::{compute_gtk_scroll_deltas, GTK_DISCRETE_WHEEL_STEP_PX};
use launch::{query_primary_workarea, snap_window_to_anchor, attach_rgba_visual, clear_gtk_session_tls, TickRearmDecision, compute_tick_rearm_decision};
use window_setup::{setup_gtk_window_instance};
use pango_metrics::{parity_font_options, create_parity_layout, pango_weight};
