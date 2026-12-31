//! Animatable property values and CSS interpolation functions.

use crate::types::{
    BorderRadius, BoxShadow, Color, Dimension, Display, EdgeInsets, TransformOp,
    TransitionBehavior, Visibility,
};

/// Strongly typed container for any animatable CSS property value.
#[derive(Debug, Clone, PartialEq)]
pub enum AnimatableValue {
    Color(Color),
    Dimension(Dimension),
    Number(f32),
    EdgeInsets(EdgeInsets<f32>),
    BorderRadius(BorderRadius),
    BoxShadow(Vec<BoxShadow>),
    Transform(Vec<TransformOp>),
    ClipPath(crate::effects::ClipPath),
    Display(Display),
    Visibility(Visibility),
    Discrete(String),
}

impl AnimatableValue {
    /// Linearly or discretely interpolates from `self` to `other` at progress `t` in `[0.0, 1.0]`.
    pub fn interpolate(&self, other: &Self, t: f32, behavior: TransitionBehavior) -> Self {
        match (self, other) {
            (Self::Color(c1), Self::Color(c2)) => Self::Color(interpolate_color(*c1, *c2, t)),
            (Self::Number(n1), Self::Number(n2)) => {
                Self::Number(n1 + (n2 - n1) * t.clamp(0.0, 1.0))
            }
            (Self::Dimension(d1), Self::Dimension(d2)) => {
                Self::Dimension(interpolate_dimension(d1, d2, t))
            }
            (Self::EdgeInsets(i1), Self::EdgeInsets(i2)) => {
                Self::EdgeInsets(interpolate_edge_insets(i1, i2, t))
            }
            (Self::BorderRadius(r1), Self::BorderRadius(r2)) => {
                Self::BorderRadius(interpolate_border_radius(r1, r2, t))
            }
            (Self::BoxShadow(s1), Self::BoxShadow(s2)) => {
                Self::BoxShadow(interpolate_box_shadow(s1, s2, t))
            }
            (Self::Transform(t1), Self::Transform(t2)) => {
                Self::Transform(interpolate_transform_ops(t1, t2, t))
            }
            (Self::ClipPath(cp1), Self::ClipPath(cp2)) => {
                Self::ClipPath(crate::effects::interpolate_clip_path(cp1, cp2, t))
            }
            (disc1, disc2) => {
                if behavior == TransitionBehavior::AllowDiscrete {
                    if t < 0.5 {
                        disc1.clone()
                    } else {
                        disc2.clone()
                    }
                } else {
                    disc2.clone()
                }
            }
        }
    }
}

/// Linearly interpolates between two RGBA colors with clamping.
pub fn interpolate_color(from: Color, to: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let (r1, g1, b1, a1) = from.to_f32();
    let (r2, g2, b2, a2) = to.to_f32();
    Color::from_f32(
        r1 + (r2 - r1) * t,
        g1 + (g2 - g1) * t,
        b1 + (b2 - b1) * t,
        a1 + (a2 - a1) * t,
    )
}

/// Linearly interpolates between two Dimensions if unit types match.
pub fn interpolate_dimension(from: &Dimension, to: &Dimension, t: f32) -> Dimension {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return *from;
    }
    if t >= 1.0 {
        return *to;
    }

    fn is_zero_dim(d: &Dimension) -> bool {
        matches!(
            d,
            Dimension::Px(v)
                | Dimension::Percent(v)
                | Dimension::Rem(v)
                | Dimension::Em(v)
                | Dimension::Vw(v)
                | Dimension::Vh(v)
                if *v == 0.0
        )
    }

    fn scale_dim(d: &Dimension, factor: f32) -> Option<Dimension> {
        Some(match *d {
            Dimension::Px(v) => Dimension::Px(v * factor),
            Dimension::Percent(v) => Dimension::Percent(v * factor),
            Dimension::Rem(v) => Dimension::Rem(v * factor),
            Dimension::Em(v) => Dimension::Em(v * factor),
            Dimension::Vw(v) => Dimension::Vw(v * factor),
            Dimension::Vh(v) => Dimension::Vh(v * factor),
            Dimension::Auto
            | Dimension::FitContent(_)
            | Dimension::MinContent
            | Dimension::MaxContent
            | Dimension::Calc(_) => {
                return None;
            }
        })
    }

    match (from, to) {
        (Dimension::Px(a), Dimension::Px(b)) => Dimension::Px(a + (b - a) * t),
        (Dimension::Percent(a), Dimension::Percent(b)) => Dimension::Percent(a + (b - a) * t),
        (Dimension::Rem(a), Dimension::Rem(b)) => Dimension::Rem(a + (b - a) * t),
        (Dimension::Em(a), Dimension::Em(b)) => Dimension::Em(a + (b - a) * t),
        (Dimension::Vw(a), Dimension::Vw(b)) => Dimension::Vw(a + (b - a) * t),
        (Dimension::Vh(a), Dimension::Vh(b)) => Dimension::Vh(a + (b - a) * t),
        (Dimension::Px(a), Dimension::Rem(b)) => Dimension::Px(a + (b * 16.0 - a) * t),
        (Dimension::Rem(a), Dimension::Px(b)) => {
            let a_px = a * 16.0;
            Dimension::Px(a_px + (b - a_px) * t)
        }
        _ if is_zero_dim(from) => scale_dim(to, t).unwrap_or(*from),
        _ if is_zero_dim(to) => scale_dim(from, 1.0 - t).unwrap_or(*to),
        _ => {
            if t < 0.5 {
                *from
            } else {
                *to
            }
        }
    }
}

