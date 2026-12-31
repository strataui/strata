//! Tailwind border width, border radius, and border spacing utilities.

use strata_primitives::geom::EdgeInsets;

use crate::types::{BorderRadius, ComputedStyle};

use super::tokens::extract_bracket_content;
use super::values::{resolve_arbitrary_px, resolve_spacing};

pub(super) fn apply_border_utility(style: &mut ComputedStyle, class: &str) -> bool {
    // 8. Borders & Radii
    match class {
        "border" => {
            style.border_width = EdgeInsets::all(1.0);
            return true;
        }
        "border-t" => {
            style.border_width.top = 1.0;
            return true;
        }
        "border-b" => {
            style.border_width.bottom = 1.0;
            return true;
        }
        "border-l" => {
            style.border_width.left = 1.0;
            return true;
        }
        "border-r" => {
            style.border_width.right = 1.0;
            return true;
        }
        "border-x" => {
            style.border_width.left = 1.0;
            style.border_width.right = 1.0;
            return true;
        }
        "border-y" => {
            style.border_width.top = 1.0;
            style.border_width.bottom = 1.0;
            return true;
        }
        "border-0" => {
            style.border_width = EdgeInsets::ZERO;
            return true;
        }
        "border-t-0" => {
            style.border_width.top = 0.0;
            return true;
        }
        "border-b-0" => {
            style.border_width.bottom = 0.0;
            return true;
        }
        "border-l-0" => {
            style.border_width.left = 0.0;
            return true;
        }
        "border-r-0" => {
            style.border_width.right = 0.0;
            return true;
        }
        "border-2" => {
            style.border_width = EdgeInsets::all(2.0);
            return true;
        }
        "border-t-2" => {
            style.border_width.top = 2.0;
            return true;
        }
        "border-b-2" => {
            style.border_width.bottom = 2.0;
            return true;
        }
        "border-l-2" => {
            style.border_width.left = 2.0;
            return true;
        }
        "border-r-2" => {
            style.border_width.right = 2.0;
            return true;
        }
        "border-4" => {
            style.border_width = EdgeInsets::all(4.0);
            return true;
        }
        "border-t-4" => {
            style.border_width.top = 4.0;
            return true;
        }
        "border-b-4" => {
            style.border_width.bottom = 4.0;
            return true;
        }
        "border-l-4" => {
            style.border_width.left = 4.0;
            return true;
        }
        "border-r-4" => {
            style.border_width.right = 4.0;
            return true;
        }
        "border-8" => {
            style.border_width = EdgeInsets::all(8.0);
            return true;
        }
        "rounded-none" => {
            style.border_radius = BorderRadius::ZERO;
            return true;
        }
        "rounded-sm" => {
            style.border_radius = BorderRadius::all(2.0);
            return true;
        }
        "rounded" => {
            style.border_radius = BorderRadius::all(4.0);
            return true;
        }
        "rounded-md" => {
            style.border_radius = BorderRadius::all(6.0);
            return true;
        }
        "rounded-lg" => {
            style.border_radius = BorderRadius::all(8.0);
            return true;
        }
        "rounded-xl" => {
            style.border_radius = BorderRadius::all(12.0);
            return true;
        }
        "rounded-2xl" => {
            style.border_radius = BorderRadius::all(16.0);
            return true;
        }
        "rounded-3xl" => {
            style.border_radius = BorderRadius::all(24.0);
            return true;
        }
        "rounded-full" => {
            style.border_radius = BorderRadius::all(9999.0);
            return true;
        }
        _ => {}
    }
    if let Some(rest) = class.strip_prefix("rounded-[") {
        if let Some(inner) = rest.strip_suffix(']') {
            if let Some(px) = resolve_arbitrary_px(inner) {
                style.border_radius = BorderRadius::all(px);
                return true;
            }
        }
    }
    if let Some(rest) = class.strip_prefix("rounded-") {
        let resolve_radius_token = |tok: &str| -> Option<f32> {
            match tok {
                "none" => Some(0.0),
                "sm" => Some(2.0),
                "" => Some(4.0),
                "md" => Some(6.0),
                "lg" => Some(8.0),
                "xl" => Some(12.0),
                "2xl" => Some(16.0),
                "3xl" => Some(24.0),
                "full" => Some(9999.0),
                other => extract_bracket_content(other).and_then(resolve_arbitrary_px),
            }
        };
        for (prefix, tl, tr, br, bl) in [
            ("tl-", true, false, false, false),
            ("tr-", false, true, false, false),
            ("br-", false, false, true, false),
            ("bl-", false, false, false, true),
            ("t-", true, true, false, false),
            ("r-", false, true, true, false),
            ("b-", false, false, true, true),
            ("l-", true, false, false, true),
            ("tl", true, false, false, false),
            ("tr", false, true, false, false),
            ("br", false, false, true, false),
            ("bl", false, false, false, true),
            ("t", true, true, false, false),
            ("r", false, true, true, false),
            ("b", false, false, true, true),
            ("l", true, false, false, true),
        ] {
            if let Some(tok) = rest.strip_prefix(prefix) {
                if prefix.ends_with('-') || tok.is_empty() {
                    if let Some(px) = resolve_radius_token(tok) {
                        if tl {
                            style.border_radius.top_left = px;
                        }
                        if tr {
                            style.border_radius.top_right = px;
                        }
                        if br {
                            style.border_radius.bottom_right = px;
                        }
                        if bl {
                            style.border_radius.bottom_left = px;
                        }
                        return true;
                    }
                }
            }
        }
    }

    if let Some(rest) = class.strip_prefix("border-spacing-x-") {
        if let Some(px) = resolve_spacing(rest) {
            style.border_spacing.0 = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("border-spacing-y-") {
        if let Some(px) = resolve_spacing(rest) {
            style.border_spacing.1 = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("border-spacing-") {
        if let Some(px) = resolve_spacing(rest) {
            style.border_spacing = (px, px);
            return true;
        }
    }
    false
}
