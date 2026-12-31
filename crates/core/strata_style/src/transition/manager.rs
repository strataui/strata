//! Transition coordination across DOM nodes.

use std::collections::HashMap;

use crate::types::{ComputedStyle, Dimension, TransitionProperty};

use super::{
    apply_animatable_value, extract_animatable_value, find_transition_spec, ActiveTransition,
    AnimatableValue, TransitionLifecycleEvent,
};

const ANIMATABLE_PROPS: [TransitionProperty; 22] = [
    TransitionProperty::Color,
    TransitionProperty::BackgroundColor,
    TransitionProperty::Opacity,
    TransitionProperty::Width,
    TransitionProperty::Height,
    TransitionProperty::MinWidth,
    TransitionProperty::MaxWidth,
    TransitionProperty::MinHeight,
    TransitionProperty::MaxHeight,
    TransitionProperty::Margin,
    TransitionProperty::Padding,
    TransitionProperty::BorderColor,
    TransitionProperty::BorderWidth,
    TransitionProperty::BorderRadius,
    TransitionProperty::FlexGrow,
    TransitionProperty::FlexShrink,
    TransitionProperty::FlexBasis,
    TransitionProperty::Gap,
    TransitionProperty::GapRow,
    TransitionProperty::GapCol,
    TransitionProperty::BoxShadow,
    TransitionProperty::Transform,
];

/// Comprehensive transition coordinator managing active transitions across DOM nodes.
#[derive(Debug, Default, Clone)]
pub struct TransitionManager {
    node_transitions: HashMap<u64, Vec<ActiveTransition>>,
}

impl TransitionManager {
    /// Creates a new, empty `TransitionManager`.
    pub fn new() -> Self {
        Self {
            node_transitions: HashMap::new(),
        }
    }

    /// Returns true if there are any active running transitions.
    pub fn has_active_transitions(&self) -> bool {
        self.node_transitions.values().any(|v| !v.is_empty())
    }

    /// Returns true if the specified `node_id` currently has one or more active transitions.
    pub fn has_node_transitions(&self, node_id: u64) -> bool {
        self.node_transitions
            .get(&node_id)
            .is_some_and(|v| !v.is_empty())
    }

    /// Returns true when any running transition targets a property that participates in
    /// box layout, so the layout tree must be recomputed as the value changes.
    pub fn has_layout_affecting_transitions(&self) -> bool {
        self.node_transitions.values().any(|list| {
            list.iter()
                .any(|transition| transition.property.is_layout_affecting())
        })
    }

    /// Returns all node IDs that currently have an active layout-affecting transition.
    pub fn layout_affecting_node_ids(&self) -> Vec<u64> {
        self.node_transitions
            .iter()
            .filter_map(|(&node_id, list)| {
                if list.iter().any(|t| t.property.is_layout_affecting()) {
                    Some(node_id)
                } else {
                    None
                }
            })
            .collect()
    }

    /// Returns all node IDs that currently have at least one active transition.
    pub fn active_node_ids(&self) -> Vec<u64> {
        self.node_transitions
            .iter()
            .filter_map(|(&node_id, list)| if list.is_empty() { None } else { Some(node_id) })
            .collect()
    }

    /// Diffs the previous computed style against the new style for `node_id`,
    /// initiating, retargeting, or reversing transitions per W3C specification.
    pub fn update_styles(
        &mut self,
        node_id: u64,
        old_style: &ComputedStyle,
        new_style: &ComputedStyle,
        now_ms: f64,
    ) -> Vec<TransitionLifecycleEvent> {
        let mut events = Vec::new();
        if new_style.transitions.is_empty() {
            if let Some(prev_list) = self.node_transitions.remove(&node_id) {
                for existing in prev_list {
                    if !existing.end_emitted {
                        events.push(TransitionLifecycleEvent::Cancel {
                            node_id,
                            property: existing.property.as_str().to_string(),
                            elapsed_time_sec: ((now_ms - existing.start_time_ms) as f32).max(0.0)
                                / 1000.0,
                        });
                    }
                }
            }
            return events;
        }

        let active_list = self.node_transitions.entry(node_id).or_default();

        for prop in ANIMATABLE_PROPS {
            reconcile_property_transition(
                node_id,
                prop,
                old_style,
                new_style,
                now_ms,
                active_list,
                &mut events,
            );
        }

        // Clean up empty entries
        if active_list.is_empty() {
            self.node_transitions.remove(&node_id);
        }

        events
    }

