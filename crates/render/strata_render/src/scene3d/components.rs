use super::*;
use strata_dom::{Attribute, NodeBlueprint, Tag, View};

// ---------------------------------------------------------------------------
// Declarative & Programmatic 3D RSX Viewport Components
// ---------------------------------------------------------------------------


/// Conversion trait allowing RSX `<Canvas3D scene={...}>` and `<SceneViewport scene={...}>`
/// props to accept owned [`Scene3D`], `Option<Scene3D>`, or zero-copy `Arc<Scene3D>` handles.
pub trait IntoScene3DProp {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>>;
}

impl IntoScene3DProp for Scene3D {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        Some(std::sync::Arc::new(self))
    }
}

impl IntoScene3DProp for Option<Scene3D> {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        self.map(std::sync::Arc::new)
    }
}

impl IntoScene3DProp for std::sync::Arc<Scene3D> {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        Some(self)
    }
}

impl IntoScene3DProp for &std::sync::Arc<Scene3D> {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        Some(std::sync::Arc::clone(self))
    }
}

impl IntoScene3DProp for Option<std::sync::Arc<Scene3D>> {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        self
    }
}

impl IntoScene3DProp for Option<&std::sync::Arc<Scene3D>> {
    fn into_scene3d_prop(self) -> Option<std::sync::Arc<Scene3D>> {
        self.map(std::sync::Arc::clone)
    }
}

#[allow(non_snake_case)]
pub fn Canvas3D(class: Option<&'static str>, children: Option<Vec<NodeBlueprint>>) -> View {
    let mut builder = Canvas3D::builder();
    if let Some(c) = class {
        builder = builder.class(c);
    }
    if let Some(ch) = children {
        builder = builder.children(ch);
    }
    builder.build()
}

#[allow(non_snake_case)]
pub struct Canvas3D {}

impl Canvas3D {
    pub fn builder() -> Canvas3DBuilder {
        Canvas3DBuilder::default()
    }
}

/// Conversion trait allowing `on_camera_change` on 3D viewports (`Canvas3D`, `SceneViewport`)
/// to accept closures, `Rc<dyn Fn(&OrbitControls)>`, or `Option<Rc<dyn Fn(&OrbitControls)>>`.
pub trait IntoCameraChangeProp {
    fn into_camera_change_prop(
        self,
    ) -> Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>>;
}

impl IntoCameraChangeProp for Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>> {
    fn into_camera_change_prop(
        self,
    ) -> Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>> {
        self
    }
}

impl IntoCameraChangeProp for std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)> {
    fn into_camera_change_prop(
        self,
    ) -> Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>> {
        Some(self)
    }
}

impl<F: Fn(&crate::orbit_controls::OrbitControls) + 'static> IntoCameraChangeProp for F {
    fn into_camera_change_prop(
        self,
    ) -> Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>> {
        Some(std::rc::Rc::new(self))
    }
}

/// Attaches built-in `OrbitControls` pointer drag (orbit/pan) and wheel (zoom) listeners
/// to a 3D canvas attribute list, invoking `cb` whenever the camera state changes.
///
/// When called inside an active Strata component render scope (such as [`Canvas3DBuilder::build`]
/// or `<SceneViewport>`), the controller is persisted via [`strata_dom::use_ref`] so sibling
/// reactive DOM rebuilds never drop active drag, pan, zoom, or damping state.
pub fn attach_orbit_controls_listeners(
    attrs: &mut Vec<Attribute>,
    scene: Option<&Scene3D>,
    width: Option<f32>,
    height: Option<f32>,
    cb: std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>,
) {
    use std::cell::RefCell;
    use std::rc::Rc;

    let slot =
        strata_dom::use_ref::<Option<Rc<RefCell<crate::orbit_controls::OrbitControls>>>>(None);
    let controls = {
        let mut guard = slot.borrow_mut();
        if let Some(existing) = guard.as_ref() {
            Rc::clone(existing)
        } else {
            let mut initial_controls = match scene {
                Some(s) => crate::orbit_controls::OrbitControls::from_scene(s),
                None => crate::orbit_controls::OrbitControls::default(),
            };
            initial_controls.enable_damping = false;
            let rc = Rc::new(RefCell::new(initial_controls));
            *guard = Some(Rc::clone(&rc));
            rc
        }
    };
    attach_orbit_controls_listeners_with(attrs, scene, width, height, controls, cb);
}

