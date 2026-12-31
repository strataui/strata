
struct CompositeUniforms {
    viewport_px: vec2<f32>,
    _pad0: vec2<f32>,
    rect_xywh: vec4<f32>,
    radii: vec4<f32>,
    color_params0: vec4<f32>, // saturate, brightness, contrast, grayscale
    color_params1: vec4<f32>, // invert, sepia, hue_rotate_rad, opacity
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: CompositeUniforms;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var src_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    var out: VsOut;
    out.clip_pos = vec4<f32>(x, -y, 0.0, 1.0);
    return out;
}

fn sd_rounded_rect_per_corner(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    var r = radii.x;
    if p.x >= 0.0 && p.y < 0.0 {
        r = radii.y;
    } else if p.x >= 0.0 && p.y >= 0.0 {
        r = radii.z;
    } else if p.x < 0.0 && p.y >= 0.0 {
        r = radii.w;
    }
    r = clamp(r, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let half_size = u.rect_xywh.zw * 0.5;
    let center = u.rect_xywh.xy + half_size;
    let p = in.clip_pos.xy - center;
    let d = sd_rounded_rect_per_corner(p, half_size, u.radii);
    let cov = clamp(0.5 - d, 0.0, 1.0);
    if cov <= 0.001 {
        discard;
    }

    let uv = clamp(in.clip_pos.xy / max(u.viewport_px, vec2<f32>(1.0, 1.0)), vec2<f32>(0.0), vec2<f32>(1.0));
    var c = textureSampleLevel(src_tex, src_sampler, uv, 0.0);
    var rgb = c.rgb;

    // 1. saturate()
    let sat = max(u.color_params0.x, 0.0);
    if abs(sat - 1.0) > 0.0001 {
        let lum = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        rgb = clamp(vec3<f32>(lum) + (rgb - vec3<f32>(lum)) * sat, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // 2. brightness()
    let bri = max(u.color_params0.y, 0.0);
    if abs(bri - 1.0) > 0.0001 {
        rgb = clamp(rgb * bri, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // 3. contrast()
    let con = max(u.color_params0.z, 0.0);
    if abs(con - 1.0) > 0.0001 {
        rgb = clamp((rgb - vec3<f32>(0.5)) * con + vec3<f32>(0.5), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // 4. grayscale()
    let gray_amt = clamp(u.color_params0.w, 0.0, 1.0);
    if gray_amt > 0.0001 {
        let lum = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        rgb = mix(rgb, vec3<f32>(lum), gray_amt);
    }

    // 5. invert()
    let inv_amt = clamp(u.color_params1.x, 0.0, 1.0);
    if inv_amt > 0.0001 {
        rgb = mix(rgb, vec3<f32>(1.0) - rgb, inv_amt);
    }

    // 6. sepia()
    let sep_amt = clamp(u.color_params1.y, 0.0, 1.0);
    if sep_amt > 0.0001 {
        let sep = vec3<f32>(
            min(dot(rgb, vec3<f32>(0.393, 0.769, 0.189)), 1.0),
            min(dot(rgb, vec3<f32>(0.349, 0.686, 0.168)), 1.0),
            min(dot(rgb, vec3<f32>(0.272, 0.534, 0.131)), 1.0),
        );
        rgb = mix(rgb, sep, sep_amt);
    }

    // 7. hue-rotate()
    let hue_rad = u.color_params1.z;
    if abs(hue_rad) > 0.0001 {
        let ca = cos(hue_rad);
        let sa = sin(hue_rad);
        let r0 = rgb.r * (0.213 + ca * 0.787 - sa * 0.213)
               + rgb.g * (0.715 - ca * 0.715 - sa * 0.715)
               + rgb.b * (0.072 - ca * 0.072 + sa * 0.928);
        let g0 = rgb.r * (0.213 - ca * 0.213 + sa * 0.143)
               + rgb.g * (0.715 + ca * 0.285 + sa * 0.140)
               + rgb.b * (0.072 - ca * 0.072 - sa * 0.283);
        let b0 = rgb.r * (0.213 - ca * 0.213 - sa * 0.787)
               + rgb.g * (0.715 - ca * 0.715 + sa * 0.715)
               + rgb.b * (0.072 + ca * 0.928 + sa * 0.072);
        rgb = clamp(vec3<f32>(r0, g0, b0), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    let op = clamp(u.color_params1.w, 0.0, 1.0);
    return vec4<f32>(rgb, cov * op);
}
