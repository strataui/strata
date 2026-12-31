//! Layout, measurement, and intrinsic caching primitives plus recursion depth guards.

use std::cell::{Cell, RefCell};
use strata_style::types::ComputedStyle;

#[inline]
pub(crate) fn style_uses_viewport_units(style: &ComputedStyle) -> bool {
    use strata_style::types::Dimension;
    let is_vp =
        |d: Dimension| matches!(d, Dimension::Vw(_) | Dimension::Vh(_) | Dimension::Calc(_));
    is_vp(style.width)
        || is_vp(style.height)
        || is_vp(style.min_width)
        || is_vp(style.max_width)
        || is_vp(style.min_height)
        || is_vp(style.max_height)
        || is_vp(style.flex_basis)
        || is_vp(style.insets.top)
        || is_vp(style.insets.bottom)
        || is_vp(style.insets.left)
        || is_vp(style.insets.right)
}

/// Computes a compact 64-bit hash of the sizing and overflow style fields that flexbox/grid
/// passes temporarily override or that affect layout box measurement.
#[inline]
pub(crate) fn layout_style_pin_hash(style: &ComputedStyle) -> u64 {
    use strata_style::types::Dimension;
    #[inline(always)]
    fn dim_bits(d: Dimension) -> u64 {
        match d {
            Dimension::Auto => 0x01,
            Dimension::Px(v) => 0x02 | ((v.to_bits() as u64) << 8),
            Dimension::Percent(v) => 0x03 | ((v.to_bits() as u64) << 8),
            Dimension::Vw(v) => 0x04 | ((v.to_bits() as u64) << 8),
            Dimension::Vh(v) => 0x05 | ((v.to_bits() as u64) << 8),
            Dimension::Rem(v) => 0x06 | ((v.to_bits() as u64) << 8),
            Dimension::Em(v) => 0x07 | ((v.to_bits() as u64) << 8),
            Dimension::Calc(id) => 0x08 | ((id.0 as u64) << 8),
            Dimension::MinContent => 0x09,
            Dimension::MaxContent => 0x0A,
            Dimension::FitContent(v) => 0x0B | ((v.to_bits() as u64) << 8),
        }
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x100_0000_01b3);
    };
    mix(dim_bits(style.width));
    mix(dim_bits(style.height));
    mix(dim_bits(style.min_width));
    mix(dim_bits(style.max_width));
    mix(dim_bits(style.min_height));
    mix(dim_bits(style.max_height));
    mix(dim_bits(style.flex_basis));
    mix(style.flex_grow.to_bits() as u64);
    mix(style.flex_shrink.to_bits() as u64);
    mix(((style.overflow_x as u64) << 16)
        | ((style.overflow_y as u64) << 8)
        | ((style.white_space as u64) << 4)
        | (style.text_overflow as u64));
    if style_uses_viewport_units(style) {
        if let Some((vp_w, vp_h)) = crate::box_model::active_layout_viewport() {
            mix(((vp_w.to_bits() as u64) << 32) | (vp_h.to_bits() as u64));
        }
    }
    h
}

/// Compact layout result cache for O(1) subtree re-entry during multi-pass formatting.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayoutCacheEntry {
    pub available_w: f32,
    pub available_h: f32,
    pub result_w: f32,
    pub result_h: f32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub style_pin_hash: u64,
    pub is_valid: bool,
}

impl LayoutCacheEntry {
    #[inline]
    pub const fn invalid() -> Self {
        Self {
            available_w: 0.0,
            available_h: 0.0,
            result_w: 0.0,
            result_h: 0.0,
            origin_x: 0.0,
            origin_y: 0.0,
            style_pin_hash: 0,
            is_valid: false,
        }
    }
}

/// Cached flexbox/grid measurement probe result (`(available_w, available_h, style_pin_hash) ->
/// (result_w, result_h, baseline_offset)`), allowing clean subtrees to skip Pass-1 / Pass-2
/// measurement traversals in O(1) without disturbing their final Pass-4 child geometry.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MeasureCacheEntry {
    pub available_w: f32,
    pub available_h: f32,
    pub style_pin_hash: u64,
    pub result_w: f32,
    pub result_h: f32,
    pub baseline_offset: f32,
    pub is_valid: bool,
}