    /// Advances all running transitions to timestamp `now_ms` and generates lifecycle events.
    pub fn advance(&mut self, now_ms: f64) -> Vec<TransitionLifecycleEvent> {
        let mut events = Vec::new();

        for (&node_id, transitions) in self.node_transitions.iter_mut() {
            for trans in transitions.iter_mut() {
                if !trans.is_finished() {
                    events.extend(trans.step(node_id, now_ms));
                }
            }
        }

        // Remove finished transitions that have emitted End
        for transitions in self.node_transitions.values_mut() {
            transitions.retain(|t| !t.is_finished());
        }

        self.node_transitions.retain(|_, v| !v.is_empty());

        events
    }

    /// Applies all active transition values for `node_id` onto the specified `ComputedStyle`.
    pub fn apply_to_style(&self, node_id: u64, style: &mut ComputedStyle) {
        if let Some(transitions) = self.node_transitions.get(&node_id) {
            for trans in transitions {
                apply_animatable_value(style, &trans.property, &trans.current_value);
            }
        }
    }

    /// Clears all active transitions.
    pub fn clear(&mut self) {
        self.node_transitions.clear();
    }

    /// Retains only active transitions whose `node_id` satisfies `keep`.
    pub fn retain_nodes<F: FnMut(&u64) -> bool>(&mut self, mut keep: F) {
        self.node_transitions.retain(|id, _| keep(id));
    }

    /// Cancels and removes all active transitions for `node_id`, emitting `Cancel` lifecycle events.
    pub fn cancel_node(&mut self, node_id: u64, now_ms: f64) -> Vec<TransitionLifecycleEvent> {
        let mut events = Vec::new();
        if let Some(removed) = self.node_transitions.remove(&node_id) {
            for existing in removed {
                if !existing.end_emitted {
                    events.push(TransitionLifecycleEvent::Cancel {
                        node_id,
                        property: existing.property.as_str().to_string(),
                        elapsed_time_sec: ((now_ms - existing.start_time_ms) as f32).max(0.0)
                            / 1000.0,
                    });
                }
            }
        }
        events
    }

    /// Resolves `(expanded_width_px, expanded_height_px)` when `node_id` has an active
    /// `Width`/`MaxWidth` or `Height`/`MaxHeight` transition collapsing to or expanding from a
    /// narrow/zero size (`<= 48px` with `>= 2x` expansion), so inner dock content keeps its
    /// expanded layout geometry rather than squeezing to zero mid-animation.
    pub fn active_collapse_lock_dimensions(
        &self,
        node_id: u64,
        parent_w: f32,
        parent_h: f32,
        viewport_w: f32,
        viewport_h: f32,
        font_size: f32,
    ) -> (Option<f32>, Option<f32>) {
        let Some(transitions) = self.node_transitions.get(&node_id) else {
            return (None, None);
        };
        let resolve_dim_px = |dim: Dimension, parent_axis: f32, vp_axis: f32| -> Option<f32> {
            match dim {
                Dimension::Vw(v) => Some(vp_axis * (v / 100.0)),
                Dimension::Vh(v) => Some(viewport_h * (v / 100.0)),
                other => other.resolve_px(parent_axis, 16.0, font_size),
            }
        };
        let detect_lock =
            |prop: TransitionProperty, parent_axis: f32, vp_axis: f32| -> Option<f32> {
                let trans = transitions.iter().find(|t| t.property == prop)?;
                let (AnimatableValue::Dimension(from_d), AnimatableValue::Dimension(to_d)) =
                    (&trans.from_value, &trans.to_value)
                else {
                    return None;
                };
                let a = resolve_dim_px(*from_d, parent_axis, vp_axis)?;
                let b = resolve_dim_px(*to_d, parent_axis, vp_axis)?;
                let lo = a.min(b).max(0.0);
                let hi = a.max(b).max(0.0);
                if hi > 1.0 && (lo <= 1.0 || (lo <= 48.0 && hi >= lo * 2.0)) {
                    Some(hi)
                } else {
                    None
                }
            };

        let lock_w = detect_lock(TransitionProperty::Width, parent_w, viewport_w)
            .or_else(|| detect_lock(TransitionProperty::MaxWidth, parent_w, viewport_w));
        let lock_h = detect_lock(TransitionProperty::Height, parent_h, viewport_h)
            .or_else(|| detect_lock(TransitionProperty::MaxHeight, parent_h, viewport_h));
        (lock_w, lock_h)
    }
}

