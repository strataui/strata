//! Integration tests covering MCP double-click & DOM metadata inspection,
//! OS file drag-and-drop hover/bounds safety, `<img src="file://...">` + CSS `object-fit`,
//! and secondary `<Canvas3D>` built-in pointer/wheel 3D-dirty signaling.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::json;
use strata::mcp_bridge::{execute_mcp_command_with_hook, execute_mcp_command_with_outcome};
use strata::prelude::*;
use strata::runtime::AppRuntime;
use strata_dom::{Event, View};
use strata_platform::{MouseButton, PlatformEvent};
use strata_render::compositor::DrawCommand;
use strata_render::scene3d::{RetainedCameraUniforms, RetainedScene3D, Scene3D};
use strata_style::ObjectFit;

#[test]
fn test_mcp_mouse_click_count2_and_mouse_double_click_emit_dblclick() {
    let click_count = Rc::new(Cell::new(0u32));
    let dblclick_count = Rc::new(Cell::new(0u32));
    let cc = Rc::clone(&click_count);
    let dc = Rc::clone(&dblclick_count);

    let mut rt = AppRuntime::new(
        rsx! {
            <div class="w-[400px] h-[200px]">
                <button
                    id="dbl-target"
                    class="w-[140px] h-[50px]"
                    onclick={move |_| cc.set(cc.get() + 1)}
                    ondblclick={move |_| dc.set(dc.get() + 1)}
                >
                    "Open Item"
                </button>
            </div>
        },
        400.0,
        200.0,
        1.0,
    );
    rt.tick_frame();

    // 1. mouse_click(count=2) must fire both onclick (x2) and ondblclick (x1)
    //    and forward PlatformEvent::DoubleClick to the host event hook.
    let mut hook_dblclicks = 0u32;
    let (res, _outcome) = execute_mcp_command_with_hook(
        &mut rt,
        "mouse_click",
        json!({ "x": 60.0, "y": 25.0, "button": "left", "count": 2 }),
        &mut |ev, _rt| {
            if matches!(ev, PlatformEvent::DoubleClick { .. }) {
                hook_dblclicks += 1;
            }
            false
        },
    );
    assert!(res.is_ok(), "mouse_click(count=2) failed: {res:?}");
    assert_eq!(click_count.get(), 2, "count=2 must dispatch two clicks");
    assert_eq!(
        dblclick_count.get(),
        1,
        "mouse_click(count=2) must emit EventType::DblClick"
    );
    assert_eq!(
        hook_dblclicks, 1,
        "mouse_click(count=2) must notify user_event_hook with PlatformEvent::DoubleClick"
    );

    // 2. Dedicated mouse_double_click RPC must also emit EventType::DblClick.
    let (res2, _) = execute_mcp_command_with_outcome(
        &mut rt,
        "mouse_double_click",
        json!({ "x": 60.0, "y": 25.0, "button": "left" }),
    );
    assert!(res2.is_ok(), "mouse_double_click failed: {res2:?}");
    assert_eq!(
        dblclick_count.get(),
        2,
        "mouse_double_click RPC must emit EventType::DblClick"
    );
}

#[test]
fn test_mcp_inspect_element_exposes_id_title_aria_label_and_data_attrs() {
    let mut rt = AppRuntime::new(
        rsx! {
            <div class="w-[400px] h-[200px] flex flex-row">
                <button
                    id="terminal-clear-btn"
                    title="Clear Terminal Output"
                    aria-label="Clear Terminal"
                    data-terminal-pane="pane-primary"
                    data-testid="btn-clear"
                    class="w-[160px] h-[44px] cursor-pointer"
                >
                    "Clear"
                </button>
            </div>
        },
        400.0,
        200.0,
        1.0,
    );
    rt.tick_frame();

    // Hit the inner text region of the button; metadata should resolve from the enclosing element.
    let (res, _) = execute_mcp_command_with_outcome(
        &mut rt,
        "inspect_element",
        json!({ "x": 20.0, "y": 20.0 }),
    );
    let val = res.expect("inspect_element must succeed");
    assert_eq!(val["element_id"], json!("terminal-clear-btn"));
    assert_eq!(val["title"], json!("Clear Terminal Output"));
    assert_eq!(val["aria_label"], json!("Clear Terminal"));
    assert_eq!(val["data"]["data-terminal-pane"], json!("pane-primary"));
    assert_eq!(val["data"]["data-testid"], json!("btn-clear"));
}

