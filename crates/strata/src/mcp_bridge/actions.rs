use crate::runtime::AppRuntime;
use strata_platform::{KeyCode, Modifiers, MouseButton, PlatformEvent};

/// Structured outcome returned when draining or executing MCP commands, separating full view
/// rebuilds from paint-only redraws (e.g. fast-path hover restyling or cursor-only moves).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct McpDrainOutcome {
    pub needs_rebuild: bool,
    pub needs_redraw: bool,
}

impl McpDrainOutcome {
    pub fn merge(&mut self, other: Self) {
        self.needs_rebuild |= other.needs_rebuild;
        self.needs_redraw |= other.needs_redraw;
    }

    pub fn any_dirty(self) -> bool {
        self.needs_rebuild || self.needs_redraw
    }
}

/// Dispatches a synthetic MCP [`PlatformEvent`] through DevTools (when enabled) and the host
/// application's event hook (`launch_with_events` / `launch_with_frame`), returning
/// `(intercepted_by_devtools, needs_rebuild, needs_redraw)`.
fn dispatch_synthetic_event_to_hook<F>(
    runtime: &mut AppRuntime,
    event: &PlatformEvent,
    user_event_hook: &mut F,
) -> (bool, bool, bool)
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    #[cfg(feature = "devtools")]
    if let Some(ref mut dt) = runtime.devtools {
        if strata_devtools::DevToolsEventInterceptor::intercept(&mut dt.hud, event) {
            runtime.mark_paint_dirty();
            return (true, true, true);
        }
    }
    let hook_signals_before = strata_dom::reactive::has_dirty_signals();
    if user_event_hook(event, runtime)
        || (!hook_signals_before && strata_dom::reactive::has_dirty_signals())
    {
        runtime.mark_paint_dirty();
        (false, true, true)
    } else {
        (false, false, false)
    }
}

fn current_mcp_pointer_pos(runtime: &AppRuntime) -> (f32, f32) {
    runtime
        .mcp_cursor
        .as_ref()
        .map(|c| (c.current_x, c.current_y))
        .unwrap_or(runtime.last_mouse_pos)
}

pub(super) fn exec_mcp_move<F>(
    runtime: &mut AppRuntime,
    x: f32,
    y: f32,
    smooth: bool,
    user_event_hook: &mut F,
) -> McpDrainOutcome
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    runtime.last_mouse_pos = (x, y);
    let ev = PlatformEvent::MouseMove { x, y };
    let (intercepted, h_rb, h_rd) = dispatch_synthetic_event_to_hook(runtime, &ev, user_event_hook);
    if intercepted {
        return McpDrainOutcome {
            needs_rebuild: h_rb,
            needs_redraw: h_rd,
        };
    }
    let (rb, rd) = runtime.mcp_move_pointer_outcome(x, y, smooth);
    McpDrainOutcome {
        needs_rebuild: h_rb || rb,
        needs_redraw: h_rd || rd,
    }
}

pub(super) fn exec_mcp_down<F>(
    runtime: &mut AppRuntime,
    button: MouseButton,
    x: Option<f32>,
    y: Option<f32>,
    user_event_hook: &mut F,
) -> McpDrainOutcome
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    let mut out = McpDrainOutcome::default();
    let (px, py) = match (x, y) {
        (Some(px), Some(py)) => {
            out.merge(exec_mcp_move(runtime, px, py, false, user_event_hook));
            (px, py)
        }
        _ => current_mcp_pointer_pos(runtime),
    };
    let ev = PlatformEvent::MouseDown {
        button,
        x: px,
        y: py,
    };
    let (intercepted, h_rb, h_rd) = dispatch_synthetic_event_to_hook(runtime, &ev, user_event_hook);
    out.merge(McpDrainOutcome {
        needs_rebuild: h_rb,
        needs_redraw: h_rd,
    });
    if !intercepted {
        let (rb, rd) = runtime.mcp_mouse_down_outcome(button, None, None);
        out.merge(McpDrainOutcome {
            needs_rebuild: rb,
            needs_redraw: rd,
        });
    }
    out
}

pub(super) fn exec_mcp_up<F>(
    runtime: &mut AppRuntime,
    button: MouseButton,
    x: Option<f32>,
    y: Option<f32>,
    user_event_hook: &mut F,
) -> McpDrainOutcome
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    let mut out = McpDrainOutcome::default();
    let (px, py) = match (x, y) {
        (Some(px), Some(py)) => {
            out.merge(exec_mcp_move(runtime, px, py, false, user_event_hook));
            (px, py)
        }
        _ => current_mcp_pointer_pos(runtime),
    };
    let ev = PlatformEvent::MouseUp {
        button,
        x: px,
        y: py,
    };
    let (intercepted, h_rb, h_rd) = dispatch_synthetic_event_to_hook(runtime, &ev, user_event_hook);
    out.merge(McpDrainOutcome {
        needs_rebuild: h_rb,
        needs_redraw: h_rd,
    });
    if !intercepted {
        let (rb, rd) = runtime.mcp_mouse_up_outcome(button, None, None);
        out.merge(McpDrainOutcome {
            needs_rebuild: rb,
            needs_redraw: rd,
        });
    }
    out
}

