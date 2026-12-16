//! Top-layer `<Portal>` component and `create_portal` / `create_anchored_portal` primitives.
//!
//! Renders dropdowns, context menus, popovers, tooltips, and modals in the root Top Layer
//! (analogous to React's `createPortal(children, document.body)` combined with Floating UI /
//! CSS Anchor Positioning), escaping any nested `overflow-hidden`, `overflow-y-auto`,
//! `transform`, `filter`, `backdrop-filter`, or atomic `z-index` stacking contexts while
//! preserving full reactive signal & event closure routing in place.

use crate::{
    Attribute, ClassList, Event, EventHandlerMarker, EventType, IntoNodeBlueprint, NodeBlueprint,
    Tag, View,
};

/// Placement of an anchored top-layer `<Portal>` relative to its trigger element's live box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AnchorPlacement {
    Bottom,
    BottomStart,
    #[default]
    BottomEnd,
    Top,
    TopStart,
    TopEnd,
    Left,
    LeftStart,
    LeftEnd,
    Right,
    RightStart,
    RightEnd,
}

impl AnchorPlacement {
    /// Parses a placement string such as `"bottom-end"`, `"top-end"`, `"bottom-start"`, etc.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bottom" | "block-end" => Some(Self::Bottom),
            "bottom-start" | "bottom_start" | "bottom-left" => Some(Self::BottomStart),
            "bottom-end" | "bottom_end" | "bottom-right" => Some(Self::BottomEnd),
            "top" | "block-start" => Some(Self::Top),
            "top-start" | "top_start" | "top-left" => Some(Self::TopStart),
            "top-end" | "top_end" | "top-right" => Some(Self::TopEnd),
            "left" | "inline-start" => Some(Self::Left),
            "left-start" | "left_start" | "left-top" => Some(Self::LeftStart),
            "left-end" | "left_end" | "left-bottom" => Some(Self::LeftEnd),
            "right" | "inline-end" => Some(Self::Right),
            "right-start" | "right_start" | "right-top" => Some(Self::RightStart),
            "right-end" | "right_end" | "right-bottom" => Some(Self::RightEnd),
            _ => None,
        }
    }

    /// Canonical kebab-case string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::BottomStart => "bottom-start",
            Self::BottomEnd => "bottom-end",
            Self::Top => "top",
            Self::TopStart => "top-start",
            Self::TopEnd => "top-end",
            Self::Left => "left",
            Self::LeftStart => "left-start",
            Self::LeftEnd => "left-end",
            Self::Right => "right",
            Self::RightStart => "right-start",
            Self::RightEnd => "right-end",
        }
    }

    /// Opposite primary-axis placement preserving cross-axis alignment (`bottom-end <-> top-end`).
    pub const fn opposite(self) -> Self {
        match self {
            Self::Bottom => Self::Top,
            Self::BottomStart => Self::TopStart,
            Self::BottomEnd => Self::TopEnd,
            Self::Top => Self::Bottom,
            Self::TopStart => Self::BottomStart,
            Self::TopEnd => Self::BottomEnd,
            Self::Left => Self::Right,
            Self::LeftStart => Self::RightStart,
            Self::LeftEnd => Self::RightEnd,
            Self::Right => Self::Left,
            Self::RightStart => Self::LeftStart,
            Self::RightEnd => Self::LeftEnd,
        }
    }
}

impl From<&str> for AnchorPlacement {
    fn from(s: &str) -> Self {
        Self::parse(s).unwrap_or_default()
    }
}

impl From<String> for AnchorPlacement {
    fn from(s: String) -> Self {
        Self::parse(&s).unwrap_or_default()
    }
}

impl std::fmt::Display for AnchorPlacement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Conversion helper accepting string or optional string values on `<Portal anchor=...>` props.
pub trait IntoPortalOptString {
    fn into_portal_opt_string(self) -> Option<String>;
}

