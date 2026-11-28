//! The blend patterns of MilkDrop 3: the shapes a preset change or a double preset mixes
//! two images through.

use crate::canvas::Rgb;
use crate::composite::mix_into;

/// The shape that a blend mixes two presets through. The names are the ones MilkDrop 3
/// writes as `blending_pattern` in `.milk2` files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlendPattern {
    /// A circle.
    Cercle,
    /// A straight edge that moves across the image.
    Side,
    /// Soft noise.
    Plasma,
    /// Noise with finer detail.
    Plasma2,
    /// Noise with the finest detail.
    Plasma3,
    /// A triangle.
    Triangle,
    /// A spiral that winds once.
    Snail,
    /// A spiral that winds twice.
    Snail2,
    /// A spiral that winds three times.
    Snail3,
    /// Two edges that move apart from the middle, like a curtain.
    Curtain,
    /// A circle with a wide, soft edge.
    Zoom,
    /// An edge that moves from top to bottom.
    Horizontal,
    /// An edge that moves from left to right.
    Vertical,
    /// Vertical stripes.
    LinesVertical,
    /// A star with five points.
    Stars,
    /// A square.
    Square,
    /// A grid of cells that change one by one.
    Patches,
    /// Rings.
    Donuts,
    /// A circle around one corner.
    Corner,
    /// An arrow head.
    Arrow,
}

impl BlendPattern {
    /// Every pattern.
    pub const ALL: &'static [BlendPattern] = &[
        BlendPattern::Cercle,
        BlendPattern::Side,
        BlendPattern::Plasma,
        BlendPattern::Plasma2,
        BlendPattern::Plasma3,
        BlendPattern::Triangle,
        BlendPattern::Snail,
        BlendPattern::Snail2,
        BlendPattern::Snail3,
        BlendPattern::Curtain,
        BlendPattern::Zoom,
        BlendPattern::Horizontal,
        BlendPattern::Vertical,
        BlendPattern::LinesVertical,
        BlendPattern::Stars,
        BlendPattern::Square,
        BlendPattern::Patches,
        BlendPattern::Donuts,
        BlendPattern::Corner,
        BlendPattern::Arrow,
    ];

    /// The name in `.milk2` files, in lowercase.
    pub fn name(self) -> &'static str {
        match self {
            BlendPattern::Cercle => "cercle",
            BlendPattern::Side => "side",
            BlendPattern::Plasma => "plasma",
            BlendPattern::Plasma2 => "plasma2",
            BlendPattern::Plasma3 => "plasma3",
            BlendPattern::Triangle => "triangle",
            BlendPattern::Snail => "snail",
            BlendPattern::Snail2 => "snail2",
            BlendPattern::Snail3 => "snail3",
            BlendPattern::Curtain => "curtain",
            BlendPattern::Zoom => "zoom",
            BlendPattern::Horizontal => "horizontal",
            BlendPattern::Vertical => "vertical",
            BlendPattern::LinesVertical => "linesvertical",
            BlendPattern::Stars => "stars",
            BlendPattern::Square => "square",
            BlendPattern::Patches => "patches",
            BlendPattern::Donuts => "donuts",
            BlendPattern::Corner => "corner",
            BlendPattern::Arrow => "arrow",
        }
    }

    /// The pattern with this name, compared without case; `None` for an unknown name.
    pub fn from_name(name: &str) -> Option<BlendPattern> {
        BlendPattern::ALL
            .iter()
            .copied()
            .find(|pattern| pattern.name().eq_ignore_ascii_case(name.trim()))
    }
}

/// Half the width of a pattern's soft edge, in field units.
const EDGE: f32 = 0.03;
/// Cells of noise across the shorter side of the image, for the first octave of a plasma.
const PLASMA_CELLS: f32 = 3.0;

/// A blend pattern laid over an image: one field value per pixel, 0 to 1. The second image
/// of a blend shows where the field is below a threshold that rises with the progress.
#[derive(Debug)]
pub(crate) struct Mask {
    /// `None` mixes evenly all over the image.
    pattern: Option<BlendPattern>,
    inward: bool,
    random: [f32; 5],
    size: [usize; 2],
    field: Vec<f32>,
    /// The field on the GPU, for the size it was made for.
    #[cfg(feature = "gpu")]
    texture: Option<wgpu::TextureView>,
}

