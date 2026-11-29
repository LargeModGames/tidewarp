//! Preset changes through a blend pattern.

use super::*;

const WHITE: &str = "[preset00]\nfWaveAlpha=0\nob_size=0.5\nob_r=1\nob_g=1\nob_b=1\nob_a=1\n";
/// Black from its first step, whatever image it starts from.
const DARK: &str = "[preset00]\nfWaveAlpha=0\nfDecay=0\n";

fn vertical(seconds: f64) -> Transition {
    Transition::Pattern {
        pattern: BlendPattern::Vertical,
        seconds,
        inward: true,
    }
}

/// The red value at column `x` of the middle row of a 64 by 36 frame.
fn at(rgba: &[u8], x: usize) -> u8 {
    rgba[(18 * 64 + x) * 4]
}

/// Renders the steps `from..=to` and gives the last frame.
fn steps(engine: &mut Engine, from: u32, to: u32) -> Vec<u8> {
    let mut rgba = Vec::new();
    for step in from..=to {
        rgba = render(engine, f64::from(step) * STEP_SECONDS);
    }
    rgba
}

#[test]
fn a_pattern_transition_brings_the_new_preset_in_through_the_pattern() {
    let mut engine = engine();
    let white = engine.load_preset(WHITE).unwrap();
    let dark = engine.load_preset(DARK).unwrap();
    engine.switch_to(white, Transition::Cut).unwrap();
    render(&mut engine, 0.0);
    engine.switch_to(dark, vertical(1.0)).unwrap();
    // Halfway, the new preset has come in from the right up to the middle.
    let half = steps(&mut engine, 1, 30);
    assert_eq!((at(&half, 8), at(&half, 56)), (255, 0));
    assert!(engine.fading.is_some());
    let done = steps(&mut engine, 31, 61);
    assert!(engine.fading.is_none());
    assert!(done.chunks(4).all(|p| p == [0, 0, 0, 255]));
}

#[test]
fn a_pattern_transition_of_no_seconds_is_a_cut() {
    let mut engine = engine();
    let white = engine.load_preset(WHITE).unwrap();
    let dark = engine.load_preset(DARK).unwrap();
    engine.switch_to(white, Transition::Cut).unwrap();
    for seconds in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        engine.switch_to(dark, vertical(seconds)).unwrap();
        assert!(engine.fading.is_none(), "{seconds}");
    }
}

#[test]
fn the_photosensitive_mode_turns_a_pattern_into_a_slow_even_blend() {
    let mut engine = engine();
    engine.set_comfort(ComfortMode::Photosensitive);
    let white = engine.load_preset(WHITE).unwrap();
    let dark = engine.load_preset(DARK).unwrap();
    engine.switch_to(white, Transition::Cut).unwrap();
    render(&mut engine, 0.0);
    engine.switch_to(dark, vertical(1.0)).unwrap();
    let fade = engine.fading.as_mut().unwrap();
    assert!(fade.total >= PHOTOSENSITIVE_BLEND_SECONDS);
    assert!(fade.mask.weights([64, 36], 0.5).is_none());
}

#[test]
fn each_pattern_transition_gets_its_own_randoms_and_a_seed_repeats_them() {
    let first = pattern_randoms(7, 1);
    assert_eq!(first, pattern_randoms(7, 1));
    assert_ne!(first, pattern_randoms(7, 2));
    assert_ne!(first, pattern_randoms(8, 1));
    assert!(first.iter().all(|r| (0.0..1.0).contains(r)));
}

#[cfg(feature = "gpu")]
#[test]
fn a_pattern_transition_runs_on_the_gpu() {
    let Some(mut engine) = gpu_engine(Config {
        width: 64,
        height: 36,
        ..Config::default()
    }) else {
        return;
    };
    let flat = |level: u8| {
        format!(
            "[preset00]\nfWaveAlpha=0\nwarp_1=`shader_body {{ ret = {level}; }}\n\
             comp_1=`shader_body {{ ret = tex2D(sampler_main, uv).xyz; }}\n"
        )
    };
    let white = engine.load_preset(&flat(1)).unwrap();
    let dark = engine.load_preset(&flat(0)).unwrap();
    engine.switch_to(white, Transition::Cut).unwrap();
    render(&mut engine, 0.0);
    engine.switch_to(dark, vertical(1.0)).unwrap();
    let half = steps(&mut engine, 1, 30);
    assert_eq!((at(&half, 8), at(&half, 56)), (255, 0));
    let done = steps(&mut engine, 31, 61);
    assert!(done.chunks(4).all(|p| p[0] == 0));
}
