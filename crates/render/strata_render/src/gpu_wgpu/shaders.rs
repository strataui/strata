//! Embedded WGSL shaders loaded from `shaders/*.wgsl` via `include_str!`.

pub(super) const SKY_WGSL: &str = include_str!("shaders/sky.wgsl");
pub(super) const STARS_WGSL: &str = include_str!("shaders/stars.wgsl");
pub(super) const TERRAIN_PULL_WGSL: &str = include_str!("shaders/terrain_pull.wgsl");
pub(super) const TERRAIN_SHADOW_WGSL: &str = include_str!("shaders/terrain_shadow.wgsl");
pub(super) const CLOUD_SHELL_WGSL: &str = include_str!("shaders/cloud_shell.wgsl");
pub(super) const DYNAMIC_MESH_WGSL: &str = include_str!("shaders/dynamic_mesh.wgsl");
pub(super) const GEO_OBJECT_WGSL: &str = include_str!("shaders/geo_object.wgsl");
pub(super) const GEO_SHADOW_WGSL: &str = include_str!("shaders/geo_shadow.wgsl");
pub(super) const PARTICLE_VOLUME_WGSL: &str = include_str!("shaders/particle_volume.wgsl");
pub(super) const OVERLAY_COMPOSITE_WGSL: &str = include_str!("shaders/overlay_composite.wgsl");
pub(super) const RETAINED_LINE_WGSL: &str = include_str!("shaders/retained_line.wgsl");
pub(super) const MSAA_DEPTH_RESOLVE_WGSL: &str = include_str!("shaders/msaa_depth_resolve.wgsl");
pub(super) const SUPERSAMPLE_RESOLVE_WGSL: &str = include_str!("shaders/supersample_resolve.wgsl");
pub(super) const CUSTOM_SHADER_WGSL_VS_PRELUDE: &str = include_str!("shaders/custom_shader_vs_prelude.wgsl");
