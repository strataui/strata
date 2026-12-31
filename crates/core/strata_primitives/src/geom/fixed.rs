use super::Rect;
use std::ops::{Add, Div, Mul, Sub};

/// Fixed-point 1/64th pixel scalar coordinate (Chromium Blink LayoutUnit parity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct LayoutUnit(pub i32);

impl LayoutUnit {
    pub const SCALE: f32 = 64.0;
    pub const ZERO: Self = Self(0);

    #[inline(always)]
    pub fn from_f32(val: f32) -> Self {
        Self((val * Self::SCALE).round() as i32)
    }

    #[inline(always)]
    pub fn to_f32(self) -> f32 {
        self.0 as f32 / Self::SCALE
    }

    /// Snaps coordinate to physical device grid based on Device Pixel Ratio (DPR).
    #[inline(always)]
    pub fn snap_to_device_grid(self, dpr: f32) -> f32 {
        let logical = self.to_f32();
        (logical * dpr).round() / dpr
    }

    /// Chromium border snapping formula: guarantees at least 1 physical pixel width.
    #[inline(always)]
    pub fn snap_border(self, dpr: f32) -> f32 {
        let physical = (self.to_f32() * dpr).round();
        if physical < 1.0 && self.0 > 0 {
            1.0 / dpr
        } else {
            physical / dpr
        }
    }
}

impl Add for LayoutUnit {
    type Output = Self;
    #[inline(always)]
    fn add(self, rhs: Self) -> Self::Output {
        Self(self.0 + rhs.0)
    }
}

impl Sub for LayoutUnit {
    type Output = Self;
    #[inline(always)]
    fn sub(self, rhs: Self) -> Self::Output {
        Self(self.0 - rhs.0)
    }
}

impl Mul<i32> for LayoutUnit {
    type Output = Self;
    #[inline(always)]
    fn mul(self, rhs: i32) -> Self::Output {
        Self(self.0 * rhs)
    }
}

impl Div<i32> for LayoutUnit {
    type Output = Self;
    #[inline(always)]
    fn div(self, rhs: i32) -> Self::Output {
        Self(self.0 / rhs)
    }
}

/// Cache-aligned 1/64th fixed-point integer layout rectangle.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct FixedRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl FixedRect {
    pub const ZERO: Self = Self {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };

    #[inline(always)]
    pub fn from_f32(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x: (x * LayoutUnit::SCALE).round() as i32,
            y: (y * LayoutUnit::SCALE).round() as i32,
            width: (width * LayoutUnit::SCALE).round() as i32,
            height: (height * LayoutUnit::SCALE).round() as i32,
        }
    }

    #[inline(always)]
    pub fn to_rect_f32(self) -> Rect<f32> {
        Rect::from_xywh(
            self.x as f32 / LayoutUnit::SCALE,
            self.y as f32 / LayoutUnit::SCALE,
            self.width as f32 / LayoutUnit::SCALE,
            self.height as f32 / LayoutUnit::SCALE,
        )
    }

    #[inline(always)]
    pub fn snap_to_grid(self, dpr: f32) -> Rect<f32> {
        let r = self.to_rect_f32();
        Rect::from_xywh(
            (r.origin.x * dpr).round() / dpr,
            (r.origin.y * dpr).round() / dpr,
            (r.size.width * dpr).round() / dpr,
            (r.size.height * dpr).round() / dpr,
        )
    }
}
