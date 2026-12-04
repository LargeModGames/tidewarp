//! Audio analysis: the waveform, the spectrum and the bass, mid and treble levels.
//!
//! [`Engine`](crate::Engine) runs this analysis itself. A host that draws its own
//! pictures can run it alone:
//!
//! ```
//! use tidewarp::audio::Audio;
//!
//! let mut audio = Audio::default();
//! let samples: Vec<f32> = (0..2940).map(|i| ((i / 2) as f32 * 0.05).sin() * 0.5).collect();
//! audio.push(&samples, 2, 44_100);
//! audio.analyze(1.0 / 30.0);
//! assert_eq!(audio.fft_levels().len(), tidewarp::audio::FFT_BINS);
//! let bass = audio.levels().bass;
//! # let _ = bass;
//! ```

use std::collections::VecDeque;
use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex};

/// Samples kept per channel, and the FFT size.
pub(crate) const WINDOW: usize = 1024;
/// Number of spectrum bins handed to custom waves.
pub(crate) const SPECTRUM_BINS: usize = WINDOW / 2;
/// Newest samples the levels are taken from: one frame at 60 fps and 44.1 kHz.
const BAND_WINDOW: usize = 735;

const DEFAULT_RATE: u32 = 44_100;
/// Upper edge of the bass, mid and treble bands, in Hz.
const BAND_EDGES: [f64; 3] = [250.0, 4_000.0, 16_000.0];
/// Lower edge of the bass band, in Hz.
const BASS_FLOOR: f64 = 20.0;
/// Time constant of the long-term average that "normal" loudness is measured against.
const LONG_SECONDS: f64 = 4.0;
/// The long average is a plain mean of all frames over this first stretch of the analysis.
const START_SECONDS: f64 = 0.5;
/// Share of its distance to the level that an `_att` value keeps over 1/30 s, rising and falling, as MilkDrop's do.
const ATT_RISE_KEEP: f64 = 0.2;
const ATT_FALL_KEEP: f64 = 0.5;
/// Band ratios are clamped to this, so a hit after silence stays usable. MilkDrop's treble passes 20 on hi-hats.
const MAX_RATIO: f64 = 32.0;
/// Below this long-term band magnitude the input counts as silence.
const SILENCE: f64 = 1e-9;

/// Log-spaced bins of the shader spectrum that `get_fft` samples.
pub const FFT_BINS: usize = 512;
/// The frequencies at `get_fft(0)` and `get_fft(1)`, in Hz.
pub(crate) const FFT_LOW_HZ: f64 = 20.0;
pub(crate) const FFT_HIGH_HZ: f64 = 20_000.0;
/// Levels this many dB under the top of the range give 0.
const FFT_RANGE_DB: f64 = 50.0;
/// The top of the range (level 1) sits this far above the running peak, which lands at 0.7.
const FFT_HEADROOM_DB: f64 = 15.0;
/// The running peak never falls below this, so faint noise is not raised to full height.
const FFT_QUIETEST_PEAK_DB: f64 = -60.0;
/// Time constant of the running peak when the music gets louder.
const FFT_PEAK_RISE_SECONDS: f64 = 0.5;
/// Added per octave above 1 kHz (removed below), so typical music looks level across the bins.
const FFT_TILT_DB_PER_OCTAVE: f64 = 3.0;
/// `FFTAttack` and `FFTDecay` of a preset that leaves them out.
pub(crate) const DEFAULT_FFT_ATTACK: f64 = 0.5;
pub(crate) const DEFAULT_FFT_DECAY: f64 = 0.7;

/// The frequency at `position` on the `get_fft` axis: 20 Hz at 0, 20 kHz at 1, logarithmic.
fn fft_hz(position: f64) -> f64 {
    FFT_LOW_HZ * (FFT_HIGH_HZ / FFT_LOW_HZ).powf(position)
}

/// The spectrum levels one preset's shaders read, smoothed per bin with its `FFTAttack` and `FFTDecay`.
#[derive(Debug, Clone)]
pub struct FftSmoothing {
    attack: f32,
    decay: f32,
    values: Vec<f32>,
}

