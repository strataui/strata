use super::DialogAsyncResult;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

#[allow(dead_code)]
type DialogCompletionFn = Box<dyn FnOnce(DialogAsyncResult)>;

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
static COMPLETED: OnceLock<Mutex<VecDeque<(u64, DialogAsyncResult)>>> = OnceLock::new();

thread_local! {
    static PENDING: RefCell<HashMap<u64, DialogCompletionFn>> = RefCell::new(HashMap::new());
}

fn completed_queue() -> &'static Mutex<VecDeque<(u64, DialogAsyncResult)>> {
    COMPLETED.get_or_init(|| Mutex::new(VecDeque::new()))
}

pub fn register_callback(cb: DialogCompletionFn) -> u64 {
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    PENDING.with(|map| {
        map.borrow_mut().insert(token, cb);
    });
    token
}

pub fn deliver_result(token: u64, result: DialogAsyncResult) {
    completed_queue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push_back((token, result));
    crate::native_controls::notify_all_windows_dirty();
}

pub fn invoke_on_current_thread(token: u64, result: DialogAsyncResult) -> bool {
    let cb = PENDING.with(|map| map.borrow_mut().remove(&token));
    if let Some(f) = cb {
        f(result);
        true
    } else {
        false
    }
}

pub fn poll_current_thread() -> usize {
    let mut ready: Vec<(u64, DialogAsyncResult)> = Vec::new();
    let mut remaining: VecDeque<(u64, DialogAsyncResult)> = VecDeque::new();
    {
        let mut q = completed_queue().lock().unwrap_or_else(|e| e.into_inner());
        while let Some((token, res)) = q.pop_front() {
            let is_mine = PENDING.with(|map| map.borrow().contains_key(&token));
            if is_mine {
                ready.push((token, res));
            } else {
                remaining.push_back((token, res));
            }
        }
        *q = remaining;
    }
    let mut count = 0usize;
    for (token, res) in ready {
        if invoke_on_current_thread(token, res) {
            count += 1;
        }
    }
    count
}
