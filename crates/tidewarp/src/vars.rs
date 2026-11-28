//! The per-frame variables a preset can write, with their file keys and defaults.

use crate::audio::{DEFAULT_FFT_ATTACK, DEFAULT_FFT_DECAY};
use crate::preset::Preset;

macro_rules! frame_vars {
    ($($name:ident = $default:expr, [$($key:literal),*];)*) => {
        /// A per-frame variable that equations can read and write.
        #[allow(non_camel_case_types)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum V {
            $($name),*
        }

        impl V {
            pub(crate) const ALL: &[V] = &[$(V::$name),*];

            /// The name equations use for this variable.
            pub(crate) fn name(self) -> &'static str {
                match self {
                    $(V::$name => stringify!($name)),*
                }
            }

            fn default_value(self) -> f64 {
                match self {
                    $(V::$name => $default),*
                }
            }

            /// Keys that set the variable's static value in a preset file.
            fn file_keys(self) -> &'static [&'static str] {
                match self {
                    $(V::$name => &[stringify!($name), $($key),*]),*
                }
            }
        }
    };
}

frame_vars! {
    zoom = 1.0, [];
    zoomexp = 1.0, ["fzoomexponent"];
    rot = 0.0, [];
    warp = 1.0, [];
    cx = 0.5, [];
    cy = 0.5, [];
    dx = 0.0, [];
    dy = 0.0, [];
    sx = 1.0, [];
    sy = 1.0, [];
    wave_mode = 0.0, ["nwavemode"];
    wave_x = 0.5, [];
    wave_y = 0.5, [];
    wave_r = 1.0, [];
    wave_g = 1.0, [];
    wave_b = 1.0, [];
    wave_a = 0.8, ["fwavealpha"];
    wave_mystery = 0.0, ["fwaveparam"];
    wave_usedots = 0.0, ["bwavedots"];
    wave_thick = 0.0, ["bwavethick"];
    wave_additive = 0.0, ["badditivewaves"];
    wave_brighten = 1.0, ["bmaximizewavecolor"];
    ob_size = 0.0, [];
    ob_r = 0.0, [];
    ob_g = 0.0, [];
    ob_b = 0.0, [];
    ob_a = 0.0, [];
    ib_size = 0.0, [];
    ib_r = 0.0, [];
    ib_g = 0.0, [];
    ib_b = 0.0, [];
    ib_a = 0.0, [];
    mv_r = 1.0, [];
    mv_g = 1.0, [];
    mv_b = 1.0, [];
    mv_a = 0.0, ["bmotionvectorson"];
    mv_x = 12.0, ["nmotionvectorsx"];
    mv_y = 9.0, ["nmotionvectorsy"];
    mv_l = 0.9, [];
    mv_dx = 0.0, [];
    mv_dy = 0.0, [];
    decay = 0.98, ["fdecay"];
    gamma = 1.0, ["fgammaadj"];
    echo_zoom = 1.0, ["fvideoechozoom"];
    echo_alpha = 0.0, ["fvideoechoalpha"];
    echo_orient = 0.0, ["nvideoechoorientation"];
    darken_center = 0.0, ["bdarkencenter"];
    wrap = 1.0, ["btexwrap"];
    invert = 0.0, ["binvert"];
    brighten = 0.0, ["bbrighten"];
    darken = 0.0, ["bdarken"];
    solarize = 0.0, ["bsolarize"];
}

/// Values of every per-frame variable, indexed by [`V`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FrameParams(Vec<f64>);

impl FrameParams {
    /// The static values a preset file sets, with defaults for missing keys.
    pub(crate) fn from_preset(preset: &Preset) -> FrameParams {
        FrameParams(
            V::ALL
                .iter()
                .map(|v| preset.value(v.file_keys(), v.default_value()))
                .collect(),
        )
    }

    pub(crate) fn get(&self, v: V) -> f64 {
        self.0[v as usize]
    }

    /// Stores a value; NaN and infinities become the variable's default.
    pub(crate) fn set(&mut self, v: V, value: f64) {
        self.0[v as usize] = if value.is_finite() {
            value
        } else {
            v.default_value()
        };
    }

    /// The fade per step, from 0 to 1. Above 1 it wraps like an 8-bit color, so 1.975 fades
    /// like 247 / 255.
    pub(crate) fn decay(&self) -> f32 {
        let decay = self.get(V::decay);
        if decay > 1.0 {
            ((decay * 255.0) as u64 % 256) as f32 / 255.0
        } else {
            decay.max(0.0) as f32
        }
    }

    /// True when the variable is set to a nonzero value.
    pub(crate) fn on(&self, v: V) -> bool {
        self.get(v) != 0.0
    }
}

impl Default for FrameParams {
    fn default() -> FrameParams {
        FrameParams(V::ALL.iter().map(|v| v.default_value()).collect())
    }
}

