//! Tailwind display, table, containment, float/clear, flexbox, and grid utilities.

use crate::types::{
    AlignItems, BorderCollapse, BoxSizing, CaptionSide, Clear, ComputedStyle, Containment,
    ContentVisibility, Dimension, Display, FlexDirection, FlexWrap, Float, GridTrack,
    JustifyContent, TableLayout,
};

pub(super) fn apply_layout_utility(
    style: &mut ComputedStyle,
    class: &str,
    allow_underscore_space: bool,
) -> bool {
    // 1. Display & Layout Mode
    match class {
        "flex" => {
            style.display = Display::Flex;
            style.flex_direction = FlexDirection::Row;
            return true;
        }
        "inline-flex" => {
            style.display = Display::InlineFlex;
            style.flex_direction = FlexDirection::Row;
            return true;
        }
        "grid" => {
            style.display = Display::Grid;
            return true;
        }
        "inline-grid" => {
            style.display = Display::InlineGrid;
            return true;
        }
        "block" => {
            style.display = Display::Block;
            return true;
        }
        "inline-block" => {
            style.display = Display::InlineBlock;
            return true;
        }
        "inline" => {
            style.display = Display::Inline;
            return true;
        }
        "table" => {
            style.display = Display::Table;
            return true;
        }
        "inline-table" => {
            style.display = Display::InlineTable;
            return true;
        }
        "table-caption" => {
            style.display = Display::TableCaption;
            return true;
        }
        "table-cell" => {
            style.display = Display::TableCell;
            return true;
        }
        "table-column" => {
            style.display = Display::TableColumn;
            return true;
        }
        "table-column-group" => {
            style.display = Display::TableColumnGroup;
            return true;
        }
        "table-footer-group" => {
            style.display = Display::TableFooterGroup;
            return true;
        }
        "table-header-group" => {
            style.display = Display::TableHeaderGroup;
            return true;
        }
        "table-row-group" => {
            style.display = Display::TableRowGroup;
            return true;
        }
        "table-row" => {
            style.display = Display::TableRow;
            return true;
        }
        "table-auto" => {
            style.table_layout = TableLayout::Auto;
            return true;
        }
        "table-fixed" => {
            style.table_layout = TableLayout::Fixed;
            return true;
        }
        "border-collapse" => {
            style.border_collapse = BorderCollapse::Collapse;
            return true;
        }
        "border-separate" => {
            style.border_collapse = BorderCollapse::Separate;
            return true;
        }
        "caption-top" => {
            style.caption_side = CaptionSide::Top;
            return true;
        }
        "caption-bottom" => {
            style.caption_side = CaptionSide::Bottom;
            return true;
        }
        "hidden" => {
            style.display = Display::None;
            return true;
        }
        "content-auto" => {
            style.content_visibility = ContentVisibility::Auto;
            return true;
        }
        "content-visible" => {
            style.content_visibility = ContentVisibility::Visible;
            return true;
        }
        "content-hidden" => {
            style.content_visibility = ContentVisibility::Hidden;
            return true;
        }
        "contain-none" => {
            style.contain = Containment::NONE;
            return true;
        }
        "contain-strict" => {
            style.contain = Containment::STRICT;
            return true;
        }
        "contain-content" => {
            style.contain = Containment::CONTENT;
            return true;
        }
        "contain-size" => {
            style.contain.size = true;
            return true;
        }
        "contain-inline-size" => {
            style.contain.inline_size = true;
            return true;
        }
        "contain-layout" => {
            style.contain.layout = true;
            return true;
        }
        "contain-paint" => {
            style.contain.paint = true;
            return true;
        }
        "contain-style" => {
            style.contain.style = true;
            return true;
        }
        _ => {}
    }

    // 2. Float and Clear Props
    match class {
        "float-left" => {
            style.float = Float::Left;
            return true;
        }
        "float-right" => {
            style.float = Float::Right;
            return true;
        }
        "float-none" => {
            style.float = Float::None;
            return true;
        }
        "clear-left" => {
            style.clear = Clear::Left;
            return true;
        }
        "clear-right" => {
            style.clear = Clear::Right;
            return true;
        }
        "clear-both" => {
            style.clear = Clear::Both;
            return true;
        }
        "clear-none" => {
            style.clear = Clear::None;
            return true;
        }
        _ => {}
    }

    // 3. Flexbox Container & Item Props
    match class {
        "flex-row" => {
            style.flex_direction = FlexDirection::Row;
            return true;
        }
        "flex-row-reverse" => {
            style.flex_direction = FlexDirection::RowReverse;
            return true;
        }
        "flex-col" => {
            style.flex_direction = FlexDirection::Column;
            return true;
        }
        "flex-col-reverse" => {
            style.flex_direction = FlexDirection::ColumnReverse;
            return true;
        }
        "box-border" => {
            style.box_sizing = BoxSizing::BorderBox;
            return true;
        }
        "box-content" => {
            style.box_sizing = BoxSizing::ContentBox;
            return true;
        }
        "flex-wrap" => {
            style.flex_wrap = FlexWrap::Wrap;
            return true;
        }
        "flex-nowrap" => {
            style.flex_wrap = FlexWrap::NoWrap;
            return true;
        }
        "flex-wrap-reverse" => {
            style.flex_wrap = FlexWrap::WrapReverse;
            return true;
        }
        "items-start" => {
            style.align_items = AlignItems::FlexStart;
            return true;
        }
        "items-center" => {
            style.align_items = AlignItems::Center;
            return true;
        }
        "items-end" => {
            style.align_items = AlignItems::FlexEnd;
            return true;
        }
        "items-baseline" => {
            style.align_items = AlignItems::Baseline;
            return true;
        }
        "items-stretch" => {
            style.align_items = AlignItems::Stretch;
            return true;
        }
        "justify-start" => {
            style.justify_content = JustifyContent::FlexStart;
            return true;
        }
        "justify-center" => {
            style.justify_content = JustifyContent::Center;
            return true;
        }
        "justify-end" => {
            style.justify_content = JustifyContent::FlexEnd;
            return true;
        }
        "justify-between" => {
            style.justify_content = JustifyContent::SpaceBetween;
            return true;
        }
        "justify-around" => {
            style.justify_content = JustifyContent::SpaceAround;
            return true;
        }
        "justify-evenly" => {
            style.justify_content = JustifyContent::SpaceEvenly;
            return true;
        }
        "flex-1" => {
            style.flex_grow = 1.0;
            style.flex_shrink = 1.0;
            style.flex_basis = Dimension::Percent(0.0);
            return true;
        }
        "flex-auto" => {
            style.flex_grow = 1.0;
            style.flex_shrink = 1.0;
            style.flex_basis = Dimension::Auto;
            return true;
        }
        "flex-none" => {
            style.flex_grow = 0.0;
            style.flex_shrink = 0.0;
            style.flex_basis = Dimension::Auto;
            return true;
        }
        "grow" | "flex-grow" => {
            style.flex_grow = 1.0;
            return true;
        }
        "grow-0" | "flex-grow-0" => {
            style.flex_grow = 0.0;
            return true;
        }
        "shrink" | "flex-shrink" => {
            style.flex_shrink = 1.0;
            return true;
        }
        "shrink-0" | "flex-shrink-0" => {
            style.flex_shrink = 0.0;
            return true;
        }
        _ => {}
    }

    // 3. Grid Columns & Rows
    if let Some(rest) = class.strip_prefix("grid-cols-") {
        if let Ok(cols) = rest.parse::<usize>() {
            style.grid_template_columns = vec![GridTrack::Fr(1.0); cols];
            return true;
        }
        if let Some(raw) = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let decoded = if allow_underscore_space {
                raw.replace('_', " ")
            } else {
                raw.to_string()
            };
            let tracks = crate::parser::parse_grid_tracks(&decoded);
            if !tracks.is_empty() {
                style.grid_template_columns = tracks;
                return true;
            }
        }
    }
    if let Some(rest) = class.strip_prefix("grid-rows-") {
        if let Ok(rows) = rest.parse::<usize>() {
            style.grid_template_rows = vec![GridTrack::Fr(1.0); rows];
            return true;
        }
        if let Some(raw) = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let decoded = if allow_underscore_space {
                raw.replace('_', " ")
            } else {
                raw.to_string()
            };
            let tracks = crate::parser::parse_grid_tracks(&decoded);
            if !tracks.is_empty() {
                style.grid_template_rows = tracks;
                return true;
            }
        }
    }
    if let Some(rest) = class.strip_prefix("col-span-") {
        if let Ok(span) = rest.parse::<u32>() {
            style.grid_column_span = Some(span);
            style.colspan = span;
            return true;
        }
    }
    if let Some(rest) = class.strip_prefix("row-span-") {
        if let Ok(span) = rest.parse::<u32>() {
            style.grid_row_span = Some(span);
            style.rowspan = span;
            return true;
        }
    }
    false
}
