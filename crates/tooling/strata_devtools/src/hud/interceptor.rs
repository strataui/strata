use strata_platform::{KeyCode, PlatformEvent};

use super::HudController;

/// Event interceptor routing keyboard shortcuts and isolating pointer input.
pub struct DevToolsEventInterceptor;

impl DevToolsEventInterceptor {
    /// Evaluates a platform event. Returns `true` if the event was consumed by DevTools.
    pub fn intercept(hud: &mut HudController, event: &PlatformEvent) -> bool {
        match event {
            // Hotkey detection: F12, Ctrl+Shift+I, Cmd+Option+I
            PlatformEvent::KeyDown { key, modifiers } => {
                if *key == KeyCode::F12 {
                    hud.toggle_visibility();
                    return true;
                }
                if *key == KeyCode::KeyI && (modifiers.ctrl || modifiers.meta) && modifiers.shift {
                    hud.toggle_visibility();
                    return true;
                }
                if *key == KeyCode::KeyC && (modifiers.ctrl || modifiers.meta) && modifiers.shift {
                    hud.toggle_inspect_element();
                    return true;
                }

                // If HUD is visible and focused, consume keyboard events
                if hud.state.is_visible {
                    return false;
                }
                false
            }

            // Pointer event boundary isolation
            PlatformEvent::MouseMove { x, y } => {
                if hud.state.is_visible && hud.is_point_inside_hud(*x, *y) {
                    return true;
                }
                if hud.state.is_inspecting_element {
                    return true;
                }
                false
            }

            PlatformEvent::MouseDown { x, y, .. } | PlatformEvent::MouseUp { x, y, .. } => {
                if hud.state.is_visible && hud.is_point_inside_hud(*x, *y) {
                    return true;
                }
                if hud.state.is_inspecting_element {
                    hud.state.is_inspecting_element = false;
                    return true;
                }
                false
            }

            PlatformEvent::Scroll { .. } => false,

            _ => false,
        }
    }
}
