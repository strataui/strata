//! Active transition state, lifecycle events, and ComputedStyle property accessors.

use crate::types::{
    Color, ComputedStyle, TransitionBehavior, TransitionEasing, TransitionProperty,
    TransitionSpec,
};

use super::AnimatableValue;

/// Lifecycle notification events dispatched during CSS transition execution.
#[derive(Debug, Clone, PartialEq)]
pub enum TransitionLifecycleEvent {
    /// Fired when transition is created (start of delay).
    Run {
        node_id: u64,
        property: String,
        elapsed_time_sec: f32,
    },
    /// Fired when transition enters active phase (delay has elapsed).
    Start {
        node_id: u64,
        property: String,
        elapsed_time_sec: f32,
    },
    /// Fired when transition completes its full duration.
    End {
        node_id: u64,
        property: String,
        elapsed_time_sec: f32,
    },
    /// Fired when transition is aborted mid-flight before completion.
    Cancel {
        node_id: u64,
        property: String,
        elapsed_time_sec: f32,
    },
}

/// An actively animating CSS transition on an individual property of a DOM node.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveTransition {
    pub property: TransitionProperty,
    pub start_time_ms: f64,
    pub duration_ms: f32,
    pub delay_ms: f32,
    pub easing: TransitionEasing,
    pub behavior: TransitionBehavior,
    pub from_value: AnimatableValue,
    pub to_value: AnimatableValue,
    pub current_value: AnimatableValue,
    pub run_emitted: bool,
    pub start_emitted: bool,
    pub end_emitted: bool,
    pub reversing_factor: f32,
}

impl ActiveTransition {
    /// Creates a new `ActiveTransition` starting from `from_value` targeting `to_value`.
    pub fn new(
        property: TransitionProperty,
        spec: &TransitionSpec,
        from_value: AnimatableValue,
        to_value: AnimatableValue,
        start_time_ms: f64,
    ) -> Self {
        let current_value = from_value.clone();
        Self {
            property,
            start_time_ms,
            duration_ms: spec.duration_ms,
            delay_ms: spec.delay_ms,
            easing: spec.timing_function,
            behavior: spec.behavior,
            from_value,
            to_value,
            current_value,
            run_emitted: false,
            start_emitted: false,
            end_emitted: false,
            reversing_factor: 1.0,
        }
    }

    /// Evaluates the transition at timestamp `now_ms` and updates `current_value`.
    /// Returns any lifecycle events triggered during this evaluation step.
    pub fn step(&mut self, node_id: u64, now_ms: f64) -> Vec<TransitionLifecycleEvent> {
        let mut events = Vec::new();
        let elapsed_ms = (now_ms - self.start_time_ms) as f32;

        // 1. Check Run event
        if !self.run_emitted {
            self.run_emitted = true;
            events.push(TransitionLifecycleEvent::Run {
                node_id,
                property: self.property.as_str().to_string(),
                elapsed_time_sec: 0.0,
            });
        }

        // 2. Check Delay phase
        if elapsed_ms < self.delay_ms {
            self.current_value = self.from_value.clone();
            return events;
        }

        // 3. Active execution phase
        if !self.start_emitted {
            self.start_emitted = true;
            events.push(TransitionLifecycleEvent::Start {
                node_id,
                property: self.property.as_str().to_string(),
                elapsed_time_sec: (elapsed_ms - self.delay_ms).max(0.0) / 1000.0,
            });
        }

        let active_ms = elapsed_ms - self.delay_ms;
        let raw_progress = if self.duration_ms > 0.0 {
            (active_ms / self.duration_ms).clamp(0.0, 1.0)
        } else {
            1.0
        };

        let eased_progress = self.easing.evaluate(raw_progress);
        self.current_value =
            self.from_value
                .interpolate(&self.to_value, eased_progress, self.behavior);

        // 4. Completion check
        if raw_progress >= 1.0 && !self.end_emitted {
            self.end_emitted = true;
            events.push(TransitionLifecycleEvent::End {
                node_id,
                property: self.property.as_str().to_string(),
                elapsed_time_sec: self.duration_ms / 1000.0,
            });
        }

        events
    }

