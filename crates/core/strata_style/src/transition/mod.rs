//! W3C CSS Transitions Level 1 and Level 2 continuous interpolation engine.
//!
//! Provides dual-buffer style diffing, cubic-Bézier and stepped easing evaluation,
//! smooth retargeting and reversal without visual popping, and lifecycle event tracking.

mod active;
mod interpolate;
mod manager;

pub use active::{
    apply_animatable_value, extract_animatable_value, find_transition_spec, ActiveTransition,
    TransitionLifecycleEvent,
};
pub use interpolate::{
    interpolate_border_radius, interpolate_box_shadow, interpolate_color, interpolate_dimension,
    interpolate_edge_insets, interpolate_single_transform_op, interpolate_transform_ops,
    AnimatableValue,
};
pub use manager::TransitionManager;
