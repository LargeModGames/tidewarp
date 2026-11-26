// The draw list. Mode 0 is paint, 1 the previous frame tinted by the paint, 2 the darkened
// center (uv is the offset from the center in radii, color.r the dimming). The pipeline
// does the blending.

@group(0) @binding(0) var previous: texture_2d<f32>;
@group(0) @binding(1) var previous_sampler: sampler;

struct DrawOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) mode: f32,
}

@vertex
fn vs(
    @location(0) pos: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) mode: f32,
) -> DrawOut {
    var out: DrawOut;
    out.clip = vec4<f32>(pos, 0.0, 1.0);
    out.color = color;
    out.uv = uv;
    out.mode = mode;
    return out;
}

@fragment
fn fs(in: DrawOut) -> @location(0) vec4<f32> {
    let texel = textureSample(previous, previous_sampler, in.uv).rgb;
    let paint = clamp(in.color, vec4<f32>(0.0), vec4<f32>(1.0));
    if in.mode < 0.5 {
        return paint;
    }
    if in.mode < 1.5 {
        return vec4<f32>(clamp(texel * in.color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), paint.a);
    }
    let d = length(in.uv);
    let factor = select(1.0, 1.0 - in.color.r * (1.0 - d), d < 1.0);
    return vec4<f32>(vec3<f32>(factor), 1.0);
}
