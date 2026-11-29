//! The blend patterns of MilkDrop 3: the shapes a preset change or a double preset mixes
//! two images through.

use crate::canvas::Rgb;
use crate::composite::mix_into;

mod plasma;

/// The shape that a blend mixes two presets through. The names are the ones MilkDrop 3
/// writes as `blending_pattern` in `.milk2` files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlendPattern {
    /// A circle with a soft edge.
    Cercle,
    /// A straight soft edge that moves across the image, at any angle.
    Side,
    /// A few large soft lobes.
    Plasma,
    /// The lobes of `Plasma` with a second, thin edge inside them.
    Plasma2,
    /// Drawn like `Plasma2`.
    Plasma3,
    /// A diamond with its points on the middle lines of the image.
    Triangle,
    /// A soft spiral.
    Snail,
    /// A spiral that winds more often.
    Snail2,
    /// A spiral that winds most often.
    Snail3,
    /// Two soft edges that move apart from the middle, like a curtain.
    Curtain,
    /// An even mix all over the image.
    Zoom,
    /// A soft edge that moves from top to bottom.
    Horizontal,
    /// A soft edge that moves from right to left.
    Vertical,
    /// Vertical stripes.
    LinesVertical,
    /// Five rays from the middle.
    Stars,
    /// A square.
    Square,
    /// Large soft blobs in a grid.
    Patches,
    /// A ring.
    Donuts,
    /// A circle around a point in the lower left of the image.
    Corner,
    /// A round tip that opens from the right.
    Arrow,
    /// Soft blobs, set like the fields of one color on a checkerboard.
    Checkerboard,
    /// Round holes in a grid.
    Bubbles,
    /// Ten rays from the middle.
    Stars2,
    /// Two blades that open from the bottom right corner.
    Cisor,
    /// Wide rings around the bottom right corner.
    Wave,
    /// Horizontal stripes.
    LinesHorizontal,
    /// One wedge that opens from the top around the middle.
    Clock,
    /// Three wedges around the middle.
    Nuclear,
    /// A cross through the middle.
    Cross,
    /// The arms of `Cross` alone: the rest of the image waits for the end.
    Cross2,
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
        BlendPattern::Checkerboard,
        BlendPattern::Bubbles,
        BlendPattern::Stars2,
        BlendPattern::Cisor,
        BlendPattern::Wave,
        BlendPattern::LinesHorizontal,
        BlendPattern::Clock,
        BlendPattern::Nuclear,
        BlendPattern::Cross,
        BlendPattern::Cross2,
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
            BlendPattern::Checkerboard => "checkerboard",
            BlendPattern::Bubbles => "bubbles",
            BlendPattern::Stars2 => "stars2",
            BlendPattern::Cisor => "cisor",
            BlendPattern::Wave => "wave",
            BlendPattern::LinesHorizontal => "lineshorizontal",
            BlendPattern::Clock => "clock",
            BlendPattern::Nuclear => "nuclear",
            BlendPattern::Cross => "cross",
            BlendPattern::Cross2 => "cross2",
        }
    }

    /// The pattern with this name, compared without case; `None` for an unknown name.
    pub fn from_name(name: &str) -> Option<BlendPattern> {
        BlendPattern::ALL
            .iter()
            .copied()
            .find(|pattern| pattern.name().eq_ignore_ascii_case(name.trim()))
    }

    /// Whether `blending_direction` turns the pattern around; the others ignore it, as
    /// in MilkDrop 3.
    fn has_two_directions(self) -> bool {
        matches!(
            self,
            BlendPattern::Cercle
                | BlendPattern::Triangle
                | BlendPattern::Patches
                | BlendPattern::Corner
        )
    }
}

/// The mesh that MilkDrop 3 mixes two images on, in vertices: the share of the second
/// image is set at each vertex and runs straight across each triangle.
const MESH: [usize; 2] = [32, 24];

/// A blend pattern laid over an image: the share of the second image per pixel, drawn
/// from the mesh for one image size and one progress at a time.
#[derive(Debug)]
pub(crate) struct Mask {
    /// `None` mixes evenly all over the image.
    pattern: Option<BlendPattern>,
    inward: bool,
    random: [f32; 5],
    /// The size and progress that `shares` holds.
    set: Option<([usize; 2], f32)>,
    /// The share of the second image at each mesh vertex.
    shares: Vec<f32>,
    /// Whether `weights` is drawn from `shares`.
    drawn: bool,
    weights: Vec<f32>,
    /// The shares on the GPU, and whether they are the ones in `shares`.
    #[cfg(feature = "gpu")]
    texture: Option<(crate::gpu::Field, bool)>,
}

impl Mask {
    /// `inward` turns the patterns that have two directions around, as
    /// `blending_direction=-1` does; `random` shapes the patterns that have a random part.
    pub(crate) fn new(pattern: Option<BlendPattern>, inward: bool, random: [f32; 5]) -> Mask {
        Mask {
            pattern,
            inward,
            random,
            set: None,
            shares: Vec::new(),
            drawn: false,
            weights: Vec::new(),
            #[cfg(feature = "gpu")]
            texture: None,
        }
    }

    /// The share of the second image at each mesh vertex for an image of `size` at
    /// `progress`; `None` for an even mix.
    fn shares(&mut self, size: [usize; 2], progress: f32) -> Option<&[f32]> {
        let pattern = self.pattern?;
        let progress = progress.clamp(0.0, 1.0);
        if self.set != Some((size, progress)) {
            self.shares = shares(pattern, self.inward, &self.random, size, progress);
            self.set = Some((size, progress));
            self.drawn = false;
            #[cfg(feature = "gpu")]
            if let Some((_, current)) = self.texture.as_mut() {
                *current = false;
            }
        }
        Some(&self.shares)
    }

    /// The share of the second image per pixel of an image of `size` at `progress`, row by
    /// row from the top; `None` for an even mix.
    pub(crate) fn weights(&mut self, size: [usize; 2], progress: f32) -> Option<&[f32]> {
        self.shares(size, progress)?;
        if !self.drawn {
            self.weights = raster(&self.shares, size);
            self.drawn = true;
        }
        Some(&self.weights)
    }

    /// Lays `colors` over `under` through the pattern: `colors` shows by `progress`, 0 to 1.
    pub(crate) fn mix_into(
        &mut self,
        colors: &mut [Rgb],
        under: &[Rgb],
        size: [usize; 2],
        progress: f32,
    ) {
        match self.weights(size, progress) {
            Some(weights) => mix_into(colors, under, |i| weights[i]),
            None => mix_into(colors, under, |_| progress.clamp(0.0, 1.0)),
        }
    }

