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
