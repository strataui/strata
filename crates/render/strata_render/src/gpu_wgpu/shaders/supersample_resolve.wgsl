struct SupersampleResolveParams {
    factor: u32,
    src_width: u32,
    src_height: u32,
    unpremultiply: u32,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: SupersampleResolveParams;

@vertex
fn vs_supersample_resolve(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(positions[vid], 0.0, 1.0);
}

@fragment
fn fs_supersample_resolve(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    let f = max(params.factor, 1u);
    let base_x = u32(frag_coord.x) * f;
    let base_y = u32(frag_coord.y) * f;
    let max_x = max(params.src_width, 1u) - 1u;
    let max_y = max(params.src_height, 1u) - 1u;

    var sum = vec4<f32>(0.0);
    let count = f32(f * f);
    for (var dy: u32 = 0u; dy < f; dy = dy + 1u) {
        let sy = min(base_y + dy, max_y);
        for (var dx: u32 = 0u; dx < f; dx = dx + 1u) {
            let sx = min(base_x + dx, max_x);
            sum = sum + textureLoad(src_tex, vec2<i32>(i32(sx), i32(sy)), 0);
        }
    }
    let avg = sum / count;
    if (params.unpremultiply != 0u) {
        if (sum.a > 1e-5) {
            return vec4<f32>(
                clamp(sum.rgb / sum.a, vec3<f32>(0.0), vec3<f32>(1.0)),
                clamp(avg.a, 0.0, 1.0),
            );
        }
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    return clamp(avg, vec4<f32>(0.0), vec4<f32>(1.0));
}
