//! Comfort limits: caps on motion speed and on fast brightness changes.

use crate::canvas::Rgb;
use crate::warp::Mesh;

/// How strongly the engine limits motion and flashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ComfortMode {
    /// No limits: presets look as their authors wrote them.
    Off,
    /// Limits only extreme motion and flashing.
    #[default]
    Standard,
    /// Slow, soft motion for people who get motion sickness from visualizers.
    Calm,
}

/// Fastest allowed motion, in shorter-screen-sides per second (95th percentile of the mesh).
const STANDARD_SPEED: f64 = 0.6;
const CALM_SPEED: f64 = 0.15;
/// How fast the motion scale follows its target, per step; smooths out pumping.
const SCALE_FOLLOW: f64 = 0.15;
/// Largest allowed brightness change of any tile in one step.
const STANDARD_FLASH: f32 = 0.1;
const CALM_FLASH: f32 = 0.02;
/// Brightest color Calm mode shows.
const CALM_PEAK: f32 = 0.8;
/// The flash limiter compares brightness in this many tiles per side.
const TILES: usize = 8;
/// Shortest preset blend in Calm mode, in seconds.
pub(crate) const CALM_BLEND_SECONDS: f64 = 5.0;

impl ComfortMode {
    fn max_speed(self) -> Option<f64> {
        match self {
            ComfortMode::Off => None,
            ComfortMode::Standard => Some(STANDARD_SPEED),
            ComfortMode::Calm => Some(CALM_SPEED),
        }
    }

    fn max_flash(self) -> Option<f32> {
        match self {
            ComfortMode::Off => None,
            ComfortMode::Standard => Some(STANDARD_FLASH),
            ComfortMode::Calm => Some(CALM_FLASH),
        }
    }
}

/// Scales a preset's mesh motion down when it moves faster than the mode allows.
#[derive(Debug, Clone)]
pub(crate) struct MotionLimiter {
    scale: f64,
}

impl Default for MotionLimiter {
    fn default() -> MotionLimiter {
        MotionLimiter { scale: 1.0 }
    }
}

impl MotionLimiter {
    /// Limits the mesh motion of one step and returns the scale it applied.
    pub(crate) fn apply(
        &mut self,
        mesh: &mut Mesh,
        aspect: [f64; 2],
        steps_per_second: f64,
        mode: ComfortMode,
    ) -> f64 {
        let Some(max_speed) = mode.max_speed() else {
            self.scale = 1.0;
            return 1.0;
        };
        let mut speeds: Vec<f64> = mesh
            .displacements()
            .map(|d| (d[0] * aspect[0]).hypot(d[1] * aspect[1]) * steps_per_second)
            .collect();
        let index = (speeds.len() * 95 / 100).min(speeds.len() - 1);
        let (_, p95, _) = speeds.select_nth_unstable_by(index, f64::total_cmp);
        let target = if *p95 > max_speed {
            max_speed / *p95
        } else {
            1.0
        };
        // Slow down at once, speed up again gently.
        self.scale = if target < self.scale {
            target
        } else {
            self.scale + (target - self.scale) * SCALE_FOLLOW
        };
        if self.scale < 1.0 {
            mesh.scale_motion(self.scale);
        }
        self.scale
    }
}

/// Slows down fast brightness changes, measured per tile, between displayed frames.
#[derive(Debug, Clone, Default)]
pub(crate) struct FlashLimiter {
    shown: Vec<Rgb>,
}

fn luminance(c: Rgb) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn tile_luminance(colors: &[Rgb], width: usize, height: usize) -> Vec<f32> {
    let mut sums = vec![0.0f32; TILES * TILES];
    let mut counts = vec![0u32; TILES * TILES];
    for (i, c) in colors.iter().enumerate() {
        let (x, y) = (i % width, i / width);
        let tile = (y * TILES / height) * TILES + x * TILES / width;
        sums[tile] += luminance(*c);
        counts[tile] += 1;
    }
    sums.iter()
        .zip(&counts)
        .map(|(s, n)| if *n == 0 { 0.0 } else { s / *n as f32 })
        .collect()
}

