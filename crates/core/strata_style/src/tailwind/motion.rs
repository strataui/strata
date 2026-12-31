//! Tailwind transition, animation, view-transition, timeline, and range utilities.

use crate::types::{
    AnimationDirection, AnimationFillMode, AnimationIterationCount, AnimationPlayState,
    AnimationRange, AnimationRangeName, AnimationSpec, AnimationTimeline, ComputedStyle,
    ScrollAxis, ScrollTimelineSource, TransitionBehavior, TransitionEasing, TransitionProperty,
    TransitionSpec,
};

use super::tokens::extract_bracket_content;

pub(super) fn apply_motion_utility(
    style: &mut ComputedStyle,
    class: &str,
    allow_underscore_space: bool,
) -> bool {
    // Transitions & Animations (Tailwind v3/v4)
    if class == "transition" {
        let default_easing = TransitionEasing::CubicBezier(0.4, 0.0, 0.2, 1.0);
        style.transitions = vec![
            TransitionSpec {
                property: TransitionProperty::Color,
                duration_ms: 150.0,
                timing_function: default_easing,
                delay_ms: 0.0,
                behavior: TransitionBehavior::Normal,
            },
            TransitionSpec {
                property: TransitionProperty::BackgroundColor,
                duration_ms: 150.0,
                timing_function: default_easing,
                delay_ms: 0.0,
                behavior: TransitionBehavior::Normal,
            },
            TransitionSpec {
                property: TransitionProperty::BorderColor,
                duration_ms: 150.0,
                timing_function: default_easing,
                delay_ms: 0.0,
                behavior: TransitionBehavior::Normal,
            },
            TransitionSpec {
                property: TransitionProperty::Opacity,
                duration_ms: 150.0,
                timing_function: default_easing,
                delay_ms: 0.0,
                behavior: TransitionBehavior::Normal,
            },
            TransitionSpec {
                property: TransitionProperty::BoxShadow,
                duration_ms: 150.0,
                timing_function: default_easing,
                delay_ms: 0.0,
                behavior: TransitionBehavior::Normal,
            },
            TransitionSpec {
                property: TransitionProperty::Transform,
                duration_ms: 150.0,
                timing_function: default_easing,
                delay_ms: 0.0,
                behavior: TransitionBehavior::Normal,
            },
        ];
        return true;
    }
    if class == "transition-all" {
        style.transitions = vec![TransitionSpec {
            property: TransitionProperty::All,
            duration_ms: 150.0,
            timing_function: TransitionEasing::CubicBezier(0.4, 0.0, 0.2, 1.0),
            delay_ms: 0.0,
            behavior: TransitionBehavior::Normal,
        }];
        return true;
    }
    if class == "transition-colors" {
        let default_easing = TransitionEasing::CubicBezier(0.4, 0.0, 0.2, 1.0);
        style.transitions = vec![
            TransitionSpec {
                property: TransitionProperty::Color,
                duration_ms: 150.0,
                timing_function: default_easing,
                delay_ms: 0.0,
                behavior: TransitionBehavior::Normal,
            },
            TransitionSpec {
                property: TransitionProperty::BackgroundColor,
                duration_ms: 150.0,
                timing_function: default_easing,
                delay_ms: 0.0,
                behavior: TransitionBehavior::Normal,
            },
            TransitionSpec {
                property: TransitionProperty::BorderColor,
                duration_ms: 150.0,
                timing_function: default_easing,
                delay_ms: 0.0,
                behavior: TransitionBehavior::Normal,
            },
        ];
        return true;
    }
    if class == "transition-opacity" {
        style.transitions = vec![TransitionSpec {
            property: TransitionProperty::Opacity,
            duration_ms: 150.0,
            timing_function: TransitionEasing::CubicBezier(0.4, 0.0, 0.2, 1.0),
            delay_ms: 0.0,
            behavior: TransitionBehavior::Normal,
        }];
        return true;
    }
    if class == "transition-shadow" {
        style.transitions = vec![TransitionSpec {
            property: TransitionProperty::BoxShadow,
            duration_ms: 150.0,
            timing_function: TransitionEasing::CubicBezier(0.4, 0.0, 0.2, 1.0),
            delay_ms: 0.0,
            behavior: TransitionBehavior::Normal,
        }];
        return true;
    }
    if class == "transition-transform" {
        style.transitions = vec![TransitionSpec {
            property: TransitionProperty::Transform,
            duration_ms: 150.0,
            timing_function: TransitionEasing::CubicBezier(0.4, 0.0, 0.2, 1.0),
            delay_ms: 0.0,
            behavior: TransitionBehavior::Normal,
        }];
        return true;
    }
    if class == "transition-none" {
        style.transitions = vec![TransitionSpec {
            property: TransitionProperty::None,
            duration_ms: 0.0,
            ..Default::default()
        }];
        return true;
    }
    if let Some(raw_list) = class
        .strip_prefix("transition-[")
        .and_then(|rest| rest.strip_suffix(']'))
    {
        let (dur, easing, delay, behavior) = style
            .transitions
            .first()
            .map(|s| (s.duration_ms, s.timing_function, s.delay_ms, s.behavior))
            .unwrap_or((
                150.0,
                TransitionEasing::CubicBezier(0.4, 0.0, 0.2, 1.0),
                0.0,
                TransitionBehavior::Normal,
            ));
        let specs: Vec<TransitionSpec> = raw_list
            .split(',')
            .map(|part| part.trim())
            .filter(|part| !part.is_empty())
            .map(|part| TransitionSpec {
                property: TransitionProperty::parse(part),
                duration_ms: dur,
                timing_function: easing,
                delay_ms: delay,
                behavior,
            })
            .collect();
        if !specs.is_empty() {
            style.transitions = specs;
            return true;
        }
    }

    if let Some(dur_str) = class.strip_prefix("duration-") {
        let dur_ms = match dur_str {
            "0" => Some(0.0),
            "75" => Some(75.0),
            "100" => Some(100.0),
            "150" => Some(150.0),
            "200" => Some(200.0),
            "300" => Some(300.0),
            "500" => Some(500.0),
            "700" => Some(700.0),
            "1000" => Some(1000.0),
            custom => {
                let inner = extract_bracket_content(custom).unwrap_or(custom);
                crate::parser::parse_time_ms(inner)
            }
        };
        if let Some(d) = dur_ms {
            if style.transitions.is_empty() {
                style.transitions = vec![TransitionSpec {
                    duration_ms: d,
                    ..Default::default()
                }];
            } else {
                for spec in &mut style.transitions {
                    spec.duration_ms = d;
                }
            }
            return true;
        }
    }

    if let Some(ease_str) = class.strip_prefix("ease-") {
        let easing = match ease_str {
            "linear" => Some(TransitionEasing::Linear),
            "in" => Some(TransitionEasing::CubicBezier(0.4, 0.0, 1.0, 1.0)),
            "out" => Some(TransitionEasing::CubicBezier(0.0, 0.0, 0.2, 1.0)),
            "in-out" => Some(TransitionEasing::CubicBezier(0.4, 0.0, 0.2, 1.0)),
            "initial" => Some(TransitionEasing::Ease),
            custom => {
                let inner = extract_bracket_content(custom).unwrap_or(custom);
                TransitionEasing::parse(inner)
            }
        };
        if let Some(e) = easing {
            if style.transitions.is_empty() {
                style.transitions = vec![TransitionSpec {
                    timing_function: e,
                    ..Default::default()
                }];
            } else {
                for spec in &mut style.transitions {
                    spec.timing_function = e;
                }
            }
            return true;
        }
    }

    if let Some(delay_str) = class.strip_prefix("delay-") {
        let delay_ms = match delay_str {
            "75" => Some(75.0),
            "100" => Some(100.0),
            "150" => Some(150.0),
            "200" => Some(200.0),
            "300" => Some(300.0),
            "500" => Some(500.0),
            "700" => Some(700.0),
            "1000" => Some(1000.0),
            custom => {
                let inner = extract_bracket_content(custom).unwrap_or(custom);
                crate::parser::parse_time_ms(inner)
            }
        };
        if let Some(del) = delay_ms {
            if style.transitions.is_empty() {
                style.transitions = vec![TransitionSpec {
                    delay_ms: del,
                    ..Default::default()
                }];
            } else {
                for spec in &mut style.transitions {
                    spec.delay_ms = del;
                }
            }
            return true;
        }
    }

    // Animations (Tailwind v3/v4)
    if class == "animate-none" {
        style.animations.clear();
        return true;
    }
    if class == "animate-spin" {
        style.animations = vec![AnimationSpec {
            name: "spin".to_string(),
            duration_ms: 1000.0,
            timing_function: TransitionEasing::Linear,
            delay_ms: 0.0,
            iteration_count: AnimationIterationCount::Infinite,
            direction: AnimationDirection::Normal,
            fill_mode: AnimationFillMode::None,
            play_state: AnimationPlayState::Running,
            ..Default::default()
        }];
        return true;
    }
    if class == "animate-ping" {
        style.animations = vec![AnimationSpec {
            name: "ping".to_string(),
            duration_ms: 1000.0,
            timing_function: TransitionEasing::CubicBezier(0.0, 0.0, 0.2, 1.0),
            delay_ms: 0.0,
            iteration_count: AnimationIterationCount::Infinite,
            direction: AnimationDirection::Normal,
            fill_mode: AnimationFillMode::None,
            play_state: AnimationPlayState::Running,
            ..Default::default()
        }];
        return true;
    }
    if class == "animate-pulse" {
        style.animations = vec![AnimationSpec {
            name: "pulse".to_string(),
            duration_ms: 2000.0,
            timing_function: TransitionEasing::CubicBezier(0.4, 0.0, 0.6, 1.0),
            delay_ms: 0.0,
            iteration_count: AnimationIterationCount::Infinite,
            direction: AnimationDirection::Normal,
            fill_mode: AnimationFillMode::None,
            play_state: AnimationPlayState::Running,
            ..Default::default()
        }];
        return true;
    }
    if class == "animate-bounce" {
        style.animations = vec![AnimationSpec {
            name: "bounce".to_string(),
            duration_ms: 1000.0,
            timing_function: TransitionEasing::Ease,
            delay_ms: 0.0,
            iteration_count: AnimationIterationCount::Infinite,
            direction: AnimationDirection::Normal,
            fill_mode: AnimationFillMode::None,
            play_state: AnimationPlayState::Running,
            ..Default::default()
        }];
        return true;
    }
    if let Some(rest) = class.strip_prefix("animate-") {
        if let Some(inner) = extract_bracket_content(rest) {
            let normalized = if allow_underscore_space {
                std::borrow::Cow::Owned(inner.replace('_', " "))
            } else {
                std::borrow::Cow::Borrowed(inner)
            };
            let parsed = crate::parser::parse_animations(&normalized);
            if !parsed.is_empty() {
                style.animations = parsed;
                return true;
            }
        } else {
            style.animations = vec![AnimationSpec {
                name: rest.to_string(),
                duration_ms: 1000.0,
                timing_function: TransitionEasing::Ease,
                delay_ms: 0.0,
                iteration_count: AnimationIterationCount::Count(1.0),
                direction: AnimationDirection::Normal,
                fill_mode: AnimationFillMode::None,
                play_state: AnimationPlayState::Running,
                timeline: AnimationTimeline::Time,
                range: AnimationRange::default(),
            }];
            return true;
        }
    }

    // View Transitions Module Level 1 & 2
    if class == "view-transition-none" {
        style.view_transition_name = None;
        return true;
    }
    if let Some(rest) = class.strip_prefix("view-transition-") {
        let name = extract_bracket_content(rest).unwrap_or(rest);
        style.view_transition_name = Some(name.to_string());
        return true;
    }

    // Scroll-Driven Animation Timelines (W3C Level 1)
    if class == "timeline-none" {
        style.animation_timeline = AnimationTimeline::Named("none".to_string());
        return true;
    }
    if class == "timeline-scroll" {
        style.animation_timeline =
            AnimationTimeline::Scroll(ScrollTimelineSource::Nearest, ScrollAxis::Block);
        return true;
    }
    if class == "timeline-scroll-root" {
        style.animation_timeline =
            AnimationTimeline::Scroll(ScrollTimelineSource::Root, ScrollAxis::Block);
        return true;
    }
    if class == "timeline-scroll-inline" {
        style.animation_timeline =
            AnimationTimeline::Scroll(ScrollTimelineSource::Nearest, ScrollAxis::Inline);
        return true;
    }
    if class == "timeline-view" {
        style.animation_timeline = AnimationTimeline::View(ScrollAxis::Block, 0.0, 0.0);
        return true;
    }
    if let Some(rest) = class.strip_prefix("timeline-") {
        let name = extract_bracket_content(rest).unwrap_or(rest);
        style.animation_timeline = crate::parser::parse_animation_timeline(name);
        return true;
    }

    // Animation Range Anchors
    if class == "range-cover" {
        style.animation_range = AnimationRange {
            name: AnimationRangeName::Cover,
            start_offset: 0.0,
            end_offset: 1.0,
        };
        return true;
    }
    if class == "range-contain" {
        style.animation_range = AnimationRange {
            name: AnimationRangeName::Contain,
            start_offset: 0.0,
            end_offset: 1.0,
        };
        return true;
    }
    if class == "range-entry" {
        style.animation_range = AnimationRange {
            name: AnimationRangeName::Entry,
            start_offset: 0.0,
            end_offset: 1.0,
        };
        return true;
    }
    if class == "range-exit" {
        style.animation_range = AnimationRange {
            name: AnimationRangeName::Exit,
            start_offset: 0.0,
            end_offset: 1.0,
        };
        return true;
    }
    if class == "range-normal" {
        style.animation_range = AnimationRange::default();
        return true;
    }
    false
}
