//! Runtime data structures for active focus, scrollbars, hit targets, and editing.

/// Hit-test target result representing a clickable text input element in the blueprint tree.
#[derive(Clone)]
pub struct InputHitTarget {
    pub input_index: usize,
    pub input_id: Option<String>,
    pub entity_id: Option<strata_primitives::EntityId>,
    pub is_multiline: bool,
    pub current_value: String,
    pub has_value_prop: bool,
    pub font_size: f32,
    pub line_height: f32,
    pub is_mono: bool,
    pub font_family: strata_primitives::AtomId,
    pub content_box_x: f32,
    pub content_box_y: f32,
    pub content_box_width: f32,
    pub content_box_height: f32,
    pub on_input: Option<std::rc::Rc<dyn Fn(strata_dom::Event)>>,
    pub on_change: Option<std::rc::Rc<dyn Fn(strata_dom::Event)>>,
    pub on_submit: Option<std::rc::Rc<dyn Fn(strata_dom::Event)>>,
    pub on_focus: Option<std::rc::Rc<dyn Fn(strata_dom::Event)>>,
    pub on_blur: Option<std::rc::Rc<dyn Fn(strata_dom::Event)>>,
}

/// Active text input state tracked by the runtime while an input has keyboard focus.
#[derive(Clone)]
pub struct ActiveInput {
    pub input_index: usize,
    pub input_id: Option<String>,
    pub entity_id: Option<strata_primitives::EntityId>,
    pub is_multiline: bool,
    pub state: strata_dom::text_input::TextInputState,
    pub on_input: Option<std::rc::Rc<dyn Fn(strata_dom::Event)>>,
    pub on_change: Option<std::rc::Rc<dyn Fn(strata_dom::Event)>>,
    pub on_submit: Option<std::rc::Rc<dyn Fn(strata_dom::Event)>>,
    pub on_blur: Option<std::rc::Rc<dyn Fn(strata_dom::Event)>>,
}

impl std::fmt::Debug for ActiveInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActiveInput")
            .field("text", &self.state.text.get())
            .field("cursor", &self.state.cursor_index.get())
            .finish()
    }
}

/// Active scrollbar state for an overflow container.
#[derive(Debug, Clone)]
pub struct ActiveScrollbar {
    pub bounds: strata_layout::Rect,
    pub clip_bounds: strata_layout::Rect,
    pub border_radius: strata_style::types::BorderRadius,
    pub is_top_layer: bool,
    pub track_bounds: strata_layout::Rect,
    pub thumb_bounds: strata_layout::Rect,
    pub scroll_y: f32,
    pub max_scroll_y: f32,
    pub content_h: f32,
    pub is_id: bool,
    pub id: String,
    pub path: Vec<usize>,
    pub available_travel: f32,
}

/// Active drag operation on a scrollbar thumb.
#[derive(Debug, Clone)]
pub struct ScrollbarDrag {
    pub is_id: bool,
    pub id: String,
    pub path: Vec<usize>,
    pub start_pointer_y: f32,
    pub start_scroll_y: f32,
    pub available_travel: f32,
    pub max_scroll_y: f32,
}

/// Active kinetic smooth scroll animation tracking state.
#[derive(Debug, Clone)]
pub struct SmoothScrollTracker {
    pub container_path: Vec<usize>,
    pub container_id: String,
    pub is_id: bool,
    pub max_scroll_y: f32,
    pub available_travel: f32,
    pub bounds_y: f32,
    /// Current interpolated scroll offset in pixels.
    pub current_y: f32,
    /// Target scroll position in pixels.
    pub target_y: f32,
    /// Initial position at the start of the current impulse.
    pub start_y: f32,
    /// Initial velocity in px/s at the start of the current impulse.
    pub initial_velocity: f32,
    /// Timestamp when the current impulse started.
    pub start_time: std::time::Instant,
    /// Timestamp of the last incoming wheel event (for flick velocity calculation).
    pub last_event_time: std::time::Instant,
    /// Critically damped angular frequency (rad/s).
    pub omega: f32,
}

