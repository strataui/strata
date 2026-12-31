//! Transition and animation timing, direction, fill, timeline, and spec types.

/// Stepped timing function transition position (W3C CSS Easing Functions Level 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StepPosition {
    JumpStart,
    #[default]
    JumpEnd,
    JumpNone,
    JumpBoth,
    Start,
    End,
}

/// Animation and transition timing function (easing curve).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum TransitionEasing {
    Linear,
    #[default]
    Ease,
    EaseIn,
    EaseOut,
    EaseInOut,
    StepStart,
    StepEnd,
    Steps(u32, StepPosition),
    CubicBezier(f32, f32, f32, f32),
}

impl TransitionEasing {
    /// Evaluates the easing function at normalized progression `t` in `[0.0, 1.0]`.
    pub fn evaluate(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::Ease => cubic_bezier_solve(t, 0.25, 0.1, 0.25, 1.0),
            Self::EaseIn => cubic_bezier_solve(t, 0.42, 0.0, 1.0, 1.0),
            Self::EaseOut => cubic_bezier_solve(t, 0.0, 0.0, 0.58, 1.0),
            Self::EaseInOut => cubic_bezier_solve(t, 0.42, 0.0, 0.58, 1.0),
            Self::StepStart => {
                if t > 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::StepEnd => {
                if t >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Steps(n, pos) => evaluate_steps(t, *n, *pos),
            Self::CubicBezier(x1, y1, x2, y2) => cubic_bezier_solve(t, *x1, *y1, *x2, *y2),
        }
    }

    /// Solves the easing function at normalized progression `t` in `[0.0, 1.0]`.
    #[inline(always)]
    pub fn solve(&self, t: f32) -> f32 {
        self.evaluate(t)
    }

    /// Parses a CSS timing function string into a `TransitionEasing`.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let lower = s.to_ascii_lowercase();
        match lower.as_str() {
            "linear" => return Some(Self::Linear),
            "ease" => return Some(Self::Ease),
            "ease-in" => return Some(Self::EaseIn),
            "ease-out" => return Some(Self::EaseOut),
            "ease-in-out" => return Some(Self::EaseInOut),
            "step-start" => return Some(Self::StepStart),
            "step-end" => return Some(Self::StepEnd),
            _ => {}
        }

        if lower.starts_with("cubic-bezier(") && lower.ends_with(')') {
            let inner = &s[13..s.len() - 1];
            let parts: Vec<&str> = inner.split(',').collect();
            if parts.len() == 4 {
                if let (Ok(x1), Ok(y1), Ok(x2), Ok(y2)) = (
                    parts[0].trim().parse::<f32>(),
                    parts[1].trim().parse::<f32>(),
                    parts[2].trim().parse::<f32>(),
                    parts[3].trim().parse::<f32>(),
                ) {
                    return Some(Self::CubicBezier(x1, y1, x2, y2));
                }
            }
        }

        if lower.starts_with("steps(") && lower.ends_with(')') {
            let inner = &s[6..s.len() - 1];
            let parts: Vec<&str> = inner.split(',').collect();
            if parts.len() == 1 {
                if let Ok(n) = parts[0].trim().parse::<u32>() {
                    return Some(Self::Steps(n, StepPosition::End));
                }
            } else if parts.len() == 2 {
                if let Ok(n) = parts[0].trim().parse::<u32>() {
                    let pos = match parts[1].trim().to_ascii_lowercase().as_str() {
                        "jump-start" | "start" => StepPosition::JumpStart,
                        "jump-end" | "end" => StepPosition::JumpEnd,
                        "jump-none" => StepPosition::JumpNone,
                        "jump-both" => StepPosition::JumpBoth,
                        _ => StepPosition::End,
                    };
                    return Some(Self::Steps(n, pos));
                }
            }
        }

        None
    }
}

/// Solves a cubic Bézier curve for parameter `x` using De Casteljau's algorithm and root finding.
#[inline(always)]
pub fn cubic_bezier_solve(x: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    crate::bezier::cubic_bezier_solve(x, x1, y1, x2, y2)
}

