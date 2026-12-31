//! Fine-grained reactive dependency tracking graph (SolidJS-grade, zero Virtual DOM).

mod hmr;
mod hooks;
mod memo_view;
mod runtime;
mod scope;
mod signals;

pub use hmr::{
    clear_hmr_signals, export_hmr_signals, import_hmr_signals, use_hmr_signal, HmrCodec,
};
pub use hooks::{
    clear_persistent_signals, use_callback, use_effect, use_effect_with_deps, use_id,
    use_keyed_ref, use_memo, use_memo_with_deps, use_persistent_signal, use_reducer,
    use_reducer_init, use_ref, use_signal, use_state, IntoEffectCleanup, IntoInitialState, Ref,
};
pub use memo_view::{
    clear_memo_views, invalidate_memo_view, memo_view, memo_view_with_deps, use_memo_view,
    use_memo_view_with_deps, STRATA_MEMO_STAMP_ATTR,
};
pub use runtime::{
    batch, has_dirty_signals, mark_dirty, peek_dirty_signal_names, reactive_telemetry_snapshot,
    set_signal_name, signal_name, take_dirty_signal_names, take_dirty_signals, untrack,
    ReactiveRuntime, ReactiveTelemetrySnapshot, ScopeId, SignalId, SignalTelemetryEntry,
    SubscriberCallback, SubscriberId,
};
pub use scope::{
    create_context, provide_context, reset_component_hooks, use_context, with_component_key,
    with_root_component_scope, ComponentScopeGuard, Context,
};
pub(crate) use scope::{in_component_hook_context, use_hook_slot_cloned};
pub use signals::{
    create_signal, CleanupCell, CleanupFn, Effect, EffectGuard, EvaluatingGuard, Memo, ReadSignal,
    SetSignal, Signal, WriteSignal,
};