/// Maximum pointer travel distance (in logical px) between `MouseDown` and `MouseUp`
/// that still qualifies as a click rather than a drag gesture.
pub(crate) const CLICK_DRAG_TOLERANCE_PX: f32 = 6.0;

/// Stable identity anchor for an ancestor along a captured node's path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedAncestorAnchor {
    /// Explicit non-empty `id="..."` attribute on this ancestor, if present.
    pub element_id: Option<String>,
    /// Explicit non-empty `key="..."` or `data-key="..."` attribute `(attr_name, value)` on this ancestor.
    pub element_key: Option<(String, String)>,
    /// Stable `data-strata-node-uid` attribute on this ancestor, if present.
    pub dom_uid: Option<u64>,
    /// Ancestor `EntityId` recorded at capture time (if valid).
    pub entity_id: Option<strata_primitives::EntityId>,
    /// Ancestor tag recorded at capture time.
    pub tag: Option<strata_dom::Tag>,
    /// Relative child-index path from this ancestor down to the captured descendant.
    pub relative_tail: Vec<usize>,
    /// Index of `relative_tail[0]` among siblings under this ancestor whose subtree has a
    /// `MouseMove`/`PointerMove`/`MouseUp`/`PointerUp` listener (used to recover unkeyed
    /// descendants when a non-listening sibling overlay is inserted/removed before them).
    pub(crate) listener_rank: Option<usize>,
    /// Total count of listener-bearing children under this ancestor at capture time.
    pub(crate) total_listener_siblings: usize,
}

/// Active pointer capture or implicit drag target tracked with stable DOM identity so
/// sibling insertions/removals, list reorders, or portal moves mid-gesture continue
/// routing events to the captured element instead of drifting onto a shifted sibling index.
#[derive(Clone)]
pub struct PointerCaptureTarget {
    /// Last known hierarchical layout tree path (fallback when no stable identity exists).
    pub path: Vec<usize>,
    /// `true` when requested via `ev.set_pointer_capture(...)`; `false` for implicit drag capture.
    pub explicit: bool,
    /// `EntityId` of the captured node at capture time (refreshed after view updates).
    pub entity_id: Option<strata_primitives::EntityId>,
    /// Explicit non-empty `id="..."` attribute on the captured node, if present.
    pub element_id: Option<String>,
    /// Explicit non-empty `key="..."` or `data-key="..."` attribute `(attr_name, value)` on the captured node.
    pub element_key: Option<(String, String)>,
    /// Stable `data-strata-node-uid` attribute on the captured node, if present.
    pub dom_uid: Option<u64>,
    /// Element tag of the captured node at capture time.
    pub tag: Option<strata_dom::Tag>,
    /// `true` when `element_key` was unique across the entire tree at capture time,
    /// enabling unambiguous cross-portal / cross-container tracking.
    pub key_was_unique_at_capture: bool,
    /// Stable ancestor anchors ordered outermost-to-nearest for key disambiguation and
    /// unkeyed-descendant recovery when a sibling shifts ahead of an identified ancestor.
    pub ancestor_anchors: Vec<CapturedAncestorAnchor>,
    /// Active pointer ID associated with this capture (`1` for mouse).
    pub pointer_id: i32,
    /// Mouse button index that initiated capture (`0` = Left, `1` = Middle, `2` = Right).
    pub button: i16,
    /// `true` when the captured node (or its chain) had a move/up listener at capture time.
    pub(crate) had_move_or_up_listener: bool,
    /// Retained `onlostpointercapture` callback from the capturing node so W3C `lostpointercapture`
    /// still fires immediately if the capturing subtree unmounts mid-gesture.
    pub(crate) lost_capture_handler: Option<std::rc::Rc<dyn Fn(strata_dom::Event)>>,
}

