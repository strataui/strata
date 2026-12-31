//! Display, table, positioning, overflow, and containment cascade handlers.

use crate::parser::{parse_aspect_ratio, parse_dimension};
use crate::types::{
    BorderCollapse, BoxSizing, CaptionSide, Clear, ComputedStyle, Containment,
    ContentVisibility, Dimension, Display, Float, Overflow, Position, ScrollbarGutter,
    TableLayout,
};

pub(super) fn apply_layout_property(style: &mut ComputedStyle, prop: &str, val: &str) -> bool {
    match prop {
        "display" => match val {
            "block" => style.display = Display::Block,
            "inline" => style.display = Display::Inline,
            "inline-block" => style.display = Display::InlineBlock,
            "list-item" => style.display = Display::ListItem,
            "flex" => style.display = Display::Flex,
            "inline-flex" => style.display = Display::InlineFlex,
            "grid" => style.display = Display::Grid,
            "inline-grid" => style.display = Display::InlineGrid,
            "table" => style.display = Display::Table,
            "inline-table" => style.display = Display::InlineTable,
            "table-row-group" => style.display = Display::TableRowGroup,
            "table-header-group" => style.display = Display::TableHeaderGroup,
            "table-footer-group" => style.display = Display::TableFooterGroup,
            "table-row" => style.display = Display::TableRow,
            "table-cell" => style.display = Display::TableCell,
            "table-caption" => style.display = Display::TableCaption,
            "table-column-group" => style.display = Display::TableColumnGroup,
            "table-column" => style.display = Display::TableColumn,
            "none" => style.display = Display::None,
            _ => {}
        },
        "table-layout" => match val {
            "auto" => style.table_layout = TableLayout::Auto,
            "fixed" => style.table_layout = TableLayout::Fixed,
            _ => {}
        },
        "border-collapse" => match val {
            "collapse" => style.border_collapse = BorderCollapse::Collapse,
            "separate" => style.border_collapse = BorderCollapse::Separate,
            _ => {}
        },
        "border-spacing" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            if parts.len() == 1 {
                if let Some(Dimension::Px(px)) = parse_dimension(parts[0]) {
                    style.border_spacing = (px, px);
                }
            } else if parts.len() >= 2 {
                if let (Some(Dimension::Px(h)), Some(Dimension::Px(v))) =
                    (parse_dimension(parts[0]), parse_dimension(parts[1]))
                {
                    style.border_spacing = (h, v);
                }
            }
        }
        "caption-side" => match val {
            "top" => style.caption_side = CaptionSide::Top,
            "bottom" => style.caption_side = CaptionSide::Bottom,
            _ => {}
        },
        "position" => match val {
            "static" => style.position = Position::Static,
            "relative" => style.position = Position::Relative,
            "absolute" => style.position = Position::Absolute,
            "fixed" => style.position = Position::Fixed,
            "sticky" => style.position = Position::Sticky,
            _ => {}
        },
        "float" => match val {
            "left" => style.float = Float::Left,
            "right" => style.float = Float::Right,
            "none" => style.float = Float::None,
            "inline-start" => style.float = Float::InlineStart,
            "inline-end" => style.float = Float::InlineEnd,
            _ => {}
        },
        "clear" => match val {
            "left" => style.clear = Clear::Left,
            "right" => style.clear = Clear::Right,
            "both" => style.clear = Clear::Both,
            "none" => style.clear = Clear::None,
            "inline-start" => style.clear = Clear::InlineStart,
            "inline-end" => style.clear = Clear::InlineEnd,
            _ => {}
        },
        "top" => {
            if let Some(dim) = parse_dimension(val) {
                style.insets.top = dim;
            }
        }
        "right" => {
            if let Some(dim) = parse_dimension(val) {
                style.insets.right = dim;
            }
        }
        "bottom" => {
            if let Some(dim) = parse_dimension(val) {
                style.insets.bottom = dim;
            }
        }
        "left" => {
            if let Some(dim) = parse_dimension(val) {
                style.insets.left = dim;
            }
        }
        "z-index" => {
            if let Ok(z) = val.parse::<i32>() {
                style.z_index = Some(z);
            }
        }
        "overflow" => match val {
            "visible" => {
                style.overflow_x = Overflow::Visible;
                style.overflow_y = Overflow::Visible;
            }
            "hidden" => {
                style.overflow_x = Overflow::Hidden;
                style.overflow_y = Overflow::Hidden;
            }
            "scroll" => {
                style.overflow_x = Overflow::Scroll;
                style.overflow_y = Overflow::Scroll;
            }
            "auto" => {
                style.overflow_x = Overflow::Auto;
                style.overflow_y = Overflow::Auto;
            }
            _ => {}
        },
        "overflow-x" => match val {
            "visible" => style.overflow_x = Overflow::Visible,
            "hidden" => style.overflow_x = Overflow::Hidden,
            "scroll" => style.overflow_x = Overflow::Scroll,
            "auto" => style.overflow_x = Overflow::Auto,
            _ => {}
        },
        "overflow-y" => match val {
            "visible" => style.overflow_y = Overflow::Visible,
            "hidden" => style.overflow_y = Overflow::Hidden,
            "scroll" => style.overflow_y = Overflow::Scroll,
            "auto" => style.overflow_y = Overflow::Auto,
            _ => {}
        },
        "scrollbar-gutter" => {
            let mut has_stable = false;
            let mut has_both_edges = false;
            let mut is_auto = false;
            for tok in val.split_whitespace() {
                if tok.eq_ignore_ascii_case("auto") {
                    is_auto = true;
                } else if tok.eq_ignore_ascii_case("stable") {
                    has_stable = true;
                } else if tok.eq_ignore_ascii_case("both-edges") {
                    has_both_edges = true;
                }
            }
            if has_stable && has_both_edges {
                style.scrollbar_gutter = ScrollbarGutter::StableBothEdges;
            } else if has_stable {
                style.scrollbar_gutter = ScrollbarGutter::Stable;
            } else if is_auto {
                style.scrollbar_gutter = ScrollbarGutter::Auto;
            }
        }
        "box-sizing" => match val {
            "border-box" => style.box_sizing = BoxSizing::BorderBox,
            "content-box" => style.box_sizing = BoxSizing::ContentBox,
            _ => {}
        },
        "aspect-ratio" => {
            if let Some(ar) = parse_aspect_ratio(val) {
                style.aspect_ratio = Some(ar);
            }
        }
        "contain" => {
            let trimmed = val.trim().to_ascii_lowercase();
            if trimmed == "none" {
                style.contain = Containment::NONE;
            } else if trimmed == "strict" {
                style.contain = Containment::STRICT;
            } else if trimmed == "content" {
                style.contain = Containment::CONTENT;
            } else {
                let mut c = Containment::NONE;
                for part in trimmed.split_whitespace() {
                    match part {
                        "size" => c.size = true,
                        "inline-size" => c.inline_size = true,
                        "layout" => c.layout = true,
                        "paint" => c.paint = true,
                        "style" => c.style = true,
                        _ => {}
                    }
                }
                style.contain = c;
            }
        }
        "content-visibility" => match val.trim().to_ascii_lowercase().as_str() {
            "auto" => style.content_visibility = ContentVisibility::Auto,
            "hidden" => style.content_visibility = ContentVisibility::Hidden,
            "visible" => style.content_visibility = ContentVisibility::Visible,
            _ => {}
        },
        "contain-intrinsic-size" | "contain-intrinsic-width" | "contain-intrinsic-height" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            let dims: Vec<Dimension> = parts
                .iter()
                .filter(|&&p| p != "auto")
                .filter_map(|&p| parse_dimension(p))
                .collect();
            if prop == "contain-intrinsic-width" {
                if let Some(dim) = dims.first() {
                    style.contain_intrinsic_width = Some(*dim);
                }
            } else if prop == "contain-intrinsic-height" {
                if let Some(dim) = dims.first() {
                    style.contain_intrinsic_height = Some(*dim);
                }
            } else {
                match dims.len() {
                    1 => {
                        style.contain_intrinsic_width = Some(dims[0]);
                        style.contain_intrinsic_height = Some(dims[0]);
                    }
                    2.. => {
                        style.contain_intrinsic_width = Some(dims[0]);
                        style.contain_intrinsic_height = Some(dims[1]);
                    }
                    _ => {}
                }
            }
        }
        _ => return false,
    }
    true
}
