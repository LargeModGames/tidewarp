// A sprite: an image on a quad. The fragment shader makes the color and the amount; the
// pipeline of the sprite's blend mode lays it over what the target holds.

struct Sprite {
    // Clip-space x and y, texture u and v: top left, top right, bottom left, bottom right.
    corners: array<vec4<f32>, 4>,
    // Red, green, blue and opacity.
    tint: vec4<f32>,
    // rgb: the color that the keyed form leaves out. a: the form of the output.
    key: vec4<f32>,
}

@group(0) @binding(0) var<uniform> sprite: Sprite;
@group(0) @binding(1) var image: texture_2d<f32>;
@group(0) @binding(2) var image_sampler: sampler;

struct SpriteOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> SpriteOut {
    // Two triangles: corners 0 1 2 and 2 1 3.
    var order = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u);
    let corner = sprite.corners[order[i]];
    var out: SpriteOut;
    out.clip = vec4<f32>(corner.xy, 0.0, 1.0);
    out.uv = corner.zw;
    return out;
}

@fragment
fn fs(in: SpriteOut) -> @location(0) vec4<f32> {
    let texel = textureSample(image, image_sampler, in.uv);
    let color = clamp(texel.rgb * sprite.tint.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    var amount = sprite.tint.a * texel.a;
    let form = sprite.key.a;
    if form < 0.5 {
        // Color with an opacity.
        return vec4<f32>(color, amount);
    }
    if form < 1.5 {
        // The same, without the pixels of the key color.
        let apart = max(max(abs(texel.r - sprite.key.r), abs(texel.g - sprite.key.g)),
            abs(texel.b - sprite.key.b));
        return vec4<f32>(color, amount * step(3.0 / 255.0, apart));
    }
    if form < 2.5 {
        // The same, only where the image is bright.
        let bright = dot(texel.rgb, vec3<f32>(0.299, 0.587, 0.114));
        return vec4<f32>(color, amount * step(0.5, bright));
    }
    if form < 3.5 {
        // Color scaled by the opacity.
        return vec4<f32>(color * amount, 1.0);
    }
    if form < 4.5 {
        // A decal: the image scaled by the opacity, without transparency.
        return vec4<f32>(color * sprite.tint.a, 1.0);
    }
    if form < 5.5 {
        // The color is its own opacity; the opacity of the sprite has no effect.
        return vec4<f32>(color * texel.a, 1.0);
    }
    // Toward white as the opacity falls, for modes where white changes nothing.
    return vec4<f32>(mix(vec3<f32>(1.0), color, amount), 1.0);
}
