//! The photosensitivity mode: limits on fast brightness changes and on peak brightness.

use crate::canvas::Rgb;

/// How the engine treats flashing light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ComfortMode {
    /// Presets look as their authors wrote them.
    #[default]
    Off,
    /// For viewers who are sensitive to flashing light: brightness changes slowly, the
    /// brightest colors are dimmed and presets change only by slow blends. It reduces
    /// flashing; it cannot promise that no image triggers a reaction.
    Photosensitive,
}

/// Largest brightness change of any tile per second in [`ComfortMode::Photosensitive`].
const FLASH_PER_SECOND: f32 = 0.6;
/// Brightest color value [`ComfortMode::Photosensitive`] shows.
const PEAK: f32 = 0.8;
/// The flash limiter compares brightness in this many tiles per side.
const TILES: usize = 8;
/// Shortest preset blend in [`ComfortMode::Photosensitive`], in seconds.
pub(crate) const PHOTOSENSITIVE_BLEND_SECONDS: f64 = 5.0;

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
    /// Limits `colors` against the last shown frame, `seconds` after it. Returns true
    /// when it slowed the change down.
    pub(crate) fn apply(
        &mut self,
        colors: &mut [Rgb],
        width: usize,
        height: usize,
        seconds: f64,
        mode: ComfortMode,
    ) -> bool {
        if mode == ComfortMode::Off {
            self.shown.clear();
            return false;
        }
        for c in colors.iter_mut() {
            *c = c.map(|v| v.min(PEAK));
        }
        let max_flash = FLASH_PER_SECOND * seconds as f32;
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

    const STEP: f64 = 1.0 / 60.0;

    #[test]
    fn flashing_frames_change_brightness_slowly() {
        let mut limiter = FlashLimiter::default();
        let (w, h) = (16, 16);
        let mut last = 0.0;
        for step in 0..20 {
            let value = if step % 2 == 0 { 0.0 } else { 1.0 };
            let mut colors = vec![[value; 3]; w * h];
            limiter.apply(&mut colors, w, h, STEP, ComfortMode::Photosensitive);
            let now = luminance(colors[0]);
            if step > 0 {
                assert!((now - last).abs() <= FLASH_PER_SECOND * STEP as f32 + 1e-6);
            }
            last = now;
        }
    }

    #[test]
    fn a_flash_in_one_tile_is_also_limited() {
        let mut limiter = FlashLimiter::default();
        let (w, h) = (16, 16);
        let mut dark = vec![[0.0; 3]; w * h];
        limiter.apply(&mut dark, w, h, STEP, ComfortMode::Photosensitive);
        let mut spot = vec![[0.0; 3]; w * h];
        spot[0] = [1.0; 3];
        spot[1] = [1.0; 3];
        assert!(limiter.apply(&mut spot, w, h, STEP, ComfortMode::Photosensitive));
        assert!(spot[0][0] < 0.5);
    }

    #[test]
    fn photosensitive_mode_limits_peak_brightness_and_off_changes_nothing() {
        let mut colors = vec![[1.0, 0.5, 0.9]];
        FlashLimiter::default().apply(&mut colors, 1, 1, STEP, ComfortMode::Photosensitive);
        assert_eq!(colors[0], [0.8, 0.5, 0.8]);
        let mut colors = vec![[1.0, 0.0, 1.0]];
        let mut limiter = FlashLimiter::default();
        limiter.apply(&mut [[0.0; 3]], 1, 1, STEP, ComfortMode::Off);
        assert!(!limiter.apply(&mut colors, 1, 1, STEP, ComfortMode::Off));
        assert_eq!(colors[0], [1.0, 0.0, 1.0]);
    }
}
