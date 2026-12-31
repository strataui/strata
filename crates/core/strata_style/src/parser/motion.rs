//! CSS transitions, animations, timelines, ranges, and view-transition-name parsing.

use crate::types::{
    AnimationDirection, AnimationFillMode, AnimationIterationCount, AnimationPlayState,
    AnimationRange, AnimationRangeName, AnimationSpec, AnimationTimeline, ScrollAxis,
    ScrollTimelineSource, TransitionBehavior, TransitionEasing, TransitionProperty, TransitionSpec,
};

use super::values::{parse_time_ms, split_comma_separated};

/// Splits a single transition specification by whitespace, respecting parentheses.
fn split_transition_tokens(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut depth: usize = 0;

    for c in s.chars() {
        if c == '(' {
            depth += 1;
            current.push(c);
        } else if c == ')' {
            depth = depth.saturating_sub(1);
            current.push(c);
        } else if c.is_whitespace() && depth == 0 {
            if !current.is_empty() {
                tokens.push(current);
                current = String::new();
            }
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Parses a single CSS transition definition (e.g. `opacity 200ms ease-in-out 50ms allow-discrete`).
pub fn parse_single_transition(item: &str) -> Option<TransitionSpec> {
    let tokens = split_transition_tokens(item);
    if tokens.is_empty() {
        return None;
    }

    let mut property: Option<TransitionProperty> = None;
    let mut duration_ms: Option<f32> = None;
    let mut timing_function: Option<TransitionEasing> = None;
    let mut delay_ms: Option<f32> = None;
    let mut behavior: Option<TransitionBehavior> = None;

    for tok in tokens {
        let lower = tok.to_ascii_lowercase();

        // 1. Behavior: normal | allow-discrete
        if lower == "allow-discrete" {
            behavior = Some(TransitionBehavior::AllowDiscrete);
            continue;
        } else if lower == "normal" && behavior.is_none() {
            behavior = Some(TransitionBehavior::Normal);
            continue;
        }

        // 2. Timing function
        if let Some(easing) = TransitionEasing::parse(&tok) {
            if timing_function.is_none() {
                timing_function = Some(easing);
                continue;
            }
        }

        // 3. Time (duration or delay)
        if let Some(t) = parse_time_ms(&tok) {
            if duration_ms.is_none() {
                duration_ms = Some(t);
            } else if delay_ms.is_none() {
                delay_ms = Some(t);
            }
            continue;
        }

        // 4. Property
        if property.is_none() {
            property = Some(TransitionProperty::parse(&tok));
        }
    }

    Some(TransitionSpec {
        property: property.unwrap_or(TransitionProperty::All),
        duration_ms: duration_ms.unwrap_or(0.0),
        timing_function: timing_function.unwrap_or(TransitionEasing::Ease),
        delay_ms: delay_ms.unwrap_or(0.0),
        behavior: behavior.unwrap_or(TransitionBehavior::Normal),
    })
}

/// Parses a comma-separated `transition` shorthand property string into a list of `TransitionSpec`s.
pub fn parse_transitions(val: &str) -> Vec<TransitionSpec> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| parse_single_transition(&s))
        .collect()
}

/// Parses a comma-separated `transition-property` list.
pub fn parse_transition_properties(val: &str) -> Vec<TransitionProperty> {
    split_comma_separated(val)
        .into_iter()
        .map(|s| TransitionProperty::parse(&s))
        .collect()
}

/// Parses a comma-separated `transition-duration` list in milliseconds.
pub fn parse_transition_durations(val: &str) -> Vec<f32> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| parse_time_ms(&s))
        .collect()
}

/// Parses a comma-separated `transition-timing-function` list.
pub fn parse_transition_timing_functions(val: &str) -> Vec<TransitionEasing> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| TransitionEasing::parse(&s))
        .collect()
}

/// Parses a comma-separated `transition-delay` list in milliseconds.
pub fn parse_transition_delays(val: &str) -> Vec<f32> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| parse_time_ms(&s))
        .collect()
}

/// Parses a comma-separated `transition-behavior` list.
pub fn parse_transition_behaviors(val: &str) -> Vec<TransitionBehavior> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| TransitionBehavior::parse(&s))
        .collect()
}

