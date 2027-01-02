use serde_json::{json, Value};

use super::actions::{
    exec_mcp_click, exec_mcp_down, exec_mcp_key, exec_mcp_move, exec_mcp_scroll, exec_mcp_type,
    exec_mcp_up, McpDrainOutcome,
};
use super::ipc::get_pending_queue;
use super::parse::{base64_encode, parse_key_and_modifiers, parse_mouse_button};
use crate::runtime::AppRuntime;
use strata_platform::PlatformEvent;

/// Drains and processes all pending MCP requests on the active main UI thread, forwarding all
/// synthetic input events (`KeyDown`/`KeyUp`/`ReceivedCharacter`/`Scroll`/`MouseMove`/`MouseDown`/`MouseUp`)
/// through `user_event_hook` just like native OS events.
///
/// For `take_screenshot`, captures the pixel buffer on the UI thread (~1–2 ms) and offloads
/// PNG compression + base64 encoding onto a background worker thread so rendering never stalls.
pub fn drain_and_execute_mcp_requests_with_hook<F>(
    runtime: &mut AppRuntime,
    mut user_event_hook: F,
) -> McpDrainOutcome
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    let mut items = Vec::new();
    {
        if let Ok(mut lock) = get_pending_queue().lock() {
            if lock.is_empty() {
                return McpDrainOutcome::default();
            }
            items = std::mem::take(&mut *lock);
        }
    }

    let mut total = McpDrainOutcome::default();
    for (req_str, tx) in items {
        let parsed: Value = match serde_json::from_str(&req_str) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "error": { "code": -32700, "message": format!("Parse error: {}", e) }
                });
                let _ = tx.send(err.to_string());
                continue;
            }
        };

        let id = parsed.get("id").cloned();
        let method = parsed.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = parsed.get("params").cloned().unwrap_or(json!({}));

        if method == "take_screenshot" {
            match runtime.mcp_capture_screenshot_buffer() {
                Ok(buf) => {
                    let width = buf.width;
                    let height = buf.height;
                    let tx_worker = tx.clone();
                    let id_worker = id.clone();
                    let spawn_res = std::thread::Builder::new()
                        .name("strata-mcp-png-encode".to_string())
                        .spawn(move || {
                            let resp = match buf.encode_png_bytes() {
                                Ok(bytes) => json!({
                                    "jsonrpc": "2.0",
                                    "id": id_worker,
                                    "result": {
                                        "png_base64": base64_encode(&bytes),
                                        "width": width,
                                        "height": height,
                                    }
                                }),
                                Err(err_msg) => json!({
                                    "jsonrpc": "2.0",
                                    "id": id_worker,
                                    "error": { "code": -32603, "message": err_msg }
                                }),
                            };
                            let _ = tx_worker.send(resp.to_string());
                        });
                    if let Err(e) = spawn_res {
                        let resp = json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32603, "message": format!("Failed to spawn PNG encoder thread: {e}") }
                        });
                        let _ = tx.send(resp.to_string());
                    }
                }
                Err(err_msg) => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32603, "message": err_msg }
                    });
                    let _ = tx.send(resp.to_string());
                }
            }
            continue;
        }

        let (result, outcome) =
            execute_mcp_command_with_hook(runtime, method, params, &mut user_event_hook);
        total.merge(outcome);

        let resp = match result {
            Ok(val) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": val,
            }),
            Err(err_msg) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32603, "message": err_msg }
            }),
        };
        let _ = tx.send(resp.to_string());
    }

    total
}

/// Drains and processes all pending MCP requests on the active main UI thread, returning
/// separate `needs_rebuild` and `needs_redraw` flags.
pub fn drain_and_execute_mcp_requests_with_outcome(runtime: &mut AppRuntime) -> McpDrainOutcome {
    drain_and_execute_mcp_requests_with_hook(runtime, |_, _| false)
}

/// Drains and processes all pending MCP requests on the active main UI thread.
///
/// Returns true if any executed command requires a view rebuild or display list redraw.
pub fn drain_and_execute_mcp_requests(runtime: &mut AppRuntime) -> bool {
    drain_and_execute_mcp_requests_with_outcome(runtime).any_dirty()
}

/// Core execution routine for MCP commands directly modifying `AppRuntime` (returning a combined dirty bool).
pub fn execute_mcp_command_core(
    runtime: &mut AppRuntime,
    method: &str,
    params: Value,
) -> (Result<Value, String>, bool) {
    let (res, outcome) = execute_mcp_command_with_outcome(runtime, method, params);
    (res, outcome.any_dirty())
}

