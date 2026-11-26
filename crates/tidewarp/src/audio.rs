//! Audio analysis: the waveform, the spectrum and the bass, mid and treble levels.

use std::collections::VecDeque;
use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex};

/// Samples kept per channel, and the FFT size.
pub(crate) const WINDOW: usize = 1024;
/// Number of spectrum bins handed to custom waves.
pub(crate) const SPECTRUM_BINS: usize = WINDOW / 2;

const DEFAULT_RATE: u32 = 44_100;
/// Upper edge of the bass, mid and treble bands, in Hz.
const BAND_EDGES: [f64; 3] = [250.0, 4_000.0, 16_000.0];
/// Lower edge of the bass band, in Hz.
const BASS_FLOOR: f64 = 20.0;
/// Time constant of the long-term average that "normal" loudness is measured against.
const LONG_SECONDS: f64 = 4.0;
/// Time constant that smooths the instant level a little.
const SHORT_SECONDS: f64 = 0.03;
/// Time constant of the damped `_att` values.
const ATT_SECONDS: f64 = 0.5;
/// Band ratios are clamped to this, so a hit after silence stays usable.
const MAX_RATIO: f64 = 5.0;
/// Below this long-term energy the input counts as silence.
const SILENCE: f64 = 1e-9;

/// The levels presets read as `bass`, `mid`, `treb` and their `_att` forms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Levels {
    pub(crate) bass: f64,
    pub(crate) mid: f64,
    pub(crate) treb: f64,
    pub(crate) bass_att: f64,
    pub(crate) mid_att: f64,
    pub(crate) treb_att: f64,
}

impl Default for Levels {
    fn default() -> Levels {
        Levels {
            bass: 1.0,
            mid: 1.0,
            treb: 1.0,
            bass_att: 1.0,
            mid_att: 1.0,
            treb_att: 1.0,
        }
    }
}

pub(crate) struct Audio {
    left: VecDeque<f32>,
    right: VecDeque<f32>,
    rate: u32,
    fft: Arc<dyn RealToComplex<f32>>,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    window: Vec<f32>,
    spectrum: Vec<f32>,
    short: [f64; 3],
    long: [f64; 3],
    att: [f64; 3],
    started: bool,
    levels: Levels,
    /// Samples of an unfinished frame from the last push, and that push's channel count.
    pending: Vec<f32>,
    pending_channels: u8,
}

impl std::fmt::Debug for Audio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Audio")
            .field("levels", &self.levels)
            .finish_non_exhaustive()
    }
}

impl Default for Audio {
    fn default() -> Audio {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(WINDOW);
        let input = fft.make_input_vec();
        let output = fft.make_output_vec();
        let window = (0..WINDOW)
            .map(|i| {
                let phase = 2.0 * std::f32::consts::PI * i as f32 / (WINDOW - 1) as f32;
                0.5 - 0.5 * phase.cos()
            })
            .collect();
        Audio {
            left: VecDeque::from(vec![0.0; WINDOW]),
            right: VecDeque::from(vec![0.0; WINDOW]),
            rate: DEFAULT_RATE,
            fft,
            input,
            output,
            window,
            spectrum: vec![0.0; SPECTRUM_BINS],
            short: [0.0; 3],
            long: [0.0; 3],
            att: [1.0; 3],
            started: false,
            levels: Levels::default(),
            pending: Vec::new(),
            pending_channels: 0,
        }
    }
}

impl Audio {
    /// Adds interleaved samples. Mono input feeds both channels; extra channels are ignored.
    /// A partial frame at the end waits for the rest of its samples in the next call.
    pub(crate) fn push(&mut self, interleaved: &[f32], channels: u8, rate: u32) {
        if channels == 0 {
            return;
        }
        if rate > 0 {
            self.rate = rate;
        }
        let width = usize::from(channels);
        if self.pending_channels != channels {
            self.pending.clear();
            self.pending_channels = channels;
        }
        let mut data = interleaved;
        if !self.pending.is_empty() {
            let missing = width - self.pending.len();
            let (head, rest) = data.split_at(missing.min(data.len()));
            self.pending.extend_from_slice(head);
            data = rest;
            if self.pending.len() < width {
                return;
            }
            let frame = std::mem::take(&mut self.pending);
            self.push_frames(&frame, width);
        }
        let whole = data.len() / width * width;
        // Only the newest WINDOW frames can stay, so older ones are skipped unread.
        let skip = (whole / width).saturating_sub(WINDOW) * width;
        self.push_frames(&data[skip..whole], width);
        self.pending.extend_from_slice(&data[whole..]);
    }