    /// Samples the live interpolated value at timestamp `now_ms` without mutating lifecycle flags.
    pub fn value_at(&self, now_ms: f64) -> AnimatableValue {
        let elapsed_ms = (now_ms - self.start_time_ms) as f32;
        if elapsed_ms < self.delay_ms {
            return self.from_value.clone();
        }
        let active_ms = elapsed_ms - self.delay_ms;
        let raw_progress = if self.duration_ms > 0.0 {
            (active_ms / self.duration_ms).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let eased_progress = self.easing.evaluate(raw_progress);
        self.from_value
            .interpolate(&self.to_value, eased_progress, self.behavior)
    }

    /// Checks if this transition has fully completed its duration and emitted its End event.
    pub fn is_finished(&self) -> bool {
        self.end_emitted
    }
}

/// Extracts an animatable property value from a `ComputedStyle`.
pub fn extract_animatable_value(
    style: &ComputedStyle,
    prop: &TransitionProperty,
) -> Option<AnimatableValue> {
    match prop {
        TransitionProperty::Color => Some(AnimatableValue::Color(style.color)),
        TransitionProperty::BackgroundColor => Some(AnimatableValue::Color(
            style.background_color.unwrap_or(Color::TRANSPARENT),
        )),
        TransitionProperty::Opacity => Some(AnimatableValue::Number(style.opacity)),
        TransitionProperty::Width => Some(AnimatableValue::Dimension(style.width)),
        TransitionProperty::Height => Some(AnimatableValue::Dimension(style.height)),
        TransitionProperty::MinWidth => Some(AnimatableValue::Dimension(style.min_width)),
        TransitionProperty::MaxWidth => Some(AnimatableValue::Dimension(style.max_width)),
        TransitionProperty::MinHeight => Some(AnimatableValue::Dimension(style.min_height)),
        TransitionProperty::MaxHeight => Some(AnimatableValue::Dimension(style.max_height)),
        TransitionProperty::Margin => Some(AnimatableValue::EdgeInsets(style.margin)),
        TransitionProperty::Padding => Some(AnimatableValue::EdgeInsets(style.padding)),
        TransitionProperty::BorderColor => Some(AnimatableValue::Color(
            style.border_color.unwrap_or(Color::TRANSPARENT),
        )),
        TransitionProperty::BorderWidth => Some(AnimatableValue::EdgeInsets(style.border_width)),
        TransitionProperty::BorderRadius => {
            Some(AnimatableValue::BorderRadius(style.border_radius))
        }
        TransitionProperty::FlexGrow => Some(AnimatableValue::Number(style.flex_grow)),
        TransitionProperty::FlexShrink => Some(AnimatableValue::Number(style.flex_shrink)),
        TransitionProperty::FlexBasis => Some(AnimatableValue::Dimension(style.flex_basis)),
        TransitionProperty::Gap => Some(AnimatableValue::Number(style.gap)),
        TransitionProperty::GapRow => Some(AnimatableValue::Number(style.gap_row)),
        TransitionProperty::GapCol => Some(AnimatableValue::Number(style.gap_col)),
        TransitionProperty::BoxShadow => Some(AnimatableValue::BoxShadow(style.box_shadow.clone())),
        TransitionProperty::Transform => Some(AnimatableValue::Transform(style.transform.clone())),
        TransitionProperty::ClipPath => style.clip_path.clone().map(AnimatableValue::ClipPath),
        _ => None,
    }
}

/// Applies an interpolated animatable property value onto a mutable `ComputedStyle`.
pub fn apply_animatable_value(
    style: &mut ComputedStyle,
    prop: &TransitionProperty,
    val: &AnimatableValue,
) {
    match (prop, val) {
        (TransitionProperty::Color, AnimatableValue::Color(c)) => style.color = *c,
        (TransitionProperty::BackgroundColor, AnimatableValue::Color(c)) => {
            style.background_color = Some(*c);
        }
        (TransitionProperty::Opacity, AnimatableValue::Number(n)) => style.opacity = *n,
        (TransitionProperty::Width, AnimatableValue::Dimension(d)) => style.width = *d,
        (TransitionProperty::Height, AnimatableValue::Dimension(d)) => style.height = *d,
        (TransitionProperty::MinWidth, AnimatableValue::Dimension(d)) => style.min_width = *d,
        (TransitionProperty::MaxWidth, AnimatableValue::Dimension(d)) => style.max_width = *d,
        (TransitionProperty::MinHeight, AnimatableValue::Dimension(d)) => style.min_height = *d,
        (TransitionProperty::MaxHeight, AnimatableValue::Dimension(d)) => style.max_height = *d,
        (TransitionProperty::Margin, AnimatableValue::EdgeInsets(m)) => style.margin = *m,
        (TransitionProperty::Padding, AnimatableValue::EdgeInsets(p)) => style.padding = *p,
        (TransitionProperty::BorderColor, AnimatableValue::Color(c)) => {
            style.border_color = Some(*c);
        }
        (TransitionProperty::BorderWidth, AnimatableValue::EdgeInsets(w)) => {
            style.border_width = *w;
        }
        (TransitionProperty::BorderRadius, AnimatableValue::BorderRadius(r)) => {
            style.border_radius = *r;
        }
        (TransitionProperty::FlexGrow, AnimatableValue::Number(n)) => {
            style.flex_grow = n.max(0.0);
        }
        (TransitionProperty::FlexShrink, AnimatableValue::Number(n)) => {
            style.flex_shrink = n.max(0.0);
        }
        (TransitionProperty::FlexBasis, AnimatableValue::Dimension(d)) => {
            style.flex_basis = *d;
        }
        (TransitionProperty::Gap, AnimatableValue::Number(n)) => {
            style.gap = n.max(0.0);
        }
        (TransitionProperty::GapRow, AnimatableValue::Number(n)) => {
            style.gap_row = n.max(0.0);
        }
        (TransitionProperty::GapCol, AnimatableValue::Number(n)) => {
            style.gap_col = n.max(0.0);
        }
        (TransitionProperty::BoxShadow, AnimatableValue::BoxShadow(s)) => {
            style.box_shadow = s.clone();
        }
        (TransitionProperty::Transform, AnimatableValue::Transform(t)) => {
            style.transform = t.clone();
        }
        (TransitionProperty::ClipPath, AnimatableValue::ClipPath(cp)) => {
            style.clip_path = Some(cp.clone());
        }
        _ => {}
    }
}

/// Finds the most specific `TransitionSpec` matching a target property.
pub fn find_transition_spec<'a>(
    specs: &'a [TransitionSpec],
    prop: &TransitionProperty,
) -> Option<&'a TransitionSpec> {
    // 1. Direct match on property
    if let Some(spec) = specs.iter().find(|s| &s.property == prop) {
        return Some(spec);
    }
    // 2. Shorthand family matches (`flex` -> flex-grow/shrink/basis, `gap` -> row-gap/column-gap)
    match prop {
        TransitionProperty::FlexGrow
        | TransitionProperty::FlexShrink
        | TransitionProperty::FlexBasis => {
            if let Some(spec) = specs
                .iter()
                .find(|s| s.property == TransitionProperty::Flex)
            {
                return Some(spec);
            }
        }
        TransitionProperty::GapRow | TransitionProperty::GapCol => {
            if let Some(spec) = specs.iter().find(|s| s.property == TransitionProperty::Gap) {
                return Some(spec);
            }
        }
        _ => {}
    }
    // 3. Fallback to 'all'
    if let Some(spec) = specs.iter().find(|s| s.property == TransitionProperty::All) {
        return Some(spec);
    }
    None
}
