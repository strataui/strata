use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

pub type SignalId = usize;
pub type ScopeId = usize;

/// Generational subscriber identifier preventing stale-reference memory leaks and ABA hazards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubscriberId {
    pub index: u32,
    pub generation: u32,
}

impl std::fmt::Display for SubscriberId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:v{}", self.index, self.generation)
    }
}

thread_local! {
    pub(super) static RUNTIME: ReactiveRuntime = ReactiveRuntime::new();
}

pub type SubscriberCallback = Rc<RefCell<dyn FnMut()>>;

/// Per-signal read/write/subscriber telemetry entry for DevTools and rebuild attribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalTelemetryEntry {
    pub signal_id: SignalId,
    pub name: String,
    pub read_count: u64,
    pub write_count: u64,
    pub subscriber_count: usize,
    pub is_dirty: bool,
}

/// Live snapshot of the thread-local reactive signal graph and read/write activity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReactiveTelemetrySnapshot {
    pub active_signals: usize,
    pub active_subscribers: usize,
    pub total_reads: u64,
    pub total_writes: u64,
    pub total_flushes: u64,
    pub cycle_guard_trips: u64,
    pub dirty_signal_names: Vec<String>,
    pub signals: Vec<SignalTelemetryEntry>,
    pub edges: Vec<(SignalId, SubscriberId)>,
}

/// Central thread-local reactive graph coordinator.
pub struct ReactiveRuntime {
    pub(super) current_subscriber: Cell<Option<SubscriberId>>,
    evaluating_subscribers: RefCell<Vec<SubscriberId>>,
    signal_subscribers: RefCell<BTreeMap<SignalId, BTreeSet<SubscriberId>>>,
    subscriber_signals: RefCell<BTreeMap<SubscriberId, BTreeSet<SignalId>>>,
    signal_producer: RefCell<BTreeMap<SignalId, SubscriberId>>,
    subscriber_ranks: RefCell<BTreeMap<SubscriberId, usize>>,
    subscribers: RefCell<BTreeMap<SubscriberId, SubscriberCallback>>,
    pending_subscribers: RefCell<BTreeSet<(usize, SubscriberId)>>,
    subscriber_generations: RefCell<Vec<u32>>,
    free_subscriber_indices: RefCell<Vec<u32>>,
    batch_depth: Cell<usize>,
    dirty_signals: Cell<bool>,
    dirty_signal_ids: RefCell<Vec<SignalId>>,
    signal_names: RefCell<BTreeMap<SignalId, String>>,
    signal_read_counts: RefCell<BTreeMap<SignalId, u64>>,
    signal_write_counts: RefCell<BTreeMap<SignalId, u64>>,
    total_reads: Cell<u64>,
    total_writes: Cell<u64>,
    total_flushes: Cell<u64>,
    cycle_guard_trips: Cell<u64>,
    next_signal_id: Cell<SignalId>,
    next_scope_id: Cell<ScopeId>,
}

impl ReactiveRuntime {
    fn new() -> Self {
        Self {
            current_subscriber: Cell::new(None),
            evaluating_subscribers: RefCell::new(Vec::new()),
            signal_subscribers: RefCell::new(BTreeMap::new()),
            subscriber_signals: RefCell::new(BTreeMap::new()),
            signal_producer: RefCell::new(BTreeMap::new()),
            subscriber_ranks: RefCell::new(BTreeMap::new()),
            subscribers: RefCell::new(BTreeMap::new()),
            pending_subscribers: RefCell::new(BTreeSet::new()),
            subscriber_generations: RefCell::new(Vec::new()),
            free_subscriber_indices: RefCell::new(Vec::new()),
            batch_depth: Cell::new(0),
            dirty_signals: Cell::new(false),
            dirty_signal_ids: RefCell::new(Vec::new()),
            signal_names: RefCell::new(BTreeMap::new()),
            signal_read_counts: RefCell::new(BTreeMap::new()),
            signal_write_counts: RefCell::new(BTreeMap::new()),
            total_reads: Cell::new(0),
            total_writes: Cell::new(0),
            total_flushes: Cell::new(0),
            cycle_guard_trips: Cell::new(0),
            next_signal_id: Cell::new(1),
            next_scope_id: Cell::new(1),
        }
    }