/// Evaluates stepped progress for `steps(n, position)`.
pub fn evaluate_steps(t: f32, n: u32, pos: StepPosition) -> f32 {
    let n = n.max(1) as f32;
    let t = t.clamp(0.0, 1.0);
    match pos {
        StepPosition::JumpStart | StepPosition::Start => ((t * n).floor() + 1.0) / n,
        StepPosition::JumpEnd | StepPosition::End => (t * n).floor() / n,
        StepPosition::JumpNone => {
            if n <= 1.0 {
                t
            } else {
                (t * (n - 1.0)).floor() / (n - 1.0)
            }
        }
        StepPosition::JumpBoth => ((t * (n + 1.0)).floor() + 1.0) / (n + 1.0),
    }
    .clamp(0.0, 1.0)
}

/// Identifies an individual animatable CSS property target for transitions.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum TransitionProperty {
    #[default]
    All,
    None,
    Color,
    BackgroundColor,
    Opacity,
    Transform,
    Width,
    Height,
    MinWidth,
    MaxWidth,
    MinHeight,
    MaxHeight,
    Margin,
    Padding,
    BorderColor,
    BorderWidth,
    BorderRadius,
    Flex,
    FlexGrow,
    FlexShrink,
    FlexBasis,
    Gap,
    GapRow,
    GapCol,
    BoxShadow,
    Filter,
    BackdropFilter,
    ClipPath,
    MixBlendMode,
    Isolation,
    ViewTransitionName,
    Custom(String),
}

