//! Integration tests for `<input autofocus />` initial-mount activation and the programmatic
//! focus API (`strata_dom::request_focus_by_id`, `strata_dom::clear_focus`, `AppRuntime::focus_by_id`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use strata::prelude::*;
use strata::AppRuntime;
use strata_platform::{KeyCode, Modifiers, MouseButton, PlatformEvent};

#[test]
fn autofocus_input_receives_keyboard_events_on_initial_mount_and_does_not_steal_after_blur() {
    let typed = Rc::new(RefCell::new(String::new()));
    let keys = Rc::new(RefCell::new(Vec::<String>::new()));

    let typed_cb = Rc::clone(&typed);
    let keys_cb = Rc::clone(&keys);
    let build_view = move |label: &str| {
        let t = Rc::clone(&typed_cb);
        let k = Rc::clone(&keys_cb);
        let label = label.to_string();
        rsx! {
            <div class="w-[500px] h-[300px] flex flex-col p-4 bg-[#111827]">
                <span class="h-[24px]">{label}</span>
                <input
                    id="auto-search"
                    type="text"
                    autofocus
                    class="w-[240px] h-[32px] border border-neutral-600 focus:border-blue-500"
                    oninput={move |val: String| {
                        *t.borrow_mut() = val;
                    }}
                    onkeydown={move |ev: Event| {
                        k.borrow_mut().push(ev.key);
                    }}
                />
                <div id="outside-area" class="w-[240px] h-[80px] mt-4" />
            </div>
        }
    };

    let mut runtime = AppRuntime::new(build_view("v1"), 500.0, 300.0, 1.0);
    assert!(
        runtime.active_focus.is_some(),
        "<input autofocus /> must activate active_focus on initial mount"
    );
    assert!(
        runtime.current_focus_path.is_some(),
        "<input autofocus /> must populate current_focus_path on initial mount"
    );
    assert_eq!(
        runtime
            .active_focus
            .as_ref()
            .and_then(|f| f.input_id.as_deref()),
        Some("auto-search")
    );

    // Immediately type & send navigation keys without any mouse click.
    assert!(runtime.step_event(&PlatformEvent::ReceivedCharacter('h')));
    assert!(runtime.step_event(&PlatformEvent::ReceivedCharacter('i')));
    assert!(runtime.step_event(&PlatformEvent::KeyDown {
        key: KeyCode::ArrowDown,
        modifiers: Modifiers::default(),
    }));
    assert_eq!(typed.borrow().as_str(), "hi");
    assert!(
        keys.borrow().iter().any(|k| k == "ArrowDown"),
        "onkeydown on autofocused input must receive ArrowDown without clicking first"
    );

    // Click outside to blur the input.
    runtime.step_event(&PlatformEvent::MouseDown {
        button: MouseButton::Left,
        x: 350.0,
        y: 250.0,
    });
    runtime.step_event(&PlatformEvent::MouseUp {
        button: MouseButton::Left,
        x: 350.0,
        y: 250.0,
    });
    assert!(
        runtime.active_focus.is_none(),
        "clicking outside must blur the autofocused input"
    );

    // Trigger an unrelated view update while the autofocused input remains mounted.
    runtime.update_view(build_view("v2"));
    assert!(
        runtime.active_focus.is_none(),
        "autofocus must NOT steal focus back on subsequent view updates once already mounted"
    );
}

