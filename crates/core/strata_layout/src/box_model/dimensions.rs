//! Margin collapsing, active layout viewport stack, and CSS dimension resolution.

use crate::tree::LayoutNode;
use strata_style::types::{BoxSizing, Dimension};

/// Collapses two adjacent vertical margins according to CSS 2.1 §8.3.1.
///
/// Rules:
/// - If both are positive, the result is the maximum of the two: $\max(m_1, m_2)$.
/// - If both are negative, the result is the most negative: $-\max(|m_1|, |m_2|)$.
/// - If one is positive and one is negative, add the most negative to the most positive:
///   $\max(m_1, m_2, 0) + \min(m_1, m_2, 0)$.
pub fn collapse_margins(m1: f32, m2: f32) -> f32 {
    let m1 = if m1.is_finite() {
        m1.clamp(-1e7, 1e7)
    } else {
        0.0
    };
    let m2 = if m2.is_finite() {
        m2.clamp(-1e7, 1e7)
    } else {
        0.0
    };
    if m1 >= 0.0 && m2 >= 0.0 {
        m1.max(m2)
    } else if m1 < 0.0 && m2 < 0.0 {
        -(-m1).max(-m2)
    } else {
        let max_pos = m1.max(m2).max(0.0);
        let min_neg = m1.min(m2).min(0.0);
        max_pos + min_neg
    }
}

thread_local! {
    static LAYOUT_VIEWPORT: std::cell::Cell<Option<(f32, f32)>> =
        const { std::cell::Cell::new(None) };
}

/// Scoped RAII guard restoring the previous active layout viewport on drop.
pub(crate) struct LayoutViewportGuard {
    prev: Option<(f32, f32)>,
}

impl Drop for LayoutViewportGuard {
    fn drop(&mut self) {
        LAYOUT_VIEWPORT.with(|vp| vp.set(self.prev));
    }
}

/// Sets the active viewport dimensions for `vw`, `vh`, and `calc()` viewport unit resolution
/// across the current layout pass.
pub(crate) fn push_layout_viewport(width: f32, height: f32) -> LayoutViewportGuard {
    let prev = LAYOUT_VIEWPORT.with(|vp| {
        let old = vp.get();
        let w = if width.is_finite() && width > 0.0 {
            width
        } else {
            0.0
        };
        let h = if height.is_finite() && height > 0.0 {
            height
        } else {
            0.0
        };
        vp.set(Some((w, h)));
        old
    });
    LayoutViewportGuard { prev }
}

/// Establishes active viewport dimensions only if no outer layout pass has already set them.
pub(crate) fn push_layout_viewport_if_unset(width: f32, height: f32) -> LayoutViewportGuard {
    let prev = LAYOUT_VIEWPORT.with(|vp| {
        let old = vp.get();
        if old.is_none() {
            let w = if width.is_finite() && width > 0.0 {
                width
            } else {
                0.0
            };
            let h = if height.is_finite() && height > 0.0 {
                height
            } else {
                0.0
            };
            if w > 0.0 || h > 0.0 {
                vp.set(Some((w, h)));
            }
        }
        old
    });
    LayoutViewportGuard { prev }
}

/// Returns the active root layout viewport `(width, height)`, if a layout pass is in progress.
#[inline]
pub(crate) fn active_layout_viewport() -> Option<(f32, f32)> {
    LAYOUT_VIEWPORT.with(|vp| vp.get())
}

/// Resolves a CSS `Dimension` into concrete pixels relative to an available length.
pub fn resolve_dimension(dim: Dimension, available: f32) -> Option<f32> {
    const MAX_DIMENSION: f32 = 1e7;

    let avail = if available.is_finite() {
        available.clamp(-MAX_DIMENSION, MAX_DIMENSION)
    } else {
        0.0
    };

    match dim {
        Dimension::Auto => None,
        Dimension::Px(px) => {
            if px.is_finite() {
                Some(px.clamp(-MAX_DIMENSION, MAX_DIMENSION))
            } else {
                None
            }
        }
        Dimension::Percent(pct) => {
            if pct.is_finite() {
                let px = avail * (pct / 100.0);
                if px.is_finite() {
                    Some(px.clamp(-MAX_DIMENSION, MAX_DIMENSION))
                } else {
                    None
                }
            } else {
                None
            }
        }
        Dimension::Vw(vw) => {
            if vw.is_finite() {
                let base = active_layout_viewport()
                    .map(|(w, _)| w)
                    .filter(|&w| w > 0.0)
                    .unwrap_or(avail);
                let px = base * (vw / 100.0);
                if px.is_finite() {
                    Some(px.clamp(-MAX_DIMENSION, MAX_DIMENSION))
                } else {
                    None
                }
            } else {
                None
            }
        }
        Dimension::Vh(vh) => {
            if vh.is_finite() {
                let base = active_layout_viewport()
                    .map(|(_, h)| h)
                    .filter(|&h| h > 0.0)
                    .unwrap_or(avail);
                let px = base * (vh / 100.0);
                if px.is_finite() {
                    Some(px.clamp(-MAX_DIMENSION, MAX_DIMENSION))
                } else {
                    None
                }
            } else {
                None
            }
        }
        Dimension::Rem(rem) => {
            if rem.is_finite() {
                Some((rem * 16.0).clamp(-MAX_DIMENSION, MAX_DIMENSION))
            } else {
                None
            }
        }
        Dimension::Em(em) => {
            if em.is_finite() {
                Some((em * 16.0).clamp(-MAX_DIMENSION, MAX_DIMENSION))
            } else {
                None
            }
        }
        Dimension::Calc(id) => strata_style::calc::get_calc(id).and_then(|expr| {
            let (vp_w, vp_h) = active_layout_viewport()
                .filter(|&(w, h)| w > 0.0 && h > 0.0)
                .unwrap_or((1920.0, 1080.0));
            let ctx = strata_style::calc::CalcContext {
                parent_size: avail,
                root_font_size: 16.0,
                current_font_size: 16.0,
                viewport_width: vp_w,
                viewport_height: vp_h,
            };
            let val = expr.eval(&ctx);
            if val.is_finite() {
                Some(val.clamp(-MAX_DIMENSION, MAX_DIMENSION))
            } else {
                None
            }
        }),
        Dimension::MinContent | Dimension::MaxContent | Dimension::FitContent(_) => None,
    }
}

