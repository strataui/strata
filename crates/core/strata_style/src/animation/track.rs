//! Compiled keyframe stops, track sampling, declaration conversion, and interpolation.

use std::collections::HashMap;

use crate::parser::{
    parse_angle_rad, parse_color, parse_dimension, parse_edge_insets_px, parse_transform_list,
    Declaration, KeyframeRule,
};
use crate::transition::{
    extract_animatable_value, interpolate_border_radius, interpolate_box_shadow,
    interpolate_color, interpolate_dimension, interpolate_edge_insets, interpolate_transform_ops,
    AnimatableValue,
};
use crate::types::{ComputedStyle, Dimension, TransformOp, TransitionEasing, TransitionProperty};

/// A compiled stop in a keyframe animation timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledKeyframeStop {
    /// Normalized timeline offset in [0.0, 1.0].
    pub offset: f32,
    /// Property values specified at this keyframe.
    pub properties: HashMap<TransitionProperty, AnimatableValue>,
    /// Optional segment easing starting from this keyframe.
    pub timing_function: Option<TransitionEasing>,
}

/// A compiled timeline track representing a named CSS `@keyframes` animation.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeTrack {
    pub name: String,
    pub stops: Vec<CompiledKeyframeStop>,
}

impl KeyframeTrack {
    /// Constructs a compiled `KeyframeTrack` from a parsed `KeyframeRule`.
    pub fn from_rule(rule: &KeyframeRule) -> Self {
        let mut stops = Vec::with_capacity(rule.stops.len());

        for stop_rule in &rule.stops {
            let mut props = HashMap::new();
            for decl in &stop_rule.declarations {
                if let Some((prop, val)) = declaration_to_animatable(decl) {
                    props.insert(prop, val);
                }
            }
            stops.push(CompiledKeyframeStop {
                offset: stop_rule.offset,
                properties: props,
                timing_function: stop_rule.timing_function,
            });
        }

        stops.sort_by(|a, b| {
            a.offset
                .partial_cmp(&b.offset)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        Self {
            name: rule.name.clone(),
            stops,
        }
    }

    /// Evaluates and samples animated property values at progress fraction `progress` in [0.0, 1.0].
    pub fn sample(
        &self,
        progress: f32,
        base_style: &ComputedStyle,
    ) -> HashMap<TransitionProperty, AnimatableValue> {
        let mut result = HashMap::new();
        if self.stops.is_empty() {
            return result;
        }

        let p = progress.clamp(0.0, 1.0);
        let first = &self.stops[0];
        let last = &self.stops[self.stops.len() - 1];

        if p <= first.offset {
            return first.properties.clone();
        }
        if p >= last.offset {
            return last.properties.clone();
        }

        let mut k1 = first;
        let mut k2 = last;

        for i in 0..self.stops.len() - 1 {
            if self.stops[i].offset <= p && p <= self.stops[i + 1].offset {
                k1 = &self.stops[i];
                k2 = &self.stops[i + 1];
                break;
            }
        }

        let span = k2.offset - k1.offset;
        let mut alpha = if span > 0.0 {
            (p - k1.offset) / span
        } else {
            0.0
        };

        // Apply segment timing function if specified on the starting keyframe
        if let Some(easing) = k1.timing_function {
            alpha = easing.solve(alpha);
        }

        // Collect all distinct property keys present across k1, k2, or the base style
        let mut all_keys = std::collections::HashSet::new();
        for k in k1.properties.keys() {
            all_keys.insert(k.clone());
        }
        for k in k2.properties.keys() {
            all_keys.insert(k.clone());
        }

        for key in all_keys {
            let v1 = k1
                .properties
                .get(&key)
                .cloned()
                .or_else(|| extract_animatable_value(base_style, &key));
            let v2 = k2
                .properties
                .get(&key)
                .cloned()
                .or_else(|| extract_animatable_value(base_style, &key));

            if let (Some(val1), Some(val2)) = (v1, v2) {
                let interpolated = interpolate_animatable_value(&val1, &val2, alpha);
                result.insert(key, interpolated);
            }
        }

        result
    }
}

/// Converts a single CSS `Declaration` into an animatable property and value pair.
fn declaration_to_animatable(decl: &Declaration) -> Option<(TransitionProperty, AnimatableValue)> {
    let prop_name = decl.property.as_str();
    let val_str = decl.value.as_str();

    match prop_name {
        "opacity" => {
            let n = val_str.parse::<f32>().ok()?;
            Some((TransitionProperty::Opacity, AnimatableValue::Number(n)))
        }
        "transform" => {
            let ops = parse_transform_list(val_str);
            Some((
                TransitionProperty::Transform,
                AnimatableValue::Transform(ops),
            ))
        }
        "rotate" => {
            let rad = parse_angle_rad(val_str)?;
            Some((
                TransitionProperty::Transform,
                AnimatableValue::Transform(vec![TransformOp::Rotate(rad)]),
            ))
        }
        "scale" => {
            let parts: Vec<&str> = val_str.split_whitespace().collect();
            let first = parts.first().and_then(|s| s.parse::<f32>().ok())?;
            let second = parts
                .get(1)
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(first);
            Some((
                TransitionProperty::Transform,
                AnimatableValue::Transform(vec![TransformOp::Scale(first, second)]),
            ))
        }
        "translate" => {
            let parts: Vec<&str> = val_str.split_whitespace().collect();
            let dx = parts.first().and_then(|s| parse_dimension(s))?;
            let dy = parts
                .get(1)
                .and_then(|s| parse_dimension(s))
                .unwrap_or(Dimension::Px(0.0));
            Some((
                TransitionProperty::Transform,
                AnimatableValue::Transform(vec![TransformOp::Translate(dx, dy)]),
            ))
        }
        "width" => {
            let d = parse_dimension(val_str)?;
            Some((TransitionProperty::Width, AnimatableValue::Dimension(d)))
        }
        "height" => {
            let d = parse_dimension(val_str)?;
            Some((TransitionProperty::Height, AnimatableValue::Dimension(d)))
        }
        "color" => {
            let c = parse_color(val_str)?;
            Some((TransitionProperty::Color, AnimatableValue::Color(c)))
        }
        "background-color" | "background" => {
            let c = parse_color(val_str)?;
            Some((
                TransitionProperty::BackgroundColor,
                AnimatableValue::Color(c),
            ))
        }
        "border-color" => {
            let c = parse_color(val_str)?;
            Some((TransitionProperty::BorderColor, AnimatableValue::Color(c)))
        }
        "border-radius" => {
            let insets = parse_edge_insets_px(val_str)?;
            let br = crate::types::BorderRadius::new(
                insets.top,
                insets.right,
                insets.bottom,
                insets.left,
            );
            Some((
                TransitionProperty::BorderRadius,
                AnimatableValue::BorderRadius(br),
            ))
        }
        "margin" => {
            let m = parse_edge_insets_px(val_str)?;
            Some((TransitionProperty::Margin, AnimatableValue::EdgeInsets(m)))
        }
        "padding" => {
            let p = parse_edge_insets_px(val_str)?;
            Some((TransitionProperty::Padding, AnimatableValue::EdgeInsets(p)))
        }
        "clip-path" => {
            let cp = crate::parser::parse_clip_path(val_str)?;
            Some((TransitionProperty::ClipPath, AnimatableValue::ClipPath(cp)))
        }
        _ => None,
    }
}

/// Interpolates two `AnimatableValue` variants given normalized progress in [0.0, 1.0].
pub fn interpolate_animatable_value(
    v1: &AnimatableValue,
    v2: &AnimatableValue,
    progress: f32,
) -> AnimatableValue {
    match (v1, v2) {
        (AnimatableValue::Number(a), AnimatableValue::Number(b)) => {
            AnimatableValue::Number(a + (b - a) * progress)
        }
        (AnimatableValue::Color(c1), AnimatableValue::Color(c2)) => {
            AnimatableValue::Color(interpolate_color(*c1, *c2, progress))
        }
        (AnimatableValue::Dimension(d1), AnimatableValue::Dimension(d2)) => {
            AnimatableValue::Dimension(interpolate_dimension(d1, d2, progress))
        }
        (AnimatableValue::EdgeInsets(e1), AnimatableValue::EdgeInsets(e2)) => {
            AnimatableValue::EdgeInsets(interpolate_edge_insets(e1, e2, progress))
        }
        (AnimatableValue::BorderRadius(r1), AnimatableValue::BorderRadius(r2)) => {
            AnimatableValue::BorderRadius(interpolate_border_radius(r1, r2, progress))
        }
        (AnimatableValue::BoxShadow(s1), AnimatableValue::BoxShadow(s2)) => {
            AnimatableValue::BoxShadow(interpolate_box_shadow(s1, s2, progress))
        }
        (AnimatableValue::Transform(t1), AnimatableValue::Transform(t2)) => {
            AnimatableValue::Transform(interpolate_transform_ops(t1, t2, progress))
        }
        (AnimatableValue::ClipPath(c1), AnimatableValue::ClipPath(c2)) => {
            AnimatableValue::ClipPath(crate::effects::interpolate_clip_path(c1, c2, progress))
        }
        _ => v2.clone(),
    }
}