impl IntoPortalOptString for &str {
    fn into_portal_opt_string(self) -> Option<String> {
        let trimmed = self.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

impl IntoPortalOptString for String {
    fn into_portal_opt_string(self) -> Option<String> {
        self.as_str().into_portal_opt_string()
    }
}

impl IntoPortalOptString for &String {
    fn into_portal_opt_string(self) -> Option<String> {
        self.as_str().into_portal_opt_string()
    }
}

impl IntoPortalOptString for Option<&str> {
    fn into_portal_opt_string(self) -> Option<String> {
        self.and_then(IntoPortalOptString::into_portal_opt_string)
    }
}

impl IntoPortalOptString for Option<String> {
    fn into_portal_opt_string(self) -> Option<String> {
        self.and_then(IntoPortalOptString::into_portal_opt_string)
    }
}

/// Conversion helper accepting `f32`, `i32`, `&str`, or `String` on `<Portal offset=...>`.
pub trait IntoPortalF32 {
    fn into_portal_f32(self) -> f32;
}

impl IntoPortalF32 for f32 {
    fn into_portal_f32(self) -> f32 {
        self
    }
}

impl IntoPortalF32 for f64 {
    fn into_portal_f32(self) -> f32 {
        self as f32
    }
}

impl IntoPortalF32 for i32 {
    fn into_portal_f32(self) -> f32 {
        self as f32
    }
}

impl IntoPortalF32 for &str {
    fn into_portal_f32(self) -> f32 {
        self.trim()
            .trim_end_matches("px")
            .trim()
            .parse::<f32>()
            .unwrap_or(0.0)
    }
}

impl IntoPortalF32 for String {
    fn into_portal_f32(self) -> f32 {
        self.as_str().into_portal_f32()
    }
}

/// Conversion helper accepting `bool` or `"true"` / `"false"` strings on `<Portal flip=...>`.
pub trait IntoPortalBool {
    fn into_portal_bool(self) -> bool;
}

impl IntoPortalBool for bool {
    fn into_portal_bool(self) -> bool {
        self
    }
}

impl IntoPortalBool for &str {
    fn into_portal_bool(self) -> bool {
        !matches!(
            self.trim().to_ascii_lowercase().as_str(),
            "false" | "0" | "no" | "off"
        )
    }
}

/// Root Top-Layer `<Portal>` RSX component.
///
/// # Examples
/// ```ignore
/// rsx! {
///     <button id="card-1-trigger" onclick={toggle}>"..."</button>
///     if open.get() {
///         <Portal anchor="card-1-trigger" placement="bottom-end" offset={6.0}>
///             <div class="w-48 rounded-lg bg-zinc-900 border border-zinc-800 p-1 shadow-xl">
///                 <button onclick={uninstall}>"Uninstall"</button>
///             </div>
///         </Portal>
///     }
/// }
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct Portal();

impl Portal {
    pub fn builder() -> PortalBuilder {
        PortalBuilder::default()
    }
}

impl IntoNodeBlueprint for Portal {
    fn into_node_blueprint(self) -> NodeBlueprint {
        PortalBuilder::default().build().root
    }
}

/// Companion RSX builder for [`Portal`].
#[derive(Default)]
pub struct PortalBuilder {
    id: Option<String>,
    anchor: Option<String>,
    anchor_point: Option<(f32, f32)>,
    placement: Option<AnchorPlacement>,
    offset: Option<f32>,
    flip: Option<bool>,
    shift: Option<bool>,
    padding: Option<f32>,
    match_width: Option<bool>,
    min_width_from_anchor: Option<bool>,
    backdrop: Option<bool>,
    backdrop_inset_top: Option<f32>,
    modal: Option<bool>,
    escape_dismiss: Option<bool>,
    class: Option<ClassList>,
    style: Option<String>,
    onclick: Option<Attribute>,
    onmousedown: Option<Attribute>,
    children: Vec<NodeBlueprint>,
}

impl PortalBuilder {
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn anchor(mut self, anchor: impl IntoPortalOptString) -> Self {
        self.anchor = anchor.into_portal_opt_string();
        self
    }

    pub fn anchor_id(mut self, anchor: impl IntoPortalOptString) -> Self {
        self.anchor = anchor.into_portal_opt_string();
        self
    }

    pub fn position_anchor(mut self, anchor: impl IntoPortalOptString) -> Self {
        self.anchor = anchor.into_portal_opt_string();
        self
    }

    /// Anchors this Top-Layer portal to viewport coordinates `(x, y)` (treated as a zero-area
    /// `Rect { x, y, width: 0.0, height: 0.0 }`) with automatic collision flipping and clamping.
    pub fn anchor_point(mut self, x: f32, y: f32) -> Self {
        self.anchor_point = Some((x, y));
        self
    }

    /// Single-argument tuple variant of [`Self::anchor_point`] ergonomic inside `rsx!` props
    /// (e.g., `<Portal anchor_coords={(x, y)} />`).
    pub fn anchor_coords(mut self, point: (f32, f32)) -> Self {
        self.anchor_point = Some(point);
        self
    }

    pub fn placement(mut self, placement: impl Into<AnchorPlacement>) -> Self {
        self.placement = Some(placement.into());
        self
    }

    pub fn offset(mut self, offset: impl IntoPortalF32) -> Self {
        self.offset = Some(offset.into_portal_f32());
        self
    }

    pub fn flip(mut self, flip: impl IntoPortalBool) -> Self {
        self.flip = Some(flip.into_portal_bool());
        self
    }

    pub fn shift(mut self, shift: impl IntoPortalBool) -> Self {
        self.shift = Some(shift.into_portal_bool());
        self
    }

    pub fn padding(mut self, padding: impl IntoPortalF32) -> Self {
        self.padding = Some(padding.into_portal_f32());
        self
    }

    pub fn viewport_padding(mut self, padding: impl IntoPortalF32) -> Self {
        self.padding = Some(padding.into_portal_f32());
        self
    }

    pub fn match_width(mut self, match_width: impl IntoPortalBool) -> Self {
        self.match_width = Some(match_width.into_portal_bool());
        self
    }

    pub fn min_width_from_anchor(mut self, min_width_from_anchor: impl IntoPortalBool) -> Self {
        self.min_width_from_anchor = Some(min_width_from_anchor.into_portal_bool());
        self
    }

    /// Marks this portal element as a dismissal backdrop (`data-portal-backdrop="true"`),
    /// enabling titlebar drag/window-control passthrough and default cursor handling.
    pub fn backdrop(mut self, is_backdrop: impl IntoPortalBool) -> Self {
        self.backdrop = Some(is_backdrop.into_portal_bool());
        self
    }

    /// Insets the top edge of a backdrop portal by `px` pixels (useful for leaving a frameless
    /// custom titlebar uncovered by a modal scrim).
    pub fn backdrop_inset_top(mut self, px: impl IntoPortalF32) -> Self {
        self.backdrop_inset_top = Some(px.into_portal_f32().max(0.0));
        self
    }

    /// Marks this portal backdrop as modal (`true`), swallowing outside right-clicks and keeping
    /// the modal open when dragging a frameless titlebar.
    pub fn modal(mut self, is_modal: impl IntoPortalBool) -> Self {
        self.modal = Some(is_modal.into_portal_bool());
        self
    }

    /// Controls whether pressing `Escape` dismisses this portal (`true` by default for dismissable
    /// backdrops; set to `false` to opt out).
    pub fn escape_dismiss(mut self, enabled: impl IntoPortalBool) -> Self {
        self.escape_dismiss = Some(enabled.into_portal_bool());
        self
    }

    pub fn class(mut self, class: impl Into<ClassList>) -> Self {
        self.class = Some(class.into());
        self
    }

    pub fn style(mut self, style: impl Into<String>) -> Self {
        self.style = Some(style.into());
        self
    }

    pub fn onclick<Args, F: EventHandlerMarker<Args> + 'static>(mut self, handler: F) -> Self {
        self.onclick = Some(Attribute::event_listener(EventType::Click, handler));
        self
    }

    pub fn onmousedown<Args, F: EventHandlerMarker<Args> + 'static>(mut self, handler: F) -> Self {
        self.onmousedown = Some(Attribute::event_listener(EventType::MouseDown, handler));
        self
    }