impl TransitionProperty {
    /// Parses a property identifier string into a `TransitionProperty`.
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "all" => Self::All,
            "none" => Self::None,
            "color" => Self::Color,
            "background-color" | "background" => Self::BackgroundColor,
            "opacity" => Self::Opacity,
            "transform" => Self::Transform,
            "width" => Self::Width,
            "height" => Self::Height,
            "min-width" => Self::MinWidth,
            "max-width" => Self::MaxWidth,
            "min-height" => Self::MinHeight,
            "max-height" => Self::MaxHeight,
            "margin" => Self::Margin,
            "padding" => Self::Padding,
            "border-color" => Self::BorderColor,
            "border-width" => Self::BorderWidth,
            "border-radius" => Self::BorderRadius,
            "flex" => Self::Flex,
            "flex-grow" => Self::FlexGrow,
            "flex-shrink" => Self::FlexShrink,
            "flex-basis" => Self::FlexBasis,
            "gap" => Self::Gap,
            "row-gap" | "gap-row" => Self::GapRow,
            "column-gap" | "gap-col" => Self::GapCol,
            "box-shadow" => Self::BoxShadow,
            "filter" => Self::Filter,
            "backdrop-filter" => Self::BackdropFilter,
            "clip-path" => Self::ClipPath,
            "mix-blend-mode" => Self::MixBlendMode,
            "isolation" => Self::Isolation,
            "view-transition-name" => Self::ViewTransitionName,
            other => Self::Custom(other.to_string()),
        }
    }

    /// Evaluates if this transition property matches a specific target CSS property.
    pub fn matches(&self, target: &str) -> bool {
        match self {
            Self::All => true,
            Self::None => false,
            Self::Color => target == "color",
            Self::BackgroundColor => target == "background-color" || target == "background",
            Self::Opacity => target == "opacity",
            Self::Transform => target == "transform",
            Self::Width => target == "width",
            Self::Height => target == "height",
            Self::MinWidth => target == "min-width",
            Self::MaxWidth => target == "max-width",
            Self::MinHeight => target == "min-height",
            Self::MaxHeight => target == "max-height",
            Self::Margin => target.starts_with("margin"),
            Self::Padding => target.starts_with("padding"),
            Self::BorderColor => target.starts_with("border-color"),
            Self::BorderWidth => target.starts_with("border-width"),
            Self::BorderRadius => target.starts_with("border-radius"),
            Self::Flex => {
                target == "flex"
                    || target == "flex-grow"
                    || target == "flex-shrink"
                    || target == "flex-basis"
            }
            Self::FlexGrow => target == "flex-grow",
            Self::FlexShrink => target == "flex-shrink",
            Self::FlexBasis => target == "flex-basis",
            Self::Gap => target == "gap" || target == "row-gap" || target == "column-gap",
            Self::GapRow => target == "row-gap",
            Self::GapCol => target == "column-gap",
            Self::BoxShadow => target == "box-shadow",
            Self::Filter => target == "filter",
            Self::BackdropFilter => target == "backdrop-filter",
            Self::ClipPath => target == "clip-path",
            Self::MixBlendMode => target == "mix-blend-mode",
            Self::Isolation => target == "isolation",
            Self::ViewTransitionName => target == "view-transition-name",
            Self::Custom(c) => c.eq_ignore_ascii_case(target),
        }
    }

    /// Returns `true` when animating or transitioning this property affects box layout/reflow.
    #[inline]
    pub fn is_layout_affecting(&self) -> bool {
        matches!(
            self,
            Self::Width
                | Self::Height
                | Self::MinWidth
                | Self::MaxWidth
                | Self::MinHeight
                | Self::MaxHeight
                | Self::Margin
                | Self::Padding
                | Self::BorderWidth
                | Self::Flex
                | Self::FlexGrow
                | Self::FlexShrink
                | Self::FlexBasis
                | Self::Gap
                | Self::GapRow
                | Self::GapCol
        )
    }

    /// Returns the canonical CSS property name string.
    pub fn as_str(&self) -> &str {
        match self {
            Self::All => "all",
            Self::None => "none",
            Self::Color => "color",
            Self::BackgroundColor => "background-color",
            Self::Opacity => "opacity",
            Self::Transform => "transform",
            Self::Width => "width",
            Self::Height => "height",
            Self::MinWidth => "min-width",
            Self::MaxWidth => "max-width",
            Self::MinHeight => "min-height",
            Self::MaxHeight => "max-height",
            Self::Margin => "margin",
            Self::Padding => "padding",
            Self::BorderColor => "border-color",
            Self::BorderWidth => "border-width",
            Self::BorderRadius => "border-radius",
            Self::Flex => "flex",
            Self::FlexGrow => "flex-grow",
            Self::FlexShrink => "flex-shrink",
            Self::FlexBasis => "flex-basis",
            Self::Gap => "gap",
            Self::GapRow => "row-gap",
            Self::GapCol => "column-gap",
            Self::BoxShadow => "box-shadow",
            Self::Filter => "filter",
            Self::BackdropFilter => "backdrop-filter",
            Self::ClipPath => "clip-path",
            Self::MixBlendMode => "mix-blend-mode",
            Self::Isolation => "isolation",
            Self::ViewTransitionName => "view-transition-name",
            Self::Custom(s) => s.as_str(),
        }
    }
}

/// Transition behavior for discrete animatable properties (W3C CSS Transitions Level 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransitionBehavior {
    #[default]
    Normal,
    AllowDiscrete,
}

impl TransitionBehavior {
    /// Parses a CSS transition-behavior string.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "normal" => Some(Self::Normal),
            "allow-discrete" => Some(Self::AllowDiscrete),
            _ => None,
        }
    }
}

/// Complete transition descriptor specifying timing, delay, easing, and behavior.
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionSpec {
    pub property: TransitionProperty,
    pub duration_ms: f32,
    pub timing_function: TransitionEasing,
    pub delay_ms: f32,
    pub behavior: TransitionBehavior,
}

impl Default for TransitionSpec {
    fn default() -> Self {
        Self {
            property: TransitionProperty::All,
            duration_ms: 0.0,
            timing_function: TransitionEasing::Ease,
            delay_ms: 0.0,
            behavior: TransitionBehavior::Normal,
        }
    }
}

/// CSS animation-direction property (W3C CSS Animations Level 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnimationDirection {
    #[default]
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

