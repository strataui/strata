use std::rc::Rc;

use crate::blueprint::{NodeBlueprint, View};
use crate::events::Event;
use crate::reactive;

/// Ergonomic conversion into `Option<String>` for `#[component]` builder setters.
///
/// Accepts string literals (`"hello"`), `String`, `&String`, `Cow<'_, str>`, `Option<String>`,
/// and bare `None` without `.to_string()` boilerplate or type-inference ambiguity.
pub trait IntoOptionalString {
    fn into_optional_string(self) -> Option<String>;
}

impl IntoOptionalString for String {
    #[inline]
    fn into_optional_string(self) -> Option<String> {
        Some(self)
    }
}

impl IntoOptionalString for &str {
    #[inline]
    fn into_optional_string(self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalString for &String {
    #[inline]
    fn into_optional_string(self) -> Option<String> {
        Some(self.clone())
    }
}

impl IntoOptionalString for std::borrow::Cow<'_, str> {
    #[inline]
    fn into_optional_string(self) -> Option<String> {
        Some(self.into_owned())
    }
}

impl IntoOptionalString for Option<String> {
    #[inline]
    fn into_optional_string(self) -> Option<String> {
        self
    }
}

/// Converts RSX children lists (`Vec<NodeBlueprint>`), single `NodeBlueprint`, or `View` values
/// into the `children` parameter type declared on a `#[component]` (`View`, `NodeBlueprint`,
/// `Vec<NodeBlueprint>`, or their `Option<...>` forms).
pub trait IntoChildren<Target> {
    fn into_children(self) -> Target;
}

impl IntoChildren<Vec<NodeBlueprint>> for Vec<NodeBlueprint> {
    #[inline]
    fn into_children(self) -> Vec<NodeBlueprint> {
        self
    }
}

impl IntoChildren<Vec<NodeBlueprint>> for Option<Vec<NodeBlueprint>> {
    #[inline]
    fn into_children(self) -> Vec<NodeBlueprint> {
        self.unwrap_or_default()
    }
}

impl IntoChildren<Vec<NodeBlueprint>> for NodeBlueprint {
    #[inline]
    fn into_children(mut self) -> Vec<NodeBlueprint> {
        match &mut self {
            NodeBlueprint::Empty => Vec::new(),
            NodeBlueprint::Fragment(children) => std::mem::take(children),
            _ => vec![self],
        }
    }
}

impl IntoChildren<Vec<NodeBlueprint>> for View {
    #[inline]
    fn into_children(self) -> Vec<NodeBlueprint> {
        self.root.into_children()
    }
}

impl IntoChildren<View> for View {
    #[inline]
    fn into_children(self) -> View {
        self
    }
}

impl IntoChildren<View> for NodeBlueprint {
    #[inline]
    fn into_children(self) -> View {
        View::new(self)
    }
}

impl IntoChildren<View> for Vec<NodeBlueprint> {
    #[inline]
    fn into_children(mut self) -> View {
        match self.len() {
            0 => View::new(NodeBlueprint::Empty),
            1 => View::new(self.remove(0)),
            _ => View::new(NodeBlueprint::Fragment(self)),
        }
    }
}

impl IntoChildren<View> for Option<Vec<NodeBlueprint>> {
    #[inline]
    fn into_children(self) -> View {
        self.unwrap_or_default().into_children()
    }
}

impl IntoChildren<NodeBlueprint> for NodeBlueprint {
    #[inline]
    fn into_children(self) -> NodeBlueprint {
        self
    }
}

impl IntoChildren<NodeBlueprint> for View {
    #[inline]
    fn into_children(self) -> NodeBlueprint {
        self.root
    }
}

impl IntoChildren<NodeBlueprint> for Vec<NodeBlueprint> {
    #[inline]
    fn into_children(self) -> NodeBlueprint {
        IntoChildren::<View>::into_children(self).root
    }
}

impl IntoChildren<Option<Vec<NodeBlueprint>>> for Option<Vec<NodeBlueprint>> {
    #[inline]
    fn into_children(self) -> Option<Vec<NodeBlueprint>> {
        self
    }
}

impl IntoChildren<Option<Vec<NodeBlueprint>>> for Vec<NodeBlueprint> {
    #[inline]
    fn into_children(self) -> Option<Vec<NodeBlueprint>> {
        Some(self)
    }
}

impl IntoChildren<Option<Vec<NodeBlueprint>>> for View {
    #[inline]
    fn into_children(self) -> Option<Vec<NodeBlueprint>> {
        Some(self.into_children())
    }
}

impl IntoChildren<Option<Vec<NodeBlueprint>>> for NodeBlueprint {
    #[inline]
    fn into_children(self) -> Option<Vec<NodeBlueprint>> {
        Some(self.into_children())
    }
}

impl IntoChildren<Option<View>> for Option<View> {
    #[inline]
    fn into_children(self) -> Option<View> {
        self
    }
}

impl IntoChildren<Option<View>> for View {
    #[inline]
    fn into_children(self) -> Option<View> {
        Some(self)
    }
}

impl IntoChildren<Option<View>> for Vec<NodeBlueprint> {
    #[inline]
    fn into_children(self) -> Option<View> {
        Some(self.into_children())
    }
}

impl IntoChildren<Option<View>> for NodeBlueprint {
    #[inline]
    fn into_children(self) -> Option<View> {
        Some(View::new(self))
    }
}

impl IntoChildren<Option<NodeBlueprint>> for Option<NodeBlueprint> {
    #[inline]
    fn into_children(self) -> Option<NodeBlueprint> {
        self
    }
}

impl IntoChildren<Option<NodeBlueprint>> for NodeBlueprint {
    #[inline]
    fn into_children(self) -> Option<NodeBlueprint> {
        Some(self)
    }
}

impl IntoChildren<Option<NodeBlueprint>> for Vec<NodeBlueprint> {
    #[inline]
    fn into_children(self) -> Option<NodeBlueprint> {
        Some(self.into_children())
    }
}

impl IntoChildren<Option<NodeBlueprint>> for View {
    #[inline]
    fn into_children(self) -> Option<NodeBlueprint> {
        Some(self.root)
    }
}

/// Trait abstracting event handlers accepting `()` or `(Event)`.
pub trait EventHandlerMarker<Args> {
    fn call_handler(&self, event: Event);
}

impl<F: Fn(Event) + 'static> EventHandlerMarker<(Event,)> for F {
    fn call_handler(&self, event: Event) {
        (self)(event);
    }
}

