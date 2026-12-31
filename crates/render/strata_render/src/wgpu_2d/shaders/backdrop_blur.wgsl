
struct BlurUniforms {
    texel_dir: vec2<f32>,
    sigma: f32,
    taps: f32,
    uv_min: vec2<f32>,
    uv_max: vec2<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: BlurUniforms;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var src_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    var out: VsOut;
    out.clip_pos = vec4<f32>(x, -y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, y * 0.5 + 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let n = i32(clamp(u.taps, 1.0, 16.0));
    let inv_two_sigma_sq = 0.5 / max(u.sigma * u.sigma, 0.0001);
    var acc = vec4<f32>(0.0);
    var wsum = 0.0;
    for (var i = -n; i <= n; i = i + 1) {
        let fi = f32(i);
        let w = exp(-(fi * fi) * inv_two_sigma_sq);
        let sample_uv = clamp(in.uv + u.texel_dir * fi, u.uv_min, u.uv_max);
        acc = acc + textureSampleLevel(src_tex, src_sampler, sample_uv, 0.0) * w;
        wsum = wsum + w;
    }
    return acc / max(wsum, 1e-6);
}
