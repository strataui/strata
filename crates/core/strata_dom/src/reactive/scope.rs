use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::hooks::Ref;

// ============================================================================
// Component-Scoped Hook Cursor Stack & Lifecycle Management
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ComponentSegment {
    component_id: String,
    instance_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ComponentPath(Vec<ComponentSegment>);

struct PendingHookSlot;

struct ComponentInstance {
    slots: Vec<Box<dyn std::any::Any>>,
    mounted_children: std::collections::HashSet<ComponentPath>,
}

impl ComponentInstance {
    fn new() -> Self {
        Self {
            slots: Vec::new(),
            mounted_children: std::collections::HashSet::new(),
        }
    }
}

struct ActiveComponentFrame {
    path: ComponentPath,
    hook_cursor: usize,
    child_ordinals: std::collections::HashMap<String, usize>,
    visited_children: std::collections::HashSet<ComponentPath>,
    provided_context_count: usize,
}

struct HookStoreState {
    instances: std::collections::HashMap<ComponentPath, ComponentInstance>,
    active_stack: Vec<ActiveComponentFrame>,
    pending_key: Option<String>,
    next_hook_id: usize,
    /// Topology-independent refs keyed by an explicit stable key (such as an element `id`/`key`),
    /// stamped with the latest `root_render_epoch` so state survives ancestor wrapping/unwrapping
    /// and is automatically evicted once unmounted across a full root render pass.
    stable_refs: std::collections::HashMap<String, (u64, Box<dyn std::any::Any>)>,
    root_render_epoch: u64,
}

impl HookStoreState {
    fn new() -> Self {
        Self {
            instances: std::collections::HashMap::new(),
            active_stack: Vec::new(),
            pending_key: None,
            next_hook_id: 0,
            stable_refs: std::collections::HashMap::new(),
            root_render_epoch: 0,
        }
    }
}

struct ContextEntry {
    context_id: u64,
    value: Box<dyn std::any::Any>,
}

thread_local! {
    static HOOK_STORE: RefCell<HookStoreState> = RefCell::new(HookStoreState::new());
    static CONTEXT_STACK: RefCell<Vec<ContextEntry>> = const { RefCell::new(Vec::new()) };
    static NEXT_CONTEXT_ID: Cell<u64> = const { Cell::new(1) };
}

/// RAII guard emitted automatically at the top of every `#[component]` function body.
///
/// Tracks the component's hierarchical instance identity, resets its hook cursor to `0`
/// for the current render pass, pops component-scoped context providers on exit, and
/// disposes unmounted child component subtrees (running their `use_effect` cleanups)
/// when the render finishes without unwinding.
pub struct ComponentScopeGuard {
    _private: (),
}

impl ComponentScopeGuard {
    /// Enters a component render scope for `component_id`.
    pub fn enter(component_id: &'static str) -> Self {
        HOOK_STORE.with(|store| {
            let mut st = store.borrow_mut();
            let explicit_key = st.pending_key.take();

            let path = if let Some(parent) = st.active_stack.last_mut() {
                let instance_key = match explicit_key {
                    Some(k) => format!("k:{k}"),
                    None => {
                        let ord = parent
                            .child_ordinals
                            .entry(component_id.to_string())
                            .or_insert(0);
                        let current = *ord;
                        *ord += 1;
                        format!("#{current}")
                    }
                };
                let mut segs = parent.path.0.clone();
                segs.push(ComponentSegment {
                    component_id: component_id.to_string(),
                    instance_key,
                });
                let child_path = ComponentPath(segs);
                parent.visited_children.insert(child_path.clone());
                child_path
            } else {
                let instance_key = match explicit_key {
                    Some(k) => format!("k:{k}"),
                    None => "#0".to_string(),
                };
                ComponentPath(vec![ComponentSegment {
                    component_id: component_id.to_string(),
                    instance_key,
                }])
            };

            st.instances
                .entry(path.clone())
                .or_insert_with(ComponentInstance::new);

            st.active_stack.push(ActiveComponentFrame {
                path,
                hook_cursor: 0,
                child_ordinals: std::collections::HashMap::new(),
                visited_children: std::collections::HashSet::new(),
                provided_context_count: 0,
            });
        });

        Self { _private: () }
    }
}

fn collect_unmounted_subtree(
    instances: &mut std::collections::HashMap<ComponentPath, ComponentInstance>,
    root: &ComponentPath,
    out: &mut Vec<ComponentInstance>,
) {
    if let Some(inst) = instances.remove(root) {
        let children: Vec<ComponentPath> = inst.mounted_children.iter().cloned().collect();
        out.push(inst);
        for child in children {
            collect_unmounted_subtree(instances, &child, out);
        }
    }
}

impl Drop for ComponentScopeGuard {
    fn drop(&mut self) {
        let unwinding = std::thread::panicking();
        let (pop_contexts, evicted) = HOOK_STORE.with(|store| {
            let mut st = store.borrow_mut();
            let Some(frame) = st.active_stack.pop() else {
                return (0usize, Vec::new());
            };
            let mut evicted = Vec::new();
            if !unwinding {
                let prev_children = st
                    .instances
                    .get_mut(&frame.path)
                    .map(|inst| {
                        std::mem::replace(
                            &mut inst.mounted_children,
                            frame.visited_children.clone(),
                        )
                    })
                    .unwrap_or_default();
                for stale in prev_children {
                    if !frame.visited_children.contains(&stale) {
                        collect_unmounted_subtree(&mut st.instances, &stale, &mut evicted);
                    }
                }
            }
            (frame.provided_context_count, evicted)
        });

        if pop_contexts > 0 {
            CONTEXT_STACK.with(|stack| {
                let mut stack = stack.borrow_mut();
                let new_len = stack.len().saturating_sub(pop_contexts);
                stack.truncate(new_len);
            });
        }

        // Drop evicted component instances OUTSIDE any HOOK_STORE borrow so `use_effect`
        // cleanup callbacks can freely inspect or update signals without borrow conflicts.
        drop(evicted);
    }
}

/// Assigns an explicit reconciliation key to the immediate child component rendered inside `f`,
/// preserving its hook state across list reorderings.
pub fn with_component_key<R>(key: impl std::fmt::Display, f: impl FnOnce() -> R) -> R {
    struct KeyRestoreGuard(Option<String>);
    impl Drop for KeyRestoreGuard {
        fn drop(&mut self) {
            let prev = self.0.take();
            let _ = HOOK_STORE.try_with(|store| {
                if let Ok(mut st) = store.try_borrow_mut() {
                    st.pending_key = prev;
                }
            });
        }
    }

    let prev = HOOK_STORE.with(|store| store.borrow_mut().pending_key.replace(key.to_string()));
    let _guard = KeyRestoreGuard(prev);
    f()
}

/// Evaluates `f` inside an implicit root component scope when no `#[component]` scope is
/// active on the current thread.
///
/// Wrapping plain root view closures (e.g. `|| rsx! { <> <Child /> <Child /> </> }`) gives
/// top-level unkeyed sibling components distinct ordinals (`#0`, `#1`, ...) instead of colliding
/// on `#0`, and runs child unmount / `use_effect` cleanup when siblings are toggled off.
pub fn with_root_component_scope<R>(f: impl FnOnce() -> R) -> R {
    let has_active = HOOK_STORE.with(|store| !store.borrow().active_stack.is_empty());
    if has_active {
        f()
    } else {
        let epoch = HOOK_STORE.with(|store| {
            let mut st = store.borrow_mut();
            st.root_render_epoch = st.root_render_epoch.wrapping_add(1);
            st.root_render_epoch
        });
        struct StableRefSweepGuard(u64);
        impl Drop for StableRefSweepGuard {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    return;
                }
                let epoch = self.0;
                let evicted: Vec<Box<dyn std::any::Any>> = HOOK_STORE
                    .try_with(|store| {
                        let Ok(mut st) = store.try_borrow_mut() else {
                            return Vec::new();
                        };
                        let stale_keys: Vec<String> = st
                            .stable_refs
                            .iter()
                            .filter(|(_, (last_epoch, _))| *last_epoch != epoch)
                            .map(|(k, _)| k.clone())
                            .collect();
                        let mut out = Vec::with_capacity(stale_keys.len());
                        for k in stale_keys {
                            if let Some((_, val)) = st.stable_refs.remove(&k) {
                                out.push(val);
                            }
                        }
                        out
                    })
                    .unwrap_or_default();
                drop(evicted);
            }
        }
        let _sweep = StableRefSweepGuard(epoch);
        let _root_scope = ComponentScopeGuard::enter("__strata_root__");
        f()
    }
}