/// Resolves a CSS `max-width` / `max-height` constraint.
///
/// Per W3C CSS 2.1 §10.7, a positive percentage `max-*` constraint evaluated against an
/// indefinite / zero containing-block axis (`available <= 0.0`) behaves as `none` rather than
/// collapsing shrink-to-fit content to `0.0`.
#[inline]
pub(crate) fn resolve_max_dimension(max: Dimension, available: f32) -> Option<f32> {
    if matches!(max, Dimension::Percent(pct) if pct > 0.0)
        && (!available.is_finite() || available <= 0.0)
    {
        return None;
    }
    resolve_dimension(max, available)
}

/// Resolves a CSS `max-width` / `max-height` constraint with node context for intrinsic keywords.
#[inline]
pub(crate) fn resolve_max_dimension_with_node(
    max: Dimension,
    available: f32,
    node: &LayoutNode,
) -> Option<f32> {
    if matches!(max, Dimension::Percent(pct) if pct > 0.0)
        && (!available.is_finite() || available <= 0.0)
    {
        return None;
    }
    resolve_dimension_with_node(max, available, node)
}

/// Clamps a computed size against `min` and `max` constraints.
pub fn clamp_dimension(size: f32, min: Dimension, max: Dimension, available: f32) -> f32 {
    let mut clamped = if size.is_finite() {
        size.clamp(0.0, 1e7)
    } else {
        0.0
    };
    if let Some(min_px) = resolve_dimension(min, available) {
        clamped = clamped.max(min_px.max(0.0));
    }
    if let Some(max_px) = resolve_max_dimension(max, available) {
        clamped = clamped.min(max_px.max(0.0));
    }
    clamped.clamp(0.0, 1e7)
}

/// Resolves a CSS `Dimension` into concrete pixels relative to an available length and node context,
/// evaluating intrinsic keywords (`min-content`, `max-content`, `fit-content`) via `compute_min_max_sizes`.
pub fn resolve_dimension_with_node(
    dim: Dimension,
    available: f32,
    node: &LayoutNode,
) -> Option<f32> {
    match dim {
        Dimension::MinContent => {
            let sizes = crate::intrinsic::compute_min_max_sizes(node, Some(available));
            let inline_insets = node.style.padding.left
                + node.style.padding.right
                + node.style.border_width.left
                + node.style.border_width.right;
            let val = match node.style.box_sizing {
                BoxSizing::BorderBox => sizes.min_content,
                BoxSizing::ContentBox => (sizes.min_content - inline_insets).max(0.0),
            };
            Some(val)
        }
        Dimension::MaxContent => {
            let sizes = crate::intrinsic::compute_min_max_sizes(node, Some(available));
            let inline_insets = node.style.padding.left
                + node.style.padding.right
                + node.style.border_width.left
                + node.style.border_width.right;
            let val = match node.style.box_sizing {
                BoxSizing::BorderBox => sizes.max_content,
                BoxSizing::ContentBox => (sizes.max_content - inline_insets).max(0.0),
            };
            Some(val)
        }
        Dimension::FitContent(arg) => {
            let sizes = crate::intrinsic::compute_min_max_sizes(node, Some(available));
            let inline_insets = node.style.padding.left
                + node.style.padding.right
                + node.style.border_width.left
                + node.style.border_width.right;
            let limit = if arg > 0.0 { arg } else { available };
            let fitted = sizes.shrink_to_fit(limit);
            let val = match node.style.box_sizing {
                BoxSizing::BorderBox => fitted,
                BoxSizing::ContentBox => (fitted - inline_insets).max(0.0),
            };
            Some(val)
        }
        other => resolve_dimension(other, available),
    }
}

/// Clamps a computed size against `min` and `max` constraints with node context.
pub fn clamp_dimension_with_node(
    size: f32,
    min: Dimension,
    max: Dimension,
    available: f32,
    node: &LayoutNode,
) -> f32 {
    let mut clamped = if size.is_finite() {
        size.clamp(0.0, 1e7)
    } else {
        0.0
    };
    if let Some(min_px) = resolve_dimension_with_node(min, available, node) {
        clamped = clamped.max(min_px.max(0.0));
    }
    if let Some(max_px) = resolve_max_dimension_with_node(max, available, node) {
        clamped = clamped.min(max_px.max(0.0));
    }
    clamped.clamp(0.0, 1e7)
}
