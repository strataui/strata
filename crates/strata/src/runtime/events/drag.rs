//! Window titlebar drag candidates, DOM drag-and-drop targeting, and OS file drag/drop.

use super::super::*;

impl AppRuntime {
    /// Records a possible window drag when a primary press lands on a `data-app-region="drag"`
    /// surface (the equivalent of `-webkit-app-region: drag`). Interactive children opt out with
    /// `data-app-region="no-drag"`. A quick second press toggles maximize, as native title bars do.
    pub fn begin_window_drag_candidate(&mut self, px: f32, py: f32) -> bool {
        let hit_path = Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py);
        if hit_path.as_deref().is_some_and(|path| {
            Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, path)
                .into_iter()
                .rev()
                .any(|(bp, _)| Self::is_portal_backdrop_bp(bp))
        }) {
            // The hit landed on a blocking portal backdrop (not a passed-through titlebar drag
            // area or window control); never fall back to the CSD top-strip heuristic.
            self.pending_window_drag = None;
            return false;
        }
        let region = Self::hit_test_property(
            &self.root_blueprint,
            &self.layout_root,
            px,
            py,
            "data-app-region",
        );
        let is_drag = match region.as_deref() {
            Some("no-drag") => false,
            Some("drag") => true,
            _ => {
                self.csd_controller
                    .hit_test(self.viewport_width, self.viewport_height, px, py)
                    == strata_platform::CsdHitZone::Titlebar
            }
        };

        if !is_drag {
            self.pending_window_drag = None;
            return false;
        }
        let now = self.now();
        if let Some((t, lx, ly)) = self.last_drag_click.take() {
            if now.duration_since(t).as_millis() < 400
                && (px - lx).abs() < 5.0
                && (py - ly).abs() < 5.0
            {
                // Cancel pending drag candidate on double-click gesture so movement doesn't interfere
                self.pending_window_drag = None;
                return true;
            }
        }
        self.last_drag_click = Some((now, px, py));
        self.pending_window_drag = Some((px, py));
        false
    }

    /// Starts a native window move once the pointer travelled past the drag threshold.
    /// Returns true when the window's maximized state changed (such as unmaximizing on drag).
    pub fn poll_window_drag(&mut self, px: f32, py: f32) -> bool {
        if let Some((sx, sy)) = self.pending_window_drag {
            if (px - sx).abs() > 4.0 || (py - sy).abs() > 4.0 {
                self.pending_window_drag = None;
                self.last_drag_click = None;
                self.cancel_pending_click();
                #[cfg(target_os = "linux")]
                {
                    let was_max = strata_platform::gtk_is_maximized();
                    strata_platform::gtk_begin_window_drag(sx / self.viewport_width.max(1.0), sy);
                    let now_max = strata_platform::gtk_is_maximized();
                    return was_max != now_max;
                }
                #[cfg(not(target_os = "linux"))]
                {
                    return true;
                }
            }
        }
        false
    }

    /// Finds the deepest ancestor path at `(px, py)` that is draggable (`draggable="true"` or has an `ondragstart` listener).
    pub(crate) fn find_draggable_path_at(&self, px: f32, py: f32) -> Option<Vec<usize>> {
        let hit_path = Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py)?;
        for len in (0..=hit_path.len()).rev() {
            let prefix = &hit_path[..len];
            let Some(NodeBlueprint::Element { attributes, .. }) =
                Self::find_blueprint_at_path(&self.root_blueprint, prefix)
            else {
                continue;
            };
            let mut explicit_draggable: Option<bool> = None;
            let mut has_drag_listener = false;
            for attr in attributes {
                match attr {
                    strata_dom::Attribute::Property { key, value } if key == "draggable" => {
                        explicit_draggable = Some(!value.eq_ignore_ascii_case("false"));
                    }
                    strata_dom::Attribute::EventListener {
                        event: strata_dom::EventType::DragStart | strata_dom::EventType::Drag,
                        ..
                    } => {
                        has_drag_listener = true;
                    }
                    _ => {}
                }
            }
            if explicit_draggable == Some(true)
                || (explicit_draggable.is_none() && has_drag_listener)
            {
                return Some(prefix.to_vec());
            }
        }
        None
    }

    /// Resolves the drop-target element path at `(px, py)`, preferring the nearest ancestor registering
    /// a `DragEnter`, `DragOver`, `DragLeave`, or `Drop` listener so moving across child nodes inside a drop zone
    /// does not emit spurious `dragleave` / `dragenter` transitions.
    pub(crate) fn find_drop_target_path_at(&self, px: f32, py: f32) -> Option<Vec<usize>> {
        let hit_path = Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py)?;
        for len in (0..=hit_path.len()).rev() {
            let prefix = &hit_path[..len];
            let Some(NodeBlueprint::Element { attributes, .. }) =
                Self::find_blueprint_at_path(&self.root_blueprint, prefix)
            else {
                continue;
            };
            let is_drop_zone = attributes.iter().any(|attr| {
                matches!(
                    attr,
                    strata_dom::Attribute::EventListener {
                        event: strata_dom::EventType::DragEnter
                            | strata_dom::EventType::DragOver
                            | strata_dom::EventType::DragLeave
                            | strata_dom::EventType::Drop,
                        ..
                    }
                )
            });
            if is_drop_zone {
                return Some(prefix.to_vec());
            }
        }
        Some(hit_path)
    }

    /// Dispatches a drag-and-drop `EventType` (`DragStart`, `Drag`, `DragEnter`, `DragOver`, `DragLeave`, `Drop`, `DragEnd`)
    /// at or above `path`, returning `(listener_invoked, default_prevented)`.
    pub(crate) fn dispatch_drag_event_at_path(
        &self,
        path: &[usize],
        event_type: strata_dom::EventType,
        px: f32,
        py: f32,
        data_transfer: &std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, String>>>,
    ) -> (bool, bool) {
        if let Some((handler, target_box, _)) = Self::find_event_at_or_above_path(
            &self.root_blueprint,
            &self.layout_root,
            path,
            event_type,
        ) {
            let target_box_copy = *target_box;
            let mut ev = self.create_mouse_event(event_type, px, py, 0, 1, Some(&target_box_copy));
            ev.data_transfer = std::rc::Rc::clone(data_transfer);
            ev.data = data_transfer
                .borrow()
                .get("text/plain")
                .cloned()
                .or_else(|| data_transfer.borrow().values().next().cloned());
            let prevented_cell = ev.default_prevented.clone();
            handler(ev);
            return (true, prevented_cell.get());
        }
        (false, false)
    }

    /// Resolves the nearest ancestor at `(px, py)` that explicitly registers an OS-compatible
    /// drag/drop listener (`DragEnter`, `DragOver`, `DragLeave`, or `Drop`). Returns `None` when
    /// the pointer is outside all drop zones so out-of-bounds hovers emit `DragLeave` cleanly.
    pub(crate) fn find_os_drop_zone_path_at(&self, px: f32, py: f32) -> Option<Vec<usize>> {
        let hit_path = Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py)?;
        for len in (0..=hit_path.len()).rev() {
            let prefix = &hit_path[..len];
            let Some(NodeBlueprint::Element { attributes, .. }) =
                Self::find_blueprint_at_path(&self.root_blueprint, prefix)
            else {
                continue;
            };
            let is_drop_zone = attributes.iter().any(|attr| {
                matches!(
                    attr,
                    strata_dom::Attribute::EventListener {
                        event: strata_dom::EventType::DragEnter
                            | strata_dom::EventType::DragOver
                            | strata_dom::EventType::DragLeave
                            | strata_dom::EventType::Drop,
                        ..
                    }
                )
            });
            if is_drop_zone {
                return Some(prefix.to_vec());
            }
        }
        None
    }

    /// Dispatches OS external file drag hover (`PlatformEvent::FileDragOver`) as DOM
    /// `DragLeave` / `DragEnter` / `DragOver` events on the drop zone under `(px, py)`.
    pub fn dispatch_file_drag_over(&mut self, px: f32, py: f32) -> bool {
        self.last_mouse_pos = (px, py);
        let new_path = self.find_os_drop_zone_path_at(px, py);
        let empty_dt = std::rc::Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        let mut handled = false;

        if new_path != self.active_os_file_drag_over_path {
            if let Some(prev_path) = self.active_os_file_drag_over_path.take() {
                let (h, _) = self.dispatch_drag_event_at_path(
                    &prev_path,
                    strata_dom::EventType::DragLeave,
                    px,
                    py,
                    &empty_dt,
                );
                handled |= h;
            }
            if let Some(ref next_path) = new_path {
                let (h, _) = self.dispatch_drag_event_at_path(
                    next_path,
                    strata_dom::EventType::DragEnter,
                    px,
                    py,
                    &empty_dt,
                );
                handled |= h;
            }
            self.active_os_file_drag_over_path = new_path;
        }

        if let Some(target_path) = self.active_os_file_drag_over_path.clone() {
            let (h, _) = self.dispatch_drag_event_at_path(
                &target_path,
                strata_dom::EventType::DragOver,
                px,
                py,
                &empty_dt,
            );
            handled |= h;
        }

        handled
    }

    /// Dispatches DOM `DragLeave` when an external OS file drag leaves the window or is cancelled.
    pub fn dispatch_file_drag_leave(&mut self) -> bool {
        let Some(prev_path) = self.active_os_file_drag_over_path.take() else {
            return false;
        };
        let (px, py) = self.last_mouse_pos;
        let empty_dt = std::rc::Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        let (handled, _) = self.dispatch_drag_event_at_path(
            &prev_path,
            strata_dom::EventType::DragLeave,
            px,
            py,
            &empty_dt,
        );
        handled
    }

    /// Dispatches an OS file drop (`PlatformEvent::FileDrop`) strictly to the `ondrop` target
    /// geometrically hit under `last_mouse_pos`, populating `event.files` and `event.data`.
    ///
    /// Drops occurring outside any `EventType::Drop` listener return `false` without silently
    /// falling back to an unrelated drop zone elsewhere in the tree.
    pub fn dispatch_file_drop(&mut self, paths: Vec<std::path::PathBuf>) -> bool {
        self.active_os_file_drag_over_path = None;
        if paths.is_empty() {
            return false;
        }
        let (px, py) = self.last_mouse_pos;
        let hit = Self::hit_test_event_with_box(
            &self.root_blueprint,
            &self.layout_root,
            px,
            py,
            strata_dom::EventType::Drop,
        );

        if let Some((handler, target_box)) = hit {
            let target_box_copy = *target_box;
            let mut ev = self.create_mouse_event(
                strata_dom::EventType::Drop,
                px,
                py,
                0,
                1,
                Some(&target_box_copy),
            );
            if let Some(first) = paths.first() {
                let first_str = first.to_string_lossy().into_owned();
                ev.data = Some(first_str.clone());
                ev.set_data("text/uri-list", first_str.clone());
                ev.set_data("text/plain", first_str);
            }
            ev.files = paths;
            handler(ev);
            return true;
        }
        false
    }
}