    pub fn alloc_signal_id() -> SignalId {
        RUNTIME.with(|rt| {
            let id = rt.next_signal_id.get();
            rt.next_signal_id.set(id + 1);
            id
        })
    }

    pub fn alloc_subscriber_id() -> SubscriberId {
        RUNTIME.with(|rt| {
            let mut free = rt.free_subscriber_indices.borrow_mut();
            let mut gens = rt.subscriber_generations.borrow_mut();
            if let Some(idx) = free.pop() {
                let gen = gens[idx as usize];
                SubscriberId {
                    index: idx,
                    generation: gen,
                }
            } else {
                let idx = gens.len() as u32;
                gens.push(1);
                SubscriberId {
                    index: idx,
                    generation: 1,
                }
            }
        })
    }

    pub fn is_subscriber_alive(sub_id: SubscriberId) -> bool {
        RUNTIME
            .try_with(|rt| {
                if let Ok(gens) = rt.subscriber_generations.try_borrow() {
                    if let Some(&gen) = gens.get(sub_id.index as usize) {
                        return gen == sub_id.generation;
                    }
                }
                false
            })
            .unwrap_or(false)
    }

    pub fn active_subscriber_count() -> usize {
        RUNTIME
            .try_with(|rt| rt.subscribers.try_borrow().map(|s| s.len()).unwrap_or(0))
            .unwrap_or(0)
    }

    pub fn signal_subscription_count(signal_id: SignalId) -> usize {
        RUNTIME
            .try_with(|rt| {
                rt.signal_subscribers
                    .try_borrow()
                    .ok()
                    .and_then(|ss| ss.get(&signal_id).map(|s| s.len()))
                    .unwrap_or(0)
            })
            .unwrap_or(0)
    }

    pub fn alloc_scope_id() -> ScopeId {
        RUNTIME.with(|rt| {
            let id = rt.next_scope_id.get();
            rt.next_scope_id.set(id + 1);
            id
        })
    }

    pub fn has_dirty_signals() -> bool {
        RUNTIME
            .try_with(|rt| rt.dirty_signals.get())
            .unwrap_or(false)
    }

    pub fn take_dirty_signals() -> bool {
        RUNTIME
            .try_with(|rt| {
                if let Ok(mut dirty_ids) = rt.dirty_signal_ids.try_borrow_mut() {
                    dirty_ids.clear();
                }
                rt.dirty_signals.replace(false)
            })
            .unwrap_or(false)
    }

    pub fn set_signal_name(signal_id: SignalId, name: impl Into<String>) {
        let name = name.into();
        let _ = RUNTIME.try_with(|rt| {
            if let Ok(mut names) = rt.signal_names.try_borrow_mut() {
                names.insert(signal_id, name);
            }
        });
    }

