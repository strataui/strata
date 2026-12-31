use super::*;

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
pub(super) struct GpuCameraUniforms {
    pub(super) view_proj_rte: [[f32; 4]; 4],
    pub(super) inv_view_proj_rte: [[f32; 4]; 4],
    pub(super) ecef_from_icrf: [[f32; 4]; 4],
    pub(super) icrf_from_ecef: [[f32; 4]; 4],
    pub(super) light_view_proj_rte: [[f32; 4]; 4],
    pub(super) eye_high: [f32; 4],
    pub(super) eye_low: [f32; 4],
    pub(super) sun_dir: [f32; 4],       // xyz = sun dir, w = sun_visible (0/1)
    pub(super) sun_color: [f32; 4],     // rgb = color, w = sun_angular_radius_rad
    pub(super) ambient_color: [f32; 4], // rgb = ambient, w = stars_intensity (0 when off)
    pub(super) sky_top: [f32; 4],
    pub(super) sky_bottom: [f32; 4],
    pub(super) moon_dir: [f32; 4],           // xyz = moon dir, w = moon_visible (0/1)
    pub(super) env_params: [f32; 4], // x = day_night_strength, y = city_lights_intensity, z = local_25d_blend, w = moon_angular_radius_rad
    pub(super) cloud_params: [f32; 4], // x = cloud_layer_opacity, y = cloud_lon_offset_rad, z = time_s, w = space_sky_enabled (0/1)
    pub(super) viewport_wh: [f32; 4],  // x = w, y = h, z = skybox_intensity, w = local_cloud_opacity
    pub(super) atmo_25d_params: [f32; 4], // x = realistic_25d_sky, y = night_stars_25d, z = terrain_25d_lighting, w = terrain_25d_shadows
    pub(super) weather_opt_params: [f32; 4], // x = weather_darkness, y = weather_cloud_cover, z = weather_haze, w = shadow_radius_m
    pub(super) cloud_tint_params: [f32; 4],  // xyz = cloud_tint_rgb, w = cloud_25d_cover_boost
    pub(super) view_flags: [f32; 4],         // x = map_2d_morph (0..1), yzw = reserved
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
pub(super) struct ShadowLightFrustum {
    pub(super) light_vp_rte: [[f32; 4]; 4],
    pub(super) shadow_radius_m: f32,
    pub(super) depth_half_m: f64,
    pub(super) active: bool,
    pub(super) l_right: [f64; 3],
    pub(super) l_up: [f64; 3],
    pub(super) sun: [f64; 3],
    pub(super) world_center_l: [f64; 3],
}

impl ShadowLightFrustum {
    pub(super) fn inactive() -> Self {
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
    pub(super) fn tile_intersects_shadow_frustum(&self, center_ecef: [f64; 3], tile_radius_m: f32) -> bool {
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
pub(super) fn compute_shadow_light_vp_rte(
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
    pub(super) fn from_retained(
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
pub(super) struct GpuOceanUniforms {
    pub(super) origin_high: [f32; 4], // xyz = split high f32 of ocean origin_ecef, w = enabled (0/1)
    pub(super) origin_low: [f32; 4],  // xyz = split low f32 of ocean origin_ecef, w = alt_fade
    pub(super) basis_east: [f32; 4],  // xyz = local ENU east, w = wave_strength
    pub(super) basis_north: [f32; 4], // xyz = local ENU north, w = wave_scale
    pub(super) basis_up: [f32; 4],    // xyz = local ENU up, w = glint_intensity
    pub(super) train_a: [f32; 4],     // x = dir_e, y = dir_n, z = wind_speed_mps, w = phase_time_s
    pub(super) train_b: [f32; 4],     // x = dir_e, y = dir_n, z = wind_speed_mps, w = phase_time_s
    pub(super) blend_params: [f32; 4], // x = weight_a, y = weight_b, z = opacity, w = coastal_shoaling (0/1)
    pub(super) coastal_params: [f32; 4], // x = shoaling_range_m, y = sdf_half_span_m, z = sdf_center_e, w = sdf_center_n
    pub(super) world_meta: [f32; 4], // x = wx mod P, y = wy mod P, z = origin_lat_rad, w = east_scale_25d (<0 => disabled)
    pub(super) train_a_phases0: [f32; 4], // f64-reduced base phases for train_a octaves 0..4 in [0, TAU)
    pub(super) train_a_phases1: [f32; 4], // f64-reduced base phases for train_a octaves 4..8 in [0, TAU)
    pub(super) train_b_phases0: [f32; 4], // f64-reduced base phases for train_b octaves 0..4 in [0, TAU)
    pub(super) train_b_phases1: [f32; 4], // f64-reduced base phases for train_b octaves 4..8 in [0, TAU)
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

    pub(super) fn disabled() -> Self {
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

    pub(super) fn from_retained(ocean: &RetainedOceanSurface, has_sdf_tex: bool) -> Self {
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
pub(super) struct GpuStar {
    pub(super) icrf_dir_mag: [f32; 4], // xyz = J2000 ICRF unit dir, w = vmag
    pub(super) color: [f32; 4],        // rgba
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuTileInstance {
    pub(super) center_high: [f32; 4],
    pub(super) center_low: [f32; 4],
    pub(super) uv_rect: [f32; 4],
    pub(super) night_uv_rect: [f32; 4],
    pub(super) blend_uv_rect: [f32; 4],
    pub(super) tint: [f32; 4],
    pub(super) tile_meta: [u32; 4], // x = base_vertex, y = atlas_layer, z = unlit (0/1), w = night_atlas_layer
    pub(super) blend_meta: [u32; 4], // x = blend_atlas_layer (0 = none), y = blend_alpha f32 bits, z/w = reserved
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuDynamicUniforms {
    pub(super) anchor_high: [f32; 4],
    pub(super) anchor_low: [f32; 4],
    pub(super) color: [f32; 4],
    pub(super) dyn_meta: [u32; 4], // x = unlit, y = use_vertex_color, z = use_texture, w = atlas_layer
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuGeoInstance {
    pub(super) anchor_high: [f32; 4],    // xyz = split high f32 of anchor_ecef, w = alpha_cutoff
    pub(super) anchor_low: [f32; 4],     // xyz = split low f32 of anchor_ecef, w = accent_mix
    pub(super) col0: [f32; 4],           // xyz = model col 0 (+X East -> world m), w = roughness
    pub(super) col1: [f32; 4],           // xyz = model col 1 (+Y North -> world m), w = metalness
    pub(super) col2: [f32; 4],           // xyz = model col 2 (+Z Up -> world m), w = normal_scale
    pub(super) base_color: [f32; 4],     // rgba (sRGB)
    pub(super) emissive: [f32; 4],       // xyz = linear HDR emissive rgb, w = ao_strength
    pub(super) specular_ior: [f32; 4],   // xyz = specular_color (sRGB), w = ior
    pub(super) clearcoat_spec: [f32; 4], // x = clearcoat, y = clearcoat_roughness, z = clearcoat_normal_scale, w = specular_factor
    pub(super) aniso_height: [f32; 4],   // x = anisotropy, y = anisotropy_rotation_rad, z = sheen_roughness, w = height_scale
    pub(super) sheen_irid: [f32; 4],     // xyz = sheen_color (sRGB), w = iridescence
    pub(super) irid_trans: [f32; 4],     // x = iridescence_ior, y = iridescence_thickness_nm, z = transmission, w = thickness
    pub(super) attenuation: [f32; 4],    // xyz = attenuation_color (sRGB), w = attenuation_distance
    pub(super) subsurface: [f32; 4],     // xyz = subsurface_color (sRGB), w = subsurface
    pub(super) uv_params: [f32; 4],      // xy = uv_offset, zw = uv_scale
    pub(super) uv_rotation_rad: f32,
    pub(super) subsurface_radius: f32,
    pub(super) flags: u32,     // bit 0..10: receive_shadows, normal, mr, ao, emissive, clearcoat, aniso, sheen, trans, height, albedo
    pub(super) mode_bits: u32, // bits 0..1 = alpha_mode (0=Opaque, 1=Mask, 2=Blend), bit 2 = unlit
}

const _: () = assert!(std::mem::size_of::<GpuGeoInstance>() == 256);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuParticleLayerUniforms {
    pub(super) basis_east: [f32; 4],      // xyz = local ENU east, w = wrapped_phase.x
    pub(super) basis_north: [f32; 4],     // xyz = local ENU north, w = wrapped_phase.y
    pub(super) basis_up: [f32; 4],        // xyz = local ENU up, w = wrapped_phase.z
    pub(super) forward_bias: [f32; 4],    // xyz = world-space forward cone center offset, w = 0.0
    pub(super) cam_right_mpx: [f32; 4],   // xyz = camera right world vec, w = meters_per_px_at_1m
    pub(super) cam_up_pad: [f32; 4],      // xyz = camera up world vec, w = 0.0
    pub(super) altitude_bounds: [f32; 4], // x = eye_alt_msl, y = ground_alt_msl, z = ceiling_alt_msl, w = ceiling_fade_m
    pub(super) volume_params: [f32; 4],   // x = extent_xy, y = extent_z, z = edge_fade_frac, w = near_fade_m
    pub(super) motion_params: [f32; 4],   // x = fall_speed_mps, y = wind_e, z = wind_n, w = wrapped_time_s
    pub(super) size_params: [f32; 4],     // x = width_m, y = height_m, z = velocity_stretch, w = spin_rad_s
    pub(super) flutter_clamp: [f32; 4],   // x = flutter_amp_m, y = flutter_freq_hz, z = min_px, w = max_px
    pub(super) color: [f32; 4],           // rgba
    pub(super) meta: [u32; 4],            // x = sprite_mode, y = billboard_mode, z = seed, w = particle_count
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


#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuSupersampleResolveParams {
    pub(super) factor: u32,
    pub(super) src_width: u32,
    pub(super) src_height: u32,
    pub(super) unpremultiply: u32,
}

