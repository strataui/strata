//! Platform event dispatching, pointer gestures, keyboard events, and window drag candidates.

use super::*;

#[derive(Default)]
pub(crate) struct BubblingOutcome {
    pub handled: bool,
    pub default_prevented: bool,
    pub propagation_stopped: bool,
    pub capture_requested: Option<bool>,
    pub capture_entity: Option<strata_primitives::EntityId>,
    pub cursor_warp_requested: Option<(f64, f64)>,
    pub target_entity: Option<strata_primitives::EntityId>,
    pub chain_entities: Vec<strata_primitives::EntityId>,
    pub invoked_entities: Vec<strata_primitives::EntityId>,
}


mod capture;
mod click;
mod dispatch;
mod drag;
mod focus_portal;
mod keyboard;
mod pointer_down;
mod pointer_move_up;

pub(super) fn blueprint_nonempty_attr<'a>(bp: &'a NodeBlueprint, attr_name: &str) -> Option<&'a str> {
    let NodeBlueprint::Element { attributes, .. } = bp else {
        return None;
    };
    attributes.iter().find_map(|attr| match attr {
        strata_dom::Attribute::Property { key, value } if key == attr_name && !value.is_empty() => {
            Some(value.as_str())
        }
        _ => None,
    })
}

pub(super) fn blueprint_explicit_key(bp: &NodeBlueprint) -> Option<(String, String)> {
    if let Some(val) = blueprint_nonempty_attr(bp, "key") {
        return Some(("key".to_string(), val.to_string()));
    }
    if let Some(val) = blueprint_nonempty_attr(bp, "data-key") {
        return Some(("data-key".to_string(), val.to_string()));
    }
    None
}

pub(super) fn blueprint_tag(bp: &NodeBlueprint) -> Option<strata_dom::Tag> {
    match bp {
        NodeBlueprint::Element { tag, .. } => Some(*tag),
        _ => None,
    }
}

impl AppRuntime {
    /// Returns the currently active platform mouse cursor icon.
    pub fn current_cursor(&self) -> strata_platform::window::CursorIcon {
        self.current_cursor
    }

    /// Registers a window/application-level `pointerup` / `mouseup` listener on this runtime.
    ///
    /// Guaranteed to fire on every pointer release even if the capturing DOM node unmounted,
    /// shifted sibling indices, or moved across portals. Returns a listener ID that can be
    /// passed to [`AppRuntime::remove_pointer_up_listener`].
    pub fn on_pointer_up<F: Fn(strata_dom::Event) + 'static>(&mut self, handler: F) -> u64 {
        self.window_pointer_up_listeners.add(handler)
    }

    /// Unregisters a window-level `pointerup` listener previously added with [`AppRuntime::on_pointer_up`].
    pub fn remove_pointer_up_listener(&mut self, id: u64) -> bool {
        self.window_pointer_up_listeners.remove(id)
    }

    /// Registers a window/application-level `pointercancel` listener on this runtime.
    ///
    /// Fires whenever an active pointer gesture is interrupted (for example on window blur /
    /// focus loss, touch/stylus cancellation, or explicit [`AppRuntime::dispatch_pointer_cancel`]).
    /// Returns a listener ID that can be passed to [`AppRuntime::remove_pointer_cancel_listener`].
    pub fn on_pointer_cancel<F: Fn(strata_dom::Event) + 'static>(&mut self, handler: F) -> u64 {
        self.window_pointer_cancel_listeners.add(handler)
    }

    /// Unregisters a window-level `pointercancel` listener previously added with [`AppRuntime::on_pointer_cancel`].
    pub fn remove_pointer_cancel_listener(&mut self, id: u64) -> bool {
        self.window_pointer_cancel_listeners.remove(id)
    }

    /// Returns `true` when an active pointer capture, scrollbar drag, native DOM drag, or
    /// input selection drag is currently in progress.
    #[inline]
    pub fn has_active_pointer_capture_or_drag(&self) -> bool {
        self.pointer_capture_target.is_some()
            || self.scrollbar_drag.is_some()
            || self.active_dom_drag.is_some()
            || self.drag_selection_active
            || self.pending_window_drag.is_some()
    }
}
