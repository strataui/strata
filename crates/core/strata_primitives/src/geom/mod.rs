//! Zero-dependency 2D geometry, subpixel snapping, and affine transformations.

mod fixed;
mod matrix4;
mod transform2d;
mod types;

pub use fixed::{FixedRect, LayoutUnit};
pub use matrix4::Matrix4x4;
pub use transform2d::Transform2D;
pub use types::{EdgeInsets, Point, Rect, Size};
