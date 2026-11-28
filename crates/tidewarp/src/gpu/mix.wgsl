// Lays one picture over another: `top` shows by a weight, `under` by the rest. The weight
// is one number for the whole image, or comes from a field texture and a threshold, as
// blend.rs computes it on the CPU.

struct Mix {
    threshold: f32,
    edge: f32,
    weight: f32,
    use_field: f32,
}

@group(0) @binding(0) var<uniform> mixing: Mix;
@group(0) @binding(1) var top: texture_2d<f32>;
@group(0) @binding(2) var under: texture_2d<f32>;
@group(0) @binding(3) var field: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(at.xy);
    var weight = mixing.weight;
    if mixing.use_field > 0.5 {
        let f = textureLoad(field, texel, 0).r;
        let x = clamp((mixing.threshold - f) / (2.0 * mixing.edge) + 0.5, 0.0, 1.0);
        weight = x * x * (3.0 - 2.0 * x);
    }
    let color = mix(textureLoad(under, texel, 0).rgb, textureLoad(top, texel, 0).rgb, weight);
    return vec4<f32>(color, 1.0);
}