impl MeasureCacheEntry {
    #[inline]
    pub const fn invalid() -> Self {
        Self {
            available_w: 0.0,
            available_h: 0.0,
            style_pin_hash: 0,
            result_w: 0.0,
            result_h: 0.0,
            baseline_offset: 0.0,
            is_valid: false,
        }
    }
}

/// Lock-free, 2-slot persistent intrinsic [`crate::intrinsic::MinMaxSizes`] cache stored inline
/// on every [`LayoutNode`].
///
/// Slot 0 caches `parent_size == None`, and Slot 1 caches the most recent `parent_size == Some(w)`.
/// Cleared whenever this node or any descendant is invalidated, eliminating full-tree text shaping
/// and intrinsic min/max re-traversal on unchanged reconciled subtrees across frames.
pub struct IntrinsicCacheCell {
    keys: [std::sync::atomic::AtomicU64; 4],
    vals: [std::sync::atomic::AtomicU64; 4],
    next_evict: std::sync::atomic::AtomicU8,
}

impl IntrinsicCacheCell {
    #[inline]
    pub const fn empty() -> Self {
        Self {
            keys: [
                std::sync::atomic::AtomicU64::new(0),
                std::sync::atomic::AtomicU64::new(0),
                std::sync::atomic::AtomicU64::new(0),
                std::sync::atomic::AtomicU64::new(0),
            ],
            vals: [
                std::sync::atomic::AtomicU64::new(0),
                std::sync::atomic::AtomicU64::new(0),
                std::sync::atomic::AtomicU64::new(0),
                std::sync::atomic::AtomicU64::new(0),
            ],
            next_evict: std::sync::atomic::AtomicU8::new(1),
        }
    }

    #[inline]
    fn encode_key(parent_size: Option<f32>) -> u64 {
        match parent_size {
            None => 1,
            Some(w) => 2u64.wrapping_add(w.to_bits() as u64),
        }
    }

    #[inline]
    pub fn get(&self, parent_size: Option<f32>) -> Option<crate::intrinsic::MinMaxSizes> {
        let expected_key = Self::encode_key(parent_size);
        let ord = std::sync::atomic::Ordering::Relaxed;
        if parent_size.is_none() {
            if self.keys[0].load(ord) == expected_key {
                let v = self.vals[0].load(ord);
                return Some(crate::intrinsic::MinMaxSizes::new(
                    f32::from_bits(v as u32),
                    f32::from_bits((v >> 32) as u32),
                ));
            }
            return None;
        }
        for slot in 1..4 {
            if self.keys[slot].load(ord) == expected_key {
                let v = self.vals[slot].load(ord);
                return Some(crate::intrinsic::MinMaxSizes::new(
                    f32::from_bits(v as u32),
                    f32::from_bits((v >> 32) as u32),
                ));
            }
        }
        None
    }

    #[inline]
    pub fn set(&self, parent_size: Option<f32>, sizes: crate::intrinsic::MinMaxSizes) {
        let key = Self::encode_key(parent_size);
        let packed =
            (sizes.min_content.to_bits() as u64) | ((sizes.max_content.to_bits() as u64) << 32);
        let ord = std::sync::atomic::Ordering::Relaxed;
        if parent_size.is_none() {
            self.vals[0].store(packed, ord);
            self.keys[0].store(key, ord);
            return;
        }
        // Update matching slot or fill first empty slot in 1..4.
        for slot in 1..4 {
            let k = self.keys[slot].load(ord);
            if k == key || k == 0 {
                self.vals[slot].store(packed, ord);
                self.keys[slot].store(key, ord);
                return;
            }
        }
        // Round-robin eviction across slots 1..4.
        let cur = self.next_evict.load(ord);
        let slot = (1 + ((cur.saturating_sub(1)) % 3)) as usize;
        self.next_evict.store(1 + ((slot as u8) % 3), ord);
        self.vals[slot].store(packed, ord);
        self.keys[slot].store(key, ord);
    }

    #[inline]
    pub fn clear(&self) {
        let ord = std::sync::atomic::Ordering::Relaxed;
        for slot in 0..4 {
            self.keys[slot].store(0, ord);
        }
        self.next_evict.store(1, ord);
    }
}