#[test]
fn test_os_file_drag_hover_events_and_no_out_of_bounds_drop_fallback() {
    let events: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let dropped_paths: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));

    let ev_enter = Rc::clone(&events);
    let ev_over = Rc::clone(&events);
    let ev_leave = Rc::clone(&events);
    let ev_drop = Rc::clone(&events);
    let paths_drop = Rc::clone(&dropped_paths);

    let mut rt = AppRuntime::new(
        rsx! {
            <div class="flex flex-row w-[400px] h-[200px]">
                <div
                    id="drop-zone"
                    class="w-[150px] h-[150px]"
                    ondragenter={move |_| ev_enter.borrow_mut().push("enter".to_string())}
                    ondragover={move |e: Event| {
                        e.prevent_default();
                        ev_over.borrow_mut().push(format!("over:{:.0},{:.0}", e.client_x, e.client_y));
                    }}
                    ondragleave={move |_| ev_leave.borrow_mut().push("leave".to_string())}
                    ondrop={move |e: Event| {
                        ev_drop.borrow_mut().push("drop".to_string());
                        if let Some(d) = e.data {
                            paths_drop.borrow_mut().push(d);
                        }
                    }}
                >
                    "Drop Files Here"
                </div>
                <div id="viewport-area" class="w-[250px] h-[200px]">
                    "3D Viewport (No Drop Listener)"
                </div>
            </div>
        },
        400.0,
        200.0,
        1.0,
    );
    rt.tick_frame();

    // 1. Hovering outside the drop zone must not fire enter/over/leave.
    rt.step_event(&PlatformEvent::FileDragOver { x: 250.0, y: 80.0 });
    assert!(events.borrow().is_empty());

    // 2. Entering the drop zone fires ondragenter + ondragover.
    let handled_enter = rt.step_event(&PlatformEvent::FileDragOver { x: 60.0, y: 60.0 });
    assert!(
        handled_enter,
        "FileDragOver over drop zone should be handled"
    );
    assert_eq!(
        events.borrow().as_slice(),
        &["enter".to_string(), "over:60,60".to_string()]
    );

    // 3. Moving within the drop zone fires only ondragover (not another enter).
    rt.step_event(&PlatformEvent::FileDragOver { x: 80.0, y: 70.0 });
    assert_eq!(
        events.borrow().as_slice(),
        &[
            "enter".to_string(),
            "over:60,60".to_string(),
            "over:80,70".to_string()
        ]
    );

    // 4. Moving back over the non-drop viewport fires ondragleave.
    let handled_leave = rt.step_event(&PlatformEvent::FileDragOver { x: 260.0, y: 80.0 });
    assert!(
        handled_leave,
        "Leaving drop zone during drag must notify ondragleave"
    );
    assert_eq!(events.borrow().last().map(String::as_str), Some("leave"));

    // 5. Dropping outside any drop listener (x=260, y=80) must NOT fall back to #drop-zone!
    let oob_drop = rt.step_event(&PlatformEvent::FileDrop(vec![std::path::PathBuf::from(
        "/tmp/outside.glb",
    )]));
    assert!(
        !oob_drop,
        "FileDrop outside any drop listener must return false without falling back"
    );
    assert!(
        dropped_paths.borrow().is_empty(),
        "Out-of-bounds FileDrop must NOT invoke unrelated drop listener"
    );

    // 6. Re-entering and leaving the window via FileDragLeave fires ondragleave.
    rt.step_event(&PlatformEvent::FileDragOver { x: 50.0, y: 50.0 });
    let win_leave = rt.step_event(&PlatformEvent::FileDragLeave);
    assert!(
        win_leave,
        "FileDragLeave while hovering drop zone must fire ondragleave"
    );
    assert_eq!(events.borrow().last().map(String::as_str), Some("leave"));

    // 7. Dropping inside #drop-zone delivers the dropped path payload cleanly.
    rt.step_event(&PlatformEvent::FileDragOver { x: 50.0, y: 50.0 });
    let in_bounds_drop = rt.step_event(&PlatformEvent::FileDrop(vec![std::path::PathBuf::from(
        "/tmp/asset.png",
    )]));
    assert!(
        in_bounds_drop,
        "In-bounds FileDrop must invoke drop listener"
    );
    assert_eq!(dropped_paths.borrow().len(), 1);
    assert!(dropped_paths.borrow()[0].contains("/tmp/asset.png"));
}