    /// The weight of a mix on the GPU at `progress`: the shares at the mesh vertices, which
    /// the mix pass draws across the image. They are uploaded when they change.
    #[cfg(feature = "gpu")]
    pub(crate) fn gpu_weight(
        &mut self,
        gpu: &crate::gpu::Gpu,
        size: [usize; 2],
        progress: f32,
    ) -> crate::gpu::Weight<'_> {
        if self.shares(size, progress).is_none() {
            return crate::gpu::Weight::Even(progress);
        }
        match self.texture.as_mut() {
            Some((field, current)) => {
                if !*current {
                    field.write(gpu, &self.shares);
                    *current = true;
                }
            }
            None => self.texture = Some((gpu.field(MESH, &self.shares), true)),
        }
        match self.texture.as_ref() {
            Some((field, _)) => crate::gpu::Weight::Pattern(field.view()),
            None => crate::gpu::Weight::Even(progress),
        }
    }
}

/// Where vertex `k` of `n` sits, -1 to 1: the mesh is finer toward the middle, and its
/// two middle vertices share one place.
fn vertex(k: usize, n: usize) -> f32 {
    let half = n / 2;
    let step = if k < half { k + 1 } else { k };
    let u = (step as f32 - half as f32) / (half - 1) as f32;
    u * u * u
}

/// For each pixel center along a side of `pixels`, its mesh cell and how far into it, 0 to 1.
fn cells(pixels: usize, n: usize) -> Vec<(usize, f32)> {
    let at: Vec<f32> = (0..n)
        .map(|k| (vertex(k, n) + 1.0) * 0.5 * pixels as f32)
        .collect();
    (0..pixels)
        .map(|pixel| {
            let p = pixel as f32 + 0.5;
            let cell = (0..n - 1)
                .rev()
                .find(|&k| at[k + 1] > at[k] && p >= at[k])
                .unwrap_or(0);
            let into = (p - at[cell]) / (at[cell + 1] - at[cell]);
            (cell, into.clamp(0.0, 1.0))
        })
        .collect()
}

/// Draws the shares at the mesh vertices as an image of `size`, row by row from the top.
fn raster(shares: &[f32], [w, h]: [usize; 2]) -> Vec<f32> {
    let [nx, ny] = MESH;
    let (columns, rows) = (cells(w, nx), cells(h, ny));
    let mut out = Vec::with_capacity(w * h);
    for &(j, b) in &rows {
        for &(i, a) in &columns {
            let at = |i: usize, j: usize| shares[j * nx + i];
            let (v00, v10, v01, v11) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
            // The diagonal of a cell runs across the direction to the middle of the image.
            let value = if (i < nx / 2 - 1) != (j < ny / 2 - 1) {
                if a >= b {
                    v00 + a * (v10 - v00) + b * (v11 - v10)
                } else {
                    v00 + b * (v01 - v00) + a * (v11 - v01)
                }
            } else if a + b <= 1.0 {
                v00 + a * (v10 - v00) + b * (v01 - v00)
            } else {
                v11 + (1.0 - a) * (v01 - v11) + (1.0 - b) * (v10 - v11)
            };
            out.push(value);
        }
    }
    out
}

/// The share of the second image at each mesh vertex, row by row from the top.
fn shares(
    pattern: BlendPattern,
    inward: bool,
    random: &[f32; 5],
    size: [usize; 2],
    progress: f32,
) -> Vec<f32> {
    let [nx, ny] = MESH;
    if pattern == BlendPattern::Zoom {
        return vec![progress; nx * ny];
    }
    let (levels, band) = levels(pattern, random, size);
    let turned = inward && pattern.has_two_directions();
    levels
        .iter()
        .map(|&level| match turned {
            true => 1.0 - weight(level, 1.0 - progress, band),
            false => weight(level, progress, band),
        })
        .collect()
}

/// The share of the second image where the level is `level`: it comes in at progress
/// `(1 - level) / (1 + band)` and is all there `band / (1 + band)` later, as measured in
/// MilkDrop 3.
fn weight(level: f32, progress: f32, band: f32) -> f32 {
    if progress >= 1.0 {
        return 1.0;
    }
    ((level - 1.0 + progress * (1.0 + band)) / band).clamp(0.0, 1.0)
}

/// Where the patterns of MilkDrop 3 have their middle, from the middle of the image in
/// half widths and half heights, y down. Every number of the patterns is measured on
/// captures of MilkDrop 3.37.
const MIDDLE: [f32; 2] = [-0.014, 0.023];
/// The patterns read the right and the top edge of the image as if they were here.
const LAST: [f32; 2] = [0.941, -0.917];
/// How much higher than wide MilkDrop 3 draws a round shape.
const TALL: f32 = 1.0054;
/// The level that a round shape gains per half width from its middle.
const REACH: f32 = 0.717;

/// A mesh vertex as the patterns see it.
#[derive(Debug, Clone, Copy)]
struct Place {
    /// Right and down from the middle of the patterns, in half widths and half heights.
    flat: [f32; 2],
    /// The same in one length for both: half of the longer side of the image.
    x: f32,
    y: f32,
    /// What a half width and a half height are in that length.
    half: [f32; 2],
}

impl Place {
    /// `at` runs from -1 to 1, from the left and from the top.
    fn new(at: [f32; 2], half: [f32; 2]) -> Place {
        let flat = [
            at[0].min(LAST[0]) - MIDDLE[0],
            at[1].max(LAST[1]) - MIDDLE[1],
        ];
        let [x, y] = [flat[0] * half[0], flat[1] * half[1]];
        Place { flat, x, y, half }
    }

    fn radius(&self) -> f32 {
        self.x.hypot(self.y)
    }

    /// The direction from the middle in turns: 0 to the right, a quarter downward.
    fn turn(&self) -> f32 {
        self.y.atan2(self.x) / std::f32::consts::TAU
    }

    /// How far the direction from the middle is from the nearest of `count` spokes, in
    /// turns; one spoke points along `turn`.
    fn spoke(&self, count: f32, turn: f32) -> f32 {
        let at = (self.turn() - turn) * count;
        (at - at.round()).abs() / count
    }
}

