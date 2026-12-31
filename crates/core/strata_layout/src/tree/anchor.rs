//! Viewport-aware anchor placement and collision resolution for top-layer portals.

/// Placement of an anchored top-layer portal or floating element relative to its anchor box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AnchorPlacement {
    Bottom,
    BottomStart,
    #[default]
    BottomEnd,
    Top,
    TopStart,
    TopEnd,
    Left,
    LeftStart,
    LeftEnd,
    Right,
    RightStart,
    RightEnd,
}

impl AnchorPlacement {
    /// Parses a CSS/Floating-UI placement string such as `"bottom-end"`, `"top-start"`, `"bottom"`, etc.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bottom" | "block-end" => Some(Self::Bottom),
            "bottom-start" | "bottom_start" | "bottom-left" => Some(Self::BottomStart),
            "bottom-end" | "bottom_end" | "bottom-right" => Some(Self::BottomEnd),
            "top" | "block-start" => Some(Self::Top),
            "top-start" | "top_start" | "top-left" => Some(Self::TopStart),
            "top-end" | "top_end" | "top-right" => Some(Self::TopEnd),
            "left" | "inline-start" => Some(Self::Left),
            "left-start" | "left_start" | "left-top" => Some(Self::LeftStart),
            "left-end" | "left_end" | "left-bottom" => Some(Self::LeftEnd),
            "right" | "inline-end" => Some(Self::Right),
            "right-start" | "right_start" | "right-top" => Some(Self::RightStart),
            "right-end" | "right_end" | "right-bottom" => Some(Self::RightEnd),
            _ => None,
        }
    }

    /// Canonical kebab-case string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::BottomStart => "bottom-start",
            Self::BottomEnd => "bottom-end",
            Self::Top => "top",
            Self::TopStart => "top-start",
            Self::TopEnd => "top-end",
            Self::Left => "left",
            Self::LeftStart => "left-start",
            Self::LeftEnd => "left-end",
            Self::Right => "right",
            Self::RightStart => "right-start",
            Self::RightEnd => "right-end",
        }
    }

    /// Returns the opposite primary-axis placement preserving cross-axis alignment (`bottom-end <-> top-end`).
    pub const fn opposite(self) -> Self {
        match self {
            Self::Bottom => Self::Top,
            Self::BottomStart => Self::TopStart,
            Self::BottomEnd => Self::TopEnd,
            Self::Top => Self::Bottom,
            Self::TopStart => Self::BottomStart,
            Self::TopEnd => Self::BottomEnd,
            Self::Left => Self::Right,
            Self::LeftStart => Self::RightStart,
            Self::LeftEnd => Self::RightEnd,
            Self::Right => Self::Left,
            Self::RightStart => Self::LeftStart,
            Self::RightEnd => Self::LeftEnd,
        }
    }

    #[inline]
    fn raw_coords(
        self,
        anchor: crate::geometry::Rect,
        floating_w: f32,
        floating_h: f32,
        offset: f32,
    ) -> (f32, f32) {
        match self {
            Self::Bottom => (
                anchor.x + (anchor.width - floating_w) * 0.5,
                anchor.y + anchor.height + offset,
            ),
            Self::BottomStart => (anchor.x, anchor.y + anchor.height + offset),
            Self::BottomEnd => (
                anchor.x + anchor.width - floating_w,
                anchor.y + anchor.height + offset,
            ),
            Self::Top => (
                anchor.x + (anchor.width - floating_w) * 0.5,
                anchor.y - floating_h - offset,
            ),
            Self::TopStart => (anchor.x, anchor.y - floating_h - offset),
            Self::TopEnd => (
                anchor.x + anchor.width - floating_w,
                anchor.y - floating_h - offset,
            ),
            Self::Left => (
                anchor.x - floating_w - offset,
                anchor.y + (anchor.height - floating_h) * 0.5,
            ),
            Self::LeftStart => (anchor.x - floating_w - offset, anchor.y),
            Self::LeftEnd => (
                anchor.x - floating_w - offset,
                anchor.y + anchor.height - floating_h,
            ),
            Self::Right => (
                anchor.x + anchor.width + offset,
                anchor.y + (anchor.height - floating_h) * 0.5,
            ),
            Self::RightStart => (anchor.x + anchor.width + offset, anchor.y),
            Self::RightEnd => (
                anchor.x + anchor.width + offset,
                anchor.y + anchor.height - floating_h,
            ),
        }
    }
}

