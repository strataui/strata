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

    if (dn < 0.999) {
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
        if (dn <= 0.001) {
            return studio_env;
        }
        // Blend with planetary environment only in the 2.5D transition band.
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

    // Planetary outdoor sky/ground hemisphere environment (EarthViewport & dn >= 0.999)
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
    return max(mix(pl_sharp, pl_avg, r2), amb_lin * 0.42);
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

    // Screen-space derivatives strictly in uniform control flow before per-instance fast-path branching.
    let dp1 = dpdx(in.world_rel);
    let dp2 = dpdy(in.world_rel);
    let duv_raw1 = dpdx(in.uv);
    let duv_raw2 = dpdy(in.uv);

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
    let is_standard_opaque_pbr = (inst.mode_bits & 16u) != 0u;

    let view_dir = select(
        vec3<f32>(0.0, 0.0, 1.0),
        normalize(-in.world_rel),
        dot(in.world_rel, in.world_rel) > 1e-8,
    );

    let len_sq = dot(in.normal, in.normal);
    var ng = select(vec3<f32>(0.0, 0.0, 1.0), normalize(in.normal), len_sq > 1e-10);
    if (!front_facing && dot(ng, view_dir) < 0.0) {
        ng = -ng;
    }

    // Standard opaque PBR fast-path: skips UV rotation, TBN, parallax, normal map, and extended lobes.
    if (is_standard_opaque_pbr) {
        let uv_f = in.uv * inst.uv_params.zw + inst.uv_params.xy;
        let duv1_f = duv_raw1 * inst.uv_params.zw;
        let duv2_f = duv_raw2 * inst.uv_params.zw;

        var tex_f = vec4<f32>(1.0);
        if (has_albedo_map) {
            tex_f = textureSampleGrad(geo_albedo_tex, geo_albedo_sampler, uv_f, duv1_f, duv2_f);
        }
        let tinted_f = inst.base_color * in.vert_color * tex_f;
        let accent_tf = clamp(in.uv.y * inst.anchor_low.w, 0.0, 1.0);
        let albedo_lin_f = geo_srgb_to_linear(mix(tinted_f.rgb, vec3<f32>(0.97, 0.99, 1.0), accent_tf));

        var em_f = max(inst.emissive.xyz, vec3<f32>(0.0));
        if (has_emissive_map) {
            let em_t = textureSampleGrad(geo_emissive_tex, geo_albedo_sampler, uv_f, duv1_f, duv2_f).rgb;
            em_f = em_f * geo_srgb_to_linear(em_t);
        }

        var rough_f = clamp(inst.col0.w, 0.04, 1.0);
        var metal_f = clamp(inst.col1.w, 0.0, 1.0);
        if (has_mr_map) {
            let mr_f = textureSampleGrad(geo_mr_tex, geo_albedo_sampler, uv_f, duv1_f, duv2_f);
            rough_f = clamp(rough_f * mr_f.g, 0.04, 1.0);
            metal_f = clamp(metal_f * mr_f.b, 0.0, 1.0);
        }
        var ao_f = 1.0;
        if (has_ao_map) {
            let ao_raw_f = clamp(textureSampleGrad(geo_ao_tex, geo_albedo_sampler, uv_f, duv1_f, duv2_f).r, 0.0, 1.0);
            ao_f = mix(1.0, ao_raw_f, clamp(inst.emissive.w, 0.0, 1.0));
        }

        let f0_f = mix(vec3<f32>(0.04), albedo_lin_f, metal_f);
        let f90_f = vec3<f32>(1.0);
        let alpha_f = max(rough_f * rough_f, 0.0016);

        let sun_dir_f = select(
            vec3<f32>(0.45, 0.72, 0.53),
            normalize(cam.sun_dir.xyz),
            dot(cam.sun_dir.xyz, cam.sun_dir.xyz) > 1e-6,
        );
        let dn_f = max(clamp(cam.env_params.x, 0.0, 1.0), clamp(cam.atmo_25d_params.z * cam.env_params.z, 0.0, 1.0));
        let overcast_f = clamp(cam.weather_opt_params.x, 0.0, 1.0);
        let shadow_w_f = clamp(cam.atmo_25d_params.w, 0.0, 1.0);
        var shadow_val_f = 1.0;
        if (receive_shadows && shadow_w_f > 0.001) {
            shadow_val_f = mix(
                1.0,
                sample_geo_shadow(in.world_rel, ng, sun_dir_f, max(cam.weather_opt_params.w, 10.0)),
                shadow_w_f * (1.0 - overcast_f * 0.55),
            );
        }
        let world_pos_f = cam.eye_high.xyz + cam.eye_low.xyz + in.world_rel;
        let local_up_f = select(vec3<f32>(0.0, 0.0, 1.0), normalize(world_pos_f), dot(world_pos_f, world_pos_f) > 1e-6);
        let day_t_f = smoothstep(-0.08, 0.24, dot(local_up_f, sun_dir_f));
        let sun_lin_f = geo_srgb_to_linear(max(cam.sun_color.rgb, vec3<f32>(0.02)));
        let key_rad_f = mix(sun_lin_f * 2.15, sun_lin_f * mix(0.70, 2.05, day_t_f) * (1.0 - overcast_f * 0.55), dn_f) * shadow_val_f;

        let ndotv_f = max(dot(ng, view_dir), 1e-4);
        let ndotl_f = max(dot(ng, sun_dir_f), 0.0);
        let h_sum_f = sun_dir_f + view_dir;
        let h_f = select(view_dir, normalize(h_sum_f), dot(h_sum_f, h_sum_f) > 1e-6);
        let ndoth_f = max(dot(ng, h_f), 0.0);
        let vdoth_f = max(dot(view_dir, h_f), 0.0);
        let f_dir_f = geo_f_schlick(vdoth_f, f0_f, f90_f);
        let d_dir_f = geo_d_ggx(ndoth_f, alpha_f);
        let v_dir_f = geo_v_smith_ggx_correlated(ndotv_f, max(ndotl_f, 1e-4), alpha_f);
        var spec_total_f = f_dir_f * (d_dir_f * v_dir_f) * key_rad_f * ndotl_f;
        var diff_total_f = (vec3<f32>(1.0) - f_dir_f) * (1.0 - metal_f) * albedo_lin_f * GEO_INV_PI * key_rad_f * ndotl_f;

        if (dn_f < 0.999) {
            let fill_dir_f = normalize(vec3<f32>(-sun_dir_f.x * 0.80, -sun_dir_f.y * 0.55 + 0.42, max(sun_dir_f.z * 0.35, 0.28)));
            let fill_rad_f = vec3<f32>(0.34, 0.39, 0.48) * (1.0 - dn_f);
            let ndotl_fl = max(dot(ng, fill_dir_f), 0.0);
            let hf_sum_fl = fill_dir_f + view_dir;
            let hf_fl = select(view_dir, normalize(hf_sum_fl), dot(hf_sum_fl, hf_sum_fl) > 1e-6);
            let f_fl = geo_f_schlick(max(dot(view_dir, hf_fl), 0.0), f0_f, f90_f);
            let d_fl = geo_d_ggx(max(dot(ng, hf_fl), 0.0), alpha_f);
            let v_fl = geo_v_smith_ggx_correlated(ndotv_f, max(ndotl_fl, 1e-4), alpha_f);
            spec_total_f = spec_total_f + f_fl * (d_fl * v_fl) * fill_rad_f * ndotl_fl;
            diff_total_f = diff_total_f + (vec3<f32>(1.0) - f_fl) * (1.0 - metal_f) * albedo_lin_f * GEO_INV_PI * fill_rad_f * ndotl_fl;
        }

        let ibl_diff_f = geo_eval_env_ibl(ng, 1.0, local_up_f, sun_dir_f, dn_f, day_t_f, overcast_f);
        let ibl_spec_f = geo_eval_env_ibl(reflect(-view_dir, ng), rough_f, local_up_f, sun_dir_f, dn_f, day_t_f, overcast_f);
        let f_ibl_f = geo_env_brdf_approx(f0_f, f90_f, rough_f, ndotv_f);
        let spec_ao_f = clamp(pow(ndotv_f + ao_f, exp2(-16.0 * rough_f - 1.0)) - 1.0 + ao_f, 0.0, 1.0);
        spec_total_f = spec_total_f + ibl_spec_f * f_ibl_f * spec_ao_f;
        diff_total_f = diff_total_f + max(vec3<f32>(1.0) - f_ibl_f, vec3<f32>(0.0)) * (1.0 - metal_f) * albedo_lin_f * ibl_diff_f * ao_f;

        let hdr_f = diff_total_f + spec_total_f + em_f;
        let tm_f = geo_aces_filmic(max(hdr_f, vec3<f32>(0.0)));
        let enc_f = select(geo_linear_to_srgb(tm_f), tm_f, target_is_srgb);
        return vec4<f32>(enc_f, tinted_f.a);
    }

    // Extended PBR path: affine UV transform (guarded trig) & conditional TBN frame.
    let su = in.uv * inst.uv_params.zw;
    let su1 = duv_raw1 * inst.uv_params.zw;
    let su2 = duv_raw2 * inst.uv_params.zw;
    var base_uv = su + inst.uv_params.xy;
    var duv1 = su1;
    var duv2 = su2;
    if (abs(inst.uv_rotation_rad) > 1e-6) {
        let c_uv = cos(inst.uv_rotation_rad);
        let s_uv = sin(inst.uv_rotation_rad);
        base_uv = vec2<f32>(su.x * c_uv - su.y * s_uv, su.x * s_uv + su.y * c_uv) + inst.uv_params.xy;
        duv1 = vec2<f32>(su1.x * c_uv - su1.y * s_uv, su1.x * s_uv + su1.y * c_uv);
        duv2 = vec2<f32>(su2.x * c_uv - su2.y * s_uv, su2.x * s_uv + su2.y * c_uv);
    }

    let height_scale = max(inst.aniso_height.w, 0.0);
    let need_tbn = has_normal_map || (has_height_map && height_scale > 1e-4) || abs(inst.aniso_height.x) > 1e-3;
    var t_vec = vec3<f32>(1.0, 0.0, 0.0);
    var b_vec = vec3<f32>(0.0, 1.0, 0.0);
    var has_uv_tbn = false;
    if (need_tbn) {
        let dp2perp = cross(dp2, ng);
        let dp1perp = cross(ng, dp1);
        let raw_t = dp2perp * duv1.x + dp1perp * duv2.x;
        let raw_b = dp2perp * duv1.y + dp1perp * duv2.y;
        let inv_max = max(dot(raw_t, raw_t), dot(raw_b, raw_b));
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
    }

    // Parallax Occlusion height offset when height_texture is bound and height_scale > 0.
    var uv = base_uv;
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

    // Anisotropy parameters & tangent frame aligned with shading normal `n` (only when active).
    var aniso_strength = clamp(inst.aniso_height.x, -1.0, 1.0);
    let alpha_iso = max(roughness * roughness, 0.0016);
    let use_aniso = abs(aniso_strength) > 1e-3;
    var at_r = alpha_iso;
    var ab_r = alpha_iso;
    var at = vec3<f32>(1.0, 0.0, 0.0);
    var ab = vec3<f32>(0.0, 1.0, 0.0);
    if (use_aniso) {
        let c_aniso = cos(inst.aniso_height.y);
        let s_aniso = sin(inst.aniso_height.y);
        var aniso_dir = vec2<f32>(c_aniso, s_aniso);
        if (has_anisotropy_map) {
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
        at_r = clamp(alpha_iso * (1.0 + aniso_strength), 0.002, 1.0);
        ab_r = clamp(alpha_iso * (1.0 - aniso_strength), 0.002, 1.0);
        let ortho_ts = t_vec - n * dot(n, t_vec);
        let t_s = select(
            normalize(cross(select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.z) < 0.95), n)),
            normalize(ortho_ts),
            dot(ortho_ts, ortho_ts) > 1e-8,
        );
        let b_s = cross(n, t_s);
        at = normalize(t_s * aniso_dir.x + b_s * aniso_dir.y);
        ab = cross(n, at);
    }

    // Sheen parameters (skip sRGB pow when sheen is zero).
    var sheen_col_lin = vec3<f32>(0.0);
    let sheen_rough = clamp(inst.aniso_height.z, 0.04, 1.0);
    let sheen_raw = clamp(inst.sheen_irid.xyz, vec3<f32>(0.0), vec3<f32>(1.0));
    if (max(sheen_raw.r, max(sheen_raw.g, sheen_raw.b)) > 1e-4 || has_sheen_map) {
        sheen_col_lin = geo_srgb_to_linear(sheen_raw);
        if (has_sheen_map) {
            let sh_tex = textureSampleGrad(geo_sheen_tex, geo_albedo_sampler, uv, duv1, duv2).rgb;
            sheen_col_lin = sheen_col_lin * geo_srgb_to_linear(sh_tex);
        }
    }
    let sheen_max = max(sheen_col_lin.r, max(sheen_col_lin.g, sheen_col_lin.b));

    // Iridescence parameters.
    let iridescence = clamp(inst.sheen_irid.w, 0.0, 1.0);
    let irid_ior = clamp(inst.irid_trans.x, 1.0, 2.5);
    let irid_thickness = clamp(inst.irid_trans.y, 100.0, 1200.0);

    // Transmission & Beer-Lambert attenuation parameters (skip sRGB pow when inactive).
    var transmission = clamp(inst.irid_trans.z, 0.0, 1.0);
    if (has_transmission_map && transmission > 1e-4) {
        let tr_tex = textureSampleGrad(geo_transmission_tex, geo_albedo_sampler, uv, duv1, duv2);
        transmission = clamp(transmission * tr_tex.r, 0.0, 1.0);
    }
    transmission = transmission * (1.0 - metalness);
    let thickness = clamp(inst.irid_trans.w, 0.0, 10.0);
    var atten_color_lin = vec3<f32>(1.0);
    if (transmission > 1e-3) {
        atten_color_lin = max(
            geo_srgb_to_linear(clamp(inst.attenuation.xyz, vec3<f32>(0.0), vec3<f32>(1.0))),
            vec3<f32>(1e-4),
        );
    }
    let atten_dist = max(inst.attenuation.w, 1e-4);

    // Subsurface parameters (skip sRGB pow when inactive).
    let subsurface = clamp(inst.subsurface.w, 0.0, 1.0);
    var sss_color_lin = vec3<f32>(1.0);
    if (subsurface > 1e-3 && metalness < 0.999) {
        sss_color_lin = geo_srgb_to_linear(clamp(inst.subsurface.xyz, vec3<f32>(0.0), vec3<f32>(1.0)));
    }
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