/// Clears all persisted component-scoped hook state and runs pending effect cleanups on this
/// thread. Intended for test isolation or full application resets.
pub fn reset_component_hooks() {
    let (evicted, evicted_stable): (Vec<ComponentInstance>, Vec<Box<dyn std::any::Any>>) =
        HOOK_STORE.with(|store| {
            let mut st = store.borrow_mut();
            st.active_stack.clear();
            st.pending_key = None;
            st.next_hook_id = 0;
            st.root_render_epoch = 0;
            let insts = st.instances.drain().map(|(_, inst)| inst).collect();
            let stables = st.stable_refs.drain().map(|(_, (_, v))| v).collect();
            (insts, stables)
        });
    CONTEXT_STACK.with(|stack| stack.borrow_mut().clear());
    drop(evicted);
    drop(evicted_stable);
}

thread_local! {
    static EFFECT_BODY_DEPTH: Cell<usize> = const { Cell::new(0) };
}

pub(super) struct EffectBodyGuard;

impl EffectBodyGuard {
    #[inline]
    pub(super) fn enter() -> Self {
        EFFECT_BODY_DEPTH.with(|d| d.set(d.get() + 1));
        Self
    }
}

impl Drop for EffectBodyGuard {
    #[inline]
    fn drop(&mut self) {
        let _ = EFFECT_BODY_DEPTH.try_with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// Returns `true` when executing directly inside a `#[component]` render body (not inside an
/// `Effect` or `use_effect_with_deps` callback where hook slots must not be allocated).
#[inline]
pub(crate) fn in_component_hook_context() -> bool {
    let in_effect = EFFECT_BODY_DEPTH.with(|d| d.get() > 0);
    if in_effect {
        return false;
    }
    HOOK_STORE.with(|store| !store.borrow().active_stack.is_empty())
}

/// Looks up or initializes the current hook slot for the active component frame.
///
/// Returns `None` when called outside any `#[component]` scope so standalone unit tests
/// and top-level state builders continue working without a component frame.
pub(crate) fn use_hook_slot_cloned<T: Clone + 'static>(init: impl FnOnce() -> T) -> Option<T> {
    enum Lookup<T> {
        NoScope,
        Hit(T),
        Miss(ComponentPath, usize),
    }

    let lookup = HOOK_STORE.with(|store| {
        let mut st = store.borrow_mut();
        let Some(frame) = st.active_stack.last_mut() else {
            return Lookup::NoScope;
        };
        let path = frame.path.clone();
        let idx = frame.hook_cursor;
        frame.hook_cursor += 1;

        let inst = st
            .instances
            .entry(path.clone())
            .or_insert_with(ComponentInstance::new);

        if idx < inst.slots.len() && !inst.slots[idx].is::<PendingHookSlot>() {
            let existing = inst.slots[idx]
                .downcast_ref::<T>()
                .unwrap_or_else(|| {
                    panic!(
                        "Strata Rules of Hooks violation at slot #{idx} in component `{}`: hook type mismatch across renders (avoid calling hooks conditionally).",
                        path.0
                            .last()
                            .map(|s| s.component_id.as_str())
                            .unwrap_or("<root>")
                    )
                })
                .clone();
            Lookup::Hit(existing)
        } else {
            while inst.slots.len() <= idx {
                inst.slots.push(Box::new(PendingHookSlot));
            }
            Lookup::Miss(path, idx)
        }
    });

    match lookup {
        Lookup::NoScope => None,
        Lookup::Hit(val) => Some(val),
        Lookup::Miss(path, idx) => {
            // Run `init()` completely outside any HOOK_STORE borrow so closures may
            // read/write signals, access context, or construct reactive subscribers safely.
            let val = init();
            HOOK_STORE.with(|store| {
                let mut st = store.borrow_mut();
                if let Some(inst) = st.instances.get_mut(&path) {
                    if idx < inst.slots.len() {
                        inst.slots[idx] = Box::new(val.clone());
                    }
                }
            });
            Some(val)
        }
    }
}

/// Like [`use_hook_slot_cloned`], but falls back directly to `init()` when outside a
/// `#[component]` scope so non-`Clone` `FnOnce` initializers are only moved once.
pub(super) fn use_hook_slot_or_init<T: Clone + 'static>(init: impl FnOnce() -> T) -> T {
    enum Lookup<T> {
        NoScope,
        Hit(T),
        Miss(ComponentPath, usize),
    }

