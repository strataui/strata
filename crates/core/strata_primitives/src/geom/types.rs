use std::ops::{Add, Div, Mul, Neg, Sub};

/// 2D Cartesian Coordinate Point.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point<T = f32> {
    pub x: T,
    pub y: T,
}

impl<T> Point<T> {
    #[inline(always)]
    pub const fn new(x: T, y: T) -> Self {
        Self { x, y }
    }
}

impl Point<f32> {
    pub const ZERO: Self = Self::new(0.0, 0.0);

    #[inline(always)]
    pub fn distance_to(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }

    #[inline(always)]
    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    #[inline(always)]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
        }
    }
}

impl<T: Add<Output = T>> Add for Point<T> {
    type Output = Self;
    #[inline(always)]
    fn add(self, rhs: Self) -> Self::Output {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl<T: Sub<Output = T>> Sub for Point<T> {
    type Output = Self;
    #[inline(always)]
    fn sub(self, rhs: Self) -> Self::Output {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl<T: Mul<Output = T> + Copy> Mul<T> for Point<T> {
    type Output = Self;
    #[inline(always)]
    fn mul(self, rhs: T) -> Self::Output {
        Self::new(self.x * rhs, self.y * rhs)
    }
}

impl<T: Div<Output = T> + Copy> Div<T> for Point<T> {
    type Output = Self;
    #[inline(always)]
    fn div(self, rhs: T) -> Self::Output {
        Self::new(self.x / rhs, self.y / rhs)
    }
}

impl<T: Neg<Output = T>> Neg for Point<T> {
    type Output = Self;
    #[inline(always)]
    fn neg(self) -> Self::Output {
        Self::new(-self.x, -self.y)
    }
}

/// 2D Size Dimensions.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size<T = f32> {
    pub width: T,
    pub height: T,
}

impl<T> Size<T> {
    #[inline(always)]
    pub const fn new(width: T, height: T) -> Self {
        Self { width, height }
    }
}

impl Size<f32> {
    pub const ZERO: Self = Self::new(0.0, 0.0);

    #[inline(always)]
    pub fn is_empty(self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    #[inline(always)]
    pub fn aspect_ratio(self) -> f32 {
        if self.height == 0.0 {
            0.0
        } else {
            self.width / self.height
        }
    }

    #[inline(always)]
    pub fn clamp(self, min: Self, max: Self) -> Self {
        Self {
            width: self.width.clamp(min.width, max.width),
            height: self.height.clamp(min.height, max.height),
        }
    }
}

/// Axis-Aligned Bounding Box (AABB) Rectangle.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect<T = f32> {
    pub origin: Point<T>,
    pub size: Size<T>,
}

impl<T> Rect<T> {
    #[inline(always)]
    pub const fn new(origin: Point<T>, size: Size<T>) -> Self {
        Self { origin, size }
    }
}

impl Rect<f32> {
    pub const ZERO: Self = Self::new(Point::ZERO, Size::ZERO);

    #[inline(always)]
    pub const fn from_xywh(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            origin: Point::new(x, y),
            size: Size::new(width, height),
        }
    }

    #[inline(always)]
    pub fn x(self) -> f32 {
        self.origin.x
    }
    #[inline(always)]
    pub fn y(self) -> f32 {
        self.origin.y
    }
    #[inline(always)]
    pub fn width(self) -> f32 {
        self.size.width
    }
    #[inline(always)]
    pub fn height(self) -> f32 {
        self.size.height
    }

    #[inline(always)]
    pub fn min_x(self) -> f32 {
        self.origin.x
    }
    #[inline(always)]
    pub fn max_x(self) -> f32 {
        self.origin.x + self.size.width
    }
    #[inline(always)]
    pub fn min_y(self) -> f32 {
        self.origin.y
    }
    #[inline(always)]
    pub fn max_y(self) -> f32 {
        self.origin.y + self.size.height
    }

    #[inline(always)]
    pub fn contains_point(self, p: Point<f32>) -> bool {
        p.x >= self.min_x() && p.x <= self.max_x() && p.y >= self.min_y() && p.y <= self.max_y()
    }

    #[inline(always)]
    pub fn intersects(self, other: Self) -> bool {
        self.min_x() < other.max_x()
            && self.max_x() > other.min_x()
            && self.min_y() < other.max_y()
            && self.max_y() > other.min_y()
    }

    /// Computes intersection rect with another rectangle.
    pub fn intersection(self, other: Self) -> Option<Self> {
        let x0 = self.min_x().max(other.min_x());
        let y0 = self.min_y().max(other.min_y());
        let x1 = self.max_x().min(other.max_x());
        let y1 = self.max_y().min(other.max_y());

        if x1 > x0 && y1 > y0 {
            Some(Self::from_xywh(x0, y0, x1 - x0, y1 - y0))
        } else {
            None
        }
    }

    /// Computes minimal bounding rect containing both rectangles.
    pub fn union(self, other: Self) -> Self {
        if self.size.is_empty() {
            return other;
        }
        if other.size.is_empty() {
            return self;
        }

        let x0 = self.min_x().min(other.min_x());
        let y0 = self.min_y().min(other.min_y());
        let x1 = self.max_x().max(other.max_x());
        let y1 = self.max_y().max(other.max_y());

        Self::from_xywh(x0, y0, x1 - x0, y1 - y0)
    }

    /// Deflates rectangle by insets (e.g. for padding/borders).
    #[inline(always)]
    pub fn deflate(self, insets: EdgeInsets<f32>) -> Self {
        Self::from_xywh(
            self.origin.x + insets.left,
            self.origin.y + insets.top,
            (self.size.width - insets.left - insets.right).max(0.0),
            (self.size.height - insets.top - insets.bottom).max(0.0),
        )
    }

    /// Inflates rectangle by insets (e.g. for margins/hit-testing).
    #[inline(always)]
    pub fn inflate(self, insets: EdgeInsets<f32>) -> Self {
        Self::from_xywh(
            self.origin.x - insets.left,
            self.origin.y - insets.top,
            self.size.width + insets.left + insets.right,
            self.size.height + insets.top + insets.bottom,
        )
    }
}

/// 4-Directional Insets (Padding, Margin, Border widths, Safe Areas).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeInsets<T = f32> {
    pub top: T,
    pub right: T,
    pub bottom: T,
    pub left: T,
}

impl<T> EdgeInsets<T> {
    #[inline(always)]
    pub const fn new(top: T, right: T, bottom: T, left: T) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

impl<T: Clone> EdgeInsets<T> {
    #[inline(always)]
    pub fn all(value: T) -> Self {
        Self {
            top: value.clone(),
            right: value.clone(),
            bottom: value.clone(),
            left: value,
        }
    }

    #[inline(always)]
    pub fn symmetric(vertical: T, horizontal: T) -> Self {
        Self {
            top: vertical.clone(),
            right: horizontal.clone(),
            bottom: vertical,
            left: horizontal,
        }
    }
}

impl EdgeInsets<f32> {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0, 0.0);

    #[inline(always)]
    pub fn horizontal(self) -> f32 {
        self.left + self.right
    }
    #[inline(always)]
    pub fn vertical(self) -> f32 {
        self.top + self.bottom
    }
}
