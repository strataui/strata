//! Transitions, animations, view transitions, and transform cascade handlers.

use crate::parser::{
    parse_angle_rad, parse_animation_delays, parse_animation_directions,
    parse_animation_durations, parse_animation_fill_modes, parse_animation_iteration_counts,
    parse_animation_names, parse_animation_play_states, parse_animation_range,
    parse_animation_timeline, parse_animation_timing_functions, parse_animations,
    parse_backface_visibility, parse_dimension, parse_transform_list, parse_transform_origin,
    parse_transform_style, parse_transition_behaviors, parse_transition_delays,
    parse_transition_durations, parse_transition_properties, parse_transition_timing_functions,
    parse_transitions, parse_view_transition_name,
};
use crate::types::{AnimationSpec, ComputedStyle, Dimension, TransformOp, TransitionSpec};

pub(super) fn apply_motion_transform_property(style: &mut ComputedStyle, prop: &str, val: &str) -> bool {
    match prop {
        "transition" => {
            style.transitions = parse_transitions(val);
        }
        "transition-property" => {
            let props = parse_transition_properties(val);
            if style.transitions.is_empty() {
                style.transitions = props
                    .into_iter()
                    .map(|p| TransitionSpec {
                        property: p,
                        ..Default::default()
                    })
                    .collect();
            } else {
                let n = props.len();
                let mut new_transitions = Vec::with_capacity(n);
                for (i, p) in props.into_iter().enumerate() {
                    let mut spec = style.transitions[i % style.transitions.len()].clone();
                    spec.property = p;
                    new_transitions.push(spec);
                }
                style.transitions = new_transitions;
            }
        }
        "transition-duration" => {
            let durations = parse_transition_durations(val);
            if !durations.is_empty() {
                if style.transitions.is_empty() {
                    style.transitions = durations
                        .into_iter()
                        .map(|d| TransitionSpec {
                            duration_ms: d,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = durations.len();
                    for (i, spec) in style.transitions.iter_mut().enumerate() {
                        spec.duration_ms = durations[i % m];
                    }
                }
            }
        }
        "transition-timing-function" => {
            let easings = parse_transition_timing_functions(val);
            if !easings.is_empty() {
                if style.transitions.is_empty() {
                    style.transitions = easings
                        .into_iter()
                        .map(|e| TransitionSpec {
                            timing_function: e,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = easings.len();
                    for (i, spec) in style.transitions.iter_mut().enumerate() {
                        spec.timing_function = easings[i % m];
                    }
                }
            }
        }
        "transition-delay" => {
            let delays = parse_transition_delays(val);
            if !delays.is_empty() {
                if style.transitions.is_empty() {
                    style.transitions = delays
                        .into_iter()
                        .map(|d| TransitionSpec {
                            delay_ms: d,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = delays.len();
                    for (i, spec) in style.transitions.iter_mut().enumerate() {
                        spec.delay_ms = delays[i % m];
                    }
                }
            }
        }
        "transition-behavior" => {
            let behaviors = parse_transition_behaviors(val);
            if !behaviors.is_empty() {
                if style.transitions.is_empty() {
                    style.transitions = behaviors
                        .into_iter()
                        .map(|b| TransitionSpec {
                            behavior: b,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = behaviors.len();
                    for (i, spec) in style.transitions.iter_mut().enumerate() {
                        spec.behavior = behaviors[i % m];
                    }
                }
            }
        }
        "animation" => {
            style.animations = parse_animations(val);
        }
        "animation-name" => {
            let names = parse_animation_names(val);
            if style.animations.is_empty() {
                style.animations = names
                    .into_iter()
                    .map(|n| AnimationSpec {
                        name: n,
                        ..Default::default()
                    })
                    .collect();
            } else {
                let n = names.len();
                let mut new_anims = Vec::with_capacity(n);
                for (i, name) in names.into_iter().enumerate() {
                    let mut spec = style.animations[i % style.animations.len()].clone();
                    spec.name = name;
                    new_anims.push(spec);
                }
                style.animations = new_anims;
            }
        }
        "animation-duration" => {
            let durations = parse_animation_durations(val);
            if !durations.is_empty() {
                if style.animations.is_empty() {
                    style.animations = durations
                        .into_iter()
                        .map(|d| AnimationSpec {
                            duration_ms: d,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = durations.len();
                    for (i, spec) in style.animations.iter_mut().enumerate() {
                        spec.duration_ms = durations[i % m];
                    }
                }
            }
        }
        "animation-timing-function" => {
            let easings = parse_animation_timing_functions(val);
            if !easings.is_empty() {
                if style.animations.is_empty() {
                    style.animations = easings
                        .into_iter()
                        .map(|e| AnimationSpec {
                            timing_function: e,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = easings.len();
                    for (i, spec) in style.animations.iter_mut().enumerate() {
                        spec.timing_function = easings[i % m];
                    }
                }
            }
        }
        "animation-delay" => {
            let delays = parse_animation_delays(val);
            if !delays.is_empty() {
                if style.animations.is_empty() {
                    style.animations = delays
                        .into_iter()
                        .map(|d| AnimationSpec {
                            delay_ms: d,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = delays.len();
                    for (i, spec) in style.animations.iter_mut().enumerate() {
                        spec.delay_ms = delays[i % m];
                    }
                }
            }
        }
        "animation-iteration-count" => {
            let counts = parse_animation_iteration_counts(val);
            if !counts.is_empty() {
                if style.animations.is_empty() {
                    style.animations = counts
                        .into_iter()
                        .map(|c| AnimationSpec {
                            iteration_count: c,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = counts.len();
                    for (i, spec) in style.animations.iter_mut().enumerate() {
                        spec.iteration_count = counts[i % m];
                    }
                }
            }
        }
        "animation-direction" => {
            let directions = parse_animation_directions(val);
            if !directions.is_empty() {
                if style.animations.is_empty() {
                    style.animations = directions
                        .into_iter()
                        .map(|d| AnimationSpec {
                            direction: d,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = directions.len();
                    for (i, spec) in style.animations.iter_mut().enumerate() {
                        spec.direction = directions[i % m];
                    }
                }
            }
        }
        "animation-fill-mode" => {
            let fill_modes = parse_animation_fill_modes(val);
            if !fill_modes.is_empty() {
                if style.animations.is_empty() {
                    style.animations = fill_modes
                        .into_iter()
                        .map(|f| AnimationSpec {
                            fill_mode: f,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = fill_modes.len();
                    for (i, spec) in style.animations.iter_mut().enumerate() {
                        spec.fill_mode = fill_modes[i % m];
                    }
                }
            }
        }
        "animation-play-state" => {
            let play_states = parse_animation_play_states(val);
            if !play_states.is_empty() {
                if style.animations.is_empty() {
                    style.animations = play_states
                        .into_iter()
                        .map(|ps| AnimationSpec {
                            play_state: ps,
                            ..Default::default()
                        })
                        .collect();
                } else {
                    let m = play_states.len();
                    for (i, spec) in style.animations.iter_mut().enumerate() {
                        spec.play_state = play_states[i % m];
                    }
                }
            }
        }
        "animation-timeline" => {
            let timeline = parse_animation_timeline(val);
            style.animation_timeline = timeline.clone();
            if style.animations.is_empty() {
                style.animations.push(AnimationSpec {
                    timeline,
                    ..Default::default()
                });
            } else {
                for spec in style.animations.iter_mut() {
                    spec.timeline = timeline.clone();
                }
            }
        }
        "animation-range" => {
            let range = parse_animation_range(val);
            style.animation_range = range;
            if style.animations.is_empty() {
                style.animations.push(AnimationSpec {
                    range,
                    ..Default::default()
                });
            } else {
                for spec in style.animations.iter_mut() {
                    spec.range = range;
                }
            }
        }
        "view-transition-name" => {
            style.view_transition_name = parse_view_transition_name(val);
        }
        "transform" => {
            style.transform = parse_transform_list(val);
        }
        "transform-origin" => {
            if let Some(orig) = parse_transform_origin(val) {
                style.transform_origin = orig;
            }
        }
        "transform-style" => {
            if let Some(ts) = parse_transform_style(val) {
                style.transform_style = ts;
            }
        }
        "perspective" => {
            let trimmed = val.trim().to_ascii_lowercase();
            if trimmed == "none" {
                style.perspective = None;
            } else if let Some(dim) = parse_dimension(&trimmed) {
                let px = match dim {
                    Dimension::Px(p) => p,
                    Dimension::Rem(rem) => rem * 16.0,
                    Dimension::Em(em) => em * 16.0,
                    _ => 0.0,
                };
                style.perspective = if px > 0.0 { Some(px) } else { None };
            }
        }
        "backface-visibility" => {
            if let Some(bv) = parse_backface_visibility(val) {
                style.backface_visibility = bv;
            }
        }
        "rotate" => {
            if let Some(rad) = parse_angle_rad(val) {
                style
                    .transform
                    .retain(|op| !matches!(op, TransformOp::Rotate(_)));
                style.transform.push(TransformOp::Rotate(rad));
            }
        }
        "scale" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            if let Some(first) = parts.first().and_then(|s| s.parse::<f32>().ok()) {
                let second = parts
                    .get(1)
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or(first);
                style
                    .transform
                    .retain(|op| !matches!(op, TransformOp::Scale(_, _)));
                style.transform.push(TransformOp::Scale(first, second));
            }
        }
        "translate" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            if let Some(dx) = parts.first().and_then(|s| parse_dimension(s)) {
                let dy = parts
                    .get(1)
                    .and_then(|s| parse_dimension(s))
                    .unwrap_or(Dimension::Px(0.0));
                style
                    .transform
                    .retain(|op| !matches!(op, TransformOp::Translate(_, _)));
                style.transform.push(TransformOp::Translate(dx, dy));
            }
        }
        _ => return false,
    }
    true
}
