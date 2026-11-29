//! The built-in waveform: eight drawing modes selected by `wave_mode`.

use crate::audio::Levels;
use crate::draw::DrawList;
use crate::raster::Paint;
use crate::vars::{FrameParams, Settings, V};

/// Number of points the built-in waveform draws.
pub(crate) const WAVE_POINTS: usize = 256;
/// `fWaveScale = 1` moves a full-scale sample this far, in screen units.
const AMPLITUDE: f64 = 0.25;

/// Audio the waveform is drawn from.
pub(crate) struct WaveInput<'a> {
    pub(crate) left: &'a [f32],
    pub(crate) right: &'a [f32],
    pub(crate) spectrum: &'a [f32],
    pub(crate) levels: Levels,
    pub(crate) time: f64,
    /// Width divided by height of the canvas.
    pub(crate) aspect: f64,
}

/// Smooths samples with a one-pole filter; `amount` 0 keeps them, near 1 flattens them.
fn smooth(samples: &[f32], amount: f64) -> Vec<f64> {
    let keep = amount.clamp(0.0, 0.98);
    let mut value = samples.first().copied().map_or(0.0, f64::from);
    samples
        .iter()
        .map(|s| {
            value = value * keep + f64::from(*s) * (1.0 - keep);
            value
        })
        .collect()
}

/// Picks `count` evenly spaced values from `values`.
fn resample(values: &[f64], count: usize) -> Vec<f64> {
    if values.is_empty() {
        return vec![0.0; count];
    }
    (0..count)
        .map(|i| values[i * values.len() / count.max(1)])
        .collect()
}

fn wave_paint(params: &FrameParams, settings: &Settings, levels: Levels) -> Paint {
    let mut color = [V::wave_r, V::wave_g, V::wave_b].map(|v| params.get(v).clamp(0.0, 1.0) as f32);
    if params.on(V::wave_brighten) {
        let max = color.iter().copied().fold(0.0f32, f32::max);
        if max > 0.0 {
            color = color.map(|c| c / max);
        }
    }
    let mut alpha = params.get(V::wave_a);
    if settings.wave_alpha_by_volume {
        let volume = (levels.bass + levels.mid + levels.treb) / 3.0;
        let span = settings.wave_alpha_end - settings.wave_alpha_start;
        // MilkDrop leaves this factor uncapped: a loud frame lifts a faint wave to full alpha.
        alpha *= (volume - settings.wave_alpha_start) / if span == 0.0 { 1e-6 } else { span };
    }
    Paint {
        color,
        alpha: alpha.clamp(0.0, 1.0) as f32,
        additive: params.on(V::wave_additive),
    }
}

/// How far past each screen edge the lines of modes 6 and 7 run, in screen units.
const LINE_OVERSHOOT: f64 = 0.047;

/// One line of modes 6 and 7, turned `mystery` quarter turns and moved across by `wave_x` and `gap`.
fn angled_line(values: &[f64], scale: f64, mystery: f64, wave_x: f64, gap: f64) -> Vec<[f64; 2]> {
    let (sin, cos) = (mystery * std::f64::consts::FRAC_PI_2).sin_cos();
    let center = [0.5 - (wave_x - 0.5) * sin, 0.5 + (wave_x - 0.5) * cos];
    let (lo, hi) = (-LINE_OVERSHOOT, 1.0 + LINE_OVERSHOOT);
    let (mut start, mut end) = (f64::NEG_INFINITY, f64::INFINITY);
    for (c, d) in [(center[0], cos), (center[1], sin)] {
        if d.abs() < 1e-9 {
            if !(lo..=hi).contains(&c) {
                return Vec::new();
            }
        } else {
            let (a, b) = ((lo - c) / d, (hi - c) / d);
            start = start.max(a.min(b));
            end = end.min(a.max(b));
        }
    }
    if start >= end {
        return Vec::new();
    }
    let last = values.len().saturating_sub(1).max(1) as f64;
    values
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let along = start + (end - start) * i as f64 / last;
            let across = s * scale + gap;
            [
                center[0] + along * cos - across * sin,
                center[1] + along * sin + across * cos,
            ]
        })
        .collect()
}

