// One direction of a blur level: a Gaussian along `step`. The source is unpacked
// from its (min, max) range and the result is packed into the destination's range.

struct Blur {
    step: vec2<f32>,
    src: vec2<f32>,
    dst: vec2<f32>,
    // x: the Gaussian width in texels of this level.
    sigma: vec2<f32>,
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
    // Up to 9 taps on each side, weights normalized.
    let sigma = max(blur.sigma.x, 0.5);
    var sum = textureSample(source, source_sampler, uv).rgb;
    var total = 1.0;
    for (var k = 1; k <= 9; k++) {
        let x = f32(k);
        let w = exp(-x * x / (2.0 * sigma * sigma));
        sum += tap(uv, x) * w;
        total += 2.0 * w;
    }
    sum /= total;
    let value = sum * (blur.src.y - blur.src.x) + blur.src.x;
    let range = blur.dst.y - blur.dst.x;
    let span = select(range, 1e-6, abs(range) < 1e-6);
    return vec4<f32>(clamp((value - blur.dst.x) / span, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
