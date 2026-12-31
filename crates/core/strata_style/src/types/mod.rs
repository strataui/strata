//! Core CSS style types, layout enums, and ComputedStyle representation.

mod computed;
mod layout;
mod motion;
mod transform;
mod typography_ui;
mod visual;

use std::sync::Arc;
pub use strata_primitives::color::Rgba;
pub use strata_primitives::geom::{EdgeInsets, Matrix4x4};
pub use strata_primitives::AtomId;

pub type Color = Rgba;
pub type CustomPropertyMap = Arc<Vec<(AtomId, AtomId)>>;

pub use computed::ComputedStyle;
pub use layout::{
    AlignItems, AlignSelf, BorderCollapse, BoxSizing, CaptionSide, Clear, Dimension, Display,
    FlexDirection, FlexWrap, Float, GridAutoFlow, GridAutoRepeatMode, GridTrack, GridTrackBreadth,
    JustifyContent, Position, TableLayout,
};
pub use motion::{
    cubic_bezier_solve, evaluate_steps, AnimationDirection, AnimationFillMode,
    AnimationIterationCount, AnimationPlayState, AnimationRange, AnimationRangeName,
    AnimationSpec, AnimationTimeline, ScrollAxis, ScrollTimelineSource, StepPosition,
    TransitionBehavior, TransitionEasing, TransitionProperty, TransitionSpec,
};
pub use transform::{
    compute_transform_matrix, BackfaceVisibility, TransformOp, TransformOrigin, TransformStyle,
};
pub use typography_ui::{
    BorderStyle, Containment, ContentVisibility, Cursor, FontStyle, FontWeight, ObjectFit,
    PointerEvents, TextAlign, TextDecoration, TextOverflow, TextTransform, UserSelect,
    VerticalAlign, Visibility, WhiteSpace,
};
pub use visual::{
    BlendMode, BorderRadius, BoxShadow, ColorStop, Gradient, Isolation, Overflow, ScrollbarGutter,
};
