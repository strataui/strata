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