impl std::fmt::Debug for PointerCaptureTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PointerCaptureTarget")
            .field("path", &self.path)
            .field("explicit", &self.explicit)
            .field("entity_id", &self.entity_id)
            .field("element_id", &self.element_id)
            .field("element_key", &self.element_key)
            .field("dom_uid", &self.dom_uid)
            .field("tag", &self.tag)
            .field("key_was_unique_at_capture", &self.key_was_unique_at_capture)
            .field("ancestor_anchors", &self.ancestor_anchors)
            .field("pointer_id", &self.pointer_id)
            .field("button", &self.button)
            .field("had_move_or_up_listener", &self.had_move_or_up_listener)
            .field(
                "has_lost_capture_handler",
                &self.lost_capture_handler.is_some(),
            )
            .finish()
    }
}

impl PartialEq for PointerCaptureTarget {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.explicit == other.explicit
            && self.entity_id == other.entity_id
            && self.element_id == other.element_id
            && self.element_key == other.element_key
            && self.dom_uid == other.dom_uid
            && self.tag == other.tag
            && self.key_was_unique_at_capture == other.key_was_unique_at_capture
            && self.ancestor_anchors == other.ancestor_anchors
            && self.pointer_id == other.pointer_id
            && self.button == other.button
            && self.had_move_or_up_listener == other.had_move_or_up_listener
    }
}

impl Eq for PointerCaptureTarget {}

/// Result of resolving a [`PointerCaptureTarget`] against the live blueprint/layout tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CaptureResolution {
    /// Resolved to a live element at `path`.
    Resolved(Vec<usize>),
    /// The captured node (or its explicitly identified ancestor) is no longer mounted.
    Unmounted,
}

/// Registry of window/application-level pointer listeners owned by [`AppRuntime`].
#[derive(Default)]
pub(crate) struct WindowPointerListeners {
    next_id: u64,
    entries: Vec<(u64, std::rc::Rc<dyn Fn(strata_dom::Event)>)>,
}

impl WindowPointerListeners {
    pub fn add<F: Fn(strata_dom::Event) + 'static>(&mut self, handler: F) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.entries.push((id, std::rc::Rc::new(handler)));
        id
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|(entry_id, _)| *entry_id != id);
        self.entries.len() != before
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn snapshot(&self) -> Vec<std::rc::Rc<dyn Fn(strata_dom::Event)>> {
        self.entries
            .iter()
            .map(|(_, cb)| std::rc::Rc::clone(cb))
            .collect()
    }
}

impl std::fmt::Debug for WindowPointerListeners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowPointerListeners")
            .field("count", &self.entries.len())
            .finish()
    }
}

/// Pending mouse press candidate awaiting a matching `MouseUp` to dispatch `onclick` / `onauxclick`.
#[derive(Debug, Clone)]
pub(crate) struct PendingMouseClick {
    pub button: i16,
    pub down_x: f32,
    pub down_y: f32,
    /// Deepest hit path under the pointer on `MouseDown`.
    pub down_path: Option<Vec<usize>>,
    /// `EntityId` of the deepest clickable ancestor (with a `Click`/`AuxClick` listener) on `MouseDown`.
    pub clickable_entity: Option<strata_primitives::EntityId>,
    /// Explicit `id="..."` of the deepest clickable ancestor on `MouseDown`, if present.
    pub clickable_id: Option<String>,
    /// Explicit `key="..."` or `data-key="..."` of the deepest clickable ancestor on `MouseDown`.
    pub clickable_key: Option<(String, String)>,
    /// Explicit `id="..."` of the deepest hit-tested element on `MouseDown`, if present.
    pub down_target_id: Option<String>,
    /// Explicit `key="..."` or `data-key="..."` of the deepest hit-tested element on `MouseDown`.
    pub down_target_key: Option<(String, String)>,
    /// Set to `true` once pointer travel exceeds drag tolerance or a drag gesture initiates.
    pub dragged: bool,
}

/// Internal descriptor of a scrollable target container under the cursor.
#[derive(Debug, Clone)]
pub struct ScrollTarget {
    pub path: Vec<usize>,
    pub id: Option<String>,
    pub bounds: strata_layout::Rect,
    pub max_scroll_x: f32,
    pub max_scroll_y: f32,
}
/// Computes a deterministic 64-bit ID from a hierarchical tree path.
pub fn path_to_node_id(path: &[usize]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for &idx in path {
        hash ^= idx as u64;
        hash = hash.wrapping_mul(0x100000001b3u64);
    }
    hash
}