fn point_anchor_candidates(placement: AnchorPlacement) -> [AnchorPlacement; 6] {
    match placement {
        AnchorPlacement::BottomStart => [
            AnchorPlacement::BottomStart,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopStart,
            AnchorPlacement::TopEnd,
            AnchorPlacement::LeftStart,
            AnchorPlacement::RightStart,
        ],
        AnchorPlacement::BottomEnd => [
            AnchorPlacement::BottomEnd,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopEnd,
            AnchorPlacement::TopStart,
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
        ],
        AnchorPlacement::TopStart => [
            AnchorPlacement::TopStart,
            AnchorPlacement::TopEnd,
            AnchorPlacement::BottomStart,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
        ],
        AnchorPlacement::TopEnd => [
            AnchorPlacement::TopEnd,
            AnchorPlacement::TopStart,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::BottomStart,
            AnchorPlacement::RightEnd,
            AnchorPlacement::LeftEnd,
        ],
        AnchorPlacement::Bottom => [
            AnchorPlacement::Bottom,
            AnchorPlacement::Top,
            AnchorPlacement::BottomStart,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopStart,
            AnchorPlacement::TopEnd,
        ],
        AnchorPlacement::Top => [
            AnchorPlacement::Top,
            AnchorPlacement::Bottom,
            AnchorPlacement::TopStart,
            AnchorPlacement::TopEnd,
            AnchorPlacement::BottomStart,
            AnchorPlacement::BottomEnd,
        ],
        AnchorPlacement::RightStart => [
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
            AnchorPlacement::RightEnd,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
        ],
        AnchorPlacement::RightEnd => [
            AnchorPlacement::RightEnd,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
            AnchorPlacement::TopStart,
            AnchorPlacement::BottomStart,
        ],
        AnchorPlacement::Right => [
            AnchorPlacement::Right,
            AnchorPlacement::Left,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
        ],
        AnchorPlacement::LeftStart => [
            AnchorPlacement::LeftStart,
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
        ],
        AnchorPlacement::LeftEnd => [
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
            AnchorPlacement::LeftStart,
            AnchorPlacement::RightStart,
            AnchorPlacement::TopEnd,
            AnchorPlacement::BottomEnd,
        ],
        AnchorPlacement::Left => [
            AnchorPlacement::Left,
            AnchorPlacement::Right,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
        ],
    }
}

fn shift_anchor_candidates(placement: AnchorPlacement) -> [AnchorPlacement; 6] {
    match placement {
        AnchorPlacement::BottomStart => [
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
        ],
        AnchorPlacement::BottomEnd => [
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
        ],
        AnchorPlacement::Bottom => [
            AnchorPlacement::Bottom,
            AnchorPlacement::Top,
            AnchorPlacement::Right,
            AnchorPlacement::Left,
            AnchorPlacement::BottomStart,
            AnchorPlacement::BottomEnd,
        ],
        AnchorPlacement::TopStart => [
            AnchorPlacement::TopStart,
            AnchorPlacement::BottomStart,
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
            AnchorPlacement::TopEnd,
            AnchorPlacement::BottomEnd,
        ],
        AnchorPlacement::TopEnd => [
            AnchorPlacement::TopEnd,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
            AnchorPlacement::TopStart,
            AnchorPlacement::BottomStart,
        ],
        AnchorPlacement::Top => [
            AnchorPlacement::Top,
            AnchorPlacement::Bottom,
            AnchorPlacement::Right,
            AnchorPlacement::Left,
            AnchorPlacement::TopStart,
            AnchorPlacement::TopEnd,
        ],
        AnchorPlacement::RightStart => [
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
            AnchorPlacement::RightEnd,
            AnchorPlacement::LeftEnd,
        ],
        AnchorPlacement::RightEnd => [
            AnchorPlacement::RightEnd,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
        ],
        AnchorPlacement::Right => [
            AnchorPlacement::Right,
            AnchorPlacement::Left,
            AnchorPlacement::Bottom,
            AnchorPlacement::Top,
            AnchorPlacement::RightStart,
            AnchorPlacement::RightEnd,
        ],
        AnchorPlacement::LeftStart => [
            AnchorPlacement::LeftStart,
            AnchorPlacement::RightStart,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
        ],
        AnchorPlacement::LeftEnd => [
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
            AnchorPlacement::LeftStart,
            AnchorPlacement::RightStart,
        ],
        AnchorPlacement::Left => [
            AnchorPlacement::Left,
            AnchorPlacement::Right,
            AnchorPlacement::Bottom,
            AnchorPlacement::Top,
            AnchorPlacement::LeftStart,
            AnchorPlacement::LeftEnd,
        ],
    }
}

