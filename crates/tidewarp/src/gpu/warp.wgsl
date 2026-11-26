// The warp shader of presets without one: the previous frame through the mesh, faded.
// `bias` rounds the faded value down, so that dim pixels reach black on an 8-bit canvas.

struct Warp {
    decay: f32,
    bias: f32,
    wrap: f32,
    pad: f32,
}

@group(0) @binding(0) var<uniform> warp: Warp;
@group(0) @binding(1) var main_wrap: texture_2d<f32>;
@group(0) @binding(2) var sampler_wrap: sampler;
@group(0) @binding(3) var main_clamp: texture_2d<f32>;
@group(0) @binding(4) var sampler_clamp: sampler;

@fragment
fn main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let wrapped = textureSample(main_wrap, sampler_wrap, uv).rgb;
    let clamped = textureSample(main_clamp, sampler_clamp, uv).rgb;
    let color = select(clamped, wrapped, warp.wrap > 0.5);
    return vec4<f32>(max(color * warp.decay - warp.bias, vec3<f32>(0.0)), 1.0);
}