    fn push_frames(&mut self, frames: &[f32], width: usize) {
        let clean = |s: f32| {
            if s.is_finite() {
                s.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        };
        for frame in frames.chunks_exact(width) {
            let left = clean(frame[0]);
            let right = if width > 1 { clean(frame[1]) } else { left };
            self.left.push_back(left);
            self.right.push_back(right);
        }
        let excess = self.left.len().saturating_sub(WINDOW);
        self.left.drain(..excess);
        self.right.drain(..excess);
    }

    /// Recomputes the spectrum and the levels; `dt` is the time since the last call.
    pub(crate) fn analyze(&mut self, dt: f64) {
        for (i, slot) in self.input.iter_mut().enumerate() {
            let mono = 0.5 * (self.left[i] + self.right[i]);
            *slot = mono * self.window[i];
        }
        if self.fft.process(&mut self.input, &mut self.output).is_err() {
            return;
        }
        let scale = 2.0 / WINDOW as f32;
        for (bin, value) in self.spectrum.iter_mut().zip(&self.output) {
            *bin = value.norm() * scale;
        }

        let hz_per_bin = f64::from(self.rate) / WINDOW as f64;
        let mut energy = [0.0f64; 3];
        for (k, value) in self.output.iter().enumerate().skip(1) {
            let hz = k as f64 * hz_per_bin;
            if hz < BASS_FLOOR {
                continue;
            }
            let Some(band) = BAND_EDGES.iter().position(|edge| hz < *edge) else {
                break;
            };
            energy[band] += f64::from(value.norm_sqr());
        }

        let dt = dt.max(0.0);
        let blend = |seconds: f64| 1.0 - (-dt / seconds).exp();
        let (short, long, att) = (
            blend(SHORT_SECONDS),
            blend(LONG_SECONDS),
            blend(ATT_SECONDS),
        );
        if !self.started {
            self.short = energy;
            self.long = energy;
            self.started = true;
        }
        let mut ratio = [0.0; 3];
        for band in 0..3 {
            self.short[band] += (energy[band] - self.short[band]) * short;
            self.long[band] += (energy[band] - self.long[band]) * long;
            ratio[band] = if self.long[band] < SILENCE {
                0.0
            } else {
                (self.short[band] / self.long[band]).min(MAX_RATIO)
            };
            self.att[band] += (ratio[band] - self.att[band]) * att;
        }
        self.levels = Levels {
            bass: ratio[0],
            mid: ratio[1],
            treb: ratio[2],
            bass_att: self.att[0],
            mid_att: self.att[1],
            treb_att: self.att[2],
        };
    }

    pub(crate) fn levels(&self) -> Levels {
        self.levels
    }

    /// Magnitude spectrum of the latest window, from 0 Hz up to half the sample rate.
    pub(crate) fn spectrum(&self) -> &[f32] {
        &self.spectrum
    }

    /// The newest `out.len()` samples of one channel (0 = left, 1 = right), oldest first.
    pub(crate) fn waveform(&self, channel: usize, out: &mut [f32]) {
        let source = if channel == 0 {
            &self.left
        } else {
            &self.right
        };
        let count = out.len().min(WINDOW);
        let start = WINDOW - count;
        for (slot, sample) in out.iter_mut().zip(source.range(start..)) {
            *slot = *sample;
        }
        out[count..].fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;
    const STEP: f64 = 1.0 / 30.0;

    fn tone(hz: f64, amplitude: f64, frames: usize, start: usize) -> Vec<f32> {
        (start..start + frames)
            .flat_map(|i| {
                let v = (amplitude
                    * (2.0 * std::f64::consts::PI * hz * i as f64 / f64::from(RATE)).sin())
                    as f32;
                [v, v]
            })
            .collect()
    }

    /// Feeds one step (1/30 s) of a tone per call, `steps` times.
    fn feed(audio: &mut Audio, hz: f64, amplitude: f64, steps: usize, clock: &mut usize) {
        let frames = RATE as usize / 30;
        for _ in 0..steps {
            audio.push(&tone(hz, amplitude, frames, *clock), 2, RATE);
            *clock += frames;
            audio.analyze(STEP);
        }
    }

    #[test]
    fn silence_gives_zero_levels() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 100.0, 0.0, 10, &mut clock);
        let levels = audio.levels();
        assert_eq!((levels.bass, levels.mid, levels.treb), (0.0, 0.0, 0.0));
    }

