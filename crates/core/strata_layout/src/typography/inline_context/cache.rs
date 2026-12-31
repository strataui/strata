//! Thread-local caches for inline layout results and resolved font metrics.

use super::super::font_metrics::FontMetrics;
use super::{InlineItem, InlineLayoutOptions, InlineLayoutResult};
use std::cell::RefCell;
use std::collections::HashMap;
use strata_primitives::geom::LayoutUnit;

thread_local! {
    static INLINE_LAYOUT_CACHE: RefCell<HashMap<u64, InlineLayoutResult>> =
        RefCell::new(HashMap::new());
    static FONT_METRICS_CACHE: RefCell<HashMap<(u32, u32, bool, u64), FontMetrics>> =
        RefCell::new(HashMap::new());
}

pub(super) fn lookup_cached_layout(key: u64) -> Option<InlineLayoutResult> {
    INLINE_LAYOUT_CACHE.with(|cache| cache.borrow().get(&key).cloned())
}

pub(super) fn store_cached_layout(key: u64, result: InlineLayoutResult) {
    INLINE_LAYOUT_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if map.len() >= 512 {
            map.clear();
        }
        map.insert(key, result);
    });
}

/// Hashes an inline item stream and option set into a deterministic layout cache key.
pub(super) fn inline_layout_cache_key(items: &[InlineItem], options: &InlineLayoutOptions) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    // Measurement callbacks can be re-registered at runtime. Mixing the font
    // generation into the key prevents cached geometry from an older
    // measurement backend surviving a rebuild.
    crate::text::font_generation().hash(&mut hasher);
    options.font_size.to_bits().hash(&mut hasher);
    options
        .line_height
        .map(|v| v.to_bits())
        .unwrap_or(u32::MAX)
        .hash(&mut hasher);
    options
        .max_width
        .map(|v| v.to_bits())
        .unwrap_or(u32::MAX)
        .hash(&mut hasher);
    (options.white_space as u8).hash(&mut hasher);
    (options.vertical_align as u8).hash(&mut hasher);
    options.is_monospace.hash(&mut hasher);
    options.bfc_offset_y.to_bits().hash(&mut hasher);
    items.len().hash(&mut hasher);
    for item in items {
        match item {
            InlineItem::Text { text, style } => {
                1u8.hash(&mut hasher);
                text.hash(&mut hasher);
                style.font_family.0.hash(&mut hasher);
                style.font_size.to_bits().hash(&mut hasher);
                (style.font_weight as u8).hash(&mut hasher);
                (style.font_style as u8).hash(&mut hasher);
                style.letter_spacing.to_bits().hash(&mut hasher);
                style
                    .line_height
                    .map(|v| v.to_bits())
                    .unwrap_or(u32::MAX)
                    .hash(&mut hasher);
                style.is_monospace.hash(&mut hasher);
                (style.vertical_align as u8).hash(&mut hasher);
                // Paint-only fields must participate in the key. A cached
                // result carries cloned fragments with a full InlineTextStyle,
                // so a hit with a different color would repaint the first
                // run's styling for the life of the thread.
                style.color.r.hash(&mut hasher);
                style.color.g.hash(&mut hasher);
                style.color.b.hash(&mut hasher);
                style.color.a.hash(&mut hasher);
                match style.background_color {
                    Some(c) => {
                        1u8.hash(&mut hasher);
                        c.r.hash(&mut hasher);
                        c.g.hash(&mut hasher);
                        c.b.hash(&mut hasher);
                        c.a.hash(&mut hasher);
                    }
                    None => 0u8.hash(&mut hasher),
                }
                (style.text_decoration as u8).hash(&mut hasher);
                style.href.hash(&mut hasher);
            }
            InlineItem::Atomic {
                node_index,
                width,
                height,
                margin_left,
                margin_right,
                vertical_align,
            } => {
                2u8.hash(&mut hasher);
                node_index.hash(&mut hasher);
                width.to_bits().hash(&mut hasher);
                height.to_bits().hash(&mut hasher);
                margin_left.to_bits().hash(&mut hasher);
                margin_right.to_bits().hash(&mut hasher);
                (*vertical_align as u8).hash(&mut hasher);
            }
            InlineItem::HardBreak => 3u8.hash(&mut hasher),
        }
    }
    hasher.finish()
}

/// Builds font metrics from the registered platform callback, falling back to the
/// synthetic design-ratio metrics when no platform font backend is active.
pub(super) fn metrics_for_style(
    font_family: strata_primitives::AtomId,
    font_size: f32,
    is_monospace: bool,
) -> FontMetrics {
    let cache_key = (
        font_family.0,
        font_size.to_bits(),
        is_monospace,
        crate::text::font_generation(),
    );
    if let Some(hit) = FONT_METRICS_CACHE.with(|cache| cache.borrow().get(&cache_key).copied()) {
        return hit;
    }
    if let Some(callback) = crate::text::get_font_metrics() {
        let (ascent, descent, line_gap) = callback(font_family, font_size, is_monospace);
        if ascent > 0.0 && descent >= 0.0 {
            let metrics = FontMetrics {
                ascent: LayoutUnit::from_f32(ascent),
                descent: LayoutUnit::from_f32(descent),
                line_gap: LayoutUnit::from_f32(line_gap.max(0.0)),
                x_height: LayoutUnit::from_f32(ascent * 0.56),
                cap_height: LayoutUnit::from_f32(ascent * 0.78),
                units_per_em: 1000,
                font_size,
            };
            FONT_METRICS_CACHE.with(|cache| {
                let mut map = cache.borrow_mut();
                if map.len() >= 4096 {
                    map.clear();
                }
                map.insert(cache_key, metrics);
            });
            return metrics;
        }
    }

    let weight = strata_style::types::FontWeight::Normal;
    let style = strata_style::types::FontStyle::Normal;
    let effective_family = if is_monospace && font_family == strata_primitives::AtomId::NULL {
        strata_primitives::AtomId::FONT_MONO
    } else {
        font_family
    };

    if let Some(font) =
        crate::typography::opentype::lookup_font_for_style(effective_family, weight, style)
    {
        let metrics = font.font_metrics(font_size);
        FONT_METRICS_CACHE.with(|cache| {
            let mut map = cache.borrow_mut();
            if map.len() >= 4096 {
                map.clear();
            }
            map.insert(cache_key, metrics);
        });
        return metrics;
    }

    if is_monospace {
        FontMetrics::default_mono(font_size)
    } else {
        FontMetrics::default_sans(font_size)
    }
}
