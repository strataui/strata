//! Synthetic mouse event construction, retained-3D hit checks, and bubbling dispatch.

use super::super::*;
use super::BubblingOutcome;

impl AppRuntime {
    /// Creates a fully populated synthetic W3C DOM Event for mouse and pointer interactions,
    /// with client, page, screen, and offset coordinates, button identifiers, click detail,
    /// and keyboard modifier flags.
    pub fn create_mouse_event(
        &self,
        event_type: strata_dom::EventType,
        px: f32,
        py: f32,
        button: i16,
        detail: i32,
        target_box: Option<&strata_layout::Rect>,
    ) -> strata_dom::Event {
        let mut ev = strata_dom::Event::new(event_type);
        ev.client_x = px as f64;
        ev.client_y = py as f64;
        ev.page_x = px as f64;
        ev.page_y = py as f64;
        ev.screen_x = px as f64;
        ev.screen_y = py as f64;
        ev.button = button;
        ev.buttons = match button {
            0 => 1,
            1 => 4,
            2 => 2,
            _ => 0,
        };
        ev.detail = detail;
        if let Some(tb) = target_box {
            ev.offset_x = (px - tb.x) as f64;
            ev.offset_y = (py - tb.y) as f64;
            ev.width = tb.width as f64;
            ev.height = tb.height as f64;
        } else {
            ev.offset_x = px as f64;
            ev.offset_y = py as f64;
        }
        let mods = self.live_modifiers();
        ev.shift_key = mods.shift;
        ev.ctrl_key = mods.ctrl;
        ev.alt_key = mods.alt;
        ev.meta_key = mods.meta;
        ev
    }