    #[test]
    fn steady_music_settles_near_one() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 100.0, 0.5, 300, &mut clock);
        let bass = audio.levels().bass;
        assert!((bass - 1.0).abs() < 0.05, "bass = {bass}");
    }

    #[test]
    fn a_louder_bass_hit_rises_above_normal() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 100.0, 0.2, 300, &mut clock);
        feed(&mut audio, 100.0, 0.6, 3, &mut clock);
        let levels = audio.levels();
        assert!(levels.bass > 1.3, "bass = {}", levels.bass);
        assert!(levels.bass_att < levels.bass, "att should lag behind");
    }

    #[test]
    fn a_treble_tone_does_not_move_the_bass() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 100.0, 0.3, 200, &mut clock);
        let mut both = Audio::default();
        let mut both_clock = 0;
        feed(&mut both, 100.0, 0.3, 200, &mut both_clock);
        feed(&mut audio, 100.0, 0.3, 3, &mut clock);
        for _ in 0..3 {
            let frames = RATE as usize / 30;
            let mut mix = tone(100.0, 0.3, frames, both_clock);
            for (m, t) in mix.iter_mut().zip(tone(8_000.0, 0.3, frames, both_clock)) {
                *m += t;
            }
            both.push(&mix, 2, RATE);
            both_clock += frames;
            both.analyze(STEP);
        }
        assert!((audio.levels().bass - both.levels().bass).abs() < 0.05);
        assert!(both.levels().treb > 1.0);
    }

    #[test]
    fn spectrum_peaks_at_the_tone_frequency() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 1_000.0, 0.5, 2, &mut clock);
        let spectrum = audio.spectrum();
        let peak = (0..spectrum.len())
            .max_by(|a, b| spectrum[*a].total_cmp(&spectrum[*b]))
            .unwrap();
        let expected = (1_000.0 * WINDOW as f64 / f64::from(RATE)).round() as usize;
        assert!(
            peak.abs_diff(expected) <= 1,
            "peak bin {peak}, expected {expected}"
        );
    }

    #[test]
    fn mono_input_feeds_both_channels_and_bad_samples_are_cleaned() {
        let mut audio = Audio::default();
        audio.push(&[0.25, f32::NAN, 9.0, f32::NEG_INFINITY], 1, RATE);
        let mut left = [0.0; 4];
        let mut right = [0.0; 4];
        audio.waveform(0, &mut left);
        audio.waveform(1, &mut right);
        assert_eq!(left, [0.25, 0.0, 1.0, 0.0]);
        assert_eq!(left, right);
    }

    #[test]
    fn waveform_returns_the_newest_samples_and_pads_long_requests() {
        let mut audio = Audio::default();
        audio.push(&[0.1, -0.1, 0.2, -0.2], 2, RATE);
        let mut out = [9.0; 2];
        audio.waveform(1, &mut out);
        assert_eq!(out, [-0.1, -0.2]);
        let mut long = vec![9.0; WINDOW + 5];
        audio.waveform(0, &mut long);
        assert_eq!(long[WINDOW - 1], 0.2);
        assert!(long[WINDOW..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn a_frame_split_across_pushes_keeps_its_channels() {
        let mut audio = Audio::default();
        audio.push(&[0.1, -0.1, 0.2], 2, RATE);
        audio.push(&[-0.2, 0.3], 2, RATE);
        audio.push(&[-0.3], 2, RATE);
        let (mut left, mut right) = ([0.0; 3], [0.0; 3]);
        audio.waveform(0, &mut left);
        audio.waveform(1, &mut right);
        assert_eq!(left, [0.1, 0.2, 0.3]);
        assert_eq!(right, [-0.1, -0.2, -0.3]);
    }

    #[test]
    fn a_huge_push_keeps_only_the_newest_window() {
        let mut audio = Audio::default();
        let samples: Vec<f32> = (0..4_000_000).map(|i| (i % 7) as f32 * 0.1).collect();
        audio.push(&samples, 2, RATE);
        assert_eq!(audio.left.len(), WINDOW);
        let mut newest = [0.0; 1];
        audio.waveform(0, &mut newest);
        assert_eq!(newest[0], samples[samples.len() - 2]);
    }

    #[test]
    fn zero_channels_and_zero_rate_are_ignored() {
        let mut audio = Audio::default();
        audio.push(&[0.5, 0.5], 0, RATE);
        audio.push(&[0.5], 1, 0);
        assert_eq!(audio.rate, DEFAULT_RATE);
        let mut out = [0.0; 1];
        audio.waveform(0, &mut out);
        assert_eq!(out, [0.5]);
    }
}
