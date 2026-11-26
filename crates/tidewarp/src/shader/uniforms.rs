//! The per-frame values of a MilkDrop shader and their bytes in the uniform buffer.

use wgslift::reflection::UniformBuffer;

use super::NoiseKind;

/// Every per-frame value a MilkDrop shader can read.
#[allow(dead_code)]
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct FrameValues {
    pub(crate) time: f32,
    pub(crate) fps: f32,
    pub(crate) frame: f32,
    pub(crate) progress: f32,
    pub(crate) bass: f32,
    pub(crate) mid: f32,
    pub(crate) treb: f32,
    pub(crate) vol: f32,
    pub(crate) bass_att: f32,
    pub(crate) mid_att: f32,
    pub(crate) treb_att: f32,
    pub(crate) vol_att: f32,
    /// q1..q32; `_qa` holds q1..q4 as x, y, z, w, and so on to `_qh`.
    pub(crate) q: [f32; 32],
    pub(crate) texsize: [f32; 4],
    pub(crate) aspect: [f32; 4],
    pub(crate) rand_frame: [f32; 4],
    pub(crate) rand_preset: [f32; 4],
    pub(crate) roam_cos: [f32; 4],
    pub(crate) roam_sin: [f32; 4],
    pub(crate) slow_roam_cos: [f32; 4],
    pub(crate) slow_roam_sin: [f32; 4],
    pub(crate) blur_min: [f32; 3],
    pub(crate) blur_max: [f32; 3],
    /// rot_s1..4, rot_d1..4, rot_f1..4, rot_vf1..4, rot_uf1..4, rot_rand1..4: 24 float4x3, HLSL row-major rows.
    pub(crate) rot: [[[f32; 3]; 4]; 24],
}

/// The matrix families in the order of [`FrameValues::rot`].
const ROT_FAMILIES: [&str; 6] = ["s", "d", "f", "vf", "uf", "rand"];

/// Writes the bytes of `buffer` (offsets from wgslift's reflection) for `values`.
/// `texsize_main` is the canvas size and `texsize_noise_*` the [`NoiseKind::size`];
/// every other `texsize_<name>` member, the blur textures as `blur1`..`blur3`
/// included, takes `texture_size(name)` with the lowercase name. A uniform the
/// shader declares itself and MilkDrop does not know stays 0.
///
/// A WGSL `matRxC` stores each HLSL row as a column, every column padded to 16
/// bytes, or 8 for two components.
#[allow(dead_code)]
pub(crate) fn write_uniforms(
    buffer: &UniformBuffer,
    values: &FrameValues,
    texture_size: &dyn Fn(&str) -> [f32; 2],
    out: &mut Vec<u8>,
) {
    out.clear();
    out.resize(buffer.size as usize, 0);
    for member in &buffer.members {
        let Some(rows) = value_of(&member.name.to_ascii_lowercase(), values, texture_size) else {
            continue;
        };
        let Some((scalar, shape)) = parse_type(&member.wgsl_type) else {
            continue;
        };
        let (count, cols, stride) = match shape {
            Shape::Vector(n) => (1, n, 0),
            Shape::Matrix(r, c) => (r, c, if c == 2 { 8 } else { 16 }),
        };
        for (r, row) in rows.iter().take(count).enumerate() {
            for (c, &v) in row.iter().take(cols).enumerate() {
                let at = (member.offset + (r * stride + c * 4) as u32) as usize;
                let bytes = match scalar {
                    Scalar::F32 => v.to_ne_bytes(),
                    Scalar::I32 => (v as i32).to_ne_bytes(),
                    Scalar::U32 => (v as u32).to_ne_bytes(),
                };
                if let Some(slot) = out.get_mut(at..at + 4) {
                    slot.copy_from_slice(&bytes);
                }
            }
        }
    }
}

