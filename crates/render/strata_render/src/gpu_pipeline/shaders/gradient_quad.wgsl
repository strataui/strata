
struct VertexInput {
    @location(0) position: vec2<f32>,
};

struct InstanceInput {
    @location(1) bounds: vec4<f32>,
    @location(2) border_radius: vec4<f32>,
    @location(3) clip_rect: vec4<f32>,
    @location(4) params: vec4<f32>,
    @location(5) geom: vec4<f32>,
    @location(6) stop_offsets0: vec4<f32>,
    @location(7) stop_offsets1: vec4<f32>,
    @location(8) stop_colors0: vec4<u32>,
    @location(9) stop_colors1: vec4<u32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) pixel_pos: vec2<f32>,
    @location(1) bounds: vec4<f32>,
    @location(2) border_radius: vec4<f32>,
    @location(3) clip_rect: vec4<f32>,
    @location(4) params: vec4<f32>,
    @location(5) geom: vec4<f32>,
    @location(6) stop_offsets0: vec4<f32>,
    @location(7) stop_offsets1: vec4<f32>,
    @location(8) @interpolate(flat) stop_colors0: vec4<u32>,
    @location(9) @interpolate(flat) stop_colors1: vec4<u32>,
};

struct Uniforms {
    viewport_size: vec2<f32>,
    _padding: vec2<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

@vertex
fn vs_main(model: VertexInput, instance: InstanceInput) -> VertexOutput {
    var out: VertexOutput;
    let pixel_coords = instance.bounds.xy + model.position * instance.bounds.zw;
    let ndc_x = (pixel_coords.x / uniforms.viewport_size.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (pixel_coords.y / uniforms.viewport_size.y) * 2.0;
    out.clip_position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.pixel_pos = pixel_coords;
    out.bounds = instance.bounds;
    out.border_radius = instance.border_radius;
    out.clip_rect = instance.clip_rect;
    out.params = instance.params;
    out.geom = instance.geom;
    out.stop_offsets0 = instance.stop_offsets0;
    out.stop_offsets1 = instance.stop_offsets1;
    out.stop_colors0 = instance.stop_colors0;
    out.stop_colors1 = instance.stop_colors1;
    return out;
}

fn sd_rounded_rect(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn stop_offset(in: VertexOutput, idx: u32) -> f32 {
    switch (idx) {
        case 0u: { return in.stop_offsets0.x; }
        case 1u: { return in.stop_offsets0.y; }
        case 2u: { return in.stop_offsets0.z; }
        case 3u: { return in.stop_offsets0.w; }
        case 4u: { return in.stop_offsets1.x; }
        case 5u: { return in.stop_offsets1.y; }
        case 6u: { return in.stop_offsets1.z; }
        default: { return in.stop_offsets1.w; }
    }
}

fn stop_color(in: VertexOutput, idx: u32) -> vec4<f32> {
    var packed: u32 = in.stop_colors0.x;
    switch (idx) {
        case 0u: { packed = in.stop_colors0.x; }
        case 1u: { packed = in.stop_colors0.y; }
        case 2u: { packed = in.stop_colors0.z; }
        case 3u: { packed = in.stop_colors0.w; }
        case 4u: { packed = in.stop_colors1.x; }
        case 5u: { packed = in.stop_colors1.y; }
        case 6u: { packed = in.stop_colors1.z; }
        default: { packed = in.stop_colors1.w; }
    }
    return unpack4x8unorm(packed);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if (in.pixel_pos.x < in.clip_rect.x || in.pixel_pos.x > in.clip_rect.x + in.clip_rect.z ||
        in.pixel_pos.y < in.clip_rect.y || in.pixel_pos.y > in.clip_rect.y + in.clip_rect.w) {
        discard;
    }

    let center = in.bounds.xy + in.bounds.zw * 0.5;
    let half_extents = in.bounds.zw * 0.5;
    let p = in.pixel_pos - center;
    var r: f32 = in.border_radius.x;
    if (p.x >= 0.0 && p.y < 0.0) {
        r = in.border_radius.y;
    } else if (p.x >= 0.0 && p.y >= 0.0) {
        r = in.border_radius.z;
    } else if (p.x < 0.0 && p.y >= 0.0) {
        r = in.border_radius.w;
    }
    r = min(r, min(half_extents.x, half_extents.y));
    let coverage = clamp(0.5 - sd_rounded_rect(p, half_extents, r), 0.0, 1.0);
    if (coverage <= 0.0) {
        discard;
    }

    var t: f32 = 0.0;
    if (in.params.x < 0.5) {
        let ab = in.geom.zw - in.geom.xy;
        let len_sq = max(dot(ab, ab), 1e-6);
        t = clamp(dot(in.pixel_pos - in.geom.xy, ab) / len_sq, 0.0, 1.0);
    } else {
        let nd = (in.pixel_pos - in.geom.xy) / max(in.geom.zw, vec2<f32>(1e-4, 1e-4));
        t = clamp(length(nd), 0.0, 1.0);
    }

    let count = u32(clamp(round(in.params.y), 1.0, 8.0));
    var col = stop_color(in, 0u);
    if (count > 1u && t > stop_offset(in, 0u)) {
        col = stop_color(in, count - 1u);
        for (var i: u32 = 0u; i < 7u; i = i + 1u) {
            if (i + 1u >= count) {
                break;
            }
            let t0 = stop_offset(in, i);
            let t1 = stop_offset(in, i + 1u);
            if (t <= t1) {
                let u = clamp((t - t0) / max(t1 - t0, 1e-6), 0.0, 1.0);
                col = mix(stop_color(in, i), stop_color(in, i + 1u), u);
                break;
            }
        }
    }

    let out_a = col.a * coverage;
    return vec4<f32>(col.rgb * out_a, out_a);
}