impl FlashLimiter {
    /// Limits `colors` against the last shown frame, once per simulation step. Returns
    /// true when it slowed the change down.
    pub(crate) fn apply(
        &mut self,
        colors: &mut [Rgb],
        width: usize,
        height: usize,
        mode: ComfortMode,
    ) -> bool {
        if mode == ComfortMode::Calm {
            for c in colors.iter_mut() {
                *c = c.map(|v| v.min(CALM_PEAK));
            }
        }
        let Some(max_flash) = mode.max_flash() else {
            self.shown.clear();
            return false;
        };
        let mut limited = false;
        if self.shown.len() == colors.len() {
            let before = tile_luminance(&self.shown, width, height);
            let after = tile_luminance(colors, width, height);
            let change = before
                .iter()
                .zip(&after)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            if change > max_flash {
                let keep = max_flash / change;
                for (c, old) in colors.iter_mut().zip(&self.shown) {
                    *c = std::array::from_fn(|k| old[k] + (c[k] - old[k]) * keep);
                }
                limited = true;
            }
        }
        self.shown.clear();
        self.shown.extend_from_slice(colors);
        limited
    }

    /// The last frame this limiter let through, to show again between simulation steps.
    pub(crate) fn shown(&self) -> &[Rgb] {
        &self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zooming_mesh(amount: f64) -> Mesh {
        let mut mesh = Mesh::new(8, 8);
        for row in 0..=8 {
            for col in 0..=8 {
                let [x, y] = mesh.position(col, row);
                mesh.set_source(
                    col,
                    row,
                    [
                        0.5 + (x - 0.5) * (1.0 - amount),
                        0.5 + (y - 0.5) * (1.0 - amount),
                    ],
                );
            }
        }
        mesh
    }

    fn p95_speed(mesh: &Mesh) -> f64 {
        let mut speeds: Vec<f64> = mesh
            .displacements()
            .map(|d| d[0].hypot(d[1]) * 30.0)
            .collect();
        speeds.sort_by(f64::total_cmp);
        speeds[speeds.len() * 95 / 100]
    }

    #[test]
    fn calm_mode_caps_fast_zoom() {
        let mut mesh = zooming_mesh(0.05);
        assert!(p95_speed(&mesh) > CALM_SPEED);
        let scale = MotionLimiter::default().apply(&mut mesh, [1.0, 1.0], 30.0, ComfortMode::Calm);
        assert!(scale < 1.0);
        assert!(p95_speed(&mesh) <= CALM_SPEED + 1e-9);
    }

    #[test]
    fn slow_motion_passes_and_off_mode_never_limits() {
        let mut slow = zooming_mesh(0.001);
        assert_eq!(
            MotionLimiter::default().apply(&mut slow, [1.0, 1.0], 30.0, ComfortMode::Calm),
            1.0
        );
        let mut fast = zooming_mesh(0.2);
        let before = p95_speed(&fast);
        assert_eq!(
            MotionLimiter::default().apply(&mut fast, [1.0, 1.0], 30.0, ComfortMode::Off),
            1.0
        );
        assert_eq!(p95_speed(&fast), before);
    }

    #[test]
    fn the_motion_scale_recovers_gently() {
        let mut limiter = MotionLimiter::default();
        limiter.apply(&mut zooming_mesh(0.1), [1.0, 1.0], 30.0, ComfortMode::Calm);
        let low = limiter.scale;
        let next = limiter.apply(&mut zooming_mesh(0.0), [1.0, 1.0], 30.0, ComfortMode::Calm);
        assert!(next > low && next < 1.0);
    }

    #[test]
    fn flashing_frames_change_brightness_slowly() {
        let mut limiter = FlashLimiter::default();
        let (w, h) = (16, 16);
        let mut last = 0.0;
        for step in 0..20 {
            let value = if step % 2 == 0 { 0.0 } else { 1.0 };
            let mut colors = vec![[value; 3]; w * h];
            limiter.apply(&mut colors, w, h, ComfortMode::Standard);
            let now = luminance(colors[0]);
            if step > 0 {
                assert!((now - last).abs() <= STANDARD_FLASH + 1e-6);
            }
            last = now;
        }
    }

    #[test]
    fn a_flash_in_one_tile_is_also_limited() {
        let mut limiter = FlashLimiter::default();
        let (w, h) = (16, 16);
        let mut dark = vec![[0.0; 3]; w * h];
        limiter.apply(&mut dark, w, h, ComfortMode::Calm);
        let mut spot = vec![[0.0; 3]; w * h];
        spot[0] = [1.0; 3];
        spot[1] = [1.0; 3];
        assert!(limiter.apply(&mut spot, w, h, ComfortMode::Calm));
        assert!(spot[0][0] < 0.5);
    }

    #[test]
    fn calm_mode_limits_peak_brightness() {
        let mut colors = vec![[1.0, 0.5, 0.9]];
        FlashLimiter::default().apply(&mut colors, 1, 1, ComfortMode::Calm);
        assert_eq!(colors[0], [0.8, 0.5, 0.8]);
    }
}