/// Editing commands that can be applied to the focused text input from any UI surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditCommand {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// Action result from a pointer-down event dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerDownAction {
    /// Not handled by any element or active input.
    Ignored,
    /// Caret or selection inside the already-active focused input moved. Requires redraw only.
    CaretMoved,
    /// Focus transitioned to a new or different input. Requires layout/rebuild update.
    FocusChanged,
    /// DOM PointerDown or MouseDown event listener was invoked.
    DomListenerInvoked,
}

impl PointerDownAction {
    #[inline]
    pub fn is_handled(self) -> bool {
        self != PointerDownAction::Ignored
    }

    #[inline]
    pub fn needs_rebuild(self) -> bool {
        matches!(
            self,
            PointerDownAction::FocusChanged | PointerDownAction::DomListenerInvoked
        )
    }

    #[inline]
    pub fn needs_redraw(self) -> bool {
        self != PointerDownAction::Ignored
    }
}

/// Action result from a pointer-move event dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerMoveAction {
    /// Not handled.
    Ignored,
    /// Mouse drag text selection range updated in active input. Requires redraw only.
    SelectionDragged,
    /// DOM PointerMove or MouseMove event listener was invoked.
    DomListenerInvoked,
}

impl PointerMoveAction {
    #[inline]
    pub fn is_handled(self) -> bool {
        self != PointerMoveAction::Ignored
    }

    #[inline]
    pub fn needs_rebuild(self) -> bool {
        self == PointerMoveAction::DomListenerInvoked
    }

    #[inline]
    pub fn needs_redraw(self) -> bool {
        self != PointerMoveAction::Ignored
    }
}

/// Action result from a pointer-up event dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerUpAction {
    /// Not handled.
    Ignored,
    /// Mouse drag text selection finished. Requires redraw only.
    SelectionEnded,
    /// DOM PointerUp or MouseUp event listener was invoked.
    DomListenerInvoked,
}

impl PointerUpAction {
    #[inline]
    pub fn is_handled(self) -> bool {
        self != PointerUpAction::Ignored
    }

    #[inline]
    pub fn needs_rebuild(self) -> bool {
        self == PointerUpAction::DomListenerInvoked
    }

    #[inline]
    pub fn needs_redraw(self) -> bool {
        self != PointerUpAction::Ignored
    }
}

/// Outcome of dispatching a platform keyboard or text event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyDispatchResult {
    /// Key was not handled by any focused input or container scroll.
    Ignored,
    /// Caret moved, selection range updated, or page scrolled without mutating component state. Requires redraw only.
    RedrawOnly,
    /// Text buffer was modified or form submitted/blurred, requiring layout/signal recalculation.
    NeedsRebuild,
}

impl KeyDispatchResult {
    #[inline]
    pub fn is_handled(self) -> bool {
        self != KeyDispatchResult::Ignored
    }

    #[inline]
    pub fn needs_rebuild(self) -> bool {
        self == KeyDispatchResult::NeedsRebuild
    }

    #[inline]
    pub fn needs_redraw(self) -> bool {
        self != KeyDispatchResult::Ignored
    }
}

/// Binding between a dynamic text closure and its target location in the layout hierarchy.
#[derive(Clone)]
pub struct DynamicTextBinding {
    pub path: Vec<usize>,
    pub closure: std::rc::Rc<dyn Fn() -> String>,
    pub last_value: String,
}

impl std::fmt::Debug for DynamicTextBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicTextBinding")
            .field("path", &self.path)
            .field("last_value", &self.last_value)
            .finish()
    }
}

/// Interaction context describing active pointer, keyboard focus, and theme interaction state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InteractionContext<'a> {
    pub hovered_path: Option<&'a [usize]>,
    pub focused_path: Option<&'a [usize]>,
    pub is_mouse_down: bool,
    pub is_dark_mode: bool,
}