fn push_cancel_event(
    events: &mut Vec<TransitionLifecycleEvent>,
    node_id: u64,
    property: &TransitionProperty,
    existing: &ActiveTransition,
    now_ms: f64,
) {
    if !existing.end_emitted {
        events.push(TransitionLifecycleEvent::Cancel {
            node_id,
            property: property.as_str().to_string(),
            elapsed_time_sec: ((now_ms - existing.start_time_ms) as f32).max(0.0) / 1000.0,
        });
    }
}

fn reconcile_property_transition(
    node_id: u64,
    prop: TransitionProperty,
    old_style: &ComputedStyle,
    new_style: &ComputedStyle,
    now_ms: f64,
    active_list: &mut Vec<ActiveTransition>,
    events: &mut Vec<TransitionLifecycleEvent>,
) {
    let old_val = match extract_animatable_value(old_style, &prop) {
        Some(v) => v,
        None => return,
    };
    let new_val = match extract_animatable_value(new_style, &prop) {
        Some(v) => v,
        None => return,
    };

    // Check if there is already an active transition for this property
    let existing_idx = active_list.iter().position(|t| t.property == prop);

    // Check if the property target value actually changed (taking any in-flight target into account)
    if old_val == new_val {
        if let Some(idx) = existing_idx {
            if active_list[idx].to_value == new_val {
                return;
            }
        } else {
            return;
        }
    }

    let spec = match find_transition_spec(&new_style.transitions, &prop) {
        Some(s) => s,
        None => {
            if let Some(idx) = existing_idx {
                let removed = active_list.remove(idx);
                push_cancel_event(events, node_id, &prop, &removed, now_ms);
            }
            return;
        }
    };

    if spec.property == TransitionProperty::None
        || (spec.duration_ms <= 0.0 && spec.delay_ms <= 0.0)
    {
        if let Some(idx) = existing_idx {
            let removed = active_list.remove(idx);
            push_cancel_event(events, node_id, &prop, &removed, now_ms);
        }
        return;
    }

    if let Some(idx) = existing_idx {
        let existing = &mut active_list[idx];

        // If targeting same value, no-op
        if existing.to_value == new_val {
            return;
        }

        // Sample live interpolated value at `now_ms` BEFORE retargeting so mid-tick
        // clicks/releases never snap backwards to the previous frame's value.
        let from_val = existing.value_at(now_ms);
        let is_reversal = existing.from_value == new_val;

        // Interrupted transition cancellation event
        push_cancel_event(events, node_id, &prop, existing, now_ms);

        // If the live value already equals the new target (e.g. reversal at elapsed == 0),
        // drop the active transition cleanly with zero flicker.
        if from_val == new_val {
            active_list.remove(idx);
            return;
        }

        let mut new_transition =
            ActiveTransition::new(prop.clone(), spec, from_val, new_val, now_ms);

        if is_reversal {
            let elapsed =
                ((now_ms - existing.start_time_ms) as f32 - existing.delay_ms).max(0.0);
            let p = if existing.duration_ms > 0.0 {
                (elapsed / existing.duration_ms).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let new_reversing_factor = p * existing.reversing_factor;
            new_transition.reversing_factor = new_reversing_factor;
            new_transition.duration_ms = spec.duration_ms * new_reversing_factor;
        }

        events.extend(new_transition.step(node_id, now_ms));
        if new_transition.is_finished() {
            active_list.remove(idx);
        } else {
            active_list[idx] = new_transition;
        }
    } else {
        // New transition starting from old_val
        let mut new_transition =
            ActiveTransition::new(prop.clone(), spec, old_val, new_val, now_ms);
        events.extend(new_transition.step(node_id, now_ms));
        if !new_transition.is_finished() {
            active_list.push(new_transition);
        }
    }
}
