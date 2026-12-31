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