/// Attaches built-in `OrbitControls` pointer drag (orbit/pan) and wheel (zoom) listeners backed
/// by an explicit shared `Rc<RefCell<OrbitControls>>` controller.
pub fn attach_orbit_controls_listeners_with(
    attrs: &mut Vec<Attribute>,
    scene: Option<&Scene3D>,
    width: Option<f32>,
    height: Option<f32>,
    controls: std::rc::Rc<std::cell::RefCell<crate::orbit_controls::OrbitControls>>,
    cb: std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>,
) {
    use std::rc::Rc;
    use strata_dom::{Event, EventType};

    let fov_deg = match scene.map(|s| &s.camera) {
        Some(Camera3D::Perspective {
            fov_horizontal_deg, ..
        }) => *fov_horizontal_deg,
        _ => 60.0,
    };
    let fallback_vw = width.unwrap_or(800.0).max(1.0);
    let fallback_vh = height.unwrap_or(600.0).max(1.0);

    let ctrl_down = Rc::clone(&controls);
    attrs.push(Attribute::event_listener(
        EventType::PointerDown,
        move |ev: Event| {
            ev.stop_propagation();
            ev.set_pointer_capture(ev.pointer_id);
            let btn = ev.button.max(0) as u8;
            ctrl_down
                .borrow_mut()
                .on_pointer_down(ev.client_x as f32, ev.client_y as f32, btn);
        },
    ));

    let ctrl_move = Rc::clone(&controls);
    let cb_move = Rc::clone(&cb);
    attrs.push(Attribute::event_listener(
        EventType::PointerMove,
        move |ev: Event| {
            let changed = {
                let mut c = ctrl_move.borrow_mut();
                let active = c.active_mode != crate::orbit_controls::OrbitInteractionMode::None;
                if active {
                    let vw = if ev.width > 0.0 {
                        (ev.width as f32).max(1.0)
                    } else {
                        fallback_vw
                    };
                    let vh = if ev.height > 0.0 {
                        (ev.height as f32).max(1.0)
                    } else {
                        fallback_vh
                    };
                    c.on_pointer_move(ev.client_x as f32, ev.client_y as f32, vw, vh, fov_deg);
                }
                active
            };
            if changed {
                ev.stop_propagation();
                let c = ctrl_move.borrow();
                cb_move(&c);
            }
        },
    ));

    let ctrl_up = Rc::clone(&controls);
    attrs.push(Attribute::event_listener(
        EventType::PointerUp,
        move |ev: Event| {
            let was_active =
                ctrl_up.borrow().active_mode != crate::orbit_controls::OrbitInteractionMode::None;
            ctrl_up.borrow_mut().on_pointer_up();
            if was_active {
                ev.release_pointer_capture(ev.pointer_id);
                ev.stop_propagation();
            }
        },
    ));

    let ctrl_wheel = Rc::clone(&controls);
    let cb_wheel = Rc::clone(&cb);
    attrs.push(Attribute::event_listener(
        EventType::Wheel,
        move |ev: Event| {
            ev.prevent_default();
            ev.stop_propagation();
            {
                let mut c = ctrl_wheel.borrow_mut();
                c.on_wheel(ev.delta_y as f32);
            }
            let c = ctrl_wheel.borrow();
            cb_wheel(&c);
        },
    ));
}

#[derive(Default)]
pub struct Canvas3DBuilder {
    pub scene: Option<std::sync::Arc<Scene3D>>,
    pub retained: Option<RetainedScene3D>,
    pub uncapped: bool,
    pub responsive: bool,
    pub class: Option<strata_dom::ClassList>,
    pub style: Option<String>,
    pub id: Option<String>,
    pub title: Option<String>,
    pub __strata_key: Option<String>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub orbit_controls:
        Option<std::rc::Rc<std::cell::RefCell<crate::orbit_controls::OrbitControls>>>,
    pub on_camera_change: Option<std::rc::Rc<dyn Fn(&crate::orbit_controls::OrbitControls)>>,
    pub events: Vec<Attribute>,
    pub children: Option<Vec<NodeBlueprint>>,
}

impl Canvas3DBuilder {
    pub fn scene(mut self, scene: impl IntoScene3DProp) -> Self {
        self.scene = scene.into_scene3d_prop();
        self
    }

