
struct VertexInput {
    @location(0) position: vec2<f32>,
};

struct Uniforms {
    viewport_size: vec2<f32>,
    _padding: vec2<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

@vertex
fn vs_main(model: VertexInput) -> @builtin(position) vec4<f32> {
    let ndc_x = (model.position.x / uniforms.viewport_size.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (model.position.y / uniforms.viewport_size.y) * 2.0;
    return vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    // Stencil clip passes disable color writes and update the stencil attachment directly.
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}
