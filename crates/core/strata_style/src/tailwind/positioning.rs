//! Tailwind position, overflow, scrollbar-gutter, z-index, and inset utilities.

use strata_primitives::geom::EdgeInsets;

use crate::types::{ComputedStyle, Dimension, Overflow, Position, ScrollbarGutter};

use super::tokens::extract_bracket_content;
use super::values::{resolve_sizing_dimension, resolve_spacing};

pub(super) fn apply_positioning_utility(style: &mut ComputedStyle, class: &str) -> bool {
    // 10. Positioning & Insets
    match class {
        "static" => {
            style.position = Position::Static;
            return true;
        }
        "relative" => {
            style.position = Position::Relative;
            return true;
        }
        "absolute" => {
            style.position = Position::Absolute;
            return true;
        }
        "fixed" => {
            style.position = Position::Fixed;
            return true;
        }
        "sticky" => {
            style.position = Position::Sticky;
            return true;
        }
        "inset-0" => {
            style.insets = EdgeInsets::all(Dimension::Px(0.0));
            return true;
        }
        "inset-auto" => {
            style.insets = EdgeInsets::all(Dimension::Auto);
            return true;
        }
        "inset-x-auto" => {
            style.insets.left = Dimension::Auto;
            style.insets.right = Dimension::Auto;
            return true;
        }
        "inset-y-auto" => {
            style.insets.top = Dimension::Auto;
            style.insets.bottom = Dimension::Auto;
            return true;
        }
        "top-auto" => {
            style.insets.top = Dimension::Auto;
            return true;
        }
        "bottom-auto" => {
            style.insets.bottom = Dimension::Auto;
            return true;
        }
        "left-auto" => {
            style.insets.left = Dimension::Auto;
            return true;
        }
        "right-auto" => {
            style.insets.right = Dimension::Auto;
            return true;
        }
        "overflow-hidden" => {
            style.overflow_x = Overflow::Hidden;
            style.overflow_y = Overflow::Hidden;
            return true;
        }
        "overflow-auto" => {
            style.overflow_x = Overflow::Auto;
            style.overflow_y = Overflow::Auto;
            return true;
        }
        "overflow-scroll" => {
            style.overflow_x = Overflow::Scroll;
            style.overflow_y = Overflow::Scroll;
            return true;
        }
        "overflow-visible" => {
            style.overflow_x = Overflow::Visible;
            style.overflow_y = Overflow::Visible;
            return true;
        }
        "overflow-x-auto" => {
            style.overflow_x = Overflow::Auto;
            return true;
        }
        "overflow-y-auto" => {
            style.overflow_y = Overflow::Auto;
            return true;
        }
        "overflow-x-hidden" => {
            style.overflow_x = Overflow::Hidden;
            return true;
        }
        "overflow-y-hidden" => {
            style.overflow_y = Overflow::Hidden;
            return true;
        }
        "overflow-x-scroll" => {
            style.overflow_x = Overflow::Scroll;
            return true;
        }
        "overflow-y-scroll" => {
            style.overflow_y = Overflow::Scroll;
            return true;
        }
        "overflow-x-visible" => {
            style.overflow_x = Overflow::Visible;
            return true;
        }
        "overflow-y-visible" => {
            style.overflow_y = Overflow::Visible;
            return true;
        }
        "scrollbar-gutter-auto" => {
            style.scrollbar_gutter = ScrollbarGutter::Auto;
            return true;
        }
        "scrollbar-gutter-stable" => {
            style.scrollbar_gutter = ScrollbarGutter::Stable;
            return true;
        }
        "scrollbar-gutter-both" | "scrollbar-gutter-stable-both" => {
            style.scrollbar_gutter = ScrollbarGutter::StableBothEdges;
            return true;
        }
        _ => {}
    }
    if let Some(rest) = class.strip_prefix("z-") {
        if rest == "auto" {
            style.z_index = None;
            return true;
        }
        let num_str = extract_bracket_content(rest).unwrap_or(rest);
        if let Ok(z) = num_str.parse::<i32>() {
            style.z_index = Some(z);
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-z-") {
        let num_str = extract_bracket_content(rest).unwrap_or(rest);
        if let Ok(z) = num_str.parse::<i32>() {
            style.z_index = Some(-z);
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("inset-x-") {
        if let Some(px) = resolve_spacing(rest) {
            style.insets.left = Dimension::Px(px);
            style.insets.right = Dimension::Px(px);
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-inset-x-") {
        if let Some(px) = resolve_spacing(rest) {
            style.insets.left = Dimension::Px(-px);
            style.insets.right = Dimension::Px(-px);
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("inset-x-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.insets.left = dim;
            style.insets.right = dim;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-inset-x-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            let neg = match dim {
                Dimension::Px(px) => Dimension::Px(-px),
                Dimension::Percent(pct) => Dimension::Percent(-pct),
                other => other,
            };
            style.insets.left = neg;
            style.insets.right = neg;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("inset-y-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.insets.top = dim;
            style.insets.bottom = dim;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-inset-y-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            let neg = match dim {
                Dimension::Px(px) => Dimension::Px(-px),
                Dimension::Percent(pct) => Dimension::Percent(-pct),
                other => other,
            };
            style.insets.top = neg;
            style.insets.bottom = neg;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("inset-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.insets = EdgeInsets::all(dim);
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-inset-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            let neg = match dim {
                Dimension::Px(px) => Dimension::Px(-px),
                Dimension::Percent(pct) => Dimension::Percent(-pct),
                other => other,
            };
            style.insets = EdgeInsets::all(neg);
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("top-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.insets.top = dim;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-top-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            let neg = match dim {
                Dimension::Px(px) => Dimension::Px(-px),
                Dimension::Percent(pct) => Dimension::Percent(-pct),
                other => other,
            };
            style.insets.top = neg;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("left-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.insets.left = dim;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-left-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            let neg = match dim {
                Dimension::Px(px) => Dimension::Px(-px),
                Dimension::Percent(pct) => Dimension::Percent(-pct),
                other => other,
            };
            style.insets.left = neg;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("right-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.insets.right = dim;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-right-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            let neg = match dim {
                Dimension::Px(px) => Dimension::Px(-px),
                Dimension::Percent(pct) => Dimension::Percent(-pct),
                other => other,
            };
            style.insets.right = neg;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("bottom-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.insets.bottom = dim;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-bottom-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            let neg = match dim {
                Dimension::Px(px) => Dimension::Px(-px),
                Dimension::Percent(pct) => Dimension::Percent(-pct),
                other => other,
            };
            style.insets.bottom = neg;
            return true;
        }
    }
    false
}
