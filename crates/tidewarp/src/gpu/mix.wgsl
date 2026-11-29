// Lays one picture over another: `top` shows by a weight, `under` by the rest. The weight
// is one number for the whole image, or is set at the vertices of the mesh of blend.rs
// (`field`) and runs straight across each triangle, as `raster` draws it there.

struct Mix {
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

// Where vertex `k` of `n` sits along a side of `pixels` (`vertex` in blend.rs).
fn vertex_at(k: i32, n: i32, pixels: f32) -> f32 {
    let half = n / 2;
    let step = select(k, k + 1, k < half);
    let u = f32(step - half) / f32(half - 1);
    return (u * u * u + 1.0) * 0.5 * pixels;
}

// The mesh cell of the pixel center `p` and how far into it (`cells` in blend.rs).
fn cell_of(p: f32, n: i32, pixels: f32) -> vec2<f32> {
    var cell = 0;
    var start = 0.0;
    var end = vertex_at(1, n, pixels);
    for (var k = 1; k < n - 1; k++) {
        let low = vertex_at(k, n, pixels);
        let high = vertex_at(k + 1, n, pixels);
        if high > low && p >= low {
            cell = k;
            start = low;
            end = high;
        }
    }
    return vec2<f32>(f32(cell), clamp((p - start) / (end - start), 0.0, 1.0));
}

fn share(i: i32, j: i32) -> f32 {
    return textureLoad(field, vec2<i32>(i, j), 0).r;
}

fn mesh_weight(at: vec2<f32>) -> f32 {
    let n = vec2<i32>(textureDimensions(field));
    let size = vec2<f32>(textureDimensions(top));
    let column = cell_of(at.x, n.x, size.x);
    let row = cell_of(at.y, n.y, size.y);
    let i = i32(column.x);
    let j = i32(row.x);
    let a = column.y;
    let b = row.y;
    let v00 = share(i, j);
    let v10 = share(i + 1, j);
    let v01 = share(i, j + 1);
    let v11 = share(i + 1, j + 1);
    // The diagonal of a cell runs across the direction to the middle of the image.
    if (i < n.x / 2 - 1) != (j < n.y / 2 - 1) {
        if a >= b {
            return v00 + a * (v10 - v00) + b * (v11 - v10);
        }
        return v00 + b * (v01 - v00) + a * (v11 - v01);
    }
    if a + b <= 1.0 {
        return v00 + a * (v10 - v00) + b * (v01 - v00);
    }
    return v11 + (1.0 - a) * (v01 - v11) + (1.0 - b) * (v10 - v11);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(at.xy);
    var weight = mixing.weight;
    if mixing.use_field > 0.5 {
        weight = mesh_weight(at.xy);
    }
    let color = mix(textureLoad(under, texel, 0).rgb, textureLoad(top, texel, 0).rgb, weight);
    return vec4<f32>(color, 1.0);
}