    let lookup = HOOK_STORE.with(|store| {
        let mut st = store.borrow_mut();
        let Some(frame) = st.active_stack.last_mut() else {
            return Lookup::NoScope;
        };
        let path = frame.path.clone();
        let idx = frame.hook_cursor;
        frame.hook_cursor += 1;

        let inst = st
            .instances
            .entry(path.clone())
            .or_insert_with(ComponentInstance::new);

        if idx < inst.slots.len() && !inst.slots[idx].is::<PendingHookSlot>() {
            let existing = inst.slots[idx]
                .downcast_ref::<T>()
                .unwrap_or_else(|| {
                    panic!(
                        "Strata Rules of Hooks violation at slot #{idx} in component `{}`: hook type mismatch across renders (avoid calling hooks conditionally).",
                        path.0
                            .last()
                            .map(|s| s.component_id.as_str())
                            .unwrap_or("<root>")
                    )
                })
                .clone();
            Lookup::Hit(existing)
        } else {
            while inst.slots.len() <= idx {
                inst.slots.push(Box::new(PendingHookSlot));
            }
            Lookup::Miss(path, idx)
        }
    });

    match lookup {
        Lookup::NoScope => init(),
        Lookup::Hit(val) => val,
        Lookup::Miss(path, idx) => {
            let val = init();
            HOOK_STORE.with(|store| {
                let mut st = store.borrow_mut();
                if let Some(inst) = st.instances.get_mut(&path) {
                    if idx < inst.slots.len() {
                        inst.slots[idx] = Box::new(val.clone());
                    }
                }
            });
            val
        }
    }
}

