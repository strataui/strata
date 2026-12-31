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
