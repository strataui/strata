//! Deterministic thread-local DOM timer scheduler for hover-delay, debounce, and transient UI state.
//!
//! Integrates with `AppRuntime` wakeup scheduling (`next_dom_timer_due_in` / `poll_dom_timers_at`)
//! and supports virtual clock synchronization (`set_timer_clock`) for deterministic tests.

use std::cell::RefCell;
use std::time::{Duration, Instant};

/// Opaque handle returned by [`schedule_timeout`] that can be passed to [`cancel_timeout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TimerId(u64);

impl TimerId {
    #[inline]
    pub fn raw(self) -> u64 {
        self.0
    }
}

struct PendingTimer {
    id: TimerId,
    due: Instant,
    callback: Option<Box<dyn FnOnce()>>,
}

#[derive(Default)]
struct TimerQueue {
    next_id: u64,
    clock_override: Option<Instant>,
    timers: Vec<PendingTimer>,
}

thread_local! {
    static DOM_TIMERS: RefCell<TimerQueue> = RefCell::new(TimerQueue::default());
}

#[inline]
fn current_time(queue: &TimerQueue) -> Instant {
    queue.clock_override.unwrap_or_else(Instant::now)
}

/// Overrides (or clears with `None`) the virtual clock used by [`schedule_timeout`].
///
/// Called by `AppRuntime` when its deterministic manual clock is active.
pub fn set_timer_clock(now: Option<Instant>) {
    DOM_TIMERS.with(|q| {
        q.borrow_mut().clock_override = now;
    });
}

/// Schedules a one-shot callback to run after `delay`.
pub fn schedule_timeout(delay: Duration, callback: impl FnOnce() + 'static) -> TimerId {
    DOM_TIMERS.with(|q| {
        let mut q = q.borrow_mut();
        q.next_id = q.next_id.wrapping_add(1).max(1);
        let id = TimerId(q.next_id);
        let due = current_time(&q) + delay;
        q.timers.push(PendingTimer {
            id,
            due,
            callback: Some(Box::new(callback)),
        });
        id
    })
}

/// Cancels a previously scheduled timeout if it has not yet fired.
///
/// Returns `true` if a pending timer was removed.
pub fn cancel_timeout(id: TimerId) -> bool {
    DOM_TIMERS.with(|q| {
        let mut q = q.borrow_mut();
        if let Some(pos) = q.timers.iter().position(|t| t.id == id) {
            q.timers.swap_remove(pos);
            true
        } else {
            false
        }
    })
}

/// Returns the remaining duration until the next scheduled DOM timer is due at `now`,
/// or `Duration::ZERO` if at least one timer is already due.
pub fn next_dom_timer_due_in(now: Instant) -> Option<Duration> {
    DOM_TIMERS.with(|q| {
        let q = q.borrow();
        q.timers
            .iter()
            .map(|t| t.due.saturating_duration_since(now))
            .min()
    })
}

/// Fires all DOM timers whose due instant is `<= now`, returning the number of callbacks executed.
///
/// Callbacks are invoked in `(due, id)` order outside the queue borrow so they can safely
/// schedule or cancel additional timers.
pub fn poll_dom_timers_at(now: Instant) -> usize {
    let mut ready: Vec<PendingTimer> = DOM_TIMERS.with(|q| {
        let mut q = q.borrow_mut();
        q.clock_override = q.clock_override.map(|_| now);
        let mut due_list = Vec::new();
        let mut i = 0;
        while i < q.timers.len() {
            if q.timers[i].due <= now {
                due_list.push(q.timers.swap_remove(i));
            } else {
                i += 1;
            }
        }
        due_list
    });

    if ready.is_empty() {
        return 0;
    }

    ready.sort_by_key(|t| (t.due, t.id.0));
    let mut fired = 0usize;
    for mut item in ready {
        if let Some(cb) = item.callback.take() {
            cb();
            fired += 1;
        }
    }
    fired
}

/// Returns the number of pending DOM timers on the current thread.
pub fn pending_dom_timer_count() -> usize {
    DOM_TIMERS.with(|q| q.borrow().timers.len())
}

/// Drops all pending DOM timers and clears any clock override on the current thread.
pub fn clear_dom_timers() {
    DOM_TIMERS.with(|q| {
        let mut q = q.borrow_mut();
        q.timers.clear();
        q.clock_override = None;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn test_dom_timers_due_ordering_cancel_and_nested_schedule() {
        clear_dom_timers();
        let t0 = Instant::now();
        set_timer_clock(Some(t0));

        let order = Rc::new(RefCell::new(Vec::<u32>::new()));
        let o1 = Rc::clone(&order);
        let o2 = Rc::clone(&order);
        let o3 = Rc::clone(&order);
        let o_nested = Rc::clone(&order);

        let id_cancel = schedule_timeout(Duration::from_millis(50), move || {
            o2.borrow_mut().push(999);
        });
        let _id_late = schedule_timeout(Duration::from_millis(120), move || {
            o3.borrow_mut().push(3);
        });
        let _id_early = schedule_timeout(Duration::from_millis(30), move || {
            o1.borrow_mut().push(1);
            schedule_timeout(Duration::from_millis(20), move || {
                o_nested.borrow_mut().push(2);
            });
        });

        assert!(cancel_timeout(id_cancel));
        assert!(!cancel_timeout(id_cancel));

        assert_eq!(next_dom_timer_due_in(t0), Some(Duration::from_millis(30)));
        assert_eq!(poll_dom_timers_at(t0 + Duration::from_millis(10)), 0);

        // Fires id_early at +30ms (which schedules nested timer at +30ms + 20ms = +50ms)
        assert_eq!(poll_dom_timers_at(t0 + Duration::from_millis(30)), 1);
        assert_eq!(order.borrow().as_slice(), &[1]);
        assert_eq!(
            next_dom_timer_due_in(t0 + Duration::from_millis(30)),
            Some(Duration::from_millis(20))
        );

        // Fires nested (+50ms) and late (+120ms) in chronological order
        assert_eq!(poll_dom_timers_at(t0 + Duration::from_millis(120)), 2);
        assert_eq!(order.borrow().as_slice(), &[1, 2, 3]);
        assert_eq!(pending_dom_timer_count(), 0);

        let touched = Rc::new(Cell::new(false));
        let t_flag = Rc::clone(&touched);
        schedule_timeout(Duration::from_millis(10), move || t_flag.set(true));
        clear_dom_timers();
        assert_eq!(pending_dom_timer_count(), 0);
        assert!(!touched.get());
    }
}