impl AnimationDirection {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "normal" => Some(Self::Normal),
            "reverse" => Some(Self::Reverse),
            "alternate" => Some(Self::Alternate),
            "alternate-reverse" => Some(Self::AlternateReverse),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Reverse => "reverse",
            Self::Alternate => "alternate",
            Self::AlternateReverse => "alternate-reverse",
        }
    }
}

/// CSS animation-fill-mode property (W3C CSS Animations Level 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnimationFillMode {
    #[default]
    None,
    Forwards,
    Backwards,
    Both,
}

impl AnimationFillMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "forwards" => Some(Self::Forwards),
            "backwards" => Some(Self::Backwards),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Forwards => "forwards",
            Self::Backwards => "backwards",
            Self::Both => "both",
        }
    }
}

/// CSS animation-play-state property (W3C CSS Animations Level 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnimationPlayState {
    #[default]
    Running,
    Paused,
}

impl AnimationPlayState {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "running" => Some(Self::Running),
            "paused" => Some(Self::Paused),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Paused => "paused",
        }
    }
}

/// CSS animation-iteration-count property (W3C CSS Animations Level 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AnimationIterationCount {
    Infinite,
    Count(f32),
}

impl Default for AnimationIterationCount {
    fn default() -> Self {
        Self::Count(1.0)
    }
}

impl AnimationIterationCount {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("infinite") {
            Some(Self::Infinite)
        } else if let Ok(n) = s.parse::<f32>() {
            if n >= 0.0 {
                Some(Self::Count(n))
            } else {
                None
            }
        } else {
            None
        }
    }
}

/// Target scroll axis for scroll-driven animations (W3C CSS Scroll-Driven Animations Level 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollAxis {
    #[default]
    Block,
    Inline,
    Vertical,
    Horizontal,
}

/// Target scroller source container for `scroll()` functional timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollTimelineSource {
    #[default]
    Nearest,
    Root,
    SelfNode,
}

/// CSS animation timeline descriptor per W3C Scroll-Driven Animations Level 1.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum AnimationTimeline {
    /// Traditional wall-clock time timeline.
    #[default]
    Time,
    /// Container scroll-driven timeline with source scroller and axis.
    Scroll(ScrollTimelineSource, ScrollAxis),
    /// Element visibility in scrollport view timeline with axis and start/end insets.
    View(ScrollAxis, f32, f32),
    /// Named timeline referencing a @scroll-timeline or scroll-timeline-name.
    Named(String),
}

/// Named range anchor for scroll-driven animations per W3C specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnimationRangeName {
    #[default]
    Normal,
    Cover,
    Contain,
    Entry,
    Exit,
}

/// Start and end range boundaries for scroll-driven animations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimationRange {
    pub name: AnimationRangeName,
    pub start_offset: f32,
    pub end_offset: f32,
}

impl Default for AnimationRange {
    fn default() -> Self {
        Self {
            name: AnimationRangeName::Normal,
            start_offset: 0.0,
            end_offset: 1.0,
        }
    }
}

/// Complete CSS animation descriptor specifying name, timing, delay, iterations, direction, fill mode, timeline, and range.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationSpec {
    pub name: String,
    pub duration_ms: f32,
    pub timing_function: TransitionEasing,
    pub delay_ms: f32,
    pub iteration_count: AnimationIterationCount,
    pub direction: AnimationDirection,
    pub fill_mode: AnimationFillMode,
    pub play_state: AnimationPlayState,
    pub timeline: AnimationTimeline,
    pub range: AnimationRange,
}

impl Default for AnimationSpec {
    fn default() -> Self {
        Self {
            name: String::new(),
            duration_ms: 0.0,
            timing_function: TransitionEasing::Ease,
            delay_ms: 0.0,
            iteration_count: AnimationIterationCount::Count(1.0),
            direction: AnimationDirection::Normal,
            fill_mode: AnimationFillMode::None,
            play_state: AnimationPlayState::Running,
            timeline: AnimationTimeline::Time,
            range: AnimationRange::default(),
        }
    }
}
