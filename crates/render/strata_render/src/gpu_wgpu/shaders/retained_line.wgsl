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