pub(super) fn get_stable_ref<T: 'static>(key: &str) -> Option<Ref<T>> {
    HOOK_STORE.with(|store| {
        let mut st = store.borrow_mut();
        let epoch = st.root_render_epoch;
        if let Some((last_epoch, boxed)) = st.stable_refs.get_mut(key) {
            if let Some(found) = boxed.downcast_ref::<Ref<T>>() {
                *last_epoch = epoch;
                return Some(found.clone());
            }
        }
        None
    })
}

pub(super) fn insert_stable_ref<T: 'static>(
    key: String,
    created: Ref<T>,
) -> Option<(u64, Box<dyn std::any::Any>)> {
    HOOK_STORE.with(|store| {
        let mut st = store.borrow_mut();
        let epoch = st.root_render_epoch;
        st.stable_refs.insert(key, (epoch, Box::new(created)))
    })
}

pub(super) fn alloc_hook_id() -> usize {
    HOOK_STORE.with(|store| {
        let mut st = store.borrow_mut();
        let id = st.next_hook_id;
        st.next_hook_id += 1;
        id
    })
}

// ============================================================================
// React-Style Context API (`create_context` / `provide_context` / `use_context`)
// ============================================================================

/// Typed context handle created by [`create_context`].
///
/// Provide values to descendant components either via [`provide_context`] (scoped to the
/// enclosing `#[component]`) or [`Context::provide`] (scoped to an explicit closure).
pub struct Context<T: Clone + 'static> {
    id: u64,
    default_value: Rc<T>,
}

impl<T: Clone + 'static> Clone for Context<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            default_value: Rc::clone(&self.default_value),
        }
    }
}

impl<T: Clone + std::fmt::Debug + 'static> std::fmt::Debug for Context<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("id", &self.id)
            .field("default_value", &*self.default_value)
            .finish()
    }
}

impl<T: Clone + 'static> Context<T> {
    /// Returns this context's unique identifier.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Returns a clone of the default fallback value supplied at creation time.
    pub fn default_value(&self) -> T {
        (*self.default_value).clone()
    }

    /// Provides `value` to all components evaluated within `f`, restoring the previous
    /// context value automatically even if `f` unwinds.
    pub fn provide<R>(&self, value: T, f: impl FnOnce() -> R) -> R {
        struct ContextPopGuard;
        impl Drop for ContextPopGuard {
            fn drop(&mut self) {
                let _ = CONTEXT_STACK.try_with(|stack| {
                    if let Ok(mut st) = stack.try_borrow_mut() {
                        st.pop();
                    }
                });
            }
        }

        CONTEXT_STACK.with(|stack| {
            stack.borrow_mut().push(ContextEntry {
                context_id: self.id,
                value: Box::new(value),
            });
        });
        let _guard = ContextPopGuard;
        f()
    }
}

/// Creates a new typed [`Context<T>`] with a fallback `default_value`.
pub fn create_context<T: Clone + 'static>(default_value: T) -> Context<T> {
    let id = NEXT_CONTEXT_ID.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    });
    Context {
        id,
        default_value: Rc::new(default_value),
    }
}

/// Provides `value` for `context` to all child components rendered in the remainder of the
/// current `#[component]` scope.
///
/// The provided entry is automatically popped when the enclosing `#[component]` finishes
/// rendering. Outside a `#[component]` scope, prefer [`Context::provide`].
pub fn provide_context<T: Clone + 'static>(context: &Context<T>, value: T) {
    CONTEXT_STACK.with(|stack| {
        stack.borrow_mut().push(ContextEntry {
            context_id: context.id,
            value: Box::new(value),
        });
    });
    HOOK_STORE.with(|store| {
        let mut st = store.borrow_mut();
        if let Some(frame) = st.active_stack.last_mut() {
            frame.provided_context_count += 1;
        }
    });
}

/// Reads the nearest ancestor value provided for `context`, or its default value when no
/// ancestor provider is active.
pub fn use_context<T: Clone + 'static>(context: &Context<T>) -> T {
    CONTEXT_STACK.with(|stack| {
        let stack = stack.borrow();
        for entry in stack.iter().rev() {
            if entry.context_id == context.id {
                if let Some(val) = entry.value.downcast_ref::<T>() {
                    return val.clone();
                }
            }
        }
        context.default_value()
    })
}