/// Linearly interpolates 4-edge insets.
pub fn interpolate_edge_insets(
    from: &EdgeInsets<f32>,
    to: &EdgeInsets<f32>,
    t: f32,
) -> EdgeInsets<f32> {
    let t = t.clamp(0.0, 1.0);
    EdgeInsets {
        top: from.top + (to.top - from.top) * t,
        right: from.right + (to.right - from.right) * t,
        bottom: from.bottom + (to.bottom - from.bottom) * t,
        left: from.left + (to.left - from.left) * t,
    }
}

/// Linearly interpolates 4-corner border radius.
pub fn interpolate_border_radius(from: &BorderRadius, to: &BorderRadius, t: f32) -> BorderRadius {
    let t = t.clamp(0.0, 1.0);
    BorderRadius::new(
        from.top_left + (to.top_left - from.top_left) * t,
        from.top_right + (to.top_right - from.top_right) * t,
        from.bottom_right + (to.bottom_right - from.bottom_right) * t,
        from.bottom_left + (to.bottom_left - from.bottom_left) * t,
    )
}

/// Interpolates a list of box shadows per CSS Transitions specification.
pub fn interpolate_box_shadow(from: &[BoxShadow], to: &[BoxShadow], t: f32) -> Vec<BoxShadow> {
    let t = t.clamp(0.0, 1.0);
    let max_len = from.len().max(to.len());
    let mut result = Vec::with_capacity(max_len);

    for i in 0..max_len {
        let default_shadow = BoxShadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur_radius: 0.0,
            spread_radius: 0.0,
            color: Color::TRANSPARENT,
            inset: false,
        };
        let f = from.get(i).unwrap_or(&default_shadow);
        let tr = to.get(i).unwrap_or(&default_shadow);

        result.push(BoxShadow {
            offset_x: f.offset_x + (tr.offset_x - f.offset_x) * t,
            offset_y: f.offset_y + (tr.offset_y - f.offset_y) * t,
            blur_radius: (f.blur_radius + (tr.blur_radius - f.blur_radius) * t).max(0.0),
            spread_radius: f.spread_radius + (tr.spread_radius - f.spread_radius) * t,
            color: interpolate_color(f.color, tr.color, t),
            inset: if t < 0.5 { f.inset } else { tr.inset },
        });
    }

    result
}

/// Interpolates between two lists of transform operations per W3C CSS Transforms specification.
pub fn interpolate_transform_ops(
    from: &[TransformOp],
    to: &[TransformOp],
    t: f32,
) -> Vec<TransformOp> {
    let t = t.clamp(0.0, 1.0);
    if from.is_empty() && to.is_empty() {
        return Vec::new();
    }
    if from.is_empty() {
        // Expand from with identity operations matching to
        return to
            .iter()
            .map(|op| interpolate_single_transform_op(&op.to_identity(), op, t))
            .collect();
    }
    if to.is_empty() {
        // Expand to with identity operations matching from
        return from
            .iter()
            .map(|op| interpolate_single_transform_op(op, &op.to_identity(), t))
            .collect();
    }
    if from.len() == to.len() {
        let mut result = Vec::with_capacity(from.len());
        for (op1, op2) in from.iter().zip(to.iter()) {
            result.push(interpolate_single_transform_op(op1, op2, t));
        }
        return result;
    }
    // If lengths differ, compose each list into a combined matrix and interpolate decomposed parameters
    let mut mat1 = strata_primitives::geom::Matrix4x4::identity();
    for op in from {
        mat1 = mat1.multiply(&op.to_matrix(100.0, 100.0));
    }
    let mut mat2 = strata_primitives::geom::Matrix4x4::identity();
    for op in to {
        mat2 = mat2.multiply(&op.to_matrix(100.0, 100.0));
    }
    let m1_2d = [
        mat1.m[0], mat1.m[1], mat1.m[4], mat1.m[5], mat1.m[12], mat1.m[13],
    ];
    let m2_2d = [
        mat2.m[0], mat2.m[1], mat2.m[4], mat2.m[5], mat2.m[12], mat2.m[13],
    ];
    if let (Some(d1), Some(d2)) = (
        crate::matrix_decomp::Decomposed2d::from_matrix(m1_2d),
        crate::matrix_decomp::Decomposed2d::from_matrix(m2_2d),
    ) {
        let interpolated = d1.interpolate(&d2, t);
        vec![TransformOp::Matrix(interpolated.to_matrix())]
    } else if t < 0.5 {
        from.to_vec()
    } else {
        to.to_vec()
    }
}

