//! Registry of named `@keyframes` tracks including built-in Tailwind animations.

use std::collections::HashMap;

use crate::parser::{KeyframeRule, StyleSheet};
use crate::transition::AnimatableValue;
use crate::types::{Dimension, TransformOp, TransitionEasing, TransitionProperty};

use super::{CompiledKeyframeStop, KeyframeTrack};

/// Registry of available named `@keyframes` tracks (including default Tailwind animations).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeRegistry {
    tracks: HashMap<String, KeyframeTrack>,
}

impl Default for KeyframeRegistry {
    fn default() -> Self {
        let mut reg = Self {
            tracks: HashMap::new(),
        };
        reg.register_builtin_tailwind_tracks();
        reg
    }
}

impl KeyframeRegistry {
    /// Creates a new `KeyframeRegistry` populated with standard Tailwind built-in animation tracks.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the default Tailwind CSS keyframe animation tracks (`spin`, `ping`, `pulse`, `bounce`).
    fn register_builtin_tailwind_tracks(&mut self) {
        // 1. spin: from { transform: rotate(0deg); } to { transform: rotate(360deg); }
        let mut spin_0 = HashMap::new();
        spin_0.insert(
            TransitionProperty::Transform,
            AnimatableValue::Transform(vec![TransformOp::Rotate(0.0)]),
        );
        let mut spin_1 = HashMap::new();
        spin_1.insert(
            TransitionProperty::Transform,
            AnimatableValue::Transform(vec![TransformOp::Rotate(2.0 * std::f32::consts::PI)]),
        );
        self.tracks.insert(
            "spin".to_string(),
            KeyframeTrack {
                name: "spin".to_string(),
                stops: vec![
                    CompiledKeyframeStop {
                        offset: 0.0,
                        properties: spin_0,
                        timing_function: None,
                    },
                    CompiledKeyframeStop {
                        offset: 1.0,
                        properties: spin_1,
                        timing_function: None,
                    },
                ],
            },
        );

        // 2. ping: 75%, 100% { transform: scale(2); opacity: 0; } (0% defaults to scale(1), opacity: 1)
        let mut ping_0 = HashMap::new();
        ping_0.insert(
            TransitionProperty::Transform,
            AnimatableValue::Transform(vec![TransformOp::Scale(1.0, 1.0)]),
        );
        ping_0.insert(TransitionProperty::Opacity, AnimatableValue::Number(1.0));

        let mut ping_75 = HashMap::new();
        ping_75.insert(
            TransitionProperty::Transform,
            AnimatableValue::Transform(vec![TransformOp::Scale(2.0, 2.0)]),
        );
        ping_75.insert(TransitionProperty::Opacity, AnimatableValue::Number(0.0));

        self.tracks.insert(
            "ping".to_string(),
            KeyframeTrack {
                name: "ping".to_string(),
                stops: vec![
                    CompiledKeyframeStop {
                        offset: 0.0,
                        properties: ping_0,
                        timing_function: None,
                    },
                    CompiledKeyframeStop {
                        offset: 0.75,
                        properties: ping_75.clone(),
                        timing_function: None,
                    },
                    CompiledKeyframeStop {
                        offset: 1.0,
                        properties: ping_75,
                        timing_function: None,
                    },
                ],
            },
        );

        // 3. pulse: 50% { opacity: .5; }
        let mut pulse_0 = HashMap::new();
        pulse_0.insert(TransitionProperty::Opacity, AnimatableValue::Number(1.0));
        let mut pulse_50 = HashMap::new();
        pulse_50.insert(TransitionProperty::Opacity, AnimatableValue::Number(0.5));
        let mut pulse_100 = HashMap::new();
        pulse_100.insert(TransitionProperty::Opacity, AnimatableValue::Number(1.0));

        self.tracks.insert(
            "pulse".to_string(),
            KeyframeTrack {
                name: "pulse".to_string(),
                stops: vec![
                    CompiledKeyframeStop {
                        offset: 0.0,
                        properties: pulse_0,
                        timing_function: None,
                    },
                    CompiledKeyframeStop {
                        offset: 0.5,
                        properties: pulse_50,
                        timing_function: None,
                    },
                    CompiledKeyframeStop {
                        offset: 1.0,
                        properties: pulse_100,
                        timing_function: None,
                    },
                ],
            },
        );

        // 4. bounce: 0%, 100% { transform: translateY(-25%); } 50% { transform: none; }
        let mut bounce_up = HashMap::new();
        bounce_up.insert(
            TransitionProperty::Transform,
            AnimatableValue::Transform(vec![TransformOp::Translate(
                Dimension::Px(0.0),
                Dimension::Percent(-25.0),
            )]),
        );
        let mut bounce_down = HashMap::new();
        bounce_down.insert(
            TransitionProperty::Transform,
            AnimatableValue::Transform(vec![TransformOp::Translate(
                Dimension::Px(0.0),
                Dimension::Px(0.0),
            )]),
        );

        self.tracks.insert(
            "bounce".to_string(),
            KeyframeTrack {
                name: "bounce".to_string(),
                stops: vec![
                    CompiledKeyframeStop {
                        offset: 0.0,
                        properties: bounce_up.clone(),
                        timing_function: Some(TransitionEasing::CubicBezier(0.8, 0.0, 1.0, 1.0)),
                    },
                    CompiledKeyframeStop {
                        offset: 0.5,
                        properties: bounce_down,
                        timing_function: Some(TransitionEasing::CubicBezier(0.0, 0.0, 0.2, 1.0)),
                    },
                    CompiledKeyframeStop {
                        offset: 1.0,
                        properties: bounce_up,
                        timing_function: None,
                    },
                ],
            },
        );
    }

    /// Registers all parsed `@keyframes` rules from a stylesheet into this registry.
    pub fn register_stylesheet(&mut self, sheet: &StyleSheet) {
        for rule in &sheet.keyframes {
            self.register_rule(rule);
        }
    }

    /// Registers a single `KeyframeRule` into the registry.
    pub fn register_rule(&mut self, rule: &KeyframeRule) {
        let track = KeyframeTrack::from_rule(rule);
        self.tracks.insert(rule.name.clone(), track);
    }

    /// Registers an already compiled `KeyframeTrack`.
    pub fn register_track(&mut self, track: KeyframeTrack) {
        self.tracks.insert(track.name.clone(), track);
    }

    /// Looks up a registered track by animation name.
    pub fn get(&self, name: &str) -> Option<&KeyframeTrack> {
        self.tracks.get(name)
    }
}
