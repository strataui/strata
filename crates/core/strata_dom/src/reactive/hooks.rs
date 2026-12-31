use std::cell::RefCell;
use std::rc::Rc;

use super::memo_view::clear_memo_views;
use super::scope::{
    alloc_hook_id, get_stable_ref, insert_stable_ref, reset_component_hooks, use_hook_slot_cloned,
    use_hook_slot_or_init, EffectBodyGuard,
};
use super::signals::{CleanupCell, Effect, Memo, ReadSignal, Signal, WriteSignal};

/// Owned wrapper stored inside a component's hook slot so unmounting the component
/// automatically disposes its `Effect` and executes the cleanup closure.
#[derive(Clone)]
struct OwnedComponentEffect {
    effect: Effect,
    _owner: Rc<EffectDropGuard>,
}

struct EffectDropGuard(Effect);

impl Drop for EffectDropGuard {
    fn drop(&mut self) {
        self.0.dispose();
    }
}

/// Owned wrapper for dependency-tracked `use_effect_with_deps` cleanup closures.
struct OwnedDepsEffect<D> {
    deps: Rc<RefCell<D>>,
    cleanup: CleanupCell,
    _owner: Rc<CleanupDropGuard>,
}

impl<D> Clone for OwnedDepsEffect<D> {
    fn clone(&self) -> Self {
        Self {
            deps: Rc::clone(&self.deps),
            cleanup: Rc::clone(&self.cleanup),
            _owner: Rc::clone(&self._owner),
        }
    }
}

struct CleanupDropGuard(CleanupCell);

impl Drop for CleanupDropGuard {
    fn drop(&mut self) {
        if let Ok(mut cell) = self.0.try_borrow_mut() {
            if let Some(clean) = cell.take() {
                clean();
            }
        }
    }
}

/// Trait allowing [`use_state`] to accept either a direct initial value (`use_state(0)`)
/// or a lazy initializer closure (`use_state(|| expensive())`), matching React's `useState`.
pub trait IntoInitialState<T, Marker = ()> {
    fn into_initial_state(self) -> T;
}

impl<T> IntoInitialState<T, ()> for T {
    #[inline]
    fn into_initial_state(self) -> T {
        self
    }
}

impl<T, F: FnOnce() -> T> IntoInitialState<T, ((),)> for F {
    #[inline]
    fn into_initial_state(self) -> T {
        self()
    }
}

// ============================================================================
// Ergonomic Component Hooks
// ============================================================================

/// Creates or retrieves a component-scoped reactive [`Signal`].
///
/// Inside a `#[component]`, the signal persists across re-renders at this hook cursor slot;
/// outside any component scope, allocates a fresh standalone `Signal`.
pub fn use_signal<T: Clone + 'static>(initial: T) -> Signal<T> {
    use_hook_slot_or_init(|| Signal::new(initial))
}

thread_local! {
    static PERSISTENT_SIGNALS: RefCell<std::collections::HashMap<String, Box<dyn std::any::Any>>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Returns a signal that survives root re-invocation, identified by an explicit `key`.
///
/// Useful when sharing keyed state across disconnected subtrees or outside `#[component]`.
/// Asking for the same key with a different type panics, since that is a key clash.
pub fn use_persistent_signal<T: Clone + 'static>(key: &str, init: impl FnOnce() -> T) -> Signal<T> {
    PERSISTENT_SIGNALS.with(|store| {
        let mut store = store.borrow_mut();
        if let Some(existing) = store.get(key) {
            return existing
                .downcast_ref::<Signal<T>>()
                .unwrap_or_else(|| panic!("persistent signal key `{key}` reused with another type"))
                .clone();
        }
        let signal = Signal::new(init());
        store.insert(key.to_string(), Box::new(signal.clone()));
        signal
    })
}

/// Drops all persistent signals, memoized views, and component-scoped hooks on this thread.
/// Intended for tests.
pub fn clear_persistent_signals() {
    PERSISTENT_SIGNALS.with(|store| store.borrow_mut().clear());
    clear_memo_views();
    reset_component_hooks();
}

