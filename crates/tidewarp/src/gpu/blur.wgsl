// One direction of a blur level: a 7-tap Gaussian along `step`. The source is unpacked
// from its (min, max) range and the result is packed into the destination's range.

struct Blur {
    step: vec2<f32>,
    src: vec2<f32>,
    dst: vec2<f32>,
    pad: vec2<f32>,
}

@group(0) @binding(0) var<uniform> blur: Blur;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var source_sampler: sampler;

struct BlurOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> BlurOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: BlurOut;
    out.clip = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(p.x, 1.0 - p.y);
    return out;
}

fn tap(uv: vec2<f32>, k: f32) -> vec3<f32> {
    let offset = blur.step * k;
    return textureSample(source, source_sampler, uv + offset).rgb
        + textureSample(source, source_sampler, uv - offset).rgb;
}

@fragment
fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let sum = textureSample(source, source_sampler, uv).rgb * 0.24
        + tap(uv, 1.0) * 0.2
        + tap(uv, 2.0) * 0.12
        + tap(uv, 3.0) * 0.06;
    let value = sum * (blur.src.y - blur.src.x) + blur.src.x;
    let range = blur.dst.y - blur.dst.x;
    let span = select(range, 1e-6, abs(range) < 1e-6);
    return vec4<f32>(clamp((value - blur.dst.x) / span, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