impl FftSmoothing {
    /// Each step a bin moves `1 - attack` of the way up, or `1 - decay` of the way down, to the new
    /// level: 0 follows at once, closer to 1 is slower. Values are clamped to 0..0.99, so a bin
    /// always moves, and NaN or infinite ones take the defaults.
    pub fn new(attack: f64, decay: f64) -> FftSmoothing {
        let coefficient = |v: f64, default: f64| {
            (if v.is_finite() { v } else { default }).clamp(0.0, 0.99) as f32
        };
        FftSmoothing {
            attack: coefficient(attack, DEFAULT_FFT_ATTACK),
            decay: coefficient(decay, DEFAULT_FFT_DECAY),
            values: vec![0.0; FFT_BINS],
        }
    }

    /// Moves every bin towards `levels`, one simulation step.
    pub fn update(&mut self, levels: &[f32]) {
        for (value, target) in self.values.iter_mut().zip(levels) {
            let keep = if *target > *value {
                self.attack
            } else {
                self.decay
            };
            *value = target + (*value - target) * keep;
        }
    }

    /// The smoothed levels, [`FFT_BINS`] of them.
    pub fn values(&self) -> &[f32] {
        &self.values
    }
}

/// The levels presets read as `bass`, `mid`, `treb` and their `_att` forms. Each is the
/// loudness of its band against its own average of the last seconds: 1 is normal, 0 is
/// silence, and a hit after a quiet stretch reaches up to 32.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    /// 20 to 250 Hz.
    pub bass: f64,
    /// 250 Hz to 4 kHz.
    pub mid: f64,
    /// 4 to 16 kHz.
    pub treb: f64,
    /// `bass`, smoothed: it rises fast and falls slower.
    pub bass_att: f64,
    /// `mid`, smoothed as `bass_att`.
    pub mid_att: f64,
    /// `treb`, smoothed as `bass_att`.
    pub treb_att: f64,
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

/// The analysis of a stream of samples, as MilkDrop does it. Feed it with [`Audio::push`],
/// then call [`Audio::analyze`] once for each drawn frame.
pub struct Audio {
    left: VecDeque<f32>,
    right: VecDeque<f32>,
    rate: u32,
    fft: Arc<dyn RealToComplex<f32>>,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    window: Vec<f32>,
    band_fft: Arc<dyn RealToComplex<f32>>,
    band_input: Vec<f32>,
    band_output: Vec<Complex<f32>>,
    band_window: Vec<f32>,
    spectrum: Vec<f32>,
    long: [f64; 3],
    att: [f64; 3],
    /// Seconds analyzed since the first analysis.
    elapsed: f64,
    levels: Levels,
    fft_db: Vec<f64>,
    fft_levels: Vec<f32>,
    /// The running loudest `fft_db` bin, in dB; `None` before the first analysis.
    fft_peak_db: Option<f64>,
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
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(WINDOW);
        let input = fft.make_input_vec();
        let output = fft.make_output_vec();
        let band_fft = planner.plan_fft_forward(BAND_WINDOW);
        let band_input = band_fft.make_input_vec();
        let band_output = band_fft.make_output_vec();
        Audio {
            left: VecDeque::from(vec![0.0; WINDOW]),
            right: VecDeque::from(vec![0.0; WINDOW]),
            rate: DEFAULT_RATE,
            fft,
            input,
            output,
            window: hann(WINDOW),
            band_fft,
            band_input,
            band_output,
            band_window: hann(BAND_WINDOW),
            spectrum: vec![0.0; SPECTRUM_BINS],
            long: [0.0; 3],
            att: [1.0; 3],
            elapsed: 0.0,
            levels: Levels::default(),
            fft_db: vec![f64::NEG_INFINITY; FFT_BINS],
            fft_levels: vec![0.0; FFT_BINS],
            fft_peak_db: None,
            pending: Vec::new(),
            pending_channels: 0,
        }
    }
}

/// A Hann window of `len` samples.
fn hann(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| {
            let phase = 2.0 * std::f32::consts::PI * i as f32 / (len - 1) as f32;
            0.5 - 0.5 * phase.cos()
        })
        .collect()
}

