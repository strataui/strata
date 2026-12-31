//! Strata DOM: Fine-grained reactive signal graph, DOM representations, and node blueprints.
//!
//! # Examples
//!
//! ```rust
//! use strata_dom::reactive::Signal;
//!
//! let count = Signal::new(100);
//! assert_eq!(count.get(), 100);
//! count.set(200);
//! assert_eq!(count.get(), 200);
//! ```

mod blueprint;
mod conversions;

pub mod classes;
pub mod clipboard;
pub mod error_boundary;
pub mod events;
pub mod hooks;
pub mod ir;
pub mod portal;
pub mod reactive;
pub mod spring;
pub mod text_input;
pub mod timers;

pub use blueprint::{Attribute, NodeBlueprint, Tag, View};
pub use classes::{
    standard_class_index, ClassBitmask, ClassIter, ClassList, IntoClassList, STANDARD_CLASSES,
};
pub use clipboard::{
    clear_system_clipboard_bridge, get_clipboard_text, register_system_clipboard_bridge,
    set_clipboard_text,
};
pub use conversions::{
    EventHandlerMarker, IntoChildren, IntoNodeBlueprint, IntoOptionalString, ValueHandlerMarker,
};
pub use error_boundary::{ErrorBoundary, ErrorBoundaryBuilder, ErrorBoundaryInfo};
pub use events::{Event, EventDispatcher, EventPhase, EventType};
pub use hooks::*;
pub use ir::{
    ChildIter, DisplayChunkRange, FixedRect, IrNodeFlags, IrTag, MemoCache, MemoEntry, NodeId,
    StackGuard, UiIrGraph, UiIrNode,
};
pub use portal::{
    create_anchored_portal, create_context_menu_portal, create_dropdown_portal, create_portal,
    create_tooltip_portal, AnchorPlacement, Portal, PortalBuilder,
};
pub use reactive::{
    batch, clear_hmr_signals, clear_memo_views, clear_persistent_signals, create_context,
    create_signal, export_hmr_signals, has_dirty_signals, import_hmr_signals,
    invalidate_memo_view, mark_dirty, memo_view, memo_view_with_deps, peek_dirty_signal_names,
    provide_context, reactive_telemetry_snapshot, reset_component_hooks, set_signal_name,
    signal_name, take_dirty_signal_names, take_dirty_signals, untrack, use_callback, use_context,
    use_effect, use_effect_with_deps, use_hmr_signal, use_id, use_keyed_ref, use_memo,
    use_memo_view, use_memo_view_with_deps, use_memo_with_deps, use_persistent_signal, use_reducer,
    use_reducer_init, use_ref, use_signal, use_state, with_component_key,
    with_root_component_scope, ComponentScopeGuard, Context, Effect, EffectGuard, HmrCodec,
    IntoEffectCleanup, IntoInitialState, Memo, ReactiveRuntime, ReactiveTelemetrySnapshot,
    ReadSignal, Ref, ScopeId, SetSignal, Signal, SignalId, SignalTelemetryEntry, SubscriberId,
    WriteSignal, STRATA_MEMO_STAMP_ATTR,
};
pub use spring::{SpringConfig, SpringSignal};
pub use strata_primitives::EntityId;
pub use text_input::{InputKey, InputKeyResult, InputModifiers, TextInputState};
pub use timers::{
    cancel_timeout, clear_dom_timers, next_dom_timer_due_in, pending_dom_timer_count,
    poll_dom_timers_at, schedule_timeout, set_timer_clock, TimerId,
};

#[cfg(test)]
mod entity_tests;