/// React-style component-scoped state hook returning decoupled `(ReadSignal<T>, WriteSignal<T>)`.
///
/// Accepts either a direct value (`use_state(0)`) or a lazy initializer closure
/// (`use_state(|| compute_initial())`). Inside a `#[component]`, the initializer runs only on
/// mount and the underlying signal persists across re-renders via the component hook cursor.
pub fn use_state<T: Clone + 'static, M>(
    initial: impl IntoInitialState<T, M>,
) -> (ReadSignal<T>, WriteSignal<T>) {
    let sig = use_hook_slot_or_init(|| Signal::new(initial.into_initial_state()));
    sig.split()
}

/// Component-scoped derived [`Memo`] that persists its reactive subscription across re-renders
/// and unregisters automatically when the component unmounts.
pub fn use_memo<T: Clone + PartialEq + 'static>(compute: impl FnMut() -> T + 'static) -> Memo<T> {
    use_hook_slot_or_init(|| Memo::new(compute))
}

/// React-style dependency-array memoization hook (`useMemo(() => compute(&deps), [deps])`).
///
/// Computes `compute(&deps)` on mount and recomputes only when `deps` changes (`PartialEq`)
/// across component re-renders, returning a cached clone in between.
pub fn use_memo_with_deps<D, T, F>(deps: D, compute: F) -> T
where
    D: PartialEq + 'static,
    T: Clone + 'static,
    F: FnOnce(&D) -> T,
{
    let mut deps_opt = Some(deps);
    let mut compute_opt = Some(compute);

    if let Some(cell) = use_hook_slot_cloned(|| {
        let initial_deps = deps_opt.take().unwrap();
        let initial_val = (compute_opt.take().unwrap())(&initial_deps);
        Rc::new(RefCell::new((initial_deps, initial_val)))
    }) {
        if let (Some(new_deps), Some(run_fn)) = (deps_opt.take(), compute_opt.take()) {
            let changed = cell.borrow().0 != new_deps;
            if changed {
                let next_val = run_fn(&new_deps);
                let mut guard = cell.borrow_mut();
                guard.0 = new_deps;
                guard.1 = next_val;
            }
        }
        return cell.borrow().1.clone();
    }

    let d = deps_opt.take().unwrap();
    (compute_opt.take().unwrap())(&d)
}

/// Component-scoped reactive [`Effect`] that tracks read signals, runs cleanup before each
/// re-execution, avoids duplicate registrations across re-renders, and automatically runs its
/// cleanup closure when the owning component unmounts.
pub fn use_effect<F, R>(effect_fn: F) -> Effect
where
    F: FnMut() -> R + 'static,
    R: IntoEffectCleanup,
{
    let mut effect_opt = Some(effect_fn);
    if let Some(owned) = use_hook_slot_cloned(|| {
        let eff = Effect::new(effect_opt.take().unwrap());
        OwnedComponentEffect {
            effect: eff.clone(),
            _owner: Rc::new(EffectDropGuard(eff)),
        }
    }) {
        owned.effect
    } else {
        Effect::new(effect_opt.take().unwrap())
    }
}

/// Converts the return value of a [`use_effect_with_deps`] callback into an optional cleanup closure.
///
/// Implemented for `()` (no cleanup, eliminating trailing `None`),
/// `Option<Box<dyn FnOnce()>>` (backward compatible), `Box<dyn FnOnce()>`, and `Box<F>` for any
/// `F: FnOnce() + 'static` without requiring manual trait-object casts.
pub trait IntoEffectCleanup {
    fn into_effect_cleanup(self) -> Option<Box<dyn FnOnce()>>;
}

impl IntoEffectCleanup for () {
    #[inline]
    fn into_effect_cleanup(self) -> Option<Box<dyn FnOnce()>> {
        None
    }
}

impl IntoEffectCleanup for Option<Box<dyn FnOnce()>> {
    #[inline]
    fn into_effect_cleanup(self) -> Option<Box<dyn FnOnce()>> {
        self
    }
}

impl IntoEffectCleanup for Box<dyn FnOnce()> {
    #[inline]
    fn into_effect_cleanup(self) -> Option<Box<dyn FnOnce()>> {
        Some(self)
    }
}

impl<F: FnOnce() + 'static> IntoEffectCleanup for Box<F> {
    #[inline]
    fn into_effect_cleanup(self) -> Option<Box<dyn FnOnce()>> {
        Some(self)
    }
}