impl Audio {
    /// Adds interleaved samples. Mono input feeds both channels; extra channels are ignored.
    /// A partial frame at the end waits for the rest of its samples in the next call.
    pub fn push(&mut self, interleaved: &[f32], channels: u8, rate: u32) {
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
    pub fn analyze(&mut self, dt: f64) {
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

        let start = WINDOW - BAND_WINDOW;
        for (i, slot) in self.band_input.iter_mut().enumerate() {
            let mono = 0.5 * (self.left[start + i] + self.right[start + i]);
            *slot = mono * self.band_window[i];
        }
        if self
            .band_fft
            .process(&mut self.band_input, &mut self.band_output)
            .is_err()
        {
            return;
        }
        let hz_per_bin = f64::from(self.rate) / BAND_WINDOW as f64;
        let mut magnitude = [0.0f64; 3];
        for (k, value) in self.band_output.iter().enumerate().skip(1) {
            let hz = k as f64 * hz_per_bin;
            if hz < BASS_FLOOR {
                continue;
            }
            let Some(band) = BAND_EDGES.iter().position(|edge| hz < *edge) else {
                break;
            };
            // MilkDrop weighs each bin by its frequency, so hi-hats reach the mid band.
            magnitude[band] += f64::from(value.norm()) * hz;
        }

        let dt = dt.max(0.0);
        self.elapsed += dt;
        let blend = |seconds: f64| 1.0 - (-dt / seconds).exp();
        // As on MilkDrop, the long average is the mean of all frames for the first
        // START_SECONDS, silent ones too, and then keeps falling through silence, so music
        // after a silent start or a long pause reads loud for seconds.
        let long = if self.elapsed > 0.0 && self.elapsed <= START_SECONDS {
            dt / self.elapsed
        } else {
            blend(LONG_SECONDS)
        };
        let follow = |keep: f64| 1.0 - keep.powf(30.0 * dt);
        let (rise, fall) = (follow(ATT_RISE_KEEP), follow(ATT_FALL_KEEP));
        let mut ratio = [0.0; 3];
        for band in 0..3 {
            self.long[band] += (magnitude[band] - self.long[band]) * long;
            ratio[band] = if self.long[band] < SILENCE {
                0.0
            } else {
                (magnitude[band] / self.long[band]).min(MAX_RATIO)
            };
            let att = if ratio[band] > self.att[band] {
                rise
            } else {
                fall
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
        self.analyze_fft_levels(dt);
    }

    /// Fills `fft_levels`: per log bin, the strongest FFT bin inside it (or the linear
    /// interpolation at its centre when none falls inside) in dB plus the tilt, mapped to 0..1
    /// over `FFT_RANGE_DB` under a top that follows the loudest bin (rising in 0.5 s, falling in
    /// `LONG_SECONDS`), so quiet and loud music both use the range.
    fn analyze_fft_levels(&mut self, dt: f64) {
        let hz_per_bin = f64::from(self.rate) / WINDOW as f64;
        let step = 1.0 / (FFT_BINS - 1) as f64;
        let ratio = fft_hz(step) / FFT_LOW_HZ;
        let last = self.spectrum.len() - 1;
        let mut loudest = f64::NEG_INFINITY;
        for (i, db) in self.fft_db.iter_mut().enumerate() {
            let hz = fft_hz(i as f64 * step);
            let centre = hz / hz_per_bin;
            let mut magnitude = if centre < last as f64 {
                let (k, t) = (centre.floor() as usize, centre.fract() as f32);
                self.spectrum[k] + (self.spectrum[k + 1] - self.spectrum[k]) * t
            } else {
                0.0
            };
            let (low, high) = (centre / ratio.sqrt(), centre * ratio.sqrt());
            let inside = (low.ceil() as usize)..=(high.floor() as usize).min(last);
            for k in inside {
                magnitude = magnitude.max(self.spectrum[k]);
            }
            *db = 20.0 * f64::from(magnitude).log10()
                + FFT_TILT_DB_PER_OCTAVE * (hz / 1_000.0).log2();
            loudest = loudest.max(*db);
        }
        let loudest = loudest.max(FFT_QUIETEST_PEAK_DB);
        let peak = self.fft_peak_db.get_or_insert(loudest);
        let seconds = if loudest > *peak {
            FFT_PEAK_RISE_SECONDS
        } else {
            LONG_SECONDS
        };
        *peak += (loudest - *peak) * (1.0 - (-dt.max(0.0) / seconds).exp());
        let top = *peak + FFT_HEADROOM_DB;
        for (level, db) in self.fft_levels.iter_mut().zip(&self.fft_db) {
            let v = 1.0 + (db - top) / FFT_RANGE_DB;
            *level = if v > 0.0 { v.min(1.0) as f32 } else { 0.0 };
        }
    }

    /// The band levels of the last analysis.
    pub fn levels(&self) -> Levels {
        self.levels
    }

    /// The spectrum on the `get_fft` axis before smoothing, [`FFT_BINS`] levels in 0..1.
    pub fn fft_levels(&self) -> &[f32] {
        &self.fft_levels
    }

    /// Magnitude spectrum of the latest window, from 0 Hz up to half the sample rate.
    pub(crate) fn spectrum(&self) -> &[f32] {
        &self.spectrum
    }

    /// The newest `out.len()` samples of one channel (0 = left, 1 = right), oldest first.
    pub fn waveform(&self, channel: usize, out: &mut [f32]) {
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
        feed(&mut audio, 100.0, 0.6, 1, &mut clock);
        let levels = audio.levels();
        assert!(levels.bass > 1.3, "bass = {}", levels.bass);
        assert!(levels.bass_att < levels.bass, "att should lag behind");
    }

    #[test]
    fn a_tone_four_times_louder_reads_about_four_times_normal() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 1_000.0, 0.1, 300, &mut clock);
        feed(&mut audio, 1_000.0, 0.4, 3, &mut clock);
        let mid = audio.levels().mid;
        assert!((3.0..4.5).contains(&mid), "mid = {mid}");
    }

    #[test]
    fn a_one_step_hit_does_not_linger_into_the_next_step() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 1_000.0, 0.1, 300, &mut clock);
        feed(&mut audio, 1_000.0, 0.4, 1, &mut clock);
        let hit = audio.levels().mid;
        feed(&mut audio, 1_000.0, 0.1, 1, &mut clock);
        let after = audio.levels().mid;
        assert!(hit > 3.0 && after < 1.3, "hit {hit} after {after}");
    }

    #[test]
    fn att_catches_up_with_a_step_within_a_tenth_of_a_second() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 1_000.0, 0.1, 300, &mut clock);
        feed(&mut audio, 1_000.0, 0.4, 3, &mut clock);
        let levels = audio.levels();
        assert!(
            levels.mid_att > 0.9 * levels.mid,
            "mid {} mid_att {}",
            levels.mid,
            levels.mid_att
        );
    }

    /// The share of the way `mid_att` moves to a louder step and back, with `dt` seconds per step.
    fn att_moves(dt: f64) -> (f64, f64) {
        let frames = (f64::from(RATE) * dt) as usize;
        let mut audio = Audio::default();
        let mut clock = 0;
        let mut step = |audio: &mut Audio, amplitude: f64| {
            audio.push(&tone(1_000.0, amplitude, frames, clock), 2, RATE);
            clock += frames;
            audio.analyze(dt);
            audio.levels()
        };
        let mut before = Levels::default();
        for _ in 0..600 {
            before = step(&mut audio, 0.1);
        }
        let hit = step(&mut audio, 0.4);
        // The hit has left the analysis window after a few steps at any of the rates.
        let mut high = hit;
        for _ in 0..4 {
            high = step(&mut audio, 0.1);
        }
        let after = step(&mut audio, 0.1);
        (
            (hit.mid_att - before.mid_att) / (hit.mid - before.mid_att),
            (high.mid_att - after.mid_att) / (high.mid_att - after.mid),
        )
    }

    #[test]
    fn att_moves_as_far_per_frame_as_milkdrop_at_three_frame_rates() {
        // Frame time, then the rise and the fall measured on Milkwave capped at 30, 60 and 120 fps.
        for (dt, rise, fall) in [
            (0.03261, 0.792, 0.490),
            (0.01599, 0.537, 0.281),
            (0.00749, 0.303, 0.143),
        ] {
            let (rose, fell) = att_moves(dt);
            assert!((rose - rise).abs() < 0.004, "dt {dt}: rise {rose}");
            assert!((fell - fall).abs() < 0.004, "dt {dt}: fall {fell}");
        }
    }

    #[test]
    fn a_hit_after_near_silence_reads_far_above_five() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 1_000.0, 0.01, 300, &mut clock);
        feed(&mut audio, 1_000.0, 0.3, 1, &mut clock);
        let mid = audio.levels().mid;
        assert!((15.0..=MAX_RATIO).contains(&mid), "mid = {mid}");
    }

    /// Feeds a steady 400 Hz and 3 kHz pair for 10 s, then one step with `loud_hz` three times louder.
    fn mid_after_one_louder_tone(loud_hz: f64) -> f64 {
        let mut audio = Audio::default();
        let frames = RATE as usize / 30;
        for step in 0..301 {
            let clock = step * frames;
            let mut mix = vec![0.0f32; frames * 2];
            for hz in [400.0, 3_000.0] {
                let amplitude = if step == 300 && hz == loud_hz {
                    0.3
                } else {
                    0.1
                };
                for (m, t) in mix.iter_mut().zip(tone(hz, amplitude, frames, clock)) {
                    *m += t;
                }
            }
            audio.push(&mix, 2, RATE);
            audio.analyze(STEP);
        }
        audio.levels().mid
    }

    #[test]
    fn a_mid_tone_counts_by_its_frequency() {
        let (low, high) = (
            mid_after_one_louder_tone(400.0),
            mid_after_one_louder_tone(3_000.0),
        );
        assert!(
            high > 2.0 && low < 1.5,
            "400 Hz hit {low}, 3 kHz hit {high}"
        );
    }

    #[test]
    fn a_burst_older_than_one_frame_no_longer_counts() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 1_000.0, 0.1, 300, &mut clock);
        audio.push(&tone(1_000.0, 0.4, 600, clock), 2, RATE);
        audio.push(&tone(1_000.0, 0.1, BAND_WINDOW, clock + 600), 2, RATE);
        audio.analyze(STEP);
        let mid = audio.levels().mid;
        assert!(mid < 1.2, "mid = {mid}");
    }

    /// Feeds `count` beats, one every half second (3 loud steps, then 12 at half the
    /// amplitude), and returns the levels after each step.
    fn beats(audio: &mut Audio, count: usize, clock: &mut usize) -> Vec<Levels> {
        let mut levels = Vec::new();
        for _ in 0..count {
            for step in 0..15 {
                let amplitude = if step < 3 { 0.5 } else { 0.25 };
                feed(audio, 100.0, amplitude, 1, clock);
                levels.push(audio.levels());
            }
        }
        levels
    }

    fn mean_bass(levels: &[Levels]) -> f64 {
        levels.iter().map(|l| l.bass).sum::<f64>() / levels.len() as f64
    }

    #[test]
    fn music_that_starts_on_a_beat_averages_near_one_from_the_first_seconds() {
        let mut audio = Audio::default();
        let mut clock = 0;
        let levels = beats(&mut audio, 6, &mut clock);
        let mean = mean_bass(&levels[30..]);
        assert!((mean - 1.0).abs() < 0.15, "mean bass = {mean}");
    }

    #[test]
    fn a_tone_after_a_silent_start_reads_loud_for_seconds_as_on_milkdrop() {
        // Milkwave, 2 s of silence and then a steady tone: 4.4, 1.6 and 1.1 after 1, 4 and 10 s.
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 100.0, 0.0, 60, &mut clock);
        let mut after = |steps| {
            feed(&mut audio, 100.0, 0.3, steps, &mut clock);
            audio.levels().bass
        };
        let (one, four, ten) = (after(30), after(90), after(180));
        assert!((3.5..5.0).contains(&one), "after 1 s: {one}");
        assert!((1.45..1.75).contains(&four), "after 4 s: {four}");
        assert!((1.05..1.15).contains(&ten), "after 10 s: {ten}");
    }

    #[test]
    fn a_pause_of_three_seconds_doubles_the_next_level_as_on_milkdrop() {
        // Milkwave reads 2.0 when a steady tone comes back after 3 s of silence.
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 100.0, 0.3, 600, &mut clock);
        feed(&mut audio, 100.0, 0.0, 90, &mut clock);
        feed(&mut audio, 100.0, 0.3, 3, &mut clock);
        let bass = audio.levels().bass;
        assert!((1.8..2.3).contains(&bass), "bass = {bass}");
    }

    #[test]
    fn music_after_a_faint_hum_stays_finite_and_capped() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 100.0, 1e-6, 60, &mut clock);
        for l in beats(&mut audio, 6, &mut clock) {
            for v in [l.bass, l.mid, l.treb, l.bass_att, l.mid_att, l.treb_att] {
                assert!(v.is_finite() && (0.0..=MAX_RATIO).contains(&v), "{l:?}");
            }
        }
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

    fn fft_at(audio: &Audio, hz: f64) -> f32 {
        let position = (hz / 20.0).ln() / 1_000f64.ln();
        audio.fft_levels()[(position * (FFT_BINS - 1) as f64).round() as usize]
    }

    #[test]
    fn fft_positions_run_logarithmically_from_20_hz_to_20_khz() {
        assert!((fft_hz(0.0) - 20.0).abs() < 1e-9);
        assert!((fft_hz(1.0) - 20_000.0).abs() < 1e-6);
        assert!((fft_hz(0.5) - 632.455_532).abs() < 1e-5);
    }

    #[test]
    fn a_sine_lifts_the_fft_level_at_its_own_frequency() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 440.0, 0.5, 60, &mut clock);
        let (at, high, low) = (
            fft_at(&audio, 440.0),
            fft_at(&audio, 4_000.0),
            fft_at(&audio, 60.0),
        );
        assert!(at > 0.5, "440 Hz = {at}");
        assert!(high < 0.05 && low < 0.05, "4 kHz = {high}, 60 Hz = {low}");
    }

    #[test]
    fn silence_gives_zero_fft_levels() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 440.0, 0.0, 10, &mut clock);
        assert!(audio.fft_levels().iter().all(|v| *v == 0.0));
    }

    #[test]
    fn quiet_and_loud_music_reach_the_same_fft_level() {
        let level = |amplitude: f64| {
            let mut audio = Audio::default();
            let mut clock = 0;
            feed(&mut audio, 440.0, amplitude, 300, &mut clock);
            fft_at(&audio, 440.0)
        };
        let (quiet, loud) = (level(0.02), level(0.8));
        assert!((quiet - loud).abs() < 0.05, "quiet {quiet}, loud {loud}");
    }

    #[test]
    fn fft_levels_stay_between_zero_and_one() {
        let mut audio = Audio::default();
        let mut clock = 0;
        feed(&mut audio, 440.0, 0.01, 200, &mut clock);
        feed(&mut audio, 440.0, 1.0, 2, &mut clock);
        assert!(audio.fft_levels().iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(fft_at(&audio, 440.0) > 0.9);
    }

    #[test]
    fn an_attack_or_decay_of_one_or_more_still_moves_the_levels() {
        let mut smoothing = FftSmoothing::new(1.0, 5.0);
        smoothing.update(&[1.0; FFT_BINS]);
        let risen = smoothing.values()[0];
        assert!(risen > 0.0);
        smoothing.update(&[0.0; FFT_BINS]);
        assert!(smoothing.values()[0] < risen);
    }

    #[test]
    fn a_slower_attack_rises_later_and_a_slower_decay_falls_later() {
        let run = |attack: f64, decay: f64| {
            let mut smoothing = FftSmoothing::new(attack, decay);
            let (on, off) = (vec![1.0; FFT_BINS], vec![0.0; FFT_BINS]);
            smoothing.update(&on);
            smoothing.update(&on);
            let risen = smoothing.values()[7];
            smoothing.update(&off);
            (risen, smoothing.values()[7])
        };
        let (instant_rise, instant_fall) = run(0.0, 0.0);
        assert_eq!((instant_rise, instant_fall), (1.0, 0.0));
        let (fast, _) = run(0.2, 0.0);
        let (slow, _) = run(0.8, 0.0);
        assert!(fast > slow && slow > 0.0, "fast {fast}, slow {slow}");
        let (_, quick_fall) = run(0.0, 0.2);
        let (_, slow_fall) = run(0.0, 0.9);
        assert!(quick_fall < slow_fall && slow_fall < 1.0);
        assert!((slow_fall - 0.9).abs() < 1e-6);
    }

    #[test]
    fn fft_smoothing_defaults_to_attack_one_half_and_decay_seven_tenths() {
        let mut smoothing = FftSmoothing::new(f64::NAN, f64::INFINITY);
        smoothing.update(&[1.0; FFT_BINS]);
        assert!((smoothing.values()[0] - 0.5).abs() < 1e-6);
        smoothing.update(&[0.0; FFT_BINS]);
        assert!((smoothing.values()[0] - 0.35).abs() < 1e-6);
    }
}