/// What a half width and a half height of an image are, in halves of its longer side.
/// MilkDrop 3 measures both sides rounded up to a multiple of 16.
fn halves(size: [usize; 2]) -> [f32; 2] {
    let [w, h] = size.map(|side| side.max(1).next_multiple_of(16) as f32);
    [(w / h).min(1.0), TALL * (h / w).min(1.0)]
}
/// The levels of a plasma: each random away from 0.5 adds its own field, and the sum is
/// spread over 0 to 1. plasma2 and plasma3 bend the levels over, so they have a second
/// edge; plasma3 is measured in part only and drawn like plasma2 otherwise.
fn plasma(pattern: BlendPattern, random: &[f32; 5], [narrow, tall]: [f32; 2]) -> Vec<f32> {
    let [nx, ny] = MESH;
    let third = pattern == BlendPattern::Plasma3;
    let fields = &plasma::FIELDS;
    // How strongly each random counts: random_1 by the height of the image, random_3 and
    // random_4 less in an upright one.
    let upright = 0.785 * (1.0 - narrow);
    let share = [tall, 1.538, 2.042 - upright, 2.066 - upright, 1.532];
    let mut levels: Vec<f32> = (0..nx * ny)
        .map(|v| {
            let at = |field: usize| f32::from(fields[field][v]) / 1000.0;
            let field = [
                at(0),
                at(1) + tall * at(2),
                at(3) + narrow * at(4),
                at(5) + narrow * at(6),
                at(7),
            ];
            (0..5)
                .map(|k| {
                    // plasma3 does not read the side of random_1.
                    let side = 0.5 - random[k];
                    let side = if third && k == 0 { side.abs() } else { side };
                    share[k] * side * field[k]
                })
                .sum()
        })
        .collect();
    let (low, high) = levels
        .iter()
        .fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
    if high - low < 1e-6 {
        // Every random at 0.5: plasma and plasma2 wait for the very end, plasma3 comes early.
        return vec![if third { 2.0f32.sin() } else { -1.0 }; nx * ny];
    }
    for level in &mut levels {
        let even = (*level - low) / (high - low);
        *level = match pattern {
            BlendPattern::Plasma => even,
            _ => (2.0 * even).sin(),
        };
    }
    levels
}

/// The level of each mesh vertex, row by row from the top, and the width of the soft
/// edge (`weight`).
fn levels(pattern: BlendPattern, random: &[f32; 5], size: [usize; 2]) -> (Vec<f32>, f32) {
    let [nx, ny] = MESH;
    let half = halves(size);
    // The edge of most patterns: random_1 and random_2 widen it.
    let wide = 0.0218 + 0.1395 * random[0] + 0.3366 * random[1];
    let band = match pattern {
        BlendPattern::Side => 0.1 + 0.2 * random[1],
        BlendPattern::Horizontal | BlendPattern::Vertical => 0.2,
        BlendPattern::Curtain => 0.3014,
        BlendPattern::Cercle
        | BlendPattern::Triangle
        | BlendPattern::Square
        | BlendPattern::Corner => wide,
        BlendPattern::Snail | BlendPattern::Snail2 | BlendPattern::Snail3 => wide / 2.0,
        BlendPattern::Patches | BlendPattern::Arrow => wide,
        BlendPattern::Donuts => wide / 3.0,
        BlendPattern::LinesVertical => 0.2106,
        BlendPattern::Stars => 0.1692,
        BlendPattern::Plasma => 0.1228 + 0.1272 * random[0],
        BlendPattern::Plasma2 | BlendPattern::Plasma3 => 0.2524 + 0.1456 * random[0],
        BlendPattern::Cross | BlendPattern::Cross2 => wide,
        BlendPattern::Checkerboard
        | BlendPattern::Cisor
        | BlendPattern::Wave
        | BlendPattern::Clock => wide / 3.0,
        BlendPattern::Bubbles => 0.1677,
        BlendPattern::LinesHorizontal => 0.174,
        BlendPattern::Nuclear => 0.1342,
        BlendPattern::Stars2 => 0.295,
        // An even mix, drawn in `shares`.
        BlendPattern::Zoom => 1.0,
    };
    if matches!(
        pattern,
        BlendPattern::Plasma | BlendPattern::Plasma2 | BlendPattern::Plasma3
    ) {
        return (plasma(pattern, random, half), band);
    }
    let mut levels = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        for i in 0..nx {
            let at = Place::new([vertex(i, nx), vertex(j, ny)], half);
            levels.push(level(pattern, random, &at).min(1.0));
        }
    }
    (levels, band)
}