/// Parses a single CSS animation definition (e.g. `spin 1s linear infinite`, `ping 1s cubic-bezier(0, 0, 0.2, 1) infinite`).
pub fn parse_single_animation(item: &str) -> Option<AnimationSpec> {
    let tokens = split_transition_tokens(item);
    if tokens.is_empty() {
        return None;
    }

    let mut name: Option<String> = None;
    let mut duration_ms: Option<f32> = None;
    let mut timing_function: Option<TransitionEasing> = None;
    let mut delay_ms: Option<f32> = None;
    let mut iteration_count: Option<AnimationIterationCount> = None;
    let mut direction: Option<AnimationDirection> = None;
    let mut fill_mode: Option<AnimationFillMode> = None;
    let mut play_state: Option<AnimationPlayState> = None;

    for tok in tokens {
        let lower = tok.to_ascii_lowercase();

        // 1. Play state: running | paused
        if let Some(ps) = AnimationPlayState::parse(&tok) {
            if play_state.is_none() {
                play_state = Some(ps);
                continue;
            }
        }

        // 2. Direction: normal | reverse | alternate | alternate-reverse
        if let Some(dir) = AnimationDirection::parse(&tok) {
            if direction.is_none() {
                direction = Some(dir);
                continue;
            }
        }

        // 3. Fill mode: forwards | backwards | both
        if (lower == "forwards" || lower == "backwards" || lower == "both") && fill_mode.is_none() {
            fill_mode = Some(AnimationFillMode::parse(&tok).unwrap());
            continue;
        }

        // 4. Timing function
        if let Some(easing) = TransitionEasing::parse(&tok) {
            if timing_function.is_none() {
                timing_function = Some(easing);
                continue;
            }
        }

        // 5. Time (duration or delay)
        if let Some(t) = parse_time_ms(&tok) {
            if duration_ms.is_none() {
                duration_ms = Some(t);
            } else if delay_ms.is_none() {
                delay_ms = Some(t);
            }
            continue;
        }

        // 6. Iteration count: infinite or number
        if lower == "infinite" {
            if iteration_count.is_none() {
                iteration_count = Some(AnimationIterationCount::Infinite);
                continue;
            }
        } else if let Ok(n) = tok.parse::<f32>() {
            if iteration_count.is_none() && n >= 0.0 {
                iteration_count = Some(AnimationIterationCount::Count(n));
                continue;
            }
        }

        // 7. Keyword 'none' can denote fill-mode none or animation-name none
        if lower == "none" {
            if fill_mode.is_none() {
                fill_mode = Some(AnimationFillMode::None);
            } else if name.is_none() {
                name = Some("none".to_string());
            }
            continue;
        }

        // 8. Otherwise, it is the animation name
        if name.is_none() {
            name = Some(tok.to_string());
        }
    }

    let anim_name = name.unwrap_or_default();
    if anim_name.is_empty() && duration_ms.is_none() {
        return None;
    }

    Some(AnimationSpec {
        name: anim_name,
        duration_ms: duration_ms.unwrap_or(0.0),
        timing_function: timing_function.unwrap_or(TransitionEasing::Ease),
        delay_ms: delay_ms.unwrap_or(0.0),
        iteration_count: iteration_count.unwrap_or(AnimationIterationCount::Count(1.0)),
        direction: direction.unwrap_or(AnimationDirection::Normal),
        fill_mode: fill_mode.unwrap_or(AnimationFillMode::None),
        play_state: play_state.unwrap_or(AnimationPlayState::Running),
        timeline: AnimationTimeline::Time,
        range: AnimationRange::default(),
    })
}

/// Parses a comma-separated `animation` shorthand property string into a list of `AnimationSpec`s.
pub fn parse_animations(val: &str) -> Vec<AnimationSpec> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| parse_single_animation(&s))
        .collect()
}

/// Parses a comma-separated `animation-name` list.
pub fn parse_animation_names(val: &str) -> Vec<String> {
    split_comma_separated(val)
        .into_iter()
        .map(|s| s.trim().to_string())
        .collect()
}

/// Parses a comma-separated `animation-duration` list in milliseconds.
pub fn parse_animation_durations(val: &str) -> Vec<f32> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| parse_time_ms(&s))
        .collect()
}

/// Parses a comma-separated `animation-timing-function` list.
pub fn parse_animation_timing_functions(val: &str) -> Vec<TransitionEasing> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| TransitionEasing::parse(&s))
        .collect()
}

/// Parses a comma-separated `animation-delay` list in milliseconds.
pub fn parse_animation_delays(val: &str) -> Vec<f32> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| parse_time_ms(&s))
        .collect()
}

/// Parses a comma-separated `animation-iteration-count` list.
pub fn parse_animation_iteration_counts(val: &str) -> Vec<AnimationIterationCount> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| AnimationIterationCount::parse(&s))
        .collect()
}

/// Parses a comma-separated `animation-direction` list.
pub fn parse_animation_directions(val: &str) -> Vec<AnimationDirection> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| AnimationDirection::parse(&s))
        .collect()
}