#[test]
fn autofocus_re_focuses_when_overlay_unmounts_and_remounts() {
    let blur_count = Rc::new(Cell::new(0usize));

    let blur_cb = Rc::clone(&blur_count);
    let build_view = move |open: bool| {
        let b = Rc::clone(&blur_cb);
        rsx! {
            <div class="w-[500px] h-[300px] flex flex-col bg-[#111827]">
                <div class="h-[40px]">"Host Content"</div>
                {if open {
                    let b_inner = Rc::clone(&b);
                    rsx! {
                        <div data-portal="true" class="fixed top-[40px] left-[40px] w-[300px] h-[100px] bg-[#1f2937]">
                            <input
                                id="palette-input"
                                type="text"
                                autofocus
                                class="w-[260px] h-[32px]"
                                onblur={move |_| {
                                    b_inner.set(b_inner.get() + 1);
                                }}
                            />
                        </div>
                    }
                } else {
                    rsx! { <></> }
                }}
            </div>
        }
    };

    let mut runtime = AppRuntime::new(build_view(false), 500.0, 300.0, 1.0);
    assert!(runtime.active_focus.is_none());

    // Open overlay -> newly mounted autofocus input activates immediately.
    runtime.update_view(build_view(true));
    assert_eq!(
        runtime
            .active_focus
            .as_ref()
            .and_then(|f| f.input_id.as_deref()),
        Some("palette-input")
    );
    runtime.step_event(&PlatformEvent::ReceivedCharacter('q'));
    assert_eq!(runtime.active_focus.as_ref().unwrap().state.text.get(), "q");

    // Close overlay -> unmounted input blurs cleanly and clears active_focus.
    runtime.update_view(build_view(false));
    assert!(
        runtime.active_focus.is_none(),
        "unmounting the focused input must clear active_focus"
    );
    assert_eq!(blur_count.get(), 1);

    // Re-open overlay -> newly remounted autofocus input activates again.
    runtime.update_view(build_view(true));
    assert_eq!(
        runtime
            .active_focus
            .as_ref()
            .and_then(|f| f.input_id.as_deref()),
        Some("palette-input"),
        "remounting an autofocus input after unmount must focus it again"
    );
}

#[test]
fn programmatic_focus_by_id_deferred_mount_and_clear_focus() {
    let _ = strata_dom::take_pending_focus_commands();
    let _ = strata_dom::reactive::take_dirty_signals();

    let open = Signal::new(false);
    let open_click = open.clone();
    let render = move || {
        let is_open = open.get();
        let oc = open_click.clone();
        rsx! {
            <div class="w-[500px] h-[320px] flex flex-col gap-2 p-4 bg-[#111827]">
                <button
                    id="open-btn"
                    class="w-[140px] h-[32px]"
                    onclick={move |_| {
                        oc.set(true);
                        request_focus_by_id("deferred-input");
                    }}
                >
                    "Open Rename"
                </button>
                <input id="existing-input" type="text" class="w-[200px] h-[32px]" />
                {if is_open {
                    rsx! {
                        <div class="flex flex-col gap-1">
                            <input id="auto-sibling" type="text" autofocus class="w-[200px] h-[32px]" />
                            <input id="deferred-input" type="text" class="w-[200px] h-[32px]" />
                        </div>
                    }
                } else {
                    rsx! { <></> }
                }}
            </div>
        }
    };

    let mut runtime = AppRuntime::from_root(&render, 500.0, 320.0, 1.0);
    assert!(runtime.active_focus.is_none());

    // 1. Focus an already-mounted input via deferred strata_dom::request_focus_by_id + rebuild_layout_tree.
    request_focus_by_id("existing-input");
    runtime.rebuild_layout_tree();
    assert_eq!(
        runtime
            .active_focus
            .as_ref()
            .and_then(|f| f.input_id.as_deref()),
        Some("existing-input")
    );
    runtime.step_event(&PlatformEvent::ReceivedCharacter('a'));
    assert_eq!(runtime.active_focus.as_ref().unwrap().state.text.get(), "a");

    // 2. Click button that sets a reactive signal AND requests focus on a not-yet-mounted input
    //    (alongside an autofocus sibling — explicit request_focus_by_id must win!).
    let btn_rect = runtime
        .query_element_rect("open-btn")
        .expect("open-btn rect");
    runtime.step_event(&PlatformEvent::MouseDown {
        button: MouseButton::Left,
        x: btn_rect.x + 10.0,
        y: btn_rect.y + 10.0,
    });
    runtime.step_event(&PlatformEvent::MouseUp {
        button: MouseButton::Left,
        x: btn_rect.x + 10.0,
        y: btn_rect.y + 10.0,
    });
    assert!(strata_dom::reactive::has_dirty_signals());
    let _ = strata_dom::reactive::take_dirty_signals();

    runtime.update_root(&render);
    assert_eq!(
        runtime
            .active_focus
            .as_ref()
            .and_then(|f| f.input_id.as_deref()),
        Some("deferred-input"),
        "request_focus_by_id queued before mount must survive rebuild and take precedence over autofocus"
    );
    runtime.step_event(&PlatformEvent::ReceivedCharacter('z'));
    assert_eq!(runtime.active_focus.as_ref().unwrap().state.text.get(), "z");

    // 3. Clear focus programmatically via strata_dom::clear_focus().
    clear_focus();
    runtime.rebuild_layout_tree();
    assert!(runtime.active_focus.is_none());
    assert!(runtime.current_focus_path.is_none());
}