impl Mask {
    /// `inward` grows the second image from the inside of the pattern, as
    /// `blending_direction=-1` does; `random` shapes the patterns that have a random part.
    pub(crate) fn new(pattern: Option<BlendPattern>, inward: bool, random: [f32; 5]) -> Mask {
        Mask {
            pattern,
            inward,
            random,
            size: [0, 0],
            field: Vec::new(),
            #[cfg(feature = "gpu")]
            texture: None,
        }
    }

    /// The field for an image of `size`, row by row from the top; `None` for an even mix.
    /// It is computed once per size.
    pub(crate) fn field(&mut self, size: [usize; 2]) -> Option<&[f32]> {
        let pattern = self.pattern?;
        if self.size != size || self.field.len() != size[0] * size[1] {
            self.size = size;
            self.field = field(pattern, self.inward, &self.random, size);
            #[cfg(feature = "gpu")]
            {
                self.texture = None;
            }
        }
        Some(&self.field)
    }

    /// Half the width of the soft edge between the two images, in field units.
    pub(crate) fn edge(&self) -> f32 {
        match self.pattern {
            Some(BlendPattern::Zoom) => 0.15,
            Some(BlendPattern::Plasma | BlendPattern::Plasma2 | BlendPattern::Plasma3) => 0.06,
            _ => EDGE,
        }
    }

    /// Lays `colors` over `under` through the pattern: `colors` shows by `progress`, 0 to 1.
    pub(crate) fn mix_into(
        &mut self,
        colors: &mut [Rgb],
        under: &[Rgb],
        size: [usize; 2],
        progress: f32,
    ) {
        let edge = self.edge();
        let threshold = threshold(progress, edge);
        match self.field(size) {
            Some(field) => mix_into(colors, under, |i| weight(field[i], threshold, edge)),
            None => mix_into(colors, under, |_| progress.clamp(0.0, 1.0)),
        }
    }

    /// The weight of a mix on the GPU at `progress`; the field is uploaded once per size.
    #[cfg(feature = "gpu")]
    pub(crate) fn gpu_weight(
        &mut self,
        gpu: &crate::gpu::Gpu,
        size: [usize; 2],
        progress: f32,
    ) -> crate::gpu::Weight<'_> {
        let edge = self.edge();
        if self.field(size).is_none() {
            return crate::gpu::Weight::Even(progress);
        }
        let field = self
            .texture
            .get_or_insert_with(|| gpu.field(size, &self.field));
        crate::gpu::Weight::Pattern {
            field,
            threshold: threshold(progress, edge),
            edge,
        }
    }
}

/// Where the threshold stands at `progress`: it starts an edge below the field and ends an
/// edge above it, so the mix is exactly one image at progress 0 and the other at 1.
pub(crate) fn threshold(progress: f32, edge: f32) -> f32 {
    progress.clamp(0.0, 1.0) * (1.0 + 2.0 * edge) - edge
}

/// The share of the second image where the field is `f`. `gpu/mix.wgsl` has the same lines.
pub(crate) fn weight(f: f32, threshold: f32, edge: f32) -> f32 {
    let x = ((threshold - f) / (2.0 * edge) + 0.5).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The field of `pattern` for an image of `size`.
fn field(pattern: BlendPattern, inward: bool, random: &[f32; 5], size: [usize; 2]) -> Vec<f32> {
    let [w, h] = size;
    let side = w.min(h).max(1) as f32;
    // Half the image in units of its shorter side, so shapes keep their proportions.
    let half = [w as f32 / side / 2.0, h as f32 / side / 2.0];
    let shape = Shape {
        half,
        reach: half[0].hypot(half[1]),
        random: *random,
        seed: random.iter().fold(0x811c_9dc5, |h, r| {
            (h ^ r.to_bits()).wrapping_mul(0x0100_0193)
        }),
    };
    let mut values = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let uv = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
            values.push(shape.at(pattern, uv).clamp(0.0, 1.0));
        }
    }
    if matches!(
        pattern,
        BlendPattern::Plasma | BlendPattern::Plasma2 | BlendPattern::Plasma3
    ) {
        equalize(&mut values);
    }
    if !inward {
        for value in &mut values {
            *value = 1.0 - *value;
        }
    }
    values
}

/// What the field of every pixel shares.
struct Shape {
    half: [f32; 2],
    /// The distance from the middle of the image to a corner.
    reach: f32,
    random: [f32; 5],
    seed: u32,
}