fn default_anchor_candidates(placement: AnchorPlacement) -> [AnchorPlacement; 6] {
    match placement {
        AnchorPlacement::BottomStart => [
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
        ],
        AnchorPlacement::BottomEnd => [
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
        ],
        AnchorPlacement::Bottom => [
            AnchorPlacement::Bottom,
            AnchorPlacement::Top,
            AnchorPlacement::BottomStart,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::Right,
            AnchorPlacement::Left,
        ],
        AnchorPlacement::TopStart => [
            AnchorPlacement::TopStart,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopEnd,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
        ],
        AnchorPlacement::TopEnd => [
            AnchorPlacement::TopEnd,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopStart,
            AnchorPlacement::BottomStart,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
        ],
        AnchorPlacement::Top => [
            AnchorPlacement::Top,
            AnchorPlacement::Bottom,
            AnchorPlacement::TopStart,
            AnchorPlacement::TopEnd,
            AnchorPlacement::Right,
            AnchorPlacement::Left,
        ],
        AnchorPlacement::RightStart => [
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
            AnchorPlacement::RightEnd,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
        ],
        AnchorPlacement::RightEnd => [
            AnchorPlacement::RightEnd,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftStart,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
        ],
        AnchorPlacement::Right => [
            AnchorPlacement::Right,
            AnchorPlacement::Left,
            AnchorPlacement::RightStart,
            AnchorPlacement::RightEnd,
            AnchorPlacement::Bottom,
            AnchorPlacement::Top,
        ],
        AnchorPlacement::LeftStart => [
            AnchorPlacement::LeftStart,
            AnchorPlacement::RightStart,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
            AnchorPlacement::BottomStart,
            AnchorPlacement::TopStart,
        ],
        AnchorPlacement::LeftEnd => [
            AnchorPlacement::LeftEnd,
            AnchorPlacement::RightEnd,
            AnchorPlacement::LeftStart,
            AnchorPlacement::RightStart,
            AnchorPlacement::BottomEnd,
            AnchorPlacement::TopEnd,
        ],
        AnchorPlacement::Left => [
            AnchorPlacement::Left,
            AnchorPlacement::Right,
            AnchorPlacement::LeftStart,
            AnchorPlacement::LeftEnd,
            AnchorPlacement::Bottom,
            AnchorPlacement::Top,
        ],
    }
}

fn anchor_candidates(
    placement: AnchorPlacement,
    is_point_anchor: bool,
    shift: bool,
) -> [AnchorPlacement; 6] {
    if is_point_anchor {
        point_anchor_candidates(placement)
    } else if shift {
        shift_anchor_candidates(placement)
    } else {
        default_anchor_candidates(placement)
    }
}