/// Settings that only the preset file sets; equations cannot change them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Settings {
    pub(crate) wave_scale: f64,
    pub(crate) wave_smoothing: f64,
    pub(crate) warp_speed: f64,
    pub(crate) warp_scale: f64,
    pub(crate) wave_alpha_by_volume: bool,
    pub(crate) wave_alpha_start: f64,
    pub(crate) wave_alpha_end: f64,
    /// True when the preset carries warp or composite shader code.
    pub(crate) has_shaders: bool,
    /// `FFTAttack` and `FFTDecay`: how slowly the `get_fft` levels rise and fall, 0 to 1.
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    pub(crate) fft_attack: f64,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    pub(crate) fft_decay: f64,
}

impl Settings {
    pub(crate) fn from_preset(preset: &Preset) -> Settings {
        Settings {
            wave_scale: preset.value(&["fwavescale"], 1.0),
            wave_smoothing: preset.value(&["fwavesmoothing"], 0.75),
            warp_speed: preset.value(&["fwarpanimspeed"], 1.0),
            warp_scale: preset.value(&["fwarpscale"], 1.0),
            wave_alpha_by_volume: preset.value(&["bmodwavealphabyvolume"], 0.0) != 0.0,
            wave_alpha_start: preset.value(&["fmodwavealphastart"], 0.75),
            wave_alpha_end: preset.value(&["fmodwavealphaend"], 0.95),
            has_shaders: !preset.warp_shader.trim().is_empty()
                || !preset.comp_shader.trim().is_empty(),
            fft_attack: preset.value(&["fftattack"], DEFAULT_FFT_ATTACK),
            fft_decay: preset.value(&["fftdecay"], DEFAULT_FFT_DECAY),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_keys_and_variable_names_both_set_values() {
        let preset = Preset::parse("fDecay=0.9\nzoom=1.05\nnWaveMode=3\nbInvert=1\n").unwrap();
        let params = FrameParams::from_preset(&preset);
        assert_eq!(params.get(V::decay), 0.9);
        assert_eq!(params.get(V::zoom), 1.05);
        assert_eq!(params.get(V::wave_mode), 3.0);
        assert!(params.on(V::invert));
    }

    #[test]
    fn the_old_motion_vectors_switch_sets_their_opacity() {
        let on = FrameParams::from_preset(&Preset::parse("bMotionVectorsOn=1\n").unwrap());
        assert_eq!(on.get(V::mv_a), 1.0);
        let off = FrameParams::from_preset(&Preset::parse("bMotionVectorsOn=0\n").unwrap());
        assert_eq!(off.get(V::mv_a), 0.0);
    }

    #[test]
    fn missing_keys_use_defaults() {
        let preset = Preset::parse("zoom=1\n").unwrap();
        let params = FrameParams::from_preset(&preset);
        assert_eq!(params, {
            let mut defaults = FrameParams::default();
            defaults.set(V::zoom, 1.0);
            defaults
        });
        assert_eq!(params.get(V::gamma), 1.0);
        assert_eq!(params.get(V::cx), 0.5);
    }

    #[test]
    fn non_finite_values_fall_back_to_the_default() {
        let mut params = FrameParams::default();
        params.set(V::decay, f64::NAN);
        params.set(V::gamma, f64::INFINITY);
        assert_eq!(params.get(V::decay), 0.98);
        assert_eq!(params.get(V::gamma), 1.0);
    }

    #[test]
    fn decay_above_one_wraps_as_an_8_bit_color() {
        let mut params = FrameParams::default();
        params.set(V::decay, 1.975);
        assert_eq!(params.decay(), 247.0 / 255.0);
        params.set(V::decay, 1.0);
        assert_eq!(params.decay(), 1.0);
        params.set(V::decay, -0.5);
        assert_eq!(params.decay(), 0.0);
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<_> = V::ALL.iter().map(|v| v.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), V::ALL.len());
    }

    #[test]
    fn settings_read_file_only_keys() {
        let preset = Preset::parse("fWaveScale=2\nbModWaveAlphaByVolume=1\nwarp_1=`x\n").unwrap();
        let settings = Settings::from_preset(&preset);
        assert_eq!(settings.wave_scale, 2.0);
        assert!(settings.wave_alpha_by_volume);
        assert!(settings.has_shaders);
    }

    #[test]
    fn fft_attack_and_decay_come_from_their_keys_or_the_defaults() {
        let preset = Preset::parse("FFTAttack=0.300\nFFTDecay=0.850\n").unwrap();
        let settings = Settings::from_preset(&preset);
        assert_eq!((settings.fft_attack, settings.fft_decay), (0.3, 0.85));
        let older = Settings::from_preset(&Preset::parse("zoom=1\n").unwrap());
        assert_eq!((older.fft_attack, older.fft_decay), (0.5, 0.7));
    }
}
