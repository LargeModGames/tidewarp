//! Presets that ship with tidewarp, dedicated to the public domain under CC0 1.0.

/// A preset that ships with the crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinPreset {
    /// A short display name.
    pub name: &'static str,
    /// The `.milk` text, ready for [`crate::Engine::load_preset`].
    pub text: &'static str,
}

/// All built-in presets. None of them needs shaders.
pub const ALL: &[BuiltinPreset] = &[
    BuiltinPreset {
        name: "Drift",
        text: include_str!("../presets/drift.milk"),
    },
    BuiltinPreset {
        name: "Ember",
        text: include_str!("../presets/ember.milk"),
    },
    BuiltinPreset {
        name: "Tide",
        text: include_str!("../presets/tide.milk"),
    },
    BuiltinPreset {
        name: "Lanterns",
        text: include_str!("../presets/lanterns.milk"),
    },
    BuiltinPreset {
        name: "Bloom",
        text: include_str!("../presets/bloom.milk"),
    },
    BuiltinPreset {
        name: "Ribbon",
        text: include_str!("../presets/ribbon.milk"),
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ComfortMode, Config, Engine, Transition};

    const W: usize = 96;
    const H: usize = 54;

    /// Renders three seconds and returns the last image and the lowest motion scale seen.
    fn run(preset: &BuiltinPreset, loud: bool, comfort: ComfortMode) -> (Vec<u8>, f64) {
        let mut engine = Engine::new(Config {
            width: W as u32,
            height: H as u32,
            comfort,
            ..Config::default()
        });
        let id = engine.load_preset(preset.text).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        let mut rgba = vec![0u8; W * H * 4];
        let mut lowest = 1.0f64;
        let mut clock = 0usize;
        for frame in 0..90 {
            let pcm: Vec<f32> = (clock..clock + 1470)
                .flat_map(|i| {
                    let t = i as f32 / 44_100.0;
                    // A bass note that pulses twice a second, plus a high tone.
                    let beat = if (t * 2.0).fract() < 0.2 { 1.0 } else { 0.3 };
                    let v = if loud {
                        0.5 * beat * (t * 80.0 * std::f32::consts::TAU).sin()
                            + 0.1 * (t * 3000.0 * std::f32::consts::TAU).sin()
                    } else {
                        0.0
                    };
                    [v, v]
                })
                .collect();
            clock += 1470;
            engine.push_pcm(&pcm, 2, 44_100);
            let info = engine
                .render_into(f64::from(frame) / 30.0, &mut rgba, W * 4)
                .unwrap();
            lowest = lowest.min(info.motion_scale);
        }
        (rgba, lowest)
    }

    fn brightness(rgba: &[u8]) -> f64 {
        rgba.chunks(4)
            .map(|p| f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2]))
            .sum::<f64>()
            / (rgba.len() as f64 / 4.0 * 765.0)
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<_> = ALL.iter().map(|p| p.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ALL.len());
    }

    #[test]
    fn every_preset_draws_a_visible_image_with_music() {
        for preset in ALL {
            let (rgba, _) = run(preset, true, ComfortMode::Standard);
            let level = brightness(&rgba);
            assert!(level > 0.01, "{} is too dark: {level}", preset.name);
        }
    }

    #[test]
    fn every_preset_reacts_to_music() {
        for preset in ALL {
            let (loud, _) = run(preset, true, ComfortMode::Standard);
            let (quiet, _) = run(preset, false, ComfortMode::Standard);
            assert_ne!(
                loud, quiet,
                "{} looks the same with and without music",
                preset.name
            );
        }
    }

    #[test]
    fn every_preset_is_calm_enough_for_calm_mode() {
        for preset in ALL {
            let (_, lowest) = run(preset, true, ComfortMode::Calm);
            assert!(
                lowest > 0.8,
                "{} needs its motion scaled to {lowest}",
                preset.name
            );
        }
    }
}
