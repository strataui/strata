//! Hardware-accelerated `wgpu` 3D renderer with double-single RTE precision and
//! single-draw-call programmable vertex pulling for planetary/terrain tile pyramids.

use crate::scene3d::{
    AlphaMode3D, Background3D, Camera3D, Geometry3D, Light3D, Material3D, OffscreenRenderOptions,
    OffscreenRgbaImage, RetainedCameraUniforms, RetainedEnvironmentAssets, RetainedGeoInstance,
    RetainedLineBatch, RetainedLineVertex, RetainedMeshAsset, RetainedOceanSurface,
    RetainedParticleBillboard, RetainedParticleLayer, RetainedParticleSprite, RetainedScene3D,
    RetainedStar, RetainedTerrainFrame, RetainedTileMesh, RetainedTileTexture, RteTileVertex,
    Scene3D, ShaderSource, TileKeyId,
};
use bytemuck::{Pod, Zeroable};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
pub use wgpu::TextureFormat;

#[inline]
fn gpu_perf_logging_enabled() -> bool {
    static PERF_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PERF_ENABLED.get_or_init(|| std::env::var_os("STRATA_PERF_LOG").is_some())
}

/// Default maximum new tile textures uploaded to the GPU atlas per frame during continuous flight.
pub const DEFAULT_TEXTURE_UPLOAD_BUDGET: usize = 512;
/// Default maximum new tile meshes copied to the GPU storage slab per frame.
pub const DEFAULT_MESH_UPLOAD_BUDGET: usize = 512;
/// Standard terrain imagery tile dimension in the GPU `Texture2DArray` atlas.
pub const ATLAS_TILE_SIZE: u32 = 256;
/// Maximum imagery layers pre-allocated in the GPU `Texture2DArray` atlas.
pub const MAX_ATLAS_LAYERS: u32 = 1024;

/// Splits a 64-bit float into `(hi, lo)` 32-bit floats for GPU double-single emulation.
#[inline]
pub fn split_f64_to_f32(v: f64) -> (f32, f32) {
    let hi = v as f32;
    let lo = (v - hi as f64) as f32;
    (hi, lo)
}

fn transpose_mat4(m: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    [
        [m[0][0], m[1][0], m[2][0], m[3][0]],
        [m[0][1], m[1][1], m[2][1], m[3][1]],
        [m[0][2], m[1][2], m[2][2], m[3][2]],
        [m[0][3], m[1][3], m[2][3], m[3][3]],
    ]
}

fn invert_mat4(m: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let a = [
        m[0][0] as f64,
        m[0][1] as f64,
        m[0][2] as f64,
        m[0][3] as f64,
        m[1][0] as f64,
        m[1][1] as f64,
        m[1][2] as f64,
        m[1][3] as f64,
        m[2][0] as f64,
        m[2][1] as f64,
        m[2][2] as f64,
        m[2][3] as f64,
        m[3][0] as f64,
        m[3][1] as f64,
        m[3][2] as f64,
        m[3][3] as f64,
    ];
    let mut inv = [0.0f64; 16];
    inv[0] = a[5] * a[10] * a[15] - a[5] * a[11] * a[14] - a[9] * a[6] * a[15]
        + a[9] * a[7] * a[14]
        + a[13] * a[6] * a[11]
        - a[13] * a[7] * a[10];
    inv[4] = -a[4] * a[10] * a[15] + a[4] * a[11] * a[14] + a[8] * a[6] * a[15]
        - a[8] * a[7] * a[14]
        - a[12] * a[6] * a[11]
        + a[12] * a[7] * a[10];
    inv[8] = a[4] * a[9] * a[15] - a[4] * a[11] * a[13] - a[8] * a[5] * a[15]
        + a[8] * a[7] * a[13]
        + a[12] * a[5] * a[11]
        - a[12] * a[7] * a[9];
    inv[12] = -a[4] * a[9] * a[14] + a[4] * a[10] * a[13] + a[8] * a[5] * a[14]
        - a[8] * a[6] * a[13]
        - a[12] * a[5] * a[10]
        + a[12] * a[6] * a[9];
    inv[1] = -a[1] * a[10] * a[15] + a[1] * a[11] * a[14] + a[9] * a[2] * a[15]
        - a[9] * a[3] * a[14]
        - a[13] * a[2] * a[11]
        + a[13] * a[3] * a[10];
    inv[5] = a[0] * a[10] * a[15] - a[0] * a[11] * a[14] - a[8] * a[2] * a[15]
        + a[8] * a[3] * a[14]
        + a[12] * a[2] * a[11]
        - a[12] * a[3] * a[10];
    inv[9] = -a[0] * a[9] * a[15] + a[0] * a[11] * a[13] + a[8] * a[1] * a[15]
        - a[8] * a[3] * a[13]
        - a[12] * a[1] * a[11]
        + a[12] * a[3] * a[9];
    inv[13] = a[0] * a[9] * a[14] - a[0] * a[10] * a[13] - a[8] * a[1] * a[14]
        + a[8] * a[2] * a[13]
        + a[12] * a[1] * a[10]
        - a[12] * a[2] * a[9];
    inv[2] = a[1] * a[6] * a[15] - a[1] * a[7] * a[14] - a[5] * a[2] * a[15]
        + a[5] * a[3] * a[14]
        + a[13] * a[2] * a[7]
        - a[13] * a[3] * a[6];
    inv[6] = -a[0] * a[6] * a[15] + a[0] * a[7] * a[14] + a[4] * a[2] * a[15]
        - a[4] * a[3] * a[14]
        - a[12] * a[2] * a[7]
        + a[12] * a[3] * a[6];
    inv[10] = a[0] * a[5] * a[15] - a[0] * a[7] * a[13] - a[4] * a[1] * a[15]
        + a[4] * a[3] * a[13]
        + a[12] * a[1] * a[7]
        - a[12] * a[3] * a[5];
    inv[14] = -a[0] * a[5] * a[14] + a[0] * a[6] * a[13] + a[4] * a[1] * a[14]
        - a[4] * a[2] * a[13]
        - a[12] * a[1] * a[6]
        + a[12] * a[2] * a[5];
    inv[3] = -a[1] * a[6] * a[11] + a[1] * a[7] * a[10] + a[5] * a[2] * a[11]
        - a[5] * a[3] * a[10]
        - a[9] * a[2] * a[7]
        + a[9] * a[3] * a[6];
    inv[7] = a[0] * a[6] * a[11] - a[0] * a[7] * a[10] - a[4] * a[2] * a[11]
        + a[4] * a[3] * a[10]
        + a[8] * a[2] * a[7]
        - a[8] * a[3] * a[6];
    inv[11] = -a[0] * a[5] * a[11] + a[0] * a[7] * a[9] + a[4] * a[1] * a[11]
        - a[4] * a[3] * a[9]
        - a[8] * a[1] * a[7]
        + a[8] * a[3] * a[5];
    inv[15] = a[0] * a[5] * a[10] - a[0] * a[6] * a[9] - a[4] * a[1] * a[10]
        + a[4] * a[2] * a[9]
        + a[8] * a[1] * a[6]
        - a[8] * a[2] * a[5];

    let det = a[0] * inv[0] + a[1] * inv[4] + a[2] * inv[8] + a[3] * inv[12];
    if det.abs() < 1e-24 {
        return [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
    }
    let inv_det = 1.0 / det;
    let mut out = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] = (inv[c * 4 + r] * inv_det) as f32;
        }
    }
    out
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuCameraUniforms {
    view_proj_rte: [[f32; 4]; 4],
    inv_view_proj_rte: [[f32; 4]; 4],
    ecef_from_icrf: [[f32; 4]; 4],
    icrf_from_ecef: [[f32; 4]; 4],
    light_view_proj_rte: [[f32; 4]; 4],
    eye_high: [f32; 4],
    eye_low: [f32; 4],
    sun_dir: [f32; 4],       // xyz = sun dir, w = sun_visible (0/1)
    sun_color: [f32; 4],     // rgb = color, w = sun_angular_radius_rad
    ambient_color: [f32; 4], // rgb = ambient, w = stars_intensity (0 when off)
    sky_top: [f32; 4],
    sky_bottom: [f32; 4],
    moon_dir: [f32; 4],           // xyz = moon dir, w = moon_visible (0/1)
    env_params: [f32; 4], // x = day_night_strength, y = city_lights_intensity, z = local_25d_blend, w = moon_angular_radius_rad
    cloud_params: [f32; 4], // x = cloud_layer_opacity, y = cloud_lon_offset_rad, z = time_s, w = space_sky_enabled (0/1)
    viewport_wh: [f32; 4],  // x = w, y = h, z = skybox_intensity, w = local_cloud_opacity
    atmo_25d_params: [f32; 4], // x = realistic_25d_sky, y = night_stars_25d, z = terrain_25d_lighting, w = terrain_25d_shadows
    weather_opt_params: [f32; 4], // x = weather_darkness, y = weather_cloud_cover, z = weather_haze, w = shadow_radius_m
    cloud_tint_params: [f32; 4],  // xyz = cloud_tint_rgb, w = cloud_25d_cover_boost
    view_flags: [f32; 4],         // x = map_2d_morph (0..1), yzw = reserved
}

fn dot3_f64(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3_f64(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3_f64(a: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    let l = dot3_f64(a, a).sqrt();
    if l > 1e-9 {
        [a[0] / l, a[1] / l, a[2] / l]
    } else {
        fallback
    }
}

/// Light-space orthographic shadow frustum and basis used for CPU shadow-frustum culling.
#[derive(Clone, Copy)]
struct ShadowLightFrustum {
    light_vp_rte: [[f32; 4]; 4],
    shadow_radius_m: f32,
    depth_half_m: f64,
    active: bool,
    l_right: [f64; 3],
    l_up: [f64; 3],
    sun: [f64; 3],
    world_center_l: [f64; 3],
}

impl ShadowLightFrustum {
    fn inactive() -> Self {
        Self {
            light_vp_rte: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            shadow_radius_m: 0.0,
            depth_half_m: 0.0,
            active: false,
            l_right: [1.0, 0.0, 0.0],
            l_up: [0.0, 1.0, 0.0],
            sun: [0.0, 0.0, 1.0],
            world_center_l: [0.0; 3],
        }
    }

    /// Returns `true` iff a terrain tile centered at `center_ecef` with bounding sphere
    /// radius `tile_radius_m` overlaps this orthographic shadow frustum AND is small enough
    /// relative to `shadow_radius_m` not to trigger GPU hardware guard-band clipping stalls.
    #[inline]
    fn tile_intersects_shadow_frustum(&self, center_ecef: [f64; 3], tile_radius_m: f32) -> bool {
        if !self.active {
            return false;
        }
        let r = if tile_radius_m.is_finite() && tile_radius_m > 0.0 {
            tile_radius_m as f64
        } else {
            0.0
        };
        let radius = self.shadow_radius_m as f64;
        // Skip giant coarse horizon / back-of-globe tiles (100–10,000 km) whose triangles
        // project to ±5,000–±25,000 shadow NDC and trigger severe GPU guard-band clipping stalls.
        if r > radius * 12.0 {
            return false;
        }
        let lx = dot3_f64(center_ecef, self.l_right) - self.world_center_l[0];
        if lx.abs() > radius + r {
            return false;
        }
        let ly = dot3_f64(center_ecef, self.l_up) - self.world_center_l[1];
        if ly.abs() > radius + r {
            return false;
        }
        let lz = dot3_f64(center_ecef, self.sun) - self.world_center_l[2];
        lz.abs() <= self.depth_half_m + r
    }
}

/// Computes a texel-snapped RTE orthographic directional shadow frustum (`ShadowLightFrustum`)
/// framing visible mountains and 3D objects around the camera.
fn compute_shadow_light_vp_rte(
    cam: &RetainedCameraUniforms,
    shadow_map_size: u32,
) -> ShadowLightFrustum {
    if cam.terrain_25d_shadows <= 0.001 || cam.local_25d_blend <= 0.02 {
        return ShadowLightFrustum::inactive();
    }

    let sun = norm3_f64(
        [
            cam.sun_dir[0] as f64,
            cam.sun_dir[1] as f64,
            cam.sun_dir[2] as f64,
        ],
        [0.0, 0.0, 1.0],
    );
    let eye = cam.eye_ecef;
    let eye_r = dot3_f64(eye, eye).sqrt();
    let (eye_up, eye_alt, is_planet) = if eye_r > 1_000_000.0 {
        (
            [eye[0] / eye_r, eye[1] / eye_r, eye[2] / eye_r],
            (eye_r - 6_378_137.0).max(30.0),
            true,
        )
    } else {
        // Local scene: derive altitude strictly from vertical elevation rather than radial distance
        // from world origin so translating horizontally across a large local scene keeps crisp shadows.
        ([0.0, 1.0, 0.0], eye[1].abs().max(15.0), false)
    };

    let sun_elev = dot3_f64(sun, eye_up);
    if sun_elev <= 0.025 {
        return ShadowLightFrustum::inactive();
    }

    // Clamp grazing light angle slightly when constructing the shadow ortho box so distant peaks still fit cleanly.
    let radius = if cam.shadow_radius_override_m.is_finite() && cam.shadow_radius_override_m > 0.0 {
        (cam.shadow_radius_override_m as f64).clamp(1.0, 100_000.0)
    } else if is_planet {
        (eye_alt * 3.8).clamp(380.0, 28_000.0)
    } else {
        (eye_alt * 3.0).clamp(40.0, 1_000.0)
    };
    let depth_half = (radius * 2.4).max(if is_planet { 14_000.0 } else { 200.0 });

    // Camera forward vector in world space is `-row2(view_rot)` (column-major: row 2 = [view_rot[0][2], view_rot[1][2], view_rot[2][2]]).
    let cam_fwd = norm3_f64(
        [
            -(cam.view_rot[0][2] as f64),
            -(cam.view_rot[1][2] as f64),
            -(cam.view_rot[2][2] as f64),
        ],
        [0.0, 0.0, -1.0],
    );
    let fwd_dot_up = dot3_f64(cam_fwd, eye_up);
    let fwd_horiz = norm3_f64(
        [
            cam_fwd[0] - eye_up[0] * fwd_dot_up,
            cam_fwd[1] - eye_up[1] * fwd_dot_up,
            cam_fwd[2] - eye_up[2] * fwd_dot_up,
        ],
        [1.0, 0.0, 0.0],
    );

    // Center shadow frustum slightly ahead of camera and down toward ground relief.
    let fwd_shift = radius * 0.36;
    let down_shift = if is_planet {
        eye_alt.min(radius * 0.65)
    } else {
        eye_alt * 0.5
    };
    let center_rel = [
        fwd_horiz[0] * fwd_shift - eye_up[0] * down_shift,
        fwd_horiz[1] * fwd_shift - eye_up[1] * down_shift,
        fwd_horiz[2] * fwd_shift - eye_up[2] * down_shift,
    ];

    // Orthonormal light basis: l_right, l_up perpendicular to sun direction.
    let ref_up = if dot3_f64(sun, eye_up).abs() > 0.96 {
        fwd_horiz
    } else {
        eye_up
    };
    let l_right = norm3_f64(cross3_f64(ref_up, sun), [1.0, 0.0, 0.0]);
    let l_up = norm3_f64(cross3_f64(sun, l_right), [0.0, 1.0, 0.0]);

    // Snap world shadow center in light space to texel increments to prevent shimmer while panning.
    let world_center = [
        eye[0] + center_rel[0],
        eye[1] + center_rel[1],
        eye[2] + center_rel[2],
    ];
    let texel_size = (2.0 * radius) / (shadow_map_size.clamp(512, 4096) as f64);
    let cx_l = (dot3_f64(world_center, l_right) / texel_size).floor() * texel_size;
    let cy_l = (dot3_f64(world_center, l_up) / texel_size).floor() * texel_size;
    let cz_l = dot3_f64(world_center, sun);

    let eye_x_l = dot3_f64(eye, l_right);
    let eye_y_l = dot3_f64(eye, l_up);
    let eye_z_l = dot3_f64(eye, sun);

    let dx = eye_x_l - cx_l;
    let dy = eye_y_l - cy_l;
    let dz = eye_z_l - cz_l;

    // Map world_rel -> light NDC:
    // ndc_x = (dot(world_rel, l_right) + dx) / radius
    // ndc_y = (dot(world_rel, l_up) + dy) / radius
    // ndc_z = 0.5 - (dot(world_rel, sun) + dz) / (2 * depth_half)  (closer to sun = smaller depth in [0, 1])
    let sx = 1.0 / radius;
    let sy = 1.0 / radius;
    let sz = -0.5 / depth_half;

    let mat = [
        [
            (l_right[0] * sx) as f32,
            (l_up[0] * sy) as f32,
            (sun[0] * sz) as f32,
            0.0,
        ],
        [
            (l_right[1] * sx) as f32,
            (l_up[1] * sy) as f32,
            (sun[1] * sz) as f32,
            0.0,
        ],
        [
            (l_right[2] * sx) as f32,
            (l_up[2] * sy) as f32,
            (sun[2] * sz) as f32,
            0.0,
        ],
        [
            (dx * sx) as f32,
            (dy * sy) as f32,
            (0.5 + dz * sz) as f32,
            1.0,
        ],
    ];
    ShadowLightFrustum {
        light_vp_rte: mat,
        shadow_radius_m: radius as f32,
        depth_half_m: depth_half,
        active: true,
        l_right,
        l_up,
        sun,
        world_center_l: [cx_l, cy_l, cz_l],
    }
}

impl GpuCameraUniforms {
    fn from_retained(
        cam: &RetainedCameraUniforms,
        viewport_w: f32,
        viewport_h: f32,
        light_view_proj_rte: [[f32; 4]; 4],
        shadow_radius_m: f32,
        shadows_active: bool,
    ) -> Self {
        let (ex_hi, ex_lo) = split_f64_to_f32(cam.eye_ecef[0]);
        let (ey_hi, ey_lo) = split_f64_to_f32(cam.eye_ecef[1]);
        let (ez_hi, ez_lo) = split_f64_to_f32(cam.eye_ecef[2]);
        let (sky_top, sky_bottom) = match cam.background {
            Background3D::Transparent => ([0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0]),
            Background3D::Solid(c) => {
                let rgba = [c.r(), c.g(), c.b(), c.a()];
                (rgba, rgba)
            }
            Background3D::VerticalGradient { top, bottom } => (
                [top.r(), top.g(), top.b(), top.a()],
                [bottom.r(), bottom.g(), bottom.b(), bottom.a()],
            ),
        };
        let inv_vp = invert_mat4(cam.view_proj_rte);
        let icrf_from_ecef = transpose_mat4(cam.ecef_from_icrf);
        let space_sky = if cam.stars_visible
            || cam.sun_visible
            || cam.moon_visible
            || cam.realistic_25d_sky > 0.001
            || (cam.map_2d_morph > 0.001 && !matches!(cam.background, Background3D::Solid(_)))
        {
            1.0
        } else if matches!(cam.background, Background3D::Solid(_)) {
            2.0
        } else {
            0.0
        };
        let stars_eff = if cam.stars_visible {
            cam.stars_intensity.max(0.0)
        } else {
            0.0
        };
        let shadow_strength = if shadows_active {
            cam.terrain_25d_shadows.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            view_proj_rte: cam.view_proj_rte,
            inv_view_proj_rte: inv_vp,
            ecef_from_icrf: cam.ecef_from_icrf,
            icrf_from_ecef,
            light_view_proj_rte,
            eye_high: [ex_hi, ey_hi, ez_hi, 0.0],
            eye_low: [ex_lo, ey_lo, ez_lo, 0.0],
            sun_dir: [
                cam.sun_dir[0],
                cam.sun_dir[1],
                cam.sun_dir[2],
                if cam.sun_visible { 1.0 } else { 0.0 },
            ],
            sun_color: [
                cam.sun_color[0],
                cam.sun_color[1],
                cam.sun_color[2],
                cam.sun_angular_radius_rad,
            ],
            ambient_color: [
                cam.ambient_color[0],
                cam.ambient_color[1],
                cam.ambient_color[2],
                stars_eff,
            ],
            sky_top,
            sky_bottom,
            moon_dir: [
                cam.moon_dir[0],
                cam.moon_dir[1],
                cam.moon_dir[2],
                if cam.moon_visible { 1.0 } else { 0.0 },
            ],
            env_params: [
                cam.day_night_strength,
                cam.city_lights_intensity,
                cam.local_25d_blend,
                cam.moon_angular_radius_rad,
            ],
            cloud_params: [
                cam.cloud_layer_opacity,
                cam.cloud_lon_offset_rad,
                cam.time_s,
                space_sky,
            ],
            viewport_wh: [
                viewport_w.max(1.0),
                viewport_h.max(1.0),
                cam.skybox_intensity.max(0.0),
                cam.local_cloud_opacity.max(0.0),
            ],
            atmo_25d_params: [
                cam.realistic_25d_sky.clamp(0.0, 1.0),
                cam.night_stars_25d.clamp(0.0, 1.0),
                cam.terrain_25d_lighting.clamp(0.0, 1.0),
                shadow_strength,
            ],
            weather_opt_params: [
                cam.weather_darkness.clamp(0.0, 1.0),
                cam.weather_cloud_cover.clamp(0.0, 1.0),
                cam.weather_haze.clamp(0.0, 1.0),
                shadow_radius_m.max(0.0),
            ],
            cloud_tint_params: [
                cam.cloud_tint_rgb[0].clamp(0.0, 2.0),
                cam.cloud_tint_rgb[1].clamp(0.0, 2.0),
                cam.cloud_tint_rgb[2].clamp(0.0, 2.0),
                cam.cloud_25d_cover_boost.clamp(0.0, 1.0),
            ],
            view_flags: [cam.map_2d_morph.clamp(0.0, 1.0), 0.0, 0.0, 0.0],
        }
    }
}

const OCEAN_WORLD_NOISE_PERIOD_M: f64 = 65_536.0;
const OCEAN_OCTAVE_ANGS: [f64; 8] = [0.04, -0.26, 0.42, -0.58, 0.77, -0.86, 0.21, -0.41];
const OCEAN_OCTAVE_WLS: [f64; 8] = [151.0, 97.0, 61.0, 38.0, 23.5, 13.7, 7.9, 4.3];
const OCEAN_OCTAVE_PHASES: [f64; 8] = [0.37, 2.18, 4.91, 1.09, 3.64, 5.47, 2.71, 0.83];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuOceanUniforms {
    origin_high: [f32; 4], // xyz = split high f32 of ocean origin_ecef, w = enabled (0/1)
    origin_low: [f32; 4],  // xyz = split low f32 of ocean origin_ecef, w = alt_fade
    basis_east: [f32; 4],  // xyz = local ENU east, w = wave_strength
    basis_north: [f32; 4], // xyz = local ENU north, w = wave_scale
    basis_up: [f32; 4],    // xyz = local ENU up, w = glint_intensity
    train_a: [f32; 4],     // x = dir_e, y = dir_n, z = wind_speed_mps, w = phase_time_s
    train_b: [f32; 4],     // x = dir_e, y = dir_n, z = wind_speed_mps, w = phase_time_s
    blend_params: [f32; 4], // x = weight_a, y = weight_b, z = opacity, w = coastal_shoaling (0/1)
    coastal_params: [f32; 4], // x = shoaling_range_m, y = sdf_half_span_m, z = sdf_center_e, w = sdf_center_n
    world_meta: [f32; 4], // x = wx mod P, y = wy mod P, z = origin_lat_rad, w = east_scale_25d (<0 => disabled)
    train_a_phases0: [f32; 4], // f64-reduced base phases for train_a octaves 0..4 in [0, TAU)
    train_a_phases1: [f32; 4], // f64-reduced base phases for train_a octaves 4..8 in [0, TAU)
    train_b_phases0: [f32; 4], // f64-reduced base phases for train_b octaves 0..4 in [0, TAU)
    train_b_phases1: [f32; 4], // f64-reduced base phases for train_b octaves 4..8 in [0, TAU)
}

impl GpuOceanUniforms {
    fn compute_train_base_phases(
        dir_en: [f64; 2],
        wind_speed_mps: f64,
        phase_time_s: f64,
        wave_scale: f64,
        world_origin_merc_m: [f64; 2],
    ) -> ([f32; 4], [f32; 4]) {
        let len_wind = 0.48 + (1.72 - 0.48) * (wind_speed_mps / 18.0).clamp(0.0, 1.3);
        let ws = wave_scale.max(0.15);
        let perp0 = [-dir_en[1], dir_en[0]];
        let wx = world_origin_merc_m[0];
        let wy = world_origin_merc_m[1];
        let mut p = [0.0f32; 8];
        for i in 0..8 {
            let wl = ((OCEAN_OCTAVE_WLS[i] * len_wind) / ws).max(1.4);
            let k = std::f64::consts::TAU / wl;
            let omega = (9.81 * k).sqrt();
            let (sa, ca) = OCEAN_OCTAVE_ANGS[i].sin_cos();
            let dx = dir_en[0] * ca + perp0[0] * sa;
            let dy = dir_en[1] * ca + perp0[1] * sa;
            let base = (dx * wx + dy * wy) * k - omega * phase_time_s + OCEAN_OCTAVE_PHASES[i];
            p[i] = base.rem_euclid(std::f64::consts::TAU) as f32;
        }
        ([p[0], p[1], p[2], p[3]], [p[4], p[5], p[6], p[7]])
    }

    fn disabled() -> Self {
        Self {
            origin_high: [0.0; 4],
            origin_low: [0.0; 4],
            basis_east: [1.0, 0.0, 0.0, 0.0],
            basis_north: [0.0, 1.0, 0.0, 1.0],
            basis_up: [0.0, 0.0, 1.0, 1.0],
            train_a: [1.0, 0.0, 8.0, 0.0],
            train_b: [1.0, 0.0, 8.0, 0.0],
            blend_params: [1.0, 0.0, 0.0, 0.0],
            coastal_params: [360.0, 1_500.0, 0.0, 0.0],
            world_meta: [0.0, 0.0, 0.0, -1.0],
            train_a_phases0: [0.0; 4],
            train_a_phases1: [0.0; 4],
            train_b_phases0: [0.0; 4],
            train_b_phases1: [0.0; 4],
        }
    }

    fn from_retained(ocean: &RetainedOceanSurface, has_sdf_tex: bool) -> Self {
        if !ocean.enabled || ocean.alt_fade <= 0.002 || ocean.opacity <= 0.002 {
            return Self::disabled();
        }
        let (ox_hi, ox_lo) = split_f64_to_f32(ocean.origin_ecef[0]);
        let (oy_hi, oy_lo) = split_f64_to_f32(ocean.origin_ecef[1]);
        let (oz_hi, oz_lo) = split_f64_to_f32(ocean.origin_ecef[2]);
        let norm2_f64 = |v: [f32; 2]| -> [f64; 2] {
            let vx = v[0] as f64;
            let vy = v[1] as f64;
            let l = (vx * vx + vy * vy).sqrt();
            if l > 1e-6 {
                [vx / l, vy / l]
            } else {
                [1.0, 0.0]
            }
        };
        let da64 = norm2_f64(ocean.train_a.dir_en);
        let db64 = norm2_f64(ocean.train_b.dir_en);
        let da = [da64[0] as f32, da64[1] as f32];
        let db = [db64[0] as f32, db64[1] as f32];
        let wave_scale = ocean.wave_scale.clamp(0.15, 6.0);
        let speed_a = ocean.train_a.wind_speed_mps.clamp(0.2, 60.0);
        let speed_b = ocean.train_b.wind_speed_mps.clamp(0.2, 60.0);

        let has_world = ocean.world_origin_merc_m[0].abs() > 1e-3
            || ocean.world_origin_merc_m[1].abs() > 1e-3
            || ocean.origin_lat_rad.abs() > 1e-5
            || ocean.origin_ecef.iter().any(|v| v.abs() > 100.0);
        let wx_mod = ocean.world_origin_merc_m[0].rem_euclid(OCEAN_WORLD_NOISE_PERIOD_M) as f32;
        let wy_mod = ocean.world_origin_merc_m[1].rem_euclid(OCEAN_WORLD_NOISE_PERIOD_M) as f32;
        let east_scale_meta = if has_world {
            ocean.east_scale.clamp(0.15, 1.0)
        } else {
            -1.0
        };
        let (ta_p0, ta_p1) = Self::compute_train_base_phases(
            da64,
            speed_a as f64,
            ocean.train_a.phase_time_s as f64,
            wave_scale as f64,
            ocean.world_origin_merc_m,
        );
        let (tb_p0, tb_p1) = Self::compute_train_base_phases(
            db64,
            speed_b as f64,
            ocean.train_b.phase_time_s as f64,
            wave_scale as f64,
            ocean.world_origin_merc_m,
        );

        Self {
            origin_high: [ox_hi, oy_hi, oz_hi, 1.0],
            origin_low: [ox_lo, oy_lo, oz_lo, ocean.alt_fade.clamp(0.0, 1.0)],
            basis_east: [
                ocean.basis_east[0],
                ocean.basis_east[1],
                ocean.basis_east[2],
                ocean.wave_strength.clamp(0.0, 4.0),
            ],
            basis_north: [
                ocean.basis_north[0],
                ocean.basis_north[1],
                ocean.basis_north[2],
                wave_scale,
            ],
            basis_up: [
                ocean.basis_up[0],
                ocean.basis_up[1],
                ocean.basis_up[2],
                ocean.glint_intensity.clamp(0.0, 4.0),
            ],
            train_a: [da[0], da[1], speed_a, ocean.train_a.phase_time_s],
            train_b: [db[0], db[1], speed_b, ocean.train_b.phase_time_s],
            blend_params: [
                ocean.train_a.weight.clamp(0.0, 1.0),
                ocean.train_b.weight.clamp(0.0, 1.0),
                ocean.opacity.clamp(0.0, 1.0),
                if ocean.coastal_shoaling && has_sdf_tex {
                    1.0
                } else {
                    0.0
                },
            ],
            coastal_params: [
                ocean.shoaling_range_m.max(20.0),
                ocean.sdf_half_span_m.max(50.0),
                ocean.sdf_center_en_m[0],
                ocean.sdf_center_en_m[1],
            ],
            world_meta: [wx_mod, wy_mod, ocean.origin_lat_rad, east_scale_meta],
            train_a_phases0: ta_p0,
            train_a_phases1: ta_p1,
            train_b_phases0: tb_p0,
            train_b_phases1: tb_p1,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuStar {
    icrf_dir_mag: [f32; 4], // xyz = J2000 ICRF unit dir, w = vmag
    color: [f32; 4],        // rgba
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuTileInstance {
    center_high: [f32; 4],
    center_low: [f32; 4],
    uv_rect: [f32; 4],
    night_uv_rect: [f32; 4],
    blend_uv_rect: [f32; 4],
    tint: [f32; 4],
    tile_meta: [u32; 4], // x = base_vertex, y = atlas_layer, z = unlit (0/1), w = night_atlas_layer
    blend_meta: [u32; 4], // x = blend_atlas_layer (0 = none), y = blend_alpha f32 bits, z/w = reserved
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuDynamicUniforms {
    anchor_high: [f32; 4],
    anchor_low: [f32; 4],
    color: [f32; 4],
    dyn_meta: [u32; 4], // x = unlit, y = use_vertex_color, z = use_texture, w = atlas_layer
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuGeoInstance {
    anchor_high: [f32; 4],    // xyz = split high f32 of anchor_ecef, w = alpha_cutoff
    anchor_low: [f32; 4],     // xyz = split low f32 of anchor_ecef, w = accent_mix
    col0: [f32; 4],           // xyz = model col 0 (+X East -> world m), w = roughness
    col1: [f32; 4],           // xyz = model col 1 (+Y North -> world m), w = metalness
    col2: [f32; 4],           // xyz = model col 2 (+Z Up -> world m), w = normal_scale
    base_color: [f32; 4],     // rgba (sRGB)
    emissive: [f32; 4],       // xyz = linear HDR emissive rgb, w = ao_strength
    specular_ior: [f32; 4],   // xyz = specular_color (sRGB), w = ior
    clearcoat_spec: [f32; 4], // x = clearcoat, y = clearcoat_roughness, z = clearcoat_normal_scale, w = specular_factor
    aniso_height: [f32; 4],   // x = anisotropy, y = anisotropy_rotation_rad, z = sheen_roughness, w = height_scale
    sheen_irid: [f32; 4],     // xyz = sheen_color (sRGB), w = iridescence
    irid_trans: [f32; 4],     // x = iridescence_ior, y = iridescence_thickness_nm, z = transmission, w = thickness
    attenuation: [f32; 4],    // xyz = attenuation_color (sRGB), w = attenuation_distance
    subsurface: [f32; 4],     // xyz = subsurface_color (sRGB), w = subsurface
    uv_params: [f32; 4],      // xy = uv_offset, zw = uv_scale
    uv_rotation_rad: f32,
    subsurface_radius: f32,
    flags: u32,     // bit 0..10: receive_shadows, normal, mr, ao, emissive, clearcoat, aniso, sheen, trans, height, albedo
    mode_bits: u32, // bits 0..1 = alpha_mode (0=Opaque, 1=Mask, 2=Blend), bit 2 = unlit
}

const _: () = assert!(std::mem::size_of::<GpuGeoInstance>() == 256);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuParticleLayerUniforms {
    basis_east: [f32; 4],      // xyz = local ENU east, w = wrapped_phase.x
    basis_north: [f32; 4],     // xyz = local ENU north, w = wrapped_phase.y
    basis_up: [f32; 4],        // xyz = local ENU up, w = wrapped_phase.z
    forward_bias: [f32; 4],    // xyz = world-space forward cone center offset, w = 0.0
    cam_right_mpx: [f32; 4],   // xyz = camera right world vec, w = meters_per_px_at_1m
    cam_up_pad: [f32; 4],      // xyz = camera up world vec, w = 0.0
    altitude_bounds: [f32; 4], // x = eye_alt_msl, y = ground_alt_msl, z = ceiling_alt_msl, w = ceiling_fade_m
    volume_params: [f32; 4],   // x = extent_xy, y = extent_z, z = edge_fade_frac, w = near_fade_m
    motion_params: [f32; 4],   // x = fall_speed_mps, y = wind_e, z = wind_n, w = wrapped_time_s
    size_params: [f32; 4],     // x = width_m, y = height_m, z = velocity_stretch, w = spin_rad_s
    flutter_clamp: [f32; 4],   // x = flutter_amp_m, y = flutter_freq_hz, z = min_px, w = max_px
    color: [f32; 4],           // rgba
    meta: [u32; 4],            // x = sprite_mode, y = billboard_mode, z = seed, w = particle_count
}

/// Builds a shared triangle index buffer for a terrain grid `(grid_res x grid_res)` with optional skirts.
pub fn build_terrain_grid_indices(grid_res: u32, has_skirts: bool) -> Vec<u32> {
    let n = grid_res.max(2);
    let cells = n - 1;
    let skirt_quads = if has_skirts { cells * 4 } else { 0 };
    let mut indices = Vec::with_capacity(((cells * cells + skirt_quads) * 6) as usize);

    for r in 0..cells {
        for c in 0..cells {
            let i00 = r * n + c;
            let i10 = i00 + 1;
            let i01 = (r + 1) * n + c;
            let i11 = i01 + 1;
            indices.extend_from_slice(&[i00, i10, i11, i00, i11, i01]);
        }
    }

    if has_skirts {
        let base = n * n;
        // South edge (row = 0, facing -North): s1 -> s0 -> k0 -> k1
        for c in 0..cells {
            let s0 = c;
            let s1 = c + 1;
            let k0 = base + c;
            let k1 = base + c + 1;
            indices.extend_from_slice(&[s1, s0, k0, s1, k0, k1]);
        }
        // East edge (col = n-1, facing +East): s1 -> s0 -> k0 -> k1
        let r_base = base + n;
        for r in 0..cells {
            let s0 = r * n + (n - 1);
            let s1 = (r + 1) * n + (n - 1);
            let k0 = r_base + r;
            let k1 = r_base + r + 1;
            indices.extend_from_slice(&[s1, s0, k0, s1, k0, k1]);
        }
        // North edge (row = n-1, facing +North): s0 -> s1 -> k1 -> k0
        let b_base = base + n * 2;
        for c in 0..cells {
            let s0 = (n - 1) * n + c;
            let s1 = s0 + 1;
            let k0 = b_base + c;
            let k1 = b_base + c + 1;
            indices.extend_from_slice(&[s0, s1, k1, s0, k1, k0]);
        }
        // West edge (col = 0, facing -East): s0 -> s1 -> k1 -> k0
        let l_base = base + n * 3;
        for r in 0..cells {
            let s0 = r * n;
            let s1 = (r + 1) * n;
            let k0 = l_base + r;
            let k1 = l_base + r + 1;
            indices.extend_from_slice(&[s0, s1, k1, s0, k1, k0]);
        }
    }

    indices
}

const SKY_WGSL: &str = r#"
struct GpuCameraUniforms {
    view_proj_rte: mat4x4<f32>,
    inv_view_proj_rte: mat4x4<f32>,
    ecef_from_icrf: mat4x4<f32>,
    icrf_from_ecef: mat4x4<f32>,
    light_view_proj_rte: mat4x4<f32>,
    eye_high: vec4<f32>,
    eye_low: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    sky_top: vec4<f32>,
    sky_bottom: vec4<f32>,
    moon_dir: vec4<f32>,
    env_params: vec4<f32>,
    cloud_params: vec4<f32>,
    viewport_wh: vec4<f32>,
    atmo_25d_params: vec4<f32>,
    weather_opt_params: vec4<f32>,
    cloud_tint_params: vec4<f32>,
    view_flags: vec4<f32>,
}

@group(0) @binding(0) var<uniform> cam: GpuCameraUniforms;
@group(0) @binding(1) var moon_tex: texture_2d<f32>;
@group(0) @binding(2) var env_sampler: sampler;
@group(0) @binding(3) var skybox_cube: texture_cube<f32>;

struct SkyOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv_y: f32,
    @location(1) ndc: vec2<f32>,
    @location(2) ray_dir: vec3<f32>,
}

@vertex
fn vs_sky(@builtin(vertex_index) vid: u32) -> SkyOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let p = positions[vid];
    let p4 = cam.inv_view_proj_rte * vec4<f32>(p, 0.5, 1.0);
    let w_safe = select(p4.w, select(-1e-6, 1e-6, p4.w >= 0.0), abs(p4.w) < 1e-6);
    var out: SkyOut;
    out.pos = vec4<f32>(p, 0.9999, 1.0);
    out.uv_y = clamp((1.0 - p.y) * 0.5, 0.0, 1.0);
    out.ndc = p;
    out.ray_dir = p4.xyz / w_safe;
    return out;
}

fn hash31(p: vec3<f32>) -> f32 {
    let q = fract(p * 0.1031);
    let r = q + vec3<f32>(dot(q, q.yzx + vec3<f32>(33.33)));
    return fract((r.x + r.y) * r.z);
}

fn noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (vec3<f32>(3.0) - 2.0 * f);
    let a = hash31(i);
    let b = hash31(i + vec3<f32>(1.0, 0.0, 0.0));
    let c = hash31(i + vec3<f32>(0.0, 1.0, 0.0));
    let d = hash31(i + vec3<f32>(1.0, 1.0, 0.0));
    let e = hash31(i + vec3<f32>(0.0, 0.0, 1.0));
    let f1 = hash31(i + vec3<f32>(1.0, 0.0, 1.0));
    let g = hash31(i + vec3<f32>(0.0, 1.0, 1.0));
    let h = hash31(i + vec3<f32>(1.0, 1.0, 1.0));
    return mix(
        mix(mix(a, b, u.x), mix(c, d, u.x), u.y),
        mix(mix(e, f1, u.x), mix(g, h, u.x), u.y),
        u.z,
    );
}

fn eval_physical_sky_25d(
    rd: vec3<f32>,
    eye_up: vec3<f32>,
    horiz_sin: f32,
    sun_dir: vec3<f32>,
    weather_dark: f32,
    cloud_cov: f32,
    haze: f32,
) -> vec3<f32> {
    let mu = dot(rd, eye_up);
    let elev = mu - horiz_sin;
    let h_elev = clamp(max(elev, 0.0), 0.0, 1.0);
    let sun_elev = dot(sun_dir, eye_up);

    // Kasten-Young optical air mass approximation for solar transmittance & Rayleigh scattering.
    let sun_deg = max(sun_elev * 57.29578, -2.0);
    let m_sun = 1.0 / (max(sun_elev, 0.008) + 0.15 * pow(max(sun_deg + 3.885, 0.45), -1.253));
    let sun_trans = exp(-vec3<f32>(0.085, 0.195, 0.46) * clamp(m_sun * 0.48, 0.0, 18.0));

    let day_t = smoothstep(-0.08, 0.24, sun_elev);
    let twilight_t = smoothstep(-0.22, -0.02, sun_elev) * (1.0 - smoothstep(0.02, 0.22, sun_elev));
    let golden_t = exp(-pow((sun_elev - 0.03) * 7.8, 2.0));

    // Noon zenith/mid/horizon -> Golden sunset/sunrise -> Twilight -> Deep midnight indigo.
    let noon_zenith = vec3<f32>(0.08, 0.23, 0.56);
    let noon_mid = vec3<f32>(0.24, 0.50, 0.86);
    let noon_horiz = vec3<f32>(0.72, 0.85, 0.96);

    let sunset_zenith = vec3<f32>(0.09, 0.13, 0.30);
    let sunset_mid = vec3<f32>(0.36, 0.26, 0.36);
    let sunset_horiz = vec3<f32>(0.96, 0.48, 0.19);

    let night_zenith = vec3<f32>(0.006, 0.011, 0.026);
    let night_mid = vec3<f32>(0.012, 0.020, 0.044);
    let night_horiz = vec3<f32>(0.024, 0.038, 0.068);

    let day_zen = mix(sunset_zenith, noon_zenith, smoothstep(0.02, 0.35, sun_elev));
    let day_mid_c = mix(sunset_mid, noon_mid, smoothstep(0.02, 0.35, sun_elev));
    let day_hor = mix(sunset_horiz, noon_horiz, smoothstep(0.02, 0.32, sun_elev));

    let zenith_c = mix(night_zenith, day_zen, day_t) + vec3<f32>(0.03, 0.04, 0.09) * twilight_t;
    let mid_c = mix(night_mid, day_mid_c, day_t) + vec3<f32>(0.10, 0.07, 0.12) * twilight_t;
    let horiz_c = mix(night_horiz, day_hor, day_t) + vec3<f32>(0.34, 0.16, 0.10) * twilight_t;

    let zenith_t = pow(clamp(h_elev * 1.85, 0.0, 1.0), 0.58);
    let dome = mix(mid_c, zenith_c, zenith_t);
    let optical_haze = exp(-h_elev * mix(10.0, 5.2, clamp(haze * 0.7 + weather_dark * 0.4, 0.0, 1.0)));

    // Henyey-Greenstein forward Mie scattering around the sun direction.
    let cos_theta = clamp(dot(rd, sun_dir), -1.0, 1.0);
    let g_mie = 0.76;
    let hg = (1.0 - g_mie * g_mie) / pow(max(1.0 + g_mie * g_mie - 2.0 * g_mie * cos_theta, 0.04), 1.5);
    let sun_above = smoothstep(-0.08, 0.06, sun_elev);
    let cloud_atten = 1.0 - clamp(weather_dark * 0.78 + cloud_cov * 0.35, 0.0, 0.92);
    let mie_glow = (vec3<f32>(0.98, 0.84, 0.62) * sun_trans + vec3<f32>(0.55, 0.24, 0.06) * golden_t)
        * clamp(hg * 0.048, 0.0, 1.35)
        * sun_above
        * cloud_atten
        * (0.35 + 0.65 * exp(-h_elev * 2.2));

    // Anti-solar / azimuth sunset band along the horizon toward the sun.
    let sun_az_glow = pow(max(cos_theta, 0.0), 3.0) * (golden_t * 0.75 + twilight_t * 0.55)
        * exp(-h_elev * 4.5) * cloud_atten;
    let sunset_band = vec3<f32>(1.0, 0.46, 0.16) * sun_az_glow * 0.65;

    var sky = mix(dome, horiz_c, clamp(optical_haze * 0.92, 0.0, 1.0)) + mie_glow + sunset_band;

    // Weather / overcast cloud darkening & slate desaturation.
    let storm_w = clamp(weather_dark * 0.82 + cloud_cov * 0.22, 0.0, 0.92);
    if (storm_w > 0.002) {
        let luma = dot(sky, vec3<f32>(0.299, 0.587, 0.114));
        let overcast_day = mix(vec3<f32>(0.20, 0.24, 0.29), vec3<f32>(0.42, 0.47, 0.54), optical_haze);
        let overcast_night = vec3<f32>(0.015, 0.020, 0.030);
        let overcast_col = mix(overcast_night, overcast_day, clamp(day_t + twilight_t * 0.35, 0.0, 1.0));
        let desaturated = mix(sky, vec3<f32>(luma) * vec3<f32>(0.88, 0.94, 1.02), storm_w * 0.65);
        sky = mix(desaturated, overcast_col, storm_w * 0.68);
    }

    let below_t = smoothstep(0.0, 0.06, -elev);
    let ground_mist = mix(
        mix(night_horiz, horiz_c * 0.88, clamp(day_t + twilight_t * 0.5, 0.0, 1.0)),
        vec3<f32>(0.26, 0.30, 0.36) * max(day_t, 0.08),
        storm_w * 0.70,
    );
    return mix(sky, ground_mist, below_t);
}

@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    let rd = normalize(in.ray_dir);
    let rd_icrf = normalize((cam.icrf_from_ecef * vec4<f32>(rd, 0.0)).xyz);
    // Derivatives must remain in uniform control flow for WGSL validation.
    let dx_icrf = dpdx(rd_icrf);
    let dy_icrf = dpdy(rd_icrf);
    if (cam.cloud_params.w > 1.5) {
        return cam.sky_top;
    }

    let space_t = 1.0 - smoothstep(0.0, 0.85, cam.env_params.z);
    let map_2d = clamp(cam.view_flags.x, 0.0, 1.0);
    let morph_clear = 1.0 - smoothstep(0.0, 0.85, map_2d);
    let sun_dir = normalize(cam.sun_dir.xyz);
    let real_sky_w = clamp(cam.atmo_25d_params.x, 0.0, 1.0);
    let night_star_w = clamp(cam.atmo_25d_params.y, 0.0, 1.0);
    let weather_dark = clamp(cam.weather_opt_params.x, 0.0, 1.0);
    let cloud_cov = clamp(cam.weather_opt_params.y, 0.0, 1.0);
    let weather_haze = clamp(cam.weather_opt_params.z, 0.0, 1.0);

    let eye_pos = cam.eye_high.xyz + cam.eye_low.xyz;
    let eye_r = length(eye_pos);
    let eye_up = select(vec3<f32>(0.0, 1.0, 0.0), eye_pos / max(eye_r, 1.0), eye_r > 1000000.0);
    let r_earth = 6378137.0;
    let horiz_sin = select(
        0.0,
        -sqrt(max(eye_r * eye_r - r_earth * r_earth, 0.0)) / max(eye_r, r_earth),
        eye_r > 1000000.0,
    );
    let elev = dot(rd, eye_up) - horiz_sin;
    let sun_elev = dot(sun_dir, eye_up);

    var atmo_sky = vec3<f32>(0.0);
    if (cam.cloud_params.w < 0.5 || space_t < 0.999) {
        let sky_grad_2d = mix(cam.sky_top, cam.sky_bottom, clamp(in.uv_y, 0.0, 1.0));
        var classic_sky = sky_grad_2d.rgb;
        if (eye_r > 1000000.0) {
            let h_elev = clamp(max(elev, 0.0), 0.0, 1.0);
            let day_scale = clamp(max(cam.sky_bottom.b, max(cam.sky_bottom.r, cam.sky_bottom.g)), 0.0, 1.0);
            let zenith_col = vec3<f32>(0.10, 0.25, 0.55) * day_scale;
            let mid_col = vec3<f32>(0.27, 0.53, 0.86) * day_scale;
            let horizon_mist = vec3<f32>(0.75, 0.86, 0.96) * day_scale;

            let zenith_t = pow(clamp(h_elev * 1.85, 0.0, 1.0), 0.58);
            let base_dome = mix(mid_col, zenith_col, zenith_t);
            let optical_haze = exp(-h_elev * 10.5);
            let mie_sun = pow(max(dot(rd, sun_dir), 0.0), 5.0) * (1.0 - smoothstep(0.0, 0.45, h_elev));
            let warm_mist = horizon_mist + vec3<f32>(0.12, 0.09, 0.04) * mie_sun * day_scale;
            let above_sky = mix(base_dome, warm_mist, clamp(optical_haze * 0.90, 0.0, 1.0));
            let below_t = smoothstep(0.0, 0.06, -elev);
            let ground_mist = vec3<f32>(0.64, 0.77, 0.90) * day_scale;
            classic_sky = mix(above_sky, ground_mist, below_t);
        }
        // Subtle weather darkening even in classic mode if base weather API explicitly supplies storm_darkness.
        if (weather_dark > 0.002 && real_sky_w < 0.999) {
            let classic_storm = vec3<f32>(0.24, 0.29, 0.36);
            classic_sky = mix(classic_sky, classic_storm, weather_dark * 0.62);
        }
        if (real_sky_w > 0.001) {
            let phys_sky = eval_physical_sky_25d(rd, eye_up, horiz_sin, sun_dir, weather_dark, cloud_cov, weather_haze);
            atmo_sky = mix(classic_sky, phys_sky, real_sky_w);
        } else {
            atmo_sky = classic_sky;
        }
        atmo_sky = mix(sky_grad_2d.rgb, atmo_sky, morph_clear);
        if (cam.cloud_params.w < 0.5 && map_2d <= 0.001) {
            return vec4<f32>(atmo_sky, sky_grad_2d.a);
        }
    }

    // Effective skybox visibility: full in orbital space, plus smooth night-sky emergence in 2.5D when synced!
    let sky_clear_factor = 1.0 - clamp(cloud_cov * 0.85 + weather_dark * 0.55, 0.0, 0.98);
    let night_sun_t = 1.0 - smoothstep(-0.14, 0.04, sun_elev);
    let night_vis_25d = night_sun_t
        * night_star_w
        * sky_clear_factor
        * smoothstep(-0.005, 0.08, elev);
    let skybox_vis = max(space_t, night_vis_25d * (1.0 - space_t)) * morph_clear;

    // 1. Pitch-black deep space + J2000 ICRF telescope skybox cubemap (or procedural Milky Way fallback)
    var space_col = vec3<f32>(0.0);
    if (cam.ambient_color.w > 0.001 && skybox_vis > 0.001) {
        let cube_dim = max(f32(textureDimensions(skybox_cube, 0).x), 1.0);
        let texel_sq = (cube_dim * cube_dim * 0.25) * max(dot(dx_icrf, dx_icrf), dot(dy_icrf, dy_icrf));
        let sky_lod = max(0.5 * log2(max(texel_sq, 1.0)), 0.0);
        let cube_s = textureSampleLevel(skybox_cube, env_sampler, rd_icrf, sky_lod);
        let sky_gain = cam.viewport_wh.z;
        if (cube_s.a > 0.01 && sky_gain > 0.001) {
            space_col += cube_s.rgb * sky_gain * skybox_vis;
        } else {
            let gnp = vec3<f32>(-0.867666, -0.198076, 0.455984);
            let sin_b = dot(rd_icrf, gnp);
            if (abs(sin_b) < 0.35) {
                let gc = vec3<f32>(-0.054876, -0.873437, -0.483835);
                let core_w = 0.35 + 0.65 * max(dot(rd_icrf, gc), 0.0);
                let dust_n = noise3(rd_icrf * 7.5) * 0.65 + noise3(rd_icrf * 17.0) * 0.35;
                let rift = smoothstep(0.015, 0.14, abs(sin_b) + (dust_n - 0.5) * 0.09);
                let mw = exp(-pow(abs(sin_b) * 8.0, 1.5)) * core_w * (0.45 + 0.55 * dust_n) * mix(0.45, 1.0, rift);
                space_col += vec3<f32>(0.075, 0.095, 0.165) * mw * min(cam.ambient_color.w, 1.8) * skybox_vis;
            }
        }
    }

    // Blend pitch-black space to 3D horizon-anchored atmospheric sky when morphing down into 2.5D,
    // keeping night Milky Way cubemap cleanly additive over the dark 2.5D night sky!
    var col = space_col;
    if (space_t < 0.999) {
        col = mix(atmo_sky + space_col * 1.15, space_col, space_t);
    }

    // 2. Realistic Sun (photosphere limb darkening + solar corona + atmospheric aureole in 2.5D)
    if (cam.sun_dir.w > 0.5) {
        let sun_cos = clamp(dot(rd, sun_dir), -1.0, 1.0);
        if (sun_cos > 0.80) {
            let sun_ang = acos(sun_cos);
            let r_sun = max(cam.sun_color.w, 0.004);
            let above_horiz = mix(smoothstep(-0.025, 0.015, elev), 1.0, space_t);
            let atmo_sun_atten = mix(1.0 - clamp(weather_dark * 0.82 + cloud_cov * 0.45, 0.0, 0.95), 1.0, space_t);
            let sunset_warm = mix(
                mix(vec3<f32>(1.0, 0.56, 0.24), vec3<f32>(1.0, 0.98, 0.92), smoothstep(-0.02, 0.28, sun_elev)),
                vec3<f32>(1.0, 0.98, 0.95),
                space_t,
            );
            let sun_vis = above_horiz * atmo_sun_atten;
            if (sun_vis > 0.002) {
                if (sun_ang < r_sun * 1.08) {
                    let mu_s = sqrt(max(1.0 - (sun_ang / r_sun) * (sun_ang / r_sun), 0.0));
                    let aa = (1.0 - smoothstep(r_sun * 0.94, r_sun * 1.06, sun_ang)) * sun_vis;
                    let limb = mix(0.48, 1.0, pow(mu_s, 0.45));
                    col = mix(col, cam.sun_color.rgb * sunset_warm * (3.6 * limb), aa);
                }
                let corona = exp(-sun_ang / (r_sun * 2.4)) * 0.85 + exp(-sun_ang / (r_sun * 12.0)) * 0.14;
                col += cam.sun_color.rgb * sunset_warm * corona * mix(0.62, 1.0, space_t) * sun_vis;
            }
        }
    }

    // 3. Realistic Moon (NASA LRO albedo + Lommel-Seeliger phase from Sun vector + Earthshine)
    if (cam.moon_dir.w > 0.5) {
        let m_dir = normalize(cam.moon_dir.xyz);
        let b_cos = dot(rd, m_dir);
        let r_moon = max(cam.env_params.w, 0.004);
        let above_horiz_m = mix(smoothstep(-0.02, 0.02, elev), 1.0, space_t);
        if (above_horiz_m > 0.005 && b_cos > 1.0 - 0.501 * r_moon * r_moon) {
            let sin_r = sin(r_moon);
            let r2 = sin_r * sin_r;
            let d2 = max(1.0 - b_cos * b_cos, 0.0);
            if (d2 < r2) {
                let z_m = sqrt(max(r2 - d2, 0.0));
                let n_perp = rd - m_dir * b_cos;
                let n_moon = normalize(n_perp / sin_r - m_dir * (z_m / sin_r));

                let up_icrf = normalize((cam.ecef_from_icrf * vec4<f32>(0.0, 0.0, 1.0, 0.0)).xyz);
                let ref_up = select(vec3<f32>(0.0, 1.0, 0.0), up_icrf, abs(dot(up_icrf, m_dir)) < 0.98);
                let m_right = normalize(cross(m_dir, ref_up));
                let m_up = normalize(cross(m_right, m_dir));
                let lx = dot(n_moon, m_right);
                let ly = dot(n_moon, m_up);
                let lz = dot(n_moon, -m_dir);
                let u = atan2(lx, lz) / 6.28318530718 + 0.5;
                let v = clamp(0.5 - asin(clamp(ly, -1.0, 1.0)) / 3.14159265359, 0.001, 0.999);
                let albedo = textureSampleLevel(moon_tex, env_sampler, vec2<f32>(u, v), 0.0).rgb;

                let ndotl_m = max(dot(n_moon, sun_dir), 0.0);
                let ndotv_m = max(dot(n_moon, -rd), 0.02);
                let lommel = ndotl_m / (ndotl_m + 0.36 * ndotv_m + 0.06);
                let earthshine = vec3<f32>(0.024, 0.032, 0.048);
                let lit_moon = albedo * (cam.sun_color.rgb * lommel * 1.45 + earthshine);
                let aa_m = (1.0 - smoothstep(r2 * 0.90, r2, d2)) * above_horiz_m;
                let moon_night_t = 1.0 - smoothstep(-0.10, 0.10, sun_elev);
                let moon_25d_vis = mix(0.32, 0.98, moon_night_t) * sky_clear_factor;
                col = mix(col, max(col, lit_moon), aa_m * mix(moon_25d_vis, 1.0, space_t));
            }
        }
    }

    return vec4<f32>(col, 1.0);
}
"#;

const STARS_WGSL: &str = r#"
struct GpuCameraUniforms {
    view_proj_rte: mat4x4<f32>,
    inv_view_proj_rte: mat4x4<f32>,
    ecef_from_icrf: mat4x4<f32>,
    icrf_from_ecef: mat4x4<f32>,
    light_view_proj_rte: mat4x4<f32>,
    eye_high: vec4<f32>,
    eye_low: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    sky_top: vec4<f32>,
    sky_bottom: vec4<f32>,
    moon_dir: vec4<f32>,
    env_params: vec4<f32>,
    cloud_params: vec4<f32>,
    viewport_wh: vec4<f32>,
    atmo_25d_params: vec4<f32>,
    weather_opt_params: vec4<f32>,
    cloud_tint_params: vec4<f32>,
    view_flags: vec4<f32>,
}

struct GpuStar {
    icrf_dir_mag: vec4<f32>,
    color: vec4<f32>,
}

@group(0) @binding(0) var<uniform> cam: GpuCameraUniforms;
@group(0) @binding(1) var<storage, read> stars: array<GpuStar>;

struct StarVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_uv: vec2<f32>,
    @location(1) color_flux: vec4<f32>,
}

@vertex
fn vs_star(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) inst_id: u32,
) -> StarVsOut {
    var offsets = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let q = offsets[vid];
    let s = stars[inst_id];
    let dir_ecef = normalize((cam.ecef_from_icrf * vec4<f32>(s.icrf_dir_mag.xyz, 0.0)).xyz);
    var clip = cam.view_proj_rte * vec4<f32>(dir_ecef, 0.0);

    var out: StarVsOut;
    out.local_uv = q;
    let space_t = 1.0 - smoothstep(0.0, 0.80, cam.env_params.z);

    let eye_pos = cam.eye_high.xyz + cam.eye_low.xyz;
    let eye_r = length(eye_pos);
    let eye_up = select(vec3<f32>(0.0, 1.0, 0.0), eye_pos / max(eye_r, 1.0), eye_r > 1000000.0);
    let r_earth = 6378137.0;
    let horiz_sin = select(
        0.0,
        -sqrt(max(eye_r * eye_r - r_earth * r_earth, 0.0)) / max(eye_r, r_earth),
        eye_r > 1000000.0,
    );
    let sun_elev = dot(normalize(cam.sun_dir.xyz), eye_up);
    let star_elev = dot(dir_ecef, eye_up) - horiz_sin;
    let sky_clear = 1.0 - clamp(cam.weather_opt_params.y * 0.85 + cam.weather_opt_params.x * 0.55, 0.0, 0.98);
    let night_sun_t = 1.0 - smoothstep(-0.14, 0.04, sun_elev);
    let night_vis_25d = night_sun_t
        * clamp(cam.atmo_25d_params.y, 0.0, 1.0)
        * sky_clear
        * smoothstep(0.002, 0.045, star_elev);
    let eff_vis = max(space_t, night_vis_25d * (1.0 - space_t));

    if (clip.w <= 0.001 || eff_vis <= 0.005 || cam.ambient_color.w <= 0.001) {
        out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.color_flux = vec4<f32>(0.0);
        return out;
    }

    let vmag = s.icrf_dir_mag.w;
    let boost_25d = mix(2.35, 1.0, space_t);
    let flux = clamp(pow(10.0, -0.32 * (vmag - 2.6)), 0.18, 3.6) * cam.ambient_color.w * eff_vis * boost_25d;
    let size_px = clamp(mix(1.85, 1.55, space_t) + (5.0 - vmag) * 0.58, 1.5, 4.8);
    clip.z = clip.w * 0.99985;
    let px_ndc = (q * size_px / max(cam.viewport_wh.xy, vec2<f32>(1.0, 1.0))) * 2.0;
    clip.x += px_ndc.x * clip.w;
    clip.y += px_ndc.y * clip.w;

    out.clip_pos = clip;
    out.color_flux = vec4<f32>(s.color.rgb, flux);
    return out;
}

@fragment
fn fs_star(in: StarVsOut) -> @location(0) vec4<f32> {
    let r2 = dot(in.local_uv, in.local_uv);
    if (r2 > 1.0) {
        return vec4<f32>(0.0);
    }
    let airy = exp(-r2 * 4.8);
    return vec4<f32>(in.color_flux.rgb * (in.color_flux.a * airy), airy);
}
"#;

const TERRAIN_PULL_WGSL: &str = r#"
struct GpuCameraUniforms {
    view_proj_rte: mat4x4<f32>,
    inv_view_proj_rte: mat4x4<f32>,
    ecef_from_icrf: mat4x4<f32>,
    icrf_from_ecef: mat4x4<f32>,
    light_view_proj_rte: mat4x4<f32>,
    eye_high: vec4<f32>,
    eye_low: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    sky_top: vec4<f32>,
    sky_bottom: vec4<f32>,
    moon_dir: vec4<f32>,
    env_params: vec4<f32>,
    cloud_params: vec4<f32>,
    viewport_wh: vec4<f32>,
    atmo_25d_params: vec4<f32>,
    weather_opt_params: vec4<f32>,
    cloud_tint_params: vec4<f32>,
    view_flags: vec4<f32>,
}

struct GpuOceanUniforms {
    origin_high: vec4<f32>,
    origin_low: vec4<f32>,
    basis_east: vec4<f32>,
    basis_north: vec4<f32>,
    basis_up: vec4<f32>,
    train_a: vec4<f32>,
    train_b: vec4<f32>,
    blend_params: vec4<f32>,
    coastal_params: vec4<f32>,
    world_meta: vec4<f32>,
    train_a_phases0: vec4<f32>,
    train_a_phases1: vec4<f32>,
    train_b_phases0: vec4<f32>,
    train_b_phases1: vec4<f32>,
}

struct GpuTileVertex {
    pos_u: vec4<f32>,
    norm_v: vec4<f32>,
}

struct GpuTileInstance {
    center_high: vec4<f32>,
    center_low: vec4<f32>,
    uv_rect: vec4<f32>,
    night_uv_rect: vec4<f32>,
    blend_uv_rect: vec4<f32>,
    tint: vec4<f32>,
    tile_meta: vec4<u32>,
    blend_meta: vec4<u32>,
}

@group(0) @binding(0) var<uniform> cam: GpuCameraUniforms;
@group(0) @binding(1) var<storage, read> vertices: array<GpuTileVertex>;
@group(0) @binding(2) var<storage, read> instances: array<GpuTileInstance>;
@group(0) @binding(3) var terrain_atlas: texture_2d_array<f32>;
@group(0) @binding(4) var terrain_sampler: sampler;
@group(0) @binding(5) var land_mask_tex: texture_2d<f32>;
@group(0) @binding(6) var env_wrap_sampler: sampler;

@group(1) @binding(0) var shadow_map: texture_depth_2d;
@group(1) @binding(1) var shadow_sampler: sampler_comparison;
@group(1) @binding(2) var<uniform> ocean: GpuOceanUniforms;
@group(1) @binding(3) var coastal_sdf_tex: texture_2d<f32>;
@group(1) @binding(4) var coastal_sdf_sampler: sampler;

fn dir_to_equirect_uv(d: vec3<f32>) -> vec2<f32> {
    let xy_len_sq = dot(d.xy, d.xy);
    let az = select(0.0, atan2(d.y, d.x), xy_len_sq > 1e-10);
    return vec2<f32>(
        fract(az * 0.15915494309 + 0.5),
        clamp(0.5 - asin(clamp(d.z, -1.0, 1.0)) * 0.31830988618, 0.001, 0.999),
    );
}

struct TerrainVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tint: vec4<f32>,
    @location(3) @interpolate(flat) tex_layer: u32,
    @location(4) @interpolate(flat) unlit: u32,
    @location(5) ecef_pos: vec3<f32>,
    @location(6) view_rel: vec3<f32>,
    @location(7) night_uv: vec2<f32>,
    @location(8) @interpolate(flat) night_layer: u32,
    @location(9) land_uv_approx: vec2<f32>,
    @location(10) world_mod_256: vec3<f32>,
    @location(11) blend_uv: vec2<f32>,
    @location(12) @interpolate(flat) blend_layer: u32,
    @location(13) @interpolate(flat) blend_alpha: f32,
}

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}

fn vnoise2(x: vec2<f32>) -> f32 {
    let i = floor(x);
    let f = fract(x);
    let u = f * f * (3.0 - 2.0 * f);
    let n00 = hash21(i);
    let n10 = hash21(i + vec2<f32>(1.0, 0.0));
    let n01 = hash21(i + vec2<f32>(0.0, 1.0));
    let n11 = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(n00, n10, u.x), mix(n01, n11, u.x), u.y);
}

const OCEAN_NOISE_PERIOD_M: f32 = 65536.0;

// Wraps global Mercator noise offset seamlessly into [0, 65536) m for bit-exact pan/zoom stability.
// Legacy vertex Gerstner waves removed: low-altitude ocean renders via GpuSceneExtension.

@vertex
fn vs_terrain(
    @builtin(vertex_index) local_v: u32,
    @builtin(instance_index) inst_id: u32,
) -> TerrainVsOut {
    let inst = instances[inst_id];
    let v = vertices[inst.tile_meta.x + local_v];
    let center_rel = (inst.center_high.xyz - cam.eye_high.xyz)
                   + (inst.center_low.xyz - cam.eye_low.xyz);
    var world_rel = center_rel + v.pos_u.xyz;
    let raw_uv = vec2<f32>(v.pos_u.w, v.norm_v.w);
    var ecef_p = (inst.center_high.xyz + inst.center_low.xyz) + v.pos_u.xyz;
    let dv = normalize(ecef_p);
    let land_uv = dir_to_equirect_uv(dv);

    let _unused_land_uv = land_uv;

    let mod_base = floor(inst.center_high.xyz * (1.0 / 256.0)) * 256.0;
    var out: TerrainVsOut;
    out.clip_pos = cam.view_proj_rte * vec4<f32>(world_rel, 1.0);
    out.normal = normalize(v.norm_v.xyz);
    out.uv = mix(inst.uv_rect.xy, inst.uv_rect.zw, raw_uv);
    out.tint = inst.tint;
    out.tex_layer = inst.tile_meta.y;
    out.unlit = inst.tile_meta.z;
    out.ecef_pos = ecef_p;
    out.view_rel = world_rel;
    out.night_uv = mix(inst.night_uv_rect.xy, inst.night_uv_rect.zw, raw_uv);
    out.night_layer = inst.tile_meta.w;
    out.land_uv_approx = land_uv;
    out.world_mod_256 = (inst.center_high.xyz - mod_base) + inst.center_low.xyz + v.pos_u.xyz;
    out.blend_uv = mix(inst.blend_uv_rect.xy, inst.blend_uv_rect.zw, raw_uv);
    out.blend_layer = inst.blend_meta.x;
    out.blend_alpha = bitcast<f32>(inst.blend_meta.y);
    return out;
}

fn sample_shadow_pcf(world_rel: vec3<f32>, n_mesh: vec3<f32>, sun_dir: vec3<f32>, shadow_radius: f32) -> f32 {
    let ndotl = max(dot(n_mesh, sun_dir), 0.0);
    let normal_bias = max(shadow_radius * 0.0016, 0.45) * (1.25 - 0.75 * ndotl);
    let biased_rel = world_rel + n_mesh * normal_bias;
    let lclip = cam.light_view_proj_rte * vec4<f32>(biased_rel, 1.0);
    let ndc = lclip.xyz / max(lclip.w, 1e-5);
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let depth_ref = clamp(ndc.z - 0.00055, 0.0, 0.9999);

    let dims = max(vec2<f32>(textureDimensions(shadow_map)), vec2<f32>(1.0));
    let texel = 1.0 / dims;
    var acc = 0.0;
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(-texel.x, -texel.y), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(0.0, -texel.y), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(texel.x, -texel.y), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(-texel.x, 0.0), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv, vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(texel.x, 0.0), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(-texel.x, texel.y), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(0.0, texel.y), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(texel.x, texel.y), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    let pcf = acc * (1.0 / 9.0);

    // Smooth edge fade near the border of the orthographic shadow frustum so shadows never clip abruptly.
    let border = max(abs(ndc.x), abs(ndc.y));
    let in_bounds = (1.0 - smoothstep(0.84, 0.99, border)) * step(0.0, ndc.z) * step(ndc.z, 1.0);
    return mix(1.0, pcf, in_bounds);
}

fn eval_sky_reflection(
    rd: vec3<f32>,
    eye_up: vec3<f32>,
    sun_dir: vec3<f32>,
    real_sky_w: f32,
    weather_dark: f32,
    cloud_cov: f32,
) -> vec3<f32> {
    let h = clamp(max(dot(rd, eye_up), 0.0), 0.0, 1.0);
    let sun_elev = dot(sun_dir, eye_up);
    let day_t = smoothstep(-0.08, 0.24, sun_elev);
    let twilight_t = smoothstep(-0.22, -0.02, sun_elev) * (1.0 - smoothstep(0.02, 0.22, sun_elev));
    let golden_t = exp(-pow((sun_elev - 0.03) * 7.5, 2.0));

    let day_zen = mix(vec3<f32>(0.09, 0.14, 0.32), vec3<f32>(0.08, 0.24, 0.56), smoothstep(0.02, 0.35, sun_elev));
    let day_hor = mix(vec3<f32>(0.95, 0.48, 0.20), vec3<f32>(0.72, 0.85, 0.96), smoothstep(0.02, 0.32, sun_elev));
    let night_zen = vec3<f32>(0.009, 0.016, 0.036);
    let night_hor = vec3<f32>(0.026, 0.042, 0.075);

    let zen = mix(night_zen, day_zen, day_t) + vec3<f32>(0.04, 0.04, 0.10) * twilight_t;
    let hor = mix(night_hor, day_hor, day_t) + vec3<f32>(0.32, 0.15, 0.09) * twilight_t;
    var phys = mix(hor, zen, pow(h, 0.55));
    let sun_cos = max(dot(rd, sun_dir), 0.0);
    let cloud_atten = 1.0 - clamp(weather_dark * 0.78 + cloud_cov * 0.35, 0.0, 0.92);
    phys += vec3<f32>(1.0, 0.58, 0.26) * pow(sun_cos, 6.0) * (golden_t * 0.55 + day_t * 0.18) * cloud_atten;

    let storm_w = clamp(weather_dark * 0.82 + cloud_cov * 0.22, 0.0, 0.92);
    let overcast = mix(vec3<f32>(0.02, 0.025, 0.038), vec3<f32>(0.32, 0.37, 0.44), clamp(day_t + twilight_t * 0.35, 0.0, 1.0));
    phys = mix(phys, overcast, storm_w * 0.72);

    let classic = mix(vec3<f32>(0.68, 0.82, 0.95), vec3<f32>(0.14, 0.34, 0.66), pow(h, 0.55));
    return mix(classic, phys, real_sky_w);
}

fn hash31(p: vec3<f32>) -> f32 {
    var q = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yxz + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn vnoise3_periodic(p_mod_256: vec3<f32>, period: f32) -> f32 {
    let x = p_mod_256 * (period * (1.0 / 256.0));
    let i0 = floor(x);
    let f = fract(x);
    let u = f * f * (3.0 - 2.0 * f);
    let a = i0 - floor(i0 / period) * period;
    let i1_raw = i0 + vec3<f32>(1.0);
    let b = i1_raw - floor(i1_raw / period) * period;

    let c000 = hash31(vec3<f32>(a.x, a.y, a.z));
    let c100 = hash31(vec3<f32>(b.x, a.y, a.z));
    let c010 = hash31(vec3<f32>(a.x, b.y, a.z));
    let c110 = hash31(vec3<f32>(b.x, b.y, a.z));
    let c001 = hash31(vec3<f32>(a.x, a.y, b.z));
    let c101 = hash31(vec3<f32>(b.x, a.y, b.z));
    let c011 = hash31(vec3<f32>(a.x, b.y, b.z));
    let c111 = hash31(vec3<f32>(b.x, b.y, b.z));

    let x00 = mix(c000, c100, u.x);
    let x10 = mix(c010, c110, u.x);
    let x01 = mix(c001, c101, u.x);
    let x11 = mix(c011, c111, u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

fn eval_micro_height(p_mod_256: vec3<f32>, raw_px_m: f32) -> f32 {
    let w8 = 1.0 - smoothstep(1.2, 4.0, raw_px_m);
    let w2 = 1.0 - smoothstep(0.32, 1.0, raw_px_m);
    let w05 = 1.0 - smoothstep(0.08, 0.30, raw_px_m);
    let w01 = 1.0 - smoothstep(0.02, 0.08, raw_px_m);
    var h = (vnoise3_periodic(p_mod_256, 32.0) - 0.5) * 0.44 * w8;
    h += (vnoise3_periodic(p_mod_256, 128.0) - 0.5) * 0.30 * w2;
    if (w05 > 0.01) {
        h += (vnoise3_periodic(p_mod_256, 512.0) - 0.5) * 0.18 * w05;
    }
    if (w01 > 0.01) {
        h += (vnoise3_periodic(p_mod_256, 2048.0) - 0.5) * 0.10 * w01;
    }
    return h;
}

fn shade_terrain(in: TerrainVsOut, base: vec4<f32>) -> vec4<f32> {
    let map_2d = clamp(cam.view_flags.x, 0.0, 1.0);
    if (in.unlit != 0u || map_2d >= 0.99) {
        return base;
    }

    let n_mesh = normalize(in.normal);
    let sun_dir = normalize(cam.sun_dir.xyz);
    let view_dir = normalize(-in.view_rel);

    let dn_strength = clamp(cam.env_params.x, 0.0, 1.0);
    let city_strength = max(cam.env_params.y, 0.0);
    let blend_25d = clamp(cam.env_params.z, 0.0, 1.0) * (1.0 - map_2d);
    let real_sky_w = clamp(cam.atmo_25d_params.x, 0.0, 1.0);
    let night_star_w = clamp(cam.atmo_25d_params.y, 0.0, 1.0);
    let lit_25d_w = clamp(cam.atmo_25d_params.z, 0.0, 1.0);
    let shadow_w = clamp(cam.atmo_25d_params.w, 0.0, 1.0);
    let weather_dark = clamp(cam.weather_opt_params.x, 0.0, 1.0);
    let cloud_cov = clamp(cam.weather_opt_params.y, 0.0, 1.0);
    let weather_haze = clamp(cam.weather_opt_params.z, 0.0, 1.0);

    let d = normalize(in.ecef_pos);
    let eye_pos = cam.eye_high.xyz + cam.eye_low.xyz;
    let eye_r = length(eye_pos);
    let local_up = select(vec3<f32>(0.0, 1.0, 0.0), d, eye_r > 1000000.0);
    let ndotl = dot(local_up, sun_dir);

    // Keep derivatives & texture lookups in uniform control flow for WGSL validation.
    let raw_px_m = length(fwidth(in.view_rel));
    let px_m = max(raw_px_m, 0.15);
    let env_uv = dir_to_equirect_uv(d);
    let env_lod = clamp(log2(max(px_m * 0.0001022, 1.0)), 0.0, 5.0);
    let env_mask = textureSampleLevel(land_mask_tex, env_wrap_sampler, env_uv, env_lod);
    let on_land = smoothstep(0.18, 0.55, env_mask.r);

    // Close-ground (< ~50-80m) procedural micro-albedo grain & micro-normal bump on land surfaces.
    let is_water_est = clamp(
        (1.0 - smoothstep(0.08, 0.42, env_mask.r))
            + select(0.0, 0.85, (base.b - base.r > 0.015) && env_mask.r < 0.65),
        0.0,
        1.0,
    );
    let micro_w = (1.0 - smoothstep(0.05, 0.80, raw_px_m)) * (1.0 - is_water_est) * (1.0 - map_2d);
    var n_lit = n_mesh;
    var base_micro_rgb = base.rgb;
    if (micro_w > 0.005) {
        let up_ref = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n_mesh.y) > 0.9);
        let t_e = normalize(cross(up_ref, n_mesh));
        let t_n = cross(n_mesh, t_e);
        let h0 = eval_micro_height(in.world_mod_256, raw_px_m);
        let eps = max(raw_px_m * 0.75, 0.06);
        let he = eval_micro_height(in.world_mod_256 + t_e * eps, raw_px_m);
        let hn = eval_micro_height(in.world_mod_256 + t_n * eps, raw_px_m);
        let slope_e = ((he - h0) / eps) * 0.16 * micro_w;
        let slope_n = ((hn - h0) / eps) * 0.16 * micro_w;
        n_lit = normalize(n_mesh - t_e * slope_e - t_n * slope_n);
        let albedo_mod = 1.0 + h0 * (0.24 * micro_w);
        base_micro_rgb = clamp(base.rgb * albedo_mod, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let slope_ndotl = max(dot(n_lit, sun_dir), 0.0);

    // Hardware 9-tap PCF directional shadow sampling (uniform control flow).
    var shadow_factor = 1.0;
    if (shadow_w > 0.001) {
        let pcf = sample_shadow_pcf(in.view_rel, n_mesh, sun_dir, max(cam.weather_opt_params.w, 10.0));
        shadow_factor = mix(1.0, pcf, shadow_w * (1.0 - weather_dark * 0.58));
    }

    // --- Orbital 3D lighting ---
    let slope_shade = clamp(1.0 + (dot(n_lit, sun_dir) - ndotl) * 0.35 * blend_25d, 0.82, 1.18);
    let terminator = smoothstep(-0.14, 0.16, ndotl);
    let tn = ndotl * 7.5;
    let twilight = exp(-tn * tn) * vec3<f32>(0.42, 0.18, 0.06);
    let f1 = 1.0 - max(dot(local_up, view_dir), 0.0);
    let fresnel = f1 * f1 * f1;
    let atmo_rim = vec3<f32>(0.28, 0.56, 1.0)
        * fresnel
        * smoothstep(-0.18, 0.32, ndotl)
        * 0.45
        * (1.0 - blend_25d)
        * (1.0 - smoothstep(0.0, 0.55, map_2d));
    let ocean_night = vec3<f32>(0.048, 0.068, 0.108);
    let land_night = vec3<f32>(0.095, 0.120, 0.174);
    let night_fill = mix(ocean_night, land_night, on_land);
    let day_lit_3d = (night_fill + cam.sun_color.rgb * terminator + twilight) * slope_shade;
    let flat_lit = vec3<f32>(0.98);
    var lit = mix(flat_lit, day_lit_3d, dn_strength);

    // --- Opt-in Realistic 2.5D Mountain Lighting & Cast Shadows ---
    let local_lit_blend = lit_25d_w * blend_25d;
    if (local_lit_blend > 0.001) {
        let sun_elev = dot(local_up, sun_dir);
        let day_t = smoothstep(-0.08, 0.24, sun_elev);
        let golden_t = exp(-pow((sun_elev - 0.04) * 7.2, 2.0));
        let sun_tint = mix(vec3<f32>(1.0, 0.56, 0.26), vec3<f32>(1.02, 0.99, 0.94), smoothstep(0.01, 0.30, sun_elev));
        let weather_sun_atten = 1.0 - clamp(weather_dark * 0.70 + cloud_cov * 0.22, 0.0, 0.85);
        // Normalize diffuse relative to typical overhead imagery luminance so sunlit slopes look crisp,
        // shaded valley/mountain backs drop dramatically into cool blue ambient shadow!
        let direct_intensity = smoothstep(-0.04, 0.12, sun_elev) * weather_sun_atten;
        let slope_term = clamp(slope_ndotl / max(sun_elev, 0.28), 0.0, 1.38);
        let direct_sun = sun_tint * (0.76 * slope_term * direct_intensity * shadow_factor);

        let sky_hemi = 0.5 + 0.5 * dot(n_lit, local_up);
        let day_amb = mix(vec3<f32>(0.22, 0.28, 0.40), vec3<f32>(0.34, 0.42, 0.54), sky_hemi)
            * mix(1.0, 0.72, weather_dark);
        let sunset_amb = vec3<f32>(0.30, 0.22, 0.26) * golden_t * 0.55;
        let night_amb = mix(vec3<f32>(0.055, 0.075, 0.125), vec3<f32>(0.095, 0.120, 0.180), on_land)
            * (0.75 + 0.25 * sky_hemi);
        let ambient_25d = mix(night_amb, day_amb, day_t) + sunset_amb;
        let lit_25d = ambient_25d + direct_sun;
        lit = mix(lit, lit_25d, local_lit_blend);
    }

    var rgb = base_micro_rgb * lit + atmo_rim * dn_strength;

    // --- Lightweight Space-Altitude Orbital Specular Fallback ---
    // Low/mid-altitude oceans render via the native WGPU compute FFT + CDLOD GpuSceneExtension.
    let orbital_alt_m = max(eye_r - 6378137.0, 0.0);
    let orbital_ocean_w = smoothstep(110000.0, 185000.0, orbital_alt_m) * (1.0 - map_2d);
    if (orbital_ocean_w > 0.002) {
        let open_ocean = 1.0 - smoothstep(0.08, 0.56, env_mask.r);
        if (open_ocean > 0.01) {
            let sun_elev_o = dot(local_up, sun_dir);
            let sun_vis_o = smoothstep(-0.02, 0.14, sun_elev_o) * (1.0 - weather_dark * 0.8);
            let half_o = normalize(sun_dir + view_dir);
            let ndoth_o = max(dot(local_up, half_o), 0.0);
            let spec_o = pow(ndoth_o, 42.0) * 0.42 * sun_vis_o * open_ocean * orbital_ocean_w;
            let glint_col = mix(vec3<f32>(1.0, 0.62, 0.30), vec3<f32>(1.0, 0.96, 0.88), smoothstep(0.0, 0.25, sun_elev_o));
            rgb += glint_col * spec_o * max(ocean.basis_up.w, 0.4);
        }
    }

    // --- Night City Lights (orbital 3D Black Marble + crisp close-2.5D street illumination) ---
    let eff_night_city = max(dn_strength * city_strength, local_lit_blend * night_star_w * city_strength);
    if (eff_night_city > 0.001 && on_land > 0.001 && ndotl < 0.06) {
        let night_mask = (1.0 - smoothstep(-0.14, 0.06, ndotl)) * eff_night_city * on_land;
        if (night_mask > 0.001) {
            let eg = env_mask.g;
            let base_lin = select(
                0.0,
                max(eg * eg * (0.75 + 0.25 * eg) - 0.022, 0.0) * 1.0225,
                eg > 0.175,
            );
            var black_marble = base_lin;
            let detail_night_w = 1.0 - smoothstep(350.0, 1100.0, px_m);
            if (in.night_layer != 0u && detail_night_w > 0.005) {
                let nl = i32(in.night_layer);
                let luma_w = vec3<f32>(0.299, 0.587, 0.114);
                let c0 = dot(textureSampleLevel(terrain_atlas, terrain_sampler, in.night_uv, nl, 0.0).rgb, luma_w);
                var raw_tile = c0;
                if (c0 > 0.015) {
                    let hduv = 0.5 / 256.0;
                    let c1 = dot(textureSampleLevel(terrain_atlas, terrain_sampler, clamp(in.night_uv + vec2<f32>(hduv, hduv), vec2<f32>(0.0), vec2<f32>(1.0)), nl, 0.0).rgb, luma_w);
                    let c2 = dot(textureSampleLevel(terrain_atlas, terrain_sampler, clamp(in.night_uv - vec2<f32>(hduv, hduv), vec2<f32>(0.0), vec2<f32>(1.0)), nl, 0.0).rgb, luma_w);
                    raw_tile = c0 * 0.5 + (c1 + c2) * 0.25;
                }
                let tile_lin = max(raw_tile - 0.022, 0.0) * 1.0225;
                black_marble = mix(base_lin, tile_lin, detail_night_w);
            }
            if (black_marble > 0.00018) {
                let bm_srgb = sqrt(clamp(black_marble, 0.0, 1.0));
                let city_core = smoothstep(0.08, 0.48, bm_srgb);
                let corridor = smoothstep(0.02, 0.22, bm_srgb) * 0.22;
                let orbital_city_w = 1.0 - smoothstep(0.08, 0.82, blend_25d);
                let local_city_w = smoothstep(0.12, 0.85, blend_25d);
                var pinpoint = 0.86;
                var corridor_mod = 0.825;
                if (orbital_city_w > 0.01 && px_m < 4500.0) {
                    let p2 = vec2<f32>(d.x - d.z * 0.618034, d.y + d.z * 0.618034);
                    let med_w = 1.0 - smoothstep(1400.0, 4500.0, px_m);
                    let n_block = vnoise2(p2 * 2800.0);
                    let n_street = vnoise2(p2 * 10500.0);
                    let fine_w = 1.0 - smoothstep(160.0, 1200.0, px_m);
                    var sub_grid = 1.0;
                    if (fine_w > 0.02) {
                        let arterial = smoothstep(0.30, 0.88, vnoise2(p2 * 68000.0));
                        let fine_mask = 0.24 + 1.12 * arterial;
                        sub_grid = mix(1.0, fine_mask, fine_w);
                    }
                    let street_grid = smoothstep(0.24, 0.86, n_block * 0.55 + n_street * 0.45);
                    let detail_pin = mix(0.62, 1.38, street_grid * (0.62 + 0.38 * n_street)) * sub_grid;
                    pinpoint = mix(0.86, detail_pin, med_w);
                    corridor_mod = mix(0.825, (0.65 + 0.35 * n_block) * sub_grid, med_w);
                }
                let orbital_luma = (city_core * pinpoint + corridor * corridor_mod) * night_mask * orbital_city_w * 0.92;
                let base_luma = dot(base.rgb, vec3<f32>(0.299, 0.587, 0.114));
                let urban_mat = smoothstep(0.18, 0.52, base_luma)
                    * (1.0 - smoothstep(0.03, 0.10, base.g - max(base.r, base.b)))
                    * (1.0 - smoothstep(0.04, 0.12, base.b - base.r));
                let street_hi = smoothstep(0.36, 0.72, base_luma);
                let local_luma = (bm_srgb * (0.14 + 0.36 * urban_mat + 0.44 * street_hi))
                    * night_mask * local_city_w * 0.58;
                let warm_amber = vec3<f32>(0.97, 0.74, 0.38);
                let warm_white = vec3<f32>(1.0, 0.90, 0.68);
                rgb += mix(warm_amber, warm_white, city_core) * orbital_luma
                     + mix(vec3<f32>(0.96, 0.68, 0.32), vec3<f32>(1.0, 0.88, 0.66), street_hi) * local_luma;
            }
        }
    }

    // --- Weather- & Sky-Matched Aerial Perspective / Precipitation Mist ---
    let morph_fade_2d = 1.0 - smoothstep(0.0, 0.55, map_2d);
    if (blend_25d > 0.01 && morph_fade_2d > 0.001) {
        let view_dist = length(in.view_rel);
        let haze_density = mix(0.000018, 0.00016, weather_haze);
        let haze_near = mix(3500.0, 420.0, weather_haze);
        let haze_far = mix(52000.0, 9500.0, weather_haze);
        let haze_start = smoothstep(haze_near, haze_far, view_dist);
        let aerial_haze = clamp((1.0 - exp(-view_dist * haze_density)) * haze_start * blend_25d * mix(0.68, 0.84, weather_haze), 0.0, 0.82) * morph_fade_2d;

        let day_scale = clamp(max(cam.sky_bottom.b, max(cam.sky_bottom.r, cam.sky_bottom.g)), 0.0, 1.0);
        let classic_haze = vec3<f32>(0.73, 0.85, 0.96) * day_scale * mix(vec3<f32>(1.0), clamp(lit * 1.15, vec3<f32>(0.35), vec3<f32>(1.0)), dn_strength);
        let horiz_dir = normalize(in.view_rel - local_up * dot(in.view_rel, local_up) + local_up * 0.02);
        let phys_haze = eval_sky_reflection(horiz_dir, local_up, sun_dir, 1.0, weather_dark, cloud_cov);
        let horizon_haze_col = mix(classic_haze, phys_haze, max(real_sky_w, weather_haze * 0.65));
        rgb = mix(rgb, horizon_haze_col, aerial_haze);
    }

    if (map_2d > 0.001) {
        rgb = mix(rgb, base.rgb, smoothstep(0.0, 0.95, map_2d));
    }

    return vec4<f32>(rgb, base.a);
}

fn sample_terrain_albedo(in: TerrainVsOut) -> vec4<f32> {
    let primary = textureSample(terrain_atlas, terrain_sampler, in.uv, i32(in.tex_layer));
    let d_blend_x = dpdx(in.blend_uv);
    let d_blend_y = dpdy(in.blend_uv);
    if (in.blend_layer != 0u && in.blend_alpha < 0.999) {
        let prev = textureSampleGrad(
            terrain_atlas,
            terrain_sampler,
            in.blend_uv,
            i32(in.blend_layer),
            d_blend_x,
            d_blend_y,
        );
        return mix(prev, primary, clamp(in.blend_alpha, 0.0, 1.0));
    }
    return primary;
}

@fragment
fn fs_terrain_opaque(in: TerrainVsOut) -> @location(0) vec4<f32> {
    let sampled = sample_terrain_albedo(in);
    return shade_terrain(in, sampled * in.tint);
}

@fragment
fn fs_terrain(in: TerrainVsOut) -> @location(0) vec4<f32> {
    let sampled = sample_terrain_albedo(in);
    let base = sampled * in.tint;
    if (base.a <= 0.001) {
        discard;
    }
    return shade_terrain(in, base);
}

@fragment
fn fs_terrain_water_mask(in: TerrainVsOut) -> @location(0) f32 {
    let sampled = sample_terrain_albedo(in);
    let base = sampled * in.tint;
    if (base.a <= 0.01) {
        discard;
    }
    let d = normalize(in.ecef_pos);
    let env_uv = dir_to_equirect_uv(d);
    let env_mask = textureSampleLevel(land_mask_tex, env_wrap_sampler, env_uv, 0.0);
    let land_r = env_mask.r;

    // Deep continental interior: always land (never paint ocean over dry inland basins).
    if (land_r >= 0.96) {
        return 0.0;
    }

    let r = base.r;
    let g = base.g;
    let b = base.b;
    let max_c = max(r, max(g, b));
    let min_c = min(r, min(g, b));
    let blue_excess = b - r;

    let warm_reject = 1.0 - smoothstep(0.002, 0.024, r - b);
    let foliage_reject = 1.0 - smoothstep(0.006, 0.030, g - b);

    // Open pelagic ocean (`land_r <= 0.04`): keep neutral white/gray clouds as water so clouds
    // never punch holes in deep sea, while STILL protecting small sandy/forested islands and
    // barrier capes narrower than the coarse 39 km/px global landmass mask!
    if (land_r <= 0.04) {
        let island_warm = 1.0 - smoothstep(0.020, 0.055, r - b);
        let island_green = 1.0 - smoothstep(0.022, 0.055, g - b) * smoothstep(0.008, 0.028, g - r);
        return clamp(island_warm * island_green, 0.0, 1.0);
    }

    // Coastal band & islands/bays/estuaries: smooth pixel-accurate classification from native
    // terrain imagery RGB (rejecting warm soil/sand/rock/urban, dark gray roads, green forests,
    // and bright snow/beaches; accepting blue, dark marine, and emerald/turquoise seawater).
    let bright_reject = 1.0 - smoothstep(0.56, 0.76, min_c);
    let cool_sea = smoothstep(0.004, 0.032, blue_excess);
    let dark_sea = (1.0 - smoothstep(0.16, 0.32, max_c))
        * smoothstep(0.002, 0.018, blue_excess)
        * (1.0 - smoothstep(0.004, 0.020, g - b));
    let emerald_sea = smoothstep(0.022, 0.052, blue_excess)
        * smoothstep(0.016, 0.048, g - r)
        * (1.0 - smoothstep(0.40, 0.54, r));
    return clamp(
        max(max(cool_sea, dark_sea), emerald_sea) * warm_reject * foliage_reject * bright_reject,
        0.0,
        1.0,
    );
}
"#;

const TERRAIN_SHADOW_WGSL: &str = r#"
struct GpuCameraUniforms {
    view_proj_rte: mat4x4<f32>,
    inv_view_proj_rte: mat4x4<f32>,
    ecef_from_icrf: mat4x4<f32>,
    icrf_from_ecef: mat4x4<f32>,
    light_view_proj_rte: mat4x4<f32>,
    eye_high: vec4<f32>,
    eye_low: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    sky_top: vec4<f32>,
    sky_bottom: vec4<f32>,
    moon_dir: vec4<f32>,
    env_params: vec4<f32>,
    cloud_params: vec4<f32>,
    viewport_wh: vec4<f32>,
    atmo_25d_params: vec4<f32>,
    weather_opt_params: vec4<f32>,
    cloud_tint_params: vec4<f32>,
    view_flags: vec4<f32>,
}

struct GpuTileVertex {
    pos_u: vec4<f32>,
    norm_v: vec4<f32>,
}

struct GpuTileInstance {
    center_high: vec4<f32>,
    center_low: vec4<f32>,
    uv_rect: vec4<f32>,
    night_uv_rect: vec4<f32>,
    blend_uv_rect: vec4<f32>,
    tint: vec4<f32>,
    tile_meta: vec4<u32>,
    blend_meta: vec4<u32>,
}

@group(0) @binding(0) var<uniform> cam: GpuCameraUniforms;
@group(0) @binding(1) var<storage, read> vertices: array<GpuTileVertex>;
@group(0) @binding(2) var<storage, read> instances: array<GpuTileInstance>;

@vertex
fn vs_terrain_shadow(
    @builtin(vertex_index) local_v: u32,
    @builtin(instance_index) inst_id: u32,
) -> @builtin(position) vec4<f32> {
    let inst = instances[inst_id];
    let v = vertices[inst.tile_meta.x + local_v];
    let center_rel = (inst.center_high.xyz - cam.eye_high.xyz)
                   + (inst.center_low.xyz - cam.eye_low.xyz);
    let world_rel = center_rel + v.pos_u.xyz;
    return cam.light_view_proj_rte * vec4<f32>(world_rel, 1.0);
}
"#;

const CLOUD_SHELL_WGSL: &str = r#"
struct GpuCameraUniforms {
    view_proj_rte: mat4x4<f32>,
    inv_view_proj_rte: mat4x4<f32>,
    ecef_from_icrf: mat4x4<f32>,
    icrf_from_ecef: mat4x4<f32>,
    light_view_proj_rte: mat4x4<f32>,
    eye_high: vec4<f32>,
    eye_low: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    sky_top: vec4<f32>,
    sky_bottom: vec4<f32>,
    moon_dir: vec4<f32>,
    env_params: vec4<f32>,
    cloud_params: vec4<f32>,
    viewport_wh: vec4<f32>,
    atmo_25d_params: vec4<f32>,
    weather_opt_params: vec4<f32>,
    cloud_tint_params: vec4<f32>,
    view_flags: vec4<f32>,
}

@group(0) @binding(0) var<uniform> cam: GpuCameraUniforms;
@group(0) @binding(1) var cloud_tex: texture_2d<f32>;
@group(0) @binding(2) var cloud_sampler: sampler;
@group(0) @binding(3) var cloud_noise_tex: texture_2d<f32>;
@group(0) @binding(4) var cloud_noise_sampler: sampler;

struct CloudOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) unit_pos: vec3<f32>,
    @location(1) uv_par: vec4<f32>,
    @location(2) params_fs: vec4<f32>,
    @location(3) light_ts_term: vec4<f32>,
    @location(4) view_ts_haze: vec4<f32>,
    @location(5) sun_ts_lod: vec4<f32>,
    @location(6) grad_step_bic: vec4<f32>,
}

fn sample_cloud_density(uv: vec2<f32>, lod: f32) -> f32 {
    return textureSampleLevel(cloud_tex, cloud_sampler, uv, lod).r;
}

fn sample_cloud_bicubic_density(uv: vec2<f32>, dims: vec2<f32>, inv_dims: vec2<f32>) -> f32 {
    let tc = uv * dims - vec2<f32>(0.5, 0.5);
    let i = floor(tc);
    let f = clamp(tc - i, vec2<f32>(0.0), vec2<f32>(1.0));
    let f2 = f * f;
    let f3 = f2 * f;

    let omf = vec2<f32>(1.0) - f;
    let w0 = omf * omf * omf * (1.0 / 6.0);
    let w1 = (3.0 * f3 - 6.0 * f2 + vec2<f32>(4.0)) * (1.0 / 6.0);
    let w2 = (-3.0 * f3 + 3.0 * f2 + 3.0 * f + vec2<f32>(1.0)) * (1.0 / 6.0);
    let w3 = f3 * (1.0 / 6.0);

    let g0 = w0 + w1;
    let g1 = w2 + w3;
    let u0 = fract((i.x - 0.5 + w1.x / max(g0.x, 1e-5)) * inv_dims.x);
    let u1 = fract((i.x + 1.5 + w3.x / max(g1.x, 1e-5)) * inv_dims.x);
    let v0 = clamp((i.y - 0.5 + w1.y / max(g0.y, 1e-5)) * inv_dims.y, 0.001, 0.999);
    let v1 = clamp((i.y + 1.5 + w3.y / max(g1.y, 1e-5)) * inv_dims.y, 0.001, 0.999);

    let c00 = sample_cloud_density(vec2<f32>(u0, v0), 0.0);
    let c10 = sample_cloud_density(vec2<f32>(u1, v0), 0.0);
    let c01 = sample_cloud_density(vec2<f32>(u0, v1), 0.0);
    let c11 = sample_cloud_density(vec2<f32>(u1, v1), 0.0);

    let top = mix(c10, c00, g0.x);
    let bot = mix(c11, c01, g0.x);
    return mix(bot, top, g0.y);
}

fn cloud_density_to_height(d: f32) -> f32 {
    let x = clamp(d, 0.0, 1.0);
    let dome = smoothstep(0.06, 0.88, x);
    return dome * (0.65 + 0.35 * x * (2.0 - x));
}

@vertex
fn vs_cloud(@location(0) pos_u: vec4<f32>, @location(1) norm_v: vec4<f32>) -> CloudOut {
    let base_cloud_r = 6391500.0;
    let r_earth = 6378137.0;
    let d = normalize(pos_u.xyz);
    let eye_pos = cam.eye_high.xyz + cam.eye_low.xyz;
    let eye_r = max(length(eye_pos), 1.0);
    let eye_alt = max(eye_r - r_earth, 0.0);
    let eye_dir = eye_pos / eye_r;
    let below_clouds = select(0.0, 1.0, eye_r < base_cloud_r);
    let horiz_cos = r_earth / max(eye_r, r_earth);
    let above_shell = max(eye_r - base_cloud_r, 0.0);
    let vert_disp_w = smoothstep(18000.0, 75000.0, above_shell)
        * (1.0 - smoothstep(110000.0, 220000.0, above_shell));

    let u_unwrapped = atan2(d.y, d.x) * 0.15915494309 + 0.5;
    let v_unwrapped = clamp(0.5 - asin(clamp(d.z, -1.0, 1.0)) * 0.31830988618, 0.001, 0.999);

    var cloud_r = base_cloud_r;
    if (vert_disp_w > 0.001 && dot(d, eye_dir) > horiz_cos - 0.16) {
        let u_v = fract(u_unwrapped + cam.cloud_params.y * 0.15915494309);
        let h_vert = cloud_density_to_height(sample_cloud_density(vec2<f32>(u_v, v_unwrapped), 2.5));
        cloud_r = mix(base_cloud_r, 6390200.0 + h_vert * 4200.0, vert_disp_w);
    }

    let world_pos = d * cloud_r;
    let world_rel = (world_pos - cam.eye_high.xyz) - cam.eye_low.xyz;
    var clip = cam.view_proj_rte * vec4<f32>(world_rel, 1.0);
    if (clip.w > 0.0) {
        clip.z = min(clip.z, clip.w * 0.9995);
    }

    let opacity = clamp(cam.cloud_params.x + cam.viewport_wh.w, 0.0, 1.0);
    let detail_w = 1.0 - smoothstep(120000.0, 2200000.0, eye_alt);
    let mode_25d = smoothstep(0.15, 0.75, clamp(max(detail_w, below_clouds), 0.0, 1.0));
    let gate_25d = smoothstep(0.85, 0.995, mode_25d);
    let cover_boost = clamp(cam.cloud_tint_params.w, 0.0, 1.0) * below_clouds;
    let coarse_gate = mix(0.014, mix(0.212, 0.015, cover_boost), gate_25d);

    let shell_pos = d * base_cloud_r;
    let view_vec = shell_pos - eye_pos;
    let view_dist = max(length(view_vec), 1.0);
    let view_dir = view_vec / view_dist;

    let above_fade = smoothstep(1500.0, 160000.0, max(eye_r - base_cloud_r, 0.0));
    let below_fade = smoothstep(1200.0, 9000.0, max(base_cloud_r - eye_r, 0.0));
    let plane_alt_fade = mix(0.24, 1.0, mix(above_fade, below_fade, below_clouds));
    let ray_prox_fade = mix(0.78, 1.0, smoothstep(600.0, 10000.0, view_dist));
    let horiz_sin = -sqrt(max(eye_r * eye_r - r_earth * r_earth, 0.0)) / max(eye_r, r_earth);
    let ray_elev = dot(view_dir, eye_dir) - horiz_sin;
    let sky_hemi_fade = mix(1.0, smoothstep(-0.015, 0.035, ray_elev), below_clouds);
    let cross_fade = plane_alt_fade * ray_prox_fade * sky_hemi_fade;

    let low_alt_factor = 1.0 - smoothstep(40000.0, 350000.0, eye_alt);
    let horizon_graze = abs(dot(view_dir, d));
    let dist_persp_fade = 1.0 - 0.58 * smoothstep(55000.0, 260000.0, view_dist) * below_clouds;
    let horizon_fade = mix(1.0, smoothstep(0.004, 0.055, horizon_graze), low_alt_factor) * dist_persp_fade;

    let sun_dir = normalize(cam.sun_dir.xyz);
    let ndotl = dot(d, sun_dir);
    let dn_strength = clamp(cam.env_params.x, 0.0, 1.0);
    let term = smoothstep(-0.14, 0.18, ndotl);
    let night_fade = mix(0.14, 1.0, mix(1.0, term, dn_strength));
    let lit_mask = mix(night_fade, 1.0, below_clouds);
    let layer_translucency = mix(1.0, mix(0.88, 0.96, cover_boost), below_clouds);
    let common_alpha = opacity * lit_mask * cross_fade * horizon_fade * layer_translucency;

    let east_raw = vec3<f32>(-d.y, d.x, 0.0);
    let east_len = length(east_raw);
    let t_east = select(vec3<f32>(1.0, 0.0, 0.0), east_raw / max(east_len, 1e-5), east_len > 1e-4);
    let t_north = normalize(cross(d, t_east));

    let v_east = dot(view_dir, t_east);
    let v_north = dot(view_dir, t_north);
    let v_up = dot(view_dir, d);
    let v_rad = max(abs(v_up), 0.25);
    let par_amp = mix(0.0015, 0.00075, mode_25d) / v_rad;
    let east_scale = clamp(east_len, 0.25, 1.0);
    let par_vec = vec2<f32>(v_east * par_amp * east_scale, v_north * par_amp);

    let unlit_key = normalize(d * 0.52 + t_north * 0.62 - t_east * 0.58);
    let relief_light = normalize(mix(unlit_key, normalize(sun_dir + d * 0.28), max(dn_strength, cam.atmo_25d_params.x) * 0.75));
    let light_ts = vec3<f32>(dot(relief_light, t_east), dot(relief_light, t_north), dot(relief_light, d));
    let sun_ts = vec3<f32>(dot(sun_dir, t_east), dot(sun_dir, t_north), ndotl);
    let uv_lod = clamp(0.6931472 * smoothstep(2200000.0, 14000000.0, eye_alt), 0.0, 3.0);
    let cloud_haze_t = smoothstep(25000.0, 180000.0, view_dist) * 0.65 * below_clouds;

    let dims = max(vec2<f32>(textureDimensions(cloud_tex, 0)), vec2<f32>(1.0));
    let step_scale = mix(1.75, 1.35, detail_w);
    let bicubic_w = 1.0 - smoothstep(70000.0, 220000.0, eye_alt);

    var out: CloudOut;
    out.clip_pos = clip;
    out.unit_pos = d;
    out.uv_par = vec4<f32>(u_unwrapped, v_unwrapped, par_vec.x, par_vec.y);
    out.params_fs = vec4<f32>(common_alpha, coarse_gate, detail_w, mode_25d);
    out.light_ts_term = vec4<f32>(light_ts, term);
    out.view_ts_haze = vec4<f32>(v_east, v_north, v_up, cloud_haze_t);
    out.sun_ts_lod = vec4<f32>(sun_ts, uv_lod);
    out.grad_step_bic = vec4<f32>(step_scale / dims.x, step_scale / dims.y, bicubic_w, below_clouds);
    return out;
}

@fragment
fn fs_cloud(in: CloudOut) -> @location(0) vec4<f32> {
    let common_alpha = in.params_fs.x;
    if (common_alpha <= 0.004) {
        return vec4<f32>(0.0);
    }

    let d = in.unit_pos;
    var u_unwrapped = in.uv_par.x;
    var v_base = in.uv_par.y;
    let d_xy_r = sqrt(max(d.x * d.x + d.y * d.y, 0.0));
    if ((d.x < 0.0 && abs(d.y) < max(d_xy_r * 0.45, 0.06)) || abs(d.z) > 0.85) {
        let dn = normalize(d);
        let az = select(0.0, atan2(dn.y, dn.x), dot(dn.xy, dn.xy) > 1e-10);
        u_unwrapped = az * 0.15915494309 + 0.5;
        v_base = clamp(0.5 - asin(clamp(dn.z, -1.0, 1.0)) * 0.31830988618, 0.001, 0.999);
    }
    let u_base = fract(u_unwrapped + cam.cloud_params.y * 0.15915494309);
    let uv_lod = in.sun_ts_lod.w;

    let cover_boost = clamp(cam.cloud_tint_params.w, 0.0, 1.0) * in.grad_step_bic.w;
    let d_coarse = sample_cloud_density(vec2<f32>(u_base, v_base), max(uv_lod, 2.0));
    if (d_coarse + cover_boost * 0.65 <= in.params_fs.y) {
        return vec4<f32>(0.0);
    }

    let detail_w = in.params_fs.z;
    let mode_25d = in.params_fs.w;
    let h_off = cloud_density_to_height(d_coarse) - 0.22;
    let u = fract(u_base - in.uv_par.z * h_off);
    let v = clamp(v_base + in.uv_par.w * h_off, 0.001, 0.999);

    let p_cloud2 = vec2<f32>(d.x - d.z * 0.618034, d.y + d.z * 0.618034);
    let noise_uv = p_cloud2 * 26.5625 + vec2<f32>(cam.cloud_params.z * 0.000005625, 0.0);

    let d_c_lin = sample_cloud_density(vec2<f32>(u, v), uv_lod);
    let d_e = sample_cloud_density(vec2<f32>(fract(u + in.grad_step_bic.x), v), uv_lod);
    let d_n = sample_cloud_density(vec2<f32>(u, clamp(v - in.grad_step_bic.y, 0.001, 0.999)), uv_lod);
    let ns_all = textureSampleLevel(cloud_noise_tex, cloud_noise_sampler, noise_uv, 0.0);

    var d_c_base = d_c_lin;
    let bicubic_w = in.grad_step_bic.z;
    if (bicubic_w > 0.02) {
        let dims = max(vec2<f32>(textureDimensions(cloud_tex, 0)), vec2<f32>(1.0));
        d_c_base = mix(d_c_lin, sample_cloud_bicubic_density(vec2<f32>(u, v), dims, 1.0 / dims), bicubic_w);
    }
    let warp_delta = (ns_all.ba - vec2<f32>(0.5)) * (0.55 * detail_w);
    let d_c = clamp(
        d_c_base + warp_delta.x * (d_e - d_c_lin) + warp_delta.y * (d_n - d_c_lin) + cover_boost * 0.55,
        0.0,
        1.0,
    );

    let crisp_3d = d_c * (0.35 + 0.65 * d_c);
    let base_density = 0.56 * d_c + 0.22 * (d_e + d_n);
    let clear_cut = smoothstep(0.14, 0.54, base_density);
    let fbm = ns_all.x * 0.65 + ns_all.y * 0.35;
    let fbm_billow = (fbm - 0.5) * 0.16 * detail_w;
    let eroded = clamp(clear_cut * (0.44 + fbm * 1.16) - 0.13, 0.0, 1.0);
    let refined = mix(clear_cut, eroded, detail_w * 0.88);

    let sigmoid_approx = smoothstep(0.11, 0.75, refined);
    let hard_zero_gate = smoothstep(0.13, 0.31, refined);
    let mask_25d = clamp(sigmoid_approx * hard_zero_gate * 1.04, 0.0, 1.0);
    let mask_density = mix(crisp_3d, mask_25d, mode_25d);

    let alpha = mask_density * common_alpha;
    if (alpha <= 0.003) {
        return vec4<f32>(0.0);
    }

    let h_c = clamp(cloud_density_to_height(d_c) + fbm_billow, 0.0, 1.0);
    let h_e = cloud_density_to_height(d_e);
    let h_n = cloud_density_to_height(d_n);
    let h_smooth = clamp(0.52 * h_c + 0.24 * (h_e + h_n), 0.0, 1.0);

    let normal_amp = mix(3.4, 2.2, detail_w);
    let dh_east = (h_e - h_c) * 2.0;
    let dh_north = (h_n - h_c) * 2.0;
    let n_ts = normalize(vec3<f32>(-dh_east * normal_amp, -dh_north * normal_amp, 1.0));

    let light_ts = in.light_ts_term.xyz;
    let slope_lit = clamp(dot(n_ts, light_ts), 0.0, 1.0);
    let horizon_shadow = clamp(-(dh_east * light_ts.x - dh_north * light_ts.y) * 1.15, -0.28, 0.28);
    let height_ao = mix(0.68, 1.06, smoothstep(0.05, 0.85, h_smooth));
    let rim_base = 1.0 - clamp(abs(dot(in.view_ts_haze.xyz, n_ts)), 0.0, 1.0);
    let silver_rim = (rim_base * rim_base * rim_base)
        * smoothstep(0.12, 0.52, d_c)
        * (1.0 - smoothstep(0.58, 0.92, d_c))
        * 0.18;

    let below_clouds = in.grad_step_bic.w;
    let relief_factor = clamp(0.55 + slope_lit * 0.45 + horizon_shadow * 0.65, 0.0, 1.0);
    let tex_tint = clamp(height_ao * (0.86 + horizon_shadow * 0.45) + silver_rim, 0.68, 1.08);
    let shade_base = mix(
        vec3<f32>(0.62, 0.69, 0.79),
        vec3<f32>(0.995, 0.998, 1.0),
        clamp(h_smooth * 0.62 + relief_factor * 0.46, 0.0, 1.0),
    ) * tex_tint;
    let below_shade = mix(
        vec3<f32>(0.70, 0.76, 0.85),
        vec3<f32>(0.99, 0.995, 1.0),
        clamp((1.0 - h_smooth * 0.35) * 0.45 + relief_factor * 0.55, 0.0, 1.0),
    ) * clamp(tex_tint * 1.03, 0.74, 1.06);
    let flat_cloud = mix(shade_base, below_shade, below_clouds);

    let ndotl = in.sun_ts_lod.z;
    let sn = ndotl * 7.5;
    let sn2 = sn * sn;
    let sunset = (1.0 / (1.0 + sn2 + 0.5 * sn2 * sn2)) * vec3<f32>(0.54, 0.24, 0.09);
    let sun_slope = smoothstep(-0.10, 0.65, dot(n_ts, in.sun_ts_lod.xyz));
    let term = in.light_ts_term.w;
    let dn_strength = clamp(cam.env_params.x, 0.0, 1.0);
    let real_sky_w = clamp(cam.atmo_25d_params.x, 0.0, 1.0);
    let weather_dark = clamp(cam.weather_opt_params.x, 0.0, 1.0);

    let day_cloud = (vec3<f32>(0.04, 0.06, 0.10) + cam.sun_color.rgb * term * mix(0.76, 1.12, sun_slope) + sunset) * tex_tint;
    let below_lit_blend = max(dn_strength * (1.0 - below_clouds), real_sky_w * below_clouds);
    var rgb = mix(flat_cloud, day_cloud, below_lit_blend);

    // Unified Base Weather API cloud storm darkening & tint (bright cumulus -> brooding nimbostratus!).
    let storm_dark_w = clamp(weather_dark, 0.0, 1.0) * below_clouds;
    if (storm_dark_w > 0.002) {
        let day_t = mix(1.0, smoothstep(-0.08, 0.22, ndotl), real_sky_w);
        let storm_underbelly = mix(vec3<f32>(0.03, 0.04, 0.06), vec3<f32>(0.24, 0.28, 0.34), day_t)
                             * mix(0.76, 1.12, relief_factor);
        rgb = mix(rgb, storm_underbelly, storm_dark_w * 0.78);
    }
    rgb *= cam.cloud_tint_params.xyz;

    let cloud_haze_t = in.view_ts_haze.w;
    if (cloud_haze_t > 0.001) {
        let day_scale = clamp(max(cam.sky_bottom.b, max(cam.sky_bottom.r, cam.sky_bottom.g)), 0.0, 1.0);
        let classic_fog = vec3<f32>(0.75, 0.86, 0.96) * day_scale;
        let day_t = smoothstep(-0.08, 0.24, ndotl);
        let golden_t = exp(-pow((ndotl - 0.03) * 7.5, 2.0));
        var phys_fog = mix(vec3<f32>(0.022, 0.036, 0.066), mix(vec3<f32>(0.92, 0.48, 0.20), vec3<f32>(0.72, 0.85, 0.96), smoothstep(0.02, 0.32, ndotl)), day_t)
                     + vec3<f32>(0.25, 0.12, 0.06) * golden_t;
        phys_fog = mix(phys_fog, vec3<f32>(0.28, 0.32, 0.38) * max(day_t, 0.08), weather_dark * 0.72);
        rgb = mix(rgb, mix(classic_fog, phys_fog, real_sky_w), cloud_haze_t);
    }

    return vec4<f32>(rgb, alpha);
}
"#;

const DYNAMIC_MESH_WGSL: &str = r#"
struct GpuCameraUniforms {
    view_proj_rte: mat4x4<f32>,
    inv_view_proj_rte: mat4x4<f32>,
    ecef_from_icrf: mat4x4<f32>,
    icrf_from_ecef: mat4x4<f32>,
    light_view_proj_rte: mat4x4<f32>,
    eye_high: vec4<f32>,
    eye_low: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    sky_top: vec4<f32>,
    sky_bottom: vec4<f32>,
    moon_dir: vec4<f32>,
    env_params: vec4<f32>,
    cloud_params: vec4<f32>,
    viewport_wh: vec4<f32>,
    atmo_25d_params: vec4<f32>,
    weather_opt_params: vec4<f32>,
    cloud_tint_params: vec4<f32>,
    view_flags: vec4<f32>,
}

struct GpuDynamicUniforms {
    anchor_high: vec4<f32>,
    anchor_low: vec4<f32>,
    color: vec4<f32>,
    dyn_meta: vec4<u32>,
}

@group(0) @binding(0) var<uniform> cam: GpuCameraUniforms;
@group(0) @binding(1) var<uniform> dyn_u: GpuDynamicUniforms;

struct DynVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) unlit: u32,
}

@vertex
fn vs_dynamic(
    @location(0) pos_u: vec4<f32>,
    @location(1) norm_v: vec4<f32>,
) -> DynVsOut {
    let center_rel = (dyn_u.anchor_high.xyz - cam.eye_high.xyz)
                   + (dyn_u.anchor_low.xyz - cam.eye_low.xyz);
    let world_rel = center_rel + pos_u.xyz;
    var out: DynVsOut;
    out.clip_pos = cam.view_proj_rte * vec4<f32>(world_rel, 1.0);
    out.normal = norm_v.xyz;
    out.color = dyn_u.color;
    out.unlit = dyn_u.dyn_meta.x;
    return out;
}

@fragment
fn fs_dynamic(in: DynVsOut) -> @location(0) vec4<f32> {
    if (in.unlit != 0u) {
        return in.color;
    }
    let len_sq = dot(in.normal, in.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), normalize(in.normal), len_sq > 0.0001);
    let ndotl = max(dot(n, normalize(cam.sun_dir.xyz)), 0.0);
    let dn = max(clamp(cam.env_params.x, 0.0, 1.0), clamp(cam.atmo_25d_params.z * cam.env_params.z, 0.0, 1.0));
    let flat_lit = vec3<f32>(0.85) + vec3<f32>(0.22) * ndotl;
    let day_lit = cam.ambient_color.rgb + cam.sun_color.rgb * ndotl;
    let lit = mix(flat_lit, day_lit, dn);
    return vec4<f32>(in.color.rgb * lit, in.color.a);
}
"#;

const GEO_OBJECT_WGSL: &str = r#"
struct GpuCameraUniforms {
    view_proj_rte: mat4x4<f32>,
    inv_view_proj_rte: mat4x4<f32>,
    ecef_from_icrf: mat4x4<f32>,
    icrf_from_ecef: mat4x4<f32>,
    light_view_proj_rte: mat4x4<f32>,
    eye_high: vec4<f32>,
    eye_low: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    sky_top: vec4<f32>,
    sky_bottom: vec4<f32>,
    moon_dir: vec4<f32>,
    env_params: vec4<f32>,
    cloud_params: vec4<f32>,
    viewport_wh: vec4<f32>,
    atmo_25d_params: vec4<f32>,
    weather_opt_params: vec4<f32>,
    cloud_tint_params: vec4<f32>,
    view_flags: vec4<f32>,
}

struct GpuGeoInstance {
    anchor_high: vec4<f32>,
    anchor_low: vec4<f32>,
    col0: vec4<f32>,
    col1: vec4<f32>,
    col2: vec4<f32>,
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    specular_ior: vec4<f32>,
    clearcoat_spec: vec4<f32>,
    aniso_height: vec4<f32>,
    sheen_irid: vec4<f32>,
    irid_trans: vec4<f32>,
    attenuation: vec4<f32>,
    subsurface: vec4<f32>,
    uv_params: vec4<f32>,
    uv_rotation_rad: f32,
    subsurface_radius: f32,
    flags: u32,
    mode_bits: u32,
}

@group(0) @binding(0) var<uniform> cam: GpuCameraUniforms;
@group(0) @binding(1) var<storage, read> geo_instances: array<GpuGeoInstance>;
@group(1) @binding(0) var shadow_map: texture_depth_2d;
@group(1) @binding(1) var shadow_sampler: sampler_comparison;
@group(2) @binding(0) var geo_albedo_tex: texture_2d<f32>;
@group(2) @binding(1) var geo_albedo_sampler: sampler;
@group(2) @binding(2) var geo_normal_tex: texture_2d<f32>;
@group(2) @binding(3) var geo_mr_tex: texture_2d<f32>;
@group(2) @binding(4) var geo_ao_tex: texture_2d<f32>;
@group(2) @binding(5) var geo_emissive_tex: texture_2d<f32>;
@group(2) @binding(6) var geo_clearcoat_tex: texture_2d<f32>;
@group(2) @binding(7) var geo_anisotropy_tex: texture_2d<f32>;
@group(2) @binding(8) var geo_sheen_tex: texture_2d<f32>;
@group(2) @binding(9) var geo_transmission_tex: texture_2d<f32>;
@group(2) @binding(10) var geo_height_tex: texture_2d<f32>;

struct GeoVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_rel: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) vert_color: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) inst_idx: u32,
}

@vertex
fn vs_geo_object(
    @location(0) pos_u: vec4<f32>,
    @location(1) norm_v: vec4<f32>,
    @location(2) vert_color: vec4<f32>,
    @builtin(instance_index) inst_idx: u32,
) -> GeoVsOut {
    let inst = geo_instances[inst_idx];
    let c0 = inst.col0.xyz;
    let c1 = inst.col1.xyz;
    let c2 = inst.col2.xyz;

    let center_rel = (inst.anchor_high.xyz - cam.eye_high.xyz)
                   + (inst.anchor_low.xyz - cam.eye_low.xyz);
    let local_offset = c0 * pos_u.x + c1 * pos_u.y + c2 * pos_u.z;
    let world_rel = center_rel + local_offset;

    let adj0 = cross(c1, c2);
    let adj1 = cross(c2, c0);
    let adj2 = cross(c0, c1);
    var world_n = adj0 * norm_v.x + adj1 * norm_v.y + adj2 * norm_v.z;
    if (dot(world_n, world_n) < 1e-12) {
        world_n = c0 * norm_v.x + c1 * norm_v.y + c2 * norm_v.z;
    }

    var out: GeoVsOut;
    out.clip_pos = cam.view_proj_rte * vec4<f32>(world_rel, 1.0);
    out.world_rel = world_rel;
    out.normal = world_n;
    out.vert_color = vert_color;
    out.uv = vec2<f32>(pos_u.w, norm_v.w);
    out.inst_idx = inst_idx;
    return out;
}

const GEO_PI: f32 = 3.14159265359;
const GEO_INV_PI: f32 = 0.31830988618;

fn geo_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
}

fn geo_linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
}

fn geo_aces_filmic(x: vec3<f32>) -> vec3<f32> {
    // Narkowicz ACES Filmic curve calibrated with 0.72 pre-exposure to preserve linear mid-gray
    // while rolling off HDR emissive radiance (1.0..50.0) and bright specular peaks smoothly.
    let v = max(x, vec3<f32>(0.0)) * 0.72;
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((v * (a * v + b)) / (v * (c * v + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn geo_d_ggx(ndoth: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let denom = ndoth * ndoth * (a2 - 1.0) + 1.0;
    return a2 / max(GEO_PI * denom * denom, 1e-6);
}

fn geo_v_smith_ggx_correlated(ndotv: f32, ndotl: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let ggxv = ndotl * sqrt(ndotv * ndotv * (1.0 - a2) + a2);
    let ggxl = ndotv * sqrt(ndotl * ndotl * (1.0 - a2) + a2);
    return 0.5 / max(ggxv + ggxl, 1e-5);
}

fn geo_d_ggx_aniso(ndoth: f32, tdoth: f32, bdoth: f32, at_r: f32, ab_r: f32) -> f32 {
    let a2 = at_r * ab_r;
    let v = vec3<f32>(ab_r * tdoth, at_r * bdoth, a2 * ndoth);
    let v2 = dot(v, v);
    let w2 = a2 / max(v2, 1e-6);
    return a2 * w2 * w2 * GEO_INV_PI;
}

fn geo_v_smith_ggx_correlated_aniso(
    ndotv: f32,
    ndotl: f32,
    tdotv: f32,
    bdotv: f32,
    tdotl: f32,
    bdotl: f32,
    at_r: f32,
    ab_r: f32,
) -> f32 {
    let lv = ndotl * length(vec3<f32>(at_r * tdotv, ab_r * bdotv, ndotv));
    let ll = ndotv * length(vec3<f32>(at_r * tdotl, ab_r * bdotl, ndotl));
    return 0.5 / max(lv + ll, 1e-5);
}

fn geo_f_schlick(u: f32, f0: vec3<f32>, f90: vec3<f32>) -> vec3<f32> {
    let x = clamp(1.0 - u, 0.0, 1.0);
    let x2 = x * x;
    return f0 + (f90 - f0) * (x2 * x2 * x);
}

fn geo_env_brdf_approx(f0: vec3<f32>, f90: vec3<f32>, roughness: f32, ndotv: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * ndotv)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return max(f0 * ab.x + f90 * ab.y, vec3<f32>(0.0));
}

fn geo_d_charlie(sheen_roughness: f32, ndoth: f32) -> f32 {
    let r = clamp(sheen_roughness, 0.04, 1.0);
    let inv_r = 1.0 / (r * r);
    let sin2h = max(1.0 - ndoth * ndoth, 0.0078125);
    return (2.0 + inv_r) * pow(sin2h, inv_r * 0.5) / (2.0 * GEO_PI);
}

fn geo_v_neubelt(ndotv: f32, ndotl: f32) -> f32 {
    return 1.0 / max(4.0 * (ndotl + ndotv - ndotl * ndotv), 1e-4);
}

// Exact Airy thin-film spectral Fresnel interference across visible RGB wavelengths (650/532/460 nm).
fn geo_eval_iridescence(
    outside_ior: f32,
    eta2: f32,
    cos_theta1: f32,
    thickness_nm: f32,
    base_f0: vec3<f32>,
) -> vec3<f32> {
    let ratio = outside_ior / max(eta2, 1.0);
    let sin2_t2 = ratio * ratio * max(1.0 - cos_theta1 * cos_theta1, 0.0);
    let cos_t2 = sqrt(max(1.0 - sin2_t2, 0.0));
    let opd = 2.0 * eta2 * thickness_nm * cos_t2;

    let r12_0 = (outside_ior - eta2) / (outside_ior + eta2);
    let r12_b = r12_0 * r12_0;
    let r12 = r12_b + (1.0 - r12_b) * pow(clamp(1.0 - cos_theta1, 0.0, 1.0), 5.0);
    let phi12 = select(0.0, GEO_PI, eta2 > outside_ior);

    let sqrt_f0 = sqrt(clamp(base_f0, vec3<f32>(0.0), vec3<f32>(0.99)));
    let eta3 = (vec3<f32>(1.0) + sqrt_f0) / max(vec3<f32>(1.0) - sqrt_f0, vec3<f32>(0.005));
    let r23_0 = (vec3<f32>(eta2) - eta3) / (vec3<f32>(eta2) + eta3);
    let r23_b = r23_0 * r23_0;
    let r23 = r23_b + (vec3<f32>(1.0) - r23_b) * pow(clamp(1.0 - cos_t2, 0.0, 1.0), 5.0);
    let phi23 = select(vec3<f32>(0.0), vec3<f32>(GEO_PI), eta3 > vec3<f32>(eta2));

    let phi = (2.0 * GEO_PI * opd) / vec3<f32>(650.0, 532.0, 460.0) + phi23 - vec3<f32>(phi12);
    let r12_v = vec3<f32>(r12);
    let cross_term = 2.0 * sqrt(max(r12_v * r23, vec3<f32>(0.0))) * cos(phi);
    let num = r12_v + r23 + cross_term;
    let den = vec3<f32>(1.0) + r12_v * r23 + cross_term;
    return clamp(num / max(den, vec3<f32>(1e-5)), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn geo_eval_env_ibl(
    dir: vec3<f32>,
    roughness: f32,
    local_up: vec3<f32>,
    sun_dir: vec3<f32>,
    dn: f32,
    day_t: f32,
    overcast: f32,
) -> vec3<f32> {
    let key_align = max(dot(dir, sun_dir), 0.0);
    let r2 = roughness * roughness;

    // Studio dome environment (RetainedScene3D previews & dn == 0)
    let st_y = clamp(dir.y, -1.0, 1.0);
    let st_hemi = 0.5 + 0.5 * st_y;
    let st_zenith = vec3<f32>(0.60, 0.66, 0.76);
    let st_horizon = vec3<f32>(0.38, 0.42, 0.47);
    let st_ground = vec3<f32>(0.13, 0.14, 0.17);
    let st_sharp = select(
        mix(st_ground, st_horizon, smoothstep(-0.75, 0.0, st_y)),
        mix(st_horizon, st_zenith, smoothstep(0.0, 0.85, st_y)),
        st_y >= 0.0,
    );
    let st_softbox = geo_srgb_to_linear(max(cam.sun_color.rgb, vec3<f32>(0.25)))
        * pow(key_align, mix(40.0, 3.5, r2)) * mix(0.85, 0.16, roughness);
    let st_avg = mix(st_ground, st_zenith, 0.52) * (0.76 + 0.34 * st_hemi);
    let studio_env = mix(st_sharp + st_softbox, st_avg + st_softbox * 0.30, r2);

    // Planetary outdoor sky/ground hemisphere environment (EarthViewport & dn > 0)
    let pl_y = clamp(dot(dir, local_up), -1.0, 1.0);
    let sky_top_lin = max(geo_srgb_to_linear(cam.sky_top.rgb), vec3<f32>(0.14, 0.24, 0.46) * day_t);
    let sky_bot_lin = max(geo_srgb_to_linear(cam.sky_bottom.rgb), vec3<f32>(0.34, 0.42, 0.54) * day_t);
    let ground_lin = vec3<f32>(0.07, 0.08, 0.10) * mix(0.25, 1.0, day_t);
    let amb_lin = geo_srgb_to_linear(cam.ambient_color.rgb);
    let pl_sharp = select(
        mix(ground_lin, sky_bot_lin, smoothstep(-0.65, 0.0, pl_y)),
        mix(sky_bot_lin, sky_top_lin, smoothstep(0.0, 0.85, pl_y)),
        pl_y >= 0.0,
    ) * mix(1.0, 0.65, overcast);
    let pl_avg = max(amb_lin * 1.05, mix(ground_lin, sky_top_lin, 0.52) * day_t * mix(1.0, 0.70, overcast));
    let planet_env = max(mix(pl_sharp, pl_avg, r2), amb_lin * 0.42);

    return mix(studio_env, planet_env, dn);
}

fn sample_geo_shadow(world_rel: vec3<f32>, n: vec3<f32>, sun_dir: vec3<f32>, shadow_radius: f32) -> f32 {
    let ndotl = max(dot(n, sun_dir), 0.0);
    let normal_bias = max(shadow_radius * 0.0014, 0.35) * (1.2 - 0.7 * ndotl);
    let lclip = cam.light_view_proj_rte * vec4<f32>(world_rel + n * normal_bias, 1.0);
    let ndc = lclip.xyz / max(lclip.w, 1e-5);
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let depth_ref = clamp(ndc.z - 0.0005, 0.0, 0.9999);
    let dims = max(vec2<f32>(textureDimensions(shadow_map)), vec2<f32>(1.0));
    let texel = 1.0 / dims;
    var acc = 0.0;
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(-texel.x, -texel.y), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(texel.x, -texel.y), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv, vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(-texel.x, texel.y), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    acc += textureSampleCompareLevel(shadow_map, shadow_sampler, clamp(uv + vec2<f32>(texel.x, texel.y), vec2<f32>(0.001), vec2<f32>(0.999)), depth_ref);
    let border = max(abs(ndc.x), abs(ndc.y));
    let in_bounds = (1.0 - smoothstep(0.84, 0.99, border)) * step(0.0, ndc.z) * step(ndc.z, 1.0);
    return mix(1.0, acc * 0.2, in_bounds);
}

@fragment
fn fs_geo_object(in: GeoVsOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
    let inst = geo_instances[in.inst_idx];

    // Affine UV transform + screen-space derivatives in uniform control flow.
    let c_uv = cos(inst.uv_rotation_rad);
    let s_uv = sin(inst.uv_rotation_rad);
    let su = in.uv * inst.uv_params.zw;
    let base_uv = vec2<f32>(
        su.x * c_uv - su.y * s_uv,
        su.x * s_uv + su.y * c_uv,
    ) + inst.uv_params.xy;
    let dp1 = dpdx(in.world_rel);
    let dp2 = dpdy(in.world_rel);
    let duv1 = dpdx(base_uv);
    let duv2 = dpdy(base_uv);

    let flags = inst.flags;
    let receive_shadows = (flags & 1u) != 0u;
    let has_normal_map = (flags & 2u) != 0u;
    let has_mr_map = (flags & 4u) != 0u;
    let has_ao_map = (flags & 8u) != 0u;
    let has_emissive_map = (flags & 16u) != 0u;
    let has_clearcoat_map = (flags & 32u) != 0u;
    let has_anisotropy_map = (flags & 64u) != 0u;
    let has_sheen_map = (flags & 128u) != 0u;
    let has_transmission_map = (flags & 256u) != 0u;
    let has_height_map = (flags & 512u) != 0u;
    let has_albedo_map = (flags & 1024u) != 0u;

    let alpha_mode = inst.mode_bits & 3u; // 0 = Opaque, 1 = Mask, 2 = Blend
    let is_unlit = (inst.mode_bits & 4u) != 0u;
    let target_is_srgb = (inst.mode_bits & 8u) != 0u;

    let view_dir = select(
        vec3<f32>(0.0, 0.0, 1.0),
        normalize(-in.world_rel),
        dot(in.world_rel, in.world_rel) > 1e-8,
    );

    // Geometric normal & orthonormal TBN frame (with degenerate-UV fallback for anisotropic shading).
    let len_sq = dot(in.normal, in.normal);
    var ng = select(vec3<f32>(0.0, 0.0, 1.0), normalize(in.normal), len_sq > 1e-10);
    if (!front_facing && dot(ng, view_dir) < 0.0) {
        ng = -ng;
    }

    let dp2perp = cross(dp2, ng);
    let dp1perp = cross(ng, dp1);
    let raw_t = dp2perp * duv1.x + dp1perp * duv2.x;
    let raw_b = dp2perp * duv1.y + dp1perp * duv2.y;
    let inv_max = max(dot(raw_t, raw_t), dot(raw_b, raw_b));
    var t_vec: vec3<f32>;
    var b_vec: vec3<f32>;
    var has_uv_tbn = false;
    if (inv_max > 1e-10) {
        let inv_s = inverseSqrt(inv_max);
        let rt = raw_t * inv_s;
        let rb = raw_b * inv_s;
        let ortho_t = rt - ng * dot(ng, rt);
        if (dot(ortho_t, ortho_t) > 1e-8) {
            t_vec = normalize(ortho_t);
            let sign_b = select(-1.0, 1.0, dot(cross(ng, t_vec), rb) >= 0.0);
            b_vec = cross(ng, t_vec) * sign_b;
            has_uv_tbn = true;
        } else {
            let up_ref = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(ng.z) < 0.95);
            t_vec = normalize(cross(up_ref, ng));
            b_vec = cross(ng, t_vec);
        }
    } else {
        let up_ref = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(ng.z) < 0.95);
        t_vec = normalize(cross(up_ref, ng));
        b_vec = cross(ng, t_vec);
    }

    // Parallax Occlusion height offset when height_texture is bound and height_scale > 0.
    var uv = base_uv;
    let height_scale = max(inst.aniso_height.w, 0.0);
    if (has_height_map && height_scale > 1e-4 && has_uv_tbn) {
        let vt_z = max(dot(view_dir, ng), 0.15);
        let p_dir = vec2<f32>(dot(view_dir, t_vec), dot(view_dir, b_vec)) / vt_z * clamp(height_scale, 0.0, 0.25);
        let layer_step = 0.25;
        let delta_uv = p_dir * layer_step;
        var cur_uv = base_uv;
        var cur_layer = 0.0;
        var cur_depth = 1.0 - textureSampleGrad(geo_height_tex, geo_albedo_sampler, cur_uv, duv1, duv2).r;
        var prev_uv = cur_uv;
        var prev_depth = cur_depth;
        for (var si = 0; si < 4; si = si + 1) {
            if (cur_layer >= cur_depth) {
                break;
            }
            prev_uv = cur_uv;
            prev_depth = cur_depth;
            cur_uv = cur_uv - delta_uv;
            cur_layer = cur_layer + layer_step;
            cur_depth = 1.0 - textureSampleGrad(geo_height_tex, geo_albedo_sampler, cur_uv, duv1, duv2).r;
        }
        let after_d = cur_depth - cur_layer;
        let before_d = prev_depth - (cur_layer - layer_step);
        let denom = after_d - before_d;
        let w = select(0.0, clamp(after_d / denom, 0.0, 1.0), abs(denom) > 1e-5);
        uv = mix(cur_uv, prev_uv, w);
    }

    // Albedo & alpha cutout.
    var tex = vec4<f32>(1.0);
    if (has_albedo_map) {
        tex = textureSampleGrad(geo_albedo_tex, geo_albedo_sampler, uv, duv1, duv2);
    }
    let tinted = inst.base_color * in.vert_color * tex;
    let alpha_cutoff = clamp(inst.anchor_high.w, 0.0, 1.0);
    if (alpha_mode == 1u && tinted.a < alpha_cutoff) {
        discard;
    }

    let accent_t = clamp(in.uv.y * inst.anchor_low.w, 0.0, 1.0);
    let albedo_srgb = mix(tinted.rgb, vec3<f32>(0.97, 0.99, 1.0), accent_t);

    var emissive_term = max(inst.emissive.xyz, vec3<f32>(0.0));
    if (has_emissive_map) {
        let em_tex = textureSampleGrad(geo_emissive_tex, geo_albedo_sampler, uv, duv1, duv2).rgb;
        emissive_term = emissive_term * geo_srgb_to_linear(em_tex);
    }

    var out_alpha = select(tinted.a, 1.0, alpha_mode == 1u);
    if (is_unlit) {
        let max_em = max(emissive_term.r, max(emissive_term.g, emissive_term.b));
        if (max_em > 1.001) {
            let hdr_u = geo_srgb_to_linear(albedo_srgb) + emissive_term;
            let tm = geo_aces_filmic(hdr_u);
            let enc = select(geo_linear_to_srgb(tm), tm, target_is_srgb);
            return vec4<f32>(enc, out_alpha);
        }
        let srgb_u = clamp(albedo_srgb + emissive_term, vec3<f32>(0.0), vec3<f32>(1.0));
        let enc_u = select(srgb_u, geo_srgb_to_linear(srgb_u), target_is_srgb);
        return vec4<f32>(enc_u, out_alpha);
    }

    // Normal mapping for base and clearcoat layers.
    var n = ng;
    var nc = ng;
    let normal_scale = clamp(inst.col2.w, 0.0, 4.0);
    let cc_normal_scale = clamp(inst.clearcoat_spec.z, 0.0, 4.0);
    if (has_normal_map && has_uv_tbn) {
        let map_n_raw = textureSampleGrad(geo_normal_tex, geo_albedo_sampler, uv, duv1, duv2).xyz * 2.0 - vec3<f32>(1.0);
        if (normal_scale > 1e-4) {
            let n_ts = normalize(vec3<f32>(map_n_raw.xy * normal_scale, max(map_n_raw.z, 0.01)));
            n = normalize(t_vec * n_ts.x + b_vec * n_ts.y + ng * n_ts.z);
        }
        if (cc_normal_scale > 1e-4) {
            let nc_ts = normalize(vec3<f32>(map_n_raw.xy * cc_normal_scale, max(map_n_raw.z, 0.01)));
            nc = normalize(t_vec * nc_ts.x + b_vec * nc_ts.y + ng * nc_ts.z);
        }
    }

    // Material scalar & texture parameters.
    let albedo_lin = geo_srgb_to_linear(albedo_srgb);
    var roughness = clamp(inst.col0.w, 0.04, 1.0);
    var metalness = clamp(inst.col1.w, 0.0, 1.0);
    if (has_mr_map) {
        let mr_s = textureSampleGrad(geo_mr_tex, geo_albedo_sampler, uv, duv1, duv2);
        roughness = clamp(roughness * mr_s.g, 0.04, 1.0);
        metalness = clamp(metalness * mr_s.b, 0.0, 1.0);
    }

    let ao_strength = clamp(inst.emissive.w, 0.0, 1.0);
    var ao = 1.0;
    if (has_ao_map) {
        let ao_raw = clamp(textureSampleGrad(geo_ao_tex, geo_albedo_sampler, uv, duv1, duv2).r, 0.0, 1.0);
        ao = mix(1.0, ao_raw, ao_strength);
    }

    // Dielectric F0/F90 from IOR + specular_factor + specular_color, blended with metallic albedo.
    let ior = clamp(inst.specular_ior.w, 1.0, 2.5);
    let ior_r = (ior - 1.0) / (ior + 1.0);
    let dielectric_f0_s = ior_r * ior_r;
    let spec_factor = clamp(inst.clearcoat_spec.w, 0.0, 1.0);
    let spec_color_lin = geo_srgb_to_linear(clamp(inst.specular_ior.xyz, vec3<f32>(0.0), vec3<f32>(1.0)));
    let dielectric_f0 = min(vec3<f32>(dielectric_f0_s) * spec_color_lin, vec3<f32>(1.0)) * spec_factor;
    let dielectric_f90 = vec3<f32>(spec_factor);
    let f0_base = mix(dielectric_f0, albedo_lin, metalness);
    let f90_base = mix(dielectric_f90, vec3<f32>(1.0), metalness);

    // Clearcoat parameters.
    var clearcoat = clamp(inst.clearcoat_spec.x, 0.0, 1.0);
    let cc_rough = clamp(inst.clearcoat_spec.y, 0.04, 1.0);
    if (has_clearcoat_map && clearcoat > 1e-4) {
        let cc_tex = textureSampleGrad(geo_clearcoat_tex, geo_albedo_sampler, uv, duv1, duv2);
        clearcoat = clamp(clearcoat * cc_tex.r, 0.0, 1.0);
    }

    // Anisotropy parameters & tangent frame aligned with shading normal `n`.
    var aniso_strength = clamp(inst.aniso_height.x, -1.0, 1.0);
    let c_aniso = cos(inst.aniso_height.y);
    let s_aniso = sin(inst.aniso_height.y);
    var aniso_dir = vec2<f32>(c_aniso, s_aniso);
    if (has_anisotropy_map && abs(aniso_strength) > 1e-4) {
        let a_tex = textureSampleGrad(geo_anisotropy_tex, geo_albedo_sampler, uv, duv1, duv2);
        let map_d = a_tex.xy * 2.0 - vec2<f32>(1.0);
        if (dot(map_d, map_d) > 1e-5) {
            let rot_d = vec2<f32>(
                map_d.x * c_aniso - map_d.y * s_aniso,
                map_d.x * s_aniso + map_d.y * c_aniso,
            );
            aniso_dir = normalize(rot_d);
        }
        aniso_strength = clamp(aniso_strength * a_tex.z, -1.0, 1.0);
    }
    let use_aniso = abs(aniso_strength) > 1e-3;
    let alpha_iso = max(roughness * roughness, 0.0016);
    let at_r = clamp(alpha_iso * (1.0 + aniso_strength), 0.002, 1.0);
    let ab_r = clamp(alpha_iso * (1.0 - aniso_strength), 0.002, 1.0);
    let ortho_ts = t_vec - n * dot(n, t_vec);
    let t_s = select(
        normalize(cross(select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.z) < 0.95), n)),
        normalize(ortho_ts),
        dot(ortho_ts, ortho_ts) > 1e-8,
    );
    let b_s = cross(n, t_s);
    let at = normalize(t_s * aniso_dir.x + b_s * aniso_dir.y);
    let ab = cross(n, at);

    // Sheen parameters.
    var sheen_col_lin = geo_srgb_to_linear(clamp(inst.sheen_irid.xyz, vec3<f32>(0.0), vec3<f32>(1.0)));
    let sheen_rough = clamp(inst.aniso_height.z, 0.04, 1.0);
    if (has_sheen_map) {
        let sh_tex = textureSampleGrad(geo_sheen_tex, geo_albedo_sampler, uv, duv1, duv2).rgb;
        sheen_col_lin = sheen_col_lin * geo_srgb_to_linear(sh_tex);
    }
    let sheen_max = max(sheen_col_lin.r, max(sheen_col_lin.g, sheen_col_lin.b));

    // Iridescence parameters.
    let iridescence = clamp(inst.sheen_irid.w, 0.0, 1.0);
    let irid_ior = clamp(inst.irid_trans.x, 1.0, 2.5);
    let irid_thickness = clamp(inst.irid_trans.y, 100.0, 1200.0);

    // Transmission & Beer-Lambert attenuation parameters.
    var transmission = clamp(inst.irid_trans.z, 0.0, 1.0);
    if (has_transmission_map && transmission > 1e-4) {
        let tr_tex = textureSampleGrad(geo_transmission_tex, geo_albedo_sampler, uv, duv1, duv2);
        transmission = clamp(transmission * tr_tex.r, 0.0, 1.0);
    }
    transmission = transmission * (1.0 - metalness);
    let thickness = clamp(inst.irid_trans.w, 0.0, 10.0);
    let atten_color_lin = max(
        geo_srgb_to_linear(clamp(inst.attenuation.xyz, vec3<f32>(0.0), vec3<f32>(1.0))),
        vec3<f32>(1e-4),
    );
    let atten_dist = max(inst.attenuation.w, 1e-4);

    // Subsurface parameters.
    let subsurface = clamp(inst.subsurface.w, 0.0, 1.0);
    let sss_color_lin = geo_srgb_to_linear(clamp(inst.subsurface.xyz, vec3<f32>(0.0), vec3<f32>(1.0)));
    let sss_radius = clamp(inst.subsurface_radius, 0.05, 5.0);

    // Lighting environment (unified studio preview + planetary outdoor lighting).
    let sun_dir = select(
        vec3<f32>(0.45, 0.72, 0.53),
        normalize(cam.sun_dir.xyz),
        dot(cam.sun_dir.xyz, cam.sun_dir.xyz) > 1e-6,
    );
    let dn = max(clamp(cam.env_params.x, 0.0, 1.0), clamp(cam.atmo_25d_params.z * cam.env_params.z, 0.0, 1.0));
    let overcast = clamp(cam.weather_opt_params.x, 0.0, 1.0);
    let shadow_w = clamp(cam.atmo_25d_params.w, 0.0, 1.0);
    var shadow_f = 1.0;
    if (receive_shadows && shadow_w > 0.001) {
        shadow_f = mix(
            1.0,
            sample_geo_shadow(in.world_rel, n, sun_dir, max(cam.weather_opt_params.w, 10.0)),
            shadow_w * (1.0 - overcast * 0.55),
        );
    }

    let world_pos = cam.eye_high.xyz + cam.eye_low.xyz + in.world_rel;
    let local_up = select(vec3<f32>(0.0, 0.0, 1.0), normalize(world_pos), dot(world_pos, world_pos) > 1e-6);
    let sun_elev = dot(local_up, sun_dir);
    let day_t = smoothstep(-0.08, 0.24, sun_elev);
    let sun_lin = geo_srgb_to_linear(max(cam.sun_color.rgb, vec3<f32>(0.02)));
    let studio_key_rad = sun_lin * 2.15;
    let planet_key_rad = sun_lin * mix(0.70, 2.05, day_t) * (1.0 - overcast * 0.55);
    let key_radiance = mix(studio_key_rad, planet_key_rad, dn) * shadow_f;

    let ndotv = max(dot(n, view_dir), 1e-4);
    let ndotv_c = max(dot(nc, view_dir), 1e-4);
    let tdotv = dot(at, view_dir);
    let bdotv = dot(ab, view_dir);

    // Direct Key Light evaluation (Cook-Torrance GGX + Aniso + Iridescence + Subsurface + Sheen + Clearcoat).
    let ndotl_raw = dot(n, sun_dir);
    let ndotl = max(ndotl_raw, 0.0);
    let h_sum = sun_dir + view_dir;
    let h_vec = select(view_dir, normalize(h_sum), dot(h_sum, h_sum) > 1e-6);
    let ndoth = max(dot(n, h_vec), 0.0);
    let vdoth = max(dot(view_dir, h_vec), 0.0);

    var f_direct = geo_f_schlick(vdoth, f0_base, f90_base);
    if (iridescence > 1e-3) {
        let irid_d = geo_eval_iridescence(1.0, irid_ior, vdoth, irid_thickness, f0_base);
        f_direct = mix(f_direct, irid_d, iridescence);
    }

    var d_spec: f32;
    var v_spec: f32;
    if (use_aniso) {
        let tdoth = dot(at, h_vec);
        let bdoth = dot(ab, h_vec);
        let tdotl = dot(at, sun_dir);
        let bdotl = dot(ab, sun_dir);
        d_spec = geo_d_ggx_aniso(ndoth, tdoth, bdoth, at_r, ab_r);
        v_spec = geo_v_smith_ggx_correlated_aniso(ndotv, max(ndotl, 1e-4), tdotv, bdotv, tdotl, bdotl, at_r, ab_r);
    } else {
        d_spec = geo_d_ggx(ndoth, alpha_iso);
        v_spec = geo_v_smith_ggx_correlated(ndotv, max(ndotl, 1e-4), alpha_iso);
    }
    let spec_direct = f_direct * (d_spec * v_spec) * key_radiance * ndotl;

    let kd_direct = (vec3<f32>(1.0) - f_direct) * (1.0 - metalness) * (1.0 - transmission);
    var diff_direct = kd_direct * albedo_lin * GEO_INV_PI * key_radiance * ndotl;

    if (subsurface > 1e-3 && metalness < 0.999) {
        let wrap = clamp(0.32 + 0.42 * min(sss_radius, 1.5), 0.1, 1.0);
        let wrap_diff = max((ndotl_raw + wrap) / ((1.0 + wrap) * (1.0 + wrap)), 0.0);
        let back_l = normalize(sun_dir + n * (0.35 + 0.22 * min(sss_radius, 1.0)));
        let back_scatter = pow(clamp(dot(view_dir, -back_l), 0.0, 1.0), mix(4.5, 1.8, clamp(sss_radius * 0.35, 0.0, 1.0)))
            * (0.35 + 0.65 * clamp(sss_radius, 0.0, 1.5));
        let sss_direct = sss_color_lin * albedo_lin * (1.0 - metalness) * (1.0 - transmission)
            * key_radiance * (wrap_diff * 0.70 + back_scatter * 0.55) * GEO_INV_PI;
        diff_direct = mix(diff_direct, diff_direct * 0.42 + sss_direct * 1.45, subsurface);
    }

    // Soft studio fill light (active when dn < 1.0 so studio spheres & brushed metals model cleanly on all sides).
    var fill_diff = vec3<f32>(0.0);
    var fill_spec = vec3<f32>(0.0);
    if (dn < 0.999) {
        let fill_dir = normalize(vec3<f32>(-sun_dir.x * 0.80, -sun_dir.y * 0.55 + 0.42, max(sun_dir.z * 0.35, 0.28)));
        let fill_rad = vec3<f32>(0.34, 0.39, 0.48) * (1.0 - dn);
        let ndotl_f = max(dot(n, fill_dir), 0.0);
        let hf_sum = fill_dir + view_dir;
        let hf = select(view_dir, normalize(hf_sum), dot(hf_sum, hf_sum) > 1e-6);
        let ndoth_f = max(dot(n, hf), 0.0);
        let vdoth_f = max(dot(view_dir, hf), 0.0);
        var f_fill = geo_f_schlick(vdoth_f, f0_base, f90_base);
        if (iridescence > 1e-3) {
            f_fill = mix(f_fill, geo_eval_iridescence(1.0, irid_ior, vdoth_f, irid_thickness, f0_base), iridescence);
        }
        let d_f = select(
            geo_d_ggx(ndoth_f, alpha_iso),
            geo_d_ggx_aniso(ndoth_f, dot(at, hf), dot(ab, hf), at_r, ab_r),
            use_aniso,
        );
        let v_f = geo_v_smith_ggx_correlated(ndotv, max(ndotl_f, 1e-4), alpha_iso);
        fill_spec = f_fill * (d_f * v_f) * fill_rad * ndotl_f;
        fill_diff = (vec3<f32>(1.0) - f_fill) * (1.0 - metalness) * (1.0 - transmission)
            * albedo_lin * GEO_INV_PI * fill_rad * ndotl_f;
    }

    // Split-sum hemisphere IBL (diffuse irradiance + anisotropic/bent specular reflection).
    var ibl_refl_dir = reflect(-view_dir, n);
    if (use_aniso) {
        let aniso_tangent = select(at, ab, aniso_strength < 0.0);
        let bent_n = normalize(mix(n, normalize(cross(cross(aniso_tangent, view_dir), aniso_tangent)), abs(aniso_strength) * 0.55));
        ibl_refl_dir = reflect(-view_dir, bent_n);
    }
    let ibl_diffuse_env = geo_eval_env_ibl(n, 1.0, local_up, sun_dir, dn, day_t, overcast);
    let ibl_spec_env = geo_eval_env_ibl(ibl_refl_dir, roughness, local_up, sun_dir, dn, day_t, overcast);

    var f_ibl = geo_env_brdf_approx(f0_base, f90_base, roughness, ndotv);
    if (iridescence > 1e-3) {
        let irid_v = geo_eval_iridescence(1.0, irid_ior, ndotv, irid_thickness, f0_base);
        let irid_env = geo_env_brdf_approx(irid_v, vec3<f32>(1.0), roughness, ndotv);
        f_ibl = mix(f_ibl, irid_env, iridescence);
    }
    let spec_ao = clamp(pow(ndotv + ao, exp2(-16.0 * roughness - 1.0)) - 1.0 + ao, 0.0, 1.0);
    let spec_ibl = ibl_spec_env * f_ibl * spec_ao;
    let kd_ibl = max(vec3<f32>(1.0) - f_ibl, vec3<f32>(0.0)) * (1.0 - metalness) * (1.0 - transmission);
    var diff_ibl = kd_ibl * albedo_lin * ibl_diffuse_env * ao;
    if (subsurface > 1e-3 && metalness < 0.999) {
        let ibl_back = geo_eval_env_ibl(-n, 1.0, local_up, sun_dir, dn, day_t, overcast);
        diff_ibl = mix(diff_ibl, diff_ibl * 0.75 + sss_color_lin * albedo_lin * ibl_back * (1.0 - metalness) * (1.0 - transmission) * 0.45 * ao, subsurface);
    }

    // Charlie Sheen grazing retro-reflection layer.
    var sheen_total = vec3<f32>(0.0);
    var sheen_base_scale = 1.0;
    if (sheen_max > 1e-4) {
        let sh_direct = sheen_col_lin * geo_d_charlie(sheen_rough, ndoth) * geo_v_neubelt(ndotv, max(ndotl, 1e-4))
            * key_radiance * ndotl;
        let sh_grazing = pow(clamp(1.0 - ndotv, 0.0, 1.0), mix(1.6, 4.2, 1.0 - sheen_rough));
        let sh_ibl = sheen_col_lin * sh_grazing * ibl_diffuse_env * 0.65 * ao;
        sheen_total = sh_direct + sh_ibl;
        sheen_base_scale = clamp(1.0 - sheen_max * (0.12 + 0.32 * (1.0 - ndotv)), 0.15, 1.0);
    }

    // Clearcoat GGX layer with independent roughness, normal, and energy-conserving base attenuation.
    var cc_total = vec3<f32>(0.0);
    var cc_base_atten = 1.0;
    if (clearcoat > 1e-4) {
        let alpha_cc = max(cc_rough * cc_rough, 0.0016);
        let ndotl_c = max(dot(nc, sun_dir), 0.0);
        let ndoth_c = max(dot(nc, h_vec), 0.0);
        let fc_direct = 0.04 + 0.96 * pow(clamp(1.0 - vdoth, 0.0, 1.0), 5.0);
        let dc = geo_d_ggx(ndoth_c, alpha_cc);
        let vc = geo_v_smith_ggx_correlated(ndotv_c, max(ndotl_c, 1e-4), alpha_cc);
        let cc_direct = vec3<f32>(dc * vc * fc_direct) * clearcoat * key_radiance * ndotl_c;

        let fc_view = 0.04 + 0.96 * pow(clamp(1.0 - ndotv_c, 0.0, 1.0), 5.0);
        let cc_refl = geo_eval_env_ibl(reflect(-view_dir, nc), cc_rough, local_up, sun_dir, dn, day_t, overcast);
        let cc_ibl = cc_refl * (fc_view * clearcoat) * spec_ao;
        cc_total = cc_direct + cc_ibl;
        cc_base_atten = 1.0 - clearcoat * fc_view;
    }

    let base_diffuse = (diff_direct + fill_diff + diff_ibl) * sheen_base_scale;
    let base_spec = spec_direct + fill_spec + spec_ibl;

    // Transmission / glass Beer-Lambert tint & Fresnel-modulated alpha.
    var trans_tint = vec3<f32>(0.0);
    if (transmission > 1e-3) {
        let path_len = thickness / max(ndotv, 0.25);
        let beer = exp(log(atten_color_lin) * (path_len / atten_dist));
        let refr_env = geo_eval_env_ibl(-view_dir, roughness, local_up, sun_dir, dn, day_t, overcast);
        trans_tint = beer * albedo_lin * refr_env * transmission * 0.35;
        let fresnel_max = max(f_ibl.r, max(f_ibl.g, f_ibl.b));
        let abs_opacity = clamp(1.0 - dot(beer, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 0.85);
        let glass_alpha = clamp(
            mix(1.0, clamp(fresnel_max + abs_opacity * 0.60 + (1.0 - transmission) * 0.85, 0.08, 1.0), transmission),
            0.0,
            1.0,
        );
        let refl_energy = base_spec * cc_base_atten + cc_total + sheen_total;
        let refl_lum = dot(refl_energy, vec3<f32>(0.2126, 0.7152, 0.0722));
        out_alpha = clamp(out_alpha * glass_alpha + (1.0 - out_alpha * glass_alpha) * clamp(refl_lum * 0.85, 0.0, 1.0), 0.0, 1.0);
    }

    let hdr_linear = (base_diffuse + base_spec + sheen_total + trans_tint) * cc_base_atten
        + cc_total
        + emissive_term;
    let tone_mapped = geo_aces_filmic(max(hdr_linear, vec3<f32>(0.0)));
    let encoded = select(geo_linear_to_srgb(tone_mapped), tone_mapped, target_is_srgb);
    return vec4<f32>(encoded, out_alpha);
}
"#;

const GEO_SHADOW_WGSL: &str = r#"
struct GpuCameraUniforms {
    view_proj_rte: mat4x4<f32>,
    inv_view_proj_rte: mat4x4<f32>,
    ecef_from_icrf: mat4x4<f32>,
    icrf_from_ecef: mat4x4<f32>,
    light_view_proj_rte: mat4x4<f32>,
    eye_high: vec4<f32>,
    eye_low: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    sky_top: vec4<f32>,
    sky_bottom: vec4<f32>,
    moon_dir: vec4<f32>,
    env_params: vec4<f32>,
    cloud_params: vec4<f32>,
    viewport_wh: vec4<f32>,
    atmo_25d_params: vec4<f32>,
    weather_opt_params: vec4<f32>,
    cloud_tint_params: vec4<f32>,
    view_flags: vec4<f32>,
}

struct GpuGeoInstance {
    anchor_high: vec4<f32>,
    anchor_low: vec4<f32>,
    col0: vec4<f32>,
    col1: vec4<f32>,
    col2: vec4<f32>,
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    specular_ior: vec4<f32>,
    clearcoat_spec: vec4<f32>,
    aniso_height: vec4<f32>,
    sheen_irid: vec4<f32>,
    irid_trans: vec4<f32>,
    attenuation: vec4<f32>,
    subsurface: vec4<f32>,
    uv_params: vec4<f32>,
    uv_rotation_rad: f32,
    subsurface_radius: f32,
    flags: u32,
    mode_bits: u32,
}

@group(0) @binding(0) var<uniform> cam: GpuCameraUniforms;
@group(0) @binding(1) var<storage, read> geo_instances: array<GpuGeoInstance>;

@vertex
fn vs_geo_shadow(
    @location(0) pos_u: vec4<f32>,
    @location(1) norm_v: vec4<f32>,
    @builtin(instance_index) inst_idx: u32,
) -> @builtin(position) vec4<f32> {
    let inst = geo_instances[inst_idx];
    let center_rel = (inst.anchor_high.xyz - cam.eye_high.xyz)
                   + (inst.anchor_low.xyz - cam.eye_low.xyz);
    let local_offset = inst.col0.xyz * pos_u.x + inst.col1.xyz * pos_u.y + inst.col2.xyz * pos_u.z;
    return cam.light_view_proj_rte * vec4<f32>(center_rel + local_offset, 1.0);
}
"#;

const PARTICLE_VOLUME_WGSL: &str = r#"
struct GpuCameraUniforms {
    view_proj_rte: mat4x4<f32>,
    inv_view_proj_rte: mat4x4<f32>,
    ecef_from_icrf: mat4x4<f32>,
    icrf_from_ecef: mat4x4<f32>,
    light_view_proj_rte: mat4x4<f32>,
    eye_high: vec4<f32>,
    eye_low: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    sky_top: vec4<f32>,
    sky_bottom: vec4<f32>,
    moon_dir: vec4<f32>,
    env_params: vec4<f32>,
    cloud_params: vec4<f32>,
    viewport_wh: vec4<f32>,
    atmo_25d_params: vec4<f32>,
    weather_opt_params: vec4<f32>,
    cloud_tint_params: vec4<f32>,
    view_flags: vec4<f32>,
}

struct GpuParticleLayerUniforms {
    basis_east: vec4<f32>,
    basis_north: vec4<f32>,
    basis_up: vec4<f32>,
    forward_bias: vec4<f32>,
    cam_right_mpx: vec4<f32>,
    cam_up_pad: vec4<f32>,
    altitude_bounds: vec4<f32>,
    volume_params: vec4<f32>,
    motion_params: vec4<f32>,
    size_params: vec4<f32>,
    flutter_clamp: vec4<f32>,
    color: vec4<f32>,
    particle_meta: vec4<u32>,
}

@group(0) @binding(0) var<uniform> cam: GpuCameraUniforms;
@group(0) @binding(1) var<uniform> layer: GpuParticleLayerUniforms;
@group(1) @binding(0) var sprite_tex: texture_2d<f32>;
@group(1) @binding(1) var sprite_sampler: sampler;

struct ParticleVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) sprite_mode: u32,
}

fn pcg_u32(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn hash01(seed: u32) -> f32 {
    return f32(pcg_u32(seed)) * (1.0 / 4294967296.0);
}

@vertex
fn vs_particle(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) inst_idx: u32,
) -> ParticleVsOut {
    var out: ParticleVsOut;
    out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    out.uv = vec2<f32>(0.5, 0.5);
    out.color = vec4<f32>(0.0);
    out.sprite_mode = layer.particle_meta.x;

    let base_seed = inst_idx * 4u + layer.particle_meta.z * 1664525u + 1013904223u;
    let r0 = hash01(base_seed + 0u);
    let r1 = hash01(base_seed + 1u);
    let r2 = hash01(base_seed + 2u);
    let r3 = hash01(base_seed + 3u);

    let extent_xy = max(layer.volume_params.x, 1.0);
    let extent_z = max(layer.volume_params.y, 1.0);
    let edge_fade_frac = clamp(layer.volume_params.z, 0.04, 0.48);
    let near_fade_m = max(layer.volume_params.w, 0.1);

    let u_e = fract(r0 + layer.basis_east.w);
    let u_n = fract(r1 + layer.basis_north.w);
    let u_z = fract(r2 + layer.basis_up.w);

    var rel_e = (u_e - 0.5) * extent_xy;
    var rel_n = (u_n - 0.5) * extent_xy;
    let rel_z = (u_z - 0.5) * extent_z;

    let time_s = layer.motion_params.w;
    let flutter_amp = layer.flutter_clamp.x;
    if (flutter_amp > 0.0001) {
        let flutter_freq = layer.flutter_clamp.y;
        let phase = r3 * 6.2831853 + time_s * flutter_freq * (0.72 + 0.56 * fract(r0 * 17.31));
        let amp = flutter_amp * (0.55 + 0.90 * r3);
        rel_e += sin(phase) * amp;
        rel_n += cos(phase * 0.83 + r1 * 6.2831853) * amp;
    }

    let east = layer.basis_east.xyz;
    let north = layer.basis_north.xyz;
    let up = layer.basis_up.xyz;
    let center_rel = east * rel_e + north * rel_n + up * rel_z + layer.forward_bias.xyz;

    let center_clip = cam.view_proj_rte * vec4<f32>(center_rel, 1.0);
    if (center_clip.w <= 0.05) {
        return out;
    }

    let dist = max(length(center_rel), 0.05);
    let nx = abs(rel_e) / (0.5 * extent_xy);
    let ny = abs(rel_n) / (0.5 * extent_xy);
    let nz = abs(rel_z) / (0.5 * extent_z);
    let box_r = max(max(nx, ny), nz);
    let edge_fade = 1.0 - smoothstep(1.0 - edge_fade_frac, 1.0, box_r);
    let near_fade = smoothstep(near_fade_m * 0.30, near_fade_m, dist);

    // Physical altitude bounds: clip smoothly at ground terrain surface and cloud ceiling.
    let bias_alt = dot(layer.forward_bias.xyz, up);
    let particle_alt_msl = layer.altitude_bounds.x + rel_z + bias_alt;
    let ground_alt_msl = layer.altitude_bounds.y;
    let ceiling_alt_msl = layer.altitude_bounds.z;
    let ceiling_fade_m = max(layer.altitude_bounds.w, 1.0);
    let above_ground = smoothstep(ground_alt_msl - 0.5, ground_alt_msl + 2.5, particle_alt_msl);
    let below_ceiling = 1.0 - smoothstep(ceiling_alt_msl - ceiling_fade_m, ceiling_alt_msl, particle_alt_msl);

    let alpha_mul = edge_fade * near_fade * above_ground * below_ceiling;
    if (alpha_mul <= 0.003 || layer.color.a <= 0.003) {
        return out;
    }

    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[vid % 6u];

    let cam_right = layer.cam_right_mpx.xyz;
    let cam_up = layer.cam_up_pad.xyz;
    let m_per_px = dist * max(layer.cam_right_mpx.w, 1e-6);
    let min_px = max(layer.flutter_clamp.z, 0.75);
    let max_px = max(layer.flutter_clamp.w, min_px);

    var right_axis = cam_right;
    var up_axis = cam_up;
    var hw = 0.05;
    var hh = 0.05;
    var uv = vec2<f32>(corner.x * 0.5 + 0.5, 0.5 - corner.y * 0.5);

    if (layer.particle_meta.y == 0u) {
        // VelocityAligned: align streak or far-field curtain vertically along 3D wind + gravity velocity vector.
        let fall_v = layer.motion_params.x;
        let wind_e = layer.motion_params.y;
        let wind_n = layer.motion_params.z;
        let vel = east * wind_e + north * wind_n - up * fall_v;
        let speed = max(length(vel), 0.05);
        let v_dir = vel / speed;
        let view_dir = center_rel / dist;
        let side_raw = cross(v_dir, view_dir);
        let side_len = length(side_raw);
        let foreshorten = mix(0.26, 1.0, smoothstep(0.06, 0.42, side_len));

        if (side_len > 0.04) {
            right_axis = side_raw / side_len;
            up_axis = -v_dir;
        } else {
            right_axis = cam_right;
            up_axis = cam_up;
        }

        let size_var = 0.75 + 0.50 * r3;
        let raw_hw = max(layer.size_params.x * 0.5 * size_var, 0.004);
        let raw_hh = max((layer.size_params.y + speed * layer.size_params.z) * 0.5 * size_var, raw_hw);
        if (layer.particle_meta.x == 4u) {
            // ProceduralCurtain: wide translucent rain-shaft / snow-squall veil without narrow streak clamp.
            hw = clamp(raw_hw, min_px * 0.5 * m_per_px, max_px * 0.5 * m_per_px);
            hh = clamp(raw_hh, min_px * 0.5 * m_per_px, max_px * 0.9 * m_per_px) * mix(0.45, 1.0, foreshorten);
        } else {
            let max_streak_w_px = min(max_px * 0.12, max(min_px * 2.2, 3.2));
            hw = clamp(raw_hw, min_px * 0.5 * m_per_px, max_streak_w_px * 0.5 * m_per_px);
            hh = clamp(raw_hh, min_px * 0.5 * m_per_px, max_px * 0.5 * m_per_px) * foreshorten;
            hh = max(hh, hw * 1.15);
        }
        uv = vec2<f32>(corner.x * 0.5 + 0.5, corner.y * 0.5 + 0.5);
    } else {
        // CameraFacing: 2D camera-aligned billboard with per-particle spin.
        let spin_dir = select(-1.0, 1.0, (inst_idx & 1u) == 0u);
        let ang = r3 * 6.2831853 + time_s * layer.size_params.w * spin_dir;
        let s = sin(ang);
        let c = cos(ang);
        right_axis = cam_right * c - cam_up * s;
        up_axis = cam_right * s + cam_up * c;

        let size_var = 0.65 + 0.70 * r3;
        let raw_hw = max(layer.size_params.x * 0.5 * size_var, 0.005);
        let raw_hh = max(layer.size_params.y * 0.5 * size_var, 0.005);
        hw = clamp(raw_hw, min_px * 0.5 * m_per_px, max_px * 0.5 * m_per_px);
        hh = clamp(raw_hh, min_px * 0.5 * m_per_px, max_px * 0.5 * m_per_px);
        uv = vec2<f32>(corner.x * 0.5 + 0.5, 0.5 - corner.y * 0.5);
    }

    let world_rel = center_rel + right_axis * (corner.x * hw) + up_axis * (corner.y * hh);
    out.clip_pos = cam.view_proj_rte * vec4<f32>(world_rel, 1.0);
    out.uv = uv;

    // Day/night/sunset lighting tint so precipitation responds naturally to sun elevation.
    let dn = max(clamp(cam.env_params.x, 0.0, 1.0), clamp(cam.atmo_25d_params.z * cam.env_params.z, 0.0, 1.0));
    let sun_elev = dot(normalize(up), normalize(cam.sun_dir.xyz));
    let sun_w = smoothstep(-0.10, 0.28, sun_elev);
    let golden_w = exp(-pow((sun_elev - 0.03) * 7.5, 2.0));
    let sun_warm = mix(vec3<f32>(1.0, 0.68, 0.42), cam.sun_color.rgb, smoothstep(0.0, 0.28, sun_elev));
    let day_lit = mix(
        vec3<f32>(0.22, 0.27, 0.38),
        cam.ambient_color.rgb * 0.85 + sun_warm * 0.92 + vec3<f32>(0.18, 0.09, 0.03) * golden_w,
        sun_w,
    );
    let lit = mix(vec3<f32>(0.96, 0.98, 1.0), clamp(day_lit, vec3<f32>(0.20), vec3<f32>(1.12)), dn);
    let depth_fade = 0.80 + 0.20 * (1.0 - clamp(dist / max(extent_xy, 1.0), 0.0, 1.0));
    out.color = vec4<f32>(layer.color.rgb * lit, layer.color.a * alpha_mul * depth_fade);
    return out;
}

@fragment
fn fs_particle(in: ParticleVsOut) -> @location(0) vec4<f32> {
    let p = in.uv * 2.0 - vec2<f32>(1.0);
    let r = length(p);

    // Pre-compute simplistic 6-fold mathematical snowflake SDF in uniform control flow for fwidth().
    let sector = 1.04719755;
    let safe_ang = select(0.0, atan2(p.y, p.x), r > 1e-4);
    let folded = abs(safe_ang - sector * floor(safe_ang / sector + 0.5));
    let su = r * cos(folded);
    let sv = r * sin(folded);
    let d_core = r - 0.18;
    let spoke_u = clamp(su, 0.0, 0.86);
    let d_spoke = length(vec2<f32>(su - spoke_u, sv)) - 0.062;
    let b_dir = vec2<f32>(0.5, 0.8660254);
    let b_rel = vec2<f32>(su - 0.44, sv);
    let b_proj = clamp(dot(b_rel, b_dir), 0.0, 0.29);
    let d_branch = length(b_rel - b_dir * b_proj) - 0.048;
    let d_crystal = min(d_core, min(d_spoke, d_branch));
    let aa_crystal = max(fwidth(d_crystal), 0.045);

    var out_col = in.color;
    if (in.sprite_mode == 0u) {
        let texel = textureSampleLevel(sprite_tex, sprite_sampler, in.uv, 0.0);
        out_col = texel * in.color;
    } else if (in.sprite_mode == 1u) {
        // Pure mathematical tapered 2D raindrop streak.
        let t = clamp(in.uv.y, 0.0, 1.0);
        let width_prof = mix(0.76, 0.20, smoothstep(0.08, 1.0, t)) * smoothstep(0.0, 0.08, t);
        let x_norm = abs(p.x) / max(width_prof, 0.04);
        let core = exp(-x_norm * x_norm * 2.5);
        let tail_fade = (1.0 - smoothstep(0.14, 1.0, t)) * smoothstep(0.0, 0.06, t);
        let head_glint = exp(-((p.y + 0.72) * (p.y + 0.72) * 14.0 + p.x * p.x * 5.5)) * 0.35;
        let mask = clamp(core * tail_fade + head_glint * core, 0.0, 1.0);
        out_col = vec4<f32>(in.color.rgb + vec3<f32>(head_glint * 0.25), in.color.a * mask);
    } else if (in.sprite_mode == 2u) {
        // Simplistic mathematical 6-fold 2D snowflake crystal (zero asset files).
        let crystal = 1.0 - smoothstep(-aa_crystal, aa_crystal, d_crystal);
        let soft_halo = (1.0 - smoothstep(0.18, 0.94, r)) * 0.26;
        let mask = clamp(max(crystal, soft_halo), 0.0, 1.0) * (1.0 - smoothstep(0.92, 1.0, r));
        out_col = vec4<f32>(in.color.rgb, in.color.a * mask);
    } else if (in.sprite_mode == 4u) {
        // ProceduralCurtain: ultra-soft atmospheric regional rain-shaft / snow-squall mist veil.
        let x_env = exp(-p.x * p.x * 2.4);
        let y_env = smoothstep(0.0, 0.34, in.uv.y) * (1.0 - smoothstep(0.62, 1.0, in.uv.y));
        let soft_stria = 0.86 + 0.14 * sin(in.uv.x * 9.4248 + in.uv.y * 1.8) * cos(in.uv.x * 15.708 - in.uv.y * 2.4);
        let mask = clamp(x_env * y_env * soft_stria, 0.0, 1.0);
        out_col = vec4<f32>(in.color.rgb, in.color.a * mask);
    } else {
        // ProceduralPellet: compact translucent sleet / graupel ice pellet.
        let pr = length(vec2<f32>(p.x * 1.18, p.y * 0.85));
        let mask = (1.0 - smoothstep(0.35, 0.95, pr));
        let glint = exp(-pr * pr * 5.0) * 0.25;
        out_col = vec4<f32>(in.color.rgb + vec3<f32>(glint), in.color.a * mask);
    }

    if (out_col.a <= 0.004) {
        discard;
    }
    return out_col;
}
"#;

const OVERLAY_COMPOSITE_WGSL: &str = r#"
@group(0) @binding(0) var overlay_tex: texture_2d<f32>;
@group(0) @binding(1) var overlay_sampler: sampler;

struct OverlayOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_overlay(@builtin(vertex_index) vid: u32) -> OverlayOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let p = positions[vid];
    var out: OverlayOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}

@fragment
fn fs_overlay(in: OverlayOut) -> @location(0) vec4<f32> {
    let c = textureSample(overlay_tex, overlay_sampler, in.uv);
    if (c.a <= 0.001) {
        return vec4<f32>(0.0);
    }
    return c;
}
"#;

const RETAINED_LINE_WGSL: &str = r#"
struct GpuLineCamera {
    view_proj_rte: mat4x4<f32>,
};

struct GpuLineUniforms {
    anchor_rel_eye: vec4<f32>,
};

@group(0) @binding(0) var<uniform> cam: GpuLineCamera;
@group(0) @binding(1) var<uniform> line_u: GpuLineUniforms;

struct LineIn {
    @location(0) pos_rel: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct LineOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_line(in: LineIn) -> LineOut {
    var out: LineOut;
    let rel = line_u.anchor_rel_eye.xyz + in.pos_rel;
    out.clip_pos = cam.view_proj_rte * vec4<f32>(rel, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    if (in.color.a <= 0.001) {
        discard;
    }
    return in.color;
}
"#;

const MSAA_DEPTH_RESOLVE_WGSL: &str = r#"
@group(0) @binding(0) var msaa_depth: texture_depth_multisampled_2d;

@vertex
fn vs_resolve_depth(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(positions[vid], 0.0, 1.0);
}

@fragment
fn fs_resolve_depth(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
    let dims = textureDimensions(msaa_depth);
    let max_coord = max(vec2<i32>(dims) - vec2<i32>(1, 1), vec2<i32>(0, 0));
    let coord = clamp(vec2<i32>(pos.xy), vec2<i32>(0, 0), max_coord);
    return textureLoad(msaa_depth, coord, 0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuSupersampleResolveParams {
    factor: u32,
    src_width: u32,
    src_height: u32,
    unpremultiply: u32,
}

const SUPERSAMPLE_RESOLVE_WGSL: &str = r#"
struct SupersampleResolveParams {
    factor: u32,
    src_width: u32,
    src_height: u32,
    unpremultiply: u32,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: SupersampleResolveParams;

@vertex
fn vs_supersample_resolve(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(positions[vid], 0.0, 1.0);
}

@fragment
fn fs_supersample_resolve(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    let f = max(params.factor, 1u);
    let base_x = u32(frag_coord.x) * f;
    let base_y = u32(frag_coord.y) * f;
    let max_x = max(params.src_width, 1u) - 1u;
    let max_y = max(params.src_height, 1u) - 1u;

    var sum = vec4<f32>(0.0);
    let count = f32(f * f);
    for (var dy: u32 = 0u; dy < f; dy = dy + 1u) {
        let sy = min(base_y + dy, max_y);
        for (var dx: u32 = 0u; dx < f; dx = dx + 1u) {
            let sx = min(base_x + dx, max_x);
            sum = sum + textureLoad(src_tex, vec2<i32>(i32(sx), i32(sy)), 0);
        }
    }
    let avg = sum / count;
    if (params.unpremultiply != 0u) {
        if (sum.a > 1e-5) {
            return vec4<f32>(
                clamp(sum.rgb / sum.a, vec3<f32>(0.0), vec3<f32>(1.0)),
                clamp(avg.a, 0.0, 1.0),
            );
        }
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    return clamp(avg, vec4<f32>(0.0), vec4<f32>(1.0));
}
"#;

const CUSTOM_SHADER_WGSL_VS_PRELUDE: &str = r#"
struct CustomShaderUniforms {
    view_proj_rte: mat4x4<f32>,
    model_col0: vec4<f32>,
    model_col1: vec4<f32>,
    model_col2: vec4<f32>,
    eye_time: vec4<f32>,
    sun_dir: vec4<f32>,
    custom_f32: array<vec4<f32>, 16>,
};

@group(0) @binding(0) var<uniform> u_shader: CustomShaderUniforms;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let rel_origin = vec3<f32>(u_shader.model_col0.w, u_shader.model_col1.w, u_shader.model_col2.w);
    let local_tf = u_shader.model_col0.xyz * in.position.x
        + u_shader.model_col1.xyz * in.position.y
        + u_shader.model_col2.xyz * in.position.z;
    let rel_pos = rel_origin + local_tf;
    out.clip_position = u_shader.view_proj_rte * vec4<f32>(rel_pos, 1.0);
    out.world_pos = u_shader.eye_time.xyz + rel_pos;
    let n_tf = u_shader.model_col0.xyz * in.normal.x
        + u_shader.model_col1.xyz * in.normal.y
        + u_shader.model_col2.xyz * in.normal.z;
    out.world_normal = normalize(n_tf + vec3<f32>(0.0, 0.0, 1e-6));
    out.uv = in.uv;
    return out;
}
"#;

#[derive(Clone, Copy)]
struct SlabEntry {
    revision: u64,
    offset: u32,
    len: u32,
    grid_res: u32,
    has_skirts: bool,
    bounding_radius: f32,
    last_used_frame: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SlabAllocPlan {
    /// Satisfied in-place inside the existing buffer without reallocating.
    InPlace { offset: u32 },
    /// Replaced the backing buffer (either compacted at the same capacity or grown within `max_vertices`).
    /// `copies` are coalesced `(src_vertex_offset, dst_vertex_offset, vertex_count)` spans.
    Rebuild {
        new_capacity: u32,
        copies: Vec<(u32, u32, u32)>,
        offset: u32,
    },
    /// Live current-frame tiles plus `needed` exceed the device's hard `max_vertices` ceiling.
    Exhausted,
}

/// Pure free-list + contiguous LRU eviction + compaction planner for `GpuTileSlabAllocator`.
struct SlabRegionIndex {
    capacity_vertices: u32,
    max_vertices: u32,
    resident: HashMap<TileKeyId, SlabEntry>,
    free_blocks: Vec<(u32, u32)>, // (offset, len)
    bump_cursor: u32,
}

impl SlabRegionIndex {
    fn new(initial_capacity_vertices: u32, max_vertices: u32) -> Self {
        let max_v = max_vertices.max(1);
        let cap = initial_capacity_vertices.max(65_536).min(max_v);
        Self {
            capacity_vertices: cap,
            max_vertices: max_v,
            resident: HashMap::new(),
            free_blocks: Vec::new(),
            bump_cursor: 0,
        }
    }

    fn take_best_fit(&mut self, needed: u32) -> Option<u32> {
        let (idx, (off, len)) = self
            .free_blocks
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, (_, l))| *l >= needed)
            .min_by_key(|(_, (_, l))| *l)?;
        self.free_blocks.swap_remove(idx);
        if len > needed {
            self.free_blocks.push((off + needed, len - needed));
        }
        Some(off)
    }

    fn try_bump(&mut self, needed: u32) -> Option<u32> {
        let end = self.bump_cursor.checked_add(needed)?;
        if end <= self.capacity_vertices {
            let off = self.bump_cursor;
            self.bump_cursor = end;
            Some(off)
        } else {
            None
        }
    }

    fn reclaim_tail(&mut self) {
        while let Some(&(o, l)) = self.free_blocks.last() {
            if o.saturating_add(l) == self.bump_cursor {
                self.bump_cursor = o;
                self.free_blocks.pop();
            } else {
                break;
            }
        }
    }

    fn coalesce_free_blocks(&mut self) {
        if self.free_blocks.is_empty() {
            return;
        }
        if self.free_blocks.len() >= 2 {
            self.free_blocks.sort_unstable_by_key(|(o, _)| *o);
            let mut merged: Vec<(u32, u32)> = Vec::with_capacity(self.free_blocks.len());
            for (o, l) in self.free_blocks.drain(..) {
                if l == 0 {
                    continue;
                }
                if let Some(last) = merged.last_mut() {
                    if last.0.saturating_add(last.1) == o {
                        last.1 = last.1.saturating_add(l);
                        continue;
                    }
                }
                merged.push((o, l));
            }
            self.free_blocks = merged;
        }
        self.reclaim_tail();
    }

    /// Inserts `(off, len)` into an already-sorted, coalesced `free_blocks` list, merges with
    /// immediate neighbors, reclaims any trailing space into `bump_cursor`, and returns the
    /// merged contiguous length of the affected free span.
    fn insert_free_block_sorted(&mut self, off: u32, len: u32) -> u32 {
        if len == 0 {
            return 0;
        }
        let pos = self.free_blocks.partition_point(|&(o, _)| o < off);
        let idx = if pos > 0
            && self.free_blocks[pos - 1]
                .0
                .saturating_add(self.free_blocks[pos - 1].1)
                == off
        {
            self.free_blocks[pos - 1].1 = self.free_blocks[pos - 1].1.saturating_add(len);
            pos - 1
        } else {
            self.free_blocks.insert(pos, (off, len));
            pos
        };
        if idx + 1 < self.free_blocks.len()
            && self.free_blocks[idx]
                .0
                .saturating_add(self.free_blocks[idx].1)
                == self.free_blocks[idx + 1].0
        {
            let next_len = self.free_blocks[idx + 1].1;
            self.free_blocks[idx].1 = self.free_blocks[idx].1.saturating_add(next_len);
            self.free_blocks.remove(idx + 1);
        }
        let merged_len = self.free_blocks[idx].1;
        self.reclaim_tail();
        merged_len
    }

    fn plan_alloc(&mut self, needed: u32, current_frame: u64) -> SlabAllocPlan {
        if needed == 0 || needed > self.max_vertices {
            return SlabAllocPlan::Exhausted;
        }

        // 1. Reuse best-fit free block.
        if let Some(off) = self.take_best_fit(needed) {
            return SlabAllocPlan::InPlace { offset: off };
        }

        // 2. Bump allocate if space remains in the current slab.
        if let Some(off) = self.try_bump(needed) {
            return SlabAllocPlan::InPlace { offset: off };
        }

        // 3. Coalesce existing free spans and evict stale LRU tiles until a contiguous
        //    free block >= needed (or reclaimed tail space) actually exists.
        self.coalesce_free_blocks();
        if let Some(off) = self.take_best_fit(needed) {
            return SlabAllocPlan::InPlace { offset: off };
        }
        if let Some(off) = self.try_bump(needed) {
            return SlabAllocPlan::InPlace { offset: off };
        }

        let mut stale: Vec<(TileKeyId, SlabEntry)> = self
            .resident
            .iter()
            .filter(|(_, e)| e.last_used_frame < current_frame)
            .map(|(k, e)| (*k, *e))
            .collect();
        stale.sort_unstable_by_key(|(_, e)| (e.last_used_frame, e.offset));

        for (k, e) in stale {
            self.resident.remove(&k);
            let merged_len = self.insert_free_block_sorted(e.offset, e.len);
            if merged_len >= needed {
                if let Some(off) = self.take_best_fit(needed) {
                    return SlabAllocPlan::InPlace { offset: off };
                }
            }
            if let Some(off) = self.try_bump(needed) {
                return SlabAllocPlan::InPlace { offset: off };
            }
        }

        // 4. All stale tiles are evicted; compact resident tiles (and grow only if needed and
        //    strictly within `self.max_vertices` so we never exceed `max_storage_buffer_binding_size`).
        let live_vertices: u64 = self.resident.values().map(|e| e.len as u64).sum();
        let required_total = live_vertices.saturating_add(needed as u64);
        if required_total > self.max_vertices as u64 {
            return SlabAllocPlan::Exhausted;
        }

        let new_capacity = if required_total <= self.capacity_vertices as u64 {
            // Fragmentation compaction within the existing slab capacity (zero growth).
            self.capacity_vertices
        } else {
            let doubled = (self.capacity_vertices as u64).saturating_mul(2);
            let padded = required_total.saturating_add(65_536);
            doubled.max(padded).min(self.max_vertices as u64) as u32
        };

        let mut live_entries: Vec<(TileKeyId, u32, u32)> = self
            .resident
            .iter()
            .map(|(k, e)| (*k, e.offset, e.len))
            .collect();
        live_entries.sort_unstable_by_key(|&(_, old_off, _)| old_off);

        let mut copies: Vec<(u32, u32, u32)> = Vec::new();
        let mut dst_cursor = 0u32;
        for (key, old_off, len) in live_entries {
            if let Some(entry) = self.resident.get_mut(&key) {
                entry.offset = dst_cursor;
            }
            if len > 0 {
                if let Some(last) = copies.last_mut() {
                    if last.0.saturating_add(last.2) == old_off
                        && last.1.saturating_add(last.2) == dst_cursor
                    {
                        last.2 = last.2.saturating_add(len);
                    } else {
                        copies.push((old_off, dst_cursor, len));
                    }
                } else {
                    copies.push((old_off, dst_cursor, len));
                }
                dst_cursor = dst_cursor.saturating_add(len);
            }
        }

        self.free_blocks.clear();
        self.capacity_vertices = new_capacity;
        let alloc_offset = dst_cursor;
        self.bump_cursor = dst_cursor.saturating_add(needed);

        SlabAllocPlan::Rebuild {
            new_capacity,
            copies,
            offset: alloc_offset,
        }
    }
}

/// Free-list GPU vertex slab allocator holding tile-local RTC vertices across frames.
struct GpuTileSlabAllocator {
    buffer: wgpu::Buffer,
    index: SlabRegionIndex,
}

impl GpuTileSlabAllocator {
    fn max_vertices_for_device(device: &wgpu::Device) -> u32 {
        let limits = device.limits();
        let max_bytes = (limits.max_storage_buffer_binding_size as u64).min(limits.max_buffer_size);
        let vert_size = std::mem::size_of::<RteTileVertex>() as u64;
        ((max_bytes / vert_size).min(u32::MAX as u64)).max(1) as u32
    }

    fn new(device: &wgpu::Device, initial_capacity_vertices: u32) -> Self {
        let max_vertices = Self::max_vertices_for_device(device);
        let index = SlabRegionIndex::new(initial_capacity_vertices, max_vertices);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_earth_tile_vertex_slab"),
            size: (index.capacity_vertices as u64) * (std::mem::size_of::<RteTileVertex>() as u64),
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        Self { buffer, index }
    }

    fn alloc_range(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        needed: u32,
        current_frame: u64,
    ) -> Option<(u32, bool)> {
        let vert_size = std::mem::size_of::<RteTileVertex>() as u64;
        debug_assert_eq!(vert_size % wgpu::COPY_BUFFER_ALIGNMENT, 0);

        match self.index.plan_alloc(needed, current_frame) {
            SlabAllocPlan::InPlace { offset } => Some((offset, false)),
            SlabAllocPlan::Rebuild {
                new_capacity,
                copies,
                offset,
            } => {
                let new_buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("strata_earth_tile_vertex_slab_grown"),
                    size: (new_capacity as u64) * vert_size,
                    usage: wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::COPY_DST
                        | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                });
                if !copies.is_empty() {
                    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("strata_earth_slab_compact_copy"),
                    });
                    for (src_v, dst_v, count_v) in copies {
                        enc.copy_buffer_to_buffer(
                            &self.buffer,
                            (src_v as u64) * vert_size,
                            &new_buf,
                            (dst_v as u64) * vert_size,
                            (count_v as u64) * vert_size,
                        );
                    }
                    queue.submit(Some(enc.finish()));
                }
                self.buffer = new_buf;
                Some((offset, true))
            }
            SlabAllocPlan::Exhausted => None,
        }
    }

    fn upload_meshes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &[Arc<RetainedTileMesh>],
        active_keys: impl IntoIterator<Item = TileKeyId>,
        frame_idx: u64,
        budget: usize,
    ) -> (bool, bool) {
        let mut bind_group_dirty = false;
        let mut deferred_any = false;
        let mut uploaded = 0usize;

        // First mark already-resident entries for visible/fallback keys as fresh this frame so LRU
        // never evicts an active tile or fallback while uploading new tiles.
        for key in active_keys {
            if let Some(entry) = self.index.resident.get_mut(&key) {
                entry.last_used_frame = frame_idx;
            }
        }
        for mesh in meshes {
            if let Some(entry) = self.index.resident.get_mut(&mesh.key) {
                if entry.len == mesh.vertices.len() as u32
                    && entry.grid_res == mesh.grid_res
                    && entry.has_skirts == mesh.has_skirts
                {
                    entry.last_used_frame = frame_idx;
                }
            }
        }

        for mesh in meshes {
            let needed = mesh.vertices.len() as u32;
            if needed == 0 {
                continue;
            }
            if let Some(entry) = self.index.resident.get(&mesh.key) {
                if entry.revision == mesh.revision
                    && entry.len == needed
                    && entry.grid_res == mesh.grid_res
                    && entry.has_skirts == mesh.has_skirts
                {
                    continue;
                }
            }
            if uploaded >= budget {
                deferred_any = true;
                continue;
            }
            if let Some(old) = self.index.resident.remove(&mesh.key) {
                self.index.free_blocks.push((old.offset, old.len));
                self.index.coalesce_free_blocks();
            }
            let Some((off, rebuilt)) = self.alloc_range(device, queue, needed, frame_idx) else {
                deferred_any = true;
                continue;
            };
            if rebuilt {
                bind_group_dirty = true;
            }
            let byte_offset = (off as u64) * (std::mem::size_of::<RteTileVertex>() as u64);
            queue.write_buffer(
                &self.buffer,
                byte_offset,
                bytemuck::cast_slice(&mesh.vertices),
            );
            let bounding_radius = if mesh.bounding_radius.is_finite() && mesh.bounding_radius > 0.0
            {
                mesh.bounding_radius
            } else {
                mesh.vertices
                    .iter()
                    .map(|v| {
                        v.pos_u[0] * v.pos_u[0] + v.pos_u[1] * v.pos_u[1] + v.pos_u[2] * v.pos_u[2]
                    })
                    .fold(0.0f32, f32::max)
                    .sqrt()
            };
            self.index.resident.insert(
                mesh.key,
                SlabEntry {
                    revision: mesh.revision,
                    offset: off,
                    len: needed,
                    grid_res: mesh.grid_res,
                    has_skirts: mesh.has_skirts,
                    bounding_radius,
                    last_used_frame: frame_idx,
                },
            );
            uploaded += 1;
        }
        (bind_group_dirty, deferred_any)
    }

    fn resident_slot(&self, key: TileKeyId, revision: u64) -> Option<(u32, u32, bool, f32)> {
        let entry = self.index.resident.get(&key)?;
        let _ = revision;
        Some((
            entry.offset,
            entry.grid_res,
            entry.has_skirts,
            entry.bounding_radius,
        ))
    }
}

#[derive(Clone, Copy)]
struct AtlasSlot {
    tex_id: u64,
    revision: u64,
    layer: u32,
    last_used_frame: u64,
}

/// LRU `Texture2DArray` tile imagery atlas (layer 0 = solid white fallback).
struct GpuImageryAtlas {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    slots_by_id: HashMap<u64, AtlasSlot>,
    layer_owner: Vec<Option<u64>>,
}

impl GpuImageryAtlas {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: u32,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let layers = layers.max(16);
        let format = if color_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_earth_imagery_atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_TILE_SIZE,
                height: ATLAS_TILE_SIZE,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        // Layer 0: solid white fallback texture.
        let white = vec![255u8; (ATLAS_TILE_SIZE * ATLAS_TILE_SIZE * 4) as usize];
        Self::write_layer(queue, &texture, 0, ATLAS_TILE_SIZE, ATLAS_TILE_SIZE, &white);

        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("strata_earth_imagery_atlas_view"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });

        Self {
            _texture: texture,
            view,
            slots_by_id: HashMap::new(),
            layer_owner: vec![None; layers as usize],
        }
    }

    fn write_layer(
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        layer: u32,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) {
        if w == ATLAS_TILE_SIZE
            && h == ATLAS_TILE_SIZE
            && rgba.len() >= (ATLAS_TILE_SIZE * ATLAS_TILE_SIZE * 4) as usize
        {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &rgba[..(ATLAS_TILE_SIZE * ATLAS_TILE_SIZE * 4) as usize],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ATLAS_TILE_SIZE * 4),
                    rows_per_image: Some(ATLAS_TILE_SIZE),
                },
                wgpu::Extent3d {
                    width: ATLAS_TILE_SIZE,
                    height: ATLAS_TILE_SIZE,
                    depth_or_array_layers: 1,
                },
            );
            return;
        }
        // Nearest/bilinear resample into ATLAS_TILE_SIZE x ATLAS_TILE_SIZE on CPU edge case.
        let mut resampled = vec![255u8; (ATLAS_TILE_SIZE * ATLAS_TILE_SIZE * 4) as usize];
        if w > 0 && h > 0 && rgba.len() >= (w * h * 4) as usize {
            for dy in 0..ATLAS_TILE_SIZE {
                let sy = ((dy as u64 * h as u64) / ATLAS_TILE_SIZE as u64).min(h as u64 - 1) as u32;
                for dx in 0..ATLAS_TILE_SIZE {
                    let sx =
                        ((dx as u64 * w as u64) / ATLAS_TILE_SIZE as u64).min(w as u64 - 1) as u32;
                    let si = ((sy * w + sx) * 4) as usize;
                    let di = ((dy * ATLAS_TILE_SIZE + dx) * 4) as usize;
                    resampled[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
                }
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &resampled,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_TILE_SIZE * 4),
                rows_per_image: Some(ATLAS_TILE_SIZE),
            },
            wgpu::Extent3d {
                width: ATLAS_TILE_SIZE,
                height: ATLAS_TILE_SIZE,
                depth_or_array_layers: 1,
            },
        );
    }

    fn upload_textures(
        &mut self,
        queue: &wgpu::Queue,
        textures: &[Arc<RetainedTileTexture>],
        frame_idx: u64,
        budget: usize,
    ) -> bool {
        for tex in textures {
            if let Some(slot) = self.slots_by_id.get_mut(&tex.id) {
                if slot.revision == tex.revision {
                    slot.last_used_frame = frame_idx;
                }
            }
        }
        let mut uploaded = 0usize;
        let mut deferred_any = false;
        for tex in textures {
            if let Some(slot) = self.slots_by_id.get(&tex.id) {
                if slot.revision == tex.revision {
                    continue;
                }
            }
            if uploaded >= budget {
                deferred_any = true;
                continue;
            }
            let target_layer = if let Some(existing) = self.slots_by_id.get(&tex.id) {
                existing.layer
            } else if let Some((idx, _)) = self
                .layer_owner
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, owner)| owner.is_none())
            {
                idx as u32
            } else if let Some((victim_id, victim_layer)) = self
                .slots_by_id
                .values()
                .filter(|s| s.last_used_frame < frame_idx)
                .min_by_key(|s| s.last_used_frame)
                .map(|s| (s.tex_id, s.layer))
            {
                self.slots_by_id.remove(&victim_id);
                victim_layer
            } else {
                continue;
            };

            Self::write_layer(
                queue,
                &self._texture,
                target_layer,
                tex.width,
                tex.height,
                &tex.rgba8,
            );
            self.layer_owner[target_layer as usize] = Some(tex.id);
            self.slots_by_id.insert(
                tex.id,
                AtlasSlot {
                    tex_id: tex.id,
                    revision: tex.revision,
                    layer: target_layer,
                    last_used_frame: frame_idx,
                },
            );
            uploaded += 1;
        }
        deferred_any
    }

    #[inline]
    fn layer_for(&self, tex_id: Option<u64>, revision: u64) -> u32 {
        let Some(id) = tex_id else {
            return 0;
        };
        let _ = revision;
        self.slots_by_id.get(&id).map(|s| s.layer).unwrap_or(0)
    }
}

struct CachedIndexTopology {
    buffer: wgpu::Buffer,
    index_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuGeoVertex {
    pos_u: [f32; 4],
    norm_v: [f32; 4],
    color: [f32; 4],
}

struct CachedDynamicGpuMesh {
    revision: u64,
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
    last_used_seq: u64,
}

struct CachedGeoGpuMesh {
    revision: u64,
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
    has_vertex_alpha: bool,
    albedo_tex_id: Option<u64>,
    last_used_seq: u64,
}

/// Composite 10-slot PBR texture cache key:
/// `[albedo, normal, metallic_roughness, ao, emissive, clearcoat, anisotropy, sheen, transmission, height]`.
type GeoMaterialTexKey = [Option<u64>; 10];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct GeoBatchKey {
    mesh_id: u64,
    tex_key: GeoMaterialTexKey,
    double_sided: bool,
    wireframe: bool,
    cast_shadows: bool,
}

struct CachedGeoTexture {
    revision: u64,
    width: u32,
    height: u32,
    has_alpha: bool,
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    last_used_seq: u64,
}

struct OffscreenTarget {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    readback: wgpu::Buffer,
    padded_bytes_per_row: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuLineUniforms {
    anchor_rel_eye: [f32; 4],
}

struct CachedLineBatch {
    revision: u64,
    vbuf: wgpu::Buffer,
    vertex_count: u32,
    last_used_seq: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuCustomShaderVertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuCustomShaderUniforms {
    view_proj_rte: [[f32; 4]; 4],
    model_col0: [f32; 4],
    model_col1: [f32; 4],
    model_col2: [f32; 4],
    eye_time: [f32; 4],
    sun_dir: [f32; 4],
    custom_f32: [[f32; 4]; 16],
}

struct CachedCustomShaderMesh {
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
    last_used_seq: u64,
}

struct CachedSceneOverlay3D {
    width: u32,
    height: u32,
    fingerprint: u64,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

struct GpuEnvironmentState {
    land_mask_id_rev: Option<(u64, u64)>,
    cloud_map_id_rev: Option<(u64, u64)>,
    moon_tex_id_rev: Option<(u64, u64)>,
    skybox_cube_id_rev: Option<(u64, u64)>,
    stars_ptr: usize,
    stars_len: usize,
    land_mask_view: wgpu::TextureView,
    cloud_map_view: wgpu::TextureView,
    cloud_noise_view: wgpu::TextureView,
    moon_view: wgpu::TextureView,
    skybox_cube_view: wgpu::TextureView,
    env_sampler: wgpu::Sampler,
    cloud_noise_sampler: wgpu::Sampler,
    star_buffer: wgpu::Buffer,
    star_capacity: usize,
    star_count: u32,
}

struct SrgbDownsampleLuts {
    to_lin_div4_scaled: [f32; 256],
    to_srgb: [u8; 16384],
}

fn srgb_downsample_luts() -> &'static SrgbDownsampleLuts {
    static LUTS: std::sync::OnceLock<SrgbDownsampleLuts> = std::sync::OnceLock::new();
    LUTS.get_or_init(|| {
        const MAX_IDX: f32 = 16383.0;
        let mut to_lin_div4_scaled = [0.0f32; 256];
        for (i, slot) in to_lin_div4_scaled.iter_mut().enumerate() {
            let x = i as f32 / 255.0;
            let lin = if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            };
            *slot = lin * (0.25 * MAX_IDX);
        }
        let mut to_srgb = [0u8; 16384];
        for (i, slot) in to_srgb.iter_mut().enumerate() {
            let x = (i as f32 / MAX_IDX).clamp(0.0, 1.0);
            let s = if x <= 0.0031308 {
                x * 12.92
            } else {
                1.055 * x.powf(1.0 / 2.4) - 0.055
            };
            *slot = (s * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        SrgbDownsampleLuts {
            to_lin_div4_scaled,
            to_srgb,
        }
    })
}

fn downsample_srgb_rows(
    src: &[u8],
    w: u32,
    h: u32,
    nw: u32,
    y_start: u32,
    out_slice: &mut [u8],
    luts: &SrgbDownsampleLuts,
) {
    let w_usize = w as usize;
    let nw_usize = nw as usize;
    let row_stride = w_usize * 4;
    let lin = &luts.to_lin_div4_scaled;
    let srgb = &luts.to_srgb;
    let fast_x = w >= nw * 2;
    let y_count = out_slice.len() / (nw_usize * 4);

    for dy in 0..y_count {
        let y = y_start + dy as u32;
        let sy0 = (y * 2).min(h - 1) as usize;
        let sy1 = (y * 2 + 1).min(h - 1) as usize;
        let row0 = &src[sy0 * row_stride..(sy0 + 1) * row_stride];
        let row1 = &src[sy1 * row_stride..(sy1 + 1) * row_stride];
        let out_row = &mut out_slice[dy * nw_usize * 4..(dy + 1) * nw_usize * 4];

        if fast_x {
            for x in 0..nw_usize {
                let s = x * 8;
                let a = &row0[s..s + 8];
                let b = &row1[s..s + 8];
                let ir = (lin[a[0] as usize]
                    + lin[a[4] as usize]
                    + lin[b[0] as usize]
                    + lin[b[4] as usize]
                    + 0.5) as usize;
                let ig = (lin[a[1] as usize]
                    + lin[a[5] as usize]
                    + lin[b[1] as usize]
                    + lin[b[5] as usize]
                    + 0.5) as usize;
                let ib = (lin[a[2] as usize]
                    + lin[a[6] as usize]
                    + lin[b[2] as usize]
                    + lin[b[6] as usize]
                    + 0.5) as usize;
                let alpha = (a[3] as u32 + a[7] as u32 + b[3] as u32 + b[7] as u32 + 2) >> 2;
                let d = x * 4;
                out_row[d] = srgb[ir.min(16383)];
                out_row[d + 1] = srgb[ig.min(16383)];
                out_row[d + 2] = srgb[ib.min(16383)];
                out_row[d + 3] = alpha as u8;
            }
        } else {
            for x in 0..nw_usize {
                let sx0 = ((x * 2) as u32).min(w - 1) as usize * 4;
                let sx1 = ((x * 2 + 1) as u32).min(w - 1) as usize * 4;
                let ir = (lin[row0[sx0] as usize]
                    + lin[row0[sx1] as usize]
                    + lin[row1[sx0] as usize]
                    + lin[row1[sx1] as usize]
                    + 0.5) as usize;
                let ig = (lin[row0[sx0 + 1] as usize]
                    + lin[row0[sx1 + 1] as usize]
                    + lin[row1[sx0 + 1] as usize]
                    + lin[row1[sx1 + 1] as usize]
                    + 0.5) as usize;
                let ib = (lin[row0[sx0 + 2] as usize]
                    + lin[row0[sx1 + 2] as usize]
                    + lin[row1[sx0 + 2] as usize]
                    + lin[row1[sx1 + 2] as usize]
                    + 0.5) as usize;
                let alpha = (row0[sx0 + 3] as u32
                    + row0[sx1 + 3] as u32
                    + row1[sx0 + 3] as u32
                    + row1[sx1 + 3] as u32
                    + 2)
                    >> 2;
                let d = x * 4;
                out_row[d] = srgb[ir.min(16383)];
                out_row[d + 1] = srgb[ig.min(16383)];
                out_row[d + 2] = srgb[ib.min(16383)];
                out_row[d + 3] = alpha as u8;
            }
        }
    }
}

fn parallel_downsample_rgba8<F>(w: u32, h: u32, row_fn: F) -> (u32, u32, Vec<u8>)
where
    F: Fn(u32, &mut [u8]) + Sync,
{
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    if nw * nh >= 262_144 && nh >= 64 {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 6);
        let rows_per_chunk = (nh as usize).div_ceil(workers);
        let chunk_bytes = rows_per_chunk * (nw as usize) * 4;
        std::thread::scope(|s| {
            for (chunk_idx, chunk) in out.chunks_mut(chunk_bytes).enumerate() {
                let y_start = (chunk_idx * rows_per_chunk) as u32;
                let rf = &row_fn;
                s.spawn(move || rf(y_start, chunk));
            }
        });
    } else {
        row_fn(0, &mut out);
    }
    (nw, nh, out)
}

fn downsample_srgb_rgba8_half(src: &[u8], w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let luts = srgb_downsample_luts();
    let nw = (w / 2).max(1);
    parallel_downsample_rgba8(w, h, |y_start, chunk| {
        downsample_srgb_rows(src, w, h, nw, y_start, chunk, luts);
    })
}

fn downsample_linear_rows(src: &[u8], w: u32, h: u32, nw: u32, y_start: u32, out_slice: &mut [u8]) {
    let w_usize = w as usize;
    let nw_usize = nw as usize;
    let row_stride = w_usize * 4;
    let fast_x = w >= nw * 2;
    let y_count = out_slice.len() / (nw_usize * 4);

    for dy in 0..y_count {
        let y = y_start + dy as u32;
        let sy0 = (y * 2).min(h - 1) as usize;
        let sy1 = (y * 2 + 1).min(h - 1) as usize;
        let row0 = &src[sy0 * row_stride..(sy0 + 1) * row_stride];
        let row1 = &src[sy1 * row_stride..(sy1 + 1) * row_stride];
        let out_row = &mut out_slice[dy * nw_usize * 4..(dy + 1) * nw_usize * 4];
        if fast_x {
            for x in 0..nw_usize {
                let s = x * 8;
                let a = &row0[s..s + 8];
                let b = &row1[s..s + 8];
                let d = x * 4;
                for c in 0..4 {
                    out_row[d + c] =
                        ((a[c] as u32 + a[4 + c] as u32 + b[c] as u32 + b[4 + c] as u32 + 2) >> 2)
                            as u8;
                }
            }
        } else {
            for x in 0..nw_usize {
                let sx0 = ((x * 2) as u32).min(w - 1) as usize * 4;
                let sx1 = ((x * 2 + 1) as u32).min(w - 1) as usize * 4;
                let d = x * 4;
                for c in 0..4 {
                    out_row[d + c] = ((row0[sx0 + c] as u32
                        + row0[sx1 + c] as u32
                        + row1[sx0 + c] as u32
                        + row1[sx1 + c] as u32
                        + 2)
                        >> 2) as u8;
                }
            }
        }
    }
}

fn downsample_linear_rgba8_half(src: &[u8], w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let nw = (w / 2).max(1);
    parallel_downsample_rgba8(w, h, |y_start, chunk| {
        downsample_linear_rows(src, w, h, nw, y_start, chunk);
    })
}

fn downsample_srgb_rgba8_half_single(src: &[u8], w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let luts = srgb_downsample_luts();
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    downsample_srgb_rows(src, w, h, nw, 0, &mut out, luts);
    (nw, nh, out)
}

fn create_rgba8_cube_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    face_size: u32,
    faces: &[std::sync::Arc<Vec<u8>>; 6],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    let max_dim = device.limits().max_texture_dimension_2d.max(1);
    let mut size = face_size.max(1);
    let mut base_override: Option<[Vec<u8>; 6]> = None;

    if size > max_dim && size > 1 {
        let mut owned: [Vec<u8>; 6] = std::array::from_fn(|i| {
            let expected = (size as usize) * (size as usize) * 4;
            if faces[i].len() >= expected {
                faces[i][..expected].to_vec()
            } else {
                vec![0u8; expected]
            }
        });
        while size > max_dim && size > 1 {
            let cur_size = size;
            let mut next_size = size;
            let next_owned: [Vec<u8>; 6] = std::thread::scope(|s| {
                let handles: [_; 6] = std::array::from_fn(|i| {
                    let buf = owned[i].as_slice();
                    s.spawn(move || downsample_srgb_rgba8_half_single(buf, cur_size, cur_size))
                });
                handles.map(|h| {
                    let (nw, _, down) = h.join().expect("cube downsample thread panicked");
                    next_size = nw;
                    down
                })
            });
            owned = next_owned;
            size = next_size;
        }
        base_override = Some(owned);
    }

    let mip_level_count = if size > 1 {
        32 - size.leading_zeros()
    } else {
        1
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let build_face_mips = |base: &[u8]| -> Vec<(u32, Vec<u8>)> {
        let mut mips = Vec::with_capacity((mip_level_count.saturating_sub(1)) as usize);
        if mip_level_count <= 1 {
            return mips;
        }
        let expected0 = (size as usize) * (size as usize) * 4;
        if base.len() < expected0 {
            return mips;
        }
        let (mut cur_w, _, cur_buf) =
            downsample_srgb_rgba8_half_single(&base[..expected0], size, size);
        mips.push((cur_w, cur_buf));
        for _ in 2..mip_level_count {
            let prev = &mips.last().expect("pushed mip").1;
            let (nw, _, next) = downsample_srgb_rgba8_half_single(prev, cur_w, cur_w);
            cur_w = nw;
            mips.push((cur_w, next));
        }
        mips
    };

    // Generate mip levels 1..N across all 6 cube faces in parallel without copying mip 0.
    let base_refs: [&[u8]; 6] = match &base_override {
        Some(owned) => std::array::from_fn(|i| owned[i].as_slice()),
        None => std::array::from_fn(|i| faces[i].as_slice()),
    };
    let extra_mips: [Vec<(u32, Vec<u8>)>; 6] = if mip_level_count > 1 && size >= 64 {
        let _ = srgb_downsample_luts();
        std::thread::scope(|s| {
            let handles: [_; 6] = std::array::from_fn(|i| {
                let base = base_refs[i];
                s.spawn(move || build_face_mips(base))
            });
            handles.map(|h| h.join().expect("cube mip thread panicked"))
        })
    } else {
        std::array::from_fn(|i| build_face_mips(base_refs[i]))
    };

    for layer in 0..6u32 {
        let expected0 = (size as usize) * (size as usize) * 4;
        if base_refs[layer as usize].len() >= expected0 {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &base_refs[layer as usize][..expected0],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size * 4),
                    rows_per_image: Some(size),
                },
                wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
            );
        }
        for (idx, (mip_w, buf)) in extra_mips[layer as usize].iter().enumerate() {
            let mip = (idx + 1) as u32;
            let expected = (*mip_w as usize) * (*mip_w as usize) * 4;
            if buf.len() >= expected {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &tex,
                        mip_level: mip,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: layer,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    &buf[..expected],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(*mip_w * 4),
                        rows_per_image: Some(*mip_w),
                    },
                    wgpu::Extent3d {
                        width: *mip_w,
                        height: *mip_w,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
    }

    tex.create_view(&wgpu::TextureViewDescriptor {
        label: Some(label),
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    })
}

#[derive(Clone, Copy)]
enum MipGenMode {
    Srgb,
    LinearBox,
}

fn create_rgba8_2d_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> wgpu::TextureView {
    create_rgba8_2d_view_opts(device, queue, label, width, height, rgba, MipGenMode::Srgb)
}

fn create_rgba8_2d_view_opts(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
    mip_mode: MipGenMode,
) -> wgpu::TextureView {
    let max_dim = device.limits().max_texture_dimension_2d.max(1);
    let mut w = width.max(1);
    let mut h = height.max(1);
    let mut scaled: Option<Vec<u8>> = None;
    let initial_expected = (w as usize) * (h as usize) * 4;
    if rgba.len() >= initial_expected && (w > max_dim || h > max_dim) {
        let mut buf = rgba[..initial_expected].to_vec();
        while (w > max_dim || h > max_dim) && w > 1 && h > 1 {
            let (nw, nh, next) = match mip_mode {
                MipGenMode::LinearBox => downsample_linear_rgba8_half(&buf, w, h),
                MipGenMode::Srgb => downsample_srgb_rgba8_half(&buf, w, h),
            };
            w = nw;
            h = nh;
            buf = next;
        }
        scaled = Some(buf);
    }
    let data: &[u8] = scaled.as_deref().unwrap_or(rgba);

    let expected = (w as usize) * (h as usize) * 4;
    let max_mips = if matches!(mip_mode, MipGenMode::LinearBox) {
        6
    } else {
        5
    };
    let mip_level_count = if data.len() >= expected && w >= 64 && h >= 64 {
        (32 - w.min(h).leading_zeros()).min(max_mips)
    } else {
        1
    };

    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    if data.len() >= expected {
        let mut cur_w = w;
        let mut cur_h = h;
        let mut mip_owned: Option<Vec<u8>> = None;
        for mip in 0..mip_level_count {
            let mip_bytes = mip_owned.as_deref().unwrap_or(&data[..expected]);
            let mip_exp = (cur_w as usize) * (cur_h as usize) * 4;
            if mip_bytes.len() >= mip_exp {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &tex,
                        mip_level: mip,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &mip_bytes[..mip_exp],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(cur_w * 4),
                        rows_per_image: Some(cur_h),
                    },
                    wgpu::Extent3d {
                        width: cur_w,
                        height: cur_h,
                        depth_or_array_layers: 1,
                    },
                );
            }
            if mip + 1 < mip_level_count {
                let (nw, nh, next) = match mip_mode {
                    MipGenMode::LinearBox => downsample_linear_rgba8_half(mip_bytes, cur_w, cur_h),
                    MipGenMode::Srgb => downsample_srgb_rgba8_half(mip_bytes, cur_w, cur_h),
                };
                cur_w = nw;
                cur_h = nh;
                mip_owned = Some(next);
            }
        }
    }
    tex.create_view(&Default::default())
}

fn downsample_cloud_r8_half(src: &[u8], w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; (nw as usize) * (nh as usize)];
    let w_usize = w as usize;
    let nw_usize = nw as usize;
    for y in 0..(nh as usize) {
        let y0 = ((y * 2) as u32).min(h - 1) as usize * w_usize;
        let y1 = ((y * 2 + 1) as u32).min(h - 1) as usize * w_usize;
        let out_row = &mut out[y * nw_usize..(y + 1) * nw_usize];
        for (x, dst) in out_row.iter_mut().enumerate() {
            let x0 = ((x * 2) as u32).min(w - 1) as usize;
            let x1 = ((x * 2 + 1) as u32).min(w - 1) as usize;
            let a = src[y0 + x0] as u32;
            let b = src[y0 + x1] as u32;
            let c = src[y1 + x0] as u32;
            let d = src[y1 + x1] as u32;
            let avg = (a + b + c + d + 2) >> 2;
            let m = a.max(b).max(c).max(d);
            *dst = ((avg * 7 + m + 4) >> 3) as u8;
        }
    }
    (nw, nh, out)
}

fn create_cloud_density_r8_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> wgpu::TextureView {
    let max_dim = device.limits().max_texture_dimension_2d.max(1);
    let mut w = width.max(1);
    let mut h = height.max(1);
    let initial_px = (w as usize) * (h as usize);
    let mut r8 = vec![0u8; initial_px];
    if rgba.len() >= initial_px * 4 {
        for (i, px) in rgba[..initial_px * 4].chunks_exact(4).enumerate() {
            let r = px[0];
            let g = px[1];
            let b = px[2];
            let a = px[3];
            if a == 255 {
                r8[i] = ((77 * r as u32 + 150 * g as u32 + 29 * b as u32 + 128) >> 8) as u8;
            } else if a > 0 {
                let inv = 1.0 / 255.0;
                let af = a as f32 * inv;
                let luma = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) * inv;
                let t = ((af - 0.97) * (1.0 / 0.029)).clamp(0.0, 1.0);
                let sm = t * t * (3.0 - 2.0 * t);
                let d = af * (luma * sm + (1.0 - sm));
                r8[i] = (d.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    }
    while (w > max_dim || h > max_dim) && w > 1 && h > 1 {
        let (nw, nh, next) = downsample_cloud_r8_half(&r8, w, h);
        w = nw;
        h = nh;
        r8 = next;
    }

    let mip_level_count = if w >= 64 && h >= 64 {
        (32 - w.min(h).leading_zeros()).min(6)
    } else {
        1
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let mut cur_w = w;
    let mut cur_h = h;
    let mut cur_buf = r8;
    for mip in 0..mip_level_count {
        let mip_exp = (cur_w as usize) * (cur_h as usize);
        if cur_buf.len() >= mip_exp {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: mip,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &cur_buf[..mip_exp],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(cur_w),
                    rows_per_image: Some(cur_h),
                },
                wgpu::Extent3d {
                    width: cur_w,
                    height: cur_h,
                    depth_or_array_layers: 1,
                },
            );
        }
        if mip + 1 < mip_level_count {
            let (nw, nh, next) = downsample_cloud_r8_half(&cur_buf, cur_w, cur_h);
            cur_w = nw;
            cur_h = nh;
            cur_buf = next;
        }
    }
    tex.create_view(&Default::default())
}

fn create_cloud_noise_lut_view(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    const DIM: u32 = 128;
    let hash_cell = |ix: u32, iy: u32, period: u32, seed: u32| -> f32 {
        let x = ix % period;
        let y = iy % period;
        let mut h = x
            .wrapping_mul(0x9e37_79b1)
            .wrapping_add(y.wrapping_mul(0x85eb_ca77))
            .wrapping_add(seed.wrapping_mul(0xc2b2_ae3d));
        h ^= h >> 16;
        h = h.wrapping_mul(0x27d4_eb2f);
        h ^= h >> 15;
        (h & 0xffff) as f32 * (1.0 / 65535.0)
    };
    let sample_periodic = |u: f32, v: f32, period: u32, seed: u32| -> u8 {
        let x = u * (period as f32);
        let y = v * (period as f32);
        let ix = x.floor() as u32;
        let iy = y.floor() as u32;
        let fx = x - x.floor();
        let fy = y - y.floor();
        let ux = fx * fx * (3.0 - 2.0 * fx);
        let uy = fy * fy * (3.0 - 2.0 * fy);
        let n00 = hash_cell(ix, iy, period, seed);
        let n10 = hash_cell(ix + 1, iy, period, seed);
        let n01 = hash_cell(ix, iy + 1, period, seed);
        let n11 = hash_cell(ix + 1, iy + 1, period, seed);
        let nx0 = n00 + (n10 - n00) * ux;
        let nx1 = n01 + (n11 - n01) * ux;
        let val = nx0 + (nx1 - nx0) * uy;
        (val.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };

    let mut rgba = vec![0u8; (DIM * DIM * 4) as usize];
    let inv = 1.0 / (DIM as f32);
    for y in 0..DIM {
        let v = (y as f32 + 0.5) * inv;
        for x in 0..DIM {
            let u = (x as f32 + 0.5) * inv;
            let idx = ((y * DIM + x) * 4) as usize;
            rgba[idx] = sample_periodic(u, v, 32, 1);
            rgba[idx + 1] = sample_periodic(u, v, 96, 2);
            rgba[idx + 2] = sample_periodic(u, v, 32, 3);
            rgba[idx + 3] = sample_periodic(u, v, 32, 4);
        }
    }

    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("strata_env_cloud_noise_lut"),
        size: wgpu::Extent3d {
            width: DIM,
            height: DIM,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(DIM * 4),
            rows_per_image: Some(DIM),
        },
        wgpu::Extent3d {
            width: DIM,
            height: DIM,
            depth_or_array_layers: 1,
        },
    );
    tex.create_view(&Default::default())
}

fn build_unit_icosphere(subdivisions: u32) -> (Vec<RteTileVertex>, Vec<u32>) {
    let t = (1.0f32 + 5.0f32.sqrt()) * 0.5;
    let raw = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ];
    let norm = |p: [f32; 3]| -> [f32; 3] {
        let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-6);
        [p[0] / l, p[1] / l, p[2] / l]
    };
    let mut verts: Vec<[f32; 3]> = raw.iter().map(|p| norm(*p)).collect();
    let mut tris: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];

    for _ in 0..subdivisions {
        let mut mid_cache: HashMap<(u32, u32), u32> = HashMap::new();
        let mut get_mid = |a: u32, b: u32, vs: &mut Vec<[f32; 3]>| -> u32 {
            let key = if a < b { (a, b) } else { (b, a) };
            if let Some(&idx) = mid_cache.get(&key) {
                return idx;
            }
            let pa = vs[a as usize];
            let pb = vs[b as usize];
            let m = norm([
                (pa[0] + pb[0]) * 0.5,
                (pa[1] + pb[1]) * 0.5,
                (pa[2] + pb[2]) * 0.5,
            ]);
            let idx = vs.len() as u32;
            vs.push(m);
            mid_cache.insert(key, idx);
            idx
        };
        let mut next_tris = Vec::with_capacity(tris.len() * 4);
        for [a, b, c] in tris {
            let ab = get_mid(a, b, &mut verts);
            let bc = get_mid(b, c, &mut verts);
            let ca = get_mid(c, a, &mut verts);
            next_tris.push([a, ab, ca]);
            next_tris.push([b, bc, ab]);
            next_tris.push([c, ca, bc]);
            next_tris.push([ab, bc, ca]);
        }
        tris = next_tris;
    }

    let rte_verts: Vec<RteTileVertex> = verts
        .into_iter()
        .map(|p| RteTileVertex::new(p, p, [0.0, 0.0]))
        .collect();
    let mut indices = Vec::with_capacity(tris.len() * 3);
    for [a, b, c] in tris {
        indices.push(a);
        indices.push(b);
        indices.push(c);
    }
    (rte_verts, indices)
}

struct CachedParticleTexture {
    revision: u64,
    width: u32,
    height: u32,
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

/// Hardware GPU pass durations resolved asynchronously from `wgpu::Features::TIMESTAMP_QUERY`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuPassTimings {
    /// True when the active adapter/device supports `wgpu::Features::TIMESTAMP_QUERY`.
    pub supported: bool,
    /// Directional shadow-map pass duration on GPU (microseconds).
    pub shadow_pass_us: u32,
    /// Main 3D scene pass (terrain/atmosphere/ocean/buildings/clouds/objects) duration on GPU (microseconds).
    pub scene_3d_pass_us: u32,
    /// Standalone 2D overlay / cached-3D blit+composite pass duration on GPU (microseconds).
    pub overlay_pass_us: u32,
    /// Combined 3D GPU duration (`shadow_pass_us + scene_3d_pass_us`).
    pub total_3d_gpu_us: u32,
}

const GPU_TS_SLOTS: usize = 3;
const GPU_TS_QUERY_COUNT: u32 = 6; // [0..2]=shadow, [2..4]=main 3D, [4..6]=overlay/blit
const GPU_TS_RESOLVE_STRIDE: u64 = 256; // WebGPU QUERY_RESOLVE_BUFFER_ALIGNMENT

struct TimestampSlot {
    query_set: wgpu::QuerySet,
    resolve_buffer: wgpu::Buffer,
    readback_buffer: wgpu::Buffer,
    mapped_ready: Arc<std::sync::atomic::AtomicBool>,
    in_flight: bool,
    wrote_shadow: bool,
    wrote_main: bool,
    wrote_overlay: bool,
}

struct GpuTimestampProfiler {
    slots: Vec<TimestampSlot>,
    next_slot: usize,
    timestamp_period_ns: f64,
    last_timings: GpuPassTimings,
}

impl GpuTimestampProfiler {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let mut slots = Vec::with_capacity(GPU_TS_SLOTS);
        let resolve_bytes = GPU_TS_RESOLVE_STRIDE * 3;
        let readback_bytes = (GPU_TS_QUERY_COUNT as u64) * 8;
        for i in 0..GPU_TS_SLOTS {
            let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some(&format!("strata_gpu_ts_query_set_{i}")),
                ty: wgpu::QueryType::Timestamp,
                count: GPU_TS_QUERY_COUNT,
            });
            let resolve_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("strata_gpu_ts_resolve_{i}")),
                size: resolve_bytes,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let readback_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("strata_gpu_ts_readback_{i}")),
                size: readback_bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            slots.push(TimestampSlot {
                query_set,
                resolve_buffer,
                readback_buffer,
                mapped_ready: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                in_flight: false,
                wrote_shadow: false,
                wrote_main: false,
                wrote_overlay: false,
            });
        }
        Self {
            slots,
            next_slot: 0,
            timestamp_period_ns: (queue.get_timestamp_period() as f64).max(0.0),
            last_timings: GpuPassTimings {
                supported: true,
                ..Default::default()
            },
        }
    }

    fn poll_ready(&mut self, device: &wgpu::Device) {
        device.poll(wgpu::Maintain::Poll);
        let period_ns = self.timestamp_period_ns;
        for slot in &mut self.slots {
            if !slot.in_flight || !slot.mapped_ready.load(std::sync::atomic::Ordering::Acquire) {
                continue;
            }
            {
                let view = slot.readback_buffer.slice(..).get_mapped_range();
                if view.len() >= (GPU_TS_QUERY_COUNT as usize) * 8 {
                    let read_u64 = |idx: usize| -> u64 {
                        let off = idx * 8;
                        u64::from_le_bytes(view[off..off + 8].try_into().unwrap_or([0; 8]))
                    };
                    let ticks_to_us = |start: u64, end: u64| -> u32 {
                        let delta = end.saturating_sub(start) as f64;
                        ((delta * period_ns) / 1000.0)
                            .round()
                            .clamp(0.0, u32::MAX as f64) as u32
                    };
                    if slot.wrote_shadow {
                        self.last_timings.shadow_pass_us = ticks_to_us(read_u64(0), read_u64(1));
                    } else if slot.wrote_main {
                        self.last_timings.shadow_pass_us = 0;
                    }
                    if slot.wrote_main {
                        self.last_timings.scene_3d_pass_us = ticks_to_us(read_u64(2), read_u64(3));
                        self.last_timings.total_3d_gpu_us = self
                            .last_timings
                            .shadow_pass_us
                            .saturating_add(self.last_timings.scene_3d_pass_us);
                    }
                    if slot.wrote_overlay {
                        self.last_timings.overlay_pass_us = ticks_to_us(read_u64(4), read_u64(5));
                    }
                }
            }
            slot.readback_buffer.unmap();
            slot.mapped_ready
                .store(false, std::sync::atomic::Ordering::Release);
            slot.in_flight = false;
            slot.wrote_shadow = false;
            slot.wrote_main = false;
            slot.wrote_overlay = false;
        }
    }

    fn acquire_idle_slot(&mut self, device: &wgpu::Device) -> Option<usize> {
        self.poll_ready(device);
        let n = self.slots.len();
        for off in 0..n {
            let idx = (self.next_slot + off) % n;
            if !self.slots[idx].in_flight {
                self.next_slot = (idx + 1) % n;
                let s = &mut self.slots[idx];
                s.wrote_shadow = false;
                s.wrote_main = false;
                s.wrote_overlay = false;
                return Some(idx);
            }
        }
        None
    }

    fn resolve_and_copy(&self, slot_idx: usize, encoder: &mut wgpu::CommandEncoder) {
        let slot = &self.slots[slot_idx];
        // Vulkan requires resolving ONLY query indices that were actually written in this submission;
        // resolving unwritten queries blocks forever on VK_QUERY_RESULT_WAIT_BIT.
        if slot.wrote_shadow {
            encoder.resolve_query_set(&slot.query_set, 0..2, &slot.resolve_buffer, 0);
            encoder.copy_buffer_to_buffer(&slot.resolve_buffer, 0, &slot.readback_buffer, 0, 16);
        }
        if slot.wrote_main {
            encoder.resolve_query_set(
                &slot.query_set,
                2..4,
                &slot.resolve_buffer,
                GPU_TS_RESOLVE_STRIDE,
            );
            encoder.copy_buffer_to_buffer(
                &slot.resolve_buffer,
                GPU_TS_RESOLVE_STRIDE,
                &slot.readback_buffer,
                16,
                16,
            );
        }
        if slot.wrote_overlay {
            encoder.resolve_query_set(
                &slot.query_set,
                4..6,
                &slot.resolve_buffer,
                GPU_TS_RESOLVE_STRIDE * 2,
            );
            encoder.copy_buffer_to_buffer(
                &slot.resolve_buffer,
                GPU_TS_RESOLVE_STRIDE * 2,
                &slot.readback_buffer,
                32,
                16,
            );
        }
    }

    fn begin_async_map(&mut self, slot_idx: usize) {
        let slot = &mut self.slots[slot_idx];
        if !slot.wrote_shadow && !slot.wrote_main && !slot.wrote_overlay {
            return;
        }
        slot.in_flight = true;
        slot.mapped_ready
            .store(false, std::sync::atomic::Ordering::Release);
        let ready = Arc::clone(&slot.mapped_ready);
        slot.readback_buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |res| {
                if res.is_ok() {
                    ready.store(true, std::sync::atomic::Ordering::Release);
                }
            });
    }
}

/// Hardware-accelerated `wgpu` 3D renderer capable of rendering directly into any `TextureView`
/// (swapchain surface) or offscreen RGBA target.
pub struct Wgpu3DRenderer {
    _device_liveness: Arc<()>,
    device_key: crate::gpu_ext::GpuDeviceKey,
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    color_format: wgpu::TextureFormat,
    sample_count: u32,
    supports_msaa_4x: bool,
    camera_buffer: wgpu::Buffer,
    sky_pipeline: wgpu::RenderPipeline,
    sky_opaque_pipeline: wgpu::RenderPipeline,
    sky_bind_group_layout: wgpu::BindGroupLayout,
    sky_bind_group: wgpu::BindGroup,
    star_pipeline: wgpu::RenderPipeline,
    star_bind_group_layout: wgpu::BindGroupLayout,
    star_bind_group: wgpu::BindGroup,
    cloud_pipeline: wgpu::RenderPipeline,
    cloud_inside_pipeline: wgpu::RenderPipeline,
    cloud_twosided_pipeline: wgpu::RenderPipeline,
    cloud_bind_group_layout: wgpu::BindGroupLayout,
    cloud_bind_group: wgpu::BindGroup,
    cloud_vbuf: wgpu::Buffer,
    cloud_ibuf: wgpu::Buffer,
    cloud_index_count: u32,
    env_state: GpuEnvironmentState,
    terrain_pipeline: wgpu::RenderPipeline,
    terrain_opaque_pipeline: wgpu::RenderPipeline,
    terrain_water_mask_pipeline: wgpu::RenderPipeline,
    terrain_shadow_pipeline: wgpu::RenderPipeline,
    terrain_bind_group_layout: wgpu::BindGroupLayout,
    terrain_bind_group: wgpu::BindGroup,
    terrain_sampler: wgpu::Sampler,
    shadow_ocean_bgl: wgpu::BindGroupLayout,
    shadow_ocean_bind_group: wgpu::BindGroup,
    shadow_sampler: wgpu::Sampler,
    _shadow_fallback_tex: wgpu::Texture,
    shadow_fallback_view: wgpu::TextureView,
    shadow_target: Option<(u32, wgpu::Texture, wgpu::TextureView)>,
    ocean_uniform_buffer: wgpu::Buffer,
    coastal_sdf_sampler: wgpu::Sampler,
    _coastal_sdf_fallback_tex: wgpu::Texture,
    coastal_sdf_fallback_view: wgpu::TextureView,
    coastal_sdf_cached: Option<(u64, u64, u32, u32, wgpu::Texture, wgpu::TextureView)>,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    last_uploaded_terrain_sig: u64,
    scratch_tagged_instances: Vec<((u32, bool), bool, GpuTileInstance)>,
    scratch_instances_gpu: Vec<GpuTileInstance>,
    slab: GpuTileSlabAllocator,
    atlas: GpuImageryAtlas,
    topologies: HashMap<(u32, bool), CachedIndexTopology>,
    dynamic_pipeline: wgpu::RenderPipeline,
    dynamic_bind_group_layout: wgpu::BindGroupLayout,
    dynamic_uniform_buffer: wgpu::Buffer,
    dynamic_uniform_capacity: usize,
    dynamic_uniform_stride: u32,
    dynamic_bind_group: wgpu::BindGroup,
    dynamic_meshes: HashMap<u64, CachedDynamicGpuMesh>,
    geo_object_pipeline: wgpu::RenderPipeline,
    geo_object_cull_pipeline: wgpu::RenderPipeline,
    geo_object_transparent_pipeline: wgpu::RenderPipeline,
    geo_object_transparent_cull_pipeline: wgpu::RenderPipeline,
    geo_object_wireframe_pipeline: Option<wgpu::RenderPipeline>,
    geo_object_cull_wireframe_pipeline: Option<wgpu::RenderPipeline>,
    geo_object_transparent_wireframe_pipeline: Option<wgpu::RenderPipeline>,
    geo_object_transparent_cull_wireframe_pipeline: Option<wgpu::RenderPipeline>,
    geo_shadow_pipeline: wgpu::RenderPipeline,
    geo_object_bind_group_layout: wgpu::BindGroupLayout,
    geo_object_bind_group: wgpu::BindGroup,
    geo_tex_bgl: wgpu::BindGroupLayout,
    geo_sampler: wgpu::Sampler,
    _geo_default_white_tex: wgpu::Texture,
    geo_default_white_view: wgpu::TextureView,
    _geo_default_normal_tex: wgpu::Texture,
    geo_default_normal_view: wgpu::TextureView,
    geo_default_tex_bg: wgpu::BindGroup,
    geo_instance_buffer: wgpu::Buffer,
    geo_instance_capacity: usize,
    geo_meshes: HashMap<u64, CachedGeoGpuMesh>,
    geo_textures: HashMap<u64, CachedGeoTexture>,
    geo_material_bgs: HashMap<GeoMaterialTexKey, (u64, wgpu::BindGroup)>,
    line_opaque_depth_pipeline: wgpu::RenderPipeline,
    line_alpha_depth_pipeline: wgpu::RenderPipeline,
    line_overlay_no_depth_pipeline: wgpu::RenderPipeline,
    line_bind_group_layout: wgpu::BindGroupLayout,
    line_uniform_buffer: wgpu::Buffer,
    line_uniform_capacity: usize,
    line_uniform_stride: u32,
    line_bind_group: wgpu::BindGroup,
    line_batches: HashMap<u64, CachedLineBatch>,
    custom_shader_bgl: wgpu::BindGroupLayout,
    custom_shader_uniform_buffer: wgpu::Buffer,
    custom_shader_uniform_capacity: usize,
    custom_shader_uniform_stride: u32,
    custom_shader_bind_group: wgpu::BindGroup,
    custom_shader_pipelines: HashMap<(u64, u32), Option<wgpu::RenderPipeline>>,
    custom_shader_meshes: HashMap<u64, CachedCustomShaderMesh>,
    particle_pipeline: wgpu::RenderPipeline,
    particle_common_bgl: wgpu::BindGroupLayout,
    particle_tex_bgl: wgpu::BindGroupLayout,
    particle_sampler: wgpu::Sampler,
    particle_uniform_buffer: wgpu::Buffer,
    particle_uniform_capacity: usize,
    particle_uniform_stride: u32,
    particle_common_bind_group: wgpu::BindGroup,
    particle_default_tex_bg: wgpu::BindGroup,
    particle_textures: HashMap<u64, CachedParticleTexture>,
    overlay_pipeline: wgpu::RenderPipeline,
    overlay_main_pass_pipeline: wgpu::RenderPipeline,
    scene_blit_pipeline: wgpu::RenderPipeline,
    overlay_bind_group_layout: wgpu::BindGroupLayout,
    overlay_sampler: wgpu::Sampler,
    scene_overlay_cache: Option<CachedSceneOverlay3D>,
    depth_resolve_bgl: wgpu::BindGroupLayout,
    depth_resolve_pipeline: wgpu::RenderPipeline,
    depth_resolve_bg: Option<(u32, u32, wgpu::BindGroup)>,
    supersample_resolve_bgl: wgpu::BindGroupLayout,
    supersample_resolve_pipeline: wgpu::RenderPipeline,
    supersample_params_buffer: wgpu::Buffer,
    msaa_color_target: Option<(u32, u32, u32, wgpu::Texture, wgpu::TextureView)>,
    msaa_resolve_target: Option<(u32, u32, wgpu::Texture, wgpu::TextureView, wgpu::BindGroup)>,
    depth_target: Option<(u32, u32, u32, wgpu::TextureView)>,
    /// Backing texture of `depth_target` (copy/resolve source for the readable opaque-depth snapshot).
    depth_texture: Option<wgpu::Texture>,
    /// Readable `Depth32Float` snapshot of the opaque pass depth handed to GPU extensions.
    scene_depth_copy: Option<(u32, u32, wgpu::Texture, wgpu::TextureView)>,
    /// Readable `R8Unorm` screen-space terrain water mask (`0.0` = land/sky, `1.0` = water) handed to GPU extensions.
    terrain_water_mask: Option<(u32, u32, wgpu::Texture, wgpu::TextureView)>,
    ext_last_instant: Option<std::time::Instant>,
    /// Signature of the last rendered shadow map; an identical signature skips the shadow pass.
    shadow_cache_sig: Option<u64>,
    offscreen: Option<OffscreenTarget>,
    timestamp_profiler: Option<GpuTimestampProfiler>,
    frame_index: u64,
    last_geometry_rev: u64,
    last_terrain_frame: Option<Arc<RetainedTerrainFrame>>,
    cached_fallback_frames: HashMap<(usize, u32, u32, u64), (u64, Arc<RetainedTerrainFrame>)>,
    is_software_adapter: bool,
}

/// Preferred upper cap for storage buffer bindings requested from adapters (512 MiB).
const PREFERRED_MAX_STORAGE_BUFFER_BINDING_SIZE: u32 = 512 * 1024 * 1024;
/// Preferred upper cap for GPU buffer allocations requested from adapters (512 MiB).
const PREFERRED_MAX_BUFFER_SIZE: u64 = 512 * 1024 * 1024;

/// Returns adapter-supported [`wgpu::Limits`] requesting up to [`MAX_ATLAS_LAYERS`] texture array
/// layers and expanded storage/buffer size limits (up to 512 MiB when supported by the adapter).
pub fn preferred_wgpu_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
    let adapter_limits = adapter.limits();
    let mut limits = wgpu::Limits::default();
    limits.max_texture_array_layers = adapter_limits
        .max_texture_array_layers
        .min(MAX_ATLAS_LAYERS)
        .max(limits.max_texture_array_layers)
        .min(adapter_limits.max_texture_array_layers);
    limits.max_storage_buffer_binding_size = adapter_limits
        .max_storage_buffer_binding_size
        .min(PREFERRED_MAX_STORAGE_BUFFER_BINDING_SIZE)
        .max(limits.max_storage_buffer_binding_size)
        .min(adapter_limits.max_storage_buffer_binding_size);
    limits.max_buffer_size = adapter_limits
        .max_buffer_size
        .min(PREFERRED_MAX_BUFFER_SIZE)
        .max(limits.max_buffer_size)
        .min(adapter_limits.max_buffer_size);
    limits
}

/// Acquires the first compatible [`wgpu::Adapter`] whose `request_device` succeeds,
/// preferring discrete GPUs first and automatically failing over across integrated/software
/// adapters when the primary GPU driver reports device loss or resource exhaustion.
pub fn request_working_adapter_and_device(
    instance: &wgpu::Instance,
    compatible_surface: Option<&wgpu::Surface<'_>>,
    label: &str,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let mut candidates: Vec<wgpu::Adapter> = Vec::new();
    let mut seen: Vec<(u32, u32, wgpu::DeviceType, wgpu::Backend, String)> = Vec::new();
    let mut push_unique = |adapter: wgpu::Adapter| {
        if let Some(surface) = compatible_surface {
            if !adapter.is_surface_supported(surface) {
                return;
            }
        }
        let info = adapter.get_info();
        let key = (
            info.vendor,
            info.device,
            info.device_type,
            info.backend,
            info.name,
        );
        if !seen.contains(&key) {
            seen.push(key);
            candidates.push(adapter);
        }
    };

    if let Some(preferred) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface,
            force_fallback_adapter: false,
        }))
    {
        push_unique(preferred);
    }

    let mut enumerated: Vec<wgpu::Adapter> = instance
        .enumerate_adapters(wgpu::Backends::all())
        .into_iter()
        .collect();
    enumerated.sort_by_key(|a| {
        let info = a.get_info();
        let dev_rank = match info.device_type {
            wgpu::DeviceType::DiscreteGpu => 0u8,
            wgpu::DeviceType::IntegratedGpu => 1,
            wgpu::DeviceType::VirtualGpu => 2,
            wgpu::DeviceType::Cpu => 3,
            wgpu::DeviceType::Other => 4,
        };
        let backend_rank = match info.backend {
            wgpu::Backend::Vulkan => 0u8,
            wgpu::Backend::Metal | wgpu::Backend::Dx12 => 1,
            wgpu::Backend::Gl => 2,
            _ => 3,
        };
        (dev_rank, backend_rank)
    });
    for adapter in enumerated {
        push_unique(adapter);
    }

    if candidates.is_empty() {
        return Err(if compatible_surface.is_some() {
            "no compatible wgpu adapter for window surface".to_string()
        } else {
            "no wgpu adapter available".to_string()
        });
    }

    let mut errors = Vec::new();
    for adapter in candidates {
        let info = adapter.get_info();
        let required_limits = preferred_wgpu_limits(&adapter);
        let avail = adapter.features();
        let optional_both =
            avail & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::POLYGON_MODE_LINE);
        let optional_line = avail & wgpu::Features::POLYGON_MODE_LINE;
        let optional_ts = avail & wgpu::Features::TIMESTAMP_QUERY;
        let mut feature_attempts = Vec::with_capacity(4);
        if !optional_both.is_empty() {
            feature_attempts.push(optional_both);
        }
        if !optional_line.is_empty() && !feature_attempts.contains(&optional_line) {
            feature_attempts.push(optional_line);
        }
        if !optional_ts.is_empty() && !feature_attempts.contains(&optional_ts) {
            feature_attempts.push(optional_ts);
        }
        feature_attempts.push(wgpu::Features::empty());

        let mut last_err = None;
        for req_features in feature_attempts {
            match pollster::block_on(adapter.request_device(
                &wgpu::DeviceDescriptor {
                    label: Some(label),
                    required_features: req_features,
                    required_limits: required_limits.clone(),
                    memory_hints: wgpu::MemoryHints::Performance,
                },
                None,
            )) {
                Ok((device, queue)) => return Ok((adapter, device, queue)),
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        if let Some(e) = last_err {
            errors.push(format!(
                "{} ({:?}/{:?}): {e}",
                info.name, info.backend, info.device_type
            ));
        }
    }

    Err(format!("request_device failed: {}", errors.join("; ")))
}

impl Wgpu3DRenderer {
    /// Returns `true` when `adapter` supports 4x MSAA on both `color_format` and `Depth32Float`.
    pub fn adapter_supports_msaa_4x(
        adapter: &wgpu::Adapter,
        color_format: wgpu::TextureFormat,
    ) -> bool {
        let color_flags = adapter.get_texture_format_features(color_format).flags;
        let depth_flags = adapter
            .get_texture_format_features(wgpu::TextureFormat::Depth32Float)
            .flags;
        color_flags.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4)
            && depth_flags.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4)
    }

    /// Creates a headless `Wgpu3DRenderer` using any available hardware or software Vulkan/GL adapter.
    pub fn new_headless(color_format: wgpu::TextureFormat) -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let (adapter, device, queue) =
            request_working_adapter_and_device(&instance, None, "strata_render_wgpu_device")?;
        let is_software = adapter.get_info().device_type == wgpu::DeviceType::Cpu;
        let msaa4 = Self::adapter_supports_msaa_4x(&adapter, color_format);
        let mut renderer = Self::from_device(Arc::new(device), Arc::new(queue), color_format);
        renderer.is_software_adapter = is_software;
        renderer.supports_msaa_4x = msaa4;
        Ok(renderer)
    }

    /// Creates a headless `Wgpu3DRenderer` configured for `wgpu::TextureFormat::Rgba8Unorm`,
    /// avoiding a direct `wgpu` dependency in downstream crates.
    pub fn new_headless_rgba8() -> Result<Self, String> {
        Self::new_headless(wgpu::TextureFormat::Rgba8Unorm)
    }

    /// Returns `true` when this renderer was initialized on a CPU software rasterizer (WARP / Lavapipe).
    #[inline]
    pub fn is_software_adapter(&self) -> bool {
        self.is_software_adapter
    }

    /// Creates a `Wgpu3DRenderer` bound to an existing `wgpu::Device` & `wgpu::Queue` (e.g., from a window surface).
    pub fn from_device(
        device: Arc<wgpu::Device>,
        queue: Arc<wgpu::Queue>,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_camera_uniforms"),
            size: std::mem::size_of::<GpuCameraUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let initial_instances = 2048usize;
        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_tile_instances"),
            size: (initial_instances * std::mem::size_of::<GpuTileInstance>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let slab = GpuTileSlabAllocator::new(&device, 262_144);
        let atlas_layers = MAX_ATLAS_LAYERS.min(device.limits().max_texture_array_layers.max(1));
        let atlas = GpuImageryAtlas::new(&device, &queue, atlas_layers, color_format);

        let terrain_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("strata_3d_terrain_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let env_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("strata_3d_env_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let cloud_noise_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("strata_3d_cloud_noise_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            ..Default::default()
        });
        let land_mask_view = create_rgba8_2d_view(
            &device,
            &queue,
            "strata_env_land_fallback",
            1,
            1,
            &[255, 255, 255, 255],
        );
        let cloud_map_view = create_cloud_density_r8_view(
            &device,
            &queue,
            "strata_env_cloud_fallback",
            1,
            1,
            &[255, 255, 255, 0],
        );
        let cloud_noise_view = create_cloud_noise_lut_view(&device, &queue);
        let moon_view = create_rgba8_2d_view(
            &device,
            &queue,
            "strata_env_moon_fallback",
            1,
            1,
            &[190, 190, 190, 255],
        );
        let black_face = Arc::new(vec![0u8, 0, 0, 0]);
        let skybox_cube_view = create_rgba8_cube_view(
            &device,
            &queue,
            "strata_env_skybox_fallback",
            1,
            &[
                Arc::clone(&black_face),
                Arc::clone(&black_face),
                Arc::clone(&black_face),
                Arc::clone(&black_face),
                Arc::clone(&black_face),
                black_face,
            ],
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let star_capacity = 64usize;
        let star_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_stars"),
            size: (star_capacity * std::mem::size_of::<GpuStar>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let env_state = GpuEnvironmentState {
            land_mask_id_rev: None,
            cloud_map_id_rev: None,
            moon_tex_id_rev: None,
            skybox_cube_id_rev: None,
            stars_ptr: 0,
            stars_len: 0,
            land_mask_view,
            cloud_map_view,
            cloud_noise_view,
            moon_view,
            skybox_cube_view,
            env_sampler,
            cloud_noise_sampler,
            star_buffer,
            star_capacity,
            star_count: 0,
        };

        // Sky + Moon + Sun + Milky Way pass
        let sky_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_sky_wgsl"),
            source: wgpu::ShaderSource::Wgsl(SKY_WGSL.into()),
        });
        let sky_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("strata_3d_sky_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::Cube,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });
        let sky_bind_group = Self::create_sky_bind_group(
            &device,
            &sky_bind_group_layout,
            &camera_buffer,
            &env_state.moon_view,
            &env_state.env_sampler,
            &env_state.skybox_cube_view,
        );
        let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_sky_pl"),
            bind_group_layouts: &[&sky_bind_group_layout],
            push_constant_ranges: &[],
        });
        let make_sky_pipeline = |label: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&sky_layout),
                vertex: wgpu::VertexState {
                    module: &sky_shader,
                    entry_point: Some("vs_sky"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &sky_shader,
                    entry_point: Some("fs_sky"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let sky_pipeline = make_sky_pipeline(
            "strata_3d_sky_pipeline",
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        let sky_opaque_pipeline = make_sky_pipeline("strata_3d_sky_opaque_pipeline", None);

        // Scientific J2000 starfield pass
        let star_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_stars_wgsl"),
            source: wgpu::ShaderSource::Wgsl(STARS_WGSL.into()),
        });
        let star_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("strata_3d_stars_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            });
        let star_bind_group = Self::create_star_bind_group(
            &device,
            &star_bind_group_layout,
            &camera_buffer,
            &env_state.star_buffer,
        );
        let star_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_stars_pl"),
            bind_group_layouts: &[&star_bind_group_layout],
            push_constant_ranges: &[],
        });
        let star_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("strata_3d_star_pipeline"),
            layout: Some(&star_layout),
            vertex: wgpu::VertexState {
                module: &star_shader,
                entry_point: Some("vs_star"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &star_shader,
                entry_point: Some("fs_star"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        // 3D global cloud shell pipeline + static icosphere
        let cloud_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_cloud_shell_wgsl"),
            source: wgpu::ShaderSource::Wgsl(CLOUD_SHELL_WGSL.into()),
        });
        let cloud_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("strata_3d_cloud_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let cloud_bind_group = Self::create_cloud_bind_group(
            &device,
            &cloud_bind_group_layout,
            "strata_3d_cloud_bg",
            &camera_buffer,
            &env_state.cloud_map_view,
            &env_state.env_sampler,
            &env_state.cloud_noise_view,
            &env_state.cloud_noise_sampler,
        );
        let cloud_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_cloud_pl"),
            bind_group_layouts: &[&cloud_bind_group_layout],
            push_constant_ranges: &[],
        });
        let make_cloud_pipeline = |label: &str, cull_mode: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&cloud_layout),
                vertex: wgpu::VertexState {
                    module: &cloud_shader,
                    entry_point: Some("vs_cloud"),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<RteTileVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 0,
                                shader_location: 0,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 16,
                                shader_location: 1,
                            },
                        ],
                    }],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &cloud_shader,
                    entry_point: Some("fs_cloud"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode,
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let cloud_pipeline =
            make_cloud_pipeline("strata_3d_cloud_pipeline", Some(wgpu::Face::Back));
        let cloud_inside_pipeline =
            make_cloud_pipeline("strata_3d_cloud_inside_pipeline", Some(wgpu::Face::Front));
        let cloud_twosided_pipeline =
            make_cloud_pipeline("strata_3d_cloud_twosided_pipeline", None);
        let (ico_v, ico_i) = build_unit_icosphere(4);
        let cloud_vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_cloud_vb"),
            size: (ico_v.len() * std::mem::size_of::<RteTileVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&cloud_vbuf, 0, bytemuck::cast_slice(&ico_v));
        let cloud_ibuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_cloud_ib"),
            size: (ico_i.len() * 4) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&cloud_ibuf, 0, bytemuck::cast_slice(&ico_i));
        let cloud_index_count = ico_i.len() as u32;

        // Terrain vertex-pulling pipeline
        let terrain_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_terrain_pull_wgsl"),
            source: wgpu::ShaderSource::Wgsl(TERRAIN_PULL_WGSL.into()),
        });
        let terrain_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("strata_3d_terrain_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 5,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 6,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let terrain_bind_group = Self::create_terrain_bind_group(
            &device,
            &terrain_bind_group_layout,
            &camera_buffer,
            &slab.buffer,
            &instance_buffer,
            &atlas.view,
            &terrain_sampler,
            &env_state.land_mask_view,
            &env_state.env_sampler,
        );
        let shadow_ocean_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strata_3d_shadow_ocean_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("strata_3d_shadow_cmp_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_fallback_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_shadow_fallback_1x1"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_fallback_view =
            shadow_fallback_tex.create_view(&wgpu::TextureViewDescriptor::default());
        // Clear 1x1 fallback depth texture to 1.0 once so comparisons always pass when shadows are off.
        {
            let mut init_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_3d_shadow_fallback_init"),
            });
            let _ = init_enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_3d_shadow_fallback_clear"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &shadow_fallback_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            queue.submit(Some(init_enc.finish()));
        }

        let ocean_uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_ocean_uniforms"),
            size: std::mem::size_of::<GpuOceanUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(
            &ocean_uniform_buffer,
            0,
            bytemuck::bytes_of(&GpuOceanUniforms::disabled()),
        );
        let coastal_sdf_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("strata_3d_coastal_sdf_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let coastal_sdf_fallback_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_coastal_sdf_fallback_1x1"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &coastal_sdf_fallback_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[255u8, 255, 128, 128],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let coastal_sdf_fallback_view =
            coastal_sdf_fallback_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let shadow_ocean_bind_group = Self::create_shadow_ocean_bind_group(
            &device,
            &shadow_ocean_bgl,
            &shadow_fallback_view,
            &shadow_sampler,
            &ocean_uniform_buffer,
            &coastal_sdf_fallback_view,
            &coastal_sdf_sampler,
        );

        let terrain_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_terrain_pl"),
            bind_group_layouts: &[&terrain_bind_group_layout, &shadow_ocean_bgl],
            push_constant_ranges: &[],
        });
        let make_terrain_pipeline = |label: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&terrain_layout),
                vertex: wgpu::VertexState {
                    module: &terrain_shader,
                    entry_point: Some("vs_terrain"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &terrain_shader,
                    entry_point: Some(if blend.is_none() {
                        "fs_terrain_opaque"
                    } else {
                        "fs_terrain"
                    }),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: Some(wgpu::Face::Back),
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let terrain_pipeline = make_terrain_pipeline(
            "strata_3d_terrain_pipeline",
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        let terrain_opaque_pipeline =
            make_terrain_pipeline("strata_3d_terrain_opaque_pipeline", None);
        let terrain_water_mask_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_3d_terrain_water_mask_pipeline"),
                layout: Some(&terrain_layout),
                vertex: wgpu::VertexState {
                    module: &terrain_shader,
                    entry_point: Some("vs_terrain"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &terrain_shader,
                    entry_point: Some("fs_terrain_water_mask"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::R8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::RED,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: Some(wgpu::Face::Back),
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });

        let terrain_shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_terrain_shadow_wgsl"),
            source: wgpu::ShaderSource::Wgsl(TERRAIN_SHADOW_WGSL.into()),
        });
        let terrain_shadow_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("strata_3d_terrain_shadow_pl"),
                bind_group_layouts: &[&terrain_bind_group_layout],
                push_constant_ranges: &[],
            });
        let terrain_shadow_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_3d_terrain_shadow_pipeline"),
                layout: Some(&terrain_shadow_layout),
                vertex: wgpu::VertexState {
                    module: &terrain_shadow_shader,
                    entry_point: Some("vs_terrain_shadow"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: None,
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: Some(wgpu::Face::Back),
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState {
                        constant: 2,
                        slope_scale: 2.0,
                        clamp: 0.0,
                    },
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });

        // Dynamic RTC mesh pipeline (buildings, entities, fallback meshes)
        let dynamic_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_dynamic_wgsl"),
            source: wgpu::ShaderSource::Wgsl(DYNAMIC_MESH_WGSL.into()),
        });
        let align = device.limits().min_uniform_buffer_offset_alignment.max(256);
        let dyn_size = std::mem::size_of::<GpuDynamicUniforms>() as u32;
        let dynamic_uniform_stride = dyn_size.div_ceil(align) * align;
        let dynamic_uniform_capacity = 64usize;
        let dynamic_uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_dynamic_uniforms"),
            size: (dynamic_uniform_capacity * dynamic_uniform_stride as usize) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dynamic_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("strata_3d_dynamic_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: true,
                            min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<
                                GpuDynamicUniforms,
                            >(
                            )
                                as u64),
                        },
                        count: None,
                    },
                ],
            });
        let dynamic_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_dynamic_bg"),
            layout: &dynamic_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &dynamic_uniform_buffer,
                        offset: 0,
                        size: std::num::NonZeroU64::new(
                            std::mem::size_of::<GpuDynamicUniforms>() as u64
                        ),
                    }),
                },
            ],
        });
        let dynamic_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_dynamic_pl"),
            bind_group_layouts: &[&dynamic_bind_group_layout],
            push_constant_ranges: &[],
        });
        let dynamic_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("strata_3d_dynamic_pipeline"),
            layout: Some(&dynamic_layout),
            vertex: wgpu::VertexState {
                module: &dynamic_shader,
                entry_point: Some("vs_dynamic"),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<RteTileVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 16,
                            shader_location: 1,
                        },
                    ],
                }],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &dynamic_shader,
                entry_point: Some("fs_dynamic"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                front_face: wgpu::FrontFace::Ccw,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        // Hardware-instanced geodetic 3D object pipeline (storage buffer + double-single RTE + 3x3 cofactor normals)
        let geo_object_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_geo_object_wgsl"),
            source: wgpu::ShaderSource::Wgsl(GEO_OBJECT_WGSL.into()),
        });
        let geo_instance_capacity = 256usize;
        let geo_instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_geo_instances"),
            size: (geo_instance_capacity * std::mem::size_of::<GpuGeoInstance>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let geo_object_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("strata_3d_geo_object_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            });
        let geo_object_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_geo_object_bg"),
            layout: &geo_object_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: geo_instance_buffer.as_entire_binding(),
                },
            ],
        });
        let geo_tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let geo_tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strata_3d_geo_tex_bgl"),
            entries: &[
                geo_tex_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                geo_tex_entry(2),
                geo_tex_entry(3),
                geo_tex_entry(4),
                geo_tex_entry(5),
                geo_tex_entry(6),
                geo_tex_entry(7),
                geo_tex_entry(8),
                geo_tex_entry(9),
                geo_tex_entry(10),
            ],
        });
        let geo_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("strata_3d_geo_albedo_sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let make_1x1_geo_tex = |label: &str, rgba: [u8; 4]| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4),
                    rows_per_image: Some(1),
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            let view = tex.create_view(&Default::default());
            (tex, view)
        };
        let (default_geo_tex, default_geo_view) =
            make_1x1_geo_tex("strata_3d_geo_default_1x1_white", [255, 255, 255, 255]);
        let (default_normal_tex, default_normal_view) =
            make_1x1_geo_tex("strata_3d_geo_default_1x1_normal", [128, 128, 255, 255]);
        let geo_default_tex_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_geo_default_tex_bg"),
            layout: &geo_tex_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&default_geo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&geo_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&default_normal_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&default_geo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&default_geo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&default_geo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&default_geo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&default_normal_view),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(&default_geo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&default_geo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(&default_geo_view),
                },
            ],
        });
        let geo_object_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_geo_object_pl"),
            bind_group_layouts: &[
                &geo_object_bind_group_layout,
                &shadow_ocean_bgl,
                &geo_tex_bgl,
            ],
            push_constant_ranges: &[],
        });
        let make_geo_pipeline = |label: &str,
                                 depth_write_enabled: bool,
                                 blend: Option<wgpu::BlendState>,
                                 cull_mode: Option<wgpu::Face>,
                                 polygon_mode: wgpu::PolygonMode| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&geo_object_layout),
                vertex: wgpu::VertexState {
                    module: &geo_object_shader,
                    entry_point: Some("vs_geo_object"),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<GpuGeoVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 0,
                                shader_location: 0,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 16,
                                shader_location: 1,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 32,
                                shader_location: 2,
                            },
                        ],
                    }],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &geo_object_shader,
                    entry_point: Some("fs_geo_object"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode,
                    front_face: wgpu::FrontFace::Ccw,
                    polygon_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let geo_object_pipeline = make_geo_pipeline(
            "strata_3d_geo_object_pipeline",
            true,
            None,
            None,
            wgpu::PolygonMode::Fill,
        );
        let geo_object_cull_pipeline = make_geo_pipeline(
            "strata_3d_geo_object_cull_pipeline",
            true,
            None,
            Some(wgpu::Face::Back),
            wgpu::PolygonMode::Fill,
        );
        let geo_object_transparent_pipeline = make_geo_pipeline(
            "strata_3d_geo_object_transparent_pipeline",
            false,
            Some(wgpu::BlendState::ALPHA_BLENDING),
            None,
            wgpu::PolygonMode::Fill,
        );
        let geo_object_transparent_cull_pipeline = make_geo_pipeline(
            "strata_3d_geo_object_transparent_cull_pipeline",
            false,
            Some(wgpu::BlendState::ALPHA_BLENDING),
            Some(wgpu::Face::Back),
            wgpu::PolygonMode::Fill,
        );
        let supports_wireframe = device
            .features()
            .contains(wgpu::Features::POLYGON_MODE_LINE);
        let geo_object_wireframe_pipeline = supports_wireframe.then(|| {
            make_geo_pipeline(
                "strata_3d_geo_object_wireframe_pipeline",
                true,
                None,
                None,
                wgpu::PolygonMode::Line,
            )
        });
        let geo_object_cull_wireframe_pipeline = supports_wireframe.then(|| {
            make_geo_pipeline(
                "strata_3d_geo_object_cull_wireframe_pipeline",
                true,
                None,
                Some(wgpu::Face::Back),
                wgpu::PolygonMode::Line,
            )
        });
        let geo_object_transparent_wireframe_pipeline = supports_wireframe.then(|| {
            make_geo_pipeline(
                "strata_3d_geo_object_transparent_wireframe_pipeline",
                false,
                Some(wgpu::BlendState::ALPHA_BLENDING),
                None,
                wgpu::PolygonMode::Line,
            )
        });
        let geo_object_transparent_cull_wireframe_pipeline = supports_wireframe.then(|| {
            make_geo_pipeline(
                "strata_3d_geo_object_transparent_cull_wireframe_pipeline",
                false,
                Some(wgpu::BlendState::ALPHA_BLENDING),
                Some(wgpu::Face::Back),
                wgpu::PolygonMode::Line,
            )
        });
        let geo_shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_geo_shadow_wgsl"),
            source: wgpu::ShaderSource::Wgsl(GEO_SHADOW_WGSL.into()),
        });
        let geo_shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_geo_shadow_pl"),
            bind_group_layouts: &[&geo_object_bind_group_layout],
            push_constant_ranges: &[],
        });
        let geo_shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("strata_3d_geo_shadow_pipeline"),
            layout: Some(&geo_shadow_layout),
            vertex: wgpu::VertexState {
                module: &geo_shadow_shader,
                entry_point: Some("vs_geo_shadow"),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GpuGeoVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 16,
                            shader_location: 1,
                        },
                    ],
                }],
                compilation_options: Default::default(),
            },
            fragment: None,
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                front_face: wgpu::FrontFace::Ccw,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                },
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        // GPU-instanced 2D camera-local toroidal particle volume pipeline (rain, snow, custom 2D sprites)
        let particle_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_particle_volume_wgsl"),
            source: wgpu::ShaderSource::Wgsl(PARTICLE_VOLUME_WGSL.into()),
        });
        let ubo_align = device.limits().min_uniform_buffer_offset_alignment.max(256);
        let particle_u_size = std::mem::size_of::<GpuParticleLayerUniforms>() as u32;
        let particle_uniform_stride = particle_u_size.div_ceil(ubo_align) * ubo_align;
        let particle_uniform_capacity = 16usize;
        let particle_uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_particle_uniforms"),
            size: (particle_uniform_capacity as u64) * (particle_uniform_stride as u64),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let particle_common_bgl =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("strata_3d_particle_common_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: true,
                            min_binding_size: std::num::NonZeroU64::new(particle_u_size as u64),
                        },
                        count: None,
                    },
                ],
            });
        let particle_common_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_particle_common_bg"),
            layout: &particle_common_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &particle_uniform_buffer,
                        offset: 0,
                        size: std::num::NonZeroU64::new(particle_u_size as u64),
                    }),
                },
            ],
        });
        let particle_tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strata_3d_particle_tex_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let particle_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("strata_3d_particle_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let default_p_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_particle_default_1x1"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &default_p_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[255u8, 255, 255, 255],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let default_p_view = default_p_tex.create_view(&Default::default());
        let particle_default_tex_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_particle_default_tex_bg"),
            layout: &particle_tex_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&default_p_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&particle_sampler),
                },
            ],
        });
        let particle_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_particle_pl"),
            bind_group_layouts: &[&particle_common_bgl, &particle_tex_bgl],
            push_constant_ranges: &[],
        });
        let particle_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("strata_3d_particle_pipeline"),
            layout: Some(&particle_layout),
            vertex: wgpu::VertexState {
                module: &particle_shader,
                entry_point: Some("vs_particle"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &particle_shader,
                entry_point: Some("fs_particle"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                front_face: wgpu::FrontFace::Ccw,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        // 2D overlay composite pipeline
        let overlay_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_overlay_wgsl"),
            source: wgpu::ShaderSource::Wgsl(OVERLAY_COMPOSITE_WGSL.into()),
        });
        let overlay_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("strata_2d_overlay_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let overlay_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("strata_2d_overlay_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let overlay_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_2d_overlay_pl"),
            bind_group_layouts: &[&overlay_bind_group_layout],
            push_constant_ranges: &[],
        });
        let overlay_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("strata_2d_overlay_pipeline"),
            layout: Some(&overlay_layout),
            vertex: wgpu::VertexState {
                module: &overlay_shader,
                entry_point: Some("vs_overlay"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &overlay_shader,
                entry_point: Some("fs_overlay"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let overlay_main_pass_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_2d_overlay_main_pass_pipeline"),
                layout: Some(&overlay_layout),
                vertex: wgpu::VertexState {
                    module: &overlay_shader,
                    entry_point: Some("vs_overlay"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &overlay_shader,
                    entry_point: Some("fs_overlay"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::Always,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        let scene_blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("strata_cached_3d_scene_blit_pipeline"),
            layout: Some(&overlay_layout),
            vertex: wgpu::VertexState {
                module: &overlay_shader,
                entry_point: Some("vs_overlay"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &overlay_shader,
                entry_point: Some("fs_overlay"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        // Retained LineList pipeline (opaque depth-tested, alpha depth-tested, and overlay no-depth)
        let line_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_retained_line_wgsl"),
            source: wgpu::ShaderSource::Wgsl(RETAINED_LINE_WGSL.into()),
        });
        let line_u_size = std::mem::size_of::<GpuLineUniforms>() as u32;
        let line_uniform_stride = line_u_size.div_ceil(ubo_align) * ubo_align;
        let line_uniform_capacity = 64usize;
        let line_uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_line_uniforms"),
            size: (line_uniform_capacity * line_uniform_stride as usize) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let line_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("strata_3d_line_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: true,
                            min_binding_size: std::num::NonZeroU64::new(line_u_size as u64),
                        },
                        count: None,
                    },
                ],
            });
        let line_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_line_bg"),
            layout: &line_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &line_uniform_buffer,
                        offset: 0,
                        size: std::num::NonZeroU64::new(line_u_size as u64),
                    }),
                },
            ],
        });
        let (line_opaque_depth_pipeline, line_alpha_depth_pipeline, line_overlay_no_depth_pipeline) =
            Self::build_line_pipelines(
                &device,
                &line_shader,
                &line_bind_group_layout,
                color_format,
                1,
            );

        // Custom Material3D::Shader uniform buffer & bind group layout
        let custom_u_size = std::mem::size_of::<GpuCustomShaderUniforms>() as u32;
        let custom_shader_uniform_stride = custom_u_size.div_ceil(ubo_align) * ubo_align;
        let custom_shader_uniform_capacity = 32usize;
        let custom_shader_uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_custom_shader_uniforms"),
            size: (custom_shader_uniform_capacity * custom_shader_uniform_stride as usize) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let custom_shader_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strata_3d_custom_shader_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: std::num::NonZeroU64::new(custom_u_size as u64),
                },
                count: None,
            }],
        });
        let custom_shader_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_custom_shader_bg"),
            layout: &custom_shader_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &custom_shader_uniform_buffer,
                    offset: 0,
                    size: std::num::NonZeroU64::new(custom_u_size as u64),
                }),
            }],
        });

        // MSAA depth-to-single-sample depth resolve pipeline (for scene_depth_copy when sample_count == 4)
        let depth_resolve_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_msaa_depth_resolve_wgsl"),
            source: wgpu::ShaderSource::Wgsl(MSAA_DEPTH_RESOLVE_WGSL.into()),
        });
        let depth_resolve_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strata_3d_msaa_depth_resolve_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: true,
                },
                count: None,
            }],
        });
        let depth_resolve_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_msaa_depth_resolve_pl"),
            bind_group_layouts: &[&depth_resolve_bgl],
            push_constant_ranges: &[],
        });
        let depth_resolve_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_3d_msaa_depth_resolve_pipeline"),
                layout: Some(&depth_resolve_layout),
                vertex: wgpu::VertexState {
                    module: &depth_resolve_shader,
                    entry_point: Some("vs_resolve_depth"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &depth_resolve_shader,
                    entry_point: Some("fs_resolve_depth"),
                    targets: &[],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Always,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });

        // Supersample box-filter resolve + transparent straight-alpha unpremultiply pipeline
        let supersample_resolve_shader =
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("strata_3d_supersample_resolve_wgsl"),
                source: wgpu::ShaderSource::Wgsl(SUPERSAMPLE_RESOLVE_WGSL.into()),
            });
        let supersample_resolve_bgl =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("strata_3d_supersample_resolve_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<
                                GpuSupersampleResolveParams,
                            >(
                            )
                                as u64),
                        },
                        count: None,
                    },
                ],
            });
        let supersample_resolve_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("strata_3d_supersample_resolve_pl"),
                bind_group_layouts: &[&supersample_resolve_bgl],
                push_constant_ranges: &[],
            });
        let supersample_resolve_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_3d_supersample_resolve_pipeline"),
                layout: Some(&supersample_resolve_layout),
                vertex: wgpu::VertexState {
                    module: &supersample_resolve_shader,
                    entry_point: Some("vs_supersample_resolve"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &supersample_resolve_shader,
                    entry_point: Some("fs_supersample_resolve"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        let supersample_params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_supersample_params"),
            size: std::mem::size_of::<GpuSupersampleResolveParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let timestamp_profiler = if device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            Some(GpuTimestampProfiler::new(&device, &queue))
        } else {
            None
        };

        let (_device_liveness, device_key) = crate::gpu_ext::GpuDeviceKey::alloc();

        Self {
            _device_liveness,
            device_key,
            device,
            queue,
            color_format,
            sample_count: 1,
            supports_msaa_4x: true,
            camera_buffer,
            sky_pipeline,
            sky_opaque_pipeline,
            sky_bind_group_layout,
            sky_bind_group,
            star_pipeline,
            star_bind_group_layout,
            star_bind_group,
            cloud_pipeline,
            cloud_inside_pipeline,
            cloud_twosided_pipeline,
            cloud_bind_group_layout,
            cloud_bind_group,
            cloud_vbuf,
            cloud_ibuf,
            cloud_index_count,
            env_state,
            terrain_pipeline,
            terrain_opaque_pipeline,
            terrain_water_mask_pipeline,
            terrain_shadow_pipeline,
            terrain_bind_group_layout,
            terrain_bind_group,
            terrain_sampler,
            shadow_ocean_bgl,
            shadow_ocean_bind_group,
            shadow_sampler,
            _shadow_fallback_tex: shadow_fallback_tex,
            shadow_fallback_view,
            shadow_target: None,
            ocean_uniform_buffer,
            coastal_sdf_sampler,
            _coastal_sdf_fallback_tex: coastal_sdf_fallback_tex,
            coastal_sdf_fallback_view,
            coastal_sdf_cached: None,
            instance_buffer,
            instance_capacity: initial_instances,
            last_uploaded_terrain_sig: 0,
            scratch_tagged_instances: Vec::new(),
            scratch_instances_gpu: Vec::new(),
            slab,
            atlas,
            topologies: HashMap::new(),
            dynamic_pipeline,
            dynamic_bind_group_layout,
            dynamic_uniform_buffer,
            dynamic_uniform_capacity,
            dynamic_uniform_stride,
            dynamic_bind_group,
            dynamic_meshes: HashMap::new(),
            geo_object_pipeline,
            geo_object_cull_pipeline,
            geo_object_transparent_pipeline,
            geo_object_transparent_cull_pipeline,
            geo_object_wireframe_pipeline,
            geo_object_cull_wireframe_pipeline,
            geo_object_transparent_wireframe_pipeline,
            geo_object_transparent_cull_wireframe_pipeline,
            geo_shadow_pipeline,
            geo_object_bind_group_layout,
            geo_object_bind_group,
            geo_tex_bgl,
            geo_sampler,
            _geo_default_white_tex: default_geo_tex,
            geo_default_white_view: default_geo_view,
            _geo_default_normal_tex: default_normal_tex,
            geo_default_normal_view: default_normal_view,
            geo_default_tex_bg,
            geo_instance_buffer,
            geo_instance_capacity,
            geo_meshes: HashMap::new(),
            geo_textures: HashMap::new(),
            geo_material_bgs: HashMap::new(),
            line_opaque_depth_pipeline,
            line_alpha_depth_pipeline,
            line_overlay_no_depth_pipeline,
            line_bind_group_layout,
            line_uniform_buffer,
            line_uniform_capacity,
            line_uniform_stride,
            line_bind_group,
            line_batches: HashMap::new(),
            custom_shader_bgl,
            custom_shader_uniform_buffer,
            custom_shader_uniform_capacity,
            custom_shader_uniform_stride,
            custom_shader_bind_group,
            custom_shader_pipelines: HashMap::new(),
            custom_shader_meshes: HashMap::new(),
            particle_pipeline,
            particle_common_bgl,
            particle_tex_bgl,
            particle_sampler,
            particle_uniform_buffer,
            particle_uniform_capacity,
            particle_uniform_stride,
            particle_common_bind_group,
            particle_default_tex_bg,
            particle_textures: HashMap::new(),
            overlay_pipeline,
            overlay_main_pass_pipeline,
            scene_blit_pipeline,
            overlay_bind_group_layout,
            overlay_sampler,
            scene_overlay_cache: None,
            depth_resolve_bgl,
            depth_resolve_pipeline,
            depth_resolve_bg: None,
            supersample_resolve_bgl,
            supersample_resolve_pipeline,
            supersample_params_buffer,
            msaa_color_target: None,
            msaa_resolve_target: None,
            depth_target: None,
            depth_texture: None,
            scene_depth_copy: None,
            terrain_water_mask: None,
            ext_last_instant: None,
            shadow_cache_sig: None,
            offscreen: None,
            timestamp_profiler,
            frame_index: 0,
            last_geometry_rev: 0,
            last_terrain_frame: None,
            cached_fallback_frames: HashMap::new(),
            is_software_adapter: false,
        }
    }

    fn build_line_pipelines(
        device: &wgpu::Device,
        line_shader: &wgpu::ShaderModule,
        line_bind_group_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
        sample_count: u32,
    ) -> (
        wgpu::RenderPipeline,
        wgpu::RenderPipeline,
        wgpu::RenderPipeline,
    ) {
        let line_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_line_pl"),
            bind_group_layouts: &[line_bind_group_layout],
            push_constant_ranges: &[],
        });
        let msaa = wgpu::MultisampleState {
            count: sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        };
        let make = |label: &str,
                    blend: Option<wgpu::BlendState>,
                    depth_write_enabled: bool,
                    depth_compare: wgpu::CompareFunction| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&line_layout),
                vertex: wgpu::VertexState {
                    module: line_shader,
                    entry_point: Some("vs_line"),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<RetainedLineVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x3,
                                offset: 0,
                                shader_location: 0,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 12,
                                shader_location: 1,
                            },
                        ],
                    }],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: line_shader,
                    entry_point: Some("fs_line"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::LineList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled,
                    depth_compare,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: msaa,
                multiview: None,
                cache: None,
            })
        };
        (
            make(
                "strata_3d_line_opaque_depth_pipeline",
                None,
                true,
                wgpu::CompareFunction::LessEqual,
            ),
            make(
                "strata_3d_line_alpha_depth_pipeline",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                false,
                wgpu::CompareFunction::LessEqual,
            ),
            make(
                "strata_3d_line_overlay_no_depth_pipeline",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                false,
                wgpu::CompareFunction::Always,
            ),
        )
    }

    /// Configures hardware MSAA (`1` = disabled, `4` = 4x MSAA) for both swapchain and
    /// `render_offscreen` passes. Gracefully falls back to `1` when the adapter does not
    /// advertise 4x MSAA support on the active color/depth formats.
    ///
    /// Returns the effective active sample count (`1` or `4`).
    pub fn set_sample_count(&mut self, samples: u32) -> u32 {
        let desired = if samples >= 4 && self.supports_msaa_4x {
            4
        } else {
            1
        };
        if desired == self.sample_count {
            return self.sample_count;
        }
        self.sample_count = desired;
        self.depth_target = None;
        self.depth_texture = None;
        self.depth_resolve_bg = None;
        self.msaa_color_target = None;
        self.msaa_resolve_target = None;
        self.rebuild_main_pass_pipelines();
        self.sample_count
    }

    /// Returns the active MSAA sample count (`1` or `4`).
    #[inline]
    pub fn sample_count(&self) -> u32 {
        self.sample_count
    }

    /// Updates adapter 4x MSAA capability flag (used by window surface presenters that inspect
    /// the adapter prior to calling [`Self::from_device`]).
    pub fn set_supports_msaa_4x(&mut self, supported: bool) {
        self.supports_msaa_4x = supported;
        if !supported && self.sample_count > 1 {
            self.set_sample_count(1);
        }
    }

    fn rebuild_main_pass_pipelines(&mut self) {
        let device = &self.device;
        let color_format = self.color_format;
        let msaa = wgpu::MultisampleState {
            count: self.sample_count,
            mask: !0,
            alpha_to_coverage_enabled: false,
        };

        let sky_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_sky_wgsl"),
            source: wgpu::ShaderSource::Wgsl(SKY_WGSL.into()),
        });
        let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_sky_pl"),
            bind_group_layouts: &[&self.sky_bind_group_layout],
            push_constant_ranges: &[],
        });
        let make_sky = |label: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&sky_layout),
                vertex: wgpu::VertexState {
                    module: &sky_shader,
                    entry_point: Some("vs_sky"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &sky_shader,
                    entry_point: Some("fs_sky"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: msaa,
                multiview: None,
                cache: None,
            })
        };
        self.sky_pipeline = make_sky(
            "strata_3d_sky_pipeline",
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        self.sky_opaque_pipeline = make_sky("strata_3d_sky_opaque_pipeline", None);

        let star_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_stars_wgsl"),
            source: wgpu::ShaderSource::Wgsl(STARS_WGSL.into()),
        });
        let star_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_stars_pl"),
            bind_group_layouts: &[&self.star_bind_group_layout],
            push_constant_ranges: &[],
        });
        self.star_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("strata_3d_star_pipeline"),
            layout: Some(&star_layout),
            vertex: wgpu::VertexState {
                module: &star_shader,
                entry_point: Some("vs_star"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &star_shader,
                entry_point: Some("fs_star"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: msaa,
            multiview: None,
            cache: None,
        });

        let cloud_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_cloud_shell_wgsl"),
            source: wgpu::ShaderSource::Wgsl(CLOUD_SHELL_WGSL.into()),
        });
        let cloud_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_cloud_pl"),
            bind_group_layouts: &[&self.cloud_bind_group_layout],
            push_constant_ranges: &[],
        });
        let make_cloud = |label: &str, cull_mode: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&cloud_layout),
                vertex: wgpu::VertexState {
                    module: &cloud_shader,
                    entry_point: Some("vs_cloud"),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<RteTileVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 0,
                                shader_location: 0,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 16,
                                shader_location: 1,
                            },
                        ],
                    }],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &cloud_shader,
                    entry_point: Some("fs_cloud"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode,
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: msaa,
                multiview: None,
                cache: None,
            })
        };
        self.cloud_pipeline = make_cloud("strata_3d_cloud_pipeline", Some(wgpu::Face::Back));
        self.cloud_inside_pipeline =
            make_cloud("strata_3d_cloud_inside_pipeline", Some(wgpu::Face::Front));
        self.cloud_twosided_pipeline = make_cloud("strata_3d_cloud_twosided_pipeline", None);

        let terrain_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_terrain_pull_wgsl"),
            source: wgpu::ShaderSource::Wgsl(TERRAIN_PULL_WGSL.into()),
        });
        let terrain_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_terrain_pl"),
            bind_group_layouts: &[&self.terrain_bind_group_layout, &self.shadow_ocean_bgl],
            push_constant_ranges: &[],
        });
        let make_terrain = |label: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&terrain_layout),
                vertex: wgpu::VertexState {
                    module: &terrain_shader,
                    entry_point: Some("vs_terrain"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &terrain_shader,
                    entry_point: Some(if blend.is_none() {
                        "fs_terrain_opaque"
                    } else {
                        "fs_terrain"
                    }),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: Some(wgpu::Face::Back),
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: msaa,
                multiview: None,
                cache: None,
            })
        };
        self.terrain_pipeline = make_terrain(
            "strata_3d_terrain_pipeline",
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        self.terrain_opaque_pipeline = make_terrain("strata_3d_terrain_opaque_pipeline", None);

        let dynamic_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_dynamic_wgsl"),
            source: wgpu::ShaderSource::Wgsl(DYNAMIC_MESH_WGSL.into()),
        });
        let dynamic_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_dynamic_pl"),
            bind_group_layouts: &[&self.dynamic_bind_group_layout],
            push_constant_ranges: &[],
        });
        self.dynamic_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("strata_3d_dynamic_pipeline"),
            layout: Some(&dynamic_layout),
            vertex: wgpu::VertexState {
                module: &dynamic_shader,
                entry_point: Some("vs_dynamic"),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<RteTileVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 16,
                            shader_location: 1,
                        },
                    ],
                }],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &dynamic_shader,
                entry_point: Some("fs_dynamic"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                front_face: wgpu::FrontFace::Ccw,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: msaa,
            multiview: None,
            cache: None,
        });

        let geo_object_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_geo_object_wgsl"),
            source: wgpu::ShaderSource::Wgsl(GEO_OBJECT_WGSL.into()),
        });
        let geo_object_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_geo_object_pl"),
            bind_group_layouts: &[
                &self.geo_object_bind_group_layout,
                &self.shadow_ocean_bgl,
                &self.geo_tex_bgl,
            ],
            push_constant_ranges: &[],
        });
        let make_geo = |label: &str,
                        depth_write_enabled: bool,
                        blend: Option<wgpu::BlendState>,
                        cull_mode: Option<wgpu::Face>,
                        polygon_mode: wgpu::PolygonMode| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&geo_object_layout),
                vertex: wgpu::VertexState {
                    module: &geo_object_shader,
                    entry_point: Some("vs_geo_object"),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<GpuGeoVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 0,
                                shader_location: 0,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 16,
                                shader_location: 1,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: 32,
                                shader_location: 2,
                            },
                        ],
                    }],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &geo_object_shader,
                    entry_point: Some("fs_geo_object"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode,
                    front_face: wgpu::FrontFace::Ccw,
                    polygon_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: msaa,
                multiview: None,
                cache: None,
            })
        };
        self.geo_object_pipeline = make_geo(
            "strata_3d_geo_object_pipeline",
            true,
            None,
            None,
            wgpu::PolygonMode::Fill,
        );
        self.geo_object_cull_pipeline = make_geo(
            "strata_3d_geo_object_cull_pipeline",
            true,
            None,
            Some(wgpu::Face::Back),
            wgpu::PolygonMode::Fill,
        );
        self.geo_object_transparent_pipeline = make_geo(
            "strata_3d_geo_object_transparent_pipeline",
            false,
            Some(wgpu::BlendState::ALPHA_BLENDING),
            None,
            wgpu::PolygonMode::Fill,
        );
        self.geo_object_transparent_cull_pipeline = make_geo(
            "strata_3d_geo_object_transparent_cull_pipeline",
            false,
            Some(wgpu::BlendState::ALPHA_BLENDING),
            Some(wgpu::Face::Back),
            wgpu::PolygonMode::Fill,
        );
        let supports_wireframe = device
            .features()
            .contains(wgpu::Features::POLYGON_MODE_LINE);
        self.geo_object_wireframe_pipeline = supports_wireframe.then(|| {
            make_geo(
                "strata_3d_geo_object_wireframe_pipeline",
                true,
                None,
                None,
                wgpu::PolygonMode::Line,
            )
        });
        self.geo_object_cull_wireframe_pipeline = supports_wireframe.then(|| {
            make_geo(
                "strata_3d_geo_object_cull_wireframe_pipeline",
                true,
                None,
                Some(wgpu::Face::Back),
                wgpu::PolygonMode::Line,
            )
        });
        self.geo_object_transparent_wireframe_pipeline = supports_wireframe.then(|| {
            make_geo(
                "strata_3d_geo_object_transparent_wireframe_pipeline",
                false,
                Some(wgpu::BlendState::ALPHA_BLENDING),
                None,
                wgpu::PolygonMode::Line,
            )
        });
        self.geo_object_transparent_cull_wireframe_pipeline = supports_wireframe.then(|| {
            make_geo(
                "strata_3d_geo_object_transparent_cull_wireframe_pipeline",
                false,
                Some(wgpu::BlendState::ALPHA_BLENDING),
                Some(wgpu::Face::Back),
                wgpu::PolygonMode::Line,
            )
        });

        let line_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_retained_line_wgsl"),
            source: wgpu::ShaderSource::Wgsl(RETAINED_LINE_WGSL.into()),
        });
        let (l_opaque, l_alpha, l_overlay) = Self::build_line_pipelines(
            device,
            &line_shader,
            &self.line_bind_group_layout,
            color_format,
            self.sample_count,
        );
        self.line_opaque_depth_pipeline = l_opaque;
        self.line_alpha_depth_pipeline = l_alpha;
        self.line_overlay_no_depth_pipeline = l_overlay;

        let particle_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_3d_particle_volume_wgsl"),
            source: wgpu::ShaderSource::Wgsl(PARTICLE_VOLUME_WGSL.into()),
        });
        let particle_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_3d_particle_pl"),
            bind_group_layouts: &[&self.particle_common_bgl, &self.particle_tex_bgl],
            push_constant_ranges: &[],
        });
        self.particle_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("strata_3d_particle_pipeline"),
            layout: Some(&particle_layout),
            vertex: wgpu::VertexState {
                module: &particle_shader,
                entry_point: Some("vs_particle"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &particle_shader,
                entry_point: Some("fs_particle"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                front_face: wgpu::FrontFace::Ccw,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: msaa,
            multiview: None,
            cache: None,
        });

        let overlay_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strata_2d_overlay_wgsl"),
            source: wgpu::ShaderSource::Wgsl(OVERLAY_COMPOSITE_WGSL.into()),
        });
        let overlay_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strata_2d_overlay_pl"),
            bind_group_layouts: &[&self.overlay_bind_group_layout],
            push_constant_ranges: &[],
        });
        self.overlay_main_pass_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_2d_overlay_main_pass_pipeline"),
                layout: Some(&overlay_layout),
                vertex: wgpu::VertexState {
                    module: &overlay_shader,
                    entry_point: Some("vs_overlay"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &overlay_shader,
                    entry_point: Some("fs_overlay"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::Always,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: msaa,
                multiview: None,
                cache: None,
            });
    }

    pub fn device(&self) -> &Arc<wgpu::Device> {
        &self.device
    }

    /// Returns the non-owning identity and liveness key for this renderer's [`wgpu::Device`].
    pub fn device_key(&self) -> crate::gpu_ext::GpuDeviceKey {
        self.device_key.clone()
    }

    pub fn queue(&self) -> &Arc<wgpu::Queue> {
        &self.queue
    }

    pub fn color_format(&self) -> wgpu::TextureFormat {
        self.color_format
    }

    /// Number of currently cached GPU geodetic object mesh buffers.
    pub fn cached_geo_mesh_count(&self) -> usize {
        self.geo_meshes.len()
    }

    /// Number of currently cached GPU geodetic object albedo textures.
    pub fn cached_geo_texture_count(&self) -> usize {
        self.geo_textures.len()
    }

    /// Polls any completed asynchronous GPU timestamp query readbacks without stalling.
    pub fn poll_gpu_timestamps(&mut self) {
        if let Some(ref mut profiler) = self.timestamp_profiler {
            profiler.poll_ready(&self.device);
        }
    }

    /// Returns the most recently resolved hardware GPU pass timings (or `supported: false`
    /// when `wgpu::Features::TIMESTAMP_QUERY` is unavailable on the active adapter).
    pub fn last_gpu_pass_timings(&self) -> GpuPassTimings {
        self.timestamp_profiler
            .as_ref()
            .map(|p| p.last_timings)
            .unwrap_or_default()
    }

    /// Total GPU buffer, texture atlas, and render-target memory allocated by this 3D renderer.
    pub fn gpu_memory_bytes(&self) -> u64 {
        let mut bytes = self.camera_buffer.size()
            + self.instance_buffer.size()
            + self.ocean_uniform_buffer.size()
            + self.dynamic_uniform_buffer.size()
            + self.geo_instance_buffer.size()
            + self.particle_uniform_buffer.size()
            + self.env_state.star_buffer.size()
            + self.cloud_vbuf.size()
            + self.cloud_ibuf.size()
            + self.slab.buffer.size()
            + (ATLAS_TILE_SIZE as u64)
                * (ATLAS_TILE_SIZE as u64)
                * 4
                * (self.atlas.layer_owner.len() as u64);

        for topo in self.topologies.values() {
            bytes += topo.buffer.size();
        }
        for dm in self.dynamic_meshes.values() {
            bytes += dm.vbuf.size() + dm.ibuf.size();
        }
        for gm in self.geo_meshes.values() {
            bytes += gm.vbuf.size() + gm.ibuf.size();
        }
        for gt in self.geo_textures.values() {
            bytes += (gt.width as u64) * (gt.height as u64) * 4;
        }
        for pt in self.particle_textures.values() {
            bytes += (pt.width as u64) * (pt.height as u64) * 4;
        }
        if let Some((sz, _, _)) = self.shadow_target {
            bytes += (sz as u64) * (sz as u64) * 4;
        }
        if let Some((_, _, w, h, _, _)) = self.coastal_sdf_cached {
            bytes += (w as u64) * (h as u64) * 4;
        }
        if let Some((w, h, sc, _)) = self.depth_target {
            bytes += (w as u64) * (h as u64) * 4 * (sc.max(1) as u64);
        }
        if let Some((w, h, sc, _, _)) = self.msaa_color_target {
            bytes += (w as u64) * (h as u64) * 4 * (sc.max(1) as u64);
        }
        if let Some(ref off) = self.offscreen {
            bytes += (off.width as u64) * (off.height as u64) * 4
                + (off.padded_bytes_per_row as u64) * (off.height as u64);
        }
        bytes
    }

    fn ensure_geo_texture(
        &mut self,
        tex: &crate::scene3d::RetainedTileTexture,
        seq: u64,
    ) -> Option<(u64, bool)> {
        if tex.width == 0
            || tex.height == 0
            || tex.rgba8.len() < (tex.width as usize) * (tex.height as usize) * 4
        {
            return None;
        }
        let need_upload = match self.geo_textures.get_mut(&tex.id) {
            Some(existing) => {
                existing.last_used_seq = seq;
                if existing.revision == tex.revision
                    && existing.width == tex.width
                    && existing.height == tex.height
                {
                    return Some((tex.id, existing.has_alpha));
                }
                true
            }
            None => true,
        };
        if need_upload {
            let byte_len = (tex.width as usize) * (tex.height as usize) * 4;
            let bytes = &tex.rgba8[..byte_len];
            let has_alpha = bytes.chunks_exact(4).any(|px| px[3] < 255);
            let gpu_tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_3d_geo_pbr_tex"),
                size: wgpu::Extent3d {
                    width: tex.width,
                    height: tex.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &gpu_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(tex.width * 4),
                    rows_per_image: Some(tex.height),
                },
                wgpu::Extent3d {
                    width: tex.width,
                    height: tex.height,
                    depth_or_array_layers: 1,
                },
            );
            let view = gpu_tex.create_view(&Default::default());
            self.geo_textures.insert(
                tex.id,
                CachedGeoTexture {
                    revision: tex.revision,
                    width: tex.width,
                    height: tex.height,
                    has_alpha,
                    _texture: gpu_tex,
                    view,
                    last_used_seq: seq,
                },
            );
            // Invalidate any composite material bind groups referencing the updated texture ID.
            let updated_id = Some(tex.id);
            self.geo_material_bgs.retain(|k, _| !k.contains(&updated_id));
            return Some((tex.id, has_alpha));
        }
        None
    }

    fn ensure_geo_material_bg(&mut self, key: GeoMaterialTexKey, seq: u64) {
        if key == [None; 10] {
            return;
        }
        if let Some((last_seq, _)) = self.geo_material_bgs.get_mut(&key) {
            *last_seq = seq;
            return;
        }
        let view_or = |slot: Option<u64>, fallback: &'static ()| {
            let _ = fallback;
            slot.and_then(|id| self.geo_textures.get(&id))
                .map(|t| &t.view)
        };
        let albedo_view = view_or(key[0], &()).unwrap_or(&self.geo_default_white_view);
        let normal_view = view_or(key[1], &()).unwrap_or(&self.geo_default_normal_view);
        let mr_view = view_or(key[2], &()).unwrap_or(&self.geo_default_white_view);
        let ao_view = view_or(key[3], &()).unwrap_or(&self.geo_default_white_view);
        let emissive_view = view_or(key[4], &()).unwrap_or(&self.geo_default_white_view);
        let clearcoat_view = view_or(key[5], &()).unwrap_or(&self.geo_default_white_view);
        let anisotropy_view = view_or(key[6], &()).unwrap_or(&self.geo_default_normal_view);
        let sheen_view = view_or(key[7], &()).unwrap_or(&self.geo_default_white_view);
        let transmission_view = view_or(key[8], &()).unwrap_or(&self.geo_default_white_view);
        let height_view = view_or(key[9], &()).unwrap_or(&self.geo_default_white_view);
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_geo_material_bg"),
            layout: &self.geo_tex_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(albedo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.geo_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(normal_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(mr_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(ao_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(emissive_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(clearcoat_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(anisotropy_view),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(sheen_view),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(transmission_view),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(height_view),
                },
            ],
        });
        self.geo_material_bgs.insert(key, (seq, bg));
    }

    #[inline]
    fn geo_material_bg(&self, key: &GeoMaterialTexKey) -> &wgpu::BindGroup {
        if *key == [None; 10] {
            return &self.geo_default_tex_bg;
        }
        self.geo_material_bgs
            .get(key)
            .map(|(_, bg)| bg)
            .unwrap_or(&self.geo_default_tex_bg)
    }

    #[inline]
    fn select_geo_pipeline(
        &self,
        transparent: bool,
        double_sided: bool,
        wireframe: bool,
    ) -> &wgpu::RenderPipeline {
        match (transparent, double_sided, wireframe) {
            (false, true, true) => self
                .geo_object_wireframe_pipeline
                .as_ref()
                .unwrap_or(&self.geo_object_pipeline),
            (false, false, true) => self
                .geo_object_cull_wireframe_pipeline
                .as_ref()
                .unwrap_or(&self.geo_object_cull_pipeline),
            (true, true, true) => self
                .geo_object_transparent_wireframe_pipeline
                .as_ref()
                .unwrap_or(&self.geo_object_transparent_pipeline),
            (true, false, true) => self
                .geo_object_transparent_cull_wireframe_pipeline
                .as_ref()
                .unwrap_or(&self.geo_object_transparent_cull_pipeline),
            (false, true, false) => &self.geo_object_pipeline,
            (false, false, false) => &self.geo_object_cull_pipeline,
            (true, true, false) => &self.geo_object_transparent_pipeline,
            (true, false, false) => &self.geo_object_transparent_cull_pipeline,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn create_cloud_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        label: &str,
        camera_buffer: &wgpu::Buffer,
        cloud_view: &wgpu::TextureView,
        cloud_sampler: &wgpu::Sampler,
        noise_view: &wgpu::TextureView,
        noise_sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(cloud_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(cloud_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(noise_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(noise_sampler),
                },
            ],
        })
    }

    fn create_sky_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        camera_buffer: &wgpu::Buffer,
        moon_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        skybox_cube_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_sky_bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(moon_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(skybox_cube_view),
                },
            ],
        })
    }

    fn create_star_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        camera_buffer: &wgpu::Buffer,
        star_buffer: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_stars_bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: star_buffer.as_entire_binding(),
                },
            ],
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn create_shadow_ocean_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        shadow_view: &wgpu::TextureView,
        shadow_sampler: &wgpu::Sampler,
        ocean_buffer: &wgpu::Buffer,
        coastal_sdf_view: &wgpu::TextureView,
        coastal_sdf_sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_shadow_ocean_bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ocean_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(coastal_sdf_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(coastal_sdf_sampler),
                },
            ],
        })
    }

    fn sync_shadow_and_ocean_resources(
        &mut self,
        shadows_active: bool,
        shadow_size: u32,
        ocean_opt: Option<&RetainedOceanSurface>,
    ) {
        let mut need_rebind = false;
        let clamped_shadow = shadow_size.clamp(512, 4096);
        if shadows_active {
            let needs_alloc = match self.shadow_target {
                Some((sz, _, _)) => sz != clamped_shadow,
                None => true,
            };
            if needs_alloc {
                let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("strata_3d_shadow_map"),
                    size: wgpu::Extent3d {
                        width: clamped_shadow,
                        height: clamped_shadow,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Depth32Float,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                self.shadow_target = Some((clamped_shadow, tex, view));
                self.shadow_cache_sig = None;
                need_rebind = true;
            }
        }

        let mut has_sdf = false;
        if let Some(ocean) = ocean_opt {
            if ocean.enabled && ocean.coastal_shoaling {
                if let Some(ref sdf) = ocean.coastal_sdf {
                    let expected_bytes = (sdf.width as usize)
                        .saturating_mul(sdf.height as usize)
                        .saturating_mul(4);
                    if sdf.width > 0 && sdf.height > 0 && sdf.rgba8.len() == expected_bytes {
                        has_sdf = true;
                        let needs_upload = match self.coastal_sdf_cached {
                            Some((id, rev, w, h, _, _)) => {
                                id != sdf.id
                                    || rev != sdf.revision
                                    || w != sdf.width
                                    || h != sdf.height
                            }
                            None => true,
                        };
                        if needs_upload {
                            let same_dims = match self.coastal_sdf_cached {
                                Some((_, _, w, h, _, _)) => w == sdf.width && h == sdf.height,
                                None => false,
                            };
                            if same_dims {
                                if let Some((id, rev, w, h, ref tex, _)) =
                                    self.coastal_sdf_cached.as_mut()
                                {
                                    self.queue.write_texture(
                                        wgpu::TexelCopyTextureInfo {
                                            texture: tex,
                                            mip_level: 0,
                                            origin: wgpu::Origin3d::ZERO,
                                            aspect: wgpu::TextureAspect::All,
                                        },
                                        &sdf.rgba8,
                                        wgpu::TexelCopyBufferLayout {
                                            offset: 0,
                                            bytes_per_row: Some(*w * 4),
                                            rows_per_image: Some(*h),
                                        },
                                        wgpu::Extent3d {
                                            width: *w,
                                            height: *h,
                                            depth_or_array_layers: 1,
                                        },
                                    );
                                    *id = sdf.id;
                                    *rev = sdf.revision;
                                }
                            } else {
                                let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                                    label: Some("strata_3d_coastal_sdf_tex"),
                                    size: wgpu::Extent3d {
                                        width: sdf.width,
                                        height: sdf.height,
                                        depth_or_array_layers: 1,
                                    },
                                    mip_level_count: 1,
                                    sample_count: 1,
                                    dimension: wgpu::TextureDimension::D2,
                                    format: wgpu::TextureFormat::Rgba8Unorm,
                                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                                        | wgpu::TextureUsages::COPY_DST,
                                    view_formats: &[],
                                });
                                self.queue.write_texture(
                                    wgpu::TexelCopyTextureInfo {
                                        texture: &tex,
                                        mip_level: 0,
                                        origin: wgpu::Origin3d::ZERO,
                                        aspect: wgpu::TextureAspect::All,
                                    },
                                    &sdf.rgba8,
                                    wgpu::TexelCopyBufferLayout {
                                        offset: 0,
                                        bytes_per_row: Some(sdf.width * 4),
                                        rows_per_image: Some(sdf.height),
                                    },
                                    wgpu::Extent3d {
                                        width: sdf.width,
                                        height: sdf.height,
                                        depth_or_array_layers: 1,
                                    },
                                );
                                let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                                self.coastal_sdf_cached =
                                    Some((sdf.id, sdf.revision, sdf.width, sdf.height, tex, view));
                                need_rebind = true;
                            }
                        }
                    }
                }
            }
            let gpu_ocean = GpuOceanUniforms::from_retained(ocean, has_sdf);
            self.queue.write_buffer(
                &self.ocean_uniform_buffer,
                0,
                bytemuck::bytes_of(&gpu_ocean),
            );
        } else {
            self.queue.write_buffer(
                &self.ocean_uniform_buffer,
                0,
                bytemuck::bytes_of(&GpuOceanUniforms::disabled()),
            );
        }

        if need_rebind {
            let shadow_view = self
                .shadow_target
                .as_ref()
                .map(|(_, _, v)| v)
                .unwrap_or(&self.shadow_fallback_view);
            let sdf_view = self
                .coastal_sdf_cached
                .as_ref()
                .map(|(_, _, _, _, _, v)| v)
                .unwrap_or(&self.coastal_sdf_fallback_view);
            self.shadow_ocean_bind_group = Self::create_shadow_ocean_bind_group(
                &self.device,
                &self.shadow_ocean_bgl,
                shadow_view,
                &self.shadow_sampler,
                &self.ocean_uniform_buffer,
                sdf_view,
                &self.coastal_sdf_sampler,
            );
        }
    }

    fn create_terrain_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        camera_buffer: &wgpu::Buffer,
        slab_buffer: &wgpu::Buffer,
        instance_buffer: &wgpu::Buffer,
        atlas_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        land_mask_view: &wgpu::TextureView,
        env_wrap_sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_terrain_bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: slab_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: instance_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(land_mask_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(env_wrap_sampler),
                },
            ],
        })
    }

    fn upload_environment_assets(
        &mut self,
        env: &RetainedEnvironmentAssets,
        unlimited_budget: bool,
    ) -> (bool, bool) {
        let perf = gpu_perf_logging_enabled();
        let mut terrain_rebind = false;
        let mut env_deferred = false;
        let mut heavy_uploads = 0usize;

        if let Some(ref land) = env.land_mask {
            let key = Some((land.id, land.revision));
            if self.env_state.land_mask_id_rev != key {
                if !unlimited_budget && heavy_uploads >= 1 {
                    env_deferred = true;
                } else {
                    let t0 = std::time::Instant::now();
                    self.env_state.land_mask_view = create_rgba8_2d_view_opts(
                        &self.device,
                        &self.queue,
                        "strata_env_land_mask",
                        land.width,
                        land.height,
                        &land.rgba8,
                        MipGenMode::LinearBox,
                    );
                    if perf {
                        eprintln!(
                            "[perf] env land_mask {}x{} -> {:.2}ms",
                            land.width,
                            land.height,
                            t0.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                    self.env_state.land_mask_id_rev = key;
                    terrain_rebind = true;
                    heavy_uploads += 1;
                }
            }
        }

        if let Some(ref clouds) = env.cloud_map {
            let key = Some((clouds.id, clouds.revision));
            if self.env_state.cloud_map_id_rev != key {
                if !unlimited_budget && heavy_uploads >= 1 {
                    env_deferred = true;
                } else {
                    let t0 = std::time::Instant::now();
                    self.env_state.cloud_map_view = create_cloud_density_r8_view(
                        &self.device,
                        &self.queue,
                        "strata_env_cloud_map",
                        clouds.width,
                        clouds.height,
                        &clouds.rgba8,
                    );
                    if perf {
                        eprintln!(
                            "[perf] env cloud_map {}x{} -> {:.2}ms",
                            clouds.width,
                            clouds.height,
                            t0.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                    self.env_state.cloud_map_id_rev = key;
                    self.cloud_bind_group = Self::create_cloud_bind_group(
                        &self.device,
                        &self.cloud_bind_group_layout,
                        "strata_3d_cloud_bg",
                        &self.camera_buffer,
                        &self.env_state.cloud_map_view,
                        &self.env_state.env_sampler,
                        &self.env_state.cloud_noise_view,
                        &self.env_state.cloud_noise_sampler,
                    );
                    heavy_uploads += 1;
                }
            }
        }

        let mut sky_rebind = false;

        if let Some(ref moon) = env.moon_texture {
            let key = Some((moon.id, moon.revision));
            if self.env_state.moon_tex_id_rev != key {
                if !unlimited_budget && heavy_uploads >= 1 {
                    env_deferred = true;
                } else {
                    let t0 = std::time::Instant::now();
                    self.env_state.moon_view = create_rgba8_2d_view(
                        &self.device,
                        &self.queue,
                        "strata_env_moon_tex",
                        moon.width,
                        moon.height,
                        &moon.rgba8,
                    );
                    if perf {
                        eprintln!(
                            "[perf] env moon {}x{} -> {:.2}ms",
                            moon.width,
                            moon.height,
                            t0.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                    self.env_state.moon_tex_id_rev = key;
                    sky_rebind = true;
                    heavy_uploads += 1;
                }
            }
        }

        match &env.skybox_cubemap {
            Some(cube) => {
                let key = Some((cube.id, cube.revision));
                if self.env_state.skybox_cube_id_rev != key {
                    if !unlimited_budget && heavy_uploads >= 1 {
                        env_deferred = true;
                    } else {
                        let t0 = std::time::Instant::now();
                        self.env_state.skybox_cube_view = create_rgba8_cube_view(
                            &self.device,
                            &self.queue,
                            "strata_env_skybox_cube",
                            cube.face_size,
                            &cube.faces_rgba8,
                            wgpu::TextureFormat::Rgba8Unorm,
                        );
                        if perf {
                            eprintln!(
                                "[perf] env skybox 6x{} -> {:.2}ms",
                                cube.face_size,
                                t0.elapsed().as_secs_f64() * 1000.0
                            );
                        }
                        self.env_state.skybox_cube_id_rev = key;
                        sky_rebind = true;
                        heavy_uploads += 1;
                    }
                }
            }
            None => {
                if self.env_state.skybox_cube_id_rev.is_some() {
                    let black_face = Arc::new(vec![0u8, 0, 0, 0]);
                    self.env_state.skybox_cube_view = create_rgba8_cube_view(
                        &self.device,
                        &self.queue,
                        "strata_env_skybox_fallback",
                        1,
                        &[
                            Arc::clone(&black_face),
                            Arc::clone(&black_face),
                            Arc::clone(&black_face),
                            Arc::clone(&black_face),
                            Arc::clone(&black_face),
                            black_face,
                        ],
                        wgpu::TextureFormat::Rgba8Unorm,
                    );
                    self.env_state.skybox_cube_id_rev = None;
                    sky_rebind = true;
                }
            }
        }

        if sky_rebind {
            self.sky_bind_group = Self::create_sky_bind_group(
                &self.device,
                &self.sky_bind_group_layout,
                &self.camera_buffer,
                &self.env_state.moon_view,
                &self.env_state.env_sampler,
                &self.env_state.skybox_cube_view,
            );
        }

        if let Some(ref stars) = env.stars {
            let ptr = Arc::as_ptr(stars) as usize;
            let len = stars.len();
            if self.env_state.stars_ptr != ptr || self.env_state.stars_len != len {
                let gpu_stars: Vec<GpuStar> = stars
                    .iter()
                    .map(|s: &RetainedStar| GpuStar {
                        icrf_dir_mag: [s.icrf_dir[0], s.icrf_dir[1], s.icrf_dir[2], s.vmag],
                        color: s.color,
                    })
                    .collect();
                if gpu_stars.len() > self.env_state.star_capacity {
                    let new_cap = gpu_stars.len().next_power_of_two().max(64);
                    self.env_state.star_buffer =
                        self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("strata_3d_stars_grown"),
                            size: (new_cap * std::mem::size_of::<GpuStar>()) as u64,
                            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                    self.env_state.star_capacity = new_cap;
                    self.star_bind_group = Self::create_star_bind_group(
                        &self.device,
                        &self.star_bind_group_layout,
                        &self.camera_buffer,
                        &self.env_state.star_buffer,
                    );
                }
                if !gpu_stars.is_empty() {
                    self.queue.write_buffer(
                        &self.env_state.star_buffer,
                        0,
                        bytemuck::cast_slice(&gpu_stars),
                    );
                }
                self.env_state.stars_ptr = ptr;
                self.env_state.stars_len = len;
                self.env_state.star_count = gpu_stars.len() as u32;
            }
        }

        let _ = heavy_uploads;
        (terrain_rebind, env_deferred)
    }

    fn ensure_topology(&mut self, grid_res: u32, has_skirts: bool) -> (wgpu::Buffer, u32) {
        if let Some(cached) = self.topologies.get(&(grid_res, has_skirts)) {
            return (cached.buffer.clone(), cached.index_count);
        }
        let indices = build_terrain_grid_indices(grid_res, has_skirts);
        let count = indices.len() as u32;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_grid_topology"),
            size: (indices.len() * 4) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !indices.is_empty() {
            self.queue
                .write_buffer(&buffer, 0, bytemuck::cast_slice(&indices));
        }
        self.topologies.insert(
            (grid_res, has_skirts),
            CachedIndexTopology {
                buffer: buffer.clone(),
                index_count: count,
            },
        );
        (buffer, count)
    }

    fn ensure_depth_view(&mut self, width: u32, height: u32) -> wgpu::TextureView {
        let w = width.max(1);
        let h = height.max(1);
        let sc = self.sample_count;
        if let Some((cw, ch, csc, view)) = &self.depth_target {
            if *cw == w && *ch == h && *csc == sc {
                return view.clone();
            }
        }
        let usage = if sc > 1 {
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
        } else {
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC
        };
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: sc,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.depth_target = Some((w, h, sc, view.clone()));
        self.depth_texture = Some(tex);
        self.depth_resolve_bg = None;
        view
    }

    fn ensure_msaa_color_view(&mut self, width: u32, height: u32) -> wgpu::TextureView {
        let w = width.max(1);
        let h = height.max(1);
        let sc = self.sample_count.max(1);
        if let Some((cw, ch, csc, _, view)) = &self.msaa_color_target {
            if *cw == w && *ch == h && *csc == sc {
                return view.clone();
            }
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_msaa_color"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: sc,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.msaa_color_target = Some((w, h, sc, tex, view.clone()));
        view
    }

    /// (Re)allocates the 1x intermediate MSAA resolve target + blit bind group used when
    /// `sample_count > 1` and preserving prior 2D UI pixels outside the 3D viewport rect.
    fn ensure_msaa_resolve_target(
        &mut self,
        width: u32,
        height: u32,
    ) -> (wgpu::TextureView, wgpu::BindGroup) {
        let w = width.max(1);
        let h = height.max(1);
        if let Some((cw, ch, _, view, bg)) = &self.msaa_resolve_target {
            if *cw == w && *ch == h {
                return (view.clone(), bg.clone());
            }
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_msaa_resolve_1x"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let bg = self.create_overlay_bind_group(&view);
        self.msaa_resolve_target = Some((w, h, tex, view.clone(), bg.clone()));
        (view, bg)
    }

    /// (Re)allocates the readable single-sample `Depth32Float` snapshot target used by GPU extensions.
    fn ensure_scene_depth_copy(&mut self, width: u32, height: u32) {
        let (w, h) = (width.max(1), height.max(1));
        if self
            .scene_depth_copy
            .as_ref()
            .is_some_and(|(cw, ch, _, _)| *cw == w && *ch == h)
        {
            return;
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_scene_depth_copy"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.scene_depth_copy = Some((w, h, tex, view));
    }

    /// (Re)allocates the readable single-sample `R8Unorm` screen-space terrain water mask
    /// (`0.0` = land/sky, `1.0` = sea/water) handed to GPU extensions.
    fn ensure_terrain_water_mask(&mut self, width: u32, height: u32) {
        let (w, h) = (width.max(1), height.max(1));
        if self
            .terrain_water_mask
            .as_ref()
            .is_some_and(|(cw, ch, _, _)| *cw == w && *ch == h)
        {
            return;
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_terrain_water_mask"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.terrain_water_mask = Some((w, h, tex, view));
    }

    fn ensure_depth_resolve_bg(
        &mut self,
        width: u32,
        height: u32,
        msaa_depth_view: &wgpu::TextureView,
    ) {
        let (w, h) = (width.max(1), height.max(1));
        if self
            .depth_resolve_bg
            .as_ref()
            .is_some_and(|(cw, ch, _)| *cw == w && *ch == h)
        {
            return;
        }
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_3d_msaa_depth_resolve_bg"),
            layout: &self.depth_resolve_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(msaa_depth_view),
            }],
        });
        self.depth_resolve_bg = Some((w, h, bg));
    }

    fn extract_wgsl_entry_point(source: &str, stage_attr: &str, default_name: &str) -> String {
        if let Some(pos) = source.find(stage_attr) {
            let tail = &source[pos + stage_attr.len()..];
            if let Some(fn_pos) = tail.find("fn ") {
                let after_fn = tail[fn_pos + 3..].trim_start();
                let name: String = after_fn
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() {
                    return name;
                }
            }
        }
        default_name.to_string()
    }

    /// Compiles and caches a custom `Material3D::Shader` WGSL pipeline for `(source_hash, self.sample_count)`.
    /// Invalid WGSL is caught cleanly via a `wgpu` validation error scope so the caller can fall back to PBR.
    fn ensure_custom_shader_pipeline(&mut self, source_hash: u64, combined_wgsl: &str) -> bool {
        let key = (source_hash, self.sample_count);
        if let Some(entry) = self.custom_shader_pipelines.get(&key) {
            return entry.is_some();
        }
        let vs_entry = Self::extract_wgsl_entry_point(combined_wgsl, "@vertex", "vs_main");
        let fs_entry = Self::extract_wgsl_entry_point(combined_wgsl, "@fragment", "fs_main");

        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("strata_3d_custom_material_wgsl"),
                source: wgpu::ShaderSource::Wgsl(combined_wgsl.into()),
            });
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("strata_3d_custom_material_pl"),
                bind_group_layouts: &[&self.custom_shader_bgl],
                push_constant_ranges: &[],
            });
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("strata_3d_custom_material_pipeline"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(&vs_entry),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<GpuCustomShaderVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x3,
                                offset: 0,
                                shader_location: 0,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x3,
                                offset: 12,
                                shader_location: 1,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x2,
                                offset: 24,
                                shader_location: 2,
                            },
                        ],
                    }],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(&fs_entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: self.color_format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: self.sample_count,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                multiview: None,
                cache: None,
            });
        let err = pollster::block_on(self.device.pop_error_scope());
        if let Some(e) = err {
            eprintln!("[strata-render] Material3D::Shader WGSL validation failed, falling back to PBR: {e}");
            self.custom_shader_pipelines.insert(key, None);
            return false;
        }
        self.custom_shader_pipelines.insert(key, Some(pipeline));
        true
    }

    /// Rasterizes `scene.overlay()` into a cached GPU RGBA texture bind group for viewport compositing.
    fn prepare_scene_overlay_3d(
        &mut self,
        scene: &Scene3D,
        vp_w: u32,
        vp_h: u32,
    ) -> Option<wgpu::BindGroup> {
        let overlay = scene.overlay()?;
        if overlay.is_empty() || vp_w == 0 || vp_h == 0 {
            return None;
        }
        let fp = scene.cache_fingerprint();
        if let Some(ref cached) = self.scene_overlay_cache {
            if cached.width == vp_w && cached.height == vp_h && cached.fingerprint == fp {
                return Some(cached.bind_group.clone());
            }
        }
        let mut fb = crate::rasterizer::FrameBuffer::new(vp_w as usize, vp_h as usize);
        let vp_rect = strata_layout::Rect {
            x: 0.0,
            y: 0.0,
            width: vp_w as f32,
            height: vp_h as f32,
        };
        let frame = crate::rasterizer3d::overlay_frame(scene, vp_rect);
        if let Some(rasterizer) = crate::scene3d::overlay_text_rasterizer() {
            overlay.render_with(&mut fb, vp_rect, &frame, rasterizer);
        } else {
            overlay.render(&mut fb, vp_rect, &frame);
        }
        // Premultiply straight RGBA pixels for `PREMULTIPLIED_ALPHA_BLENDING` in `overlay_main_pass_pipeline`.
        for px in fb.pixels.chunks_exact_mut(4) {
            let a = px[3] as u16;
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else if a < 255 {
                px[0] = ((px[0] as u16 * a + 127) / 255) as u8;
                px[1] = ((px[1] as u16 * a + 127) / 255) as u8;
                px[2] = ((px[2] as u16 * a + 127) / 255) as u8;
            }
        }
        let format = if self.color_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let recreate = self
            .scene_overlay_cache
            .as_ref()
            .map(|c| c.width != vp_w || c.height != vp_h)
            .unwrap_or(true);
        if recreate {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_3d_scene_overlay_tex"),
                size: wgpu::Extent3d {
                    width: vp_w,
                    height: vp_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let bind_group = self.create_overlay_bind_group(&view);
            self.scene_overlay_cache = Some(CachedSceneOverlay3D {
                width: vp_w,
                height: vp_h,
                fingerprint: fp,
                texture,
                bind_group,
            });
        }
        if let Some(ref mut cached) = self.scene_overlay_cache {
            cached.fingerprint = fp;
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &cached.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &fb.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(vp_w * 4),
                    rows_per_image: Some(vp_h),
                },
                wgpu::Extent3d {
                    width: vp_w,
                    height: vp_h,
                    depth_or_array_layers: 1,
                },
            );
            return Some(cached.bind_group.clone());
        }
        None
    }

    /// Creates an RGBA `wgpu::BindGroup` for compositing a 2D UI HUD texture over a 3D frame.
    pub fn create_overlay_bind_group(&self, overlay_view: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strata_2d_overlay_bg"),
            layout: &self.overlay_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(overlay_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.overlay_sampler),
                },
            ],
        })
    }

    /// Draws `scene` (or its [`RetainedScene3D`] / [`RetainedTerrainFrame`]) directly into `target_view`.
    ///
    /// When `viewport` is `Some([x, y, w, h])`, restricts rendering to that sub-rectangle of the
    /// render target and uses `w/h` as the projection aspect ratio.
    pub fn render_scene_to_view(
        &mut self,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
    ) {
        self.render_scene_and_overlay_to_view(
            scene,
            target_view,
            target_width,
            target_height,
            viewport,
            unlimited_upload_budget,
            None,
        );
    }

    /// Draws `scene` and optionally composites the cached 2D HUD `overlay_bind_group` into
    /// `target_view` using a single `CommandEncoder` and a single `queue.submit`.
    pub fn render_scene_and_overlay_to_view(
        &mut self,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
        overlay_bind_group: Option<&wgpu::BindGroup>,
    ) {
        let _ = self.render_scene_to_view_internal(
            scene,
            target_view,
            target_width,
            target_height,
            viewport,
            unlimited_upload_budget,
            true,
            false,
            overlay_bind_group,
            RenderPassOverrides::default(),
            None,
        );
    }

    /// Records `scene` (and optional 2D HUD `overlay_bind_group`) directly into caller's `encoder`
    /// with zero `queue.submit()`. Call [`Self::finish_timestamp_slot`] with the returned token
    /// immediately after submitting `encoder`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_scene_and_overlay_to_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
        overlay_bind_group: Option<&wgpu::BindGroup>,
    ) -> Option<usize> {
        self.render_scene_to_view_internal(
            scene,
            target_view,
            target_width,
            target_height,
            viewport,
            unlimited_upload_budget,
            true,
            false,
            overlay_bind_group,
            RenderPassOverrides::default(),
            Some(encoder),
        )
    }

    /// Renders `scene` into `target_view` inside `viewport` without clearing prior color pixels,
    /// allowing previously rendered 2D UI layers behind the 3D viewport to remain intact.
    pub fn render_scene_preserving_color_to_view(
        &mut self,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
    ) {
        let _ = self.render_scene_to_view_internal(
            scene,
            target_view,
            target_width,
            target_height,
            viewport,
            unlimited_upload_budget,
            false,
            true,
            None,
            RenderPassOverrides::default(),
            None,
        );
    }

    /// Records `scene` into caller's `encoder` without clearing prior color pixels and with zero
    /// `queue.submit()`. Call [`Self::finish_timestamp_slot`] immediately after submitting `encoder`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_scene_preserving_color_to_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
    ) -> Option<usize> {
        self.render_scene_to_view_internal(
            scene,
            target_view,
            target_width,
            target_height,
            viewport,
            unlimited_upload_budget,
            false,
            true,
            None,
            RenderPassOverrides::default(),
            Some(encoder),
        )
    }

    /// Begins async GPU timestamp readback for a slot returned by `record_scene_*_to_view`
    /// after the caller has submitted the shared `CommandEncoder`.
    pub fn finish_timestamp_slot(&mut self, slot: Option<usize>) {
        if let (Some(slot_idx), Some(ref mut profiler)) =
            (slot, self.timestamp_profiler.as_mut())
        {
            profiler.begin_async_map(slot_idx);
        }
    }

    /// Renders multiple 3D viewports (`(viewport_rect, scene)`) sequentially into `target_view`
    /// without clearing prior viewports, and composites `overlay_bind_group` once on the final pass.
    pub fn render_viewports_and_overlay_to_view(
        &mut self,
        viewports: &[([f32; 4], &Scene3D)],
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        unlimited_upload_budget: bool,
        overlay_bind_group: Option<&wgpu::BindGroup>,
    ) {
        if viewports.is_empty() {
            if let Some(ov_bg) = overlay_bind_group {
                self.composite_overlay_to_view(target_view, ov_bg);
            }
            return;
        }
        let multi = viewports.len() > 1;
        for (idx, &(vp, scene)) in viewports.iter().enumerate() {
            let is_first = idx == 0;
            let is_last = idx + 1 == viewports.len();
            let _ = self.render_scene_to_view_internal(
                scene,
                target_view,
                target_width,
                target_height,
                Some(vp),
                unlimited_upload_budget,
                is_first,
                multi,
                if is_last { overlay_bind_group } else { None },
                RenderPassOverrides::default(),
                None,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_scene_to_view_internal(
        &mut self,
        scene: &Scene3D,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        viewport: Option<[f32; 4]>,
        unlimited_upload_budget: bool,
        clear_color_target: bool,
        multi_viewport_mode: bool,
        overlay_bind_group: Option<&wgpu::BindGroup>,
        overrides: RenderPassOverrides,
        external_encoder: Option<&mut wgpu::CommandEncoder>,
    ) -> Option<usize> {
        if scene.msaa_samples() > 0 && scene.msaa_samples() != self.sample_count {
            self.set_sample_count(scene.msaa_samples());
        }
        let perf = gpu_perf_logging_enabled();
        let t_start = std::time::Instant::now();
        let mut t_env = 0.0f64;
        let mut t_slab = 0.0f64;
        let mut t_atlas = 0.0f64;
        let mut t_inst = 0.0f64;
        let mut t_dyn = 0.0f64;

        self.frame_index += 1;
        let frame_idx = self.frame_index;
        let mesh_budget = usize::MAX;
        let tex_budget = if unlimited_upload_budget || frame_idx <= 2 {
            usize::MAX
        } else {
            DEFAULT_TEXTURE_UPLOAD_BUDGET
        };

        let vp_w_u32 = viewport
            .map(|v| v[2].max(1.0).round() as u32)
            .unwrap_or_else(|| target_width.max(1));
        let vp_h_u32 = viewport
            .map(|v| v[3].max(1.0).round() as u32)
            .unwrap_or_else(|| target_height.max(1));

        let mut used_fallback_scene_meshes = false;
        let (mut cam, terrain_frame_opt) = if let Some(retained) = scene.retained_handle() {
            let terrain = retained.snapshot_terrain();
            if terrain.is_some() || scene.meshes.is_empty() {
                (retained.camera(), terrain)
            } else {
                used_fallback_scene_meshes = true;
                let scene_key = (
                    retained.identity_id(),
                    vp_w_u32,
                    vp_h_u32,
                    scene.cache_fingerprint(),
                );
                let frame = if let Some((seq, existing)) =
                    self.cached_fallback_frames.get_mut(&scene_key)
                {
                    *seq = frame_idx;
                    Arc::clone(existing)
                } else {
                    let built = Arc::new(fallback_frame_from_scene3d(
                        scene,
                        vp_w_u32 as f32,
                        vp_h_u32 as f32,
                    ));
                    self.cached_fallback_frames
                        .insert(scene_key, (frame_idx, Arc::clone(&built)));
                    built
                };
                (frame.camera, Some(frame))
            }
        } else if let Some(terrain) = scene.retained_terrain() {
            (terrain.camera, Some(Arc::clone(terrain)))
        } else {
            used_fallback_scene_meshes = true;
            let scene_key = (
                scene as *const Scene3D as usize,
                vp_w_u32,
                vp_h_u32,
                scene.cache_fingerprint(),
            );
            let frame =
                if let Some((seq, existing)) = self.cached_fallback_frames.get_mut(&scene_key) {
                    *seq = frame_idx;
                    Arc::clone(existing)
                } else {
                    let built = Arc::new(fallback_frame_from_scene3d(
                        scene,
                        vp_w_u32 as f32,
                        vp_h_u32 as f32,
                    ));
                    self.cached_fallback_frames
                        .insert(scene_key, (frame_idx, Arc::clone(&built)));
                    built
                };
            (frame.camera, Some(frame))
        };
        if let Some(ov_cam) = overrides.camera {
            cam = ov_cam;
        }
        if overrides.transparent_background {
            cam.background = Background3D::Transparent;
            cam.stars_visible = false;
            cam.sun_visible = false;
            cam.moon_visible = false;
            cam.realistic_25d_sky = 0.0;
            cam.stars_intensity = 0.0;
        } else if let Some(bg) = overrides.background {
            cam.background = bg;
        }

        // 1. Update camera uniform buffer unconditionally (O(1) tiny uniform write).
        let vp_w = viewport
            .map(|v| v[2])
            .unwrap_or_else(|| target_width.max(1) as f32)
            .max(1.0);
        let vp_h = viewport
            .map(|v| v[3])
            .unwrap_or_else(|| target_height.max(1) as f32)
            .max(1.0);
        let shadow_frustum = compute_shadow_light_vp_rte(&cam, cam.shadow_map_size);
        let shadows_active = shadow_frustum.active;
        let gpu_cam = GpuCameraUniforms::from_retained(
            &cam,
            vp_w,
            vp_h,
            shadow_frustum.light_vp_rte,
            shadow_frustum.shadow_radius_m,
            shadows_active,
        );
        self.queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&gpu_cam));

        // 2. Upload incremental tile meshes/textures, environment assets, and prepare draw instances.
        let mut draw_count = 0usize;
        let mut all_terrain_opaque = true;
        let mut terrain_batches: Vec<((u32, bool), std::ops::Range<u32>)> = Vec::new();
        let mut shadow_terrain_batches: Vec<((u32, bool), std::ops::Range<u32>)> = Vec::new();
        let mut dynamic_draws: Vec<(u64, [f64; 3], [f32; 4], bool)> = Vec::new();
        let mut geo_opaque_batches: Vec<(GeoBatchKey, std::ops::Range<u32>)> = Vec::new();
        let mut geo_transparent_batches: Vec<(GeoBatchKey, std::ops::Range<u32>)> = Vec::new();
        let mut staged_geo_instances: Vec<GpuGeoInstance> = Vec::new();
        let mut terrain_inst_sig: u64 = 0;

        if let Some(frame) = terrain_frame_opt.as_ref() {
            let frame_changed = frame.geometry_revision != self.last_geometry_rev
                || self
                    .last_terrain_frame
                    .as_ref()
                    .map(|p| !Arc::ptr_eq(p, frame))
                    .unwrap_or(true);
            let _ = frame_changed;
            self.last_geometry_rev = frame.geometry_revision;
            self.last_terrain_frame = Some(Arc::clone(frame));

            let tp0 = std::time::Instant::now();
            let (env_dirty, env_deferred) = if let Some(ref env) = frame.environment {
                self.upload_environment_assets(env, unlimited_upload_budget || frame_idx <= 1)
            } else {
                (false, false)
            };
            t_env = tp0.elapsed().as_secs_f64() * 1000.0;

            let tp1 = std::time::Instant::now();
            let (bg_dirty, mesh_deferred) = self.slab.upload_meshes(
                &self.device,
                &self.queue,
                &frame.meshes,
                frame.instances.iter().map(|inst| inst.key),
                frame_idx,
                mesh_budget,
            );
            t_slab = tp1.elapsed().as_secs_f64() * 1000.0;

            let tp2 = std::time::Instant::now();
            let tex_deferred =
                self.atlas
                    .upload_textures(&self.queue, &frame.textures, frame_idx, tex_budget);
            t_atlas = tp2.elapsed().as_secs_f64() * 1000.0;

            if env_deferred || mesh_deferred || tex_deferred {
                if let Some(retained) = scene.retained_handle() {
                    retained.request_gpu_continuation();
                }
            }

            let tp3 = std::time::Instant::now();
            let mut tagged_instances = std::mem::take(&mut self.scratch_tagged_instances);
            tagged_instances.clear();
            tagged_instances.reserve(frame.instances.len());
            for inst in &frame.instances {
                let Some((base_v, grid_res, has_skirts, bounding_radius)) =
                    self.slab.resident_slot(inst.key, inst.mesh_revision)
                else {
                    continue;
                };
                let (cx_hi, cx_lo) = split_f64_to_f32(inst.center_ecef[0]);
                let (cy_hi, cy_lo) = split_f64_to_f32(inst.center_ecef[1]);
                let (cz_hi, cz_lo) = split_f64_to_f32(inst.center_ecef[2]);
                let tex_layer = self.atlas.layer_for(inst.texture_id, inst.texture_revision);
                let night_layer = self
                    .atlas
                    .layer_for(inst.night_texture_id, inst.night_texture_revision);
                let mut blend_alpha = inst.blend_alpha.clamp(0.0, 1.0);
                let mut blend_layer = if inst.blend_texture_id.is_some()
                    && (blend_alpha < 0.999 || (inst.texture_id.is_some() && tex_layer == 0))
                {
                    self.atlas
                        .layer_for(inst.blend_texture_id, inst.blend_texture_revision)
                } else {
                    0
                };
                // If the newly requested child texture hasn't finished uploading to the GPU atlas yet
                // (`tex_layer == 0`), keep showing 100% of the resident parent texture (`blend_alpha = 0.0`)
                // instead of flashing a solid fallback color for a frame!
                let eff_tint = if inst.texture_id.is_some() && tex_layer == 0 {
                    if blend_layer != 0 {
                        blend_alpha = 0.0;
                        inst.tint
                    } else {
                        [0.14, 0.19, 0.27, 1.0]
                    }
                } else {
                    inst.tint
                };
                if blend_layer == tex_layer {
                    blend_layer = 0;
                    blend_alpha = 1.0;
                }
                if eff_tint[3] < 0.999 {
                    all_terrain_opaque = false;
                }
                let in_shadow = shadows_active
                    && shadow_frustum
                        .tile_intersects_shadow_frustum(inst.center_ecef, bounding_radius);
                tagged_instances.push((
                    (grid_res, has_skirts),
                    in_shadow,
                    GpuTileInstance {
                        center_high: [cx_hi, cy_hi, cz_hi, 0.0],
                        center_low: [cx_lo, cy_lo, cz_lo, 0.0],
                        uv_rect: inst.uv_rect,
                        night_uv_rect: inst.night_uv_rect,
                        blend_uv_rect: inst.blend_uv_rect,
                        tint: eff_tint,
                        tile_meta: [base_v, tex_layer, u32::from(inst.unlit), night_layer],
                        blend_meta: [blend_layer, blend_alpha.to_bits(), 0, 0],
                    },
                ));
            }
            // Group by topology, placing shadow-frustum tiles contiguously first within each group
            // so main pass draws full topology ranges and shadow pass draws only culled subranges.
            tagged_instances.sort_by_key(|(topo, in_shadow, _)| (*topo, !*in_shadow));
            let max_storage_bytes = (self.device.limits().max_storage_buffer_binding_size as u64)
                .min(self.device.limits().max_buffer_size);
            let max_instances =
                ((max_storage_bytes / std::mem::size_of::<GpuTileInstance>() as u64)
                    .min(usize::MAX as u64) as usize)
                    .max(1);
            if tagged_instances.len() > max_instances {
                tagged_instances.truncate(max_instances);
            }
            let mut instances_gpu = std::mem::take(&mut self.scratch_instances_gpu);
            instances_gpu.clear();
            instances_gpu.reserve(tagged_instances.len());
            for (topo, in_shadow, gpu_inst) in tagged_instances.drain(..) {
                let idx = instances_gpu.len() as u32;
                instances_gpu.push(gpu_inst);
                if in_shadow {
                    if let Some((last_topo, range)) = shadow_terrain_batches.last_mut() {
                        if *last_topo == topo && range.end == idx {
                            range.end = idx + 1;
                        } else {
                            shadow_terrain_batches.push((topo, idx..(idx + 1)));
                        }
                    } else {
                        shadow_terrain_batches.push((topo, idx..(idx + 1)));
                    }
                }
                if let Some((last_topo, range)) = terrain_batches.last_mut() {
                    if *last_topo == topo && range.end == idx {
                        range.end = idx + 1;
                        continue;
                    }
                }
                terrain_batches.push((topo, idx..(idx + 1)));
            }

            let inst_bytes: &[u8] = bytemuck::cast_slice(&instances_gpu);
            let inst_sig = hash_bytes64(inst_bytes);
            if shadows_active {
                terrain_inst_sig = inst_sig;
            }
            let mut instance_resized = false;
            if instances_gpu.len() > self.instance_capacity {
                let new_cap = instances_gpu
                    .len()
                    .next_power_of_two()
                    .max(2048)
                    .min(max_instances);
                self.instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("strata_3d_tile_instances_grown"),
                    size: (new_cap * std::mem::size_of::<GpuTileInstance>()) as u64,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.instance_capacity = new_cap;
                instance_resized = true;
            }
            if bg_dirty || instance_resized || env_dirty {
                self.terrain_bind_group = Self::create_terrain_bind_group(
                    &self.device,
                    &self.terrain_bind_group_layout,
                    &self.camera_buffer,
                    &self.slab.buffer,
                    &self.instance_buffer,
                    &self.atlas.view,
                    &self.terrain_sampler,
                    &self.env_state.land_mask_view,
                    &self.env_state.env_sampler,
                );
            }
            if !instances_gpu.is_empty() {
                if instance_resized || inst_sig != self.last_uploaded_terrain_sig {
                    self.queue
                        .write_buffer(&self.instance_buffer, 0, inst_bytes);
                    self.last_uploaded_terrain_sig = inst_sig;
                }
                draw_count = instances_gpu.len();
            } else {
                self.last_uploaded_terrain_sig = 0;
            }
            self.scratch_tagged_instances = tagged_instances;
            self.scratch_instances_gpu = instances_gpu;
            t_inst = tp3.elapsed().as_secs_f64() * 1000.0;

            let tp4 = std::time::Instant::now();
            for dm in &frame.dynamic_meshes {
                if dm.vertices.is_empty() || dm.indices.is_empty() {
                    continue;
                }
                let vb_bytes: &[u8] = bytemuck::cast_slice(&dm.vertices);
                let ib_bytes: &[u8] = bytemuck::cast_slice(&dm.indices);
                let mut need_recreate = true;
                if let Some(existing) = self.dynamic_meshes.get_mut(&dm.id) {
                    existing.last_used_seq = frame_idx;
                    if existing.revision == dm.revision {
                        need_recreate = false;
                    } else if existing.vbuf.size() >= vb_bytes.len() as u64
                        && existing.ibuf.size() >= ib_bytes.len() as u64
                    {
                        self.queue.write_buffer(&existing.vbuf, 0, vb_bytes);
                        self.queue.write_buffer(&existing.ibuf, 0, ib_bytes);
                        existing.revision = dm.revision;
                        existing.index_count = dm.indices.len() as u32;
                        need_recreate = false;
                    }
                }
                if need_recreate {
                    let vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("strata_3d_dyn_vb"),
                        size: (vb_bytes.len() as u64).next_power_of_two().max(256),
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.queue.write_buffer(&vbuf, 0, vb_bytes);
                    let ibuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("strata_3d_dyn_ib"),
                        size: (ib_bytes.len() as u64).next_power_of_two().max(64),
                        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.queue.write_buffer(&ibuf, 0, ib_bytes);
                    self.dynamic_meshes.insert(
                        dm.id,
                        CachedDynamicGpuMesh {
                            revision: dm.revision,
                            vbuf,
                            ibuf,
                            index_count: dm.indices.len() as u32,
                            last_used_seq: frame_idx,
                        },
                    );
                }
                dynamic_draws.push((dm.id, dm.anchor_ecef, dm.color, dm.unlit));
            }

            for asset in frame.geo_mesh_assets.iter() {
                if asset.vertices.is_empty() || asset.indices.is_empty() {
                    continue;
                }
                let asset_tex_id = asset
                    .albedo_texture
                    .as_deref()
                    .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                    .map(|(tid, _)| tid);
                let mut need_upload = true;
                if let Some(existing) = self.geo_meshes.get_mut(&asset.id) {
                    existing.last_used_seq = frame_idx;
                    existing.albedo_tex_id = asset_tex_id;
                    if existing.revision == asset.revision {
                        need_upload = false;
                    }
                }
                if need_upload {
                    let mut packed_verts: Vec<GpuGeoVertex> =
                        Vec::with_capacity(asset.vertices.len());
                    let mut has_vertex_alpha = false;
                    let vcols = asset.vertex_colors.as_deref();
                    for (vi, v) in asset.vertices.iter().enumerate() {
                        let c = vcols
                            .and_then(|cols| cols.get(vi).copied())
                            .unwrap_or([1.0, 1.0, 1.0, 1.0]);
                        if c[3] < 0.999 {
                            has_vertex_alpha = true;
                        }
                        packed_verts.push(GpuGeoVertex {
                            pos_u: v.pos_u,
                            norm_v: v.norm_v,
                            color: c,
                        });
                    }
                    let vb_bytes: &[u8] = bytemuck::cast_slice(&packed_verts);
                    let ib_bytes: &[u8] = bytemuck::cast_slice(&asset.indices);
                    let mut need_recreate = true;
                    if let Some(existing) = self.geo_meshes.get_mut(&asset.id) {
                        if existing.vbuf.size() >= vb_bytes.len() as u64
                            && existing.ibuf.size() >= ib_bytes.len() as u64
                        {
                            self.queue.write_buffer(&existing.vbuf, 0, vb_bytes);
                            self.queue.write_buffer(&existing.ibuf, 0, ib_bytes);
                            existing.revision = asset.revision;
                            existing.index_count = asset.indices.len() as u32;
                            existing.has_vertex_alpha = has_vertex_alpha;
                            existing.albedo_tex_id = asset_tex_id;
                            existing.last_used_seq = frame_idx;
                            need_recreate = false;
                        }
                    }
                    if need_recreate {
                        let vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("strata_3d_geo_vb"),
                            size: (vb_bytes.len() as u64).next_power_of_two().max(256),
                            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        self.queue.write_buffer(&vbuf, 0, vb_bytes);
                        let ibuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("strata_3d_geo_ib"),
                            size: (ib_bytes.len() as u64).next_power_of_two().max(64),
                            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        self.queue.write_buffer(&ibuf, 0, ib_bytes);
                        self.geo_meshes.insert(
                            asset.id,
                            CachedGeoGpuMesh {
                                revision: asset.revision,
                                vbuf,
                                ibuf,
                                index_count: asset.indices.len() as u32,
                                has_vertex_alpha,
                                albedo_tex_id: asset_tex_id,
                                last_used_seq: frame_idx,
                            },
                        );
                    }
                }
            }

            if !frame.geo_instances.is_empty() {
                let mut opaque_items: Vec<(GeoBatchKey, GpuGeoInstance)> =
                    Vec::with_capacity(frame.geo_instances.len());
                let mut transparent_items: Vec<(f64, GeoBatchKey, GpuGeoInstance)> = Vec::new();

                for inst in frame.geo_instances.iter() {
                    let inst_tex_info = inst
                        .albedo_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx));
                    let normal_tid = inst
                        .normal_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let mr_tid = inst
                        .metallic_roughness_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let ao_tid = inst
                        .ao_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let emissive_tid = inst
                        .emissive_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let clearcoat_tid = inst
                        .clearcoat_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let anisotropy_tid = inst
                        .anisotropy_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let sheen_tid = inst
                        .sheen_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let transmission_tid = inst
                        .transmission_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);
                    let height_tid = inst
                        .height_texture
                        .as_deref()
                        .and_then(|tex| self.ensure_geo_texture(tex, frame_idx))
                        .map(|(tid, _)| tid);

                    let Some((mesh_has_alpha, mesh_tex_id)) =
                        self.geo_meshes.get_mut(&inst.mesh_id).map(|m| {
                            m.last_used_seq = frame_idx;
                            (m.has_vertex_alpha, m.albedo_tex_id)
                        })
                    else {
                        continue;
                    };
                    let (eff_albedo_tid, tex_has_alpha) =
                        if let Some((tid, t_alpha)) = inst_tex_info {
                            (Some(tid), t_alpha)
                        } else if let Some(tid) = mesh_tex_id {
                            let t_alpha = self
                                .geo_textures
                                .get_mut(&tid)
                                .map(|t| {
                                    t.last_used_seq = frame_idx;
                                    t.has_alpha
                                })
                                .unwrap_or(false);
                            (Some(tid), t_alpha)
                        } else {
                            (None, false)
                        };

                    let tex_key: GeoMaterialTexKey = [
                        eff_albedo_tid,
                        normal_tid,
                        mr_tid,
                        ao_tid,
                        emissive_tid,
                        clearcoat_tid,
                        anisotropy_tid,
                        sheen_tid,
                        transmission_tid,
                        height_tid,
                    ];
                    self.ensure_geo_material_bg(tex_key, frame_idx);

                    let mut flags: u32 = 0;
                    if inst.receive_shadows {
                        flags |= 1 << 0;
                    }
                    if normal_tid.is_some() {
                        flags |= 1 << 1;
                    }
                    if mr_tid.is_some() {
                        flags |= 1 << 2;
                    }
                    if ao_tid.is_some() {
                        flags |= 1 << 3;
                    }
                    if emissive_tid.is_some() {
                        flags |= 1 << 4;
                    }
                    if clearcoat_tid.is_some() {
                        flags |= 1 << 5;
                    }
                    if anisotropy_tid.is_some() {
                        flags |= 1 << 6;
                    }
                    if sheen_tid.is_some() {
                        flags |= 1 << 7;
                    }
                    if transmission_tid.is_some() {
                        flags |= 1 << 8;
                    }
                    if height_tid.is_some() {
                        flags |= 1 << 9;
                    }
                    if eff_albedo_tid.is_some() {
                        flags |= 1 << 10;
                    }

                    let alpha_mode_bits: u32 = match inst.alpha_mode {
                        AlphaMode3D::Opaque => 0,
                        AlphaMode3D::Mask => 1,
                        AlphaMode3D::Blend => 2,
                    };
                    let mode_bits = alpha_mode_bits
                        | if inst.unlit { 4 } else { 0 }
                        | if self.color_format.is_srgb() { 8 } else { 0 };

                    let eff_emissive = if emissive_tid.is_some()
                        && inst.emissive_rgb[0] == 0.0
                        && inst.emissive_rgb[1] == 0.0
                        && inst.emissive_rgb[2] == 0.0
                    {
                        [1.0, 1.0, 1.0]
                    } else {
                        [
                            inst.emissive_rgb[0].max(0.0),
                            inst.emissive_rgb[1].max(0.0),
                            inst.emissive_rgb[2].max(0.0),
                        ]
                    };
                    let eff_sheen_color = if sheen_tid.is_some()
                        && inst.sheen_color[0] == 0.0
                        && inst.sheen_color[1] == 0.0
                        && inst.sheen_color[2] == 0.0
                    {
                        [1.0, 1.0, 1.0]
                    } else {
                        inst.sheen_color
                    };

                    let (ax_hi, ax_lo) = split_f64_to_f32(inst.anchor_ecef[0]);
                    let (ay_hi, ay_lo) = split_f64_to_f32(inst.anchor_ecef[1]);
                    let (az_hi, az_lo) = split_f64_to_f32(inst.anchor_ecef[2]);
                    let gpu_inst = GpuGeoInstance {
                        anchor_high: [ax_hi, ay_hi, az_hi, inst.alpha_cutoff.clamp(0.0, 1.0)],
                        anchor_low: [ax_lo, ay_lo, az_lo, inst.accent_mix],
                        col0: [
                            inst.model_cols[0][0],
                            inst.model_cols[0][1],
                            inst.model_cols[0][2],
                            inst.roughness.clamp(0.04, 1.0),
                        ],
                        col1: [
                            inst.model_cols[1][0],
                            inst.model_cols[1][1],
                            inst.model_cols[1][2],
                            inst.metalness.clamp(0.0, 1.0),
                        ],
                        col2: [
                            inst.model_cols[2][0],
                            inst.model_cols[2][1],
                            inst.model_cols[2][2],
                            inst.normal_scale.clamp(0.0, 4.0),
                        ],
                        base_color: inst.base_color,
                        emissive: [
                            eff_emissive[0],
                            eff_emissive[1],
                            eff_emissive[2],
                            inst.ao_strength.clamp(0.0, 1.0),
                        ],
                        specular_ior: [
                            inst.specular_color[0].clamp(0.0, 1.0),
                            inst.specular_color[1].clamp(0.0, 1.0),
                            inst.specular_color[2].clamp(0.0, 1.0),
                            inst.ior.clamp(1.0, 2.5),
                        ],
                        clearcoat_spec: [
                            inst.clearcoat.clamp(0.0, 1.0),
                            inst.clearcoat_roughness.clamp(0.04, 1.0),
                            inst.clearcoat_normal_scale.clamp(0.0, 4.0),
                            inst.specular_factor.clamp(0.0, 1.0),
                        ],
                        aniso_height: [
                            inst.anisotropy.clamp(-1.0, 1.0),
                            inst.anisotropy_rotation_rad,
                            inst.sheen_roughness.clamp(0.04, 1.0),
                            inst.height_scale.max(0.0),
                        ],
                        sheen_irid: [
                            eff_sheen_color[0].clamp(0.0, 1.0),
                            eff_sheen_color[1].clamp(0.0, 1.0),
                            eff_sheen_color[2].clamp(0.0, 1.0),
                            inst.iridescence.clamp(0.0, 1.0),
                        ],
                        irid_trans: [
                            inst.iridescence_ior.clamp(1.0, 2.5),
                            inst.iridescence_thickness_nm.clamp(100.0, 1200.0),
                            inst.transmission.clamp(0.0, 1.0),
                            inst.thickness.clamp(0.0, 10.0),
                        ],
                        attenuation: [
                            inst.attenuation_color[0].clamp(0.0, 1.0),
                            inst.attenuation_color[1].clamp(0.0, 1.0),
                            inst.attenuation_color[2].clamp(0.0, 1.0),
                            inst.attenuation_distance.max(1e-4),
                        ],
                        subsurface: [
                            inst.subsurface_color[0].clamp(0.0, 1.0),
                            inst.subsurface_color[1].clamp(0.0, 1.0),
                            inst.subsurface_color[2].clamp(0.0, 1.0),
                            inst.subsurface.clamp(0.0, 1.0),
                        ],
                        uv_params: [
                            inst.uv_offset[0],
                            inst.uv_offset[1],
                            inst.uv_scale[0],
                            inst.uv_scale[1],
                        ],
                        uv_rotation_rad: inst.uv_rotation_rad,
                        subsurface_radius: inst.subsurface_radius.max(0.0),
                        flags,
                        mode_bits,
                    };
                    let batch_key = GeoBatchKey {
                        mesh_id: inst.mesh_id,
                        tex_key,
                        double_sided: inst.double_sided,
                        wireframe: inst.wireframe,
                        cast_shadows: inst.cast_shadows,
                    };
                    let has_transmission =
                        inst.transmission > 0.001 && inst.metalness < 0.999;
                    let is_transparent = match inst.alpha_mode {
                        AlphaMode3D::Blend => true,
                        AlphaMode3D::Mask => has_transmission,
                        AlphaMode3D::Opaque => {
                            has_transmission
                                || inst.base_color[3] < 0.999
                                || mesh_has_alpha
                                || tex_has_alpha
                        }
                    };
                    if !is_transparent {
                        opaque_items.push((batch_key, gpu_inst));
                    } else {
                        let dx = inst.anchor_ecef[0] - cam.eye_ecef[0];
                        let dy = inst.anchor_ecef[1] - cam.eye_ecef[1];
                        let dz = inst.anchor_ecef[2] - cam.eye_ecef[2];
                        let dist_sq = dx * dx + dy * dy + dz * dz;
                        transparent_items.push((dist_sq, batch_key, gpu_inst));
                    }
                }

                opaque_items.sort_by_key(|(key, _)| *key);
                // Sort transparent instances back-to-front (largest distance from camera eye first).
                transparent_items.sort_by(|a, b| b.0.total_cmp(&a.0));
                staged_geo_instances.reserve(opaque_items.len() + transparent_items.len());

                let push_batches =
                    |items: Vec<(GeoBatchKey, GpuGeoInstance)>,
                     staged: &mut Vec<GpuGeoInstance>,
                     batches: &mut Vec<(GeoBatchKey, std::ops::Range<u32>)>| {
                        for (key, gpu_inst) in items {
                            let idx = staged.len() as u32;
                            staged.push(gpu_inst);
                            if let Some((last_key, range)) = batches.last_mut() {
                                if *last_key == key && range.end == idx {
                                    range.end = idx + 1;
                                    continue;
                                }
                            }
                            batches.push((key, idx..(idx + 1)));
                        }
                    };
                push_batches(
                    opaque_items,
                    &mut staged_geo_instances,
                    &mut geo_opaque_batches,
                );
                let sorted_transparent: Vec<(GeoBatchKey, GpuGeoInstance)> = transparent_items
                    .into_iter()
                    .map(|(_, key, gi)| (key, gi))
                    .collect();
                push_batches(
                    sorted_transparent,
                    &mut staged_geo_instances,
                    &mut geo_transparent_batches,
                );
            }

            // Evict deleted/unreferenced geo meshes, geo textures, material bind groups, dynamic
            // meshes, and fallback scenes after a 32-frame grace window.
            const GEO_CACHE_EVICT_FRAMES: u64 = 32;
            self.geo_meshes
                .retain(|_, m| frame_idx.saturating_sub(m.last_used_seq) <= GEO_CACHE_EVICT_FRAMES);
            self.geo_textures
                .retain(|_, t| frame_idx.saturating_sub(t.last_used_seq) <= GEO_CACHE_EVICT_FRAMES);
            self.geo_material_bgs
                .retain(|_, (seq, _)| frame_idx.saturating_sub(*seq) <= GEO_CACHE_EVICT_FRAMES);
            self.dynamic_meshes
                .retain(|_, m| frame_idx.saturating_sub(m.last_used_seq) <= GEO_CACHE_EVICT_FRAMES);
            self.cached_fallback_frames
                .retain(|_, (seq, _)| frame_idx.saturating_sub(*seq) <= GEO_CACHE_EVICT_FRAMES);

            t_dyn = tp4.elapsed().as_secs_f64() * 1000.0;
        }

        if !staged_geo_instances.is_empty() {
            if staged_geo_instances.len() > self.geo_instance_capacity {
                let new_cap = staged_geo_instances.len().next_power_of_two().max(256);
                self.geo_instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("strata_3d_geo_instances_grown"),
                    size: (new_cap * std::mem::size_of::<GpuGeoInstance>()) as u64,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.geo_instance_capacity = new_cap;
                self.geo_object_bind_group =
                    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("strata_3d_geo_object_bg_grown"),
                        layout: &self.geo_object_bind_group_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: self.camera_buffer.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: self.geo_instance_buffer.as_entire_binding(),
                            },
                        ],
                    });
            }
            self.queue.write_buffer(
                &self.geo_instance_buffer,
                0,
                bytemuck::cast_slice(&staged_geo_instances),
            );
        }

        if !dynamic_draws.is_empty() {
            let stride = self.dynamic_uniform_stride as usize;
            if dynamic_draws.len() > self.dynamic_uniform_capacity {
                let new_cap = dynamic_draws.len().next_power_of_two().max(64);
                self.dynamic_uniform_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("strata_3d_dynamic_uniforms_grown"),
                    size: (new_cap * stride) as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.dynamic_uniform_capacity = new_cap;
                self.dynamic_bind_group =
                    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("strata_3d_dynamic_bg_grown"),
                        layout: &self.dynamic_bind_group_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: self.camera_buffer.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: &self.dynamic_uniform_buffer,
                                    offset: 0,
                                    size: std::num::NonZeroU64::new(std::mem::size_of::<
                                        GpuDynamicUniforms,
                                    >(
                                    )
                                        as u64),
                                }),
                            },
                        ],
                    });
            }
            let mut staged = vec![0u8; dynamic_draws.len() * stride];
            for (i, (_, anchor, color, unlit)) in dynamic_draws.iter().enumerate() {
                let (ax_hi, ax_lo) = split_f64_to_f32(anchor[0]);
                let (ay_hi, ay_lo) = split_f64_to_f32(anchor[1]);
                let (az_hi, az_lo) = split_f64_to_f32(anchor[2]);
                let dyn_u = GpuDynamicUniforms {
                    anchor_high: [ax_hi, ay_hi, az_hi, 0.0],
                    anchor_low: [ax_lo, ay_lo, az_lo, 0.0],
                    color: *color,
                    dyn_meta: [u32::from(*unlit), 0, 0, 0],
                };
                let bytes = bytemuck::bytes_of(&dyn_u);
                staged[i * stride..i * stride + bytes.len()].copy_from_slice(bytes);
            }
            self.queue
                .write_buffer(&self.dynamic_uniform_buffer, 0, &staged);
        }

        let mut particle_draws: Vec<(u32, Option<u64>)> = Vec::new();
        if let Some(frame) = terrain_frame_opt.as_ref() {
            if !frame.particle_layers.is_empty() {
                for tex in frame.particle_textures.iter() {
                    if tex.width == 0
                        || tex.height == 0
                        || tex.rgba8.len() < (tex.width as usize) * (tex.height as usize) * 4
                    {
                        continue;
                    }
                    let need_upload = match self.particle_textures.get(&tex.id) {
                        Some(cached) => {
                            cached.revision != tex.revision
                                || cached.width != tex.width
                                || cached.height != tex.height
                        }
                        None => true,
                    };
                    if need_upload {
                        let gpu_tex = self.device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("strata_3d_particle_sprite_tex"),
                            size: wgpu::Extent3d {
                                width: tex.width,
                                height: tex.height,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING
                                | wgpu::TextureUsages::COPY_DST,
                            view_formats: &[],
                        });
                        self.queue.write_texture(
                            wgpu::TexelCopyTextureInfo {
                                texture: &gpu_tex,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::All,
                            },
                            &tex.rgba8[..(tex.width as usize) * (tex.height as usize) * 4],
                            wgpu::TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(tex.width * 4),
                                rows_per_image: Some(tex.height),
                            },
                            wgpu::Extent3d {
                                width: tex.width,
                                height: tex.height,
                                depth_or_array_layers: 1,
                            },
                        );
                        let view = gpu_tex.create_view(&Default::default());
                        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("strata_3d_particle_sprite_bg"),
                            layout: &self.particle_tex_bgl,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::TextureView(&view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::Sampler(
                                        &self.particle_sampler,
                                    ),
                                },
                            ],
                        });
                        self.particle_textures.insert(
                            tex.id,
                            CachedParticleTexture {
                                revision: tex.revision,
                                width: tex.width,
                                height: tex.height,
                                _texture: gpu_tex,
                                bind_group: bg,
                            },
                        );
                    }
                }

                let norm3 = |v: [f32; 3], fallback: [f32; 3]| -> [f32; 3] {
                    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    if l > 1e-6 {
                        [v[0] / l, v[1] / l, v[2] / l]
                    } else {
                        fallback
                    }
                };
                let cam_right = norm3(
                    [cam.view_rot[0][0], cam.view_rot[1][0], cam.view_rot[2][0]],
                    [1.0, 0.0, 0.0],
                );
                let cam_up = norm3(
                    [cam.view_rot[0][1], cam.view_rot[1][1], cam.view_rot[2][1]],
                    [0.0, 1.0, 0.0],
                );
                let meters_per_px_at_1m = 2.0 / (vp_h * cam.proj[1][1].abs().max(0.05));

                let active_layers: Vec<&RetainedParticleLayer> = frame
                    .particle_layers
                    .iter()
                    .filter(|l| l.particle_count > 0 && l.color[3] > 0.002)
                    .collect();
                if !active_layers.is_empty() {
                    let stride = self.particle_uniform_stride as usize;
                    if active_layers.len() > self.particle_uniform_capacity {
                        let new_cap = active_layers.len().next_power_of_two().max(16);
                        let u_size = std::mem::size_of::<GpuParticleLayerUniforms>() as u64;
                        self.particle_uniform_buffer =
                            self.device.create_buffer(&wgpu::BufferDescriptor {
                                label: Some("strata_3d_particle_uniforms_grown"),
                                size: (new_cap * stride) as u64,
                                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                                mapped_at_creation: false,
                            });
                        self.particle_uniform_capacity = new_cap;
                        self.particle_common_bind_group =
                            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                                label: Some("strata_3d_particle_common_bg_grown"),
                                layout: &self.particle_common_bgl,
                                entries: &[
                                    wgpu::BindGroupEntry {
                                        binding: 0,
                                        resource: self.camera_buffer.as_entire_binding(),
                                    },
                                    wgpu::BindGroupEntry {
                                        binding: 1,
                                        resource: wgpu::BindingResource::Buffer(
                                            wgpu::BufferBinding {
                                                buffer: &self.particle_uniform_buffer,
                                                offset: 0,
                                                size: std::num::NonZeroU64::new(u_size),
                                            },
                                        ),
                                    },
                                ],
                            });
                    }
                    let mut staged = vec![0u8; active_layers.len() * stride];
                    for (i, layer) in active_layers.iter().enumerate() {
                        let (sprite_mode, tex_id_opt) = match layer.sprite {
                            RetainedParticleSprite::Textured(tid) => (0u32, Some(tid)),
                            RetainedParticleSprite::ProceduralStreak => (1u32, None),
                            RetainedParticleSprite::ProceduralSnowflake => (2u32, None),
                            RetainedParticleSprite::ProceduralPellet => (3u32, None),
                            RetainedParticleSprite::ProceduralCurtain => (4u32, None),
                        };
                        let billboard_mode = match layer.billboard {
                            RetainedParticleBillboard::VelocityAligned => 0u32,
                            RetainedParticleBillboard::CameraFacing => 1u32,
                        };
                        let gpu_u = GpuParticleLayerUniforms {
                            basis_east: [
                                layer.basis_east[0],
                                layer.basis_east[1],
                                layer.basis_east[2],
                                layer.wrapped_phase[0],
                            ],
                            basis_north: [
                                layer.basis_north[0],
                                layer.basis_north[1],
                                layer.basis_north[2],
                                layer.wrapped_phase[1],
                            ],
                            basis_up: [
                                layer.basis_up[0],
                                layer.basis_up[1],
                                layer.basis_up[2],
                                layer.wrapped_phase[2],
                            ],
                            forward_bias: [
                                layer.forward_bias_world[0],
                                layer.forward_bias_world[1],
                                layer.forward_bias_world[2],
                                0.0,
                            ],
                            cam_right_mpx: [
                                cam_right[0],
                                cam_right[1],
                                cam_right[2],
                                meters_per_px_at_1m,
                            ],
                            cam_up_pad: [cam_up[0], cam_up[1], cam_up[2], 0.0],
                            altitude_bounds: layer.altitude_bounds,
                            volume_params: layer.volume_params,
                            motion_params: layer.motion_params,
                            size_params: layer.size_params,
                            flutter_clamp: layer.flutter_clamp,
                            color: layer.color,
                            meta: [
                                sprite_mode,
                                billboard_mode,
                                layer.seed,
                                layer.particle_count,
                            ],
                        };
                        let bytes = bytemuck::bytes_of(&gpu_u);
                        staged[i * stride..i * stride + bytes.len()].copy_from_slice(bytes);
                        particle_draws.push((layer.particle_count, tex_id_opt));
                    }
                    self.queue
                        .write_buffer(&self.particle_uniform_buffer, 0, &staged);
                }
            }
        }

        // 2b. Upload retained `PrimitiveTopology::LineList` batches and stage RTE anchor offsets.
        let mut line_opaque_draws: Vec<(u64, u32)> = Vec::new();
        let mut line_alpha_draws: Vec<(u64, u32)> = Vec::new();
        let mut line_overlay_draws: Vec<(u64, u32)> = Vec::new();
        if let Some(frame) = terrain_frame_opt.as_ref() {
            if !frame.line_batches.is_empty() {
                let mut active_lines: Vec<(&RetainedLineBatch, u32)> = Vec::new();
                for batch in frame.line_batches.iter() {
                    if batch.vertices.len() < 2 {
                        continue;
                    }
                    let usable_verts = (batch.vertices.len() & !1) as u32;
                    let needs_upload = self
                        .line_batches
                        .get(&batch.id)
                        .map(|c| c.revision != batch.revision || c.vertex_count != usable_verts)
                        .unwrap_or(true);
                    if needs_upload {
                        let byte_len = (usable_verts as usize
                            * std::mem::size_of::<RetainedLineVertex>())
                            as u64;
                        let vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("strata_3d_line_batch_vb"),
                            size: byte_len.max(4),
                            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        self.queue.write_buffer(
                            &vbuf,
                            0,
                            bytemuck::cast_slice(&batch.vertices[..usable_verts as usize]),
                        );
                        self.line_batches.insert(
                            batch.id,
                            CachedLineBatch {
                                revision: batch.revision,
                                vbuf,
                                vertex_count: usable_verts,
                                last_used_seq: frame_idx,
                            },
                        );
                    } else if let Some(cached) = self.line_batches.get_mut(&batch.id) {
                        cached.last_used_seq = frame_idx;
                    }
                    active_lines.push((batch, usable_verts));
                }
                if !active_lines.is_empty() {
                    let stride = self.line_uniform_stride as usize;
                    if active_lines.len() > self.line_uniform_capacity {
                        self.line_uniform_capacity = active_lines.len().next_power_of_two();
                        self.line_uniform_buffer =
                            self.device.create_buffer(&wgpu::BufferDescriptor {
                                label: Some("strata_3d_line_uniforms_grown"),
                                size: (self.line_uniform_capacity * stride) as u64,
                                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                                mapped_at_creation: false,
                            });
                        self.line_bind_group =
                            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                                label: Some("strata_3d_line_bg_grown"),
                                layout: &self.line_bind_group_layout,
                                entries: &[
                                    wgpu::BindGroupEntry {
                                        binding: 0,
                                        resource: self.camera_buffer.as_entire_binding(),
                                    },
                                    wgpu::BindGroupEntry {
                                        binding: 1,
                                        resource: wgpu::BindingResource::Buffer(
                                            wgpu::BufferBinding {
                                                buffer: &self.line_uniform_buffer,
                                                offset: 0,
                                                size: std::num::NonZeroU64::new(
                                                    std::mem::size_of::<GpuLineUniforms>() as u64,
                                                ),
                                            },
                                        ),
                                    },
                                ],
                            });
                    }
                    let mut staged = vec![0u8; active_lines.len() * stride];
                    for (i, (batch, _)) in active_lines.iter().enumerate() {
                        let u = GpuLineUniforms {
                            anchor_rel_eye: [
                                (batch.anchor_ecef[0] - cam.eye_ecef[0]) as f32,
                                (batch.anchor_ecef[1] - cam.eye_ecef[1]) as f32,
                                (batch.anchor_ecef[2] - cam.eye_ecef[2]) as f32,
                                0.0,
                            ],
                        };
                        let bytes = bytemuck::bytes_of(&u);
                        staged[i * stride..i * stride + bytes.len()].copy_from_slice(bytes);
                        let offset = (i as u32) * self.line_uniform_stride;
                        if !batch.depth_test {
                            line_overlay_draws.push((batch.id, offset));
                        } else if batch.opaque {
                            line_opaque_draws.push((batch.id, offset));
                        } else {
                            line_alpha_draws.push((batch.id, offset));
                        }
                    }
                    self.queue
                        .write_buffer(&self.line_uniform_buffer, 0, &staged);
                }
            }
            if frame_idx.is_multiple_of(256) && self.line_batches.len() > 64 {
                self.line_batches
                    .retain(|_, v| frame_idx.saturating_sub(v.last_used_seq) < 256);
            }
        }

        // 2c. Compile & stage custom `Material3D::Shader` WGSL draws (graceful PBR fallback on failure).
        let mut custom_shader_draws: Vec<(u64, u64, u32)> = Vec::new();
        let mut custom_shader_handled_mesh_ids: HashSet<u64> = HashSet::new();
        if used_fallback_scene_meshes {
            let mut staged_uniforms: Vec<(u64, u64, GpuCustomShaderUniforms)> = Vec::new();
            for (mesh_idx, mesh) in scene.meshes.iter().enumerate() {
                let Material3D::Shader {
                    vertex_shader,
                    fragment_shader,
                    uniforms,
                    ..
                } = &mesh.material
                else {
                    continue;
                };
                let vs_wgsl = match vertex_shader {
                    Some(ShaderSource::Wgsl(s)) => Some(s.as_str()),
                    _ => None,
                };
                let fs_wgsl = match fragment_shader {
                    Some(ShaderSource::Wgsl(s)) => Some(s.as_str()),
                    _ => None,
                };
                let combined_wgsl = match (vs_wgsl, fs_wgsl) {
                    (Some(vs), Some(fs)) if vs == fs => vs.to_string(),
                    (Some(vs), Some(fs)) => format!("{vs}\n{fs}"),
                    (Some(vs), None) if vs.contains("@fragment") => vs.to_string(),
                    (None, Some(fs)) if fs.contains("@vertex") => fs.to_string(),
                    (None, Some(fs)) => format!("{CUSTOM_SHADER_WGSL_VS_PRELUDE}\n{fs}"),
                    _ => continue,
                };
                let source_hash = hash_bytes64(combined_wgsl.as_bytes());
                if !self.ensure_custom_shader_pipeline(source_hash, &combined_wgsl) {
                    continue;
                }
                let mesh_key =
                    hash_mesh_geometry(&mesh.geometry, crate::texture3d::UvTransform::IDENTITY);
                if !self.custom_shader_meshes.contains_key(&mesh_key) {
                    let Some((rte_verts, inds)) = mesh3d_geometry_to_rte(
                        &mesh.geometry,
                        crate::texture3d::UvTransform::IDENTITY,
                    ) else {
                        continue;
                    };
                    if inds.is_empty() {
                        continue;
                    }
                    let cverts: Vec<GpuCustomShaderVertex> = rte_verts
                        .iter()
                        .map(|v| GpuCustomShaderVertex {
                            position: v.position(),
                            normal: v.normal(),
                            uv: v.uv(),
                        })
                        .collect();
                    let vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("strata_3d_custom_shader_vb"),
                        size: (cverts.len() * std::mem::size_of::<GpuCustomShaderVertex>()) as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.queue
                        .write_buffer(&vbuf, 0, bytemuck::cast_slice(&cverts));
                    let ibuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("strata_3d_custom_shader_ib"),
                        size: (inds.len() * 4) as u64,
                        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.queue
                        .write_buffer(&ibuf, 0, bytemuck::cast_slice(&inds));
                    self.custom_shader_meshes.insert(
                        mesh_key,
                        CachedCustomShaderMesh {
                            vbuf,
                            ibuf,
                            index_count: inds.len() as u32,
                            last_used_seq: frame_idx,
                        },
                    );
                } else if let Some(cached) = self.custom_shader_meshes.get_mut(&mesh_key) {
                    cached.last_used_seq = frame_idx;
                }
                let model_cols =
                    transform3d_model_cols(mesh.transform.rotation, mesh.transform.scale);
                let rel_x = (mesh.transform.position[0] as f64 - cam.eye_ecef[0]) as f32;
                let rel_y = (mesh.transform.position[1] as f64 - cam.eye_ecef[1]) as f32;
                let rel_z = (mesh.transform.position[2] as f64 - cam.eye_ecef[2]) as f32;
                let mut custom_f32 = [[0.0f32; 4]; 16];
                for (ui, (_, &val)) in uniforms.iter().take(64).enumerate() {
                    custom_f32[ui / 4][ui % 4] = val;
                }
                let gpu_u = GpuCustomShaderUniforms {
                    view_proj_rte: cam.view_proj_rte,
                    model_col0: [model_cols[0][0], model_cols[0][1], model_cols[0][2], rel_x],
                    model_col1: [model_cols[1][0], model_cols[1][1], model_cols[1][2], rel_y],
                    model_col2: [model_cols[2][0], model_cols[2][1], model_cols[2][2], rel_z],
                    eye_time: [
                        cam.eye_ecef[0] as f32,
                        cam.eye_ecef[1] as f32,
                        cam.eye_ecef[2] as f32,
                        cam.time_s,
                    ],
                    sun_dir: [
                        cam.sun_dir[0],
                        cam.sun_dir[1],
                        cam.sun_dir[2],
                        uniforms.len().min(64) as f32,
                    ],
                    custom_f32,
                };
                staged_uniforms.push((source_hash, mesh_key, gpu_u));
                custom_shader_handled_mesh_ids
                    .insert(0xD800_0000_0000_0000u64 | (mesh_idx as u64 + 1));
            }
            if !staged_uniforms.is_empty() {
                let stride = self.custom_shader_uniform_stride as usize;
                if staged_uniforms.len() > self.custom_shader_uniform_capacity {
                    self.custom_shader_uniform_capacity = staged_uniforms.len().next_power_of_two();
                    self.custom_shader_uniform_buffer =
                        self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("strata_3d_custom_shader_uniforms_grown"),
                            size: (self.custom_shader_uniform_capacity * stride) as u64,
                            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                    self.custom_shader_bind_group =
                        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("strata_3d_custom_shader_bg_grown"),
                            layout: &self.custom_shader_bgl,
                            entries: &[wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: &self.custom_shader_uniform_buffer,
                                    offset: 0,
                                    size: std::num::NonZeroU64::new(std::mem::size_of::<
                                        GpuCustomShaderUniforms,
                                    >(
                                    )
                                        as u64),
                                }),
                            }],
                        });
                }
                let mut staged = vec![0u8; staged_uniforms.len() * stride];
                for (i, (sh_hash, mesh_key, u)) in staged_uniforms.iter().enumerate() {
                    let bytes = bytemuck::bytes_of(u);
                    staged[i * stride..i * stride + bytes.len()].copy_from_slice(bytes);
                    custom_shader_draws.push((
                        *sh_hash,
                        *mesh_key,
                        (i as u32) * self.custom_shader_uniform_stride,
                    ));
                }
                self.queue
                    .write_buffer(&self.custom_shader_uniform_buffer, 0, &staged);
            }
            if frame_idx.is_multiple_of(256) && self.custom_shader_meshes.len() > 64 {
                self.custom_shader_meshes
                    .retain(|_, v| frame_idx.saturating_sub(v.last_used_seq) < 256);
            }
        }

        // 2d. Rasterize `Scene3D::overlay` (if present) into a cached GPU RGBA texture bind group.
        let scene_overlay_bg = self.prepare_scene_overlay_3d(scene, vp_w_u32, vp_h_u32);

        let ocean_opt = terrain_frame_opt.as_ref().and_then(|f| f.ocean.as_deref());
        self.sync_shadow_and_ocean_resources(shadows_active, cam.shadow_map_size, ocean_opt);

        let topology_batches: Vec<(wgpu::Buffer, u32, std::ops::Range<u32>)> = terrain_batches
            .into_iter()
            .filter_map(|((g, s), range)| {
                let (buf, cnt) = self.ensure_topology(g, s);
                if cnt > 0 && !range.is_empty() {
                    Some((buf, cnt, range))
                } else {
                    None
                }
            })
            .collect();
        let shadow_topology_batches: Vec<(wgpu::Buffer, u32, std::ops::Range<u32>)> =
            shadow_terrain_batches
                .into_iter()
                .filter_map(|((g, s), range)| {
                    let (buf, cnt) = self.ensure_topology(g, s);
                    if cnt > 0 && !range.is_empty() {
                        Some((buf, cnt, range))
                    } else {
                        None
                    }
                })
                .collect();
        let tw_safe = target_width.max(1);
        let th_safe = target_height.max(1);
        let depth_view = self.ensure_depth_view(tw_safe, th_safe);
        let msaa_color_view = if self.sample_count > 1 {
            Some(self.ensure_msaa_color_view(tw_safe, th_safe))
        } else {
            None
        };
        // Never resolve a fullscreen MSAA attachment directly over a 1x `target_view` that
        // already contains 2D UI pixels: resolve into a 1x intermediate texture and blit
        // scissored strictly to `viewport` onto `target_view` with `LoadOp::Load`.
        let preserve_via_msaa_blit = self.sample_count > 1 && !clear_color_target;
        let msaa_resolve_pair = if preserve_via_msaa_blit {
            Some(self.ensure_msaa_resolve_target(tw_safe, th_safe))
        } else {
            None
        };

        // Low-level GPU extensions (compute + shadow/opaque/water/transparent draws) attached to the scene.
        let gpu_extensions: Vec<crate::gpu_ext::SharedGpuExtension> = scene
            .retained_handle()
            .map(|h| h.gpu_extensions())
            .unwrap_or_default();
        let ext_active = !gpu_extensions.is_empty() && self.depth_texture.is_some();
        let build_terrain_water_mask = ext_active && !topology_batches.is_empty();
        let mut ext_dt_s = 0.0f32;
        if ext_active {
            self.ensure_scene_depth_copy(tw_safe, th_safe);
            if build_terrain_water_mask {
                self.ensure_terrain_water_mask(tw_safe, th_safe);
            }
            if self.sample_count > 1 {
                self.ensure_depth_resolve_bg(tw_safe, th_safe, &depth_view);
            }
            let now = std::time::Instant::now();
            ext_dt_s = self
                .ext_last_instant
                .map(|l| now.duration_since(l).as_secs_f32())
                .unwrap_or(0.0)
                .clamp(0.0, 0.25);
            self.ext_last_instant = Some(now);
        }

        let clear_op = if !clear_color_target && !preserve_via_msaa_blit {
            wgpu::LoadOp::Load
        } else if multi_viewport_mode && !preserve_via_msaa_blit {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            match cam.background {
                Background3D::Transparent => wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                Background3D::Solid(c) => wgpu::LoadOp::Clear(wgpu::Color {
                    r: c.r() as f64,
                    g: c.g() as f64,
                    b: c.b() as f64,
                    a: c.a() as f64,
                }),
                Background3D::VerticalGradient { .. } => wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            }
        };

        let tp_pass = std::time::Instant::now();
        let ts_slot = self
            .timestamp_profiler
            .as_mut()
            .and_then(|p| p.acquire_idle_slot(&self.device));
        let mut owned_encoder = if external_encoder.is_none() {
            Some(
                self.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("strata_3d_render_encoder"),
                    }),
            )
        } else {
            None
        };
        let encoder: &mut wgpu::CommandEncoder = match external_encoder {
            Some(ext) => ext,
            None => owned_encoder.as_mut().unwrap(),
        };

        let terrain_mask_view = if build_terrain_water_mask {
            self.terrain_water_mask.as_ref().map(|(_, _, _, v)| v)
        } else {
            None
        };
        let ext_ctx = if ext_active {
            Some(crate::gpu_ext::GpuExtensionFrameCtx {
                device_key: self.device_key.clone(),
                device: &self.device,
                queue: &self.queue,
                color_format: self.color_format,
                depth_format: wgpu::TextureFormat::Depth32Float,
                sample_count: self.sample_count,
                camera_buffer: &self.camera_buffer,
                camera: &cam,
                viewport_size: [vp_w, vp_h],
                target_size: [tw_safe, th_safe],
                frame_index: frame_idx,
                dt_s: ext_dt_s,
                scene_depth_view: self.scene_depth_copy.as_ref().map(|(_, _, _, v)| v),
                shadow_map_view: if shadows_active {
                    self.shadow_target.as_ref().map(|(_, _, v)| v)
                } else {
                    None
                },
                shadow_sampler: &self.shadow_sampler,
                land_mask_view: &self.env_state.land_mask_view,
                terrain_water_mask_view: terrain_mask_view,
            })
        } else {
            None
        };
        let ext_opaque_ctx = if ext_active {
            Some(crate::gpu_ext::GpuExtensionFrameCtx {
                device_key: self.device_key.clone(),
                device: &self.device,
                queue: &self.queue,
                color_format: self.color_format,
                depth_format: wgpu::TextureFormat::Depth32Float,
                sample_count: self.sample_count,
                camera_buffer: &self.camera_buffer,
                camera: &cam,
                viewport_size: [vp_w, vp_h],
                target_size: [tw_safe, th_safe],
                frame_index: frame_idx,
                dt_s: ext_dt_s,
                scene_depth_view: None,
                shadow_map_view: if shadows_active {
                    self.shadow_target.as_ref().map(|(_, _, v)| v)
                } else {
                    None
                },
                shadow_sampler: &self.shadow_sampler,
                land_mask_view: &self.env_state.land_mask_view,
                terrain_water_mask_view: terrain_mask_view,
            })
        } else {
            None
        };
        if let Some(ref ctx) = ext_ctx {
            for ext in &gpu_extensions {
                if let Ok(mut g) = ext.lock() {
                    g.encode_compute(ctx, encoder);
                }
            }
        }

        // Opt-in directional shadow map pass for 2.5D mountains, opaque 3D objects, & shadow extensions.
        let mut wrote_shadow_ts = false;
        let has_geo_shadow_casters = geo_opaque_batches.iter().any(|(k, _)| k.cast_shadows);
        let has_ext_shadow_casters = gpu_extensions
            .iter()
            .any(|e| e.lock().map(|g| g.casts_shadows()).unwrap_or(false));
        let any_ext_animating = gpu_extensions
            .iter()
            .any(|e| e.lock().map(|g| g.is_animating()).unwrap_or(false));
        // A shadow map is a pure function of the light frustum and the caster set. When the
        // camera, sun, tiles and shadow-casting objects are bit-identical to the previous
        // frame (and no animated extension casts shadows), reuse the stored depth map (0.00 ms).
        let shadow_sig = if shadows_active && !(has_ext_shadow_casters && any_ext_animating) {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            terrain_inst_sig.hash(&mut h);
            has_ext_shadow_casters.hash(&mut h);
            for col in shadow_frustum.light_vp_rte.iter() {
                for v in col.iter() {
                    v.to_bits().hash(&mut h);
                }
            }
            shadow_frustum.shadow_radius_m.to_bits().hash(&mut h);
            cam.shadow_map_size.hash(&mut h);
            for (key, range) in &geo_opaque_batches {
                if !key.cast_shadows {
                    continue;
                }
                key.mesh_id.hash(&mut h);
                range.start.hash(&mut h);
                range.end.hash(&mut h);
                if let Some(slice) =
                    staged_geo_instances.get(range.start as usize..range.end as usize)
                {
                    hash_bytes64(bytemuck::cast_slice(slice)).hash(&mut h);
                }
                self.geo_meshes
                    .get(&key.mesh_id)
                    .map(|m| m.revision)
                    .hash(&mut h);
            }
            Some(h.finish())
        } else {
            None
        };
        let shadow_cached = shadow_sig.is_some() && self.shadow_cache_sig == shadow_sig;
        if shadows_active
            && !shadow_cached
            && (draw_count > 0 || has_geo_shadow_casters || has_ext_shadow_casters)
        {
            self.shadow_cache_sig = shadow_sig;
            if let Some((_, _, ref shadow_view)) = self.shadow_target {
                let shadow_ts = ts_slot.and_then(|slot_idx| {
                    self.timestamp_profiler.as_ref().map(|p| {
                        wrote_shadow_ts = true;
                        wgpu::RenderPassTimestampWrites {
                            query_set: &p.slots[slot_idx].query_set,
                            beginning_of_pass_write_index: Some(0),
                            end_of_pass_write_index: Some(1),
                        }
                    })
                });
                let mut spass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_3d_shadow_pass"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: shadow_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: shadow_ts,
                    occlusion_query_set: None,
                });
                if !shadow_topology_batches.is_empty() {
                    spass.set_pipeline(&self.terrain_shadow_pipeline);
                    spass.set_bind_group(0, &self.terrain_bind_group, &[]);
                    for (idx_buf, idx_count, range) in &shadow_topology_batches {
                        spass.set_index_buffer(idx_buf.slice(..), wgpu::IndexFormat::Uint32);
                        spass.draw_indexed(0..*idx_count, 0, range.clone());
                    }
                }
                if has_geo_shadow_casters {
                    spass.set_pipeline(&self.geo_shadow_pipeline);
                    spass.set_bind_group(0, &self.geo_object_bind_group, &[]);
                    for (key, range) in &geo_opaque_batches {
                        if !key.cast_shadows {
                            continue;
                        }
                        let Some(gpu_mesh) = self.geo_meshes.get(&key.mesh_id) else {
                            continue;
                        };
                        spass.set_vertex_buffer(0, gpu_mesh.vbuf.slice(..));
                        spass.set_index_buffer(gpu_mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                        spass.draw_indexed(0..gpu_mesh.index_count, 0, range.clone());
                    }
                }
                if has_ext_shadow_casters {
                    let shadow_ctx = crate::gpu_ext::GpuExtensionShadowCtx {
                        device_key: self.device_key.clone(),
                        device: &self.device,
                        queue: &self.queue,
                        depth_format: wgpu::TextureFormat::Depth32Float,
                        shadow_map_size: cam.shadow_map_size.clamp(512, 4096),
                        light_view_proj_rte: shadow_frustum.light_vp_rte,
                        shadow_radius_m: shadow_frustum.shadow_radius_m,
                        camera_buffer: &self.camera_buffer,
                        camera: &cam,
                        frame_index: frame_idx,
                    };
                    for ext in &gpu_extensions {
                        if let Ok(mut g) = ext.lock() {
                            if g.casts_shadows() {
                                g.render_shadow(&shadow_ctx, &mut spass);
                            }
                        }
                    }
                }
            }
        }

        if build_terrain_water_mask {
            if let (Some((_, _, _, mask_view)), Some((_, _, _, scratch_depth_view))) = (
                self.terrain_water_mask.as_ref(),
                self.scene_depth_copy.as_ref(),
            ) {
                let mut mpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_3d_terrain_water_mask_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: mask_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: scratch_depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                if let Some([vx, vy, vw, vh]) = viewport {
                    let x = vx.max(0.0).min((target_width.saturating_sub(1)) as f32);
                    let y = vy.max(0.0).min((target_height.saturating_sub(1)) as f32);
                    let max_w = (target_width as f32 - x).max(1.0);
                    let max_h = (target_height as f32 - y).max(1.0);
                    let w = vw.max(1.0).min(max_w);
                    let h = vh.max(1.0).min(max_h);
                    let xi = (x.floor() as u32).min(target_width.saturating_sub(1));
                    let yi = (y.floor() as u32).min(target_height.saturating_sub(1));
                    let wi = (w.round() as u32)
                        .max(1)
                        .min(target_width.saturating_sub(xi).max(1));
                    let hi = (h.round() as u32)
                        .max(1)
                        .min(target_height.saturating_sub(yi).max(1));
                    mpass.set_viewport(x, y, w, h, 0.0, 1.0);
                    mpass.set_scissor_rect(xi, yi, wi, hi);
                }
                mpass.set_pipeline(&self.terrain_water_mask_pipeline);
                mpass.set_bind_group(0, &self.terrain_bind_group, &[]);
                mpass.set_bind_group(1, &self.shadow_ocean_bind_group, &[]);
                for (idx_buf, idx_count, range) in &topology_batches {
                    mpass.set_index_buffer(idx_buf.slice(..), wgpu::IndexFormat::Uint32);
                    mpass.draw_indexed(0..*idx_count, 0, range.clone());
                }
            }
        }

        {
            let main_ts = ts_slot.and_then(|slot_idx| {
                self.timestamp_profiler
                    .as_ref()
                    .map(|p| wgpu::RenderPassTimestampWrites {
                        query_set: &p.slots[slot_idx].query_set,
                        beginning_of_pass_write_index: Some(2),
                        end_of_pass_write_index: if ext_active { None } else { Some(3) },
                    })
            });
            let active_color_view = msaa_color_view.as_ref().unwrap_or(target_view);
            let resolve_dest_view = msaa_resolve_pair
                .as_ref()
                .map(|(v, _)| v)
                .unwrap_or(target_view);
            let main_resolve_target = if self.sample_count > 1 && !ext_active {
                Some(resolve_dest_view)
            } else {
                None
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_3d_main_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: active_color_view,
                    resolve_target: main_resolve_target,
                    ops: wgpu::Operations {
                        load: clear_op,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: if ext_active {
                            wgpu::StoreOp::Store
                        } else {
                            wgpu::StoreOp::Discard
                        },
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: main_ts,
                occlusion_query_set: None,
            });

            let apply_viewport = |pass: &mut wgpu::RenderPass<'_>| {
                if let Some([vx, vy, vw, vh]) = viewport {
                    let x = vx.max(0.0).min((target_width.saturating_sub(1)) as f32);
                    let y = vy.max(0.0).min((target_height.saturating_sub(1)) as f32);
                    let max_w = (target_width as f32 - x).max(1.0);
                    let max_h = (target_height as f32 - y).max(1.0);
                    let w = vw.max(1.0).min(max_w);
                    let h = vh.max(1.0).min(max_h);
                    let xi = (x.floor() as u32).min(target_width.saturating_sub(1));
                    let yi = (y.floor() as u32).min(target_height.saturating_sub(1));
                    let wi = (w.round() as u32)
                        .max(1)
                        .min(target_width.saturating_sub(xi).max(1));
                    let hi = (h.round() as u32)
                        .max(1)
                        .min(target_height.saturating_sub(yi).max(1));
                    pass.set_viewport(x, y, w, h, 0.0, 1.0);
                    pass.set_scissor_rect(xi, yi, wi, hi);
                }
            };
            apply_viewport(&mut pass);

            let terrain_first = draw_count > 0
                && all_terrain_opaque
                && !matches!(cam.background, Background3D::Transparent);

            if terrain_first && !topology_batches.is_empty() {
                pass.set_pipeline(&self.terrain_opaque_pipeline);
                pass.set_bind_group(0, &self.terrain_bind_group, &[]);
                pass.set_bind_group(1, &self.shadow_ocean_bind_group, &[]);
                for (idx_buf, idx_count, range) in &topology_batches {
                    pass.set_index_buffer(idx_buf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*idx_count, 0, range.clone());
                }
            }

            let need_scissored_solid_bg = (multi_viewport_mode || !clear_color_target)
                && matches!(cam.background, Background3D::Solid(_));
            if need_scissored_solid_bg
                || matches!(cam.background, Background3D::VerticalGradient { .. })
                || cam.stars_visible
                || cam.sun_visible
                || cam.moon_visible
                || cam.realistic_25d_sky > 0.001
            {
                let grad_opaque = match cam.background {
                    Background3D::VerticalGradient { top, bottom } => {
                        (multi_viewport_mode || !clear_color_target)
                            && top.a() >= 0.999
                            && bottom.a() >= 0.999
                    }
                    Background3D::Solid(c) => c.a() >= 0.999,
                    Background3D::Transparent => false,
                };
                let sky_opaque = grad_opaque
                    || cam.stars_visible
                    || cam.sun_visible
                    || cam.moon_visible
                    || cam.realistic_25d_sky > 0.001;
                pass.set_pipeline(if sky_opaque {
                    &self.sky_opaque_pipeline
                } else {
                    &self.sky_pipeline
                });
                pass.set_bind_group(0, &self.sky_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }

            if cam.stars_visible
                && cam.stars_intensity > 0.001
                && self.env_state.star_count > 0
                && (cam.local_25d_blend < 0.85 || cam.night_stars_25d > 0.001)
            {
                pass.set_pipeline(&self.star_pipeline);
                pass.set_bind_group(0, &self.star_bind_group, &[]);
                pass.draw(0..6, 0..self.env_state.star_count);
            }

            if !terrain_first && !topology_batches.is_empty() {
                pass.set_pipeline(&self.terrain_pipeline);
                pass.set_bind_group(0, &self.terrain_bind_group, &[]);
                pass.set_bind_group(1, &self.shadow_ocean_bind_group, &[]);
                for (idx_buf, idx_count, range) in &topology_batches {
                    pass.set_index_buffer(idx_buf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*idx_count, 0, range.clone());
                }
            }

            if !geo_opaque_batches.is_empty() {
                pass.set_bind_group(0, &self.geo_object_bind_group, &[]);
                pass.set_bind_group(1, &self.shadow_ocean_bind_group, &[]);
                for (key, range) in &geo_opaque_batches {
                    if custom_shader_handled_mesh_ids.contains(&key.mesh_id) {
                        continue;
                    }
                    let Some(gpu_mesh) = self.geo_meshes.get(&key.mesh_id) else {
                        continue;
                    };
                    pass.set_pipeline(self.select_geo_pipeline(
                        false,
                        key.double_sided,
                        key.wireframe,
                    ));
                    pass.set_bind_group(2, self.geo_material_bg(&key.tex_key), &[]);
                    pass.set_vertex_buffer(0, gpu_mesh.vbuf.slice(..));
                    pass.set_index_buffer(gpu_mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..gpu_mesh.index_count, 0, range.clone());
                }
            }

            if !custom_shader_draws.is_empty() {
                for &(sh_hash, mesh_key, dyn_offset) in &custom_shader_draws {
                    let Some(Some(pipeline)) = self
                        .custom_shader_pipelines
                        .get(&(sh_hash, self.sample_count))
                    else {
                        continue;
                    };
                    let Some(mesh) = self.custom_shader_meshes.get(&mesh_key) else {
                        continue;
                    };
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &self.custom_shader_bind_group, &[dyn_offset]);
                    pass.set_vertex_buffer(0, mesh.vbuf.slice(..));
                    pass.set_index_buffer(mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.index_count, 0, 0..1);
                }
            }

            if !line_opaque_draws.is_empty() {
                pass.set_pipeline(&self.line_opaque_depth_pipeline);
                for &(batch_id, dyn_offset) in &line_opaque_draws {
                    let Some(batch) = self.line_batches.get(&batch_id) else {
                        continue;
                    };
                    pass.set_bind_group(0, &self.line_bind_group, &[dyn_offset]);
                    pass.set_vertex_buffer(0, batch.vbuf.slice(..));
                    pass.draw(0..batch.vertex_count, 0..1);
                }
            }

            // Extension opaque geometry writes into the opaque depth buffer BEFORE the depth snapshot copy.
            if let Some(ref octx) = ext_opaque_ctx {
                for ext in &gpu_extensions {
                    if let Ok(mut g) = ext.lock() {
                        g.render_opaque(octx, &mut pass);
                    }
                }
            }

            if let Some(ref ctx) = ext_ctx {
                // End the opaque pass, snapshot (or MSAA-resolve) its depth so water can read the
                // true seabed / hull / custom-opaque distance, then continue drawing with `LoadOp::Load`.
                drop(pass);
                if self.sample_count > 1 {
                    if let (Some((_, _, _, dst_view)), Some((_, _, resolve_bg))) = (
                        self.scene_depth_copy.as_ref(),
                        self.depth_resolve_bg.as_ref(),
                    ) {
                        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("strata_3d_msaa_depth_resolve_pass"),
                            color_attachments: &[],
                            depth_stencil_attachment: Some(
                                wgpu::RenderPassDepthStencilAttachment {
                                    view: dst_view,
                                    depth_ops: Some(wgpu::Operations {
                                        load: wgpu::LoadOp::Clear(1.0),
                                        store: wgpu::StoreOp::Store,
                                    }),
                                    stencil_ops: None,
                                },
                            ),
                            timestamp_writes: None,
                            occlusion_query_set: None,
                        });
                        rpass.set_pipeline(&self.depth_resolve_pipeline);
                        rpass.set_bind_group(0, resolve_bg, &[]);
                        rpass.draw(0..3, 0..1);
                    }
                } else if let (Some(src), Some((cw, ch, dst, _))) =
                    (self.depth_texture.as_ref(), self.scene_depth_copy.as_ref())
                {
                    encoder.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: src,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::DepthOnly,
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: dst,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::DepthOnly,
                        },
                        wgpu::Extent3d {
                            width: *cw,
                            height: *ch,
                            depth_or_array_layers: 1,
                        },
                    );
                }
                let water_ts = ts_slot.and_then(|slot_idx| {
                    self.timestamp_profiler
                        .as_ref()
                        .map(|p| wgpu::RenderPassTimestampWrites {
                            query_set: &p.slots[slot_idx].query_set,
                            beginning_of_pass_write_index: None,
                            end_of_pass_write_index: Some(3),
                        })
                });
                let water_resolve_target = if self.sample_count > 1 {
                    Some(resolve_dest_view)
                } else {
                    None
                };
                pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_3d_water_transparent_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: active_color_view,
                        resolve_target: water_resolve_target,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: water_ts,
                    occlusion_query_set: None,
                });
                apply_viewport(&mut pass);
                for ext in &gpu_extensions {
                    if let Ok(mut g) = ext.lock() {
                        g.render_water(ctx, &mut pass);
                    }
                }
            }

            if (cam.cloud_layer_opacity > 0.004 || cam.local_cloud_opacity > 0.004)
                && self.cloud_index_count > 0
            {
                let eye_r2 = cam.eye_ecef[0] * cam.eye_ecef[0]
                    + cam.eye_ecef[1] * cam.eye_ecef[1]
                    + cam.eye_ecef[2] * cam.eye_ecef[2];
                let cloud_pl = if eye_r2 > 6_396_000.0 * 6_396_000.0 {
                    &self.cloud_pipeline
                } else if eye_r2 < 6_390_000.0 * 6_390_000.0 {
                    &self.cloud_inside_pipeline
                } else {
                    &self.cloud_twosided_pipeline
                };
                pass.set_pipeline(cloud_pl);
                pass.set_bind_group(0, &self.cloud_bind_group, &[]);
                pass.set_vertex_buffer(0, self.cloud_vbuf.slice(..));
                pass.set_index_buffer(self.cloud_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.cloud_index_count, 0, 0..1);
            }

            if !dynamic_draws.is_empty() {
                pass.set_pipeline(&self.dynamic_pipeline);
                for (i, (id, _, _, _)) in dynamic_draws.iter().enumerate() {
                    let Some(gpu_mesh) = self.dynamic_meshes.get(id) else {
                        continue;
                    };
                    let offset = (i as u32) * self.dynamic_uniform_stride;
                    pass.set_bind_group(0, &self.dynamic_bind_group, &[offset]);
                    pass.set_vertex_buffer(0, gpu_mesh.vbuf.slice(..));
                    pass.set_index_buffer(gpu_mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..gpu_mesh.index_count, 0, 0..1);
                }
            }

            if !geo_transparent_batches.is_empty() {
                pass.set_bind_group(0, &self.geo_object_bind_group, &[]);
                pass.set_bind_group(1, &self.shadow_ocean_bind_group, &[]);
                for (key, range) in &geo_transparent_batches {
                    if custom_shader_handled_mesh_ids.contains(&key.mesh_id) {
                        continue;
                    }
                    let Some(gpu_mesh) = self.geo_meshes.get(&key.mesh_id) else {
                        continue;
                    };
                    pass.set_pipeline(self.select_geo_pipeline(
                        true,
                        key.double_sided,
                        key.wireframe,
                    ));
                    pass.set_bind_group(2, self.geo_material_bg(&key.tex_key), &[]);
                    pass.set_vertex_buffer(0, gpu_mesh.vbuf.slice(..));
                    pass.set_index_buffer(gpu_mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..gpu_mesh.index_count, 0, range.clone());
                }
            }

            if let Some(ref ctx) = ext_ctx {
                for ext in &gpu_extensions {
                    if let Ok(mut g) = ext.lock() {
                        g.render_transparent(ctx, &mut pass);
                    }
                }
            }

            if !line_alpha_draws.is_empty() {
                pass.set_pipeline(&self.line_alpha_depth_pipeline);
                for &(batch_id, dyn_offset) in &line_alpha_draws {
                    let Some(batch) = self.line_batches.get(&batch_id) else {
                        continue;
                    };
                    pass.set_bind_group(0, &self.line_bind_group, &[dyn_offset]);
                    pass.set_vertex_buffer(0, batch.vbuf.slice(..));
                    pass.draw(0..batch.vertex_count, 0..1);
                }
            }

            if !line_overlay_draws.is_empty() {
                pass.set_pipeline(&self.line_overlay_no_depth_pipeline);
                for &(batch_id, dyn_offset) in &line_overlay_draws {
                    let Some(batch) = self.line_batches.get(&batch_id) else {
                        continue;
                    };
                    pass.set_bind_group(0, &self.line_bind_group, &[dyn_offset]);
                    pass.set_vertex_buffer(0, batch.vbuf.slice(..));
                    pass.draw(0..batch.vertex_count, 0..1);
                }
            }

            if !particle_draws.is_empty() {
                pass.set_pipeline(&self.particle_pipeline);
                for (i, (count, tex_id_opt)) in particle_draws.iter().enumerate() {
                    let offset = (i as u32) * self.particle_uniform_stride;
                    pass.set_bind_group(0, &self.particle_common_bind_group, &[offset]);
                    let tex_bg = tex_id_opt
                        .and_then(|tid| self.particle_textures.get(&tid))
                        .map(|c| &c.bind_group)
                        .unwrap_or(&self.particle_default_tex_bg);
                    pass.set_bind_group(1, tex_bg, &[]);
                    pass.draw(0..6, 0..*count);
                }
            }

            // Viewport-scoped `Scene3D::overlay` (`Overlay3D`: polylines, markers, circles, labels).
            if let Some(ref sc_ov_bg) = scene_overlay_bg {
                pass.set_pipeline(&self.overlay_main_pass_pipeline);
                pass.set_bind_group(0, sc_ov_bg, &[]);
                pass.draw(0..3, 0..1);
            }

            if let Some(ov_bg) = overlay_bind_group {
                if viewport.is_some() {
                    let tw = target_width.max(1);
                    let th = target_height.max(1);
                    pass.set_viewport(0.0, 0.0, tw as f32, th as f32, 0.0, 1.0);
                    pass.set_scissor_rect(0, 0, tw, th);
                }
                pass.set_pipeline(&self.overlay_main_pass_pipeline);
                pass.set_bind_group(0, ov_bg, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        if let Some((_, ref resolve_bg)) = msaa_resolve_pair {
            let mut bpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_3d_msaa_hybrid_blit_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if let Some([vx, vy, vw, vh]) = viewport {
                let x = vx.max(0.0).min((tw_safe.saturating_sub(1)) as f32);
                let y = vy.max(0.0).min((th_safe.saturating_sub(1)) as f32);
                let max_w = (tw_safe as f32 - x).max(1.0);
                let max_h = (th_safe as f32 - y).max(1.0);
                let w = vw.max(1.0).min(max_w);
                let h = vh.max(1.0).min(max_h);
                let xi = (x.floor() as u32).min(tw_safe.saturating_sub(1));
                let yi = (y.floor() as u32).min(th_safe.saturating_sub(1));
                let wi = (w.round() as u32)
                    .max(1)
                    .min(tw_safe.saturating_sub(xi).max(1));
                let hi = (h.round() as u32)
                    .max(1)
                    .min(th_safe.saturating_sub(yi).max(1));
                bpass.set_scissor_rect(xi, yi, wi, hi);
            }
            let blit_pipeline = if matches!(cam.background, Background3D::Transparent) {
                &self.overlay_pipeline
            } else {
                &self.scene_blit_pipeline
            };
            bpass.set_pipeline(blit_pipeline);
            bpass.set_bind_group(0, resolve_bg, &[]);
            bpass.draw(0..3, 0..1);
        }
        let tp_sub = std::time::Instant::now();
        if let (Some(slot_idx), Some(ref mut profiler)) =
            (ts_slot, self.timestamp_profiler.as_mut())
        {
            profiler.slots[slot_idx].wrote_shadow = wrote_shadow_ts;
            profiler.slots[slot_idx].wrote_main = true;
            profiler.resolve_and_copy(slot_idx, encoder);
        }
        let returned_ts_slot = if let Some(owned) = owned_encoder {
            self.queue.submit(Some(owned.finish()));
            self.finish_timestamp_slot(ts_slot);
            None
        } else {
            ts_slot
        };
        if perf {
            let tot = t_start.elapsed().as_secs_f64() * 1000.0;
            if tot > 3.0 {
                eprintln!(
                    "[perf] render_scene_to_view tot={:.2}ms (env={:.2} slab={:.2} atlas={:.2} inst={:.2} dyn={:.2} rec={:.2} sub={:.2})",
                    tot,
                    t_env,
                    t_slab,
                    t_atlas,
                    t_inst,
                    t_dyn,
                    tp_sub.duration_since(tp_pass).as_secs_f64() * 1000.0,
                    tp_sub.elapsed().as_secs_f64() * 1000.0
                );
            }
        }
        returned_ts_slot
    }

    fn record_overlay_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        overlay_bind_group: &wgpu::BindGroup,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("strata_2d_overlay_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.overlay_pipeline);
        pass.set_bind_group(0, overlay_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Composites a GPU 2D UI HUD overlay bind group on top of `target_view` (preserving alpha).
    pub fn composite_overlay_to_view(
        &self,
        target_view: &wgpu::TextureView,
        overlay_bind_group: &wgpu::BindGroup,
    ) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_overlay_encoder"),
            });
        self.record_overlay_pass(&mut encoder, target_view, overlay_bind_group);
        self.queue.submit(Some(encoder.finish()));
    }

    /// Clears `target_view` to `clear_color` and composites a 2D UI overlay bind group on top in
    /// a single render pass and single queue submission.
    pub fn composite_overlay_to_view_with_clear(
        &self,
        target_view: &wgpu::TextureView,
        overlay_bind_group: &wgpu::BindGroup,
        clear_color: [f32; 4],
    ) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_2d_overlay_clear_encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_2d_overlay_clear_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear_color[0] as f64,
                            g: clear_color[1] as f64,
                            b: clear_color[2] as f64,
                            a: clear_color[3] as f64,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.overlay_pipeline);
            pass.set_bind_group(0, overlay_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
    }

    /// Blits a cached offscreen 3D scene color attachment into `target_view` and composites
    /// an optional 2D UI overlay on top in a single lightweight fullscreen render pass.
    pub fn composite_cached_scene_and_overlay_to_view(
        &mut self,
        target_view: &wgpu::TextureView,
        cached_scene_bind_group: &wgpu::BindGroup,
        overlay_bind_group: Option<&wgpu::BindGroup>,
    ) {
        let ts_slot = self
            .timestamp_profiler
            .as_mut()
            .and_then(|p| p.acquire_idle_slot(&self.device));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_cached_3d_composite_encoder"),
            });
        {
            let ov_ts = ts_slot.and_then(|slot_idx| {
                self.timestamp_profiler
                    .as_ref()
                    .map(|p| wgpu::RenderPassTimestampWrites {
                        query_set: &p.slots[slot_idx].query_set,
                        beginning_of_pass_write_index: Some(4),
                        end_of_pass_write_index: Some(5),
                    })
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("strata_cached_3d_composite_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: ov_ts,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.scene_blit_pipeline);
            pass.set_bind_group(0, cached_scene_bind_group, &[]);
            pass.draw(0..3, 0..1);
            if let Some(ov_bg) = overlay_bind_group {
                pass.set_pipeline(&self.overlay_pipeline);
                pass.set_bind_group(0, ov_bg, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        if let (Some(slot_idx), Some(ref mut profiler)) =
            (ts_slot, self.timestamp_profiler.as_mut())
        {
            profiler.slots[slot_idx].wrote_overlay = true;
            profiler.resolve_and_copy(slot_idx, &mut encoder);
        }
        self.queue.submit(Some(encoder.finish()));
        if let (Some(slot_idx), Some(ref mut profiler)) =
            (ts_slot, self.timestamp_profiler.as_mut())
        {
            profiler.begin_async_map(slot_idx);
        }
    }

    /// Renders `scene` into a persistent offscreen texture and performs GPU->CPU readback only
    /// when `readback` is `true` (pure GPU timing benchmarks pass `readback = false`).
    pub fn render_offscreen(
        &mut self,
        scene: &Scene3D,
        width: u32,
        height: u32,
        readback: bool,
        unlimited_upload_budget: bool,
    ) -> Result<Vec<u8>, String> {
        let w = width.max(1);
        let h = height.max(1);
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = w * 4;
        let padded = unpadded.div_ceil(align) * align;

        let recreate = self
            .offscreen
            .as_ref()
            .map(|o| o.width != w || o.height != h || o.format != self.color_format)
            .unwrap_or(true);
        if recreate {
            let color = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_3d_offscreen_color"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let color_view = color.create_view(&Default::default());
            let rb = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strata_3d_offscreen_readback"),
                size: (padded * h) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.offscreen = Some(OffscreenTarget {
                width: w,
                height: h,
                format: self.color_format,
                color,
                color_view,
                readback: rb,
                padded_bytes_per_row: padded,
            });
        }

        let target_view = self.offscreen.as_ref().unwrap().color_view.clone();
        self.render_scene_to_view(scene, &target_view, w, h, None, unlimited_upload_budget);

        if !readback {
            self.device.poll(wgpu::Maintain::Wait);
            return Ok(Vec::new());
        }

        let off = self.offscreen.as_ref().unwrap();
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_3d_readback_encoder"),
            });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &off.color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &off.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(off.padded_bytes_per_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(enc.finish()));

        let slice = off.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| format!("readback recv error: {e}"))?
            .map_err(|e| format!("readback map error: {e:?}"))?;

        let data = slice.get_mapped_range();
        let mut out = vec![0u8; (w * h * 4) as usize];
        for row in 0..h as usize {
            let src_start = row * off.padded_bytes_per_row as usize;
            let dst_start = row * (w as usize * 4);
            out[dst_start..dst_start + w as usize * 4]
                .copy_from_slice(&data[src_start..src_start + w as usize * 4]);
        }
        drop(data);
        off.readback.unmap();
        Ok(out)
    }

    /// Renders `scene` into a newly allocated GPU-resident [`OffscreenRenderTexture`] at
    /// `(options.width, options.height)`, applying optional GPU supersampling (`1..=4`), MSAA
    /// (`1` or `4`), transparent background clearing with halo-free straight-alpha resolve, and
    /// one-shot camera/background overrides without mutating `scene` or perturbing this renderer's
    /// active MSAA configuration.
    pub fn render_retained_to_texture(
        &mut self,
        scene: &RetainedScene3D,
        options: &OffscreenRenderOptions,
    ) -> Result<OffscreenRenderTexture, String> {
        let max_dim = self.device.limits().max_texture_dimension_2d.max(1);
        let out_w = options.width.max(1).min(max_dim);
        let out_h = options.height.max(1).min(max_dim);
        let req_ss = options.supersample.clamp(1, 4);
        let max_ss_w = (max_dim / out_w).max(1);
        let max_ss_h = (max_dim / out_h).max(1);
        let effective_ss = req_ss.min(max_ss_w).min(max_ss_h).max(1);
        let render_w = (out_w * effective_ss).min(max_dim);
        let render_h = (out_h * effective_ss).min(max_dim);

        let prev_msaa = self.sample_count;
        let req_msaa = if options.msaa_samples >= 4 { 4 } else { 1 };
        let effective_msaa = self.set_sample_count(req_msaa);

        let mut wrapper = scene
            .fallback_scene()
            .map(|fb| (*fb).clone())
            .unwrap_or_default();
        wrapper.set_retained_handle(Some(scene.clone()));
        wrapper.set_msaa_samples(effective_msaa);

        let overrides = RenderPassOverrides {
            camera: options.camera_override,
            transparent_background: options.transparent_background,
            background: options.background_override,
        };

        let out_texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_3d_retained_offscreen_out"),
            size: wgpu::Extent3d {
                width: out_w,
                height: out_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let out_view = out_texture.create_view(&Default::default());

        let needs_resolve_pass = effective_ss > 1 || options.transparent_background;
        if !needs_resolve_pass {
            let _ = self.render_scene_to_view_internal(
                &wrapper,
                &out_view,
                out_w,
                out_h,
                None,
                options.unlimited_upload_budget,
                true,
                false,
                None,
                overrides,
                None,
            );
        } else {
            let src_texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("strata_3d_retained_offscreen_ss"),
                size: wgpu::Extent3d {
                    width: render_w,
                    height: render_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let src_view = src_texture.create_view(&Default::default());

            let _ = self.render_scene_to_view_internal(
                &wrapper,
                &src_view,
                render_w,
                render_h,
                None,
                options.unlimited_upload_budget,
                true,
                false,
                None,
                overrides,
                None,
            );

            let params = GpuSupersampleResolveParams {
                factor: effective_ss,
                src_width: render_w,
                src_height: render_h,
                unpremultiply: u32::from(options.transparent_background),
            };
            self.queue.write_buffer(
                &self.supersample_params_buffer,
                0,
                bytemuck::bytes_of(&params),
            );
            let resolve_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("strata_3d_supersample_resolve_bg"),
                layout: &self.supersample_resolve_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.supersample_params_buffer.as_entire_binding(),
                    },
                ],
            });
            let mut enc = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("strata_3d_supersample_resolve_encoder"),
                });
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("strata_3d_supersample_resolve_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &out_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    occlusion_query_set: None,
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.supersample_resolve_pipeline);
                pass.set_bind_group(0, &resolve_bg, &[]);
                pass.draw(0..3, 0..1);
            }
            self.queue.submit(Some(enc.finish()));
        }

        if self.sample_count != prev_msaa {
            self.set_sample_count(prev_msaa);
        }

        Ok(OffscreenRenderTexture {
            texture: out_texture,
            view: out_view,
            width: out_w,
            height: out_h,
            format: self.color_format,
            effective_supersample: effective_ss,
            effective_msaa_samples: effective_msaa,
        })
    }

    /// Reads a GPU-resident [`OffscreenRenderTexture`] back into straight-alpha RGBA8 pixels,
    /// automatically swizzling `BGRA8 -> RGBA8` when the renderer uses a BGRA swapchain format.
    pub fn readback_texture_rgba8(
        &self,
        target: &OffscreenRenderTexture,
    ) -> Result<OffscreenRgbaImage, String> {
        let w = target.width.max(1);
        let h = target.height.max(1);
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = w * 4;
        let padded = unpadded.div_ceil(align) * align;

        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_3d_retained_offscreen_readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("strata_3d_retained_readback_encoder"),
            });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(enc.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| format!("offscreen readback recv error: {e}"))?
            .map_err(|e| format!("offscreen readback map error: {e:?}"))?;

        let data = slice.get_mapped_range();
        let mut rgba8 = vec![0u8; (w * h * 4) as usize];
        let row_bytes = (w as usize) * 4;
        for row in 0..h as usize {
            let src_start = row * padded as usize;
            let dst_start = row * row_bytes;
            rgba8[dst_start..dst_start + row_bytes]
                .copy_from_slice(&data[src_start..src_start + row_bytes]);
        }
        drop(data);
        staging.unmap();

        if matches!(
            target.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        ) {
            for px in rgba8.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
        }

        Ok(OffscreenRgbaImage {
            width: w,
            height: h,
            effective_supersample: target.effective_supersample,
            effective_msaa_samples: target.effective_msaa_samples,
            rgba8,
        })
    }

    /// Renders `scene` offscreen with configurable supersampling and transparent-background
    /// support, then reads back straight-alpha RGBA8 pixels.
    pub fn render_retained_rgba8(
        &mut self,
        scene: &RetainedScene3D,
        options: &OffscreenRenderOptions,
    ) -> Result<OffscreenRgbaImage, String> {
        let target = self.render_retained_to_texture(scene, options)?;
        self.readback_texture_rgba8(&target)
    }

    pub(crate) fn render_retained_rgba8_shared(
        scene: &RetainedScene3D,
        options: &OffscreenRenderOptions,
    ) -> Result<OffscreenRgbaImage, String> {
        let lock = SHARED_OFFSCREEN_RENDERER.get_or_init(|| std::sync::Mutex::new(None));
        let mut guard = lock
            .lock()
            .map_err(|_| "shared offscreen renderer mutex poisoned".to_string())?;
        if guard.is_none() {
            *guard = Some(Self::new_headless_rgba8()?);
        }
        guard
            .as_mut()
            .expect("shared offscreen renderer initialized")
            .render_retained_rgba8(scene, options)
    }

    /// Releases the shared headless offscreen [`Wgpu3DRenderer`] cached by
    /// [`RetainedScene3D::render_to_rgba8`], freeing its GPU resources immediately.
    pub fn release_shared_offscreen_renderer() {
        if let Some(lock) = SHARED_OFFSCREEN_RENDERER.get() {
            if let Ok(mut guard) = lock.lock() {
                *guard = None;
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct RenderPassOverrides {
    camera: Option<RetainedCameraUniforms>,
    transparent_background: bool,
    background: Option<Background3D>,
}

/// GPU-resident offscreen render target produced by [`Wgpu3DRenderer::render_retained_to_texture`]
/// or [`RetainedScene3D::render_to_texture_with_renderer`].
#[derive(Debug)]
pub struct OffscreenRenderTexture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    pub format: wgpu::TextureFormat,
    pub effective_supersample: u32,
    pub effective_msaa_samples: u32,
}

static SHARED_OFFSCREEN_RENDERER: std::sync::OnceLock<std::sync::Mutex<Option<Wgpu3DRenderer>>> =
    std::sync::OnceLock::new();

/// Builds the column-major 3x3 linear matrix `R_yzx(rotation) * diag(scale)` matching
/// [`crate::math3d::Mat4::from_trs`] (`YZX` Euler order).
pub(crate) fn transform3d_model_cols(rotation: [f32; 3], scale: [f32; 3]) -> [[f32; 3]; 3] {
    let mat = crate::math3d::Mat4::from_trs(
        crate::math3d::Vec3::new(0.0, 0.0, 0.0),
        crate::math3d::Vec3::new(rotation[0], rotation[1], rotation[2]),
        crate::math3d::Vec3::new(scale[0], scale[1], scale[2]),
    );
    [
        [mat.m[0], mat.m[1], mat.m[2]],
        [mat.m[4], mat.m[5], mat.m[6]],
        [mat.m[8], mat.m[9], mat.m[10]],
    ]
}

fn hash_mesh_geometry(geom: &Geometry3D, uv_tf: crate::texture3d::UvTransform) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    let mix_f = |m: &mut dyn FnMut(u64), f: f32| m(if f == 0.0 { 0 } else { f.to_bits() as u64 });
    mix_f(&mut mix, uv_tf.scale[0]);
    mix_f(&mut mix, uv_tf.scale[1]);
    mix_f(&mut mix, uv_tf.offset[0]);
    mix_f(&mut mix, uv_tf.offset[1]);
    match geom {
        Geometry3D::Box {
            width,
            height,
            depth,
        } => {
            mix(1);
            mix_f(&mut mix, *width);
            mix_f(&mut mix, *height);
            mix_f(&mut mix, *depth);
        }
        Geometry3D::Sphere {
            radius,
            width_segments,
            height_segments,
        } => {
            mix(2);
            mix_f(&mut mix, *radius);
            mix(*width_segments as u64);
            mix(*height_segments as u64);
        }
        Geometry3D::Plane { width, height } => {
            mix(3);
            mix_f(&mut mix, *width);
            mix_f(&mut mix, *height);
        }
        Geometry3D::Cylinder {
            radius_top,
            radius_bottom,
            height,
            radial_segments,
        } => {
            mix(4);
            mix_f(&mut mix, *radius_top);
            mix_f(&mut mix, *radius_bottom);
            mix_f(&mut mix, *height);
            mix(*radial_segments as u64);
        }
        Geometry3D::Custom { vertices, indices }
        | Geometry3D::CustomTextured { vertices, indices } => {
            mix(5);
            mix(vertices.len() as u64);
            mix(indices.len() as u64);
            for &v in vertices.iter().take(16) {
                mix_f(&mut mix, v);
            }
            for &v in vertices.iter().rev().take(8) {
                mix_f(&mut mix, v);
            }
            for &i in indices.iter().take(16) {
                mix(i as u64);
            }
        }
    }
    h.max(1)
}

/// Fast 64-bit content hash used for render-cache signatures.
fn hash_bytes64(bytes: &[u8]) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write(bytes);
    h.finish()
}

fn scene_texture_to_retained(
    scene: &Scene3D,
    tex_id: crate::texture3d::TextureId,
) -> Option<Arc<RetainedTileTexture>> {
    let store = scene.textures_deref()?;
    let tex = store.get(tex_id)?;
    let w = tex.data.desc.width;
    let h = tex.data.desc.height;
    if w == 0 || h == 0 || tex.data.pixels.len() < (w as usize) * (h as usize) * 4 {
        return None;
    }
    let store_gen = store.generation().max(1);
    let unique_id = 0xE000_0000_0000_0000u64 | (tex_id.0 as u64);
    Some(Arc::new(RetainedTileTexture {
        id: unique_id,
        revision: store_gen,
        width: w,
        height: h,
        rgba8: Arc::new(tex.data.pixels.to_vec()),
    }))
}

/// Converts a regular declarative [`Scene3D`] (primitives/custom meshes with PBR `Material3D`
/// and full `Transform3D` TRS rotations) into a [`RetainedTerrainFrame`] rendered through the
/// PBR instanced `GEO_OBJECT_WGSL` pipeline in [`Wgpu3DRenderer`].
pub fn fallback_frame_from_scene3d(
    scene: &Scene3D,
    viewport_w: f32,
    viewport_h: f32,
) -> RetainedTerrainFrame {
    let camera = retained_camera_from_scene3d(scene, viewport_w, viewport_h);
    let scene_fp = scene.cache_fingerprint().max(1);
    let mut geo_mesh_assets: Vec<Arc<RetainedMeshAsset>> = Vec::with_capacity(scene.meshes.len());
    let mut geo_instances: Vec<RetainedGeoInstance> = Vec::with_capacity(scene.meshes.len());
    let mut next_asset_slot: u64 = 1;

    for (mesh_idx, mesh) in scene.meshes.iter().enumerate() {
        let anchor_ecef = [
            mesh.transform.position[0] as f64,
            mesh.transform.position[1] as f64,
            mesh.transform.position[2] as f64,
        ];
        let model_cols = transform3d_model_cols(mesh.transform.rotation, mesh.transform.scale);

        if let Material3D::TexturedBatch(tb) = &mesh.material {
            let Some((base_verts, base_inds)) =
                mesh3d_geometry_to_rte(&mesh.geometry, crate::texture3d::UvTransform::IDENTITY)
            else {
                continue;
            };
            let verts_arc = Arc::new(base_verts);
            for draw in &tb.draws {
                let start = draw.index_start as usize;
                let end = start
                    .saturating_add(draw.index_count as usize)
                    .min(base_inds.len());
                if start >= end {
                    continue;
                }
                let asset_id = 0xD000_0000_0000_0000u64 | next_asset_slot;
                next_asset_slot += 1;
                let slice_inds: Vec<u32> = base_inds[start..end].to_vec();
                let mut draw_verts = (*verts_arc).clone();
                if draw.material.uv_transform != crate::texture3d::UvTransform::IDENTITY {
                    for v in &mut draw_verts {
                        let (u, vv) = draw.material.uv_transform.apply((v.pos_u[3], v.norm_v[3]));
                        v.pos_u[3] = u;
                        v.norm_v[3] = vv;
                    }
                }
                let rev = hash_mesh_geometry(&mesh.geometry, draw.material.uv_transform)
                    ^ ((start as u64) << 17)
                    ^ (end as u64);
                geo_mesh_assets.push(Arc::new(RetainedMeshAsset {
                    id: asset_id,
                    revision: rev.max(1),
                    vertices: Arc::new(draw_verts),
                    indices: Arc::new(slice_inds),
                    vertex_colors: None,
                    albedo_texture: None,
                }));
                let tm = &draw.material;
                geo_instances.push(RetainedGeoInstance {
                    mesh_id: asset_id,
                    anchor_ecef,
                    model_cols,
                    base_color: [
                        tm.tint.r(),
                        tm.tint.g(),
                        tm.tint.b(),
                        tm.tint.a() * tm.opacity,
                    ],
                    emissive_rgb: [0.0; 3],
                    roughness: 0.55,
                    metalness: 0.0,
                    unlit: !tm.lit,
                    accent_mix: 0.0,
                    albedo_texture: scene_texture_to_retained(scene, tm.texture),
                    ..Default::default()
                });
            }
            continue;
        }

        let uv_tf = match &mesh.material {
            Material3D::Textured(tm) => tm.uv_transform,
            _ => crate::texture3d::UvTransform::IDENTITY,
        };
        let Some((verts, inds)) = mesh3d_geometry_to_rte(&mesh.geometry, uv_tf) else {
            continue;
        };
        let asset_id = if matches!(mesh.material, Material3D::Shader { .. }) {
            0xD800_0000_0000_0000u64 | (mesh_idx as u64 + 1)
        } else {
            let id = 0xD000_0000_0000_0000u64 | next_asset_slot;
            next_asset_slot += 1;
            id
        };
        let rev = hash_mesh_geometry(&mesh.geometry, uv_tf);
        geo_mesh_assets.push(Arc::new(RetainedMeshAsset {
            id: asset_id,
            revision: rev,
            vertices: Arc::new(verts),
            indices: Arc::new(inds),
            vertex_colors: None,
            albedo_texture: None,
        }));

        let inst = match &mesh.material {
            Material3D::Standard {
                color,
                roughness,
                metalness,
                emissive,
            } => RetainedGeoInstance {
                mesh_id: asset_id,
                anchor_ecef,
                model_cols,
                base_color: [color.r(), color.g(), color.b(), color.a()],
                emissive_rgb: emissive
                    .map(|e| [e.r(), e.g(), e.b()])
                    .unwrap_or([0.0, 0.0, 0.0]),
                roughness: *roughness,
                metalness: *metalness,
                unlit: false,
                ..Default::default()
            },
            Material3D::Physical {
                color,
                roughness,
                metalness,
                emissive_color,
                emissive_intensity,
                alpha_mode,
                alpha_cutoff,
                ao_strength,
                normal_scale,
                ior,
                specular_factor,
                specular_color,
                clearcoat,
                clearcoat_roughness,
                clearcoat_normal_scale,
                anisotropy,
                anisotropy_rotation_rad,
                sheen_color,
                sheen_roughness,
                transmission,
                thickness,
                attenuation_color,
                attenuation_distance,
                subsurface,
                subsurface_color,
                subsurface_radius,
                iridescence,
                iridescence_ior,
                iridescence_thickness_nm,
                height_scale,
                uv_offset,
                uv_scale,
                uv_rotation_rad,
                double_sided,
                wireframe,
                cast_shadows,
                receive_shadows,
                albedo_texture,
                normal_texture,
                metallic_roughness_texture,
                ao_texture,
                emissive_texture,
                clearcoat_texture,
                anisotropy_texture,
                sheen_texture,
                transmission_texture,
                height_texture,
            } => {
                let k = emissive_intensity.clamp(0.0, 50.0);
                RetainedGeoInstance {
                    mesh_id: asset_id,
                    anchor_ecef,
                    model_cols,
                    base_color: [color.r(), color.g(), color.b(), color.a()],
                    emissive_rgb: [
                        emissive_color[0].max(0.0) * k,
                        emissive_color[1].max(0.0) * k,
                        emissive_color[2].max(0.0) * k,
                    ],
                    roughness: *roughness,
                    metalness: *metalness,
                    unlit: false,
                    accent_mix: 0.0,
                    alpha_mode: *alpha_mode,
                    alpha_cutoff: *alpha_cutoff,
                    ao_strength: *ao_strength,
                    normal_scale: *normal_scale,
                    ior: *ior,
                    specular_factor: *specular_factor,
                    specular_color: *specular_color,
                    albedo_texture: albedo_texture.clone(),
                    normal_texture: normal_texture.clone(),
                    metallic_roughness_texture: metallic_roughness_texture.clone(),
                    ao_texture: ao_texture.clone(),
                    emissive_texture: emissive_texture.clone(),
                    clearcoat: *clearcoat,
                    clearcoat_roughness: *clearcoat_roughness,
                    clearcoat_normal_scale: *clearcoat_normal_scale,
                    clearcoat_texture: clearcoat_texture.clone(),
                    anisotropy: *anisotropy,
                    anisotropy_rotation_rad: *anisotropy_rotation_rad,
                    anisotropy_texture: anisotropy_texture.clone(),
                    sheen_color: *sheen_color,
                    sheen_roughness: *sheen_roughness,
                    sheen_texture: sheen_texture.clone(),
                    transmission: *transmission,
                    thickness: *thickness,
                    attenuation_color: *attenuation_color,
                    attenuation_distance: *attenuation_distance,
                    transmission_texture: transmission_texture.clone(),
                    subsurface: *subsurface,
                    subsurface_color: *subsurface_color,
                    subsurface_radius: *subsurface_radius,
                    iridescence: *iridescence,
                    iridescence_ior: *iridescence_ior,
                    iridescence_thickness_nm: *iridescence_thickness_nm,
                    height_scale: *height_scale,
                    height_texture: height_texture.clone(),
                    uv_offset: *uv_offset,
                    uv_scale: *uv_scale,
                    uv_rotation_rad: *uv_rotation_rad,
                    wireframe: *wireframe,
                    double_sided: *double_sided,
                    cast_shadows: *cast_shadows,
                    receive_shadows: *receive_shadows,
                }
            }
            Material3D::Basic { color } => RetainedGeoInstance {
                mesh_id: asset_id,
                anchor_ecef,
                model_cols,
                base_color: [color.r(), color.g(), color.b(), color.a()],
                roughness: 0.5,
                metalness: 0.0,
                unlit: true,
                ..Default::default()
            },
            Material3D::Textured(tm) => RetainedGeoInstance {
                mesh_id: asset_id,
                anchor_ecef,
                model_cols,
                base_color: [
                    tm.tint.r(),
                    tm.tint.g(),
                    tm.tint.b(),
                    tm.tint.a() * tm.opacity,
                ],
                roughness: 0.55,
                metalness: 0.0,
                unlit: !tm.lit,
                albedo_texture: scene_texture_to_retained(scene, tm.texture),
                ..Default::default()
            },
            Material3D::TexturedBatch(_) => unreachable!(),
            Material3D::Shader { .. } => RetainedGeoInstance {
                mesh_id: asset_id,
                anchor_ecef,
                model_cols,
                base_color: [0.8, 0.8, 0.8, 1.0],
                roughness: 0.45,
                metalness: 0.1,
                unlit: false,
                ..Default::default()
            },
        };
        geo_instances.push(inst);
    }

    RetainedTerrainFrame {
        camera,
        geometry_revision: scene_fp,
        geo_revision: scene_fp,
        meshes: Vec::new(),
        instances: Vec::new(),
        textures: Vec::new(),
        dynamic_meshes: Vec::new(),
        geo_mesh_assets: Arc::new(geo_mesh_assets),
        geo_instances: Arc::new(geo_instances),
        ..Default::default()
    }
}

fn retained_camera_from_scene3d(
    scene: &Scene3D,
    width: f32,
    height: f32,
) -> RetainedCameraUniforms {
    let aspect = (width.max(1.0) / height.max(1.0)).max(0.01);
    let (eye, target, proj, near_clip, far_clip) = match scene.camera {
        Camera3D::Perspective {
            fov_horizontal_deg,
            near,
            far,
            position,
            target,
        } => {
            let hfov_rad = fov_horizontal_deg.to_radians().max(0.05);
            let half_w = (hfov_rad * 0.5).tan();
            let vfov_rad = 2.0 * (half_w / aspect).atan();
            let n = near.max(0.01);
            let f = far.max(n + 1.0);
            (
                position,
                target,
                perspective_rh_zo(vfov_rad, aspect, n, f),
                n,
                f,
            )
        }
        Camera3D::Orthographic {
            left,
            right,
            top,
            bottom,
            near,
            far,
            position,
            target,
        } => (
            position,
            target,
            ortho_rh_zo(left, right, bottom, top, near, far),
            near,
            far,
        ),
    };

    let up_hint = scene.camera_up().unwrap_or([0.0, 1.0, 0.0]);
    let view_rot = look_rot_rh(eye, target, up_hint);
    let view_proj_rte = mul_mat4(proj, view_rot);

    let mut sun_dir = [0.577_350_26f32, 0.577_350_26, 0.577_350_26];
    let mut sun_color = [1.0f32, 0.98, 0.95];
    let mut ambient_color = [0.22f32, 0.24, 0.28];
    let mut has_directional = false;
    let mut has_explicit_lights = false;
    for light in &scene.lights {
        match light {
            Light3D::Ambient { color, intensity } => {
                has_explicit_lights = true;
                ambient_color = [
                    color.r() * intensity,
                    color.g() * intensity,
                    color.b() * intensity,
                ];
            }
            Light3D::Directional {
                position,
                color,
                intensity,
                ..
            } => {
                has_explicit_lights = true;
                has_directional = true;
                let len = (position[0] * position[0]
                    + position[1] * position[1]
                    + position[2] * position[2])
                    .sqrt()
                    .max(1e-6);
                sun_dir = [position[0] / len, position[1] / len, position[2] / len];
                sun_color = [
                    color.r() * intensity,
                    color.g() * intensity,
                    color.b() * intensity,
                ];
            }
            Light3D::Point {
                position,
                color,
                intensity,
                distance,
            } => {
                has_explicit_lights = true;
                if !has_directional {
                    let dx = position[0] - target[0];
                    let dy = position[1] - target[1];
                    let dz = position[2] - target[2];
                    let dist = (dx * dx + dy * dy + dz * dz).sqrt().max(1e-6);
                    let atten = if *distance > 0.0 {
                        (1.0 - (dist / *distance).min(1.0)).powi(2)
                    } else {
                        1.0
                    };
                    sun_dir = [dx / dist, dy / dist, dz / dist];
                    sun_color = [
                        color.r() * intensity * atten,
                        color.g() * intensity * atten,
                        color.b() * intensity * atten,
                    ];
                }
            }
        }
    }

    RetainedCameraUniforms {
        proj,
        view_rot,
        view_proj_rte,
        eye_ecef: [eye[0] as f64, eye[1] as f64, eye[2] as f64],
        sun_dir,
        sun_color,
        ambient_color,
        day_night_strength: if has_explicit_lights { 1.0 } else { 0.0 },
        background: scene.background(),
        near: near_clip,
        far: far_clip,
        ..Default::default()
    }
}

fn perspective_rh_zo(vfov_rad: f32, aspect: f32, near: f32, far: f32) -> [[f32; 4]; 4] {
    let f = 1.0 / (vfov_rad * 0.5).tan();
    let nf = 1.0 / (near - far);
    [
        [f / aspect, 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, far * nf, -1.0],
        [0.0, 0.0, (far * near) * nf, 0.0],
    ]
}

fn ortho_rh_zo(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> [[f32; 4]; 4] {
    let rml = (r - l).max(1e-5);
    let tmb = (t - b).max(1e-5);
    let fmn = (f - n).max(1e-5);
    [
        [2.0 / rml, 0.0, 0.0, 0.0],
        [0.0, 2.0 / tmb, 0.0, 0.0],
        [0.0, 0.0, -1.0 / fmn, 0.0],
        [-(r + l) / rml, -(t + b) / tmb, -n / fmn, 1.0],
    ]
}

fn look_rot_rh(eye: [f32; 3], target: [f32; 3], up_hint: [f64; 3]) -> [[f32; 4]; 4] {
    let fx = (target[0] - eye[0]) as f64;
    let fy = (target[1] - eye[1]) as f64;
    let fz = (target[2] - eye[2]) as f64;
    let flen = (fx * fx + fy * fy + fz * fz).sqrt().max(1e-9);
    let f = [fx / flen, fy / flen, fz / flen];
    let mut s = [
        f[1] * up_hint[2] - f[2] * up_hint[1],
        f[2] * up_hint[0] - f[0] * up_hint[2],
        f[0] * up_hint[1] - f[1] * up_hint[0],
    ];
    let mut slen = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
    if slen < 1e-6 {
        let alt = if f[1].abs() < 0.9 {
            [0.0, 1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        s = [
            f[1] * alt[2] - f[2] * alt[1],
            f[2] * alt[0] - f[0] * alt[2],
            f[0] * alt[1] - f[1] * alt[0],
        ];
        slen = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt().max(1e-9);
    }
    let s = [s[0] / slen, s[1] / slen, s[2] / slen];
    let u = [
        s[1] * f[2] - s[2] * f[1],
        s[2] * f[0] - s[0] * f[2],
        s[0] * f[1] - s[1] * f[0],
    ];
    [
        [s[0] as f32, u[0] as f32, -f[0] as f32, 0.0],
        [s[1] as f32, u[1] as f32, -f[1] as f32, 0.0],
        [s[2] as f32, u[2] as f32, -f[2] as f32, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn mul_mat4(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] =
                a[0][r] * b[c][0] + a[1][r] * b[c][1] + a[2][r] * b[c][2] + a[3][r] * b[c][3];
        }
    }
    out
}

fn mesh3d_geometry_to_rte(
    geometry: &Geometry3D,
    uv_tf: crate::texture3d::UvTransform,
) -> Option<(Vec<RteTileVertex>, Vec<u32>)> {
    let map_uv = |u: f32, v: f32| -> [f32; 2] {
        let (mu, mv) = uv_tf.apply((u, v));
        [mu, mv]
    };

    match geometry {
        Geometry3D::Custom { vertices, indices } => {
            let mut out_v = Vec::with_capacity(vertices.len() / 6);
            for chunk in vertices.chunks_exact(6) {
                out_v.push(RteTileVertex::new(
                    [chunk[0], chunk[1], chunk[2]],
                    [chunk[3], chunk[4], chunk[5]],
                    map_uv(0.0, 0.0),
                ));
            }
            Some((out_v, indices.clone()))
        }
        Geometry3D::CustomTextured { vertices, indices } => {
            let mut out_v = Vec::with_capacity(vertices.len() / 8);
            for chunk in vertices.chunks_exact(8) {
                out_v.push(RteTileVertex::new(
                    [chunk[0], chunk[1], chunk[2]],
                    [chunk[3], chunk[4], chunk[5]],
                    map_uv(chunk[6], chunk[7]),
                ));
            }
            Some((out_v, indices.clone()))
        }
        Geometry3D::Box {
            width,
            height,
            depth,
        } => {
            let hw = width * 0.5;
            let hh = height * 0.5;
            let hd = depth * 0.5;
            let corners = [
                [-hw, -hh, -hd],
                [hw, -hh, -hd],
                [hw, hh, -hd],
                [-hw, hh, -hd],
                [-hw, -hh, hd],
                [hw, -hh, hd],
                [hw, hh, hd],
                [-hw, hh, hd],
            ];
            let faces: [([usize; 4], [f32; 3]); 6] = [
                ([4, 5, 6, 7], [0.0, 0.0, 1.0]),
                ([1, 0, 3, 2], [0.0, 0.0, -1.0]),
                ([5, 1, 2, 6], [1.0, 0.0, 0.0]),
                ([0, 4, 7, 3], [-1.0, 0.0, 0.0]),
                ([7, 6, 2, 3], [0.0, 1.0, 0.0]),
                ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
            ];
            let mut verts = Vec::with_capacity(24);
            let mut inds = Vec::with_capacity(36);
            for (f_idx, (c, n)) in faces.into_iter().enumerate() {
                let b = (f_idx * 4) as u32;
                verts.push(RteTileVertex::new(corners[c[0]], n, map_uv(0.0, 0.0)));
                verts.push(RteTileVertex::new(corners[c[1]], n, map_uv(1.0, 0.0)));
                verts.push(RteTileVertex::new(corners[c[2]], n, map_uv(1.0, 1.0)));
                verts.push(RteTileVertex::new(corners[c[3]], n, map_uv(0.0, 1.0)));
                inds.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
            }
            Some((verts, inds))
        }
        Geometry3D::Plane { width, height } => {
            let hw = width * 0.5;
            let hh = height * 0.5;
            let verts = vec![
                RteTileVertex::new([-hw, 0.0, -hh], [0.0, 1.0, 0.0], map_uv(0.0, 0.0)),
                RteTileVertex::new([hw, 0.0, -hh], [0.0, 1.0, 0.0], map_uv(1.0, 0.0)),
                RteTileVertex::new([hw, 0.0, hh], [0.0, 1.0, 0.0], map_uv(1.0, 1.0)),
                RteTileVertex::new([-hw, 0.0, hh], [0.0, 1.0, 0.0], map_uv(0.0, 1.0)),
            ];
            Some((verts, vec![0, 1, 2, 0, 2, 3]))
        }
        Geometry3D::Sphere {
            radius,
            width_segments,
            height_segments,
        } => {
            let ws = (*width_segments).max(6);
            let hs = (*height_segments).max(4);
            let mut verts = Vec::new();
            let mut inds = Vec::new();
            for iy in 0..=hs {
                let v = iy as f32 / hs as f32;
                let phi = v * std::f32::consts::PI;
                for ix in 0..=ws {
                    let u = ix as f32 / ws as f32;
                    let theta = u * std::f32::consts::TAU;
                    let nx = -phi.sin() * theta.cos();
                    let ny = phi.cos();
                    let nz = phi.sin() * theta.sin();
                    verts.push(RteTileVertex::new(
                        [nx * radius, ny * radius, nz * radius],
                        [nx, ny, nz],
                        map_uv(u, v),
                    ));
                }
            }
            for iy in 0..hs {
                for ix in 0..ws {
                    let a = iy * (ws + 1) + ix;
                    let b = a + 1;
                    let c = (iy + 1) * (ws + 1) + ix;
                    let d = c + 1;
                    inds.extend_from_slice(&[a, c, d, a, d, b]);
                }
            }
            Some((verts, inds))
        }
        Geometry3D::Cylinder {
            radius_top,
            radius_bottom,
            height,
            radial_segments,
        } => {
            let segs = (*radial_segments).max(6);
            let hh = height * 0.5;
            let mut verts = Vec::new();
            let mut inds = Vec::new();
            for i in 0..=segs {
                let u = i as f32 / segs as f32;
                let a = u * std::f32::consts::TAU;
                let (sa, ca) = a.sin_cos();
                verts.push(RteTileVertex::new(
                    [ca * radius_top, hh, sa * radius_top],
                    [ca, 0.0, sa],
                    map_uv(u, 0.0),
                ));
                verts.push(RteTileVertex::new(
                    [ca * radius_bottom, -hh, sa * radius_bottom],
                    [ca, 0.0, sa],
                    map_uv(u, 1.0),
                ));
            }
            for i in 0..segs {
                let t0 = i * 2;
                let b0 = t0 + 1;
                let t1 = t0 + 2;
                let b1 = t0 + 3;
                inds.extend_from_slice(&[t0, b0, b1, t0, b1, t1]);
            }
            Some((verts, inds))
        }
    }
}

// Keep unused collection imports suppressed cleanly if any.
#[allow(dead_code)]
fn _assert_collections_used(_: BTreeMap<u64, u64>, _: HashSet<u64>) {}

#[cfg(test)]
mod slab_tests {
    use super::*;

    fn tile_key(id: u32) -> TileKeyId {
        TileKeyId {
            level: 4,
            col: id,
            row: 0,
            face: 0,
        }
    }

    fn insert_resident(index: &mut SlabRegionIndex, id: u32, off: u32, len: u32, frame: u64) {
        index.resident.insert(
            tile_key(id),
            SlabEntry {
                revision: 1,
                offset: off,
                len,
                grid_res: 16,
                has_skirts: true,
                bounding_radius: 100.0,
                last_used_frame: frame,
            },
        );
    }

    #[test]
    fn test_slab_lru_evicts_until_contiguous_block_without_spurious_growth() {
        // Capacity = 65_536 vertices; cap = 131_072 vertices.
        // Fill the slab with interleaved stale (frame 1) and live (frame 2) tiles so
        // the first two oldest stale tiles are NOT adjacent (reclaimed >= needed, yet
        // no contiguous block of size 16_384 exists until additional stale tiles evict).
        let mut idx = SlabRegionIndex::new(65_536, 131_072);
        // Layout across [0 .. 65_536):
        // [0..8192)     stale (f=1, id=1)
        // [8192..16384) live  (f=2, id=2)
        // [16384..24576) stale (f=1, id=3)
        // [24576..32768) live  (f=2, id=4)
        // [32768..40960) stale (f=1, id=5)
        // [40960..49152) stale (f=1, id=6) <- adjacent to id=5! together = 16_384
        // [49152..65536) live  (f=2, id=7)
        insert_resident(&mut idx, 1, 0, 8_192, 1);
        insert_resident(&mut idx, 2, 8_192, 8_192, 2);
        insert_resident(&mut idx, 3, 16_384, 8_192, 1);
        insert_resident(&mut idx, 4, 24_576, 8_192, 2);
        insert_resident(&mut idx, 5, 32_768, 8_192, 1);
        insert_resident(&mut idx, 6, 40_960, 8_192, 1);
        insert_resident(&mut idx, 7, 49_152, 16_384, 2);
        idx.bump_cursor = 65_536;

        let plan = idx.plan_alloc(16_384, 2);
        assert_eq!(
            plan,
            SlabAllocPlan::InPlace { offset: 32_768 },
            "LRU must continue evicting until a real contiguous 16_384-vertex span exists rather than growing the slab"
        );
        assert_eq!(idx.capacity_vertices, 65_536);
        assert!(idx.resident.contains_key(&tile_key(2)));
        assert!(idx.resident.contains_key(&tile_key(4)));
        assert!(idx.resident.contains_key(&tile_key(7)));
    }

    #[test]
    fn test_slab_compacts_fragmented_live_tiles_without_exceeding_max_vertices() {
        // Hard ceiling == 65_536 vertices (simulating device max_storage_buffer_binding_size).
        let mut idx = SlabRegionIndex::new(65_536, 65_536);
        // Alternating live (f=5) and stale (f=1) 8192-vertex tiles:
        // Total live = 4 * 8192 = 32_768; total stale = 4 * 8192 = 32_768.
        // After evicting all 4 stale tiles, every hole is only 8192 vertices wide!
        // Requesting 20_000 vertices cannot fit in any single hole, yet 32_768 + 20_000 <= 65_536.
        for i in 0..8u32 {
            let frame = if i % 2 == 0 { 5 } else { 1 };
            insert_resident(&mut idx, i, i * 8_192, 8_192, frame);
        }
        idx.bump_cursor = 65_536;

        let plan = idx.plan_alloc(20_000, 5);
        match plan {
            SlabAllocPlan::Rebuild {
                new_capacity,
                copies,
                offset,
            } => {
                assert_eq!(
                    new_capacity, 65_536,
                    "must compact within hard max_vertices ceiling"
                );
                assert_eq!(offset, 32_768);
                assert_eq!(
                    copies,
                    vec![
                        (0, 0, 8_192),
                        (16_384, 8_192, 8_192),
                        (32_768, 16_384, 8_192),
                        (49_152, 24_576, 8_192),
                    ]
                );
            }
            other => panic!("expected compacted Rebuild, got {other:?}"),
        }
        assert_eq!(idx.resident.get(&tile_key(0)).unwrap().offset, 0);
        assert_eq!(idx.resident.get(&tile_key(2)).unwrap().offset, 8_192);
        assert_eq!(idx.resident.get(&tile_key(4)).unwrap().offset, 16_384);
        assert_eq!(idx.resident.get(&tile_key(6)).unwrap().offset, 24_576);
        assert_eq!(idx.bump_cursor, 52_768);
        assert!(idx.free_blocks.is_empty());
    }

    #[test]
    fn test_slab_growth_never_exceeds_storage_binding_limit_and_returns_exhausted_when_full() {
        // Simulates default 128 MiB storage binding limit (4_194_304 vertices * 32 B).
        let max_v = (134_217_728u64 / std::mem::size_of::<RteTileVertex>() as u64) as u32;
        let mut idx = SlabRegionIndex::new(262_144, max_v);
        // Simulate slab already grown to 3_000_000 live vertices on frame 10.
        idx.capacity_vertices = 3_000_000;
        insert_resident(&mut idx, 1, 0, 3_000_000, 10);
        idx.bump_cursor = 3_000_000;

        // Doubling 3_000_000 -> 6_000_000 would exceed max_v (4_194_304); must clamp strictly to max_v!
        let plan = idx.plan_alloc(500_000, 10);
        match plan {
            SlabAllocPlan::Rebuild {
                new_capacity,
                offset,
                ..
            } => {
                assert_eq!(new_capacity, max_v);
                assert!(
                    (new_capacity as u64) * (std::mem::size_of::<RteTileVertex>() as u64)
                        <= 134_217_728,
                    "grown slab byte size must never exceed max_storage_buffer_binding_size"
                );
                assert_eq!(offset, 3_000_000);
            }
            other => panic!("expected capped Rebuild, got {other:?}"),
        }
        insert_resident(&mut idx, 2, 3_000_000, 500_000, 10);

        // Requesting another 1_000_000 vertices on the same frame exceeds max_v:
        // must return Exhausted cleanly instead of overflowing the storage binding limit.
        assert_eq!(idx.plan_alloc(1_000_000, 10), SlabAllocPlan::Exhausted);
    }

    #[test]
    fn shadow_frustum_culls_distant_and_giant_coarse_tiles_at_low_altitude() {
        let mut cam = RetainedCameraUniforms::default();
        // Low-altitude planetary camera (alt ~ 100 m above WGS84 equator -> shadow_radius_m = 380 m).
        cam.eye_ecef = [6_378_237.0, 0.0, 0.0];
        cam.sun_dir = [0.6, 0.6, 0.529_150_26];
        cam.local_25d_blend = 1.0;
        cam.terrain_25d_shadows = 1.0;
        cam.shadow_map_size = 2048;

        let frustum = compute_shadow_light_vp_rte(&cam, cam.shadow_map_size);
        assert!(frustum.active);
        assert!(
            (frustum.shadow_radius_m - 380.0).abs() < 1.0,
            "expected 380m low-alt shadow radius, got {}",
            frustum.shadow_radius_m
        );

        // 1. Fine terrain tile directly under camera (r = 500 m) MUST pass shadow culling.
        assert!(
            frustum.tile_intersects_shadow_frustum([6_378_137.0, 50.0, 0.0], 500.0),
            "nearby fine terrain tile must remain in shadow pass"
        );

        // 2. Distant fine tile 25 km away MUST be culled.
        assert!(
            !frustum.tile_intersects_shadow_frustum([6_378_137.0, 25_000.0, 0.0], 500.0),
            "distant fine tile outside shadow_radius_m must be culled"
        );

        // 3. Giant coarse horizon / back-of-globe tiles (r = 100 km and 6,378 km) MUST be culled
        //    even when their bounding spheres overlap the camera (preventing ±5,000..±25,000 NDC stalls).
        assert!(
            !frustum.tile_intersects_shadow_frustum([6_378_137.0, 0.0, 0.0], 100_000.0),
            "100 km coarse tile must be culled from 380 m shadow frustum"
        );
        assert!(
            !frustum.tile_intersects_shadow_frustum([0.0, 0.0, 0.0], 6_378_137.0),
            "globe-spanning root tile must be culled from 380 m shadow frustum"
        );
        // 4. Antipodal tile on far side of globe MUST be culled.
        assert!(
            !frustum.tile_intersects_shadow_frustum([-6_378_137.0, 0.0, 0.0], 500.0),
            "antipodal tile must be culled"
        );
    }

    #[test]
    fn rotated_torus_ocean_noise_period_is_full_65536m_without_short_repeat() {
        // Mirror the exact WGSL `hash_rot_torus` lattice-wrapping algebra to verify:
        // 1. Shifting by the full 65,536 m wrap boundary is bit-exact invariant (zero seams).
        // 2. Shifting by the old shrunk periods (65536/5, 65536/13, 65536/17 or 32768/c) does NOT repeat.
        let wrap_u = |ix: i32, iy: i32, rx: i32, ry: i32, period_q: i32| -> (i32, i32) {
            let c_sq = rx * rx + ry * ry;
            let period_u = period_q * c_sq;
            let ux = rx * ix + ry * iy;
            let uy = -ry * ix + rx * iy;
            (ux.rem_euclid(period_u), uy.rem_euclid(period_u))
        };

        for (inv_denom, rx, ry) in [(512, 3, 4), (512, 8, 15), (256, 5, 12), (16, 8, 15)] {
            let period_q = 65_536 / inv_denom;
            let base = wrap_u(7, 13, rx, ry, period_q);
            // Full 65,536 m shift along +X maps `i -> i + (rx * period_q, ry * period_q)`:
            assert_eq!(
                wrap_u(7 + rx * period_q, 13 + ry * period_q, rx, ry, period_q),
                base,
                "65,536 m +X wrap must be exact for rot=({rx},{ry})"
            );
            // Full 65,536 m shift along +Y maps `i -> i + (-ry * period_q, rx * period_q)`:
            assert_eq!(
                wrap_u(7 - ry * period_q, 13 + rx * period_q, rx, ry, period_q),
                base,
                "65,536 m +Y wrap must be exact for rot=({rx},{ry})"
            );
            // Old shrunk repeat period (`i -> i + (period_q, 0)`): must NOT collide!
            assert_ne!(
                wrap_u(7 + period_q, 13, rx, ry, period_q),
                base,
                "old shrunk 1/|rot| period must not repeat for rot=({rx},{ry})"
            );
            // Half-world (32,768 m) shift along +X: must NOT collide!
            if period_q >= 2 {
                let half_q = period_q / 2;
                assert_ne!(
                    wrap_u(7 + rx * half_q, 13 + ry * half_q, rx, ry, period_q),
                    base,
                    "32,768 m half-period must not repeat for rot=({rx},{ry})"
                );
            }
        }
    }

    #[test]
    fn local_scene_shadow_frustum_stays_tight_far_from_origin_and_honors_override() {
        let mut cam = RetainedCameraUniforms::default();
        // Low-altitude local camera translated 7 km horizontally from (0, 0, 0).
        cam.eye_ecef = [5_000.0, 20.0, 5_000.0];
        cam.sun_dir = [0.4, 0.8, 0.447_213_6];
        cam.local_25d_blend = 1.0;
        cam.terrain_25d_shadows = 1.0;
        cam.shadow_map_size = 2048;

        let frustum = compute_shadow_light_vp_rte(&cam, cam.shadow_map_size);
        assert!(frustum.active);
        // Previously `eye_r * 0.5` ballooned this to 1000.0 m! Now it stays tight at 20 * 3 = 60 m.
        assert!(
            (frustum.shadow_radius_m - 60.0).abs() < 1e-3,
            "expected tight 60m local shadow radius at y=20m far from origin, got {}",
            frustum.shadow_radius_m
        );

        // Explicit shadow_radius_override_m must override automatic sizing cleanly.
        cam.shadow_radius_override_m = 25.0;
        let overridden = compute_shadow_light_vp_rte(&cam, cam.shadow_map_size);
        assert!(overridden.active);
        assert!(
            (overridden.shadow_radius_m - 25.0).abs() < 1e-3,
            "expected overridden 25m shadow radius, got {}",
            overridden.shadow_radius_m
        );
    }
}
