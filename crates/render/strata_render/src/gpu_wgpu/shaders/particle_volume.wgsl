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