    /// Returns `true` when the active pointer capture target or element at `(px, py)` belongs to
    /// a specific `<Canvas3D>` viewport carrying a `RetainedScene3D` handle.
    pub fn target_is_retained_canvas3d(&self, px: f32, py: f32) -> bool {
        if self.tracked_retained_3d.is_empty() {
            return false;
        }
        if let Some(ref cap) = self.pointer_capture_target {
            if let CaptureResolution::Resolved(cap_path) = self.resolve_pointer_capture(cap) {
                return self.path_is_retained_canvas3d(&cap_path);
            }
        }
        Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py)
            .as_deref()
            .is_some_and(|p| self.path_is_retained_canvas3d(p))
    }

    /// Shared-hit variant of [`Self::target_is_retained_canvas3d`] reusing a precomputed visual
    /// hit-test path (R2).
    pub fn target_is_retained_canvas3d_with_hit(&self, shared_hit: Option<&[usize]>) -> bool {
        if self.tracked_retained_3d.is_empty() {
            return false;
        }
        if let Some(ref cap) = self.pointer_capture_target {
            if let CaptureResolution::Resolved(cap_path) = self.resolve_pointer_capture(cap) {
                return self.path_is_retained_canvas3d(&cap_path);
            }
        }
        shared_hit.is_some_and(|p| self.path_is_retained_canvas3d(p))
    }

    fn path_is_retained_canvas3d(&self, path: &[usize]) -> bool {
        let payload_is_retained = |any: &std::sync::Arc<dyn std::any::Any + Send + Sync>| -> bool {
            let scene_ref = any
                .downcast_ref::<strata_render::scene3d::Scene3D>()
                .or_else(|| {
                    any.downcast_ref::<std::sync::Arc<strata_render::scene3d::Scene3D>>()
                        .map(|arc| arc.as_ref())
                });
            scene_ref.is_some_and(|s| s.retained_handle().is_some())
        };
        let bp_is_retained_canvas = |bp: &NodeBlueprint, layout: Option<&LayoutNode>| -> bool {
            let NodeBlueprint::Element {
                tag, attributes, ..
            } = bp
            else {
                return false;
            };
            if !matches!(tag, Tag::Canvas | Tag::Custom("Canvas3D")) {
                return false;
            }
            for attr in attributes {
                if let strata_dom::Attribute::ScenePayload(scene) = attr {
                    if payload_is_retained(scene) {
                        return true;
                    }
                }
            }
            if let Some(l) = layout {
                if l.scene_3d
                    .as_ref()
                    .is_some_and(|handle| payload_is_retained(&handle.0))
                {
                    return true;
                }
            }
            false
        };
        // Walk from deepest hit node upward so an overlay <Canvas3D> determines its own
        // retained status rather than inheriting an ancestor canvas's retained handle.
        for len in (0..=path.len()).rev() {
            let prefix = &path[..len];
            if let Some((bp, layout)) =
                Self::find_node_by_path(&self.root_blueprint, &self.layout_root, prefix)
            {
                if let NodeBlueprint::Element { tag, .. } = bp {
                    if matches!(tag, Tag::Canvas | Tag::Custom("Canvas3D")) {
                        return bp_is_retained_canvas(bp, Some(layout));
                    }
                }
            }
        }
        false
    }

    /// Resolves the root-to-target `(NodeBlueprint, LayoutNode)` ancestor chain at `(px, py)`
    /// matching W3C DOM hit-testing: resolves the single front-most visual `pointer-events != none`
    /// target first, then truncates to the deepest ancestor along that path registering `event_type`
    /// (preserving target-relative `offset_x`/`offset_y` without ever piercing opaque higher-z overlays).
    pub(crate) fn hit_test_event_chain_at(
        &self,
        px: f32,
        py: f32,
        event_type: strata_dom::EventType,
    ) -> Option<Vec<(&NodeBlueprint, &LayoutNode)>> {
        let visual_path =
            Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py)?;
        let mut chain =
            Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, &visual_path);
        // Isolate portal backdrops from underlying document ancestors so clicks/context-menus on
        // a backdrop never leak out into the workspace container that mounted the `<Portal>`.
        if let Some(backdrop_idx) = chain
            .iter()
            .rposition(|(bp, _)| Self::is_portal_backdrop_bp(bp))
        {
            chain.drain(..backdrop_idx);
        }
        let listener_idx = chain.iter().rposition(|(bp, _)| {
            matches!(
                bp,
                NodeBlueprint::Element { attributes, .. }
                    if attributes.iter().any(|a| matches!(
                        a,
                        strata_dom::Attribute::EventListener { event, .. } if *event == event_type
                    ))
            )
        })?;
        chain.truncate(listener_idx + 1);
        Some(chain)
    }

    /// Dispatches a bubbling DOM event wave across an already-resolved root-to-target chain.
    #[allow(clippy::too_many_arguments)]
    fn dispatch_bubbling_event_on_chain(
        &self,
        chain: Vec<(&NodeBlueprint, &LayoutNode)>,
        event_type: strata_dom::EventType,
        px: f32,
        py: f32,
        button: i16,
        detail: i32,
        configure: impl Fn(&mut strata_dom::Event),
    ) -> BubblingOutcome {
        let Some((_, target_layout)) = chain.last() else {
            return BubblingOutcome::default();
        };
        let chain_entities: Vec<strata_primitives::EntityId> = chain
            .iter()
            .filter_map(|(_, l)| l.entity_id.is_valid().then_some(l.entity_id))
            .collect();
        let mut ev = self.create_mouse_event(
            event_type,
            px,
            py,
            button,
            detail,
            Some(&target_layout.geometry.border_box),
        );
        let target_entity = if target_layout.entity_id.is_valid() {
            ev.target_id = u32::try_from(target_layout.entity_id.0).ok();
            Some(target_layout.entity_id)
        } else {
            None
        };
        configure(&mut ev);

        let mut handled = false;
        let mut default_prevented = false;
        let mut capture_requested = None;
        let mut capture_entity = target_entity;
        let mut invoked_entities = Vec::new();
        let stopped_cell = ev.propagation_stopped.clone();
        let prevented_cell = ev.default_prevented.clone();
        let capture_cell = ev.pointer_capture_requested.clone();
        let warp_cell = ev.cursor_warp_requested.clone();

        for &(bp, node_layout) in chain.iter().rev() {
            if let NodeBlueprint::Element { attributes, .. } = bp {
                let current_eid = if node_layout.entity_id.is_valid() {
                    u32::try_from(node_layout.entity_id.0).ok()
                } else {
                    None
                };
                let mut node_invoked = false;
                for attr in attributes {
                    if let strata_dom::Attribute::EventListener { event, handler } = attr {
                        if *event == event_type {
                            let prev_cap = capture_cell.get();
                            let call_ev = ev.clone();
                            call_ev.current_target_id.set(current_eid);
                            handler(call_ev);
                            handled = true;
                            node_invoked = true;
                            if prevented_cell.get() {
                                default_prevented = true;
                            }
                            if let Some(cap) = capture_cell.get() {
                                if capture_cell.get() != prev_cap || capture_requested.is_none() {
                                    capture_requested = Some(cap);
                                    if node_layout.entity_id.is_valid() {
                                        capture_entity = Some(node_layout.entity_id);
                                    }
                                }
                            }
                        }
                    }
                }
                if node_invoked && node_layout.entity_id.is_valid() {
                    invoked_entities.push(node_layout.entity_id);
                }
                if stopped_cell.get() {
                    break;
                }
            }
        }
        BubblingOutcome {
            handled,
            default_prevented,
            propagation_stopped: stopped_cell.get(),
            capture_requested,
            capture_entity,
            cursor_warp_requested: warp_cell.get(),
            target_entity,
            chain_entities,
            invoked_entities,
        }
    }

    /// Dispatches a bubbling DOM event starting at the deepest node along `path` registering `event_type`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dispatch_bubbling_event_from_path(
        &self,
        event_type: strata_dom::EventType,
        path: &[usize],
        px: f32,
        py: f32,
        button: i16,
        detail: i32,
        configure: impl Fn(&mut strata_dom::Event),
    ) -> BubblingOutcome {
        let mut chain = Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, path);
        if let Some(backdrop_idx) = chain
            .iter()
            .rposition(|(bp, _)| Self::is_portal_backdrop_bp(bp))
        {
            chain.drain(..backdrop_idx);
        }
        let Some(listener_idx) = chain.iter().rposition(|(bp, _)| {
            matches!(
                bp,
                NodeBlueprint::Element { attributes, .. }
                    if attributes.iter().any(|a| matches!(
                        a,
                        strata_dom::Attribute::EventListener { event, .. } if *event == event_type
                    ))
            )
        }) else {
            return BubblingOutcome::default();
        };
        chain.truncate(listener_idx + 1);
        self.dispatch_bubbling_event_on_chain(chain, event_type, px, py, button, detail, configure)
    }

    /// Detailed outcome from a W3C bubbling DOM dispatch wave, preserving side-channel flags
    /// (`pointer_capture_requested`, `cursor_warp_requested`, `stop_propagation`, `prevent_default`)
    /// and invoked `EntityId`s for pointer-capture deduplication.
    pub(crate) fn dispatch_bubbling_event_detailed_at(
        &self,
        event_type: strata_dom::EventType,
        px: f32,
        py: f32,
        button: i16,
        detail: i32,
        configure: impl Fn(&mut strata_dom::Event),
    ) -> BubblingOutcome {
        let Some(chain) = self.hit_test_event_chain_at(px, py, event_type) else {
            return BubblingOutcome::default();
        };
        self.dispatch_bubbling_event_on_chain(chain, event_type, px, py, button, detail, configure)
    }

    /// Dispatches a synthetic mouse/wheel event for `event_type` at `(px, py)` starting from
    /// the front-most matching listener element and bubbling up through its ancestors, honoring
    /// `ev.stop_propagation()` and `ev.prevent_default()`.
    /// Returns `(any_listener_invoked, default_prevented)`.
    pub(crate) fn dispatch_bubbling_event_at(
        &self,
        event_type: strata_dom::EventType,
        px: f32,
        py: f32,
        button: i16,
        detail: i32,
        configure: impl Fn(&mut strata_dom::Event),
    ) -> (bool, bool) {
        let outcome =
            self.dispatch_bubbling_event_detailed_at(event_type, px, py, button, detail, configure);
        (outcome.handled, outcome.default_prevented)
    }
}