impl Shape {
    /// The field at `uv`, 0 to 1 from the left and from the top: low where the second image
    /// comes first when it grows from the inside.
    fn at(&self, pattern: BlendPattern, uv: [f32; 2]) -> f32 {
        let [hx, hy] = self.half;
        // From the middle of the image, in units of its shorter side, y down.
        let p = [(uv[0] - 0.5) * 2.0 * hx, (uv[1] - 0.5) * 2.0 * hy];
        let r = p[0].hypot(p[1]);
        // 0 to 1 once around, from the top and clockwise.
        let turn = p[0].atan2(-p[1]) / std::f32::consts::TAU + 0.5;
        match pattern {
            BlendPattern::Cercle | BlendPattern::Zoom => r / self.reach,
            BlendPattern::Side => {
                let (sin, cos) = (self.random[0] * std::f32::consts::TAU).sin_cos();
                let span = hx * cos.abs() + hy * sin.abs();
                (p[0] * cos + p[1] * sin) / (2.0 * span) + 0.5
            }
            BlendPattern::Plasma => self.plasma(p, 1),
            BlendPattern::Plasma2 => self.plasma(p, 2),
            BlendPattern::Plasma3 => self.plasma(p, 3),
            BlendPattern::Triangle => {
                // The largest of the distances to the three sides of a triangle that points up.
                let sides = [[0.0, 1.0], [0.866, -0.5], [-0.866, -0.5]];
                let gauge = |q: [f32; 2]| {
                    sides
                        .iter()
                        .map(|n| q[0] * n[0] + q[1] * n[1])
                        .fold(f32::MIN, f32::max)
                };
                let far = [[hx, hy], [-hx, hy], [hx, -hy], [-hx, -hy]]
                    .into_iter()
                    .map(gauge)
                    .fold(1e-6, f32::max);
                gauge(p).max(0.0) / far
            }
            BlendPattern::Snail => (turn + r / self.reach).fract(),
            BlendPattern::Snail2 => (turn + 2.0 * r / self.reach).fract(),
            BlendPattern::Snail3 => (turn + 3.0 * r / self.reach).fract(),
            BlendPattern::Curtain => (uv[0] - 0.5).abs() * 2.0,
            BlendPattern::Horizontal => uv[1],
            BlendPattern::Vertical => uv[0],
            BlendPattern::LinesVertical => (uv[0] * 2.0 * hx * 5.0).fract(),
            BlendPattern::Stars => {
                let points = 1.0 + 0.4 * (turn * std::f32::consts::TAU * 5.0).cos();
                r / points / (self.reach / 0.6)
            }
            BlendPattern::Square => p[0].abs().max(p[1].abs()) / hx.max(hy),
            BlendPattern::Patches => {
                let cell = [(p[0] * 8.0).floor() as i32, (p[1] * 8.0).floor() as i32];
                hash(cell, self.seed)
            }
            BlendPattern::Donuts => (r / self.reach * 5.0).fract(),
            BlendPattern::Corner => {
                let corner = (self.random[0] * 4.0) as usize % 4;
                let at = [
                    if corner & 1 == 0 { -hx } else { hx },
                    if corner < 2 { -hy } else { hy },
                ];
                (p[0] - at[0]).hypot(p[1] - at[1]) / (2.0 * self.reach)
            }
            // A chevron that points right: the middle row leads.
            BlendPattern::Arrow => (uv[0] + 0.3 * (uv[1] - 0.5).abs() * 2.0) / 1.3,
        }
    }

    /// Value noise in `octaves` layers, each with cells half as large as the one before.
    fn plasma(&self, p: [f32; 2], octaves: u32) -> f32 {
        let (mut sum, mut total) = (0.0, 0.0);
        for octave in 0..octaves {
            let scale = PLASMA_CELLS * (1 << octave) as f32;
            let amount = 0.5f32.powi(octave as i32);
            // The offset moves the lattice away from the middle of the image.
            let at = [p[0] * scale + 31.7, p[1] * scale + 17.3];
            sum += amount * value_noise(at, self.seed.wrapping_add(octave));
            total += amount;
        }
        sum / total
    }
}

/// A value from 0 to 1 for a lattice point.
fn hash([x, y]: [i32; 2], seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77) ^ seed;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Lattice values blended smoothly between the four points around `p`.
fn value_noise(p: [f32; 2], seed: u32) -> f32 {
    let cell = [p[0].floor(), p[1].floor()];
    let [fx, fy] = [p[0] - cell[0], p[1] - cell[1]].map(|f| f * f * (3.0 - 2.0 * f));
    let [x, y] = cell.map(|c| c as i32);
    let top = hash([x, y], seed) * (1.0 - fx) + hash([x + 1, y], seed) * fx;
    let bottom = hash([x, y + 1], seed) * (1.0 - fx) + hash([x + 1, y + 1], seed) * fx;
    top * (1.0 - fy) + bottom * fy
}