/// Computes the viewport-aware anchored `(x, y, resolved_placement)` for a floating/top-layer element,
/// performing automatic primary-axis collision flipping (`bottom-end <-> top-end`, `left <-> right`)
/// and cross-axis viewport shift clamping.
#[allow(clippy::too_many_arguments)]
pub fn solve_anchored_position(
    anchor: crate::geometry::Rect,
    floating_w: f32,
    floating_h: f32,
    placement: AnchorPlacement,
    offset: f32,
    flip: bool,
    shift: bool,
    padding: f32,
    viewport: crate::geometry::Rect,
) -> (f32, f32, AnchorPlacement) {
    let min_x = viewport.x + padding;
    let min_y = viewport.y + padding;
    let max_x = (viewport.x + viewport.width - padding).max(min_x);
    let max_y = (viewport.y + viewport.height - padding).max(min_y);

    let is_point_anchor = anchor.width <= 0.0 && anchor.height <= 0.0;

    let axis_score = |cand: AnchorPlacement, cx: f32, cy: f32| -> f32 {
        let left_ov = (min_x - cx).max(0.0);
        let right_ov = (cx + floating_w - max_x).max(0.0);
        let top_ov = (min_y - cy).max(0.0);
        let bottom_ov = (cy + floating_h - max_y).max(0.0);
        if !shift || is_point_anchor {
            return left_ov + right_ov + top_ov + bottom_ov;
        }
        // When shift is enabled, cross-axis overflow (e.g. horizontal clamp on Bottom*) is resolved
        // cleanly by viewport clamping unless another primary/cardinal side fits with zero overflow.
        let cross_fits = left_ov <= 0.001 && right_ov <= 0.001;
        let vert_fits = top_ov <= 0.001 && bottom_ov <= 0.001;
        match cand {
            AnchorPlacement::Bottom
            | AnchorPlacement::BottomStart
            | AnchorPlacement::BottomEnd
            | AnchorPlacement::Top
            | AnchorPlacement::TopStart
            | AnchorPlacement::TopEnd => {
                let main_ov = top_ov + bottom_ov;
                if main_ov <= 0.001 && cross_fits {
                    0.0
                } else {
                    main_ov
                }
            }
            AnchorPlacement::Left
            | AnchorPlacement::LeftStart
            | AnchorPlacement::LeftEnd
            | AnchorPlacement::Right
            | AnchorPlacement::RightStart
            | AnchorPlacement::RightEnd => {
                let main_ov = left_ov + right_ov;
                if main_ov <= 0.001 && vert_fits {
                    0.0
                } else {
                    main_ov + (top_ov + bottom_ov) * 0.25
                }
            }
        }
    };

    let candidates = anchor_candidates(placement, is_point_anchor, shift);

    let mut chosen = placement;
    let (mut x, mut y) = chosen.raw_coords(anchor, floating_w, floating_h, offset);

    if flip {
        let eval_len = if shift && !is_point_anchor {
            4
        } else {
            candidates.len()
        };
        let mut best_score = axis_score(chosen, x, y);
        if best_score > 0.001 {
            for &cand in &candidates[1..eval_len] {
                let (cx, cy) = cand.raw_coords(anchor, floating_w, floating_h, offset);
                let score = axis_score(cand, cx, cy);
                if score + 0.001 < best_score {
                    best_score = score;
                    chosen = cand;
                    x = cx;
                    y = cy;
                    if best_score <= 0.001 {
                        break;
                    }
                }
            }
        }
    }

    if shift {
        let upper_x = (max_x - floating_w).max(min_x);
        let upper_y = (max_y - floating_h).max(min_y);
        x = x.clamp(min_x, upper_x);
        y = y.clamp(min_y, upper_y);
    }

    (x, y, chosen)
}

/// Configuration attaching a top-layer portal or CSS anchor-positioned box to a trigger element
/// or explicit viewport coordinate point.
#[derive(Debug, Clone, PartialEq)]
pub struct PortalAnchorSpec {
    pub anchor_id: String,
    pub anchor_point: Option<(f32, f32)>,
    pub placement: AnchorPlacement,
    pub offset: f32,
    pub flip: bool,
    pub shift: bool,
    pub viewport_padding: f32,
    pub match_width: bool,
    pub min_width_from_anchor: bool,
}

impl PortalAnchorSpec {
    pub fn new(anchor_id: impl Into<String>, placement: AnchorPlacement) -> Self {
        Self {
            anchor_id: anchor_id.into(),
            anchor_point: None,
            placement,
            offset: 4.0,
            flip: true,
            shift: true,
            viewport_padding: 8.0,
            match_width: false,
            min_width_from_anchor: false,
        }
    }

    pub fn from_point(x: f32, y: f32, placement: AnchorPlacement) -> Self {
        Self {
            anchor_id: String::new(),
            anchor_point: Some((x, y)),
            placement,
            offset: 0.0,
            flip: true,
            shift: true,
            viewport_padding: 8.0,
            match_width: false,
            min_width_from_anchor: false,
        }
    }
}