/// React-style dependency-array effect hook.
///
/// Runs `effect_fn(&deps)` on mount and whenever `deps` changes (`PartialEq`) across component
/// re-renders, invoking the prior cleanup closure before re-running and again on unmount.
/// Callbacks may return `()` (no cleanup), `Box::new(move || ...)` / `Box<dyn FnOnce()>`,
/// or `Option<Box<dyn FnOnce()>>`.
pub fn use_effect_with_deps<D, R, F>(deps: D, effect_fn: F)
where
    D: PartialEq + 'static,
    R: IntoEffectCleanup,
    F: FnOnce(&D) -> R,
{
    let mut effect_opt = Some(effect_fn);
    let mut deps_opt = Some(deps);

    if let Some(slot) = use_hook_slot_cloned(|| {
        let initial_deps = deps_opt.take().unwrap();
        let initial_clean = {
            let _effect_guard = EffectBodyGuard::enter();
            (effect_opt.take().unwrap())(&initial_deps).into_effect_cleanup()
        };
        let cleanup: CleanupCell = Rc::new(RefCell::new(initial_clean));
        OwnedDepsEffect {
            deps: Rc::new(RefCell::new(initial_deps)),
            cleanup: cleanup.clone(),
            _owner: Rc::new(CleanupDropGuard(cleanup)),
        }
    }) {
        // If `effect_opt` is still `Some`, this is a re-render (slot already existed on mount).
        if let (Some(new_deps), Some(run_fn)) = (deps_opt.take(), effect_opt.take()) {
            let changed = *slot.deps.borrow() != new_deps;
            if changed {
                let prev_clean = slot.cleanup.borrow_mut().take();
                if let Some(clean) = prev_clean {
                    clean();
                }
                let next_clean = {
                    let _effect_guard = EffectBodyGuard::enter();
                    run_fn(&new_deps).into_effect_cleanup()
                };
                *slot.deps.borrow_mut() = new_deps;
                *slot.cleanup.borrow_mut() = next_clean;
            }
        }
    } else if let (Some(d), Some(run_fn)) = (deps_opt.take(), effect_opt.take()) {
        // Standalone execution outside any component scope: run immediately.
        let _effect_guard = EffectBodyGuard::enter();
        let _ = run_fn(&d).into_effect_cleanup();
    }
}

struct ReducerSlot<S: Clone + 'static, A: 'static, R: 'static> {
    state: Signal<S>,
    reducer: Rc<RefCell<R>>,
    dispatch: Rc<dyn Fn(A)>,
}

impl<S: Clone + 'static, A: 'static, R: 'static> Clone for ReducerSlot<S, A, R> {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
            reducer: Rc::clone(&self.reducer),
            dispatch: Rc::clone(&self.dispatch),
        }
    }
}

/// React-style `useReducer` hook returning `(ReadSignal<S>, Rc<dyn Fn(A)>)`.
///
/// Persists state, reducer closure, and `dispatch` handle in the component hook slot so
/// `dispatch` preserves pointer identity (`Rc::ptr_eq`) across re-renders.
pub fn use_reducer<S, A, R>(reducer: R, initial_state: S) -> (ReadSignal<S>, Rc<dyn Fn(A)>)
where
    S: Clone + 'static,
    A: 'static,
    R: FnMut(&S, A) -> S + 'static,
{
    use_reducer_init(reducer, initial_state, |s| s)
}

/// React-style 3-argument `useReducer` hook with lazy state initialization (`init(initial_arg)`).
///
/// Preserves the `dispatch` `Rc` identity across component re-renders while refreshing the active
/// reducer closure so inline reducers always see up-to-date prop captures.
pub fn use_reducer_init<S, A, I, R, F>(
    reducer: R,
    initial_arg: I,
    init: F,
) -> (ReadSignal<S>, Rc<dyn Fn(A)>)
where
    S: Clone + 'static,
    A: 'static,
    R: FnMut(&S, A) -> S + 'static,
    F: FnOnce(I) -> S,
{
    let mut reducer_opt = Some(reducer);
    let mut init_opt = Some((initial_arg, init));

    let slot = use_hook_slot_or_init(|| {
        let (arg, init_fn) = init_opt.take().unwrap();
        let state = Signal::new(init_fn(arg));
        let reducer_cell = Rc::new(RefCell::new(reducer_opt.take().unwrap()));
        let dispatch_sig = state.clone();
        let dispatch_reducer = Rc::clone(&reducer_cell);
        let dispatch: Rc<dyn Fn(A)> = Rc::new(move |action: A| {
            let current = dispatch_sig.untracked_get();
            let next = {
                let mut r = dispatch_reducer.borrow_mut();
                r(&current, action)
            };
            dispatch_sig.set(next);
        });
        ReducerSlot {
            state,
            reducer: reducer_cell,
            dispatch,
        }
    });

    if let Some(latest_reducer) = reducer_opt.take() {
        *slot.reducer.borrow_mut() = latest_reducer;
    }

    (slot.state.split().0, slot.dispatch)
}

