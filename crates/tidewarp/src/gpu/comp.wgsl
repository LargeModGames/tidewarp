// The composite shader of presets without one: video echo, gamma and the color filters,
// as composite.rs does them.

struct Comp {
    echo_alpha: f32,
    echo_zoom: f32,
    flip: vec2<f32>,
    gamma: f32,
    brighten: f32,
    darken: f32,
    solarize: f32,
    invert: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
}

@group(0) @binding(0) var<uniform> comp: Comp;
@group(0) @binding(1) var main_tex: texture_2d<f32>;
@group(0) @binding(2) var main_sampler: sampler;

@fragment
fn main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    var color = textureSample(main_tex, main_sampler, uv).rgb;
    let mirrored = mix(uv, 1.0 - uv, comp.flip);
    let echo = textureSample(main_tex, main_sampler, 0.5 + (mirrored - 0.5) / comp.echo_zoom).rgb;
    color = mix(color, echo, comp.echo_alpha);
    color = clamp(color * comp.gamma, vec3<f32>(0.0), vec3<f32>(1.0));
    color = select(color, sqrt(color), comp.brighten > 0.5);
    color = select(color, color * color, comp.darken > 0.5);
    let solarized = clamp(color * (1.0 - color) * 4.0, vec3<f32>(0.0), vec3<f32>(1.0));
    color = select(color, solarized, comp.solarize > 0.5);
    color = select(color, 1.0 - color, comp.invert > 0.5);
    return vec4<f32>(color, 1.0);
}