/// Parses a comma-separated `animation-fill-mode` list.
pub fn parse_animation_fill_modes(val: &str) -> Vec<AnimationFillMode> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| AnimationFillMode::parse(&s))
        .collect()
}

/// Parses a comma-separated `animation-play-state` list.
pub fn parse_animation_play_states(val: &str) -> Vec<AnimationPlayState> {
    split_comma_separated(val)
        .into_iter()
        .filter_map(|s| AnimationPlayState::parse(&s))
        .collect()
}

/// Parses a CSS `animation-timeline` property value per W3C Scroll-Driven Animations Level 1.
pub fn parse_animation_timeline(val: &str) -> AnimationTimeline {
    let trimmed = val.trim();
    if trimmed.eq_ignore_ascii_case("auto") {
        return AnimationTimeline::Time;
    }
    if trimmed.eq_ignore_ascii_case("none") {
        return AnimationTimeline::Named("none".to_string());
    }

    if let Some(args) = trimmed
        .strip_prefix("scroll(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let args = args.trim();
        let mut source = ScrollTimelineSource::Nearest;
        let mut axis = ScrollAxis::Block;

        for part in args.split_whitespace() {
            match part.to_ascii_lowercase().as_str() {
                "nearest" => source = ScrollTimelineSource::Nearest,
                "root" => source = ScrollTimelineSource::Root,
                "self" => source = ScrollTimelineSource::SelfNode,
                "block" | "y" => axis = ScrollAxis::Block,
                "inline" | "x" => axis = ScrollAxis::Inline,
                "vertical" => axis = ScrollAxis::Vertical,
                "horizontal" => axis = ScrollAxis::Horizontal,
                _ => {}
            }
        }
        return AnimationTimeline::Scroll(source, axis);
    }

    if let Some(args) = trimmed
        .strip_prefix("view(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let args = args.trim();
        let mut axis = ScrollAxis::Block;
        let mut inset_start = 0.0;
        let mut inset_end = 0.0;

        for part in args.split_whitespace() {
            match part.to_ascii_lowercase().as_str() {
                "block" | "y" => axis = ScrollAxis::Block,
                "inline" | "x" => axis = ScrollAxis::Inline,
                "vertical" => axis = ScrollAxis::Vertical,
                "horizontal" => axis = ScrollAxis::Horizontal,
                other => {
                    if let Ok(px) = other.trim_end_matches("px").parse::<f32>() {
                        if inset_start == 0.0 {
                            inset_start = px;
                            inset_end = px;
                        } else {
                            inset_end = px;
                        }
                    } else if let Ok(pct) = other.trim_end_matches('%').parse::<f32>() {
                        if inset_start == 0.0 {
                            inset_start = pct / 100.0;
                            inset_end = pct / 100.0;
                        } else {
                            inset_end = pct / 100.0;
                        }
                    }
                }
            }
        }
        return AnimationTimeline::View(axis, inset_start, inset_end);
    }

    AnimationTimeline::Named(trimmed.to_string())
}

/// Parses a CSS `animation-range` property value per W3C Scroll-Driven Animations.
pub fn parse_animation_range(val: &str) -> AnimationRange {
    let trimmed = val.trim();
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.is_empty() {
        return AnimationRange::default();
    }

    let parse_name = |s: &str| match s.to_ascii_lowercase().as_str() {
        "normal" => AnimationRangeName::Normal,
        "cover" => AnimationRangeName::Cover,
        "contain" => AnimationRangeName::Contain,
        "entry" => AnimationRangeName::Entry,
        "exit" => AnimationRangeName::Exit,
        _ => AnimationRangeName::Normal,
    };

    let parse_offset = |s: &str| -> Option<f32> {
        if let Some(pct) = s.strip_suffix('%') {
            pct.parse::<f32>().map(|p| p / 100.0).ok()
        } else {
            s.parse::<f32>().ok()
        }
    };

    let name = parse_name(parts[0]);
    let mut start_offset = 0.0;
    let mut end_offset = 1.0;

    if parts.len() == 2 {
        if let Some(off) = parse_offset(parts[1]) {
            start_offset = off;
            end_offset = 1.0;
        }
    } else if parts.len() >= 3 {
        if let Some(s) = parse_offset(parts[1]) {
            start_offset = s;
        }
        if let Some(e) = parse_offset(parts[2]) {
            end_offset = e;
        }
    }

    AnimationRange {
        name,
        start_offset,
        end_offset,
    }
}

/// Parses a CSS `view-transition-name` property value per W3C View Transitions Module.
pub fn parse_view_transition_name(val: &str) -> Option<String> {
    let trimmed = val.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(trimmed.to_string())
    }
}