/// Spreads `values` evenly over 0 to 1 by their rank, through a histogram, so a threshold
/// at `t` has the share `t` of the values below it.
fn equalize(values: &mut [f32]) {
    const BINS: usize = 4096;
    let (low, high) = values.iter().fold((f32::MAX, f32::MIN), |(low, high), &v| {
        (low.min(v), high.max(v))
    });
    if values.is_empty() || high <= low {
        return;
    }
    let position = |v: f32| (v - low) / (high - low) * (BINS as f32 - 1e-3);
    let mut below = vec![0u32; BINS + 1];
    for &v in values.iter() {
        below[position(v) as usize + 1] += 1;
    }
    for bin in 0..BINS {
        below[bin + 1] += below[bin];
    }
    let count = values.len() as f32;
    for v in values.iter_mut() {
        let at = position(*v);
        let bin = at as usize;
        let within = at - bin as f32;
        let (before, after) = (below[bin] as f32, below[bin + 1] as f32);
        *v = (before + (after - before) * within) / count;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [[usize; 2]; 2] = [[160, 90], [270, 480]];

    fn weights(mask: &mut Mask, size: [usize; 2], progress: f32) -> Vec<f32> {
        let edge = mask.edge();
        let threshold = threshold(progress, edge);
        let field = mask.field(size).unwrap();
        field.iter().map(|&f| weight(f, threshold, edge)).collect()
    }

    fn mean(values: &[f32]) -> f32 {
        values.iter().sum::<f32>() / values.len() as f32
    }

    #[test]
    fn every_pattern_is_found_by_its_name_in_any_case() {
        for &pattern in BlendPattern::ALL {
            assert_eq!(BlendPattern::from_name(pattern.name()), Some(pattern));
            let upper = pattern.name().to_ascii_uppercase();
            assert_eq!(BlendPattern::from_name(&upper), Some(pattern));
        }
        assert_eq!(BlendPattern::ALL.len(), 20);
    }

    #[test]
    fn an_unknown_name_is_no_pattern() {
        assert_eq!(BlendPattern::from_name("cross2"), None);
        assert_eq!(BlendPattern::from_name(""), None);
    }

    #[test]
    fn every_field_stays_between_0_and_1_and_uses_most_of_that_range() {
        for &pattern in BlendPattern::ALL {
            for size in SIZES {
                let mut mask = Mask::new(Some(pattern), true, [0.3, 0.6, 0.1, 0.8, 0.5]);
                let field = mask.field(size).unwrap();
                assert_eq!(field.len(), size[0] * size[1]);
                let (low, high) = field
                    .iter()
                    .fold((f32::MAX, f32::MIN), |(l, h), &f| (l.min(f), h.max(f)));
                assert!(low >= 0.0 && high <= 1.0, "{pattern:?} {low}..{high}");
                assert!(low < 0.1 && high > 0.7, "{pattern:?} {low}..{high}");
            }
        }
    }

    #[test]
    fn progress_0_shows_only_the_first_image_and_1_only_the_second() {
        for &pattern in BlendPattern::ALL {
            for inward in [false, true] {
                let mut mask = Mask::new(Some(pattern), inward, [0.3, 0.6, 0.1, 0.8, 0.5]);
                assert!(weights(&mut mask, SIZES[0], 0.0).iter().all(|&w| w == 0.0));
                assert!(weights(&mut mask, SIZES[0], 1.0).iter().all(|&w| w == 1.0));
            }
        }
    }

    #[test]
    fn the_second_image_only_grows_with_the_progress() {
        for &pattern in BlendPattern::ALL {
            let mut mask = Mask::new(Some(pattern), true, [0.3, 0.6, 0.1, 0.8, 0.5]);
            let mut last = weights(&mut mask, SIZES[0], 0.0);
            for step in 1..=10 {
                let now = weights(&mut mask, SIZES[0], step as f32 / 10.0);
                assert!(
                    now.iter().zip(&last).all(|(now, last)| now >= last),
                    "{pattern:?}"
                );
                assert!(mean(&now) > mean(&last), "{pattern:?} at step {step}");
                last = now;
            }
        }
    }

    #[test]
    fn the_other_direction_turns_the_field_around() {
        for &pattern in BlendPattern::ALL {
            let random = [0.3, 0.6, 0.1, 0.8, 0.5];
            let mut inward = Mask::new(Some(pattern), true, random);
            let mut outward = Mask::new(Some(pattern), false, random);
            let (a, b) = (
                inward.field(SIZES[0]).unwrap(),
                outward.field(SIZES[0]).unwrap(),
            );
            assert!(
                a.iter().zip(b).all(|(a, b)| (a + b - 1.0).abs() < 1e-6),
                "{pattern:?}"
            );
        }
    }

    #[test]
    fn a_circle_from_the_inside_starts_in_the_middle_and_stays_round() {
        let size = [160, 90];
        let at = |w: &[f32], x: usize, y: usize| w[y * size[0] + x];
        let mut inside = Mask::new(Some(BlendPattern::Cercle), true, [0.5; 5]);
        let w = weights(&mut inside, size, 0.3);
        assert_eq!(at(&w, 80, 45), 1.0);
        assert_eq!(at(&w, 0, 0), 0.0);
        // As far from the middle across as down, in pixels.
        assert!((at(&w, 80 + 27, 45) - at(&w, 80, 45 + 27)).abs() < 0.05);
        let mut outside = Mask::new(Some(BlendPattern::Cercle), false, [0.5; 5]);
        let w = weights(&mut outside, size, 0.3);
        assert_eq!((at(&w, 80, 45), at(&w, 0, 0)), (0.0, 1.0));
    }

    #[test]
    fn straight_and_noise_patterns_cover_the_share_of_the_progress() {
        let straight = [
            BlendPattern::Side,
            BlendPattern::Curtain,
            BlendPattern::Horizontal,
            BlendPattern::Vertical,
            BlendPattern::Plasma,
            BlendPattern::Plasma2,
            BlendPattern::Plasma3,
        ];
        for pattern in straight {
            for size in SIZES {
                // A side at angle 0: an edge that moves from left to right.
                let mut mask = Mask::new(Some(pattern), true, [0.0, 0.6, 0.1, 0.8, 0.5]);
                for progress in [0.2, 0.5, 0.8] {
                    // An even field has the share of its threshold below it, and the
                    // threshold is within one edge of the progress.
                    let expected = threshold(progress, mask.edge());
                    let share = mean(&weights(&mut mask, size, progress));
                    assert!(
                        (share - expected).abs() < 0.02,
                        "{pattern:?} {progress} {share}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_side_at_angle_0_from_the_inside_comes_from_the_left() {
        let size = [100, 10];
        let mut mask = Mask::new(Some(BlendPattern::Side), true, [0.0; 5]);
        let w = weights(&mut mask, size, 0.3);
        assert!(w[..25].iter().all(|&w| w == 1.0), "{:?}", &w[..30]);
        assert!(w[35..100].iter().all(|&w| w == 0.0));
    }

    #[test]
    fn the_randoms_change_a_plasma_and_the_same_randoms_repeat_it() {
        let field = |random| {
            let mut mask = Mask::new(Some(BlendPattern::Plasma), true, random);
            mask.field(SIZES[0]).unwrap().to_vec()
        };
        assert_eq!(
            field([0.1, 0.2, 0.3, 0.4, 0.5]),
            field([0.1, 0.2, 0.3, 0.4, 0.5])
        );
        assert_ne!(
            field([0.1, 0.2, 0.3, 0.4, 0.5]),
            field([0.1, 0.2, 0.3, 0.4, 0.6])
        );
    }

    #[test]
    fn a_mask_follows_a_new_size_and_no_pattern_mixes_evenly() {
        let mut mask = Mask::new(Some(BlendPattern::Square), true, [0.5; 5]);
        assert_eq!(mask.field([8, 4]).unwrap().len(), 32);
        assert_eq!(mask.field([4, 2]).unwrap().len(), 8);

        let mut even = Mask::new(None, true, [0.5; 5]);
        assert!(even.field([4, 2]).is_none());
        let mut colors = vec![[1.0, 1.0, 1.0]; 8];
        even.mix_into(&mut colors, &[[0.0; 3]; 8], [4, 2], 0.25);
        assert_eq!(colors, [[0.25; 3]; 8]);
    }

    #[test]
    fn a_pattern_mix_shows_each_image_on_its_side_of_the_edge() {
        let mut mask = Mask::new(Some(BlendPattern::Vertical), true, [0.5; 5]);
        let mut colors = vec![[1.0, 1.0, 1.0]; 20];
        mask.mix_into(&mut colors, &[[0.0; 3]; 20], [20, 1], 0.5);
        assert_eq!(colors[..8], [[1.0; 3]; 8]);
        assert_eq!(colors[12..], [[0.0; 3]; 8]);
    }
}
