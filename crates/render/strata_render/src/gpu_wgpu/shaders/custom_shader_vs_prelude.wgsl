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
