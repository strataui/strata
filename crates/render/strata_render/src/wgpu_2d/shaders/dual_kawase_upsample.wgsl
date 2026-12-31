
struct KawaseUniforms {
    halfpixel: vec2<f32>,
    offset: f32,
    _pad: f32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: KawaseUniforms;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var src_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VsOut;
    let p = pos[vid];
    out.clip_pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let hp = u.halfpixel * u.offset;
    var sum = textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(-hp.x * 2.0, 0.0), 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(-hp.x, hp.y), 0.0) * 2.0;
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(0.0, hp.y * 2.0), 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(hp.x, hp.y), 0.0) * 2.0;
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(hp.x * 2.0, 0.0), 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(hp.x, -hp.y), 0.0) * 2.0;
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(0.0, -hp.y * 2.0), 0.0);
    sum += textureSampleLevel(src_tex, src_sampler, uv + vec2<f32>(-hp.x, -hp.y), 0.0) * 2.0;
    return sum * (1.0 / 12.0);
}
