//! Inline phrasing style conversion, stream collection, and ellipsis truncation.

use super::{resolve_dimension, resolve_dimension_with_node};
use crate::geometry::Rect;
use crate::tree::LayoutNode;

/// Converts a ComputedStyle into an InlineTextStyle for inline text shaping and typography.
pub fn inline_style_from_computed_style(
    style: &strata_style::types::ComputedStyle,
) -> crate::typography::InlineTextStyle {
    let is_monospace = crate::text::is_monospace_family(style.font_family);

    crate::typography::InlineTextStyle {
        font_family: style.font_family,
        font_size: style.font_size,
        font_weight: style.font_weight,
        font_style: style.font_style,
        color: style.color,
        background_color: style.background_color,
        text_decoration: style.text_decoration,
        vertical_align: match style.vertical_align {
            strata_style::types::VerticalAlign::Baseline => {
                crate::typography::VerticalAlignment::Baseline
            }
            strata_style::types::VerticalAlign::Top => crate::typography::VerticalAlignment::Top,
            strata_style::types::VerticalAlign::Bottom => {
                crate::typography::VerticalAlignment::Bottom
            }
            strata_style::types::VerticalAlign::Middle => {
                crate::typography::VerticalAlignment::Middle
            }
            strata_style::types::VerticalAlign::Sub => crate::typography::VerticalAlignment::Sub,
            strata_style::types::VerticalAlign::Super => {
                crate::typography::VerticalAlignment::Super
            }
            strata_style::types::VerticalAlign::TextTop => {
                crate::typography::VerticalAlignment::TextTop
            }
            strata_style::types::VerticalAlign::TextBottom => {
                crate::typography::VerticalAlignment::TextBottom
            }
        },
        letter_spacing: style.letter_spacing,
        line_height: Some(style.font_size * style.line_height),
        is_monospace,
        href: style
            .get_custom_property(strata_primitives::AtomId::HREF)
            .and_then(strata_primitives::atom::resolve),
    }
}

/// Returns whether a child layout node is an inline phrasing element.
pub fn is_inline_phrasing_node(child: &LayoutNode) -> bool {
    matches!(
        child.style.display,
        strata_style::types::Display::Inline
            | strata_style::types::Display::InlineBlock
            | strata_style::types::Display::None
    ) || child.text.is_some()
}

/// Refreshes inline fragment paint styles after a style-only change.
///
/// Geometry and line boxes are preserved from a previous layout pass. When
/// hover toggles only paint properties (color, background, decoration), the
/// text runs still carry the previous inline style clones. This rebuilds the
/// inline item stream from the freshly styled children and patches each line
/// fragment's paint-only style fields by item index.
pub fn refresh_inline_fragment_styles(node: &mut LayoutNode) {
    let mut stack = vec![node];
    while let Some(curr) = stack.pop() {
        if !curr.line_boxes.is_empty() {
            if !curr.children.is_empty() {
                let mut items = Vec::new();
                collect_inline_items_from_children(
                    &curr.children,
                    None,
                    None,
                    &mut items,
                    curr.geometry.content_box.width,
                    curr.geometry.content_box.height,
                );
                curr.inline_items = items;
            }
            for line in &mut curr.line_boxes {
                for frag in &mut line.text_fragments {
                    if let Some(crate::typography::InlineItem::Text { style, .. }) =
                        curr.inline_items.get(frag.item_index)
                    {
                        frag.style.color = style.color;
                        frag.style.background_color = style.background_color;
                        frag.style.text_decoration = style.text_decoration;
                        frag.style.font_family = style.font_family;
                        frag.font_family = style.font_family;
                    } else if curr.inline_items.is_empty() && curr.text.is_some() {
                        let style = inline_style_from_computed_style(&curr.style);
                        frag.style.color = style.color;
                        frag.style.background_color = style.background_color;
                        frag.style.text_decoration = style.text_decoration;
                        frag.style.font_family = style.font_family;
                        frag.font_family = style.font_family;
                    }
                }
            }
        }
        for child in &mut curr.children {
            stack.push(child);
        }
    }
}