impl<F: Fn() + 'static> EventHandlerMarker<()> for F {
    fn call_handler(&self, _event: Event) {
        (self)();
    }
}

impl EventHandlerMarker<()> for Rc<dyn Fn()> {
    fn call_handler(&self, _event: Event) {
        (self)();
    }
}

impl EventHandlerMarker<(Event,)> for Rc<dyn Fn(Event)> {
    fn call_handler(&self, event: Event) {
        (self)(event);
    }
}

impl<F: Fn(Event) + 'static> EventHandlerMarker<(Rc<()>, Event)> for Rc<F> {
    fn call_handler(&self, event: Event) {
        (self)(event);
    }
}

impl<F: Fn() + 'static> EventHandlerMarker<(Rc<()>,)> for Rc<F> {
    fn call_handler(&self, _event: Event) {
        (self)();
    }
}

impl<Args, F: EventHandlerMarker<Args>> EventHandlerMarker<Args> for Option<F> {
    fn call_handler(&self, event: Event) {
        if let Some(ref handler) = self {
            handler.call_handler(event);
        }
    }
}

/// Trait abstracting input/change value handlers accepting `()` or `(String)`.
pub trait ValueHandlerMarker<Args> {
    fn call_handler(&self, val: String);
}

impl<F: Fn(String) + 'static> ValueHandlerMarker<(String,)> for F {
    fn call_handler(&self, val: String) {
        (self)(val);
    }
}

impl<F: Fn() + 'static> ValueHandlerMarker<()> for F {
    fn call_handler(&self, _val: String) {
        (self)();
    }
}

impl ValueHandlerMarker<(String,)> for Rc<dyn Fn(String)> {
    fn call_handler(&self, val: String) {
        (self)(val);
    }
}

