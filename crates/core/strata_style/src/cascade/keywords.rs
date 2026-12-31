//! CSS `inherit` and `initial` keyword property propagation.

use crate::types::ComputedStyle;

pub(super) fn apply_style_from_source(
    style: &mut ComputedStyle,
    prop: &str,
    source: &ComputedStyle,
) {
        match prop {
            "color" => style.color = source.color,
            "font-size" => style.font_size = source.font_size,
            "font-family" => style.font_family = source.font_family,
            "font-weight" => style.font_weight = source.font_weight,
            "font-style" => style.font_style = source.font_style,
            "text-align" => style.text_align = source.text_align,
            "object-fit" => style.object_fit = source.object_fit,
            "line-height" => style.line_height = source.line_height,
            "letter-spacing" => style.letter_spacing = source.letter_spacing,
            "text-decoration" => style.text_decoration = source.text_decoration,
            "text-transform" => style.text_transform = source.text_transform,
            "text-overflow" => style.text_overflow = source.text_overflow,
            "white-space" => style.white_space = source.white_space,
            "vertical-align" => style.vertical_align = source.vertical_align,
            "visibility" => style.visibility = source.visibility,
            "cursor" => style.cursor = source.cursor,
            "user-select" => style.user_select = source.user_select,
            "pointer-events" => style.pointer_events = source.pointer_events,
            "display" => style.display = source.display,
            "padding" => style.padding = source.padding,
            "margin" => style.margin = source.margin,
            "width" => style.width = source.width,
            "height" => style.height = source.height,
            "min-width" => style.min_width = source.min_width,
            "min-height" => style.min_height = source.min_height,
            "max-width" => style.max_width = source.max_width,
            "max-height" => style.max_height = source.max_height,
            "background" | "background-color" => {
                style.background_color = source.background_color
            }
            "background-image" => style.background_gradient = source.background_gradient.clone(),
            "box-shadow" => style.box_shadow = source.box_shadow.clone(),
            "backdrop-filter" | "-webkit-backdrop-filter" => {
                style.backdrop_filter = source.backdrop_filter.clone()
            }
            "filter" => style.filter = source.filter.clone(),
            "clip-path" => style.clip_path = source.clip_path.clone(),
            "mix-blend-mode" => style.mix_blend_mode = source.mix_blend_mode,
            "isolation" => style.isolation = source.isolation,
            "border-color" => style.border_color = source.border_color,
            "border-width" => style.border_width = source.border_width,
            "border-radius" => style.border_radius = source.border_radius,
            "border-collapse" => style.border_collapse = source.border_collapse,
            "border-spacing" => style.border_spacing = source.border_spacing,
            "caption-side" => style.caption_side = source.caption_side,
            "opacity" => style.opacity = source.opacity,
            "transition" => style.transitions = source.transitions.clone(),
            "transform" => style.transform = source.transform.clone(),
            "transform-origin" => style.transform_origin = source.transform_origin,
            "transform-style" => style.transform_style = source.transform_style,
            "perspective" => style.perspective = source.perspective,
            "backface-visibility" => style.backface_visibility = source.backface_visibility,
            _ => {}
        }
}
