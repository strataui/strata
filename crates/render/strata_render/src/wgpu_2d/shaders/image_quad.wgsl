struct Uniforms {
    viewport_size: vec2<f32>,
    dpr: f32,
    _pad: f32,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(1) @binding(0) var img_tex: texture_2d<f32>;
@group(1) @binding(1) var img_sampler: sampler;

struct VertexInput {
    @location(0) local_pos: vec2<f32>,
};

struct InstanceInput {
    @location(1) rect: vec4<f32>,
    @location(2) clip_rect: vec4<f32>,
    @location(3) params: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) clip_rect: vec4<f32>,
    @location(3) alpha: f32,
};

@vertex
fn vs_main(model: VertexInput, instance: InstanceInput) -> VertexOutput {
    var out: VertexOutput;
    let world_pos = instance.rect.xy + model.local_pos * instance.rect.zw;
    let ndc_x = (world_pos.x / uniforms.viewport_size.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (world_pos.y / uniforms.viewport_size.y) * 2.0;

    out.clip_position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.world_pos = world_pos;
    out.uv = model.local_pos;
    out.clip_rect = instance.clip_rect;
    out.alpha = instance.params.x;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if (in.world_pos.x < in.clip_rect.x || in.world_pos.x > in.clip_rect.x + in.clip_rect.z ||
        in.world_pos.y < in.clip_rect.y || in.world_pos.y > in.clip_rect.y + in.clip_rect.w) {
        discard;
    }

    let c = textureSample(img_tex, img_sampler, in.uv);
    let out_a = c.a * in.alpha;
    if (out_a <= 0.001) {
        discard;
    }
    return vec4<f32>(c.rgb, out_a);
}