impl Clone for IntrinsicCacheCell {
    fn clone(&self) -> Self {
        let ord = std::sync::atomic::Ordering::Relaxed;
        Self {
            keys: [
                std::sync::atomic::AtomicU64::new(self.keys[0].load(ord)),
                std::sync::atomic::AtomicU64::new(self.keys[1].load(ord)),
                std::sync::atomic::AtomicU64::new(self.keys[2].load(ord)),
                std::sync::atomic::AtomicU64::new(self.keys[3].load(ord)),
            ],
            vals: [
                std::sync::atomic::AtomicU64::new(self.vals[0].load(ord)),
                std::sync::atomic::AtomicU64::new(self.vals[1].load(ord)),
                std::sync::atomic::AtomicU64::new(self.vals[2].load(ord)),
                std::sync::atomic::AtomicU64::new(self.vals[3].load(ord)),
            ],
            next_evict: std::sync::atomic::AtomicU8::new(self.next_evict.load(ord)),
        }
    }
}

impl PartialEq for IntrinsicCacheCell {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for IntrinsicCacheCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IntrinsicCacheCell").finish_non_exhaustive()
    }
}

/// Maximum allowable call-stack recursion depth for layout tree formatting.
/// Bounded to 512 frames to guarantee that total call-stack consumption stays
/// safely bounded within default OS and test-runner stack budgets (2 MB) across all
/// platforms and unoptimized debug builds while supporting deep enterprise DOM trees.
pub const MAX_LAYOUT_DEPTH: usize = 512;

/// Lightweight Copy-context passed through layout formatting contexts to track recursion budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutDepthGuard {
    depth: usize,
    max_depth: usize,
}

impl LayoutDepthGuard {
    /// Constructs a root guard with default MAX_LAYOUT_DEPTH.
    #[inline]
    pub const fn root() -> Self {
        Self {
            depth: 0,
            max_depth: MAX_LAYOUT_DEPTH,
        }
    }

    /// Constructs a guard with a custom maximum depth limit (e.g. for testing).
    #[inline]
    pub const fn with_max_depth(max_depth: usize) -> Self {
        Self {
            depth: 0,
            max_depth,
        }
    }

    /// Advances the guard into a child node frame. Returns `None` if the depth budget is exhausted.
    #[inline]
    pub fn enter(&self) -> Option<Self> {
        if self.depth >= self.max_depth {
            None
        } else {
            Some(Self {
                depth: self.depth + 1,
                max_depth: self.max_depth,
            })
        }
    }

    #[inline]
    pub fn current_depth(&self) -> usize {
        self.depth
    }

    #[inline]
    pub fn max_depth(&self) -> usize {
        self.max_depth
    }

    #[inline]
    pub fn is_exhausted(&self) -> bool {
        self.depth >= self.max_depth
    }
}

type LayoutOverflowCallback = Box<dyn Fn(usize, usize) + Send + Sync>;

thread_local! {
    static LAYOUT_OVERFLOW_CALLBACK: RefCell<Option<LayoutOverflowCallback>> = const { RefCell::new(None) };
    static LAST_LAYOUT_OVERFLOW: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

/// Registers an event callback triggered when layout depth exceeds MAX_LAYOUT_DEPTH.
pub fn set_on_layout_overflow<F: Fn(usize, usize) + Send + Sync + 'static>(cb: Option<F>) {
    LAYOUT_OVERFLOW_CALLBACK.with(|c| {
        *c.borrow_mut() = cb.map(|f| Box::new(f) as LayoutOverflowCallback);
    });
}

/// Returns the last recorded layout depth overflow as (depth, max_depth), if any.
pub fn last_layout_overflow() -> Option<(usize, usize)> {
    LAST_LAYOUT_OVERFLOW.with(|c| c.get())
}

/// Clears any recorded layout depth overflow.
pub fn clear_layout_overflow() {
    LAST_LAYOUT_OVERFLOW.with(|c| c.set(None));
}

/// Records a layout depth overflow occurrence, updates diagnostics, and fires the registered callback.
pub fn record_layout_overflow(depth: usize, max_depth: usize) {
    LAST_LAYOUT_OVERFLOW.with(|c| c.set(Some((depth, max_depth))));
    LAYOUT_OVERFLOW_CALLBACK.with(|cb| {
        if let Some(ref f) = *cb.borrow() {
            f(depth, max_depth);
        }
    });
}
