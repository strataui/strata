//! Tailwind isolation, mix-blend-mode, filter, backdrop-filter, and clip-path utilities.

use crate::types::{BlendMode, ComputedStyle, Isolation};

use super::tokens::extract_bracket_content;
use super::values::{parse_fraction_or_percent, resolve_arbitrary_px};

pub(super) fn resolve_visual_effects(
    class: &str,
    style: &mut ComputedStyle,
    allow_underscore_space: bool,
) -> bool {
    // 1. Isolation
    if class == "isolate" {
        style.isolation = Isolation::Isolate;
        return true;
    }
    if class == "isolation-auto" {
        style.isolation = Isolation::Auto;
        return true;
    }

    // 2. Mix Blend Modes
    if let Some(rest) = class.strip_prefix("mix-blend-") {
        if let Some(bm) = BlendMode::parse(rest) {
            style.mix_blend_mode = bm;
            return true;
        } else if rest == "plus-lighter" {
            style.mix_blend_mode = BlendMode::Lighten;
            return true;
        }
    }

    // 3. Filter enable / disable
    if class == "filter-none" {
        style.filter = None;
        return true;
    }
    if class == "filter" {
        if style.filter.is_none() {
            style.filter = Some(crate::effects::BackdropFilter::new(Vec::new()));
        }
        return true;
    }

    // 4. Blur filters
    if class == "blur-none" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Blur(0.0));
        return true;
    }
    if class == "blur-sm" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Blur(4.0));
        return true;
    }
    if class == "blur" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Blur(8.0));
        return true;
    }
    if class == "blur-md" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Blur(12.0));
        return true;
    }
    if class == "blur-lg" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Blur(16.0));
        return true;
    }
    if class == "blur-xl" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Blur(24.0));
        return true;
    }
    if class == "blur-2xl" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Blur(40.0));
        return true;
    }
    if class == "blur-3xl" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Blur(64.0));
        return true;
    }
    if let Some(rest) = class.strip_prefix("blur-[") {
        if let Some(inner) = rest.strip_suffix(']') {
            if let Some(px) = resolve_arbitrary_px(inner) {
                add_filter_op(&mut style.filter, crate::effects::FilterOp::Blur(px));
                return true;
            }
        }
    }

    // 5. Brightness filters
    if let Some(rest) = class.strip_prefix("brightness-") {
        let val = match rest {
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
            "200" => Some(2.0),
            other => {
                if let Some(inner) = extract_bracket_content(other) {
                    parse_fraction_or_percent(inner)
                } else {
                    None
                }
            }
        };
        if let Some(b) = val {
            add_filter_op(&mut style.filter, crate::effects::FilterOp::Brightness(b));
            return true;
        }
    }

    // 6. Contrast filters
    if let Some(rest) = class.strip_prefix("contrast-") {
        let val = match rest {
            "0" => Some(0.0),
            "50" => Some(0.5),
            "75" => Some(0.75),
            "100" => Some(1.0),
            "125" => Some(1.25),
            "150" => Some(1.5),
            "200" => Some(2.0),
            other => {
                if let Some(inner) = extract_bracket_content(other) {
                    parse_fraction_or_percent(inner)
                } else {
                    None
                }
            }
        };
        if let Some(c) = val {
            add_filter_op(&mut style.filter, crate::effects::FilterOp::Contrast(c));
            return true;
        }
    }

    // 7. Grayscale
    if class == "grayscale" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Grayscale(1.0));
        return true;
    }
    if class == "grayscale-0" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Grayscale(0.0));
        return true;
    }

    // 8. Invert
    if class == "invert" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Invert(1.0));
        return true;
    }
    if class == "invert-0" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Invert(0.0));
        return true;
    }

    // 9. Sepia
    if class == "sepia" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Sepia(1.0));
        return true;
    }
    if class == "sepia-0" {
        add_filter_op(&mut style.filter, crate::effects::FilterOp::Sepia(0.0));
        return true;
    }

    // 10. Backdrop filters
    if class == "backdrop-filter-none" {
        style.backdrop_filter = None;
        return true;
    }
    if class == "backdrop-filter" {
        if style.backdrop_filter.is_none() {
            style.backdrop_filter = Some(crate::effects::BackdropFilter::new(Vec::new()));
        }
        return true;
    }
    if class == "backdrop-blur-none" {
        add_filter_op(
            &mut style.backdrop_filter,
            crate::effects::FilterOp::Blur(0.0),
        );
        return true;
    }
    if class == "backdrop-blur-sm" {
        add_filter_op(
            &mut style.backdrop_filter,
            crate::effects::FilterOp::Blur(4.0),
        );
        return true;
    }
    if class == "backdrop-blur" {
        add_filter_op(
            &mut style.backdrop_filter,
            crate::effects::FilterOp::Blur(8.0),
        );
        return true;
    }
    if class == "backdrop-blur-md" {
        add_filter_op(
            &mut style.backdrop_filter,
            crate::effects::FilterOp::Blur(12.0),
        );
        return true;
    }
    if class == "backdrop-blur-lg" {
        add_filter_op(
            &mut style.backdrop_filter,
            crate::effects::FilterOp::Blur(16.0),
        );
        return true;
    }
    if class == "backdrop-blur-xl" {
        add_filter_op(
            &mut style.backdrop_filter,
            crate::effects::FilterOp::Blur(24.0),
        );
        return true;
    }
    if class == "backdrop-blur-2xl" {
        add_filter_op(
            &mut style.backdrop_filter,
            crate::effects::FilterOp::Blur(40.0),
        );
        return true;
    }
    if class == "backdrop-blur-3xl" {
        add_filter_op(
            &mut style.backdrop_filter,
            crate::effects::FilterOp::Blur(64.0),
        );
        return true;
    }
    if let Some(rest) = class.strip_prefix("backdrop-blur-[") {
        if let Some(inner) = rest.strip_suffix(']') {
            if let Some(px) = resolve_arbitrary_px(inner) {
                add_filter_op(
                    &mut style.backdrop_filter,
                    crate::effects::FilterOp::Blur(px),
                );
                return true;
            }
        }
    }

    // 11. Arbitrary clip-path
    if let Some(rest) = class.strip_prefix("clip-path-[") {
        if let Some(inner) = rest.strip_suffix(']') {
            let normalized = if allow_underscore_space {
                std::borrow::Cow::Owned(inner.replace('_', " "))
            } else {
                std::borrow::Cow::Borrowed(inner)
            };
            style.clip_path = crate::parser::parse_clip_path(&normalized);
            return true;
        }
    }

    false
}

fn add_filter_op(
    target: &mut Option<crate::effects::BackdropFilter>,
    op: crate::effects::FilterOp,
) {
    if let Some(filter) = target.as_mut() {
        filter.operations.push(op);
    } else {
        *target = Some(crate::effects::BackdropFilter::new(vec![op]));
    }
}
