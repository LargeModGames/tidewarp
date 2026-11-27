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

/// Built-in presets with pixel shaders and MilkDrop 3's `get_fft`. They need an engine
/// made with [`crate::Engine::with_gpu`] (feature `gpu`); other engines refuse them with
/// [`crate::Error::NeedsShaders`].
pub const SHADER: &[BuiltinPreset] = &[
    BuiltinPreset {
        name: "Tidewarp Sunrise",
        text: include_str!("../presets/sunrise.milk"),
    },
    BuiltinPreset {
        name: "Tidewarp Lasers",
        text: include_str!("../presets/lasers.milk"),
    },
    BuiltinPreset {
        name: "Tidewarp Dancer",
        text: include_str!("../presets/dancer.milk"),
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, Engine, Transition};

    const W: usize = 96;
    const H: usize = 54;

    fn config() -> Config {
        Config {
            width: W as u32,
            height: H as u32,
            ..Config::default()
        }
    }

    /// Renders three seconds and returns the last image.
    fn run(preset: &BuiltinPreset, loud: bool) -> Vec<u8> {
        run_on(Engine::new(config()), preset, loud)
    }

    fn run_on(mut engine: Engine, preset: &BuiltinPreset, loud: bool) -> Vec<u8> {
        let id = engine.load_preset(preset.text).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        let mut rgba = vec![0u8; W * H * 4];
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
            engine
                .render_into(f64::from(frame) / 30.0, &mut rgba, W * 4)
                .unwrap();
        }
        rgba
    }

    fn brightness(rgba: &[u8]) -> f64 {
        rgba.chunks(4)
            .map(|p| f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2]))
            .sum::<f64>()
            / (rgba.len() as f64 / 4.0 * 765.0)
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<_> = ALL.iter().chain(SHADER).map(|p| p.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ALL.len() + SHADER.len());
    }

    #[test]
    fn an_engine_without_a_gpu_refuses_the_shader_presets() {
        for preset in SHADER {
            let mut engine = Engine::new(config());
            assert_eq!(
                engine.load_preset(preset.text),
                Err(crate::Error::NeedsShaders),
                "{}",
                preset.name
            );
        }
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn every_shader_preset_draws_and_reacts_to_music_on_the_gpu() {
        let Ok(probe) = Engine::with_gpu(config()) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        drop(probe);
        let gpu = || Engine::with_gpu(config()).unwrap();
        for preset in SHADER {
            let loud = run_on(gpu(), preset, true);
            let level = brightness(&loud);
            assert!(level > 0.01, "{} is too dark: {level}", preset.name);
            let quiet = run_on(gpu(), preset, false);
            assert_ne!(
                loud, quiet,
                "{} looks the same with and without music",
                preset.name
            );
        }
    }

    #[test]
    fn every_preset_draws_a_visible_image_with_music() {
        for preset in ALL {
            let rgba = run(preset, true);
            let level = brightness(&rgba);
            assert!(level > 0.01, "{} is too dark: {level}", preset.name);
        }
    }

    #[test]
    fn every_preset_reacts_to_music() {
        for preset in ALL {
            let loud = run(preset, true);
            let quiet = run(preset, false);
            assert_ne!(
                loud, quiet,
                "{} looks the same with and without music",
                preset.name
            );
        }
    }
}