/// Element selector metadata used when matching `<style>` rules across ancestors and siblings.
#[derive(Debug, Clone)]
pub(crate) struct CascadeElementMeta {
    pub tag: &'static str,
    pub classes: Vec<String>,
    pub id: Option<String>,
    pub attributes: Vec<(String, String)>,
    pub pseudo_state: strata_style::selector::PseudoState,
}

/// Active DOM drag-and-drop interaction state (`ondragstart`, `ondrag`, `ondragenter`, `ondragover`, `ondragleave`, `ondrop`, `ondragend`).
#[derive(Debug, Clone)]
pub struct ActiveDomDrag {
    pub source_path: Vec<usize>,
    pub start_pos: (f32, f32),
    pub started: bool,
    pub last_over_path: Option<Vec<usize>>,
    pub data_transfer: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, String>>>,
}

/// Precomputed match filter for a single interactive (`:hover` / `:active`) compound selector.
#[derive(Debug, Clone)]
pub(crate) struct InteractiveCompoundFilter {
    pub sel_idx: usize,
    pub step_idx: Option<usize>,
    pub required_tag: Option<String>,
    pub required_id: Option<String>,
    pub required_class: Option<String>,
}

/// Precomputed entry for a stylesheet rule containing `:hover` or `:active` selectors (F5).
#[derive(Debug, Clone)]
pub(crate) struct InteractiveRuleEntry {
    pub sheet_idx: usize,
    pub rule_idx: usize,
    pub affects_layout: bool,
    pub compounds: Vec<InteractiveCompoundFilter>,
}

/// Precomputed stylesheet selector dependency index using 64-bit Bloom filters and
/// exact tag/class/id sets so static `<style>` sheets do not disable incremental
/// layout reconciliation or fast paint-only hover restyling across unrelated subtrees.
#[derive(Debug, Clone, Default)]
pub(crate) struct StylesheetSelectorIndex {
    pub hover_bloom: u64,
    pub focus_bloom: u64,
    pub hover_tags: std::collections::HashSet<String>,
    pub hover_classes: std::collections::HashSet<String>,
    pub hover_ids: std::collections::HashSet<String>,
    pub focus_tags: std::collections::HashSet<String>,
    pub focus_classes: std::collections::HashSet<String>,
    pub focus_ids: std::collections::HashSet<String>,
    pub has_any_hover_rule: bool,
    pub has_any_active_rule: bool,
    pub has_any_hover_or_active_rule: bool,
    pub has_any_focus_rule: bool,
    pub has_unbounded_hover_rule: bool,
    pub has_unbounded_focus_rule: bool,
    pub has_sibling_hover_rule: bool,
    pub has_sibling_combinator_or_positional_rules: bool,
    pub has_descendant_combinator_rules: bool,
    pub hover_rule_entries: Vec<InteractiveRuleEntry>,
    pub active_rule_entries: Vec<InteractiveRuleEntry>,
}

impl StylesheetSelectorIndex {
    #[inline]
    fn bloom_bits(s: &str) -> u64 {
        let mut h1: u64 = 0xcbf29ce484222325;
        let mut h2: u64 = 0x84222325cbf29ce4;
        for b in s.bytes() {
            let lb = b.to_ascii_lowercase() as u64;
            h1 ^= lb;
            h1 = h1.wrapping_mul(0x100000001b3);
            h2 = h2.wrapping_mul(0x9e3779b97f4a7c15) ^ lb;
        }
        (1u64 << (h1 & 63)) | (1u64 << ((h2 >> 16) & 63))
    }

    #[inline]
    pub(crate) fn pseudo_name_matches_ci(raw: &str, target: &str) -> bool {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case(target) {
            return true;
        }
        let tb = trimmed.as_bytes();
        let nb = target.as_bytes();
        if tb.len() <= nb.len() {
            return false;
        }
        for i in 0..=(tb.len() - nb.len() - 1) {
            if tb[i] == b':' && tb[i + 1..i + 1 + nb.len()].eq_ignore_ascii_case(nb) {
                return true;
            }
        }
        false
    }

    #[inline]
    pub(crate) fn compound_has_pseudo(
        comp: &strata_style::selector::CompoundSelector,
        target: &str,
    ) -> bool {
        comp.parts.iter().any(|p| match p {
            strata_style::selector::SelectorPart::PseudoClass(name) => {
                Self::pseudo_name_matches_ci(name, target)
            }
            _ => false,
        })
    }