impl ValueHandlerMarker<()> for Rc<dyn Fn()> {
    fn call_handler(&self, _val: String) {
        (self)();
    }
}

impl<F: Fn(String) + 'static> ValueHandlerMarker<(Rc<()>, String)> for Rc<F> {
    fn call_handler(&self, val: String) {
        (self)(val);
    }
}

impl<F: Fn() + 'static> ValueHandlerMarker<(Rc<()>,)> for Rc<F> {
    fn call_handler(&self, _val: String) {
        (self)();
    }
}

impl<Args, F: ValueHandlerMarker<Args>> ValueHandlerMarker<Args> for Option<F> {
    fn call_handler(&self, val: String) {
        if let Some(ref handler) = self {
            handler.call_handler(val);
        }
    }
}

/// Universal trait converting Rust expressions into `NodeBlueprint` in RSX children.
pub trait IntoNodeBlueprint {
    fn into_node_blueprint(self) -> NodeBlueprint;
}

impl IntoNodeBlueprint for NodeBlueprint {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        self
    }
}

impl IntoNodeBlueprint for View {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        self.root
    }
}

impl IntoNodeBlueprint for () {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        NodeBlueprint::Empty
    }
}

impl IntoNodeBlueprint for &str {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        NodeBlueprint::Text(self.to_string())
    }
}

impl IntoNodeBlueprint for String {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        NodeBlueprint::Text(self)
    }
}

impl IntoNodeBlueprint for &String {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        NodeBlueprint::Text(self.clone())
    }
}

impl IntoNodeBlueprint for bool {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        NodeBlueprint::Text(self.to_string())
    }
}

macro_rules! impl_into_node_blueprint_for_num {
    ($($t:ty),*) => {
        $(
            impl IntoNodeBlueprint for $t {
                #[inline]
                fn into_node_blueprint(self) -> NodeBlueprint {
                    NodeBlueprint::Text(self.to_string())
                }
            }
        )*
    };
}

impl_into_node_blueprint_for_num!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);

impl<T: IntoNodeBlueprint> IntoNodeBlueprint for Option<T> {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        match self {
            Some(val) => val.into_node_blueprint(),
            None => NodeBlueprint::Empty,
        }
    }
}

impl<T: IntoNodeBlueprint> IntoNodeBlueprint for Vec<T> {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        let children: Vec<NodeBlueprint> = self
            .into_iter()
            .map(|item| item.into_node_blueprint())
            .collect();
        NodeBlueprint::Fragment(children)
    }
}

impl<I, F, T> IntoNodeBlueprint for std::iter::Map<I, F>
where
    I: Iterator,
    F: FnMut(I::Item) -> T,
    T: IntoNodeBlueprint,
{
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        let children: Vec<NodeBlueprint> = self.map(|item| item.into_node_blueprint()).collect();
        NodeBlueprint::Fragment(children)
    }
}

impl IntoNodeBlueprint for Rc<dyn Fn() -> String> {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        NodeBlueprint::DynamicText(self)
    }
}

impl<T: std::fmt::Display + Clone + 'static> IntoNodeBlueprint for reactive::Signal<T> {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        NodeBlueprint::DynamicText(Rc::new(move || self.get().to_string()))
    }
}

impl<T: std::fmt::Display + Clone + 'static> IntoNodeBlueprint for &reactive::Signal<T> {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        let sig = self.clone();
        NodeBlueprint::DynamicText(Rc::new(move || sig.get().to_string()))
    }
}

impl<T: std::fmt::Display + Clone + 'static> IntoNodeBlueprint for reactive::ReadSignal<T> {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        NodeBlueprint::DynamicText(Rc::new(move || self.get().to_string()))
    }
}

impl<T: std::fmt::Display + Clone + 'static> IntoNodeBlueprint for &reactive::ReadSignal<T> {
    #[inline]
    fn into_node_blueprint(self) -> NodeBlueprint {
        let sig = self.clone();
        NodeBlueprint::DynamicText(Rc::new(move || sig.get().to_string()))
    }
}