/// Builds the point lists of one wave mode, in screen units with y up.
fn shapes(
    mode: i64,
    params: &FrameParams,
    settings: &Settings,
    input: &WaveInput<'_>,
) -> Vec<Vec<[f64; 2]>> {
    let n = WAVE_POINTS;
    let left = resample(&smooth(input.left, settings.wave_smoothing), n);
    let right = resample(&smooth(input.right, settings.wave_smoothing), n);
    let scale = settings.wave_scale * AMPLITUDE;
    let mystery = params.get(V::wave_mystery);
    let (cx, cy) = (params.get(V::wave_x), params.get(V::wave_y));
    // Divides horizontal offsets so that round shapes stay round on a wide canvas.
    let squash = input.aspect.max(1e-6);
    let line = |values: &[f64], offset: f64| -> Vec<[f64; 2]> {
        let tilt = mystery * 0.5;
        values
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let along = i as f64 / (n - 1) as f64;
                [along, cy + s * scale + offset + tilt * (along - 0.5)]
            })
            .collect()
    };
    match mode.rem_euclid(8) {
        0 => {
            let radius = 0.25 + mystery * 0.1;
            let mut points: Vec<[f64; 2]> = left
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let angle = i as f64 / n as f64 * std::f64::consts::TAU;
                    let r = (radius + s * scale * 0.5).max(0.0);
                    [cx + r * angle.cos() / squash, cy + r * angle.sin()]
                })
                .collect();
            if let Some(first) = points.first().copied() {
                points.push(first);
            }
            vec![points]
        }
        1 => vec![
            left.iter()
                .zip(&right)
                .map(|(l, r)| [cx + l * scale * 2.0 / squash, cy + r * scale * 2.0])
                .collect(),
        ],
        2 => vec![line(&left, 0.0)],
        3 => {
            let bins = &input.spectrum[..input.spectrum.len().min(n * 2)];
            let values: Vec<f64> = (0..n)
                .map(|i| {
                    // Square-root spacing gives the low end more room, like a log axis.
                    let position = (i as f64 / n as f64).powi(2);
                    let index =
                        ((position * bins.len() as f64) as usize).min(bins.len().saturating_sub(1));
                    bins.get(index).map_or(0.0, |b| f64::from(*b).sqrt() * 4.0)
                })
                .collect();
            vec![line(&values, -0.1)]
        }
        4 => vec![line(&left, 0.1), line(&right, -0.1)],
        5 => {
            let spin = input.time * (0.2 + mystery * 0.5);
            vec![
                left.iter()
                    .zip(&right)
                    .enumerate()
                    .map(|(i, (l, r))| {
                        let angle = i as f64 / n as f64 * std::f64::consts::TAU * 3.0 + spin;
                        let radius = 0.05 + (l - r).abs() * scale * 2.0;
                        [
                            cx + radius * angle.cos() / squash,
                            cy + radius * angle.sin(),
                        ]
                    })
                    .collect(),
            ]
        }
        6 => vec![angled_line(&left, scale, mystery, cx, 0.0)],
        _ => {
            let half_gap = cy * cy * 0.5;
            vec![
                angled_line(&left, scale, mystery, cx, half_gap),
                angled_line(&right, scale, mystery, cx, -half_gap),
            ]
        }
    }
}

