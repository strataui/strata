//! Unified 3D Engine: High-level Three.js ergonomics paired seamlessly with low-level Vulkan/OpenGL hardware pipelines.

#![allow(unused_variables)]

use crate::overlay3d::Overlay3D;
use std::collections::BTreeMap;
use strata_style::Color;

pub use crate::texture3d::{
    SamplerDesc, TextureData, TextureDesc, TextureId, TextureStore, UvTransform,
};

mod blueprint;
mod components;
mod material;
mod primitives;
mod retained_env;
mod retained_scene;
mod retained_scene_io;
mod retained_types;
mod scene;

pub use self::blueprint::*;
pub use self::components::*;
pub use self::material::*;
pub use self::primitives::*;
pub use self::retained_env::*;
pub use self::retained_scene::*;
pub use self::retained_types::*;
pub use self::scene::*;