/// Core execution routine for MCP commands returning structured `(needs_rebuild, needs_redraw)`.
pub fn execute_mcp_command_with_outcome(
    runtime: &mut AppRuntime,
    method: &str,
    params: Value,
) -> (Result<Value, String>, McpDrainOutcome) {
    execute_mcp_command_with_hook(runtime, method, params, &mut |_, _| false)
}

fn execute_mcp_action_batch<F>(
    runtime: &mut AppRuntime,
    params: &Value,
    user_event_hook: &mut F,
) -> (Result<Value, String>, McpDrainOutcome)
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    let actions_val = params.get("actions").cloned().unwrap_or(json!([]));
    let actions: Vec<Value> = actions_val.as_array().cloned().unwrap_or_default();
    let mut executed = 0;
    let mut batch_outcome = McpDrainOutcome::default();

    for act in actions {
        let act_type = act.get("action").and_then(|a| a.as_str()).unwrap_or("");
        match act_type {
            "move" => {
                let x = act.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let y = act.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let smooth = act.get("smooth").and_then(|v| v.as_bool()).unwrap_or(true);
                batch_outcome.merge(exec_mcp_move(runtime, x, y, smooth, user_event_hook));
                executed += 1;
            }
            "down" => {
                let btn = parse_mouse_button(
                    act.get("button").and_then(|b| b.as_str()).unwrap_or("left"),
                );
                let x = act.get("x").and_then(|v| v.as_f64()).map(|f| f as f32);
                let y = act.get("y").and_then(|v| v.as_f64()).map(|f| f as f32);
                batch_outcome.merge(exec_mcp_down(runtime, btn, x, y, user_event_hook));
                executed += 1;
            }
            "up" => {
                let btn = parse_mouse_button(
                    act.get("button").and_then(|b| b.as_str()).unwrap_or("left"),
                );
                let x = act.get("x").and_then(|v| v.as_f64()).map(|f| f as f32);
                let y = act.get("y").and_then(|v| v.as_f64()).map(|f| f as f32);
                batch_outcome.merge(exec_mcp_up(runtime, btn, x, y, user_event_hook));
                executed += 1;
            }
            "click" => {
                let x = act.get("x").and_then(|v| v.as_f64()).map(|f| f as f32);
                let y = act.get("y").and_then(|v| v.as_f64()).map(|f| f as f32);
                let btn = parse_mouse_button(
                    act.get("button").and_then(|b| b.as_str()).unwrap_or("left"),
                );
                let count = act.get("count").and_then(|c| c.as_u64()).unwrap_or(1) as usize;
                batch_outcome.merge(exec_mcp_click(
                    runtime,
                    btn,
                    x,
                    y,
                    count,
                    user_event_hook,
                ));
                executed += 1;
            }
            "double_click" => {
                let x = act.get("x").and_then(|v| v.as_f64()).map(|f| f as f32);
                let y = act.get("y").and_then(|v| v.as_f64()).map(|f| f as f32);
                let btn = parse_mouse_button(
                    act.get("button").and_then(|b| b.as_str()).unwrap_or("left"),
                );
                batch_outcome.merge(exec_mcp_click(runtime, btn, x, y, 2, user_event_hook));
                executed += 1;
            }
            "type" => {
                let text = act.get("text").and_then(|t| t.as_str()).unwrap_or("");
                batch_outcome.merge(exec_mcp_type(runtime, text, user_event_hook));
                executed += 1;
            }
            "key" | "key_press" | "keyboard_key" => {
                let (key, mods) = parse_key_and_modifiers(&act);
                batch_outcome.merge(exec_mcp_key(runtime, key, mods, user_event_hook));
                executed += 1;
            }
            "scroll" | "wheel" => {
                let dx = act.get("delta_x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let dy = act.get("delta_y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let x = act.get("x").and_then(|v| v.as_f64()).map(|f| f as f32);
                let y = act.get("y").and_then(|v| v.as_f64()).map(|f| f as f32);
                batch_outcome.merge(exec_mcp_scroll(
                    runtime,
                    dx,
                    dy,
                    x,
                    y,
                    user_event_hook,
                ));
                executed += 1;
            }
            "wait" => {
                // Waits are scheduled off the UI main thread by the MCP server and the
                // background IPC listener (`execute_actions_nonblocking_on_ipc_thread`).
                // Never block the UI thread via `std::thread::sleep`.
                executed += 1;
            }
            _ => {}
        }
    }

    (Ok(json!({ "executed_actions": executed })), batch_outcome)
}