    pub fn class(mut self, class: impl strata_dom::IntoClassList) -> Self {
        self.class = Some(class.into_class_list());
        self
    }

    pub fn style(mut self, style: impl Into<String>) -> Self {
        self.style = Some(style.into());
        self
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn title(mut self, title: impl strata_dom::IntoOptionalString) -> Self {
        self.title = title.into_optional_string();
        self
    }

    pub fn key(mut self, key: impl std::fmt::Display) -> Self {
        self.__strata_key = Some(key.to_string());
        self
    }

    pub fn width(mut self, width: impl Into<Option<f32>>) -> Self {
        self.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Option<f32>>) -> Self {
        self.height = height.into();
        self
    }

    /// When `true`, omits inline `width`/`height` attributes so CSS/flex classes
    /// (`w-full h-full`, `flex-1`, split panes) control the resolved viewport size.
    pub fn responsive(mut self, responsive: bool) -> Self {
        self.responsive = responsive;
        self
    }

    /// Supplies a caller-managed shared [`crate::orbit_controls::OrbitControls`] handle so
    /// camera interaction state is owned externally and survives arbitrary DOM rebuilds.
    pub fn orbit_controls(
        mut self,
        controls: impl Into<
            Option<std::rc::Rc<std::cell::RefCell<crate::orbit_controls::OrbitControls>>>,
        >,
    ) -> Self {
        self.orbit_controls = controls.into();
        self
    }

    pub fn on_camera_change(mut self, cb: impl IntoCameraChangeProp) -> Self {
        self.on_camera_change = cb.into_camera_change_prop();
        self
    }

    pub fn on_camera_change_fn(
        mut self,
        cb: impl Fn(&crate::orbit_controls::OrbitControls) + 'static,
    ) -> Self {
        self.on_camera_change = Some(std::rc::Rc::new(cb));
        self
    }

    fn push_event<Args>(
        mut self,
        ty: strata_dom::EventType,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.events.push(Attribute::event_listener(ty, handler));
        self
    }

    pub fn onmousedown<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::MouseDown, handler)
    }

    pub fn onmousedown_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::MouseDown, handler)
    }

    pub fn onmousemove<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::MouseMove, handler)
    }

    pub fn onmousemove_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::MouseMove, handler)
    }

    pub fn onmouseup<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::MouseUp, handler)
    }

    pub fn onmouseup_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::MouseUp, handler)
    }

    pub fn onmouseenter<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::MouseEnter, handler)
    }

    pub fn onmouseenter_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::MouseEnter, handler)
    }

    pub fn onmouseleave<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::MouseLeave, handler)
    }

    pub fn onmouseleave_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::MouseLeave, handler)
    }

    pub fn onwheel<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::Wheel, handler)
    }

    pub fn onwheel_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::Wheel, handler)
    }

    pub fn onpointerdown<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::PointerDown, handler)
    }

    pub fn onpointerdown_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::PointerDown, handler)
    }

    pub fn onpointermove<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::PointerMove, handler)
    }

    pub fn onpointermove_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::PointerMove, handler)
    }

    pub fn onpointerup<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::PointerUp, handler)
    }

    pub fn onpointerup_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::PointerUp, handler)
    }

    pub fn onclick<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::Click, handler)
    }

    pub fn onclick_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::Click, handler)
    }

    pub fn ondblclick<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::DblClick, handler)
    }

    pub fn ondblclick_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::DblClick, handler)
    }

    pub fn oncontextmenu<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::ContextMenu, handler)
    }

    pub fn oncontextmenu_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::ContextMenu, handler)
    }

    pub fn onresize<Args>(
        self,
        handler: impl strata_dom::EventHandlerMarker<Args> + 'static,
    ) -> Self {
        self.push_event(strata_dom::EventType::Resize, handler)
    }

    pub fn onresize_fn(self, handler: impl Fn(strata_dom::Event) + 'static) -> Self {
        self.push_event(strata_dom::EventType::Resize, handler)
    }

    /// Binds a persistent [`RetainedScene3D`] handle for out-of-band zero-rebuild GPU updates.
    pub fn retained(mut self, handle: impl Into<Option<RetainedScene3D>>) -> Self {
        self.retained = handle.into();
        self
    }

    /// Opts this 3D canvas into uncapped vsync-off presentation when supported by the surface.
    pub fn uncapped(mut self, uncapped: bool) -> Self {
        self.uncapped = uncapped;
        self
    }

    pub fn children(mut self, children: impl strata_dom::IntoChildren<Vec<NodeBlueprint>>) -> Self {
        self.children = Some(children.into_children());
        self
    }

    pub fn build(self) -> View {
        let stable_key = self.__strata_key.clone().or_else(|| self.id.clone());
        let stable_key_for_scope = stable_key.clone();
        let render = move || {
            let _scope =
                strata_dom::ComponentScopeGuard::enter(concat!(module_path!(), "::Canvas3D"));
            // Reserve a stable hook slot unconditionally so toggling `on_camera_change`
            // never shifts subsequent hooks or resets persisted OrbitControls state.
            let persisted_controls = if let Some(ref k) = stable_key {
                strata_dom::use_keyed_ref::<
                    Option<std::rc::Rc<std::cell::RefCell<crate::orbit_controls::OrbitControls>>>,
                >(format!("strata.canvas3d.orbit:{k}"), || None)
            } else {
                strata_dom::use_ref::<
                    Option<std::rc::Rc<std::cell::RefCell<crate::orbit_controls::OrbitControls>>>,
                >(None)
            };
            let is_responsive = self.responsive || (self.width.is_none() && self.height.is_none());

            let mut attrs = Vec::with_capacity(7 + self.events.len());
            attrs.push(Attribute::property("data-strata-canvas3d", "true"));
            if self.uncapped {
                attrs.push(Attribute::property("data-strata-uncapped", "true"));
            }
            if let Some(id) = self.id {
                attrs.push(Attribute::property("id", id));
            }
            if let Some(key) = self.__strata_key {
                attrs.push(Attribute::property("key", key));
            }
            if let Some(title) = self.title {
                attrs.push(Attribute::property("title", title));
            }
            if !is_responsive {
                if let Some(w) = self.width {
                    attrs.push(Attribute::property("width", w.to_string()));
                }
                if let Some(h) = self.height {
                    attrs.push(Attribute::property("height", h.to_string()));
                }
            }
            if let Some(style) = self.style {
                attrs.push(Attribute::property("style", style));
            }
            attrs.extend(self.events);
            let effective_scene = match (self.scene, self.retained) {
                (Some(mut scene), Some(retained)) => {
                    if scene.retained_handle().is_none() {
                        let s = std::sync::Arc::make_mut(&mut scene);
                        s.set_retained_handle(Some(retained));
                    }
                    Some(scene)
                }
                (Some(scene), None) => Some(scene),
                (None, Some(retained)) => Some(retained.canvas_scene_arc()),
                (None, None) => None,
            };
            if let Some(cb) = self.on_camera_change {
                let controls = if let Some(external) = self.orbit_controls {
                    external
                } else {
                    let mut guard = persisted_controls.borrow_mut();
                    if let Some(existing) = guard.as_ref() {
                        std::rc::Rc::clone(existing)
                    } else {
                        let mut initial = match effective_scene.as_deref() {
                            Some(s) => crate::orbit_controls::OrbitControls::from_scene(s),
                            None => crate::orbit_controls::OrbitControls::default(),
                        };
                        initial.enable_damping = false;
                        let rc = std::rc::Rc::new(std::cell::RefCell::new(initial));
                        *guard = Some(std::rc::Rc::clone(&rc));
                        rc
                    }
                };
                attach_orbit_controls_listeners_with(
                    &mut attrs,
                    effective_scene.as_deref(),
                    if is_responsive { None } else { self.width },
                    if is_responsive { None } else { self.height },
                    controls,
                    cb,
                );
            }
            if let Some(scene) = effective_scene {
                let payload: std::sync::Arc<dyn std::any::Any + Send + Sync> = scene;
                attrs.push(Attribute::scene_payload_arc(payload));
            }
            View::new(NodeBlueprint::element(
                Tag::Canvas,
                self.class.unwrap_or_default(),
                attrs,
                self.children.unwrap_or_default(),
            ))
        };

        if let Some(k) = stable_key_for_scope {
            strata_dom::with_component_key(k, render)
        } else {
            render()
        }
    }
}
