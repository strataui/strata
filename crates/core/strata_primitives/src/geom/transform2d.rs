use super::Point;

/// 2x3 Affine Transformation Matrix.
///
/// | a  c  tx |
/// | b  d  ty |
/// | 0  0  1  |
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform2D {
    pub a: f32,  // scale x / cos
    pub b: f32,  // shear y / sin
    pub c: f32,  // shear x / -sin
    pub d: f32,  // scale y / cos
    pub tx: f32, // translate x
    pub ty: f32, // translate y
}

impl Default for Transform2D {
    #[inline(always)]
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform2D {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    #[inline(always)]
    pub const fn translation(tx: f32, ty: f32) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx,
            ty,
        }
    }

    #[inline(always)]
    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            tx: 0.0,
            ty: 0.0,
        }
    }

    #[inline(always)]
    pub fn rotation(radians: f32) -> Self {
        let (sin, cos) = radians.sin_cos();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            tx: 0.0,
            ty: 0.0,
        }
    }

    #[inline(always)]
    pub fn transform_point(self, p: Point<f32>) -> Point<f32> {
        Point::new(
            self.a * p.x + self.c * p.y + self.tx,
            self.b * p.x + self.d * p.y + self.ty,
        )
    }

    /// Creates a 2D affine transform from standard W3C 6-parameter coefficients:
    /// `a` (scale x), `b` (shear y), `c` (shear x), `d` (scale y), `e` (translate x), `f` (translate y).
    #[inline(always)]
    pub const fn from_w3c(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) -> Self {
        Self {
            a,
            b,
            c,
            d,
            tx: e,
            ty: f,
        }
    }

    #[inline(always)]
    pub fn transform_xy(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.tx,
            self.b * x + self.d * y + self.ty,
        )
    }

    #[inline(always)]
    pub fn translate(&mut self, dx: f32, dy: f32) {
        *self = self.multiply(Self::translation(dx, dy));
    }

    #[inline(always)]
    pub fn scale_mut(&mut self, sx: f32, sy: f32) {
        *self = self.multiply(Self::scale(sx, sy));
    }

    #[inline(always)]
    pub fn rotate_mut(&mut self, radians: f32) {
        *self = self.multiply(Self::rotation(radians));
    }

    /// Concatenates this transform with another (`self * other`).
    pub fn multiply(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            tx: self.a * rhs.tx + self.c * rhs.ty + self.tx,
            ty: self.b * rhs.tx + self.d * rhs.ty + self.ty,
        }
    }

    /// Computes determinant of transformation.
    #[inline(always)]
    pub fn determinant(self) -> f32 {
        self.a * self.d - self.b * self.c
    }

    /// Inverts the affine transform if non-singular.
    pub fn inverse(self) -> Option<Self> {
        let det = self.determinant();
        if det.abs() < 1e-6 {
            return None;
        }
        let inv_det = 1.0 / det;
        Some(Self {
            a: self.d * inv_det,
            b: -self.b * inv_det,
            c: -self.c * inv_det,
            d: self.a * inv_det,
            tx: (self.c * self.ty - self.d * self.tx) * inv_det,
            ty: (self.b * self.tx - self.a * self.ty) * inv_det,
        })
    }
}