/// Core execution routine for MCP commands that also forwards synthetic input events through the
/// host application's event hook (`launch_with_events` / `launch_with_frame`).
pub fn execute_mcp_command_with_hook<F>(
    runtime: &mut AppRuntime,
    method: &str,
    params: Value,
    user_event_hook: &mut F,
) -> (Result<Value, String>, McpDrainOutcome)
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    let clean = McpDrainOutcome::default();
    match method {
        "session_info" => {
            let cursor_info = runtime.mcp_cursor.as_ref().map(|c| {
                json!({
                    "x": c.current_x,
                    "y": c.current_y,
                    "target_x": c.target_x,
                    "target_y": c.target_y,
                    "is_moving": c.is_moving,
                    "fade_opacity": c.fade_opacity,
                    "cursor_icon": format!("{:?}", c.cursor_icon),
                    "is_down": c.is_down,
                })
            });

            let focus_info = runtime.active_focus.as_ref().map(|a| {
                let text = if runtime.active_input_is_password(a) {
                    AppRuntime::mask_password_text(&a.state.text.get())
                } else {
                    a.state.text.get()
                };
                json!({
                    "input_index": a.input_index,
                    "input_id": a.input_id,
                    "text": text,
                    "cursor": a.state.cursor_index.get(),
                })
            });

            let info = json!({
                "viewport_width": runtime.viewport_width,
                "viewport_height": runtime.viewport_height,
                "dpr": runtime.dpr,
                "frame_count": runtime.frame_count,
                "cursor": cursor_info,
                "active_focus": focus_info,
                "cursor_theme": runtime.cursor_theme().name,
            });

            (Ok(info), clean)
        }
        "get_perf_profile" => {
            let summary = runtime.perf_profile_summary();
            match serde_json::to_value(&summary) {
                Ok(val) => (Ok(val), clean),
                Err(e) => (Err(format!("Failed to serialize perf profile: {e}")), clean),
            }
        }
        "mouse_move" => {
            let x = params.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let y = params.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let smooth = params
                .get("smooth")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);

            let out = exec_mcp_move(runtime, x, y, smooth, user_event_hook);
            let cur_icon = runtime
                .mcp_cursor
                .as_ref()
                .map(|c| format!("{:?}", c.cursor_icon))
                .unwrap_or_else(|| "Default".to_string());

            (
                Ok(json!({
                    "x": x,
                    "y": y,
                    "smooth": smooth,
                    "cursor_icon": cur_icon,
                    "needs_rebuild": out.needs_rebuild,
                    "needs_redraw": out.needs_redraw,
                    "hover_fast_path_used": runtime.last_hover_fast_path_used(),
                })),
                out,
            )
        }
        "mouse_click" => {
            let x = params.get("x").and_then(|v| v.as_f64()).map(|f| f as f32);
            let y = params.get("y").and_then(|v| v.as_f64()).map(|f| f as f32);
            let btn_str = params
                .get("button")
                .and_then(|b| b.as_str())
                .unwrap_or("left");
            let count = params.get("count").and_then(|c| c.as_u64()).unwrap_or(1) as usize;
            let button = parse_mouse_button(btn_str);

            let out = exec_mcp_click(runtime, button, x, y, count, user_event_hook);
            (
                Ok(json!({
                    "clicked": true,
                    "needs_rebuild": out.needs_rebuild,
                    "needs_redraw": out.needs_redraw,
                })),
                out,
            )
        }
        "mouse_double_click" => {
            let x = params.get("x").and_then(|v| v.as_f64()).map(|f| f as f32);
            let y = params.get("y").and_then(|v| v.as_f64()).map(|f| f as f32);
            let btn_str = params
                .get("button")
                .and_then(|b| b.as_str())
                .unwrap_or("left");
            let button = parse_mouse_button(btn_str);

            let out = exec_mcp_click(runtime, button, x, y, 2, user_event_hook);
            (
                Ok(json!({
                    "clicked": true,
                    "double_clicked": true,
                    "needs_rebuild": out.needs_rebuild,
                    "needs_redraw": out.needs_redraw,
                })),
                out,
            )
        }
        "mouse_down" => {
            let x = params.get("x").and_then(|v| v.as_f64()).map(|f| f as f32);
            let y = params.get("y").and_then(|v| v.as_f64()).map(|f| f as f32);
            let btn_str = params
                .get("button")
                .and_then(|b| b.as_str())
                .unwrap_or("left");
            let button = parse_mouse_button(btn_str);

            let out = exec_mcp_down(runtime, button, x, y, user_event_hook);
            (Ok(json!({ "down": true })), out)
        }
        "mouse_up" => {
            let x = params.get("x").and_then(|v| v.as_f64()).map(|f| f as f32);
            let y = params.get("y").and_then(|v| v.as_f64()).map(|f| f as f32);
            let btn_str = params
                .get("button")
                .and_then(|b| b.as_str())
                .unwrap_or("left");
            let button = parse_mouse_button(btn_str);

            let out = exec_mcp_up(runtime, button, x, y, user_event_hook);
            (Ok(json!({ "up": true })), out)
        }
        "mouse_scroll" | "mouse_wheel" => {
            let delta_x = params
                .get("delta_x")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32;
            let delta_y = params
                .get("delta_y")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32;
            let x = params.get("x").and_then(|v| v.as_f64()).map(|f| f as f32);
            let y = params.get("y").and_then(|v| v.as_f64()).map(|f| f as f32);

            let out = exec_mcp_scroll(runtime, delta_x, delta_y, x, y, user_event_hook);
            (
                Ok(json!({
                    "scrolled": true,
                    "delta_x": delta_x,
                    "delta_y": delta_y,
                    "needs_rebuild": out.needs_rebuild,
                    "needs_redraw": out.needs_redraw,
                })),
                out,
            )
        }
        "keyboard_type" => {
            let text = params.get("text").and_then(|t| t.as_str()).unwrap_or("");
            let out = exec_mcp_type(runtime, text, user_event_hook);
            (Ok(json!({ "typed_chars": text.chars().count() })), out)
        }
        "keyboard_key" | "key_press" => {
            let key_str = params.get("key").and_then(|k| k.as_str()).unwrap_or("");
            let (key, modifiers) = parse_key_and_modifiers(&params);

            let out = exec_mcp_key(runtime, key, modifiers, user_event_hook);
            (
                Ok(json!({
                    "key_sent": key_str,
                    "resolved_key": format!("{:?}", key),
                    "needs_rebuild": out.needs_rebuild,
                    "needs_redraw": out.needs_redraw,
                })),
                out,
            )
        }
        "take_screenshot" => match runtime.mcp_capture_screenshot_buffer() {
            Ok(buf) => {
                let width = buf.width;
                let height = buf.height;
                match buf.encode_png_bytes() {
                    Ok(bytes) => {
                        let base64_str = base64_encode(&bytes);
                        (
                            Ok(json!({
                                "png_base64": base64_str,
                                "width": width,
                                "height": height,
                            })),
                            clean,
                        )
                    }
                    Err(e) => (Err(e), clean),
                }
            }
            Err(e) => (Err(e), clean),
        },
        "inspect_element" => {
            let x = params.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let y = params.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let info = runtime.mcp_inspect_element_details(x, y);

            (
                Ok(json!({
                    "tag": info.tag,
                    "element_id": info.element_id,
                    "title": info.title,
                    "aria_label": info.aria_label,
                    "data": info.data,
                    "classes": info.classes,
                    "bounds": {
                        "x": info.bounds.x,
                        "y": info.bounds.y,
                        "width": info.bounds.width,
                        "height": info.bounds.height,
                    },
                    "text": info.text,
                    "cursor_icon": format!("{:?}", info.cursor_icon),
                })),
                clean,
            )
        }
        "query_element_rect" => {
            let elem_id = params
                .get("id")
                .or_else(|| params.get("element_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let payload = match runtime.query_element_rect(elem_id) {
                Some(r) => json!({
                    "found": true,
                    "id": elem_id,
                    "bounds": {
                        "x": r.x,
                        "y": r.y,
                        "width": r.width,
                        "height": r.height,
                    },
                    "center": {
                        "x": r.x + r.width * 0.5,
                        "y": r.y + r.height * 0.5,
                    },
                }),
                None => json!({
                    "found": false,
                    "id": elem_id,
                    "bounds": Value::Null,
                    "center": Value::Null,
                }),
            };
            (Ok(payload), clean)
        }
        "list_elements" => {
            let tag_filter = params
                .get("tag")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let id_prefix = params
                .get("id_prefix")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let only_with_id = params
                .get("only_with_id")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let only_visible = params
                .get("only_visible")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let limit = params
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(256)
                .clamp(1, 2000) as usize;
            let items =
                runtime.mcp_list_elements(tag_filter, id_prefix, only_with_id, only_visible, limit);
            let elements: Vec<Value> = items
                .into_iter()
                .map(|el| {
                    json!({
                        "tag": el.tag,
                        "element_id": el.element_id,
                        "title": el.title,
                        "aria_label": el.aria_label,
                        "data": el.data,
                        "classes": el.classes,
                        "bounds": {
                            "x": el.bounds.x,
                            "y": el.bounds.y,
                            "width": el.bounds.width,
                            "height": el.bounds.height,
                        },
                        "center": {
                            "x": el.bounds.x + el.bounds.width * 0.5,
                            "y": el.bounds.y + el.bounds.height * 0.5,
                        },
                        "text": el.text,
                    })
                })
                .collect();
            (
                Ok(json!({
                    "count": elements.len(),
                    "elements": elements,
                })),
                clean,
            )
        }
        "execute_actions" => execute_mcp_action_batch(runtime, &params, user_event_hook),
        unknown => (Err(format!("Unknown MCP method: {}", unknown)), clean),
    }
}
