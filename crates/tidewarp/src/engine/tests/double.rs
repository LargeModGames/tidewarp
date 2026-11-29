//! Double presets (`.milk2`) in the engine.

use super::*;
#[cfg(feature = "gpu")]
use crate::blend::BlendPattern;

const WHITE: &str = "[preset00]\nfWaveAlpha=0\nob_size=0.5\nob_r=1\nob_g=1\nob_b=1\nob_a=1\n";
const BLACK: &str = "[preset00]\nfWaveAlpha=0\n";
const OTHER: &str = "[preset00]\nfDecay=0.95\nzoom=0.97\nfWaveAlpha=1\nnWaveMode=2\n\
    per_frame_1=wave_g = 0.5 + 0.5*cos(time);\nper_pixel_1=zoom = zoom + rad*0.05;\n";

/// A double preset with `header` lines and the two preset texts.
fn double(header: &str, first: &str, second: &str) -> String {
    format!(
        "{header}[PRESET1_BEGIN]\n{first}[PRESET1_END]\n[PRESET2_BEGIN]\n{second}[PRESET2_END]\n"
    )
}

/// The last of `count` frames of `text`, played with a tone.
fn frames(text: &str, count: u32) -> Vec<u8> {
    let mut engine = engine();
    let id = engine.load_preset(text).unwrap();
    engine.switch_to(id, Transition::Cut).unwrap();
    engine.push_pcm(&tone(2048), 2, 44_100);
    let mut rgba = Vec::new();
    for frame in 0..count {
        rgba = render(&mut engine, f64::from(frame) / 60.0);
    }
    rgba
}

#[test]
fn a_double_preset_shows_both_presets_by_its_progress() {
    assert!(
        frames(WHITE, 3)
            .chunks(4)
            .all(|p| p == [255, 255, 255, 255])
    );
    let quarter = double("blending_progress=0.25\n", BLACK, WHITE);
    assert!(
        frames(&quarter, 3)
            .chunks(4)
            .all(|p| p == [64, 64, 64, 255])
    );
    let most = double("blending_progress=0.75\n", BLACK, WHITE);
    assert!(
        frames(&most, 3)
            .chunks(4)
            .all(|p| p == [191, 191, 191, 255])
    );
}

#[test]
fn at_progress_0_and_1_a_double_shows_one_of_its_presets_alone() {
    let first = double("blending_progress=0\n", SIMPLE, OTHER);
    assert_eq!(frames(&first, 12), frames(SIMPLE, 12));
    let second = double("blending_progress=1\n", SIMPLE, OTHER);
    assert_eq!(frames(&second, 12), frames(OTHER, 12));
    assert_ne!(frames(SIMPLE, 12), frames(OTHER, 12));
}

#[test]
fn a_broken_double_fails_to_load_and_a_bad_statement_is_skipped_by_its_half() {
    let mut engine = engine();
    let unfinished = double("", SIMPLE, OTHER).replace("[PRESET2_END]\n", "");
    assert_eq!(
        engine.load_preset(&unfinished).unwrap_err(),
        Error::Parse(ParseError::BrokenDouble)
    );
    let empty = double("", SIMPLE, "");
    assert_eq!(
        engine.load_preset(&empty).unwrap_err(),
        Error::Parse(ParseError::Empty)
    );
    assert!(engine.templates.iter().all(|slot| slot.template.is_none()));
    let bad = "[preset00]\nper_frame_1=zoom = (;\n";
    for (text, block) in [
        (double("", SIMPLE, bad), "preset2/per_frame"),
        (double("", bad, SIMPLE), "preset1/per_frame"),
    ] {
        let id = engine.load_preset(&text).unwrap();
        let skipped = engine.skipped(id);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].block, block);
    }
}

#[test]
fn a_half_that_needs_shaders_fails_the_double_without_a_gpu() {
    let mut engine = engine();
    let shaded = "[preset00]\ncomp_1=`shader_body { ret = 1; }\n";
    assert_eq!(
        engine.load_preset(&double("", SIMPLE, shaded)).unwrap_err(),
        Error::NeedsShaders
    );
}

#[test]
fn blends_into_out_of_and_between_doubles_end() {
    let mut engine = engine();
    let single = engine.load_preset(SIMPLE).unwrap();
    let a = engine.load_preset(&double("", SIMPLE, OTHER)).unwrap();
    let b = engine.load_preset(&double("", WHITE, BLACK)).unwrap();
    engine.switch_to(single, Transition::Cut).unwrap();
    let mut frame = 0;
    for id in [a, b, single] {
        engine.switch_to(id, Transition::Blend(0.2)).unwrap();
        assert!(engine.fading.is_some());
        assert_eq!(engine.current_preset(), Some(id));
        for _ in 0..15 {
            frame += 1;
            render(&mut engine, f64::from(frame) / 60.0);
        }
        assert!(engine.fading.is_none());
    }
    assert!(engine.active.as_ref().unwrap().partner.is_none());
}