#[test]
fn test_img_local_file_uri_cache_and_object_fit_and_path_safety() {
    // Build a valid 4x2 solid-red PNG via strata_render's own FrameBuffer encoder.
    let mut img_buf = strata_render::FrameBuffer::new(4, 2);
    img_buf.clear(strata_style::Color::rgba(255, 20, 40, 255));
    let png_bytes = img_buf.to_png_bytes().expect("encode test PNG");

    let unique = format!(
        "strata_file_img_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let dir = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let png_path = dir.join("sample thumb.png");
    std::fs::write(&png_path, &png_bytes).expect("write test PNG");

    let canonical = std::fs::canonicalize(&png_path).expect("canonicalize png");
    let raw_path = canonical.to_string_lossy().replace('\\', "/");
    let encoded_path = raw_path.replace(' ', "%20");
    let file_uri = if encoded_path.starts_with('/') {
        format!("file://{encoded_path}")
    } else {
        format!("file:///{encoded_path}")
    };

    let build_view = |src: String, cls: &'static str| -> View {
        rsx! {
            <div class="w-[200px] h-[120px]">
                <img src={src} class={cls} />
            </div>
        }
    };

    // 1. Valid local file:// URI with percent-encoded space & `object-contain`.
    let mut rt = AppRuntime::new(
        build_view(file_uri.clone(), "w-[120px] h-[60px] object-contain"),
        200.0,
        120.0,
        1.0,
    );
    rt.tick_frame();

    let first_img = rt
        .display_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            DrawCommand::DrawImage {
                image, object_fit, ..
            } => Some((
                Arc::clone(&image.data),
                image.width,
                image.height,
                *object_fit,
            )),
            _ => None,
        })
        .expect("expected DrawImage command for local file:// PNG");

    assert_eq!(first_img.1, 4);
    assert_eq!(first_img.2, 2);
    assert_eq!(first_img.3, ObjectFit::Contain);

    // 2. Re-rendering the same file:// URI reuses the cached Arc<Vec<u8>> without re-reading disk.
    rt.update_view(build_view(file_uri, "w-[120px] h-[60px] object-cover"));
    rt.tick_frame();
    let second_img = rt
        .display_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            DrawCommand::DrawImage {
                image, object_fit, ..
            } => Some((Arc::clone(&image.data), *object_fit)),
            _ => None,
        })
        .expect("expected second DrawImage command");

    assert!(
        Arc::ptr_eq(&first_img.0, &second_img.0),
        "repeated file:// <img> loads should reuse cached Arc<Vec<u8>>"
    );
    assert_eq!(second_img.1, ObjectFit::Cover);

    // 3. Traversal and remote host file:// URIs must be rejected safely.
    let traversal_uri = format!("file://{}/../etc/passwd", dir.to_string_lossy());
    rt.update_view(build_view(traversal_uri, "w-[120px] h-[60px]"));
    rt.tick_frame();
    assert!(
        !rt.display_list
            .commands
            .iter()
            .any(|c| matches!(c, DrawCommand::DrawImage { .. })),
        "path traversal file:// URI must not produce DrawImage"
    );

    rt.update_view(build_view(
        "file://remote.example.com/image.png".to_string(),
        "w-[120px] h-[60px]",
    ));
    rt.tick_frame();
    assert!(
        !rt.display_list
            .commands
            .iter()
            .any(|c| matches!(c, DrawCommand::DrawImage { .. })),
        "remote host file:// URI must not produce DrawImage"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_img_jpeg_and_webp_data_and_file_uris_emit_draw_image() {
    // Valid 4x2 green JPEG (634 bytes) and 6x3 blue lossless WebP (38 bytes).
    const JPEG_4X2_B64: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgMCAgMDAwMEAwMEBQgFBQQEBQoHBwYIDAoMDAsKCwsNDhIQDQ4RDgsLEBYQERMUFRUVDA8XGBYUGBIUFRT/2wBDAQMEBAUEBQkFBQkUDQsNFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBT/wAARCAACAAQDASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwDoKKKK/mo/hw//2Q==";
    const WEBP_6X3_B64: &str = "UklGRh4AAABXRUJQVlA4TBEAAAAvBYAAAAdQqHoUvv+BiOh/AAA=";

    fn b64_decode(input: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let mut acc = 0u32;
        let mut bits = 0u32;
        for &b in input.as_bytes() {
            if b == b'=' {
                break;
            }
            let v = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => continue,
            };
            acc = (acc << 6) | u32::from(v);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
                acc &= (1u32 << bits) - 1;
            }
        }
        out
    }

    let jpeg_bytes = b64_decode(JPEG_4X2_B64);
    let webp_bytes = b64_decode(WEBP_6X3_B64);

    let unique = format!(
        "strata_multi_fmt_img_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let dir = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let jpg_path = dir.join("preview.jpg");
    let webp_path = dir.join("preview.webp");
    std::fs::write(&jpg_path, &jpeg_bytes).expect("write test JPEG");
    std::fs::write(&webp_path, &webp_bytes).expect("write test WebP");

    let to_file_uri = |p: &std::path::Path| -> String {
        let canonical = std::fs::canonicalize(p).expect("canonicalize image");
        let raw = canonical.to_string_lossy().replace('\\', "/");
        if raw.starts_with('/') {
            format!("file://{raw}")
        } else {
            format!("file:///{raw}")
        }
    };

    let build_view = |src: String, cls: &'static str| -> View {
        rsx! {
            <div class="w-[200px] h-[120px]">
                <img src={src} class={cls} />
            </div>
        }
    };

    // 1. Local file:// .jpg with object-contain.
    let mut rt = AppRuntime::new(
        build_view(to_file_uri(&jpg_path), "w-[120px] h-[60px] object-contain"),
        200.0,
        120.0,
        1.0,
    );
    rt.tick_frame();
    let jpg_cmd = rt
        .display_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            DrawCommand::DrawImage {
                image, object_fit, ..
            } => Some((image.width, image.height, *object_fit)),
            _ => None,
        })
        .expect("expected DrawImage command for local file:// .jpg");
    assert_eq!(jpg_cmd, (4, 2, ObjectFit::Contain));

    // 2. Local file:// .webp with object-contain.
    rt.update_view(build_view(
        to_file_uri(&webp_path),
        "w-[120px] h-[60px] object-contain",
    ));
    rt.tick_frame();
    let webp_cmd = rt
        .display_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            DrawCommand::DrawImage {
                image, object_fit, ..
            } => Some((image.width, image.height, *object_fit)),
            _ => None,
        })
        .expect("expected DrawImage command for local file:// .webp");
    assert_eq!(webp_cmd, (6, 3, ObjectFit::Contain));

    // 3. Base64 data:image/jpeg URI with object-cover.
    rt.update_view(build_view(
        format!("data:image/jpeg;base64,{JPEG_4X2_B64}"),
        "w-[120px] h-[60px] object-cover",
    ));
    rt.tick_frame();
    let data_jpg_cmd = rt
        .display_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            DrawCommand::DrawImage {
                image, object_fit, ..
            } => Some((image.width, image.height, *object_fit)),
            _ => None,
        })
        .expect("expected DrawImage command for data:image/jpeg URI");
    assert_eq!(data_jpg_cmd, (4, 2, ObjectFit::Cover));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_secondary_canvas3d_builtin_dirty_signaling_and_wheel_consumption() {
    let primary_retained = RetainedScene3D::new(RetainedCameraUniforms::default());
    let secondary_retained = RetainedScene3D::new(RetainedCameraUniforms::default());

    let primary_scene = Scene3D::new().with_retained_handle(primary_retained.clone());
    let secondary_scene = Scene3D::new().with_retained_handle(secondary_retained.clone());
    let non_retained_scene = Scene3D::new();

    let primary_wheels = Rc::new(Cell::new(0u32));
    let secondary_wheels = Rc::new(Cell::new(0u32));
    let secondary_drags = Rc::new(Cell::new(0u32));

    let pw = Rc::clone(&primary_wheels);
    let sw = Rc::clone(&secondary_wheels);
    let sd = Rc::clone(&secondary_drags);

    let view = rsx! {
        <div class="relative w-[800px] h-[600px]">
            <Canvas3D
                id="primary-3d"
                scene={primary_scene}
                width={800.0}
                height={600.0}
                onwheel={move |e: Event| {
                    e.stop_propagation();
                    pw.set(pw.get() + 1);
                }}
            />
            <div class="absolute left-[20px] top-[20px] w-[200px] h-[200px]">
                <Canvas3D
                    id="secondary-retained-preview"
                    scene={secondary_scene}
                    width={200.0}
                    height={200.0}
                    onpointerdown={move |e: Event| {
                        e.stop_propagation();
                        e.set_pointer_capture(e.pointer_id);
                    }}
                    onpointermove={move |e: Event| {
                        e.stop_propagation();
                        sd.set(sd.get() + 1);
                    }}
                    onpointerup={move |e: Event| {
                        e.stop_propagation();
                        e.release_pointer_capture(e.pointer_id);
                    }}
                    onwheel={move |e: Event| {
                        e.prevent_default();
                        e.stop_propagation();
                        sw.set(sw.get() + 1);
                    }}
                />
            </div>
            <div class="absolute left-[260px] top-[20px] w-[160px] h-[160px]">
                <Canvas3D
                    id="secondary-declarative-preview"
                    scene={non_retained_scene}
                    width={160.0}
                    height={160.0}
                />
            </div>
            <div id="side-scroll" class="absolute right-[0px] top-[0px] w-[200px] h-[200px] overflow-y-auto">
                <div class="w-[180px] h-[1200px]">"Scrollable Sibling"</div>
            </div>
        </div>
    };

    let mut rt = AppRuntime::new(view, 800.0, 600.0, 1.0);
    rt.tick_frame();
    // Drain initial startup dirty state.
    rt.acknowledge_retained_3d_presented();
    assert!(!rt.poll_retained_3d_dirty());

    // 1. target_is_retained_canvas3d distinguishes retained vs non-retained overlays accurately.
    assert!(rt.target_is_retained_canvas3d(100.0, 100.0));
    assert!(
        !rt.target_is_retained_canvas3d(320.0, 100.0),
        "non-retained overlay Canvas3D must NOT be misclassified as retained due to background Canvas3D"
    );

    // 2. Wheel over secondary retained Canvas3D consumes wheel without leaking to primary or side scrollbar,
    //    and automatically marks the runtime 3D-dirty!
    rt.step_event(&PlatformEvent::MouseMove { x: 100.0, y: 100.0 });
    rt.acknowledge_retained_3d_presented();
    let wheel_changed = rt.step_event(&PlatformEvent::Scroll {
        delta_x: 0.0,
        delta_y: -3.0,
        is_momentum: false,
    });
    assert!(wheel_changed);
    assert_eq!(secondary_wheels.get(), 1);
    assert_eq!(
        primary_wheels.get(),
        0,
        "secondary Canvas3D wheel must not pierce through to primary Canvas3D"
    );
    assert!(
        rt.poll_retained_3d_dirty(),
        "wheel on secondary retained Canvas3D must automatically mark 3D-dirty"
    );
    assert_eq!(
        rt.scroll_offset_by_id("side-scroll"),
        (0.0, 0.0),
        "side scrollable container must remain untouched"
    );

    // 3. Pointer drag on secondary retained Canvas3D automatically marks 3D-dirty without host interception.
    rt.acknowledge_retained_3d_presented();
    assert!(!rt.poll_retained_3d_dirty());
    rt.step_event(&PlatformEvent::MouseDown {
        button: MouseButton::Left,
        x: 100.0,
        y: 100.0,
    });
    assert!(rt.poll_retained_3d_dirty());
    rt.acknowledge_retained_3d_presented();
    rt.step_event(&PlatformEvent::MouseMove { x: 120.0, y: 115.0 });
    assert!(secondary_drags.get() >= 1);
    assert!(
        rt.poll_retained_3d_dirty(),
        "pointer drag on secondary retained Canvas3D must automatically mark 3D-dirty"
    );
    rt.step_event(&PlatformEvent::MouseUp {
        button: MouseButton::Left,
        x: 120.0,
        y: 115.0,
    });
}

