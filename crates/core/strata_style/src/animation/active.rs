//! Active keyframe animation instances and lifecycle events.

use std::collections::HashMap;

use crate::transition::AnimatableValue;
use crate::types::{
    AnimationDirection, AnimationFillMode, AnimationIterationCount, AnimationPlayState,
    AnimationSpec, ComputedStyle, TransitionProperty,
};

use super::KeyframeTrack;

/// Lifecycle events emitted during CSS keyframe animation execution (W3C CSS Animations Level 1).
#[derive(Debug, Clone, PartialEq)]
pub enum AnimationLifecycleEvent {
    Start {
        node_id: u64,
        name: String,
        elapsed_time_sec: f32,
    },
    Iteration {
        node_id: u64,
        name: String,
        elapsed_time_sec: f32,
    },
    End {
        node_id: u64,
        name: String,
        elapsed_time_sec: f32,
    },
    Cancel {
        node_id: u64,
        name: String,
        elapsed_time_sec: f32,
    },
}

/// An active running or paused instance of a named keyframe animation on a DOM node.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveKeyframeAnimation {
    pub name: String,
    pub spec: AnimationSpec,
    pub track: KeyframeTrack,
    pub start_time_ms: f64,
    pub current_iteration: u32,
    pub start_emitted: bool,
    pub end_emitted: bool,
    pub is_finished: bool,
    pub current_values: HashMap<TransitionProperty, AnimatableValue>,
}

impl ActiveKeyframeAnimation {
    /// Creates a new active keyframe animation starting at `now_ms`.
    pub fn new(spec: AnimationSpec, track: KeyframeTrack, now_ms: f64) -> Self {
        let name = spec.name.clone();
        Self {
            name,
            spec,
            track,
            start_time_ms: now_ms,
            current_iteration: 0,
            start_emitted: false,
            end_emitted: false,
            is_finished: false,
            current_values: HashMap::new(),
        }
    }

    /// Advances the animation to timestamp `now_ms` and computes updated animatable values.
    pub fn step(
        &mut self,
        node_id: u64,
        now_ms: f64,
        base_style: &ComputedStyle,
    ) -> Vec<AnimationLifecycleEvent> {
        let mut events = Vec::new();
        if self.is_finished {
            return events;
        }

        // If paused, maintain existing current values without advancing time
        if self.spec.play_state == AnimationPlayState::Paused {
            return events;
        }

        let elapsed_ms = (now_ms - self.start_time_ms).max(0.0) as f32;

        // 1. Delay phase
        if elapsed_ms < self.spec.delay_ms {
            if self.spec.fill_mode == AnimationFillMode::Backwards
                || self.spec.fill_mode == AnimationFillMode::Both
            {
                let start_progress = match self.spec.direction {
                    AnimationDirection::Reverse | AnimationDirection::AlternateReverse => 1.0,
                    _ => 0.0,
                };
                self.current_values = self.track.sample(start_progress, base_style);
            }
            return events;
        }

        let active_ms = elapsed_ms - self.spec.delay_ms;

        // 2. Start event
        if !self.start_emitted {
            self.start_emitted = true;
            events.push(AnimationLifecycleEvent::Start {
                node_id,
                name: self.name.clone(),
                elapsed_time_sec: 0.0,
            });
        }

        let dur = self.spec.duration_ms.max(1.0);
        let raw_iter = active_ms / dur;
        let iter_idx = raw_iter.floor() as u32;

        // 3. Completion check for finite iteration counts
        if let AnimationIterationCount::Count(max_count) = self.spec.iteration_count {
            if active_ms >= max_count * dur {
                self.is_finished = true;
                if !self.end_emitted {
                    self.end_emitted = true;
                    events.push(AnimationLifecycleEvent::End {
                        node_id,
                        name: self.name.clone(),
                        elapsed_time_sec: max_count * dur / 1000.0,
                    });
                }

                if self.spec.fill_mode == AnimationFillMode::Forwards
                    || self.spec.fill_mode == AnimationFillMode::Both
                {
                    // Compute final position taking direction into account
                    let final_iter_idx = (max_count - 0.0001).floor() as u32;
                    let final_frac = if max_count.fract() == 0.0 {
                        1.0
                    } else {
                        max_count.fract()
                    };
                    let solved_t = self.spec.timing_function.solve(final_frac);
                    let final_progress = match self.spec.direction {
                        AnimationDirection::Normal => solved_t,
                        AnimationDirection::Reverse => 1.0 - solved_t,
                        AnimationDirection::Alternate => {
                            if final_iter_idx.is_multiple_of(2) {
                                solved_t
                            } else {
                                1.0 - solved_t
                            }
                        }
                        AnimationDirection::AlternateReverse => {
                            if final_iter_idx.is_multiple_of(2) {
                                1.0 - solved_t
                            } else {
                                solved_t
                            }
                        }
                    };
                    self.current_values = self.track.sample(final_progress, base_style);
                } else {
                    self.current_values.clear();
                }

                return events;
            }
        }

        // 4. Iteration boundary event
        if iter_idx > self.current_iteration {
            self.current_iteration = iter_idx;
            events.push(AnimationLifecycleEvent::Iteration {
                node_id,
                name: self.name.clone(),
                elapsed_time_sec: (iter_idx as f32 * dur) / 1000.0,
            });
        }

        // 5. Active fractional progress calculation
        let frac = (active_ms % dur) / dur;
        let solved_t = self.spec.timing_function.solve(frac);

        let progress = match self.spec.direction {
            AnimationDirection::Normal => solved_t,
            AnimationDirection::Reverse => 1.0 - solved_t,
            AnimationDirection::Alternate => {
                if iter_idx.is_multiple_of(2) {
                    solved_t
                } else {
                    1.0 - solved_t
                }
            }
            AnimationDirection::AlternateReverse => {
                if iter_idx.is_multiple_of(2) {
                    1.0 - solved_t
                } else {
                    solved_t
                }
            }
        };

        self.current_values = self.track.sample(progress, base_style);

        events
    }

    /// Advances the animation according to a normalized timeline progress fraction in [0.0, 1.0] (for scroll-driven animations).
    pub fn step_progress(
        &mut self,
        node_id: u64,
        progress: f32,
        base_style: &ComputedStyle,
    ) -> Vec<AnimationLifecycleEvent> {
        let mut events = Vec::new();
        if self.spec.play_state == AnimationPlayState::Paused {
            return events;
        }

        if !self.start_emitted {
            self.start_emitted = true;
            events.push(AnimationLifecycleEvent::Start {
                node_id,
                name: self.name.clone(),
                elapsed_time_sec: 0.0,
            });
        }

        // Apply range boundaries if configured
        let range = &self.spec.range;
        let p_clamped = progress.clamp(0.0, 1.0);
        let range_span = (range.end_offset - range.start_offset).abs();
        let effective_p = if range_span > 0.0 {
            ((p_clamped - range.start_offset) / range_span).clamp(0.0, 1.0)
        } else {
            p_clamped
        };

        let solved_t = self.spec.timing_function.solve(effective_p);
        let final_progress = match self.spec.direction {
            AnimationDirection::Normal => solved_t,
            AnimationDirection::Reverse => 1.0 - solved_t,
            AnimationDirection::Alternate | AnimationDirection::AlternateReverse => solved_t,
        };

        self.current_values = self.track.sample(final_progress, base_style);

        if progress >= 1.0 && !self.end_emitted {
            self.end_emitted = true;
            events.push(AnimationLifecycleEvent::End {
                node_id,
                name: self.name.clone(),
                elapsed_time_sec: 0.0,
            });
        }

        events
    }
}
