@group(0) @binding(0) var msaa_depth: texture_depth_multisampled_2d;

@vertex
fn vs_resolve_depth(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(positions[vid], 0.0, 1.0);
}

@fragment
fn fs_resolve_depth(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
    let dims = textureDimensions(msaa_depth);
    let max_coord = max(vec2<i32>(dims) - vec2<i32>(1, 1), vec2<i32>(0, 0));
    let coord = clamp(vec2<i32>(pos.xy), vec2<i32>(0, 0), max_coord);
    return textureLoad(msaa_depth, coord, 0);
}
