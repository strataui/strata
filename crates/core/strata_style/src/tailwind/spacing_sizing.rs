//! Tailwind padding, margin, gap, width, and height utilities.

use strata_primitives::geom::EdgeInsets;

use crate::types::{ComputedStyle, Dimension};

use super::values::{resolve_sizing_dimension, resolve_spacing};

pub(super) fn apply_spacing_and_sizing(style: &mut ComputedStyle, class: &str) -> bool {
    // 4. Spacing: Padding, Margin, Gap
    if let Some(rest) = class.strip_prefix("p-") {
        if let Some(px) = resolve_spacing(rest) {
            style.padding = EdgeInsets::all(px);
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("px-") {
        if let Some(px) = resolve_spacing(rest) {
            style.padding.left = px;
            style.padding.right = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("py-") {
        if let Some(px) = resolve_spacing(rest) {
            style.padding.top = px;
            style.padding.bottom = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("pt-") {
        if let Some(px) = resolve_spacing(rest) {
            style.padding.top = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("pr-") {
        if let Some(px) = resolve_spacing(rest) {
            style.padding.right = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("pb-") {
        if let Some(px) = resolve_spacing(rest) {
            style.padding.bottom = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("pl-") {
        if let Some(px) = resolve_spacing(rest) {
            style.padding.left = px;
            return true;
        }
    }

    if class == "m-auto" {
        style.margin_auto_top = true;
        style.margin_auto_right = true;
        style.margin_auto_bottom = true;
        style.margin_auto_left = true;
        return true;
    }
    if class == "mx-auto" {
        style.margin_auto_left = true;
        style.margin_auto_right = true;
        return true;
    }
    if class == "my-auto" {
        style.margin_auto_top = true;
        style.margin_auto_bottom = true;
        return true;
    }
    if class == "ml-auto" {
        style.margin_auto_left = true;
        return true;
    }
    if class == "mr-auto" {
        style.margin_auto_right = true;
        return true;
    }
    if class == "mt-auto" {
        style.margin_auto_top = true;
        return true;
    }
    if class == "mb-auto" {
        style.margin_auto_bottom = true;
        return true;
    }

    if let Some(rest) = class.strip_prefix("m-") {
        if let Some(px) = resolve_spacing(rest) {
            style.margin = EdgeInsets::all(px);
            style.margin_auto_top = false;
            style.margin_auto_right = false;
            style.margin_auto_bottom = false;
            style.margin_auto_left = false;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("-m-") {
        if let Some(px) = resolve_spacing(rest) {
            style.margin = EdgeInsets::all(-px);
            style.margin_auto_top = false;
            style.margin_auto_right = false;
            style.margin_auto_bottom = false;
            style.margin_auto_left = false;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("mx-") {
        if let Some(px) = resolve_spacing(rest) {
            style.margin.left = px;
            style.margin.right = px;
            style.margin_auto_left = false;
            style.margin_auto_right = false;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("my-") {
        if let Some(px) = resolve_spacing(rest) {
            style.margin.top = px;
            style.margin.bottom = px;
            style.margin_auto_top = false;
            style.margin_auto_bottom = false;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("mt-") {
        if let Some(px) = resolve_spacing(rest) {
            style.margin.top = px;
            style.margin_auto_top = false;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("mr-") {
        if let Some(px) = resolve_spacing(rest) {
            style.margin.right = px;
            style.margin_auto_right = false;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("mb-") {
        if let Some(px) = resolve_spacing(rest) {
            style.margin.bottom = px;
            style.margin_auto_bottom = false;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("ml-") {
        if let Some(px) = resolve_spacing(rest) {
            style.margin.left = px;
            style.margin_auto_left = false;
            return true;
        }
    }

    if let Some(rest) = class.strip_prefix("gap-") {
        if let Some(px) = resolve_spacing(rest) {
            style.gap = px;
            style.gap_row = px;
            style.gap_col = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("gap-x-") {
        if let Some(px) = resolve_spacing(rest) {
            style.gap_col = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("gap-y-") {
        if let Some(px) = resolve_spacing(rest) {
            style.gap_row = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("space-x-") {
        if let Some(px) = resolve_spacing(rest) {
            style.gap_col = px;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("space-y-") {
        if let Some(px) = resolve_spacing(rest) {
            style.gap_row = px;
            return true;
        }
    }

    // 5. Sizing: Width and Height
    if class == "w-full" {
        style.width = Dimension::Percent(100.0);
        return true;
    }
    if class == "w-screen" {
        style.width = Dimension::Vw(100.0);
        return true;
    }
    if class == "w-auto" {
        style.width = Dimension::Auto;
        return true;
    }
    if let Some(rest) = class.strip_prefix("w-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.width = dim;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("min-w-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.min_width = dim;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("max-w-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.max_width = dim;
            return true;
        }
    }

    if class == "h-full" {
        style.height = Dimension::Percent(100.0);
        return true;
    }
    if class == "h-screen" {
        style.height = Dimension::Vh(100.0);
        return true;
    }
    if class == "h-auto" {
        style.height = Dimension::Auto;
        return true;
    }
    if let Some(rest) = class.strip_prefix("h-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.height = dim;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("min-h-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.min_height = dim;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("max-h-") {
        if let Some(dim) = resolve_sizing_dimension(rest) {
            style.max_height = dim;
            return true;
        }
    }
    false
}
