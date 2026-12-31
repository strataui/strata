//! CSS 2D and 3D transform operation, origin, and matrix composition types.

use super::{Dimension, Matrix4x4};

/// An individual CSS 2D or 3D transform operation.
#[derive(Debug, Clone, PartialEq)]
pub enum TransformOp {
    Translate(Dimension, Dimension),
    Translate3d(Dimension, Dimension, Dimension),
    Scale(f32, f32),
    Scale3d(f32, f32, f32),
    Rotate(f32), // Radians (around Z)
    RotateX(f32),
    RotateY(f32),
    RotateZ(f32),
    Rotate3d(f32, f32, f32, f32), // x, y, z, rad
    Skew(f32, f32),               // Radians (ax, ay)
    Perspective(f32),             // Pixels
    Matrix([f32; 6]),
    Matrix3d([f32; 16]),
}

impl TransformOp {
    /// Computes the 4x4 matrix for this individual transform operation given element size.
    pub fn to_matrix(&self, width: f32, height: f32) -> Matrix4x4 {
        match self {
            Self::Translate(dx, dy) => {
                let tx = match dx {
                    Dimension::Px(px) => *px,
                    Dimension::Percent(pct) => width * (pct / 100.0),
                    Dimension::Rem(rem) => rem * 16.0,
                    Dimension::Em(em) => em * 16.0,
                    _ => 0.0,
                };
                let ty = match dy {
                    Dimension::Px(px) => *px,
                    Dimension::Percent(pct) => height * (pct / 100.0),
                    Dimension::Rem(rem) => rem * 16.0,
                    Dimension::Em(em) => em * 16.0,
                    _ => 0.0,
                };
                Matrix4x4::translation(tx, ty, 0.0)
            }
            Self::Translate3d(dx, dy, dz) => {
                let tx = match dx {
                    Dimension::Px(px) => *px,
                    Dimension::Percent(pct) => width * (pct / 100.0),
                    Dimension::Rem(rem) => rem * 16.0,
                    Dimension::Em(em) => em * 16.0,
                    _ => 0.0,
                };
                let ty = match dy {
                    Dimension::Px(px) => *px,
                    Dimension::Percent(pct) => height * (pct / 100.0),
                    Dimension::Rem(rem) => rem * 16.0,
                    Dimension::Em(em) => em * 16.0,
                    _ => 0.0,
                };
                let tz = match dz {
                    Dimension::Px(px) => *px,
                    Dimension::Rem(rem) => rem * 16.0,
                    Dimension::Em(em) => em * 16.0,
                    _ => 0.0,
                };
                Matrix4x4::translation(tx, ty, tz)
            }
            Self::Scale(sx, sy) => Matrix4x4::scaling(*sx, *sy, 1.0),
            Self::Scale3d(sx, sy, sz) => Matrix4x4::scaling(*sx, *sy, *sz),
            Self::Rotate(rad) | Self::RotateZ(rad) => Matrix4x4::rotation_z(*rad),
            Self::RotateX(rad) => Matrix4x4::rotation_x(*rad),
            Self::RotateY(rad) => Matrix4x4::rotation_y(*rad),
            Self::Rotate3d(x, y, z, rad) => Matrix4x4::rotation_axis(*x, *y, *z, *rad),
            Self::Skew(ax, ay) => Matrix4x4::skew(*ax, *ay),
            Self::Perspective(d) => Matrix4x4::perspective(*d),
            Self::Matrix(m) => Matrix4x4::from_2d(m[0], m[1], m[2], m[3], m[4], m[5]),
            Self::Matrix3d(m) => Matrix4x4::from_array(*m),
        }
    }

    /// Returns the identity equivalent for this operation type per CSS Transitions.
    pub fn to_identity(&self) -> Self {
        match self {
            Self::Translate(..) => Self::Translate(Dimension::Px(0.0), Dimension::Px(0.0)),
            Self::Translate3d(..) => {
                Self::Translate3d(Dimension::Px(0.0), Dimension::Px(0.0), Dimension::Px(0.0))
            }
            Self::Scale(..) => Self::Scale(1.0, 1.0),
            Self::Scale3d(..) => Self::Scale3d(1.0, 1.0, 1.0),
            Self::Rotate(..) => Self::Rotate(0.0),
            Self::RotateX(..) => Self::RotateX(0.0),
            Self::RotateY(..) => Self::RotateY(0.0),
            Self::RotateZ(..) => Self::RotateZ(0.0),
            Self::Rotate3d(x, y, z, _) => Self::Rotate3d(*x, *y, *z, 0.0),
            Self::Skew(..) => Self::Skew(0.0, 0.0),
            Self::Perspective(d) => Self::Perspective(*d),
            Self::Matrix(..) => Self::Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            Self::Matrix3d(..) => Self::Matrix3d([
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ]),
        }
    }
}

/// The origin point around which transforms are applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformOrigin {
    pub x: Dimension,
    pub y: Dimension,
    pub z: f32,
}

impl Default for TransformOrigin {
    fn default() -> Self {
        Self {
            x: Dimension::Percent(50.0),
            y: Dimension::Percent(50.0),
            z: 0.0,
        }
    }
}

/// CSS transform-style property defining 3D rendering context hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransformStyle {
    #[default]
    Flat,
    Preserve3d,
}

/// CSS backface-visibility property determining if reverse side of 3D element is rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackfaceVisibility {
    #[default]
    Visible,
    Hidden,
}

/// Computes the composite 4x4 matrix for a list of transform operations relative to `origin`.
pub fn compute_transform_matrix(
    ops: &[TransformOp],
    width: f32,
    height: f32,
    origin: &TransformOrigin,
) -> Matrix4x4 {
    if ops.is_empty() {
        return Matrix4x4::identity();
    }

    let ox = match origin.x {
        Dimension::Px(px) => px,
        Dimension::Percent(pct) => width * (pct / 100.0),
        Dimension::Rem(rem) => rem * 16.0,
        Dimension::Em(em) => em * 16.0,
        _ => width * 0.5,
    };
    let oy = match origin.y {
        Dimension::Px(px) => px,
        Dimension::Percent(pct) => height * (pct / 100.0),
        Dimension::Rem(rem) => rem * 16.0,
        Dimension::Em(em) => em * 16.0,
        _ => height * 0.5,
    };
    let oz = origin.z;

    let t_origin = Matrix4x4::translation(ox, oy, oz);
    let t_origin_inv = Matrix4x4::translation(-ox, -oy, -oz);

    let mut combined_ops = Matrix4x4::identity();
    for op in ops {
        combined_ops = combined_ops.multiply(&op.to_matrix(width, height));
    }

    t_origin.multiply(&combined_ops).multiply(&t_origin_inv)
}