/// Recursively clears line boxes from inline phrasing descendants whose text is absorbed by parent IFC using an iterative heap stack.
pub fn clear_inline_descendant_line_boxes(node: &mut LayoutNode) {
    if node.style.display != strata_style::types::Display::Inline {
        return;
    }
    let mut stack = vec![node];
    while let Some(curr) = stack.pop() {
        if curr.style.display == strata_style::types::Display::Inline {
            curr.line_boxes.clear();
            for child in &mut curr.children {
                stack.push(child);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct InheritedInlineStyle {
    font_family: strata_primitives::AtomId,
    background_color: Option<strata_style::types::Color>,
    text_decoration: strata_style::types::TextDecoration,
    href: Option<strata_primitives::AtomId>,
}

impl InheritedInlineStyle {
    #[inline]
    fn from_style(style: &strata_style::types::ComputedStyle) -> Self {
        Self {
            font_family: style.font_family,
            background_color: if style.display == strata_style::types::Display::Inline {
                style.background_color
            } else {
                None
            },
            text_decoration: style.text_decoration,
            href: style.get_custom_property(strata_primitives::AtomId::HREF),
        }
    }

    #[inline]
    fn inherit_into(self, child: &strata_style::types::ComputedStyle) -> Self {
        let font_family = if child.font_family == strata_primitives::AtomId::FONT_SANS
            && self.font_family != strata_primitives::AtomId::FONT_SANS
        {
            self.font_family
        } else {
            child.font_family
        };
        let background_color = if child.display == strata_style::types::Display::Inline {
            child.background_color.or(self.background_color)
        } else {
            None
        };
        let text_decoration = if child.text_decoration == strata_style::types::TextDecoration::None
        {
            self.text_decoration
        } else {
            child.text_decoration
        };
        let href = child
            .get_custom_property(strata_primitives::AtomId::HREF)
            .or(self.href);
        Self {
            font_family,
            background_color,
            text_decoration,
            href,
        }
    }
}

struct InlineCollectFrame<'a> {
    children: &'a [LayoutNode],
    idx: usize,
    inherited: Option<InheritedInlineStyle>,
    top_idx: Option<usize>,
    depth: usize,
}

/// Iteratively flattens inline phrasing children into an InlineItem stream (`O(1)` call stack,
/// bounded by `MAX_LAYOUT_DEPTH`, zero `ComputedStyle::clone()` stack allocations).
pub(super) fn collect_inline_items_from_children(
    children: &[LayoutNode],
    parent_style: Option<&strata_style::types::ComputedStyle>,
    top_level_idx: Option<usize>,
    items: &mut Vec<crate::typography::InlineItem>,
    content_width: f32,
    available_height: f32,
) {
    let _prof = crate::prof::Scope::new(crate::prof::Slot::StyleClone);
    let init_inherited = parent_style.map(InheritedInlineStyle::from_style);
    let mut stack = vec![InlineCollectFrame {
        children,
        idx: 0,
        inherited: init_inherited,
        top_idx: top_level_idx,
        depth: 0,
    }];

    while let Some(frame) = stack.last_mut() {
        if frame.idx >= frame.children.len() {
            stack.pop();
            continue;
        }
        let child_idx = frame.idx;
        let child = &frame.children[child_idx];
        frame.idx += 1;

        if child.style.display == strata_style::types::Display::None {
            continue;
        }
        let effective_top_idx = frame.top_idx.unwrap_or(child_idx);
        let cur_inherited = frame.inherited;
        let cur_depth = frame.depth;

        if let Some(ref text) = child.text {
            let mut s = inline_style_from_computed_style(&child.style);
            if let Some(p) = cur_inherited {
                if child.style.font_family == strata_primitives::AtomId::FONT_SANS
                    && p.font_family != strata_primitives::AtomId::FONT_SANS
                {
                    s.font_family = p.font_family;
                    s.is_monospace = crate::text::is_monospace_family(p.font_family);
                }
                if s.background_color.is_none() {
                    s.background_color = p.background_color;
                }
                if s.text_decoration == strata_style::types::TextDecoration::None
                    && p.text_decoration != strata_style::types::TextDecoration::None
                {
                    s.text_decoration = p.text_decoration;
                }
                if s.href.is_none() {
                    s.href = p.href.and_then(strata_primitives::atom::resolve);
                }
            }
            items.push(crate::typography::InlineItem::text(text.clone(), s));
        } else if child.style.display == strata_style::types::Display::Inline
            && !child.children.is_empty()
        {
            if cur_depth < crate::tree::MAX_LAYOUT_DEPTH {
                let merged = match cur_inherited {
                    Some(p) => p.inherit_into(&child.style),
                    None => InheritedInlineStyle::from_style(&child.style),
                };
                stack.push(InlineCollectFrame {
                    children: child.children.as_slice(),
                    idx: 0,
                    inherited: Some(merged),
                    top_idx: Some(effective_top_idx),
                    depth: cur_depth + 1,
                });
            }
        } else {
            let mut w =
                resolve_dimension_with_node(child.style.width, content_width, child).unwrap_or(0.0);
            let mut h = resolve_dimension(child.style.height, available_height).unwrap_or(0.0);
            if w == 0.0 && child.geometry.border_box.width > 0.0 {
                w = child.geometry.border_box.width;
            }
            if h == 0.0 && child.geometry.border_box.height > 0.0 {
                h = child.geometry.border_box.height;
            }
            if h == 0.0 && w > 0.0 && child.children.is_empty() {
                // Under W3C CSS 2.1 §10.6.2, replaced/atomic elements with auto height default to 1:1 aspect ratio
                h = w;
            }
            items.push(crate::typography::InlineItem::atomic(
                effective_top_idx,
                w,
                h,
                child.style.margin.left,
                child.style.margin.right,
                crate::typography::VerticalAlignment::Baseline,
            ));
        }
    }
}

/// Recursively propagates atomic inline fragment bounds down through nested `Display::Inline` containers using an iterative heap stack.
pub(super) fn propagate_atomic_bounds_to_inline_descendants(node: &mut LayoutNode, bounds: Rect) {
    if node.style.display != strata_style::types::Display::Inline {
        return;
    }
    let mut stack = vec![node];
    while let Some(curr) = stack.pop() {
        for child in &mut curr.children {
            child.geometry.border_box.x = bounds.x;
            child.geometry.border_box.y = bounds.y;
            if child.geometry.border_box.width == 0.0 {
                child.geometry.border_box.width = bounds.width;
            }
            if child.geometry.border_box.height == 0.0 {
                child.geometry.border_box.height = bounds.height;
            }
            if child.style.display == strata_style::types::Display::Inline {
                stack.push(child);
            }
        }
    }
}

/// Recursively translates layout geometry and line box fragments of a node and its descendants.
pub fn translate_node_and_descendants(node: &mut LayoutNode, dx: f32, dy: f32) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    node.translate(dx, dy);
}

/// Applies `text-overflow: ellipsis` to the laid-out inline stream.
///
/// Only clipping containers are eligible. When a line's text extends past the
/// content width, the fragment that crosses the boundary is cut at the last
/// character boundary that leaves room for U+2026 HORIZONTAL ELLIPSIS, and the
/// remaining fragments on that line are discarded. This mirrors the single
/// line truncation produced by `overflow: hidden; text-overflow: ellipsis;
/// white-space: nowrap`.
pub(super) fn truncate_inline_overflow(
    node: &LayoutNode,
    res: &mut crate::typography::InlineLayoutResult,
    content_width: f32,
) {
    use strata_style::types::{Overflow, TextOverflow};

    if node.style.text_overflow != TextOverflow::Ellipsis
        || node.style.overflow_x == Overflow::Visible
        || content_width <= 0.0
    {
        return;
    }

    for line in &mut res.lines {
        let mut new_fragments = Vec::with_capacity(line.text_fragments.len());
        let mut cut = false;
        for fragment in line.text_fragments.drain(..) {
            if cut {
                continue;
            }
            let frag_start = fragment.bounds.x;
            let frag_end = frag_start + fragment.bounds.width;
            if frag_end <= content_width + 1.0 {
                new_fragments.push(fragment);
                continue;
            }

            let available = content_width - frag_start;
            if available <= 0.0 {
                cut = true;
                continue;
            }

            let style = &fragment.style;
            let multiplier = match style.line_height {
                Some(line_h) if style.font_size > 0.0 => (line_h / style.font_size).max(0.01),
                _ => 1.2,
            };
            let measure = |text: &str| {
                crate::text::measure_text_bounds_styled_with_family(
                    text,
                    style.font_size,
                    multiplier,
                    None,
                    style.is_monospace,
                    style.font_family,
                    style.font_weight,
                    style.font_style,
                )
                .0
            };

            let ellipsis_width = measure("\u{2026}");
            if ellipsis_width > available {
                cut = true;
                continue;
            }

            // Binary search the largest character-boundary prefix that fits
            // alongside the ellipsis within the available width.
            let boundaries: Vec<usize> = fragment
                .text
                .char_indices()
                .map(|(idx, _)| idx)
                .chain(std::iter::once(fragment.text.len()))
                .collect();
            let mut low = 0usize;
            let mut high = boundaries.len().saturating_sub(1);
            let mut best = 0usize;
            while low <= high {
                let mid = (low + high) / 2;
                let end = boundaries[mid];
                let prefix = &fragment.text[..end];
                if measure(prefix) + ellipsis_width <= available + 0.01 {
                    best = mid;
                    low = mid + 1;
                } else if mid == 0 {
                    break;
                } else {
                    high = mid - 1;
                }
            }

            let end = boundaries[best];
            let mut text = fragment.text[..end].to_string();
            text.push('\u{2026}');
            let width = measure(&text);
            let mut truncated_fragment = fragment;
            truncated_fragment.text = text;
            truncated_fragment.bounds.width = width;
            new_fragments.push(truncated_fragment);
            cut = true;
        }

        if let Some(last) = new_fragments.last() {
            line.bounds.width = last.bounds.x + last.bounds.width;
        } else {
            line.bounds.width = 0.0;
        }
        line.text_fragments = new_fragments;
    }

    res.total_width = res
        .lines
        .iter()
        .map(|line| line.bounds.width)
        .fold(0.0f32, f32::max);
}
