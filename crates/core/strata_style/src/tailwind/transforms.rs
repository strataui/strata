//! Tailwind 2D and 3D transform and transform-origin utilities.

use crate::types::{ComputedStyle, Dimension, TransformOp, TransformOrigin};

use super::tokens::extract_bracket_content;
use super::values::{resolve_sizing_dimension, resolve_spacing};

pub(super) fn apply_transform_utility(style: &mut ComputedStyle, class: &str) -> bool {
    // 2D & 3D Transforms (Tailwind v3/v4)
    if let Some(rest) = class.strip_prefix("scale-") {
        let factor = match rest {
            "0" => Some(0.0),
            "50" => Some(0.5),
            "75" => Some(0.75),
            "90" => Some(0.9),
            "95" => Some(0.95),
            "100" => Some(1.0),
            "105" => Some(1.05),
            "110" => Some(1.10),
            "125" => Some(1.25),
            "150" => Some(1.5),
            custom => {
                let inner = extract_bracket_content(custom).unwrap_or(custom);
                if let Some(pct) = inner.strip_suffix('%') {
                    pct.parse::<f32>()
                        .map(|p| p / 100.0)
                        .ok()
                        .filter(|f| f.is_finite())
                } else {
                    inner.parse::<f32>().ok().filter(|f| f.is_finite())
                }
            }
        };
        if let Some(f) = factor {
            style
                .transform
                .retain(|op| !matches!(op, TransformOp::Scale(_, _)));
            style.transform.push(TransformOp::Scale(f, f));
            return true;
        }
    }

    if let Some(rest) = class.strip_prefix("rotate-") {
        let angle_rad = match rest {
            "0" => Some(0.0),
            "1" => Some(1.0f32.to_radians()),
            "2" => Some(2.0f32.to_radians()),
            "3" => Some(3.0f32.to_radians()),
            "6" => Some(6.0f32.to_radians()),
            "12" => Some(12.0f32.to_radians()),
            "45" => Some(45.0f32.to_radians()),
            "90" => Some(90.0f32.to_radians()),
            "180" => Some(180.0f32.to_radians()),
            custom => {
                let inner = extract_bracket_content(custom).unwrap_or(custom);
                crate::parser::parse_angle_rad(inner).filter(|f| f.is_finite())
            }
        };
        if let Some(rad) = angle_rad {
            style
                .transform
                .retain(|op| !matches!(op, TransformOp::Rotate(_)));
            style.transform.push(TransformOp::Rotate(rad));
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-rotate-") {
        let angle_rad = match rest {
            "1" => Some(-1.0f32.to_radians()),
            "2" => Some(-2.0f32.to_radians()),
            "3" => Some(-3.0f32.to_radians()),
            "6" => Some(-6.0f32.to_radians()),
            "12" => Some(-12.0f32.to_radians()),
            "45" => Some(-45.0f32.to_radians()),
            "90" => Some(-90.0f32.to_radians()),
            "180" => Some(-180.0f32.to_radians()),
            custom => {
                let inner = extract_bracket_content(custom).unwrap_or(custom);
                crate::parser::parse_angle_rad(inner)
                    .filter(|f| f.is_finite())
                    .map(|r| -r)
            }
        };
        if let Some(rad) = angle_rad {
            style
                .transform
                .retain(|op| !matches!(op, TransformOp::Rotate(_)));
            style.transform.push(TransformOp::Rotate(rad));
            return true;
        }
    }

    if let Some(rest) = class.strip_prefix("translate-x-") {
        let dim = match rest {
            "full" => Some(Dimension::Percent(100.0)),
            "1/2" => Some(Dimension::Percent(50.0)),
            "1/3" => Some(Dimension::Percent(33.333)),
            "2/3" => Some(Dimension::Percent(66.666)),
            "1/4" => Some(Dimension::Percent(25.0)),
            "3/4" => Some(Dimension::Percent(75.0)),
            other => resolve_sizing_dimension(other),
        };
        if let Some(d) = dim {
            style
                .transform
                .push(TransformOp::Translate(d, Dimension::Px(0.0)));
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-translate-x-") {
        let dim = match rest {
            "full" => Some(Dimension::Percent(-100.0)),
            "1/2" => Some(Dimension::Percent(-50.0)),
            "1/3" => Some(Dimension::Percent(-33.333)),
            "2/3" => Some(Dimension::Percent(-66.666)),
            "1/4" => Some(Dimension::Percent(-25.0)),
            "3/4" => Some(Dimension::Percent(-75.0)),
            other => resolve_spacing(other).map(|px| Dimension::Px(-px)),
        };
        if let Some(d) = dim {
            style
                .transform
                .push(TransformOp::Translate(d, Dimension::Px(0.0)));
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("translate-y-") {
        let dim = match rest {
            "full" => Some(Dimension::Percent(100.0)),
            "1/2" => Some(Dimension::Percent(50.0)),
            "1/3" => Some(Dimension::Percent(33.333)),
            "2/3" => Some(Dimension::Percent(66.666)),
            "1/4" => Some(Dimension::Percent(25.0)),
            "3/4" => Some(Dimension::Percent(75.0)),
            other => resolve_sizing_dimension(other),
        };
        if let Some(d) = dim {
            style
                .transform
                .push(TransformOp::Translate(Dimension::Px(0.0), d));
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-translate-y-") {
        let dim = match rest {
            "full" => Some(Dimension::Percent(-100.0)),
            "1/2" => Some(Dimension::Percent(-50.0)),
            "1/3" => Some(Dimension::Percent(-33.333)),
            "2/3" => Some(Dimension::Percent(-66.666)),
            "1/4" => Some(Dimension::Percent(-25.0)),
            "3/4" => Some(Dimension::Percent(-75.0)),
            other => resolve_spacing(other).map(|px| Dimension::Px(-px)),
        };
        if let Some(d) = dim {
            style
                .transform
                .push(TransformOp::Translate(Dimension::Px(0.0), d));
            return true;
        }
    }

    if let Some(rest) = class.strip_prefix("origin-") {
        let origin = match rest {
            "center" => Some(TransformOrigin {
                x: Dimension::Percent(50.0),
                y: Dimension::Percent(50.0),
                z: 0.0,
            }),
            "top" => Some(TransformOrigin {
                x: Dimension::Percent(50.0),
                y: Dimension::Percent(0.0),
                z: 0.0,
            }),
            "top-right" => Some(TransformOrigin {
                x: Dimension::Percent(100.0),
                y: Dimension::Percent(0.0),
                z: 0.0,
            }),
            "right" => Some(TransformOrigin {
                x: Dimension::Percent(100.0),
                y: Dimension::Percent(50.0),
                z: 0.0,
            }),
            "bottom-right" => Some(TransformOrigin {
                x: Dimension::Percent(100.0),
                y: Dimension::Percent(100.0),
                z: 0.0,
            }),
            "bottom" => Some(TransformOrigin {
                x: Dimension::Percent(50.0),
                y: Dimension::Percent(100.0),
                z: 0.0,
            }),
            "bottom-left" => Some(TransformOrigin {
                x: Dimension::Percent(0.0),
                y: Dimension::Percent(100.0),
                z: 0.0,
            }),
            "left" => Some(TransformOrigin {
                x: Dimension::Percent(0.0),
                y: Dimension::Percent(50.0),
                z: 0.0,
            }),
            "top-left" => Some(TransformOrigin {
                x: Dimension::Percent(0.0),
                y: Dimension::Percent(0.0),
                z: 0.0,
            }),
            _ => None,
        };
        if let Some(o) = origin {
            style.transform_origin = o;
            return true;
        }
    }
    false
}