#[test]
fn a_resize_reaches_both_halves_of_a_double() {
    let mut engine = engine();
    let id = engine.load_preset(&double("", SIMPLE, OTHER)).unwrap();
    engine.switch_to(id, Transition::Cut).unwrap();
    render(&mut engine, 0.0);
    engine.resize(20, 10);
    let active = engine.active.as_ref().unwrap();
    let second = &active.partner.as_ref().unwrap().half;
    for half in [active, second] {
        assert_eq!(half.size, [20, 10]);
        assert_eq!((half.canvas.width(), half.canvas.height()), (20, 10));
    }
    let mut rgba = vec![0u8; 20 * 10 * 4];
    engine.render_into(0.1, &mut rgba, 20 * 4).unwrap();
}

#[test]
fn a_double_needs_the_textures_of_both_halves() {
    let mut engine = Engine::new(Config {
        allow_shader_presets: true,
        ..Config::default()
    });
    let sampling = |name: &str| {
        format!("[preset00]\ncomp_1=`shader_body {{ ret = tex2D(sampler_{name}, uv).xyz; }}\n")
    };
    let text = double("", &sampling("worms"), &sampling("clouds"));
    let id = engine.load_preset(&text).unwrap();
    assert_eq!(engine.textures_needed(id), ["clouds", "worms"]);
}

#[test]
fn a_cut_into_a_double_is_a_slow_blend_in_the_photosensitive_mode() {
    let mut engine = engine();
    engine.set_comfort(ComfortMode::Photosensitive);
    let single = engine.load_preset(SIMPLE).unwrap();
    let id = engine.load_preset(&double("", WHITE, BLACK)).unwrap();
    engine.switch_to(single, Transition::Cut).unwrap();
    render(&mut engine, 0.0);
    engine.switch_to(id, Transition::Cut).unwrap();
    assert!(
        matches!(engine.fading, Some(Fade { total, .. }) if total >= PHOTOSENSITIVE_BLEND_SECONDS)
    );
}

#[test]
fn unloading_a_double_frees_its_slot_for_the_next_preset() {
    let mut engine = engine();
    let id = engine.load_preset(&double("", SIMPLE, OTHER)).unwrap();
    engine.unload_preset(id).unwrap();
    assert_eq!(
        engine.switch_to(id, Transition::Cut),
        Err(Error::UnknownPreset)
    );
    let next = engine.load_preset(SIMPLE).unwrap();
    assert_eq!(next.slot, id.slot);
}

#[cfg(feature = "gpu")]
#[test]
fn a_double_on_the_gpu_mixes_its_halves_before_the_one_readback() {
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
    let text = double("blending_progress=0.25\n", &flat(0), &flat(1));
    let id = engine.load_preset(&text).unwrap();
    engine.switch_to(id, Transition::Cut).unwrap();
    render(&mut engine, 0.0);
    let rgba = render(&mut engine, 0.1);
    assert!(
        rgba.chunks(4).all(|p| p[0].abs_diff(64) <= 2),
        "{:?}",
        &rgba[..4]
    );
}

/// The share of white columns in the middle row, and whether the left edge is white.
fn white_side(rgba: &[u8]) -> (f32, bool) {
    let row = &rgba[18 * 64 * 4..19 * 64 * 4];
    let white = row.chunks(4).filter(|p| p[0] > 127).count();
    (white as f32 / 64.0, row[0] > 127)
}

#[test]
fn a_pattern_puts_the_second_preset_on_its_side_of_the_image() {
    // A side wipe shows the second preset on the right at random_1 = 0 and on the left
    // at 0.5, whatever the direction is.
    let header = |random_1: f32, direction: i32| {
        format!(
            "blending_pattern=side\nblending_progress=0.3\nblending_direction={direction}\n\
             random_1={random_1}\n"
        )
    };
    for direction in [1, -1] {
        let right = double(&header(0.0, direction), BLACK, WHITE);
        let (share, left) = white_side(&frames(&right, 3));
        assert!((share - 0.17).abs() <= 0.03 && !left, "{share} {left}");
        let other = double(&header(0.5, direction), BLACK, WHITE);
        let (share, left) = white_side(&frames(&other, 3));
        assert!((share - 0.17).abs() <= 0.03 && left, "{share} {left}");
    }
}

#[cfg(feature = "gpu")]
#[test]
fn the_gpu_mixes_a_pattern_like_the_cpu() {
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
    for pattern in [
        BlendPattern::Cercle,
        BlendPattern::Plasma2,
        BlendPattern::Snail,
    ] {
        let header = format!(
            "blending_pattern={}\nblending_progress=0.5\nblending_direction=-1\n\
             random_1=0.2\nrandom_2=0.9\n",
            pattern.name()
        );
        let id = engine
            .load_preset(&double(&header, &flat(0), &flat(1)))
            .unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        render(&mut engine, 0.0);
        let rgba = render(&mut engine, 0.1);

        let mut mask = Mask::new(Some(pattern), true, [0.2, 0.9, 0.5, 0.5, 0.5]);
        let mut expected = vec![[1.0; 3]; 64 * 36];
        mask.mix_into(&mut expected, &[[0.0; 3]; 64 * 36], [64, 36], 0.5);
        let off = rgba
            .chunks(4)
            .zip(&expected)
            .filter(|(p, e)| p[0].abs_diff((e[0] * 255.0 + 0.5) as u8) > 2)
            .count();
        assert_eq!(off, 0, "{pattern:?}");
        assert!(rgba.chunks(4).any(|p| p[0] > 250) && rgba.chunks(4).any(|p| p[0] < 5));
        engine.unload_preset(id).unwrap();
    }
}
