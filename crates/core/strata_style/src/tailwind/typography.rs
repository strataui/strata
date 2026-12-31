//! Tailwind typography, object-fit, whitespace, cursor, pointer-events, and caret utilities.

use crate::types::{
    Color, ComputedStyle, Cursor, FontWeight, ObjectFit, Overflow, PointerEvents, TextAlign,
    TextOverflow, WhiteSpace,
};

use super::values::{lookup_color_or_arbitrary, split_opacity};

pub(super) fn apply_typography_utility(style: &mut ComputedStyle, class: &str) -> bool {
    // 7. Typography: Sizes, Weights, Alignments
    match class {
        "text-xs" => {
            style.font_size = 12.0;
            style.line_height = 16.0 / 12.0;
            return true;
        }
        "text-sm" => {
            style.font_size = 14.0;
            style.line_height = 20.0 / 14.0;
            return true;
        }
        "text-base" => {
            style.font_size = 16.0;
            style.line_height = 24.0 / 16.0;
            return true;
        }
        "text-lg" => {
            style.font_size = 18.0;
            style.line_height = 28.0 / 18.0;
            return true;
        }
        "text-xl" => {
            style.font_size = 20.0;
            style.line_height = 28.0 / 20.0;
            return true;
        }
        "text-2xl" => {
            style.font_size = 24.0;
            style.line_height = 32.0 / 24.0;
            return true;
        }
        "text-3xl" => {
            style.font_size = 30.0;
            style.line_height = 36.0 / 30.0;
            return true;
        }
        "text-4xl" => {
            style.font_size = 36.0;
            style.line_height = 40.0 / 36.0;
            return true;
        }
        "text-5xl" => {
            style.font_size = 48.0;
            style.line_height = 1.0;
            return true;
        }
        "text-6xl" => {
            style.font_size = 60.0;
            style.line_height = 1.0;
            return true;
        }
        "text-7xl" => {
            style.font_size = 72.0;
            style.line_height = 1.0;
            return true;
        }
        "text-8xl" => {
            style.font_size = 96.0;
            style.line_height = 1.0;
            return true;
        }
        "text-9xl" => {
            style.font_size = 128.0;
            style.line_height = 1.0;
            return true;
        }
        "font-sans" => {
            style.font_family = strata_primitives::AtomId::FONT_SANS;
            return true;
        }
        "font-serif" => {
            style.font_family = strata_primitives::AtomId::FONT_SERIF;
            return true;
        }
        "font-mono" => {
            style.font_family = strata_primitives::AtomId::FONT_MONO;
            return true;
        }
        "font-thin" => {
            style.font_weight = FontWeight::Thin;
            return true;
        }
        "font-extralight" => {
            style.font_weight = FontWeight::ExtraLight;
            return true;
        }
        "font-light" => {
            style.font_weight = FontWeight::Light;
            return true;
        }
        "font-normal" => {
            style.font_weight = FontWeight::Normal;
            return true;
        }
        "font-medium" => {
            style.font_weight = FontWeight::Medium;
            return true;
        }
        "font-semibold" => {
            style.font_weight = FontWeight::SemiBold;
            return true;
        }
        "font-bold" => {
            style.font_weight = FontWeight::Bold;
            return true;
        }
        "font-extrabold" => {
            style.font_weight = FontWeight::ExtraBold;
            return true;
        }
        "font-black" => {
            style.font_weight = FontWeight::Black;
            return true;
        }
        "text-left" => {
            style.text_align = TextAlign::Left;
            return true;
        }
        "text-center" => {
            style.text_align = TextAlign::Center;
            return true;
        }
        "text-right" => {
            style.text_align = TextAlign::Right;
            return true;
        }
        "text-justify" => {
            style.text_align = TextAlign::Justify;
            return true;
        }
        "object-contain" => {
            style.object_fit = ObjectFit::Contain;
            return true;
        }
        "object-cover" => {
            style.object_fit = ObjectFit::Cover;
            return true;
        }
        "object-fill" => {
            style.object_fit = ObjectFit::Fill;
            return true;
        }
        "object-none" => {
            style.object_fit = ObjectFit::None;
            return true;
        }
        "object-scale-down" => {
            style.object_fit = ObjectFit::ScaleDown;
            return true;
        }
        "leading-none" => {
            style.line_height = 1.0;
            return true;
        }
        "leading-tight" => {
            style.line_height = 1.25;
            return true;
        }
        "leading-snug" => {
            style.line_height = 1.375;
            return true;
        }
        "leading-normal" => {
            style.line_height = 1.5;
            return true;
        }
        "leading-relaxed" => {
            style.line_height = 1.625;
            return true;
        }
        "leading-loose" => {
            style.line_height = 2.0;
            return true;
        }
        "whitespace-normal" => {
            style.white_space = WhiteSpace::Normal;
            return true;
        }
        "whitespace-nowrap" => {
            style.white_space = WhiteSpace::NoWrap;
            return true;
        }
        "whitespace-pre" => {
            style.white_space = WhiteSpace::Pre;
            return true;
        }
        "whitespace-pre-line" => {
            style.white_space = WhiteSpace::PreLine;
            return true;
        }
        "whitespace-pre-wrap" => {
            style.white_space = WhiteSpace::PreWrap;
            return true;
        }
        "truncate" => {
            style.overflow_x = Overflow::Hidden;
            style.overflow_y = Overflow::Hidden;
            style.white_space = WhiteSpace::NoWrap;
            style.text_overflow = TextOverflow::Ellipsis;
            return true;
        }
        "cursor-auto" | "cursor-default" => {
            style.cursor = Cursor::Default;
            return true;
        }
        "cursor-pointer" => {
            style.cursor = Cursor::Pointer;
            return true;
        }
        "cursor-text" => {
            style.cursor = Cursor::Text;
            return true;
        }
        "cursor-move" => {
            style.cursor = Cursor::Move;
            return true;
        }
        "cursor-not-allowed" => {
            style.cursor = Cursor::NotAllowed;
            return true;
        }
        "cursor-grab" => {
            style.cursor = Cursor::Grab;
            return true;
        }
        "cursor-grabbing" => {
            style.cursor = Cursor::Grabbing;
            return true;
        }
        "cursor-col-resize" => {
            style.cursor = Cursor::ColResize;
            return true;
        }
        "cursor-row-resize" => {
            style.cursor = Cursor::RowResize;
            return true;
        }
        "cursor-ns-resize" => {
            style.cursor = Cursor::NsResize;
            return true;
        }
        "cursor-ew-resize" => {
            style.cursor = Cursor::EwResize;
            return true;
        }
        "cursor-nwse-resize" => {
            style.cursor = Cursor::NwseResize;
            return true;
        }
        "cursor-nesw-resize" => {
            style.cursor = Cursor::NeswResize;
            return true;
        }
        "cursor-n-resize" => {
            style.cursor = Cursor::NResize;
            return true;
        }
        "cursor-s-resize" => {
            style.cursor = Cursor::SResize;
            return true;
        }
        "cursor-e-resize" => {
            style.cursor = Cursor::EResize;
            return true;
        }
        "cursor-w-resize" => {
            style.cursor = Cursor::WResize;
            return true;
        }
        "cursor-ne-resize" => {
            style.cursor = Cursor::NeResize;
            return true;
        }
        "cursor-nw-resize" => {
            style.cursor = Cursor::NwResize;
            return true;
        }
        "cursor-se-resize" => {
            style.cursor = Cursor::SeResize;
            return true;
        }
        "cursor-sw-resize" => {
            style.cursor = Cursor::SwResize;
            return true;
        }
        "cursor-crosshair" => {
            style.cursor = Cursor::Crosshair;
            return true;
        }
        "cursor-wait" => {
            style.cursor = Cursor::Wait;
            return true;
        }
        "cursor-help" => {
            style.cursor = Cursor::Help;
            return true;
        }
        "cursor-none" => {
            style.cursor = Cursor::None;
            return true;
        }
        "pointer-events-none" => {
            style.pointer_events = PointerEvents::None;
            return true;
        }
        "pointer-events-auto" => {
            style.pointer_events = PointerEvents::Auto;
            return true;
        }
        _ => {}
    }

    if let Some(raw_cursor) = class
        .strip_prefix("cursor-[")
        .and_then(|s| s.strip_suffix(']'))
    {
        if let Some(c) = crate::parser::parse_cursor(raw_cursor) {
            style.cursor = c;
            return true;
        }
    }

    // Caret Color (CSS caret-color)
    if let Some(rest) = class.strip_prefix("caret-") {
        if rest == "auto" {
            style.caret_color = None;
            return true;
        }
        if rest == "transparent" {
            style.caret_color = Some(Color::rgba(0, 0, 0, 0));
            return true;
        }
        if rest == "current" || rest == "inherit" {
            style.caret_color = Some(style.color);
            return true;
        }
        let (color_part, opacity) = split_opacity(rest);
        if let Some(c) = lookup_color_or_arbitrary(color_part, opacity) {
            style.caret_color = Some(c);
            return true;
        }
    }
    false
}
