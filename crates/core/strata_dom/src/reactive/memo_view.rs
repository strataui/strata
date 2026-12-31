use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::runtime::{ReactiveRuntime, SubscriberId};
use super::scope::use_hook_slot_cloned;

/// Internal attribute key stamped on the root element of a [`memo_view`] / [`use_memo_view`]
/// subtree so the runtime reconciler can verify in O(1) that an unchanged memoized panel needs
/// zero child diffing or style resolution.
pub const STRATA_MEMO_STAMP_ATTR: &str = "__strata_memo_stamp";

struct MemoViewState {
    memo_id: u64,
    sub_id: SubscriberId,
    dirty: Rc<Cell<bool>>,
    ancestors: Rc<RefCell<Vec<std::rc::Weak<Cell<bool>>>>>,
    generation: u64,
    cached: Option<crate::View>,
    deps: Option<Box<dyn std::any::Any>>,
}

impl MemoViewState {
    fn new(memo_id: u64) -> Self {
        let sub_id = ReactiveRuntime::alloc_subscriber_id();
        let dirty = Rc::new(Cell::new(true));
        let ancestors: Rc<RefCell<Vec<std::rc::Weak<Cell<bool>>>>> =
            Rc::new(RefCell::new(Vec::new()));
        let dirty_cb = dirty.clone();
        let ancestors_cb = ancestors.clone();
        ReactiveRuntime::register_subscriber(
            sub_id,
            Rc::new(RefCell::new(move || {
                dirty_cb.set(true);
                if let Ok(mut list) = ancestors_cb.try_borrow_mut() {
                    list.retain(|weak| {
                        if let Some(flag) = weak.upgrade() {
                            flag.set(true);
                            true
                        } else {
                            false
                        }
                    });
                }
            })),
        );
        Self {
            memo_id,
            sub_id,
            dirty,
            ancestors,
            generation: 0,
            cached: None,
            deps: None,
        }
    }

    fn attach_active_ancestors(&self) {
        MEMO_DIRTY_STACK.with(|stack| {
            let stack = stack.borrow();
            if stack.is_empty() {
                return;
            }
            let mut list = self.ancestors.borrow_mut();
            list.retain(|w| w.strong_count() > 0);
            for anc in stack.iter() {
                if !list.iter().any(|w| {
                    w.upgrade()
                        .is_some_and(|existing| Rc::ptr_eq(&existing, anc))
                }) {
                    list.push(Rc::downgrade(anc));
                }
            }
        });
    }

    fn stamp_view(view: &mut crate::View, memo_id: u64, generation: u64) {
        let value = format!("{memo_id}:{generation}");
        Self::stamp_blueprint(&mut view.root, &value);
    }

    fn stamp_blueprint(bp: &mut crate::NodeBlueprint, stamp_val: &str) {
        match bp {
            crate::NodeBlueprint::Element { attributes, .. } => {
                for attr in attributes.iter_mut() {
                    if let crate::Attribute::Property { key, value } = attr {
                        if key == STRATA_MEMO_STAMP_ATTR {
                            value.clear();
                            value.push_str(stamp_val);
                            return;
                        }
                    }
                }
                attributes.push(crate::Attribute::Property {
                    key: STRATA_MEMO_STAMP_ATTR.to_string(),
                    value: stamp_val.to_string(),
                });
            }
            crate::NodeBlueprint::Fragment(children) if children.len() == 1 => {
                Self::stamp_blueprint(&mut children[0], stamp_val);
            }
            _ => {}
        }
    }
}

impl Drop for MemoViewState {
    fn drop(&mut self) {
        ReactiveRuntime::unregister_subscriber(self.sub_id);
    }
}

struct MemoDirtyStackGuard;
impl Drop for MemoDirtyStackGuard {
    fn drop(&mut self) {
        let _ = MEMO_DIRTY_STACK.try_with(|stack| {
            if let Ok(mut s) = stack.try_borrow_mut() {
                s.pop();
            }
        });
    }
}

thread_local! {
    static NEXT_MEMO_VIEW_ID: Cell<u64> = const { Cell::new(1) };
    static MEMO_VIEW_CACHE: RefCell<std::collections::HashMap<String, Rc<RefCell<MemoViewState>>>> =
        RefCell::new(std::collections::HashMap::new());
    static MEMO_DIRTY_STACK: RefCell<Vec<Rc<Cell<bool>>>> = const { RefCell::new(Vec::new()) };
}

fn alloc_memo_view_id() -> u64 {
    NEXT_MEMO_VIEW_ID.with(|id| {
        let cur = id.get();
        id.set(cur.wrapping_add(1).max(1));
        cur
    })
}