    fn build_compound_filter(
        comp: &strata_style::selector::CompoundSelector,
        sel_idx: usize,
        step_idx: Option<usize>,
    ) -> InteractiveCompoundFilter {
        let mut required_tag = None;
        let mut required_id = None;
        let mut required_class = None;
        for part in &comp.parts {
            match part {
                strata_style::selector::SelectorPart::Tag(t) if required_tag.is_none() => {
                    required_tag = Some(t.to_ascii_lowercase());
                }
                strata_style::selector::SelectorPart::Id(id) if required_id.is_none() => {
                    required_id = Some(id.to_ascii_lowercase());
                }
                strata_style::selector::SelectorPart::Class(c) if required_class.is_none() => {
                    required_class = Some(c.to_ascii_lowercase());
                }
                _ => {}
            }
        }
        InteractiveCompoundFilter {
            sel_idx,
            step_idx,
            required_tag,
            required_id,
            required_class,
        }
    }

    fn compound_has_positional_pseudo(comp: &strata_style::selector::CompoundSelector) -> bool {
        comp.parts.iter().any(|p| match p {
            strata_style::selector::SelectorPart::PseudoClass(name) => {
                let n = name.trim().to_ascii_lowercase();
                n.starts_with("nth-")
                    || n == "first-child"
                    || n == "last-child"
                    || n == "only-child"
                    || n == "first-of-type"
                    || n == "last-of-type"
                    || n == "only-of-type"
                    || n == "empty"
            }
            _ => false,
        })
    }

    fn index_compound_keys(
        comp: &strata_style::selector::CompoundSelector,
        bloom: &mut u64,
        tags: &mut std::collections::HashSet<String>,
        classes: &mut std::collections::HashSet<String>,
        ids: &mut std::collections::HashSet<String>,
        unbounded: &mut bool,
    ) {
        let mut has_key = false;
        for part in &comp.parts {
            match part {
                strata_style::selector::SelectorPart::Tag(t) => {
                    let k = t.to_ascii_lowercase();
                    *bloom |= Self::bloom_bits(&k);
                    tags.insert(k);
                    has_key = true;
                }
                strata_style::selector::SelectorPart::Class(c) => {
                    let k = c.to_ascii_lowercase();
                    *bloom |= Self::bloom_bits(&k);
                    classes.insert(k);
                    has_key = true;
                }
                strata_style::selector::SelectorPart::Id(id) => {
                    let k = id.to_ascii_lowercase();
                    *bloom |= Self::bloom_bits(&k);
                    ids.insert(k);
                    has_key = true;
                }
                _ => {}
            }
        }
        if !has_key {
            *unbounded = true;
        }
    }