#[test]
fn test_mcp_query_element_rect_and_list_elements() {
    let mut rt = AppRuntime::new(
        rsx! {
            <div id="root-box" class="w-[500px] h-[300px] flex flex-col">
                <button
                    id="action-save"
                    title="Save document"
                    aria-label="Save"
                    data-testid="btn-save"
                    class="w-[120px] h-[40px]"
                >
                    "Save"
                </button>
                <input
                    id="search-field"
                    value="alpha"
                    class="w-[200px] h-[32px]"
                />
                <div class="w-[100px] h-[20px]">"No ID"</div>
            </div>
        },
        500.0,
        300.0,
        1.0,
    );
    rt.tick_frame();

    // 1. Found element rect + center.
    let (res, _) = execute_mcp_command_with_outcome(
        &mut rt,
        "query_element_rect",
        json!({ "id": "action-save" }),
    );
    let val = res.expect("query_element_rect must succeed");
    assert_eq!(val["found"], json!(true));
    assert_eq!(val["bounds"]["width"], json!(120.0));
    assert_eq!(val["bounds"]["height"], json!(40.0));
    assert_eq!(val["center"]["x"], json!(60.0));
    assert_eq!(val["center"]["y"], json!(20.0));

    // 2. Missing element returns found: false.
    let (res_missing, _) = execute_mcp_command_with_outcome(
        &mut rt,
        "query_element_rect",
        json!({ "id": "does-not-exist" }),
    );
    let val_missing = res_missing.expect("missing query_element_rect must succeed");
    assert_eq!(val_missing["found"], json!(false));
    assert!(val_missing["bounds"].is_null());

    // 3. list_elements filters by tag, id_prefix, and only_with_id.
    let (list_res, _) = execute_mcp_command_with_outcome(
        &mut rt,
        "list_elements",
        json!({ "only_with_id": true }),
    );
    let list_val = list_res.expect("list_elements must succeed");
    let elems = list_val["elements"].as_array().expect("elements array");
    let ids: Vec<&str> = elems
        .iter()
        .filter_map(|e| e["element_id"].as_str())
        .collect();
    assert!(ids.contains(&"root-box"));
    assert!(ids.contains(&"action-save"));
    assert!(ids.contains(&"search-field"));
    assert_eq!(ids.len(), 3);

    let (btn_res, _) = execute_mcp_command_with_outcome(
        &mut rt,
        "list_elements",
        json!({ "tag": "button", "id_prefix": "action-" }),
    );
    let btn_val = btn_res.expect("filtered list_elements must succeed");
    assert_eq!(btn_val["count"], json!(1));
    assert_eq!(btn_val["elements"][0]["element_id"], json!("action-save"));
    assert_eq!(btn_val["elements"][0]["data"]["data-testid"], json!("btn-save"));
}

