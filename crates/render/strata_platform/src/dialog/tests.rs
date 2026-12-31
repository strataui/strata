use super::{async_bridge, poll_pending_dialog_callbacks, DialogAsyncResult};
use std::path::PathBuf;
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn async_dialog_bridge_delivers_worker_result_to_ui_thread_callback() {
    let received: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
    let received_cb = Rc::clone(&received);
    let token = async_bridge::register_callback(Box::new(move |res| {
        if let DialogAsyncResult::Single(p) = res {
            *received_cb.borrow_mut() = p;
        }
    }));

    let worker = std::thread::spawn(move || {
        async_bridge::deliver_result(
            token,
            DialogAsyncResult::Single(Some(PathBuf::from("/tmp/example_scene.glb"))),
        );
    });
    worker.join().unwrap();

    assert!(received.borrow().is_none());
    let drained = poll_pending_dialog_callbacks();
    assert_eq!(drained, 1);
    assert_eq!(
        received.borrow().as_deref(),
        Some(std::path::Path::new("/tmp/example_scene.glb"))
    );
}