    pub fn children(mut self, children: Vec<NodeBlueprint>) -> Self {
        self.children = children;
        self
    }

    pub fn build(self) -> View {
        let mut attrs = Vec::with_capacity(10);
        attrs.push(Attribute::property("data-portal", "true"));
        if let Some(id) = self.id {
            attrs.push(Attribute::property("id", id));
        }
        if let Some(anchor) = self.anchor {
            attrs.push(Attribute::property("data-portal-anchor", anchor));
        }
        if let Some((ax, ay)) = self.anchor_point {
            attrs.push(Attribute::property("data-portal-anchor-x", ax.to_string()));
            attrs.push(Attribute::property("data-portal-anchor-y", ay.to_string()));
        }
        if let Some(placement) = self.placement {
            attrs.push(Attribute::property(
                "data-portal-placement",
                placement.as_str(),
            ));
        }
        if let Some(offset) = self.offset {
            attrs.push(Attribute::property(
                "data-portal-offset",
                offset.to_string(),
            ));
        }
        if let Some(flip) = self.flip {
            attrs.push(Attribute::property(
                "data-portal-flip",
                if flip { "true" } else { "false" },
            ));
        }
        if let Some(shift) = self.shift {
            attrs.push(Attribute::property(
                "data-portal-shift",
                if shift { "true" } else { "false" },
            ));
        }
        if let Some(padding) = self.padding {
            attrs.push(Attribute::property(
                "data-portal-padding",
                padding.to_string(),
            ));
        }
        if let Some(match_width) = self.match_width {
            attrs.push(Attribute::property(
                "data-portal-match-width",
                if match_width { "true" } else { "false" },
            ));
        }
        if let Some(min_width_from_anchor) = self.min_width_from_anchor {
            attrs.push(Attribute::property(
                "data-portal-min-width",
                if min_width_from_anchor {
                    "true"
                } else {
                    "false"
                },
            ));
        }
        let is_backdrop = self
            .backdrop
            .unwrap_or_else(|| self.backdrop_inset_top.is_some());
        if is_backdrop {
            attrs.push(Attribute::property("data-portal-backdrop", "true"));
        }
        if let Some(is_modal) = self.modal {
            attrs.push(Attribute::property(
                "data-portal-modal",
                if is_modal { "true" } else { "false" },
            ));
        }
        if let Some(escape_dismiss) = self.escape_dismiss {
            attrs.push(Attribute::property(
                "data-portal-dismissable",
                if escape_dismiss { "true" } else { "false" },
            ));
        }

        let mut style = self.style;
        let classes = if let Some(inset_top) = self.backdrop_inset_top {
            attrs.push(Attribute::property(
                "data-portal-backdrop-inset-top",
                inset_top.to_string(),
            ));
            let top_decl = format!("top: {inset_top}px; left: 0px; right: 0px; bottom: 0px;");
            style = Some(match style {
                Some(existing) if !existing.trim().is_empty() => format!("{existing}; {top_decl}"),
                _ => top_decl,
            });
            self.class.unwrap_or_else(|| ClassList::from("fixed"))
        } else {
            self.class.unwrap_or_default()
        };
        if let Some(style) = style {
            attrs.push(Attribute::property("style", style));
        }
        if let Some(onmousedown) = self.onmousedown {
            attrs.push(onmousedown);
        }
        if let Some(onclick) = self.onclick {
            attrs.push(onclick);
        }

        View::new(NodeBlueprint::element(
            Tag::Custom("portal"),
            classes,
            attrs,
            self.children,
        ))
    }
}