/// The value of a uniform as HLSL rows: one row for a scalar or vector.
fn value_of(
    name: &str,
    values: &FrameValues,
    texture_size: &dyn Fn(&str) -> [f32; 2],
) -> Option<Vec<Vec<f32>>> {
    let scalar = match name {
        "time" => Some(values.time),
        "fps" => Some(values.fps),
        "frame" => Some(values.frame),
        "progress" => Some(values.progress),
        "bass" => Some(values.bass),
        "mid" => Some(values.mid),
        "treb" => Some(values.treb),
        "vol" => Some(values.vol),
        "bass_att" => Some(values.bass_att),
        "mid_att" => Some(values.mid_att),
        "treb_att" => Some(values.treb_att),
        "vol_att" => Some(values.vol_att),
        _ => None,
    };
    if let Some(v) = scalar {
        return Some(vec![vec![v]]);
    }
    let vector = match name {
        "texsize" | "texsize_main" => Some(values.texsize),
        "aspect" => Some(values.aspect),
        "rand_frame" => Some(values.rand_frame),
        "rand_preset" => Some(values.rand_preset),
        "roam_cos" => Some(values.roam_cos),
        "roam_sin" => Some(values.roam_sin),
        "slow_roam_cos" => Some(values.slow_roam_cos),
        "slow_roam_sin" => Some(values.slow_roam_sin),
        _ => None,
    };
    if let Some(v) = vector {
        return Some(vec![v.to_vec()]);
    }
    if let Some(group) = name.strip_prefix("_q") {
        let [letter] = group.as_bytes() else {
            return None;
        };
        let start = usize::from(letter.checked_sub(b'a').filter(|i| *i < 8)?) * 4;
        return Some(vec![values.q[start..start + 4].to_vec()]);
    }
    if let Some(blur) = name.strip_prefix("blur") {
        let (n, bound) = blur.split_once('_')?;
        let i = match n {
            "1" => 0,
            "2" => 1,
            "3" => 2,
            _ => return None,
        };
        let v = match bound {
            "min" => values.blur_min[i],
            "max" => values.blur_max[i],
            _ => return None,
        };
        return Some(vec![vec![v]]);
    }
    if let Some(rot) = name.strip_prefix("rot_") {
        let digit = rot.find(|c: char| c.is_ascii_digit())?;
        let (family, n) = rot.split_at(digit);
        let family = ROT_FAMILIES.iter().position(|f| *f == family)?;
        let n: usize = n.parse().ok().filter(|n| (1..=4).contains(n))?;
        let m = &values.rot[family * 4 + n - 1];
        return Some(m.iter().map(|row| row.to_vec()).collect());
    }
    let texture = name.strip_prefix("texsize_")?;
    let [w, h] = match NoiseKind::of_name(texture) {
        Some(noise) => {
            let [w, h, _] = noise.size();
            [w as f32, h as f32]
        }
        None => texture_size(texture),
    };
    let inverse = |v: f32| if v > 0.0 { 1.0 / v } else { 0.0 };
    Some(vec![vec![w, h, inverse(w), inverse(h)]])
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Scalar {
    F32,
    I32,
    U32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    /// A scalar is a vector of 1.
    Vector(usize),
    /// WGSL `matRxC`: R columns of C components, each an HLSL row.
    Matrix(usize, usize),
}

/// Reads `f32`, `vec3<i32>` or `mat4x3<f32>`; arrays and structs are `None`.
fn parse_type(ty: &str) -> Option<(Scalar, Shape)> {
    let scalar = |s: &str| match s {
        "f32" => Some(Scalar::F32),
        "i32" => Some(Scalar::I32),
        "u32" => Some(Scalar::U32),
        _ => None,
    };
    if let Some(s) = scalar(ty) {
        return Some((s, Shape::Vector(1)));
    }
    let (head, inner) = ty.strip_suffix('>')?.split_once('<')?;
    let s = scalar(inner)?;
    let digit = |b: u8| (b'2'..=b'4').contains(&b).then(|| usize::from(b - b'0'));
    match head.as_bytes() {
        [b'v', b'e', b'c', n] => Some((s, Shape::Vector(digit(*n)?))),
        [b'm', b'a', b't', r, b'x', c] if s == Scalar::F32 => {
            Some((s, Shape::Matrix(digit(*r)?, digit(*c)?)))
        }
        _ => None,
    }
}