/// Mutable, non-reactive reference container persisted across component re-renders (React `useRef`).
///
/// Mutating a [`Ref`] never marks the reactive graph dirty or triggers a re-render.
pub struct Ref<T> {
    inner: Rc<RefCell<T>>,
}

impl<T> Clone for Ref<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Ref<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ref")
            .field("current", &*self.inner.borrow())
            .finish()
    }
}

impl<T: 'static> Ref<T> {
    pub fn new(initial: T) -> Self {
        Self {
            inner: Rc::new(RefCell::new(initial)),
        }
    }

    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.inner.borrow().clone()
    }

    pub fn set(&self, value: T) {
        *self.inner.borrow_mut() = value;
    }

    pub fn replace(&self, value: T) -> T {
        std::mem::replace(&mut *self.inner.borrow_mut(), value)
    }

    pub fn borrow(&self) -> std::cell::Ref<'_, T> {
        self.inner.borrow()
    }

    pub fn borrow_mut(&self) -> std::cell::RefMut<'_, T> {
        self.inner.borrow_mut()
    }

    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&*self.inner.borrow())
    }

    pub fn with_mut<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        f(&mut *self.inner.borrow_mut())
    }
}

/// React-style `useRef` hook returning a mutable [`Ref<T>`] that persists across re-renders
/// without triggering reactive updates.
pub fn use_ref<T: 'static>(initial: T) -> Ref<T> {
    use_hook_slot_or_init(|| Ref::new(initial))
}

/// Returns a topology-independent mutable [`Ref<T>`] keyed by an explicit stable string key.
///
/// Unlike [`use_ref`] (which binds to the enclosing component's positional `ComponentPath`),
/// `use_keyed_ref` preserves its stored value even when ancestor containers conditionally wrap
/// or unwrap the component (for example toggling split panes around a `<Canvas3D id="main" />`).
/// Entries not touched during a full [`with_root_component_scope`] render pass are automatically
/// evicted and dropped on scope exit, and [`reset_component_hooks`] clears all entries.
pub fn use_keyed_ref<T: 'static>(key: impl Into<String>, init: impl FnOnce() -> T) -> Ref<T> {
    let key = key.into();
    if let Some(found) = get_stable_ref::<T>(&key) {
        return found;
    }

    // Run `init` strictly outside the `HOOK_STORE` borrow so initializers can safely
    // read signals or touch other hooks without borrow conflicts.
    let created = Ref::new(init());
    let displaced = insert_stable_ref(key, created.clone());
    drop(displaced);
    created
}

/// React-style `useCallback` hook that memoizes a closure `Rc<F>` across re-renders while
/// `deps` remains equal (`PartialEq`).
///
/// When `deps` is unchanged, the returned `Rc<F>` preserves exact pointer identity (`Rc::ptr_eq`).
pub fn use_callback<D, F>(deps: D, callback: F) -> Rc<F>
where
    D: PartialEq + 'static,
    F: 'static,
{
    let mut deps_opt = Some(deps);
    let mut cb_opt = Some(callback);

    if let Some(cell) = use_hook_slot_cloned(|| {
        Rc::new(RefCell::new((
            deps_opt.take().unwrap(),
            Rc::new(cb_opt.take().unwrap()),
        )))
    }) {
        if let (Some(new_deps), Some(new_cb)) = (deps_opt.take(), cb_opt.take()) {
            let mut guard = cell.borrow_mut();
            if guard.0 != new_deps {
                guard.0 = new_deps;
                guard.1 = Rc::new(new_cb);
            }
            return Rc::clone(&guard.1);
        }
        return Rc::clone(&cell.borrow().1);
    }

    Rc::new(cb_opt.take().unwrap())
}

/// React-style `useId` hook generating a stable unique identifier (e.g. `":r0:"`) that persists
/// across re-renders of the same component instance and is unique across sibling instances.
pub fn use_id() -> String {
    let alloc = || format!(":r{}:", alloc_hook_id());
    use_hook_slot_cloned(alloc).unwrap_or_else(alloc)
}