/// Functional React-style `createPortal(children)` helper rendering `children` in the root
/// Top Layer above all document stacking contexts and outside any ancestor overflow clips.
pub fn create_portal(children: impl IntoNodeBlueprint) -> View {
    Portal::builder()
        .children(vec![children.into_node_blueprint()])
        .build()
}

/// Functional `create_anchored_portal` helper rendering `children` in the root Top Layer
/// anchored to `anchor_id`'s live post-scroll bounding box with automatic viewport collision
/// flipping (`bottom-end <-> top-end`, `left <-> right`) and viewport padding clamp.
pub fn create_anchored_portal(
    anchor_id: impl Into<String>,
    placement: impl Into<AnchorPlacement>,
    offset: f32,
    children: impl IntoNodeBlueprint,
) -> View {
    Portal::builder()
        .anchor(anchor_id.into())
        .placement(placement)
        .offset(offset)
        .children(vec![children.into_node_blueprint()])
        .build()
}

fn build_transient_portal_backdrop<Args, F>(on_dismiss: F) -> NodeBlueprint
where
    F: EventHandlerMarker<Args> + 'static,
{
    let shared_dismiss: std::rc::Rc<dyn Fn(Event)> =
        std::rc::Rc::new(move |ev: Event| on_dismiss.call_handler(ev));
    let on_down = std::rc::Rc::clone(&shared_dismiss);
    let on_click = shared_dismiss;
    NodeBlueprint::element(
        Tag::Custom("portal"),
        "fixed inset-0",
        vec![
            Attribute::property("data-portal", "true"),
            Attribute::property("data-portal-backdrop", "true"),
            Attribute::property("data-portal-dismissable", "true"),
            Attribute::property("data-portal-dismiss-on-passthrough", "true"),
            Attribute::event_listener(EventType::MouseDown, move |ev: Event| {
                on_down(ev);
            }),
            Attribute::event_listener(EventType::Click, move |ev: Event| {
                on_click(ev);
            }),
        ],
        Vec::new(),
    )
}