pub(super) fn exec_mcp_click<F>(
    runtime: &mut AppRuntime,
    button: MouseButton,
    x: Option<f32>,
    y: Option<f32>,
    count: usize,
    user_event_hook: &mut F,
) -> McpDrainOutcome
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    let mut out = McpDrainOutcome::default();
    if let (Some(px), Some(py)) = (x, y) {
        out.merge(exec_mcp_move(runtime, px, py, false, user_event_hook));
    }
    for click_idx in 0..count.max(1) {
        out.merge(exec_mcp_down(runtime, button, None, None, user_event_hook));
        out.merge(exec_mcp_up(runtime, button, None, None, user_event_hook));
        if click_idx % 2 == 1 && button == MouseButton::Left {
            let (px, py) = current_mcp_pointer_pos(runtime);
            let dbl_ev = PlatformEvent::DoubleClick {
                button,
                x: px,
                y: py,
            };
            let (intercepted, h_rb, h_rd) =
                dispatch_synthetic_event_to_hook(runtime, &dbl_ev, user_event_hook);
            out.merge(McpDrainOutcome {
                needs_rebuild: h_rb,
                needs_redraw: h_rd,
            });
            if !intercepted {
                let (rb, rd) = runtime.mcp_dispatch_dblclick_outcome(px, py);
                out.merge(McpDrainOutcome {
                    needs_rebuild: rb,
                    needs_redraw: rd,
                });
            }
        }
    }
    out
}

pub(super) fn exec_mcp_scroll<F>(
    runtime: &mut AppRuntime,
    delta_x: f32,
    delta_y: f32,
    x: Option<f32>,
    y: Option<f32>,
    user_event_hook: &mut F,
) -> McpDrainOutcome
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    let mut out = McpDrainOutcome::default();
    if let (Some(px), Some(py)) = (x, y) {
        out.merge(exec_mcp_move(runtime, px, py, false, user_event_hook));
    }
    let ev = PlatformEvent::Scroll {
        delta_x,
        delta_y,
        is_momentum: false,
    };
    let (intercepted, h_rb, h_rd) = dispatch_synthetic_event_to_hook(runtime, &ev, user_event_hook);
    out.merge(McpDrainOutcome {
        needs_rebuild: h_rb,
        needs_redraw: h_rd,
    });
    if !intercepted {
        let (rb, rd) = runtime.mcp_mouse_scroll_outcome(delta_x, delta_y, None, None);
        out.merge(McpDrainOutcome {
            needs_rebuild: rb,
            needs_redraw: rd,
        });
    }
    out
}

pub(super) fn exec_mcp_type<F>(
    runtime: &mut AppRuntime,
    text: &str,
    user_event_hook: &mut F,
) -> McpDrainOutcome
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    let mut out = McpDrainOutcome::default();
    let mut char_buf = [0u8; 4];
    for ch in text.chars() {
        let ev = PlatformEvent::ReceivedCharacter(ch);
        let (intercepted, h_rb, h_rd) =
            dispatch_synthetic_event_to_hook(runtime, &ev, user_event_hook);
        out.merge(McpDrainOutcome {
            needs_rebuild: h_rb,
            needs_redraw: h_rd,
        });
        if !intercepted {
            let s = ch.encode_utf8(&mut char_buf);
            let (rb, rd) = runtime.mcp_keyboard_type_outcome(s);
            out.merge(McpDrainOutcome {
                needs_rebuild: rb,
                needs_redraw: rd,
            });
        }
    }
    out
}

pub(super) fn exec_mcp_key<F>(
    runtime: &mut AppRuntime,
    key: KeyCode,
    modifiers: Modifiers,
    user_event_hook: &mut F,
) -> McpDrainOutcome
where
    F: FnMut(&PlatformEvent, &mut AppRuntime) -> bool,
{
    let mut out = McpDrainOutcome::default();
    if let Some(ref mut c) = runtime.mcp_cursor {
        c.touch_activity();
    }
    let ev_down = PlatformEvent::KeyDown { key, modifiers };
    let (intercepted_down, h_rb_down, h_rd_down) =
        dispatch_synthetic_event_to_hook(runtime, &ev_down, user_event_hook);
    out.merge(McpDrainOutcome {
        needs_rebuild: h_rb_down,
        needs_redraw: h_rd_down,
    });
    if !intercepted_down {
        let res_down = runtime.dispatch_key_event(&ev_down);
        out.merge(McpDrainOutcome {
            needs_rebuild: res_down.needs_rebuild(),
            needs_redraw: res_down.needs_redraw(),
        });
    }

    let ev_up = PlatformEvent::KeyUp { key, modifiers };
    let (intercepted_up, h_rb_up, h_rd_up) =
        dispatch_synthetic_event_to_hook(runtime, &ev_up, user_event_hook);
    out.merge(McpDrainOutcome {
        needs_rebuild: h_rb_up,
        needs_redraw: h_rd_up,
    });
    if !intercepted_up {
        let res_up = runtime.dispatch_key_event(&ev_up);
        out.merge(McpDrainOutcome {
            needs_rebuild: res_up.needs_rebuild(),
            needs_redraw: res_up.needs_redraw(),
        });
    }
    if out.needs_redraw {
        runtime.mark_paint_dirty();
    }
    out
}