#[test]
fn test_mcp_execute_actions_ctrl_a_backspace_clears_entire_input_all_modifier_formats() {
    let text_sig = strata_dom::Signal::new("hello world".to_string());
    let mut rt = AppRuntime::new(
        rsx! {
            <div class="w-[400px] h-[100px]">
                <input
                    id="target-input"
                    value={text_sig.get()}
                    oninput={move |val: String| text_sig.set(val)}
                    class="w-[240px] h-[36px]"
                />
            </div>
        },
        400.0,
        100.0,
        1.0,
    );
    rt.tick_frame();

    let formats = vec![
        json!({ "action": "key", "key": "a", "modifiers": { "ctrl": true } }),
        json!({ "action": "key", "key": "KeyA", "modifiers": ["ctrl"] }),
        json!({ "action": "key", "key": "Ctrl+A" }),
        json!({ "action": "key_press", "key": "a", "ctrl": true }),
    ];

    for (i, select_all_action) in formats.into_iter().enumerate() {
        let seed = format!("sample text {i}");
        let (res, _) = execute_mcp_command_with_outcome(
            &mut rt,
            "execute_actions",
            json!({
                "actions": [
                    { "action": "click", "x": 40.0, "y": 18.0 },
                    { "action": "key", "key": "a", "modifiers": { "ctrl": true } },
                    { "action": "key", "key": "Backspace" },
                    { "action": "type", "text": seed },
                    select_all_action,
                    { "action": "key", "key": "Backspace" },
                ]
            }),
        );
        assert!(res.is_ok(), "format {i} execute_actions failed: {res:?}");
        let active_text = rt
            .active_focus
            .as_ref()
            .expect("input should stay focused")
            .state
            .text
            .get();
        assert_eq!(
            active_text, "",
            "format {i}: Ctrl+A followed by Backspace must clear entire input, got {active_text:?}"
        );
    }
}