/// Convenience helper for wrapping a dismissable outside backdrop + anchored menu in the Top Layer.
///
/// Dismisses on outside primary/secondary/middle `MouseDown`, `Click`, or `Escape` (LIFO).
pub fn create_dropdown_portal<Args, F>(
    anchor_id: impl Into<String>,
    placement: impl Into<AnchorPlacement>,
    offset: f32,
    on_dismiss: F,
    menu: impl IntoNodeBlueprint,
) -> View
where
    F: EventHandlerMarker<Args> + 'static,
{
    let backdrop = build_transient_portal_backdrop(on_dismiss);
    let anchored_menu = Portal::builder()
        .anchor(anchor_id.into())
        .placement(placement)
        .offset(offset)
        .min_width_from_anchor(true)
        .children(vec![menu.into_node_blueprint()])
        .build()
        .root;
    View::new(NodeBlueprint::Fragment(vec![backdrop, anchored_menu]))
}

/// Convenience helper for spawning a coordinate-anchored Top-Layer context menu at viewport point
/// `(x, y)` with automatic collision flipping, viewport-padding clamping, LIFO `Escape` dismissal,
/// and outside primary/secondary `MouseDown` dismissal.
pub fn create_context_menu_portal<Args, F>(
    x: f32,
    y: f32,
    on_dismiss: F,
    menu: impl IntoNodeBlueprint,
) -> View
where
    F: EventHandlerMarker<Args> + 'static,
{
    let backdrop = build_transient_portal_backdrop(on_dismiss);
    let anchored_menu = Portal::builder()
        .anchor_point(x, y)
        .placement(AnchorPlacement::BottomStart)
        .offset(0.0)
        .flip(true)
        .shift(true)
        .padding(8.0)
        .children(vec![menu.into_node_blueprint()])
        .build()
        .root;
    View::new(NodeBlueprint::Fragment(vec![backdrop, anchored_menu]))
}

/// Convenience helper for rendering a non-blocking, viewport-clamped Top-Layer tooltip anchored to
/// `anchor_id` with automatic axis flipping and zero layout shift.
pub fn create_tooltip_portal(
    anchor_id: impl Into<String>,
    placement: impl Into<AnchorPlacement>,
    offset: f32,
    tooltip_id: impl Into<String>,
    content: impl IntoNodeBlueprint,
) -> View {
    let tooltip_id = tooltip_id.into();
    let mut portal = Portal::builder()
        .id(tooltip_id)
        .anchor(anchor_id.into())
        .placement(placement)
        .offset(offset)
        .flip(true)
        .shift(true)
        .padding(8.0)
        .class("pointer-events-none")
        .children(vec![content.into_node_blueprint()])
        .build();
    if let NodeBlueprint::Element {
        ref mut attributes, ..
    } = portal.root
    {
        attributes.push(Attribute::property("role", "tooltip"));
        attributes.push(Attribute::property("data-portal-tooltip", "true"));
    }
    portal
}