    pub fn from_stylesheets(sheets: &[std::sync::Arc<strata_style::StyleSheet>]) -> Self {
        let mut idx = Self::default();
        for (sheet_idx, sheet) in sheets.iter().enumerate() {
            for (rule_idx, rule) in sheet.rules.iter().enumerate() {
                let mut rule_hover_compounds = Vec::new();
                let mut rule_active_compounds = Vec::new();
                for (sel_idx, sel) in rule.selectors.iter().enumerate() {
                    if !sel.steps.is_empty() {
                        idx.has_descendant_combinator_rules = true;
                    }
                    let has_sibling_comb = sel.steps.iter().any(|(comb, _)| {
                        matches!(
                            comb,
                            strata_style::selector::Combinator::AdjacentSibling
                                | strata_style::selector::Combinator::SubsequentSibling
                        )
                    });
                    let has_positional = Self::compound_has_positional_pseudo(&sel.target)
                        || sel
                            .steps
                            .iter()
                            .any(|(_, c)| Self::compound_has_positional_pseudo(c));
                    if has_sibling_comb || has_positional {
                        idx.has_sibling_combinator_or_positional_rules = true;
                    }

                    if sel.has_any_hover_pseudo() {
                        idx.has_any_hover_rule = true;
                        if has_sibling_comb {
                            idx.has_sibling_hover_rule = true;
                        }
                        if Self::compound_has_pseudo(&sel.target, "hover") {
                            rule_hover_compounds.push(Self::build_compound_filter(
                                &sel.target,
                                sel_idx,
                                None,
                            ));
                            Self::index_compound_keys(
                                &sel.target,
                                &mut idx.hover_bloom,
                                &mut idx.hover_tags,
                                &mut idx.hover_classes,
                                &mut idx.hover_ids,
                                &mut idx.has_unbounded_hover_rule,
                            );
                        }
                        for (step_idx, (_, step_comp)) in sel.steps.iter().enumerate() {
                            if Self::compound_has_pseudo(step_comp, "hover") {
                                rule_hover_compounds.push(Self::build_compound_filter(
                                    step_comp,
                                    sel_idx,
                                    Some(step_idx),
                                ));
                                Self::index_compound_keys(
                                    step_comp,
                                    &mut idx.hover_bloom,
                                    &mut idx.hover_tags,
                                    &mut idx.hover_classes,
                                    &mut idx.hover_ids,
                                    &mut idx.has_unbounded_hover_rule,
                                );
                            }
                        }
                    }

                    if Self::compound_has_pseudo(&sel.target, "active") {
                        idx.has_any_active_rule = true;
                        rule_active_compounds.push(Self::build_compound_filter(
                            &sel.target,
                            sel_idx,
                            None,
                        ));
                    }
                    for (step_idx, (_, step_comp)) in sel.steps.iter().enumerate() {
                        if Self::compound_has_pseudo(step_comp, "active") {
                            idx.has_any_active_rule = true;
                            rule_active_compounds.push(Self::build_compound_filter(
                                step_comp,
                                sel_idx,
                                Some(step_idx),
                            ));
                        }
                    }

                    let target_focus = Self::compound_has_pseudo(&sel.target, "focus")
                        || Self::compound_has_pseudo(&sel.target, "focus-within")
                        || Self::compound_has_pseudo(&sel.target, "focus-visible");
                    let step_focus = sel.steps.iter().any(|(_, c)| {
                        Self::compound_has_pseudo(c, "focus")
                            || Self::compound_has_pseudo(c, "focus-within")
                            || Self::compound_has_pseudo(c, "focus-visible")
                    });
                    if target_focus || step_focus {
                        idx.has_any_focus_rule = true;
                        if target_focus {
                            Self::index_compound_keys(
                                &sel.target,
                                &mut idx.focus_bloom,
                                &mut idx.focus_tags,
                                &mut idx.focus_classes,
                                &mut idx.focus_ids,
                                &mut idx.has_unbounded_focus_rule,
                            );
                        }
                        for (_, step_comp) in &sel.steps {
                            if Self::compound_has_pseudo(step_comp, "focus")
                                || Self::compound_has_pseudo(step_comp, "focus-within")
                                || Self::compound_has_pseudo(step_comp, "focus-visible")
                            {
                                Self::index_compound_keys(
                                    step_comp,
                                    &mut idx.focus_bloom,
                                    &mut idx.focus_tags,
                                    &mut idx.focus_classes,
                                    &mut idx.focus_ids,
                                    &mut idx.has_unbounded_focus_rule,
                                );
                            }
                        }
                    }
                }
                if !rule_hover_compounds.is_empty() {
                    let affects_layout = rule
                        .declarations
                        .iter()
                        .any(|d| !crate::runtime::AppRuntime::css_declaration_is_paint_only(&d.property));
                    idx.hover_rule_entries.push(InteractiveRuleEntry {
                        sheet_idx,
                        rule_idx,
                        affects_layout,
                        compounds: rule_hover_compounds,
                    });
                }
                if !rule_active_compounds.is_empty() {
                    idx.active_rule_entries.push(InteractiveRuleEntry {
                        sheet_idx,
                        rule_idx,
                        affects_layout: false,
                        compounds: rule_active_compounds,
                    });
                }
            }
        }
        idx.has_any_hover_or_active_rule = idx.has_any_hover_rule || idx.has_any_active_rule;
        idx
    }