/// The level of `pattern` at one mesh vertex.
fn level(pattern: BlendPattern, random: &[f32; 5], at: &Place) -> f32 {
    let Place { x, y, .. } = *at;
    match pattern {
        BlendPattern::Side => {
            let (sin, cos) = (random[0] * std::f32::consts::TAU).sin_cos();
            // In a wide image the wipe turns about a point below the middle. MilkDrop 3
            // also moves it sideways in an upright image, which tidewarp does not copy.
            let down = y + 1.0 - at.half[1];
            0.5 + 0.3593 * (cos * x - sin * down)
        }
        BlendPattern::Vertical => 0.5 + 0.3584 * at.flat[0],
        BlendPattern::Horizontal => 0.5047 - 0.3557 * at.flat[1],
        BlendPattern::Curtain => 0.5097 + 0.4897 * (1.6149 * at.flat[0]).cos(),
        BlendPattern::Cercle => REACH * at.radius(),
        BlendPattern::Triangle => REACH * std::f32::consts::FRAC_1_SQRT_2 * (x.abs() + y.abs()),
        BlendPattern::Square => REACH * x.abs().max(y.abs()),
        BlendPattern::Corner => {
            let [cx, cy] = [-0.4928 * at.half[0], 0.6858 * at.half[1]];
            REACH * (x - cx).hypot(y - cy)
        }
        // A wipe that turns with the distance from the middle.
        BlendPattern::Snail | BlendPattern::Snail2 | BlendPattern::Snail3 => {
            let (reach, twist, start) = match pattern {
                BlendPattern::Snail => (0.2533, 5.0646, 0.1917),
                BlendPattern::Snail2 => (0.2524, 12.6724, 0.1839),
                _ => (0.2472, 25.3211, 1.026),
            };
            let (radius, angle) = (at.radius(), at.turn() * std::f32::consts::TAU);
            0.4994 + reach * radius * (angle - twist * radius + start).cos()
        }
        BlendPattern::Patches => 0.4989 + 0.2494 * (5.0786 * x).sin() + 0.2496 * (5.0791 * y).cos(),
        // One ring: the level falls to a floor on it.
        BlendPattern::Donuts => {
            0.335 + 0.665 * (2.3416 * (at.radius() - 0.5265).abs() - 0.2212).clamp(0.0, 1.0)
        }
        BlendPattern::Arrow => {
            let (wide, high) = (x * x, y * y);
            0.9224 + 0.1408 * x - 0.0626 * wide
                + high * (-0.7241 + 0.4328 * x + 0.0969 * wide)
                + high * high * (-0.017 - 0.3803 * x)
        }
        // random_1 sets how many stripes there are.
        BlendPattern::LinesVertical => 0.6709 + 0.3419 * (30.5 * random[0] * x).sin(),
        BlendPattern::Stars => 0.2225 + 9.2907 * at.spoke(5.0, 0.115),
        BlendPattern::Cross | BlendPattern::Cross2 => {
            let arm = x.abs().min(y.abs());
            // cross2 leaves everything outside its arms to the very end.
            if pattern == BlendPattern::Cross2 && arm > 0.2923 {
                -1.0
            } else {
                1.0116 * arm
            }
        }
        BlendPattern::Checkerboard => {
            // The fields are counted from the bottom right of the image.
            let [right, bottom] = [0.9846 * at.half[0], 0.978 * at.half[1]];
            let cells =
                (5.0757 * (x - right) + 0.4604).cos() * (5.0785 * (y - bottom) + 4.2437).cos();
            (0.6668 + 0.3345 * cells).max(0.3)
        }
        // random_1, random_3 and random_4 move the bubbles.
        BlendPattern::Bubbles => {
            // Counted from the left of the image; random_1 moves them by many widths.
            let across = 5.0771 * (x + 0.9846 * at.half[0]) + 1.822
                - 100.0 * at.half[0] * random[0]
                + 0.5 * (random[2] - 0.5);
            let down = 5.0791 * y - 0.251 - 0.5 * (random[3] - 0.5);
            (0.6661 - 0.3327 * across.cos() * down.cos()).max(0.3)
        }
        BlendPattern::LinesHorizontal => 0.6667 - 0.3346 * (30.5 * random[0] * y).sin(),
        BlendPattern::Stars2 => 0.2266 + 19.4204 * at.spoke(10.0, 0.0571),
        BlendPattern::Nuclear => 0.2398 + 5.2737 * at.spoke(3.0, 0.0831),
        // One spoke that points down, measured in a flatter frame than the stars.
        BlendPattern::Clock => {
            let turn = (1.5272 * y).atan2(x) / std::f32::consts::TAU - 0.2503;
            0.3054 + 1.4528 * (turn - turn.round()).abs()
        }
        // Two blades that open from the bottom right corner.
        BlendPattern::Cisor => {
            let [cx, cy] = [0.994 * at.half[0], 0.992 * at.half[1]];
            let turn = (0.9913 * (y - cy)).atan2(x - cx) / std::f32::consts::TAU + 0.3856;
            (1.1647 - 10.0143 * (turn - turn.round()).abs()).max(0.3671)
        }
        // Rings around the bottom right corner.
        BlendPattern::Wave => {
            let [cx, cy] = [0.9862 * at.half[0], 0.979 * at.half[1]];
            let ring = ((x - cx).hypot(y - cy) - 1.1468) / 1.2377;
            (1.1516 - 1.5583 * 1.2377 * (ring - ring.round()).abs()).max(0.3346)
        }
        // Not drawn vertex by vertex: see `plasma` and `shares`.
        BlendPattern::Plasma
        | BlendPattern::Plasma2
        | BlendPattern::Plasma3
        | BlendPattern::Zoom => 0.5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [[usize; 2]; 2] = [[160, 90], [270, 480]];
    const RANDOM: [f32; 5] = [0.3, 0.6, 0.1, 0.8, 0.5];
    const WIDE: [usize; 2] = [640, 360];

    fn weights(mask: &mut Mask, size: [usize; 2], progress: f32) -> Vec<f32> {
        mask.weights(size, progress).unwrap().to_vec()
    }

    fn mean(values: &[f32]) -> f32 {
        values.iter().sum::<f32>() / values.len() as f32
    }

    /// The weights of `pattern` at 640x360 with every random at 0.5.
    fn drawn(pattern: BlendPattern, inward: bool, progress: f32) -> Vec<f32> {
        weights(
            &mut Mask::new(Some(pattern), inward, [0.5; 5]),
            WIDE,
            progress,
        )
    }

    fn at(weights: &[f32], x: usize, y: usize) -> f32 {
        weights[y * WIDE[0] + x]
    }

    /// A capture of MilkDrop 3.37 at 640x360 with a black first and a white second image:
    /// the name, the progress, `blending_direction=-1`, the randoms, and the levels of
    /// the pixels `PIN_AT`, 0 to 255.
    type Pin = (&'static str, f32, bool, [f32; 5], [u8; 6]);
    const PIN_AT: [[usize; 2]; 6] = [
        [80, 60],
        [320, 180],
        [560, 300],
        [200, 250],
        [480, 90],
        [40, 330],
    ];

    /// Checks the weights against captures, to `tolerance` of 255 levels.
    fn assert_pins(pins: &[Pin], tolerance: f32) {
        assert_pins_in(WIDE, PIN_AT, pins, tolerance);
    }

    /// `assert_pins` for captures of another window size, read at the pixels `at`.
    fn assert_pins_in(size: [usize; 2], at: [[usize; 2]; 6], pins: &[Pin], tolerance: f32) {
        for &(name, progress, inward, random, levels) in pins {
            let mut mask = Mask::new(BlendPattern::from_name(name), inward, random);
            let w = weights(&mut mask, size, progress);
            for ([x, y], level) in at.into_iter().zip(levels) {
                let drawn = w[y * size[0] + x] * 255.0;
                assert!(
                    (drawn - f32::from(level)).abs() <= tolerance,
                    "{name} {progress} {random:?} at {x},{y} of {size:?}: {drawn} for {level}"
                );
            }
        }
    }

    #[test]
    fn every_pattern_is_found_by_its_name_in_any_case() {
        for &pattern in BlendPattern::ALL {
            assert_eq!(BlendPattern::from_name(pattern.name()), Some(pattern));
            let upper = pattern.name().to_ascii_uppercase();
            assert_eq!(BlendPattern::from_name(&upper), Some(pattern));
        }
        assert_eq!(BlendPattern::ALL.len(), 30);
    }

    #[test]
    fn an_unknown_name_is_no_pattern() {
        assert_eq!(BlendPattern::from_name("cross3"), None);
        assert_eq!(BlendPattern::from_name(""), None);
    }

    #[test]
    fn the_mesh_is_finer_toward_the_middle_and_reaches_the_edges() {
        for n in MESH {
            assert_eq!((vertex(0, n), vertex(n - 1, n)), (-1.0, 1.0));
            assert_eq!((vertex(n / 2 - 1, n), vertex(n / 2, n)), (0.0, 0.0));
            let steps: Vec<f32> = (1..n / 2)
                .map(|k| vertex(k, n) - vertex(k - 1, n))
                .collect();
            assert!(steps.windows(2).all(|pair| pair[1] < pair[0]), "{steps:?}");
        }
    }

    #[test]
    fn the_mesh_draws_one_share_flat_and_a_slope_straight() {
        let [nx, ny] = MESH;
        for size in SIZES {
            let flat = raster(&vec![0.25; nx * ny], size);
            assert_eq!(flat.len(), size[0] * size[1]);
            assert!(flat.iter().all(|&w| (w - 0.25).abs() < 1e-6));

            // A share that follows the place of each vertex from left to right.
            let slope: Vec<f32> = (0..nx * ny).map(|k| vertex(k % nx, nx)).collect();
            let drawn = raster(&slope, size);
            for (x, &w) in drawn[..size[0]].iter().enumerate() {
                let expected = (x as f32 + 0.5) / size[0] as f32 * 2.0 - 1.0;
                assert!((w - expected).abs() < 1e-4, "{x} {w} {expected}");
            }
        }
    }

    #[test]
    fn progress_0_shows_only_the_first_image_and_1_only_the_second() {
        for &pattern in BlendPattern::ALL {
            for inward in [false, true] {
                let mut mask = Mask::new(Some(pattern), inward, RANDOM);
                assert!(weights(&mut mask, SIZES[0], 0.0).iter().all(|&w| w == 0.0));
                assert!(weights(&mut mask, SIZES[0], 1.0).iter().all(|&w| w == 1.0));
            }
        }
    }

    #[test]
    fn the_second_image_only_grows_with_the_progress() {
        for &pattern in BlendPattern::ALL {
            for inward in [false, true] {
                let mut mask = Mask::new(Some(pattern), inward, RANDOM);
                let mut last = weights(&mut mask, SIZES[0], 0.0);
                for step in 1..=20 {
                    let now = weights(&mut mask, SIZES[0], step as f32 / 20.0);
                    assert!(
                        now.iter().zip(&last).all(|(now, last)| *now >= last - 1e-6),
                        "{pattern:?} at step {step}"
                    );
                    last = now;
                }
            }
        }
    }

    #[test]
    fn every_share_stays_between_0_and_1() {
        for &pattern in BlendPattern::ALL {
            for size in SIZES {
                let mut mask = Mask::new(Some(pattern), false, RANDOM);
                for progress in [0.1, 0.35, 0.5, 0.8] {
                    let w = weights(&mut mask, size, progress);
                    assert_eq!(w.len(), size[0] * size[1]);
                    assert!(w.iter().all(|w| (0.0..=1.0).contains(w)), "{pattern:?}");
                }
            }
        }
    }

    #[test]
    fn a_mask_follows_a_new_size_and_progress_and_no_pattern_mixes_evenly() {
        let mut mask = Mask::new(Some(BlendPattern::Square), true, [0.5; 5]);
        assert_eq!(mask.weights([8, 4], 0.5).unwrap().len(), 32);
        assert_eq!(mask.weights([4, 2], 0.5).unwrap().len(), 8);
        let half = mean(&weights(&mut mask, [64, 36], 0.5));
        assert!(mean(&weights(&mut mask, [64, 36], 0.7)) > half);
        assert_eq!(mean(&weights(&mut mask, [64, 36], 0.5)), half);

        let mut even = Mask::new(None, true, [0.5; 5]);
        assert!(even.weights([4, 2], 0.5).is_none());
        let mut colors = vec![[1.0, 1.0, 1.0]; 8];
        even.mix_into(&mut colors, &[[0.0; 3]; 8], [4, 2], 0.25);
        assert_eq!(colors, [[0.25; 3]; 8]);
    }

    #[test]
    fn the_randoms_change_a_plasma_and_the_same_randoms_repeat_it() {
        let drawn = |random| {
            let mut mask = Mask::new(Some(BlendPattern::Plasma), true, random);
            weights(&mut mask, SIZES[0], 0.5)
        };
        assert_eq!(
            drawn([0.1, 0.2, 0.3, 0.4, 0.5]),
            drawn([0.1, 0.2, 0.3, 0.4, 0.5])
        );
        assert_ne!(
            drawn([0.1, 0.2, 0.3, 0.4, 0.5]),
            drawn([0.1, 0.2, 0.3, 0.4, 0.6])
        );
    }

    #[test]
    fn the_straight_wipes_match_the_captures_of_milkdrop_3() {
        assert_pins(
            &[
                (
                    "side",
                    0.5,
                    false,
                    [0.9, 0.5, 0.5, 0.5, 0.5],
                    [0, 242, 255, 165, 255, 52],
                ),
                (
                    "side",
                    0.75,
                    false,
                    [0.5; 5],
                    [255, 255, 158, 255, 255, 255],
                ),
                (
                    "side",
                    0.5,
                    false,
                    [0.3, 0.5, 0.5, 0.5, 0.5],
                    [220, 0, 0, 0, 11, 0],
                ),
                ("vertical", 0.5, false, [0.5; 5], [0, 135, 255, 0, 255, 0]),
                ("vertical", 0.6, false, [0.5; 5], [0, 255, 255, 116, 255, 0]),
                ("horizontal", 0.5, false, [0.5; 5], [255, 134, 0, 0, 255, 0]),
                ("horizontal", 0.2, false, [0.5; 5], [11, 0, 0, 0, 0, 0]),
                ("curtain", 0.25, false, [0.5; 5], [29, 255, 21, 207, 139, 0]),
                ("zoom", 0.5, false, [0.5; 5], [127; 6]),
                ("zoom", 0.1, false, [0.5; 5], [25; 6]),
            ],
            12.0,
        );
    }

    #[test]
    fn random_1_turns_a_side_wipe_and_random_2_widens_its_edge() {
        let side = |random: [f32; 5]| {
            weights(
                &mut Mask::new(Some(BlendPattern::Side), false, random),
                WIDE,
                0.5,
            )
        };
        let right = side([0.0, 0.5, 0.5, 0.5, 0.5]);
        assert_eq!((at(&right, 40, 180), at(&right, 600, 180)), (0.0, 1.0));
        // The wipe turns around a point below the middle, so the top comes in late.
        let top = side([0.25, 0.5, 0.5, 0.5, 0.5]);
        assert!(at(&top, 320, 10) > 0.6 && at(&top, 320, 350) == 0.0);
        let left = side([0.5, 0.5, 0.5, 0.5, 0.5]);
        assert_eq!((at(&left, 40, 180), at(&left, 600, 180)), (1.0, 0.0));

        let soft = |w: &[f32]| w.iter().filter(|&&w| w > 0.05 && w < 0.95).count();
        assert!(
            soft(&side([0.5, 0.9, 0.5, 0.5, 0.5])) > 2 * soft(&side([0.5, 0.1, 0.5, 0.5, 0.5]))
        );
    }

    #[test]
    fn the_straight_wipes_ignore_the_direction() {
        let straight = [
            BlendPattern::Side,
            BlendPattern::Curtain,
            BlendPattern::Zoom,
            BlendPattern::Horizontal,
            BlendPattern::Vertical,
        ];
        for pattern in straight {
            assert_eq!(drawn(pattern, false, 0.4), drawn(pattern, true, 0.4));
        }
        // The second image comes from the top and from the right.
        let horizontal = drawn(BlendPattern::Horizontal, false, 0.5);
        assert_eq!(
            (at(&horizontal, 320, 20), at(&horizontal, 320, 340)),
            (1.0, 0.0)
        );
        let vertical = drawn(BlendPattern::Vertical, false, 0.5);
        assert_eq!(
            (at(&vertical, 20, 180), at(&vertical, 620, 180)),
            (0.0, 1.0)
        );
        let curtain = drawn(BlendPattern::Curtain, false, 0.2);
        assert!(at(&curtain, 320, 180) > 0.5 && at(&curtain, 5, 180) == 0.0);
        assert!(
            drawn(BlendPattern::Zoom, false, 0.3)
                .iter()
                .all(|&w| w == 0.3)
        );
    }

    #[test]
    fn the_round_patterns_match_the_captures_of_milkdrop_3() {
        assert_pins(
            &[
                ("cercle", 0.5, false, [0.5; 5], [223, 0, 229, 0, 57, 255]),
                ("cercle", 0.25, true, [0.5; 5], [0, 255, 0, 15, 0, 0]),
                ("triangle", 0.5, false, [0.5; 5], [200, 0, 202, 0, 43, 251]),
                (
                    "triangle",
                    0.75,
                    true,
                    [0.5; 5],
                    [255, 255, 255, 255, 255, 242],
                ),
                ("square", 0.5, false, [0.5; 5], [154, 0, 175, 0, 5, 217]),
                (
                    "square",
                    0.5,
                    false,
                    [0.5, 0.9, 0.5, 0.5, 0.5],
                    [144, 0, 159, 0, 44, 200],
                ),
                ("square", 0.3, false, [0.5; 5], [0, 0, 0, 0, 0, 27]),
                ("corner", 0.5, false, [0.5; 5], [221, 95, 255, 0, 255, 0]),
                ("corner", 0.25, true, [0.5; 5], [0, 0, 0, 146, 0, 51]),
            ],
            6.0,
        );
    }

    #[test]
    fn a_circle_comes_from_the_corners_or_from_the_middle_and_stays_round() {
        let outside = drawn(BlendPattern::Cercle, false, 0.5);
        assert_eq!((at(&outside, 320, 180), at(&outside, 40, 330)), (0.0, 1.0));
        let inside = drawn(BlendPattern::Cercle, true, 0.3);
        assert_eq!((at(&inside, 315, 184), at(&inside, 40, 330)), (1.0, 0.0));
        // As far from the middle of the pattern across as down, in pixels.
        let mut soft = 0;
        for far in (20..=160).step_by(10) {
            let (across, down) = (at(&inside, 315 + far, 184), at(&inside, 315, 184 + far));
            assert!((across - down).abs() < 0.12, "{far}: {across} {down}");
            soft += usize::from(across > 0.05 && across < 0.95);
        }
        assert!(soft >= 3);
    }

    #[test]
    fn the_other_direction_is_the_negative_at_the_rest_of_the_progress() {
        let round = [
            BlendPattern::Cercle,
            BlendPattern::Triangle,
            BlendPattern::Corner,
        ];
        for pattern in round {
            let (out, turned) = (drawn(pattern, false, 0.3), drawn(pattern, true, 0.7));
            assert!(
                out.iter()
                    .zip(&turned)
                    .all(|(a, b)| (a + b - 1.0).abs() < 1e-5),
                "{pattern:?}"
            );
        }
        // A square has one direction only.
        assert_eq!(
            drawn(BlendPattern::Square, false, 0.4),
            drawn(BlendPattern::Square, true, 0.4)
        );
    }

    #[test]
    fn four_patterns_have_two_directions_and_the_others_ignore_the_direction() {
        for &pattern in BlendPattern::ALL {
            let two = drawn(pattern, false, 0.4) != drawn(pattern, true, 0.4);
            assert_eq!(two, pattern.has_two_directions(), "{pattern:?}");
        }
    }

    #[test]
    fn the_snails_match_the_captures_of_milkdrop_3() {
        assert_pins(
            &[
                ("snail", 0.5, false, [0.5; 5], [255, 135, 0, 251, 0, 19]),
                (
                    "snail",
                    0.5,
                    false,
                    [0.9, 0.5, 0.5, 0.5, 0.5],
                    [255, 134, 0, 247, 0, 22],
                ),
                ("snail", 0.45, false, [0.5; 5], [255, 24, 0, 179, 0, 0]),
                ("snail2", 0.5, false, [0.5; 5], [239, 133, 39, 16, 99, 0]),
            ],
            8.0,
        );
    }

    #[test]
    fn a_snail_shows_only_near_half_of_the_progress() {
        let snails = [
            BlendPattern::Snail,
            BlendPattern::Snail2,
            BlendPattern::Snail3,
        ];
        for pattern in snails {
            assert!(drawn(pattern, false, 0.1).iter().all(|&w| w == 0.0));
            assert!(drawn(pattern, false, 0.9).iter().all(|&w| w == 1.0));
            let half = mean(&drawn(pattern, false, 0.5));
            assert!((half - 0.5).abs() < 0.06, "{pattern:?} {half}");
        }
    }

    #[test]
    fn the_blobs_rings_and_rays_match_the_captures_of_milkdrop_3() {
        assert_pins(
            &[
                ("patches", 0.5, false, [0.5; 5], [138, 255, 0, 14, 229, 167]),
                (
                    "patches",
                    0.5,
                    false,
                    [0.5, 0.1, 0.5, 0.5, 0.5],
                    [144, 255, 0, 0, 254, 180],
                ),
                ("donuts", 0.5, false, [0.5; 5], [254, 255, 255, 3, 0, 255]),
                ("donuts", 0.4, false, [0.5; 5], [167, 255, 182, 0, 0, 255]),
                (
                    "arrow",
                    0.5,
                    false,
                    [0.5; 5],
                    [246, 255, 255, 255, 255, 169],
                ),
                (
                    "arrow",
                    0.5,
                    false,
                    [0.5, 0.1, 0.5, 0.5, 0.5],
                    [255, 255, 255, 255, 255, 184],
                ),
                (
                    "linesvertical",
                    0.5,
                    false,
                    [0.5; 5],
                    [255, 255, 179, 255, 255, 189],
                ),
            ],
            12.0,
        );
    }

    #[test]
    fn random_1_sets_the_number_of_vertical_stripes() {
        let stripes = |random_1: f32| {
            let random = [random_1, 0.5, 0.5, 0.5, 0.5];
            let w = weights(
                &mut Mask::new(Some(BlendPattern::LinesVertical), false, random),
                WIDE,
                0.5,
            );
            let row = &w[180 * WIDE[0]..181 * WIDE[0]];
            row.windows(2)
                .filter(|pair| pair[0] < 0.5 && pair[1] >= 0.5)
                .count()
        };
        assert!(stripes(0.1) <= 2);
        assert!((4..=6).contains(&stripes(0.5)), "{}", stripes(0.5));
        assert!(stripes(0.9) >= 7);
    }

    /// How often the second image starts on a walk around the middle of the pattern.
    fn rays(pattern: BlendPattern) -> usize {
        let w = drawn(pattern, false, 0.5);
        let on_circle: Vec<f32> = (0..720)
            .map(|step| {
                let (sin, cos) = (step as f32 / 720.0 * std::f32::consts::TAU).sin_cos();
                at(
                    &w,
                    (315.5 + 150.0 * cos) as usize,
                    (184.0 + 150.0 * sin) as usize,
                )
            })
            .collect();
        (0..720)
            .filter(|&k| on_circle[k] < 0.5 && on_circle[(k + 1) % 720] >= 0.5)
            .count()
    }

    #[test]
    fn stars_has_five_rays() {
        assert_eq!(rays(BlendPattern::Stars), 5);
    }

    #[test]
    fn the_plasmas_match_the_captures_of_milkdrop_3() {
        assert_pins(
            &[
                (
                    "plasma",
                    0.5,
                    false,
                    [0.1, 0.5, 0.5, 0.5, 0.5],
                    [177, 255, 255, 255, 255, 171],
                ),
                (
                    "plasma",
                    0.5,
                    false,
                    [0.9, 0.5, 0.5, 0.5, 0.5],
                    [67, 0, 0, 0, 0, 72],
                ),
                (
                    "plasma",
                    0.5,
                    false,
                    [0.2, 0.8, 0.35, 0.9, 0.6],
                    [255, 248, 0, 255, 255, 210],
                ),
                (
                    "plasma",
                    0.5,
                    false,
                    [0.9, 0.3, 0.7, 0.1, 0.25],
                    [0, 0, 255, 4, 0, 191],
                ),
                (
                    "plasma2",
                    0.3,
                    false,
                    [0.9, 0.3, 0.7, 0.1, 0.25],
                    [0, 31, 252, 68, 0, 205],
                ),
                ("plasma2", 0.3, false, [0.5; 5], [0; 6]),
            ],
            16.0,
        );
    }

    #[test]
    fn a_plasma_with_every_random_at_half_is_flat_and_one_random_turns_it_over() {
        for pattern in [BlendPattern::Plasma, BlendPattern::Plasma2] {
            let flat = drawn(pattern, false, 0.9);
            assert!(flat.iter().all(|&w| w == flat[0]), "{pattern:?}");
        }
        let plasma = |random_3: f32| {
            let random = [0.5, 0.5, random_3, 0.5, 0.5];
            weights(
                &mut Mask::new(Some(BlendPattern::Plasma), false, random),
                WIDE,
                0.5,
            )
        };
        // How far a random is from 0.5 does not count, only the side.
        let (low, lower, high) = (plasma(0.3), plasma(0.1), plasma(0.8));
        assert!(low.iter().zip(&lower).all(|(a, b)| (a - b).abs() < 1e-3));
        assert!(
            low.iter()
                .zip(&high)
                .all(|(a, b)| (a + b - 1.0).abs() < 1e-3)
        );
        assert!(low.contains(&0.0) && low.contains(&1.0));
    }

    #[test]
    fn the_other_patterns_match_the_captures_of_milkdrop_3() {
        assert_pins(
            &[
                (
                    "clock",
                    0.5,
                    false,
                    [0.5; 5],
                    [255, 255, 175, 120, 255, 146],
                ),
                ("clock", 0.4, false, [0.5; 5], [255, 255, 0, 0, 255, 0]),
                ("cisor", 0.5, false, [0.5; 5], [255, 255, 255, 3, 252, 0]),
                ("wave", 0.5, false, [0.5; 5], [147, 255, 142, 255, 255, 47]),
                (
                    "checkerboard",
                    0.5,
                    false,
                    [0.5; 5],
                    [138, 255, 84, 0, 232, 255],
                ),
                (
                    "bubbles",
                    0.5,
                    false,
                    [0.5; 5],
                    [115, 74, 255, 208, 226, 157],
                ),
                (
                    "bubbles",
                    0.5,
                    false,
                    [0.9, 0.5, 0.5, 0.5, 0.5],
                    [255, 255, 250, 255, 255, 255],
                ),
                (
                    "bubbles",
                    0.5,
                    false,
                    [0.5, 0.5, 0.9, 0.5, 0.5],
                    [139, 154, 255, 157, 234, 157],
                ),
                (
                    "lineshorizontal",
                    0.5,
                    false,
                    [0.5; 5],
                    [145, 255, 255, 253, 49, 173],
                ),
                ("cross", 0.5, false, [0.5; 5], [47, 0, 33, 0, 0, 105]),
                ("cross", 0.7, false, [0.5; 5], [237, 0, 227, 94, 183, 255]),
                ("cross2", 0.9, false, [0.5; 5], [0, 136, 15, 253, 79, 0]),
                ("cross2", 0.8, false, [0.5; 5], [0, 12, 15, 215, 75, 0]),
            ],
            20.0,
        );
    }

    #[test]
    fn the_sides_of_an_image_count_in_steps_of_16() {
        assert_eq!(halves([640, 360]), halves([640, 368]));
        assert_eq!(halves([500, 500]), [1.0, TALL]);
        assert_eq!(halves([512, 288]), [1.0, TALL * 288.0 / 512.0]);
        assert_eq!(halves([400, 600]), [400.0 / 608.0, TALL]);
    }

    #[test]
    fn random_1_moves_the_bubbles_a_whole_turn_every_sixteenth() {
        assert_pins(
            &[(
                "bubbles",
                0.5,
                false,
                [0.52, 0.5, 0.5, 0.5, 0.5],
                [251, 171, 248, 255, 255, 255],
            )],
            12.0,
        );
        let bubbles = |random_1: f32| {
            let random = [random_1, 0.5, 0.5, 0.5, 0.5];
            weights(
                &mut Mask::new(Some(BlendPattern::Bubbles), false, random),
                WIDE,
                0.5,
            )
        };
        let (first, turned) = (bubbles(0.2), bubbles(0.2 + std::f32::consts::TAU / 100.0));
        assert!(first.iter().zip(&turned).all(|(a, b)| (a - b).abs() < 1e-3));
        assert_ne!(first, bubbles(0.21));
    }

    #[test]
    fn a_plasma_follows_the_shape_of_the_image() {
        let mean_of = |random: [f32; 5], size: [usize; 2]| {
            mean(&weights(
                &mut Mask::new(Some(BlendPattern::Plasma), false, random),
                size,
                0.5,
            ))
        };
        // random_5 alone stretches with the image; with random_2 the picture changes.
        let stretched = [0.5, 0.5, 0.5, 0.5, 0.3];
        assert!((mean_of(stretched, WIDE) - mean_of(stretched, [500, 500])).abs() < 0.005);
        let reshaped = [0.5, 0.3, 0.5, 0.5, 0.5];
        assert!((mean_of(reshaped, WIDE) - mean_of(reshaped, [500, 500])).abs() > 0.02);
    }

    #[test]
    fn a_square_image_matches_the_captures_of_milkdrop_3() {
        let at = [
            [60, 80],
            [250, 250],
            [440, 420],
            [150, 350],
            [380, 120],
            [30, 470],
        ];
        let pins: [Pin; 9] = [
            (
                "checkerboard",
                0.5,
                false,
                [0.5; 5],
                [255, 255, 153, 255, 252, 255],
            ),
            (
                "bubbles",
                0.5,
                false,
                [0.5; 5],
                [105, 80, 218, 255, 20, 184],
            ),
            ("cercle", 0.5, false, [0.5; 5], [255, 0, 255, 19, 175, 255]),
            (
                "side",
                0.5,
                false,
                [0.375, 0.5, 0.5, 0.5, 0.5],
                [255, 128, 0, 127, 129, 126],
            ),
            (
                "side",
                0.35,
                true,
                [0.3, 0.7, 0.5, 0.5, 0.5],
                [246, 0, 0, 0, 63, 0],
            ),
            (
                "plasma",
                0.65,
                true,
                [0.62, 0.2, 0.8, 0.4, 0.33],
                [0, 4, 255, 1, 0, 17],
            ),
            (
                "plasma2",
                0.65,
                false,
                [0.62, 0.2, 0.8, 0.4, 0.33],
                [165, 190, 255, 158, 0, 172],
            ),
            (
                "lineshorizontal",
                0.5,
                false,
                [0.5; 5],
                [126, 255, 168, 228, 254, 146],
            ),
            ("snail2", 0.3, false, [0.5; 5], [0, 0, 59, 0, 0, 93]),
        ];
        assert_pins_in([500, 500], at, &pins, 12.0);
    }

    #[test]
    fn an_upright_image_matches_the_captures_of_milkdrop_3() {
        let at = [
            [50, 100],
            [200, 300],
            [350, 500],
            [120, 420],
            [300, 150],
            [25, 570],
        ];
        let pins: [Pin; 4] = [
            (
                "bubbles",
                0.5,
                false,
                [0.3, 0.5, 0.5, 0.5, 0.5],
                [253, 255, 255, 229, 255, 255],
            ),
            (
                "bubbles",
                0.5,
                false,
                [0.5; 5],
                [255, 255, 255, 240, 255, 255],
            ),
            ("cercle", 0.5, false, [0.5; 5], [224, 0, 213, 5, 77, 255]),
            (
                "plasma",
                0.65,
                true,
                [0.62, 0.2, 0.8, 0.4, 0.33],
                [1, 4, 255, 0, 0, 0],
            ),
        ];
        assert_pins_in([400, 600], at, &pins, 12.0);
    }

    #[test]
    fn the_straight_wipes_stay_in_the_middle_of_an_upright_image() {
        let size = [400, 600];
        let half =
            |pattern, random| weights(&mut Mask::new(Some(pattern), false, random), size, 0.5);
        let at = |w: &[f32], x: usize, y: usize| w[y * size[0] + x];
        let vertical = half(BlendPattern::Vertical, [0.5; 5]);
        assert_eq!(
            (at(&vertical, 10, 300), at(&vertical, 390, 300)),
            (0.0, 1.0)
        );
        assert!((at(&vertical, 200, 300) - 0.5).abs() < 0.1);
        let horizontal = half(BlendPattern::Horizontal, [0.5; 5]);
        assert_eq!(
            (at(&horizontal, 200, 10), at(&horizontal, 200, 590)),
            (1.0, 0.0)
        );
        assert!((at(&horizontal, 200, 300) - 0.5).abs() < 0.1);
        let curtain = half(BlendPattern::Curtain, [0.5; 5]);
        assert!((at(&curtain, 100, 300) - at(&curtain, 300, 300)).abs() < 0.1);
        let side = half(BlendPattern::Side, [0.0, 0.5, 0.5, 0.5, 0.5]);
        assert!((at(&side, 200, 300) - 0.5).abs() < 0.1);
    }

    #[test]
    fn stars2_has_ten_rays_and_nuclear_three_wedges() {
        assert_eq!(rays(BlendPattern::Stars2), 10);
        assert_eq!(rays(BlendPattern::Nuclear), 3);
    }

    #[test]
    fn cross2_leaves_the_corners_to_the_very_end() {
        let late = drawn(BlendPattern::Cross2, false, 0.99);
        assert_eq!((at(&late, 30, 30), at(&late, 610, 330)), (0.0, 0.0));
        assert_eq!(at(&late, 380, 60), 1.0);
        let cross = drawn(BlendPattern::Cross, false, 0.99);
        assert_eq!((at(&cross, 30, 30), at(&cross, 610, 330)), (1.0, 1.0));
    }
}