    pub fn signal_name(signal_id: SignalId) -> String {
        RUNTIME
            .try_with(|rt| {
                rt.signal_names
                    .try_borrow()
                    .ok()
                    .and_then(|names| names.get(&signal_id).cloned())
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| format!("signal_{signal_id}"))
    }

    pub fn peek_dirty_signal_names() -> Vec<String> {
        RUNTIME
            .try_with(|rt| {
                let ids = rt
                    .dirty_signal_ids
                    .try_borrow()
                    .map(|v| v.clone())
                    .unwrap_or_default();
                let names = rt.signal_names.try_borrow().ok();
                ids.into_iter()
                    .map(|id| {
                        names
                            .as_ref()
                            .and_then(|m| m.get(&id).cloned())
                            .unwrap_or_else(|| format!("signal_{id}"))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn take_dirty_signal_names() -> Vec<String> {
        RUNTIME
            .try_with(|rt| {
                rt.dirty_signals.set(false);
                let ids = if let Ok(mut dirty_ids) = rt.dirty_signal_ids.try_borrow_mut() {
                    std::mem::take(&mut *dirty_ids)
                } else {
                    Vec::new()
                };
                let names = rt.signal_names.try_borrow().ok();
                ids.into_iter()
                    .map(|id| {
                        names
                            .as_ref()
                            .and_then(|m| m.get(&id).cloned())
                            .unwrap_or_else(|| format!("signal_{id}"))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn telemetry_snapshot() -> ReactiveTelemetrySnapshot {
        RUNTIME
            .try_with(|rt| {
                let names = rt.signal_names.try_borrow().ok();
                let reads = rt.signal_read_counts.try_borrow().ok();
                let writes = rt.signal_write_counts.try_borrow().ok();
                let sig_subs = rt.signal_subscribers.try_borrow().ok();
                let dirty_ids: BTreeSet<SignalId> = rt
                    .dirty_signal_ids
                    .try_borrow()
                    .map(|v| v.iter().copied().collect())
                    .unwrap_or_default();

                let mut known_ids: BTreeSet<SignalId> = BTreeSet::new();
                if let Some(ref m) = names {
                    known_ids.extend(m.keys().copied());
                }
                if let Some(ref m) = reads {
                    known_ids.extend(m.keys().copied());
                }
                if let Some(ref m) = writes {
                    known_ids.extend(m.keys().copied());
                }
                if let Some(ref m) = sig_subs {
                    known_ids.extend(m.keys().copied());
                }

                let mut signals = Vec::with_capacity(known_ids.len());
                for id in known_ids {
                    let name = names
                        .as_ref()
                        .and_then(|m| m.get(&id).cloned())
                        .unwrap_or_else(|| format!("signal_{id}"));
                    let read_count = reads
                        .as_ref()
                        .and_then(|m| m.get(&id).copied())
                        .unwrap_or(0);
                    let write_count = writes
                        .as_ref()
                        .and_then(|m| m.get(&id).copied())
                        .unwrap_or(0);
                    let subscriber_count = sig_subs
                        .as_ref()
                        .and_then(|m| m.get(&id).map(|s| s.len()))
                        .unwrap_or(0);
                    signals.push(SignalTelemetryEntry {
                        signal_id: id,
                        name,
                        read_count,
                        write_count,
                        subscriber_count,
                        is_dirty: dirty_ids.contains(&id),
                    });
                }
                signals.sort_by(|a, b| {
                    b.write_count
                        .cmp(&a.write_count)
                        .then_with(|| b.read_count.cmp(&a.read_count))
                        .then_with(|| a.signal_id.cmp(&b.signal_id))
                });

                let mut edges = Vec::new();
                if let Some(ref m) = sig_subs {
                    for (&sig_id, subs) in m.iter() {
                        for &sub in subs {
                            edges.push((sig_id, sub));
                        }
                    }
                }

                let dirty_signal_names = dirty_ids
                    .iter()
                    .map(|id| {
                        names
                            .as_ref()
                            .and_then(|m| m.get(id).cloned())
                            .unwrap_or_else(|| format!("signal_{id}"))
                    })
                    .collect();

                let active_subscribers = rt.subscribers.try_borrow().map(|s| s.len()).unwrap_or(0);

                ReactiveTelemetrySnapshot {
                    active_signals: signals.len(),
                    active_subscribers,
                    total_reads: rt.total_reads.get(),
                    total_writes: rt.total_writes.get(),
                    total_flushes: rt.total_flushes.get(),
                    cycle_guard_trips: rt.cycle_guard_trips.get(),
                    dirty_signal_names,
                    signals,
                    edges,
                }
            })
            .unwrap_or_default()
    }

    pub fn mark_dirty() {
        let _ = RUNTIME.try_with(|rt| rt.dirty_signals.set(true));
    }

    pub fn push_evaluating(sub_id: SubscriberId) -> bool {
        RUNTIME.with(|rt| {
            if let Ok(mut stack) = rt.evaluating_subscribers.try_borrow_mut() {
                if stack.contains(&sub_id) {
                    false
                } else {
                    stack.push(sub_id);
                    true
                }
            } else {
                false
            }
        })
    }

    pub fn pop_evaluating(sub_id: SubscriberId) {
        let _ = RUNTIME.try_with(|rt| {
            if let Ok(mut stack) = rt.evaluating_subscribers.try_borrow_mut() {
                if let Some(pos) = stack.iter().rposition(|&id| id == sub_id) {
                    stack.remove(pos);
                }
            }
        });
    }

    pub fn is_evaluating(sub_id: SubscriberId) -> bool {
        RUNTIME
            .try_with(|rt| {
                rt.evaluating_subscribers
                    .try_borrow()
                    .map(|stack| stack.contains(&sub_id))
                    .unwrap_or(false)
            })
            .unwrap_or(false)
    }

    pub fn register_signal_producer(signal_id: SignalId, sub_id: SubscriberId) {
        RUNTIME.with(|rt| {
            if let Ok(mut map) = rt.signal_producer.try_borrow_mut() {
                map.insert(signal_id, sub_id);
            }
        });
    }

    pub fn track(signal_id: SignalId) {
        RUNTIME.with(|rt| {
            rt.total_reads.set(rt.total_reads.get().wrapping_add(1));
            if let Ok(mut reads) = rt.signal_read_counts.try_borrow_mut() {
                let c = reads.entry(signal_id).or_insert(0);
                *c = c.wrapping_add(1);
            }
            if let Some(sub_id) = rt.current_subscriber.get() {
                if let Ok(mut sig_subs) = rt.signal_subscribers.try_borrow_mut() {
                    sig_subs.entry(signal_id).or_default().insert(sub_id);
                }
                if let Ok(mut sub_sigs) = rt.subscriber_signals.try_borrow_mut() {
                    sub_sigs.entry(sub_id).or_default().insert(signal_id);
                }

                // If this signal is produced by an upstream subscriber, update current subscriber's topological rank
                let producer_id = if let Ok(producers) = rt.signal_producer.try_borrow() {
                    producers.get(&signal_id).copied()
                } else {
                    None
                };

                if let Some(producer) = producer_id {
                    let producer_rank = if let Ok(ranks) = rt.subscriber_ranks.try_borrow() {
                        ranks.get(&producer).copied().unwrap_or(0)
                    } else {
                        0
                    };
                    if let Ok(mut ranks) = rt.subscriber_ranks.try_borrow_mut() {
                        let current_rank = ranks.entry(sub_id).or_insert(0);
                        if *current_rank <= producer_rank {
                            *current_rank = producer_rank + 1;
                        }
                    }
                }
            }
        });
    }

    pub fn untrack<R>(f: impl FnOnce() -> R) -> R {
        RUNTIME.with(|rt| {
            let prev = rt.current_subscriber.replace(None);
            let res = f();
            rt.current_subscriber.set(prev);
            res
        })
    }

    /// Runs `f` with `sub_id` installed as the active reactive subscriber, restoring any prior
    /// subscriber even if `f` unwinds.
    pub fn with_subscriber<R>(sub_id: SubscriberId, f: impl FnOnce() -> R) -> R {
        struct SubGuard(Option<SubscriberId>);
        impl Drop for SubGuard {
            fn drop(&mut self) {
                let _ = RUNTIME.try_with(|rt| rt.current_subscriber.set(self.0));
            }
        }
        let prev = RUNTIME.with(|rt| rt.current_subscriber.replace(Some(sub_id)));
        let _guard = SubGuard(prev);
        f()
    }

    pub fn register_subscriber(sub_id: SubscriberId, runner: Rc<RefCell<dyn FnMut()>>) {
        RUNTIME.with(|rt| {
            if let Ok(mut subs) = rt.subscribers.try_borrow_mut() {
                subs.insert(sub_id, runner);
            }
        });
    }

    pub fn clear_subscriber_dependencies(sub_id: SubscriberId) {
        let _ = RUNTIME.try_with(|rt| {
            let signals = if let Ok(mut sub_signals) = rt.subscriber_signals.try_borrow_mut() {
                sub_signals.remove(&sub_id)
            } else {
                None
            };
            if let Some(signals) = signals {
                if let Ok(mut sig_subs) = rt.signal_subscribers.try_borrow_mut() {
                    let mut empty_signals = Vec::new();
                    for sig in signals {
                        if let Some(subs) = sig_subs.get_mut(&sig) {
                            subs.remove(&sub_id);
                            if subs.is_empty() {
                                empty_signals.push(sig);
                            }
                        }
                    }
                    for sig in empty_signals {
                        sig_subs.remove(&sig);
                    }
                }
            }
        });
    }

    pub fn unregister_subscriber(sub_id: SubscriberId) {
        let was_valid = RUNTIME
            .try_with(|rt| {
                if let Ok(gens) = rt.subscriber_generations.try_borrow() {
                    if let Some(&gen) = gens.get(sub_id.index as usize) {
                        gen == sub_id.generation
                    } else {
                        false
                    }
                } else {
                    false
                }
            })
            .unwrap_or(false);

        if !was_valid {
            return;
        }

        Self::clear_subscriber_dependencies(sub_id);

        let removed = RUNTIME
            .try_with(|rt| {
                if let Ok(mut ranks) = rt.subscriber_ranks.try_borrow_mut() {
                    if let Some(rank) = ranks.remove(&sub_id) {
                        if let Ok(mut pending) = rt.pending_subscribers.try_borrow_mut() {
                            pending.remove(&(rank, sub_id));
                        }
                    }
                }
                if let Ok(mut producers) = rt.signal_producer.try_borrow_mut() {
                    producers.retain(|_, &mut prod_sub| prod_sub != sub_id);
                }
                if let Ok(mut gens) = rt.subscriber_generations.try_borrow_mut() {
                    if let Some(gen) = gens.get_mut(sub_id.index as usize) {
                        *gen = gen.wrapping_add(1);
                    }
                }
                if let Ok(mut free) = rt.free_subscriber_indices.try_borrow_mut() {
                    free.push(sub_id.index);
                }
                if let Ok(mut evaluating) = rt.evaluating_subscribers.try_borrow_mut() {
                    evaluating.retain(|&id| id != sub_id);
                }
                if let Ok(mut subs) = rt.subscribers.try_borrow_mut() {
                    subs.remove(&sub_id)
                } else {
                    None
                }
            })
            .ok()
            .flatten();
        drop(removed);
    }

    pub fn notify(signal_id: SignalId) {
        let _ = RUNTIME.try_with(|rt| {
            rt.dirty_signals.set(true);
            rt.total_writes.set(rt.total_writes.get().wrapping_add(1));
            if let Ok(mut writes) = rt.signal_write_counts.try_borrow_mut() {
                let c = writes.entry(signal_id).or_insert(0);
                *c = c.wrapping_add(1);
            }
            if let Ok(mut dirty_ids) = rt.dirty_signal_ids.try_borrow_mut() {
                if dirty_ids.len() < 64 && !dirty_ids.contains(&signal_id) {
                    dirty_ids.push(signal_id);
                }
            }
            let mut stale_subs: Option<Vec<SubscriberId>> = None;

            if let Ok(sig_subs) = rt.signal_subscribers.try_borrow() {
                if let Some(subs_set) = sig_subs.get(&signal_id) {
                    if subs_set.is_empty() {
                        return;
                    }
                    let gens = rt.subscriber_generations.try_borrow().ok();
                    let ranks = rt.subscriber_ranks.try_borrow().ok();
                    if let Ok(mut pending) = rt.pending_subscribers.try_borrow_mut() {
                        for &sub in subs_set {
                            let is_alive = if let Some(ref g) = gens {
                                g.get(sub.index as usize).copied() == Some(sub.generation)
                            } else {
                                true
                            };
                            if is_alive {
                                let rank = ranks
                                    .as_ref()
                                    .and_then(|r| r.get(&sub).copied())
                                    .unwrap_or(0);
                                pending.insert((rank, sub));
                            } else {
                                stale_subs.get_or_insert_with(Vec::new).push(sub);
                            }
                        }
                    }
                } else {
                    return;
                }
            } else {
                return;
            }

            // Evict stale subscriptions automatically only when stale subscribers are encountered
            if let Some(stale_list) = stale_subs {
                if let Ok(mut sig_subs) = rt.signal_subscribers.try_borrow_mut() {
                    if let Some(subs_set) = sig_subs.get_mut(&signal_id) {
                        for stale in stale_list {
                            subs_set.remove(&stale);
                        }
                        if subs_set.is_empty() {
                            sig_subs.remove(&signal_id);
                        }
                    }
                }
            }

            if rt.batch_depth.get() == 0 {
                Self::flush();
            }
        });
    }

    pub fn batch<R>(f: impl FnOnce() -> R) -> R {
        RUNTIME.with(|rt| {
            let depth = rt.batch_depth.get();
            rt.batch_depth.set(depth + 1);

            let res = f();

            rt.batch_depth.set(depth);
            if depth == 0 {
                Self::flush();
            }
            res
        })
    }

    pub fn flush() {
        RUNTIME.with(|rt| {
            let mut loop_count: usize = 0;
            let mut ran_any = false;
            let mut run_counts: Option<std::collections::HashMap<SubscriberId, usize>> = None;
            const MAX_RUNS_PER_SUBSCRIBER: usize = 50;

            loop {
                let next_sub = {
                    let mut pending = if let Ok(p) = rt.pending_subscribers.try_borrow_mut() {
                        p
                    } else {
                        break;
                    };
                    if let Some(&(rank, sub_id)) = pending.iter().next() {
                        pending.remove(&(rank, sub_id));
                        Some(sub_id)
                    } else {
                        None
                    }
                };

                let sub_id = match next_sub {
                    Some(id) => id,
                    None => break,
                };

                if !Self::is_subscriber_alive(sub_id) {
                    continue;
                }

                loop_count += 1;
                if loop_count > 64 {
                    let map = run_counts.get_or_insert_with(std::collections::HashMap::new);
                    let count = map.entry(sub_id).or_insert(0);
                    *count += 1;
                    if *count > MAX_RUNS_PER_SUBSCRIBER {
                        rt.cycle_guard_trips
                            .set(rt.cycle_guard_trips.get().wrapping_add(1));
                        eprintln!(
                            "Strata Reactive Guard: Subscriber {} exceeded maximum recursive executions (possible circular dependency).",
                            sub_id
                        );
                        continue;
                    }
                }

                let runner = {
                    if let Ok(subs) = rt.subscribers.try_borrow() {
                        subs.get(&sub_id).cloned()
                    } else {
                        None
                    }
                };

                if let Some(runner) = runner {
                    ran_any = true;
                    Self::clear_subscriber_dependencies(sub_id);
                    let prev = rt.current_subscriber.replace(Some(sub_id));
                    if let Ok(mut r) = runner.try_borrow_mut() {
                        (*r)();
                    }
                    rt.current_subscriber.set(prev);
                }
            }
            if ran_any {
                rt.total_flushes.set(rt.total_flushes.get().wrapping_add(1));
            }
        });
    }
}

pub fn batch<R>(f: impl FnOnce() -> R) -> R {
    ReactiveRuntime::batch(f)
}

pub fn untrack<R>(f: impl FnOnce() -> R) -> R {
    ReactiveRuntime::untrack(f)
}

pub fn has_dirty_signals() -> bool {
    ReactiveRuntime::has_dirty_signals()
}

pub fn take_dirty_signals() -> bool {
    ReactiveRuntime::take_dirty_signals()
}

pub fn mark_dirty() {
    ReactiveRuntime::mark_dirty()
}

pub fn set_signal_name(signal_id: SignalId, name: impl Into<String>) {
    ReactiveRuntime::set_signal_name(signal_id, name);
}

pub fn signal_name(signal_id: SignalId) -> String {
    ReactiveRuntime::signal_name(signal_id)
}

pub fn peek_dirty_signal_names() -> Vec<String> {
    ReactiveRuntime::peek_dirty_signal_names()
}

pub fn take_dirty_signal_names() -> Vec<String> {
    ReactiveRuntime::take_dirty_signal_names()
}

pub fn reactive_telemetry_snapshot() -> ReactiveTelemetrySnapshot {
    ReactiveRuntime::telemetry_snapshot()
}