    #[inline]
    pub fn node_may_match_hover(&self, tag: &str, id: Option<&str>, classes: &[String]) -> bool {
        if !self.has_any_hover_rule {
            return false;
        }
        if self.has_unbounded_hover_rule {
            return true;
        }
        let tb = Self::bloom_bits(tag);
        if (self.hover_bloom & tb) == tb && self.hover_tags.contains(&tag.to_ascii_lowercase()) {
            return true;
        }
        if let Some(id_str) = id {
            let ib = Self::bloom_bits(id_str);
            if (self.hover_bloom & ib) == ib
                && self.hover_ids.contains(&id_str.to_ascii_lowercase())
            {
                return true;
            }
        }
        for cls in classes {
            let cb = Self::bloom_bits(cls);
            if (self.hover_bloom & cb) == cb
                && self.hover_classes.contains(&cls.to_ascii_lowercase())
            {
                return true;
            }
        }
        false
    }

    #[inline]
    #[allow(dead_code)]
    pub fn node_may_match_focus(&self, tag: &str, id: Option<&str>, classes: &[String]) -> bool {
        if !self.has_any_focus_rule {
            return false;
        }
        if self.has_unbounded_focus_rule {
            return true;
        }
        let tb = Self::bloom_bits(tag);
        if (self.focus_bloom & tb) == tb && self.focus_tags.contains(&tag.to_ascii_lowercase()) {
            return true;
        }
        if let Some(id_str) = id {
            let ib = Self::bloom_bits(id_str);
            if (self.focus_bloom & ib) == ib
                && self.focus_ids.contains(&id_str.to_ascii_lowercase())
            {
                return true;
            }
        }
        for cls in classes {
            let cb = Self::bloom_bits(cls);
            if (self.focus_bloom & cb) == cb
                && self.focus_classes.contains(&cls.to_ascii_lowercase())
            {
                return true;
            }
        }
        false
    }
}

/// Per-update reconciliation statistics exposed for runtime profiling and observability.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReconcileStats {
    pub reused_subtrees: u32,
    pub rebuilt_nodes: u32,
}

/// Structured attribution explaining why a frame triggered work (`Dirty`, `RepaintCanvas3D`, or `Clean`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebuildReason {
    Clean,
    InitialMount,
    SignalWrite(String),
    PlatformEvent(String),
    HoverFastPath,
    HoverFastPathFailed(String),
    LayoutReconcileBailout(String),
    RepaintCanvas3D,
    RepaintCanvas2D,
    RepaintCanvases,
    AnimationTick,
    JsTimerOrMutation,
    FrameHookDirty,
    WindowResize,
    McpCommand(String),
    HmrPatch(u64),
}

impl std::fmt::Display for RebuildReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Clean => write!(f, "Clean"),
            Self::InitialMount => write!(f, "InitialMount"),
            Self::SignalWrite(sig) => write!(f, "SignalWrite({sig})"),
            Self::PlatformEvent(ev) => write!(f, "PlatformEvent({ev})"),
            Self::HoverFastPath => write!(f, "HoverFastPath"),
            Self::HoverFastPathFailed(r) => write!(f, "HoverFastPathFailed({r})"),
            Self::LayoutReconcileBailout(r) => write!(f, "LayoutReconcileBailout({r})"),
            Self::RepaintCanvas3D => write!(f, "RepaintCanvas3D"),
            Self::RepaintCanvas2D => write!(f, "RepaintCanvas2D"),
            Self::RepaintCanvases => write!(f, "RepaintCanvases"),
            Self::AnimationTick => write!(f, "AnimationTick"),
            Self::JsTimerOrMutation => write!(f, "JsTimerOrMutation"),
            Self::FrameHookDirty => write!(f, "FrameHookDirty"),
            Self::WindowResize => write!(f, "WindowResize"),
            Self::McpCommand(cmd) => write!(f, "McpCommand({cmd})"),
            Self::HmrPatch(epoch) => write!(f, "HmrPatch(epoch={epoch})"),
        }
    }
}