fn eval_memo_view_state(
    state_rc: &Rc<RefCell<MemoViewState>>,
    force_dirty: bool,
    render: impl FnOnce() -> crate::View,
) -> crate::View {
    let (needs_eval, sub_id, dirty_flag) = {
        let st = state_rc.borrow();
        st.attach_active_ancestors();
        (
            force_dirty || st.dirty.get() || st.cached.is_none(),
            st.sub_id,
            st.dirty.clone(),
        )
    };

    if !needs_eval {
        if let Some(ref view) = state_rc.borrow().cached {
            return view.clone();
        }
    }

    ReactiveRuntime::clear_subscriber_dependencies(sub_id);
    dirty_flag.set(false);
    MEMO_DIRTY_STACK.with(|stack| stack.borrow_mut().push(dirty_flag.clone()));
    let _stack_guard = MemoDirtyStackGuard;
    let mut view = ReactiveRuntime::with_subscriber(sub_id, render);
    drop(_stack_guard);

    let mut st = state_rc.borrow_mut();
    st.generation = st.generation.wrapping_add(1);
    let memo_id = st.memo_id;
    let generation = st.generation;
    view.root.ensure_entity_ids();
    MemoViewState::stamp_view(&mut view, memo_id, generation);
    st.cached = Some(view.clone());
    view
}

/// Signal-scoped reactive subtree memoization keyed by `key`.
///
/// Tracks only the reactive [`Signal`](super::Signal) / [`Memo`](super::Memo) values read while executing `render`.
/// Subsequent calls with the same `key` return the cached [`View`](crate::View) without executing `render`
/// whenever none of the signals read inside `render` have changed, and stamp the root element
/// so the runtime reconciler can also skip unchanged subtree diffing in O(1).
pub fn memo_view(key: &str, render: impl FnOnce() -> crate::View) -> crate::View {
    let state_rc = MEMO_VIEW_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache
            .entry(key.to_string())
            .or_insert_with(|| Rc::new(RefCell::new(MemoViewState::new(alloc_memo_view_id()))))
            .clone()
    });
    eval_memo_view_state(&state_rc, false, render)
}

/// Signal- and dependency-scoped reactive subtree memoization keyed by `key`.
///
/// Re-executes `render(&deps)` only when `deps` changes (`PartialEq`) or when any reactive signal
/// read during the previous execution of `render` changes.
pub fn memo_view_with_deps<D: PartialEq + 'static>(
    key: &str,
    deps: D,
    render: impl FnOnce(&D) -> crate::View,
) -> crate::View {
    let state_rc = MEMO_VIEW_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache
            .entry(key.to_string())
            .or_insert_with(|| Rc::new(RefCell::new(MemoViewState::new(alloc_memo_view_id()))))
            .clone()
    });
    let deps_changed = {
        let st = state_rc.borrow();
        st.deps
            .as_ref()
            .and_then(|d| d.downcast_ref::<D>())
            .is_none_or(|prev| prev != &deps)
    };
    let view = eval_memo_view_state(&state_rc, deps_changed, || render(&deps));
    if deps_changed {
        state_rc.borrow_mut().deps = Some(Box::new(deps));
    }
    view
}

/// Component-scoped reactive subtree memoization hook.
///
/// Inside a `#[component]`, tracks only signals read inside `render` and caches the rendered
/// [`View`](crate::View) across parent re-renders until a tracked signal changes, automatically disposing its
/// reactive subscription when the component unmounts.
pub fn use_memo_view(render: impl FnOnce() -> crate::View) -> crate::View {
    if let Some(state_rc) =
        use_hook_slot_cloned(|| Rc::new(RefCell::new(MemoViewState::new(alloc_memo_view_id()))))
    {
        return eval_memo_view_state(&state_rc, false, render);
    }
    render()
}

/// Component-scoped signal- and dependency-tracked subtree memoization hook.
pub fn use_memo_view_with_deps<D: PartialEq + 'static>(
    deps: D,
    render: impl FnOnce(&D) -> crate::View,
) -> crate::View {
    if let Some(state_rc) =
        use_hook_slot_cloned(|| Rc::new(RefCell::new(MemoViewState::new(alloc_memo_view_id()))))
    {
        let deps_changed = {
            let st = state_rc.borrow();
            st.deps
                .as_ref()
                .and_then(|d| d.downcast_ref::<D>())
                .is_none_or(|prev| prev != &deps)
        };
        let view = eval_memo_view_state(&state_rc, deps_changed, || render(&deps));
        if deps_changed {
            state_rc.borrow_mut().deps = Some(Box::new(deps));
        }
        return view;
    }
    render(&deps)
}

/// Marks a keyed [`memo_view`] entry dirty so its next render re-evaluates unconditionally.
pub fn invalidate_memo_view(key: &str) {
    MEMO_VIEW_CACHE.with(|cache| {
        if let Some(state_rc) = cache.borrow().get(key) {
            state_rc.borrow().dirty.set(true);
        }
    });
}

/// Clears all keyed [`memo_view`] cache entries on the current thread and unregisters their
/// reactive subscriptions.
pub fn clear_memo_views() {
    MEMO_VIEW_CACHE.with(|cache| cache.borrow_mut().clear());
}
