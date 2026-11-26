//! The shader values that depend only on time, frame and seed.
//!
//! MilkDrop's exact formulas for the random values and rotations are not
//! documented. These follow the guide's descriptions: `rand_preset` is fixed per
//! preset, `rand_frame` and `rot_rand*` change every frame, `rot_s*` are static,
//! and `rot_d*` to `rot_uf*` turn smoothly from slow to ultra fast. Every
//! rotation keeps a translation below 1.

use std::f64::consts::TAU;

use super::FrameValues;

/// Turning speed in radians per second of the d, f, vf and uf families.
const SPEEDS: [f64; 4] = [0.04, 0.25, 1.2, 5.0];

/// Largest translation component of a rotation matrix.
const SHIFT: f64 = 0.5;

/// (speed in radians per second, phase at time 0) of `roam_sin` and `roam_cos` x to w,
/// fitted to a time chart of MilkDrop 2's own values.
const ROAM: [(f64, f64); 4] = [
    (0.315, 1.309),
    (1.294, 3.898),
    (5.065, 2.547),
    (20.035, 5.553),
];
/// The same for `slow_roam_*`: the guide's speeds, phases fitted as for [`ROAM`].
const SLOW_ROAM: [(f64, f64); 4] = [
    (0.005, 2.749),
    (0.008, 5.245),
    (0.013, 4.477),
    (0.022, 3.805),
];

/// Seeded values for the shader uniforms of one preset.
#[derive(Debug, Clone)]
pub(crate) struct ShaderClock {
    seed: u64,
    rand_preset: [f32; 4],
    statics: [[[f32; 3]; 4]; 4],
    motions: [Motion; 16],
}

/// One turning matrix: two rotations about fixed axes at their own speeds, and a
/// translation that swings on each axis.
#[derive(Debug, Clone, Copy)]
struct Motion {
    axes: [[f64; 3]; 2],
    speeds: [f64; 2],
    phases: [f64; 2],
    shift_speeds: [f64; 3],
    shift_phases: [f64; 3],
}

impl ShaderClock {
    pub(crate) fn new(preset_seed: u64) -> ShaderClock {
        let mut draw = Draw::new(preset_seed, 0);
        let rand_preset = std::array::from_fn(|_| draw.unit() as f32);
        let statics = std::array::from_fn(|_| draw.rotation());
        let motions = std::array::from_fn(|i| {
            let speed = SPEEDS[i / 4];
            Motion {
                axes: [draw.axis(), draw.axis()],
                speeds: [
                    speed * (0.75 + 0.5 * draw.unit()),
                    speed * (0.45 + 0.3 * draw.unit()),
                ],
                phases: [draw.unit() * TAU, draw.unit() * TAU],
                shift_speeds: std::array::from_fn(|_| speed * (0.5 + 0.5 * draw.unit())),
                shift_phases: std::array::from_fn(|_| draw.unit() * TAU),
            }
        });
        ShaderClock {
            seed: preset_seed,
            rand_preset,
            statics,
            motions,
        }
    }

    /// Fills `rand_preset`, `rand_frame`, the roam values and `rot` for preset time
    /// `time` in seconds and frame number `frame`. The same seed, time and frame
    /// give the same values.
    pub(crate) fn fill(&mut self, time: f32, frame: u64, values: &mut FrameValues) {
        let t = f64::from(time);
        values.rand_preset = self.rand_preset;
        let mut draw = Draw::new(self.seed, frame.wrapping_add(1));
        values.rand_frame = std::array::from_fn(|_| draw.unit() as f32);
        let roam = |waves: [(f64, f64); 4], f: fn(f64) -> f64| {
            waves.map(|(speed, phase)| (0.5 + 0.5 * f((t * speed + phase) % TAU)) as f32)
        };
        values.roam_cos = roam(ROAM, f64::cos);
        values.roam_sin = roam(ROAM, f64::sin);
        values.slow_roam_cos = roam(SLOW_ROAM, f64::cos);
        values.slow_roam_sin = roam(SLOW_ROAM, f64::sin);
        values.rot[..4].copy_from_slice(&self.statics);
        for (slot, motion) in values.rot[4..20].iter_mut().zip(&self.motions) {
            *slot = motion.at(t);
        }
        for slot in &mut values.rot[20..] {
            *slot = draw.rotation();
        }
    }
}

impl Motion {
    fn at(&self, t: f64) -> [[f32; 3]; 4] {
        let angle = |i: usize| (t * self.speeds[i] + self.phases[i]) % TAU;
        let r = multiply(
            &about(self.axes[0], angle(0)),
            &about(self.axes[1], angle(1)),
        );
        let shift: [f64; 3] = std::array::from_fn(|k| {
            SHIFT * ((t * self.shift_speeds[k] + self.shift_phases[k]) % TAU).sin()
        });
        matrix(&r, shift)
    }
}

/// A float4x3 in HLSL rows: the rotation in rows 0 to 2, the translation in row 3,
/// so that `mul(float4(v, 1), m)` turns `v` and moves it.
fn matrix(r: &[[f64; 3]; 3], shift: [f64; 3]) -> [[f32; 3]; 4] {
    let row = |v: [f64; 3]| v.map(|x| x as f32);
    [row(r[0]), row(r[1]), row(r[2]), row(shift)]
}

/// The rotation by `angle` about the unit vector `axis`.
fn about(axis: [f64; 3], angle: f64) -> [[f64; 3]; 3] {
    let (s, c) = angle.sin_cos();
    let [x, y, z] = axis;
    let k = 1.0 - c;
    [
        [c + x * x * k, x * y * k - z * s, x * z * k + y * s],
        [y * x * k + z * s, c + y * y * k, y * z * k - x * s],
        [z * x * k - y * s, z * y * k + x * s, c + z * z * k],
    ]
}

fn multiply(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

/// A counter-based random stream: draw `n` of stream `stream` for a seed.
struct Draw {
    key: u64,
    n: u64,
}

impl Draw {
    fn new(seed: u64, stream: u64) -> Draw {
        Draw {
            key: mix(seed ^ mix(stream.wrapping_add(0x5851_f42d_4c95_7f2d))),
            n: 0,
        }
    }

    /// A value in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        self.n += 1;
        (mix(self.key.wrapping_add(self.n)) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A unit vector, uniform on the sphere.
    fn axis(&mut self) -> [f64; 3] {
        let z = 2.0 * self.unit() - 1.0;
        let a = self.unit() * TAU;
        let r = (1.0 - z * z).sqrt();
        [r * a.cos(), r * a.sin(), z]
    }

    /// A uniformly random rotation with a translation below [`SHIFT`] per axis.
    fn rotation(&mut self) -> [[f32; 3]; 4] {
        let axis = self.axis();
        // An angle with density (1 - cos a) / pi makes the rotation uniform.
        let angle = loop {
            let a = self.unit() * std::f64::consts::PI;
            if self.unit() * 2.0 <= 1.0 - a.cos() {
                break a;
            }
        };
        let shift = std::array::from_fn(|_| SHIFT * (2.0 * self.unit() - 1.0));
        matrix(&about(axis, angle), shift)
    }
}

/// The SplitMix64 finalizer.
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}