/// Interpolates two individual transform operations if compatible.
pub fn interpolate_single_transform_op(
    from: &TransformOp,
    to: &TransformOp,
    t: f32,
) -> TransformOp {
    let t = t.clamp(0.0, 1.0);
    match (from, to) {
        (TransformOp::Translate(x1, y1), TransformOp::Translate(x2, y2)) => TransformOp::Translate(
            interpolate_dimension(x1, x2, t),
            interpolate_dimension(y1, y2, t),
        ),
        (TransformOp::Translate3d(x1, y1, z1), TransformOp::Translate3d(x2, y2, z2)) => {
            TransformOp::Translate3d(
                interpolate_dimension(x1, x2, t),
                interpolate_dimension(y1, y2, t),
                interpolate_dimension(z1, z2, t),
            )
        }
        (TransformOp::Scale(sx1, sy1), TransformOp::Scale(sx2, sy2)) => {
            TransformOp::Scale(sx1 + (sx2 - sx1) * t, sy1 + (sy2 - sy1) * t)
        }
        (TransformOp::Scale3d(sx1, sy1, sz1), TransformOp::Scale3d(sx2, sy2, sz2)) => {
            TransformOp::Scale3d(
                sx1 + (sx2 - sx1) * t,
                sy1 + (sy2 - sy1) * t,
                sz1 + (sz2 - sz1) * t,
            )
        }
        (TransformOp::Rotate(r1), TransformOp::Rotate(r2)) => {
            TransformOp::Rotate(r1 + (r2 - r1) * t)
        }
        (TransformOp::RotateX(r1), TransformOp::RotateX(r2)) => {
            TransformOp::RotateX(r1 + (r2 - r1) * t)
        }
        (TransformOp::RotateY(r1), TransformOp::RotateY(r2)) => {
            TransformOp::RotateY(r1 + (r2 - r1) * t)
        }
        (TransformOp::RotateZ(r1), TransformOp::RotateZ(r2)) => {
            TransformOp::RotateZ(r1 + (r2 - r1) * t)
        }
        (TransformOp::Rotate3d(x1, y1, z1, r1), TransformOp::Rotate3d(x2, y2, z2, r2)) => {
            if (x1 - x2).abs() < 1e-4 && (y1 - y2).abs() < 1e-4 && (z1 - z2).abs() < 1e-4 {
                TransformOp::Rotate3d(*x1, *y1, *z1, r1 + (r2 - r1) * t)
            } else if t < 0.5 {
                from.clone()
            } else {
                to.clone()
            }
        }
        (TransformOp::Skew(ax1, ay1), TransformOp::Skew(ax2, ay2)) => {
            TransformOp::Skew(ax1 + (ax2 - ax1) * t, ay1 + (ay2 - ay1) * t)
        }
        (TransformOp::Perspective(d1), TransformOp::Perspective(d2)) => {
            TransformOp::Perspective(d1 + (d2 - d1) * t)
        }
        (TransformOp::Matrix(m1), TransformOp::Matrix(m2)) => {
            if let (Some(d1), Some(d2)) = (
                crate::matrix_decomp::Decomposed2d::from_matrix(*m1),
                crate::matrix_decomp::Decomposed2d::from_matrix(*m2),
            ) {
                let interpolated = d1.interpolate(&d2, t);
                TransformOp::Matrix(interpolated.to_matrix())
            } else {
                let mut out = [0.0f32; 6];
                for i in 0..6 {
                    out[i] = m1[i] + (m2[i] - m1[i]) * t;
                }
                TransformOp::Matrix(out)
            }
        }
        (TransformOp::Matrix3d(m1), TransformOp::Matrix3d(m2)) => {
            let mut out = [0.0f32; 16];
            for i in 0..16 {
                out[i] = m1[i] + (m2[i] - m1[i]) * t;
            }
            TransformOp::Matrix3d(out)
        }
        _ => {
            let mat1 = from.to_matrix(100.0, 100.0);
            let mat2 = to.to_matrix(100.0, 100.0);
            let m1_2d = [
                mat1.m[0], mat1.m[1], mat1.m[4], mat1.m[5], mat1.m[12], mat1.m[13],
            ];
            let m2_2d = [
                mat2.m[0], mat2.m[1], mat2.m[4], mat2.m[5], mat2.m[12], mat2.m[13],
            ];
            if let (Some(d1), Some(d2)) = (
                crate::matrix_decomp::Decomposed2d::from_matrix(m1_2d),
                crate::matrix_decomp::Decomposed2d::from_matrix(m2_2d),
            ) {
                let interpolated = d1.interpolate(&d2, t);
                TransformOp::Matrix(interpolated.to_matrix())
            } else if t < 0.5 {
                from.clone()
            } else {
                to.clone()
            }
        }
    }
}
