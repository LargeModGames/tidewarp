// The vertex stage of the warp and composite grids. The outputs sit at the locations of
// the fragment inputs wgslift writes: uv, uv_orig, rad, ang, hue_shader.

struct GridOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) uv_orig: vec2<f32>,
    @location(2) rad: f32,
    @location(3) ang: f32,
    @location(4) hue_shader: vec3<f32>,
}

@vertex
fn main(
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) rad: f32,
    @location(3) ang: f32,
    @location(4) hue: vec3<f32>,
) -> GridOut {
    var out: GridOut;
    out.clip = vec4<f32>(pos.x * 2.0 - 1.0, 1.0 - pos.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    out.uv_orig = pos;
    out.rad = rad;
    out.ang = ang;
    out.hue_shader = hue;
    return out;
}