/// Draws the built-in waveform for this frame.
pub(crate) fn draw_builtin(
    list: &mut DrawList,
    params: &FrameParams,
    settings: &Settings,
    input: &WaveInput<'_>,
) {
    let mut paint = wave_paint(params, settings, input.levels);
    paint.alpha *= list.line_weight();
    if paint.alpha <= 0.0 {
        return;
    }
    let mode = params.get(V::wave_mode).floor() as i64;
    let dots = params.on(V::wave_usedots);
    let thick = params.on(V::wave_thick);
    for points in shapes(mode, params, settings, input) {
        let pixels: Vec<([f32; 2], Paint)> = points
            .iter()
            .map(|p| (list.to_pixels(p[0], p[1]), paint))
            .collect();
        if dots {
            for (p, paint) in &pixels {
                list.dot(*p, *paint, thick);
            }
        } else {
            list.polyline(&pixels, thick);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::preset::Preset;

    fn setup(text: &str) -> (FrameParams, Settings) {
        let preset = Preset::parse(text).unwrap();
        (
            FrameParams::from_preset(&preset),
            Settings::from_preset(&preset),
        )
    }

    fn input<'a>(left: &'a [f32], spectrum: &'a [f32], levels: Levels) -> WaveInput<'a> {
        WaveInput {
            left,
            right: left,
            spectrum,
            levels,
            time: 1.0,
            aspect: 1.0,
        }
    }

    fn draw_on(
        canvas: &mut Canvas,
        params: &FrameParams,
        settings: &Settings,
        input: &WaveInput<'_>,
    ) {
        let mut list = DrawList::new(canvas.width(), canvas.height());
        draw_builtin(&mut list, params, settings, input);
        list.execute(canvas, &Canvas::new(canvas.width(), canvas.height()));
    }

    fn lit(canvas: &Canvas) -> usize {
        canvas
            .pixels()
            .iter()
            .filter(|p| p.iter().any(|c| *c > 0.0))
            .count()
    }

    #[test]
    fn every_mode_draws_something_and_stays_finite() {
        let samples: Vec<f32> = (0..512).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        let spectrum = vec![0.3; 512];
        for mode in 0..8 {
            let (params, settings) = setup(&format!("nWaveMode={mode}\nfWaveAlpha=1\n"));
            let mut canvas = Canvas::new(64, 48);
            draw_on(
                &mut canvas,
                &params,
                &settings,
                &input(&samples, &spectrum, Levels::default()),
            );
            assert!(
                lit(&canvas) > 10,
                "mode {mode} drew {} pixels",
                lit(&canvas)
            );
            assert!(canvas.pixels().iter().flatten().all(|c| c.is_finite()));
        }
    }

    #[test]
    fn the_circle_is_centered_on_wave_x_and_wave_y() {
        let silence = vec![0.0; 512];
        let (params, settings) = setup("nWaveMode=0\nfWaveAlpha=1\nwave_x=0.5\nwave_y=0.5\n");
        let mut canvas = Canvas::new(100, 100);
        draw_on(
            &mut canvas,
            &params,
            &settings,
            &input(&silence, &silence, Levels::default()),
        );
        // Radius 0.25 around the center: the center stays dark, the ring is lit.
        assert_eq!(canvas.get(50, 50), [0.0; 3]);
        assert!(canvas.get(74, 50)[0] > 0.0 || canvas.get(75, 50)[0] > 0.0);
    }

    fn line_ends(mode: i64, text: &str) -> Vec<[[f64; 2]; 2]> {
        let silence = vec![0.0; 512];
        let (params, settings) = setup(text);
        shapes(
            mode,
            &params,
            &settings,
            &input(&silence, &silence, Levels::default()),
        )
        .iter()
        .map(|l| [l[0], l[l.len() - 1]])
        .collect()
    }

    fn near(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
    }

    #[test]
    fn mode_6_turns_with_wave_mystery_and_moves_across_with_wave_x() {
        let (lo, hi) = (-LINE_OVERSHOOT, 1.0 + LINE_OVERSHOOT);
        let level = line_ends(6, "fWaveParam=0\nwave_x=0.3\n");
        assert!(near(level[0][0], [lo, 0.3]) && near(level[0][1], [hi, 0.3]));
        let upright = line_ends(6, "fWaveParam=1\nwave_x=0.3\n");
        assert!(near(upright[0][0], [0.7, lo]) && near(upright[0][1], [0.7, hi]));
        let diagonal = line_ends(6, "fWaveParam=0.5\nwave_x=0.5\n");
        assert!(near(diagonal[0][0], [lo, lo]) && near(diagonal[0][1], [hi, hi]));
    }

    #[test]
    fn mode_7_puts_the_left_line_wave_y_squared_over_two_above_the_right() {
        let lines = line_ends(7, "fWaveParam=0\nwave_x=0.5\nwave_y=0.5\n");
        assert!((lines[0][0][1] - 0.625).abs() < 1e-9);
        assert!((lines[1][0][1] - 0.375).abs() < 1e-9);
    }

    #[test]
    fn zero_alpha_draws_nothing() {
        let samples = vec![0.5; 512];
        let (params, settings) = setup("fWaveAlpha=0\n");
        let mut canvas = Canvas::new(32, 32);
        draw_on(
            &mut canvas,
            &params,
            &settings,
            &input(&samples, &samples, Levels::default()),
        );
        assert_eq!(lit(&canvas), 0);
    }

    #[test]
    fn alpha_by_volume_hides_the_wave_when_quiet() {
        let samples = vec![0.5; 512];
        let text = "fWaveAlpha=1\nbModWaveAlphaByVolume=1\nfModWaveAlphaStart=0.75\nfModWaveAlphaEnd=0.95\n";
        let (params, settings) = setup(text);
        let quiet = Levels {
            bass: 0.5,
            mid: 0.5,
            treb: 0.5,
            ..Levels::default()
        };
        let mut canvas = Canvas::new(32, 32);
        draw_on(
            &mut canvas,
            &params,
            &settings,
            &input(&samples, &samples, quiet),
        );
        assert_eq!(lit(&canvas), 0);
        draw_on(
            &mut canvas,
            &params,
            &settings,
            &input(&samples, &samples, Levels::default()),
        );
        assert!(lit(&canvas) > 0);
    }

    /// The wave's alpha for a preset and a volume (the mean of the three levels).
    fn alpha_at(text: &str, volume: f64) -> f32 {
        let (params, settings) = setup(text);
        let levels = Levels {
            bass: volume,
            mid: volume,
            treb: volume,
            ..Levels::default()
        };
        wave_paint(&params, &settings, levels).alpha
    }

    #[test]
    fn alpha_by_volume_follows_the_volume_past_the_end_like_milkdrop() {
        // Alpha read from Milkwave captures of a one-pixel wave, per volume.
        let faint =
            "fWaveAlpha=0.1\nbModWaveAlphaByVolume=1\nfModWaveAlphaStart=0\nfModWaveAlphaEnd=0.4\n";
        for (volume, alpha) in [(0.574, 0.141), (1.181, 0.294), (2.58, 0.643), (5.062, 1.0)] {
            assert!((alpha_at(faint, volume) - alpha).abs() < 0.005, "{volume}");
        }
        let strong =
            "fWaveAlpha=2\nbModWaveAlphaByVolume=1\nfModWaveAlphaStart=0\nfModWaveAlphaEnd=4\n";
        assert!((alpha_at(strong, 0.598) - 0.298).abs() < 0.005);
    }

    #[test]
    fn alpha_by_volume_with_the_end_below_the_start_fades_as_it_gets_louder() {
        let text =
            "fWaveAlpha=1\nbModWaveAlphaByVolume=1\nfModWaveAlphaStart=1.5\nfModWaveAlphaEnd=0.5\n";
        assert!((alpha_at(text, 0.582) - 0.918).abs() < 0.005);
        assert!((alpha_at(text, 0.717) - 0.780).abs() < 0.005);
        assert_eq!(alpha_at(text, 2.6), 0.0);
    }

    #[test]
    fn brighten_scales_the_color_to_full_intensity() {
        let (params, settings) = setup("wave_r=0.5\nwave_g=0.25\nwave_b=0\nbMaximizeWaveColor=1\n");
        let paint = wave_paint(&params, &settings, Levels::default());
        assert_eq!(paint.color, [1.0, 0.5, 0.0]);
    }

    #[test]
    fn smoothing_flattens_fast_changes() {
        let zigzag: Vec<f32> = (0..100)
            .map(|i| if i % 2 == 0 { 1.0 } else { -1.0 })
            .collect();
        let raw = smooth(&zigzag, 0.0);
        let smoothed = smooth(&zigzag, 0.9);
        let swing = |v: &[f64]| v[50..].iter().fold(0.0f64, |m, x| m.max(x.abs()));
        assert!(swing(&smoothed) < swing(&raw) * 0.2);
    }
}
