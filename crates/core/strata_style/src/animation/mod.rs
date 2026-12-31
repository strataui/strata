//! High-performance CSS keyframe animation runtime, track sampling, and iteration engine.

mod active;
mod manager;
mod registry;
mod track;

pub use active::{ActiveKeyframeAnimation, AnimationLifecycleEvent};
pub use manager::AnimationManager;
pub use registry::KeyframeRegistry;
pub use track::{interpolate_animatable_value, CompiledKeyframeStop, KeyframeTrack};
