
struct VertexInput {
    @location(0) position: vec2<f32>,
};

struct InstanceInput {
    @location(1) bounds: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) border_radius: vec4<f32>,
    @location(4) border_width: vec4<f32>,
    @location(5) border_color: vec4<f32>,
    @location(6) clip_rect: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) pixel_pos: vec2<f32>,
    @location(1) bounds: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) border_radius: vec4<f32>,
    @location(4) border_width: vec4<f32>,
    @location(5) border_color: vec4<f32>,
    @location(6) clip_rect: vec4<f32>,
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
    out.color = instance.color;
    out.border_radius = instance.border_radius;
    out.border_width = instance.border_width;
    out.border_color = instance.border_color;
    out.clip_rect = instance.clip_rect;
    return out;
}

fn sd_rounded_rect(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Scissor clipping test
    if (in.pixel_pos.x < in.clip_rect.x || in.pixel_pos.x > in.clip_rect.x + in.clip_rect.z ||
        in.pixel_pos.y < in.clip_rect.y || in.pixel_pos.y > in.clip_rect.y + in.clip_rect.w) {
        discard;
    }

    let center = in.bounds.xy + in.bounds.zw * 0.5;
    let half_extents = in.bounds.zw * 0.5;
    let p = in.pixel_pos - center;

    // Corner radius selection per quadrant: [top_left, top_right, bottom_right, bottom_left]
    var r: f32 = in.border_radius.x;
    if (p.x >= 0.0 && p.y < 0.0) {
        r = in.border_radius.y;
    } else if (p.x >= 0.0 && p.y >= 0.0) {
        r = in.border_radius.z;
    } else if (p.x < 0.0 && p.y >= 0.0) {
        r = in.border_radius.w;
    }
    r = min(r, min(half_extents.x, half_extents.y));

    let dist = sd_rounded_rect(p, half_extents, r);
    let coverage = clamp(0.5 - dist, 0.0, 1.0);

    if (coverage <= 0.0) {
        discard;
    }

    let bt = max(in.border_width.x, 0.0);
    let br = max(in.border_width.y, 0.0);
    let bb = max(in.border_width.z, 0.0);
    let bl = max(in.border_width.w, 0.0);
    let has_border = max(max(bt, br), max(bb, bl)) > 0.0;

    if (has_border && in.border_color.a > 0.0) {
        let inner_min = in.bounds.xy + vec2<f32>(bl, bt);
        let inner_max = in.bounds.xy + in.bounds.zw - vec2<f32>(br, bb);
        let inner_size = inner_max - inner_min;

        var inner_cov: f32 = 0.0;
        if (inner_size.x > 0.0 && inner_size.y > 0.0) {
            let inner_half = inner_size * 0.5;
            let inner_center = inner_min + inner_half;
            let ip = in.pixel_pos - inner_center;

            // Select inner corner radius matching the quadrant's outer radius and adjacent border widths
            var ir: f32 = max(in.border_radius.x - max(bl, bt), 0.0);
            if (ip.x >= 0.0 && ip.y < 0.0) {
                ir = max(in.border_radius.y - max(br, bt), 0.0);
            } else if (ip.x >= 0.0 && ip.y >= 0.0) {
                ir = max(in.border_radius.z - max(br, bb), 0.0);
            } else if (ip.x < 0.0 && ip.y >= 0.0) {
                ir = max(in.border_radius.w - max(bl, bb), 0.0);
            }
            ir = min(ir, min(inner_half.x, inner_half.y));

            let inner_dist = sd_rounded_rect(ip, inner_half, ir);
            inner_cov = min(clamp(0.5 - inner_dist, 0.0, 1.0), coverage);
        }

        let border_cov = max(coverage - inner_cov, 0.0);
        let border_alpha = in.border_color.a * border_cov;
        let fill_alpha = in.color.a * inner_cov;

        let out_rgb = in.border_color.rgb * border_alpha + in.color.rgb * fill_alpha;
        let out_a = border_alpha + fill_alpha;
        if (out_a <= 0.001) {
            discard;
        }
        return vec4<f32>(out_rgb, out_a);
    }

    let out_a = in.color.a * coverage;
    return vec4<f32>(in.color.rgb * out_a, out_a);
}
