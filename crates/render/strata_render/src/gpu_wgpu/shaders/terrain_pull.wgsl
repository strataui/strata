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
