//! Sprites of presets and double presets in the engine.

use super::*;

/// A sprite block that draws the image `dot` with `keys` and code `lines`.
fn sprite(keys: &str, lines: &str) -> String {
    format!("[SPRITE1_BEGIN]\nSpriteName=sprites\\Dot.png\n{keys}{lines}[SPRITE1_END]\n")
}

fn double(first: &str, second: &str, rest: &str) -> String {
    format!(
        "blending_progress=0.5\n[PRESET1_BEGIN]\n{first}[PRESET1_END]\n\
         [PRESET2_BEGIN]\n{second}[PRESET2_END]\n{rest}"
    )
}

#[test]
fn a_preset_needs_the_images_of_its_sprites_as_textures() {
    let mut engine = engine();
    let text = format!("{SIMPLE}{}", sprite("", ""));
    let id = engine.load_preset(&text).unwrap();
    assert_eq!(engine.textures_needed(id), ["dot"]);

    let other = "[SPRITE1_BEGIN]\nSpriteName=Rose1.jpg\n[SPRITE1_END]\n";
    let text = double(&format!("{SIMPLE}{other}"), SIMPLE, &sprite("", ""));
    let id = engine.load_preset(&text).unwrap();
    assert_eq!(engine.textures_needed(id), ["dot", "rose1"]);
}

#[test]
fn a_sprite_of_a_double_goes_over_the_mix_or_into_both_presets_by_its_layer() {
    let mut engine = engine();
    let sprites = |layer: u8| {
        let text = double(
            SIMPLE,
            SIMPLE,
            &sprite(&format!("SpriteLayer={layer}\n"), ""),
        );
        let id = engine.load_preset(&text).unwrap();
        let template = engine.templates[id.slot].template.as_ref().unwrap();
        let second = &template.partner.as_ref().unwrap().0;
        [
            template.sprites.len(),
            second.sprites.len(),
            template.over.len(),
        ]
    };
    let mut sprites = sprites;
    assert_eq!(sprites(0), [0, 0, 1]);
    assert_eq!(sprites(1), [1, 1, 0]);
}

#[test]
fn sprite_code_that_does_not_compile_is_skipped_and_names_the_sprite() {
    let mut engine = engine();
    let bad = sprite("", "code_1=x = (;\ncode_2=a = 0.5;\n");
    for (text, block) in [
        (format!("{SIMPLE}{bad}"), "sprite1"),
        (
            double(SIMPLE, &format!("{SIMPLE}{bad}"), ""),
            "preset2/sprite1",
        ),
        (double(SIMPLE, SIMPLE, &bad), "sprite1"),
    ] {
        let id = engine.load_preset(&text).unwrap();
        let skipped = engine.skipped(id);
        assert_eq!(skipped.len(), 1);
        let skip = (skipped[0].block.as_str(), skipped[0].text.as_str());
        assert_eq!(skip, (block, "x = (;"));
    }
}

#[test]
fn a_preset_with_a_sprite_plays_without_a_gpu() {
    let mut engine = engine();
    let text = format!("{SIMPLE}{}", sprite("", "code_1=a=0.5;\n"));
    let id = engine.load_preset(&text).unwrap();
    engine.switch_to(id, Transition::Cut).unwrap();
    render(&mut engine, 0.0);
    render(&mut engine, 0.1);
}

#[cfg(feature = "gpu")]
mod gpu {
    use super::*;
    use crate::TextureImage;

    /// A preset that shows one grey level; with `keep` it shows what its image held before.
    fn flat(level: f32, keep: bool) -> String {
        let warp = if keep {
            "tex2D(sampler_main, uv).xyz".to_string()
        } else {
            level.to_string()
        };
        format!(
            "[preset00]\nfWaveAlpha=0\nfDecay=1\nwarp_1=`shader_body {{ ret = {warp}; }}\n\
             comp_1=`shader_body {{ ret = tex2D(sampler_main, uv).xyz; }}\n"
        )
    }

    /// An engine of 64 by 36 pixels with the texture `dot`: `pixels` as 2 by 2 RGBA.
    fn engine_with_dot(pixels: [[u8; 4]; 4]) -> Option<Engine> {
        let mut engine = gpu_engine(Config {
            width: 64,
            height: 36,
            ..Config::default()
        })?;
        let image = TextureImage::new(2, 2, pixels.concat()).unwrap();
        engine.add_texture("dot", image).unwrap();
        Some(engine)
    }

    /// The frame after `steps` steps of `text`.
    fn play(engine: &mut Engine, text: &str, steps: u32) -> Vec<u8> {
        let id = engine.load_preset(text).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        let mut rgba = Vec::new();
        for step in 0..steps {
            rgba = render(engine, f64::from(step) * STEP_SECONDS);
        }
        engine.unload_preset(id).unwrap();
        rgba
    }

    fn at(rgba: &[u8], x: usize, y: usize) -> [u8; 3] {
        let i = (y * 64 + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    }

    const RED: [[u8; 4]; 4] = [[255, 0, 0, 255]; 4];

    #[test]
    fn a_sprite_is_drawn_at_the_place_and_size_its_code_sets() {
        let Some(mut engine) = engine_with_dot(RED) else {
            return;
        };
        // At scale 1 the square image is 36 pixels: as high as the picture.
        let block = sprite(
            "SpriteLayer=0\nSpriteBlend=1\n",
            "code_1=sx=0.5; sy=0.5; x=0.25;\n",
        );
        let rgba = play(&mut engine, &format!("{}{block}", flat(0.0, false)), 2);
        assert_eq!(at(&rgba, 16, 18), [255, 0, 0]);
        assert_eq!(at(&rgba, 8, 10), [255, 0, 0]);
        assert_eq!(at(&rgba, 24, 26), [255, 0, 0]);
        for (x, y) in [(5, 18), (27, 18), (16, 7), (16, 29), (48, 18)] {
            assert_eq!(at(&rgba, x, y), [0, 0, 0], "{x},{y}");
        }
    }

    #[test]
    fn the_keys_of_the_block_shift_and_scale_the_sprite() {
        let Some(mut engine) = engine_with_dot(RED) else {
            return;
        };
        // SpriteSX -1 takes half from the scale 1 of the code; SpriteX moves it right.
        let block = sprite(
            "SpriteLayer=0\nSpriteBlend=1\nSpriteSX=-1\nSpriteSY=-1\nSpriteX=0.25\n",
            "",
        );
        let rgba = play(&mut engine, &format!("{}{block}", flat(0.0, false)), 2);
        assert_eq!(at(&rgba, 48, 18), [255, 0, 0]);
        assert_eq!(at(&rgba, 32, 18), [0, 0, 0]);
        assert_eq!(at(&rgba, 48, 4), [0, 0, 0]);
    }

    #[test]
    fn a_higher_layer_feeds_the_sprite_back_and_layer_0_does_not() {
        let Some(mut engine) = engine_with_dot(RED) else {
            return;
        };
        // The sprite ends after its second step; the preset keeps its image.
        let block = |layer: u8| {
            sprite(
                &format!("SpriteLayer={layer}\nSpriteBlend=1\n"),
                "code_1=sx=0.5; sy=0.5; done=above(frame,0);\n",
            )
        };
        let deep = play(&mut engine, &format!("{}{}", flat(0.0, true), block(1)), 12);
        assert_eq!(at(&deep, 32, 18), [255, 0, 0]);
        let top = play(&mut engine, &format!("{}{}", flat(0.0, true), block(0)), 12);
        assert_eq!(at(&top, 32, 18), [0, 0, 0]);
    }

    #[test]
    fn each_blend_mode_combines_the_sprite_with_the_picture_in_its_own_way() {
        // A quarter grey sprite over a picture at 0.6.
        let Some(mut engine) = engine_with_dot([[64, 64, 64, 255]; 4]) else {
            return;
        };
        let expected = [
            (0, 0.5, 108),  // blend: half of each
            (1, 1.0, 64),   // decal
            (2, 1.0, 217),  // additive
            (3, 1.0, 131),  // source color: s*s + d*(1 - s)
            (4, 1.0, 64),   // color key: not the key color, so opaque
            (5, 1.0, 38),   // multiplicative
            (6, 1.0, 89),   // subtractive
            (7, 1.0, 140),  // invert: s*(1 - d) + d*(1 - s)
            (8, 1.0, 153),  // cut-off: too dark to show
            (9, 1.0, 64),   // darken
            (10, 1.0, 191), // vivid: d*(1 + s)
        ];
        for (mode, alpha, value) in expected {
            let block = sprite(
                &format!("SpriteLayer=0\nSpriteBlend={mode}\nSpriteAlpha={alpha}\n"),
                "code_1=sx=4; sy=4;\n",
            );
            let rgba = play(&mut engine, &format!("{}{block}", flat(0.6, false)), 2);
            let got = at(&rgba, 32, 18)[0];
            assert!(got.abs_diff(value) <= 2, "mode {mode}: {got}, not {value}");
        }
    }

    #[test]
    fn the_color_key_leaves_out_the_pixels_of_that_color() {
        // The left column of the image is black, the right one white.
        let (black, white) = ([0, 0, 0, 255], [255, 255, 255, 255]);
        let Some(mut engine) = engine_with_dot([black, white, black, white]) else {
            return;
        };
        let block = sprite(
            "SpriteLayer=0\nSpriteBlend=4\nSpriteColorKey=0x000000\n",
            "",
        );
        let rgba = play(&mut engine, &format!("{}{block}", flat(0.6, false)), 2);
        // The image spans x 14 to 50, each of its columns 18 pixels wide.
        assert!(
            at(&rgba, 18, 18)[0].abs_diff(153) <= 2,
            "{:?}",
            at(&rgba, 18, 18)
        );
        assert_eq!(at(&rgba, 45, 18), [255, 255, 255]);
    }

    #[test]
    fn a_sprite_whose_image_was_not_added_is_not_drawn() {
        let Some(mut engine) = gpu_engine(Config {
            width: 64,
            height: 36,
            ..Config::default()
        }) else {
            return;
        };
        let block = sprite("SpriteLayer=0\nSpriteBlend=1\n", "");
        let rgba = play(&mut engine, &format!("{}{block}", flat(0.6, false)), 2);
        assert!(rgba.chunks(4).all(|p| p[0].abs_diff(153) <= 2));
    }

    #[test]
    fn a_sprite_of_a_double_is_drawn_over_the_mix_of_its_presets() {
        let Some(mut engine) = engine_with_dot(RED) else {
            return;
        };
        let block = sprite("SpriteLayer=0\nSpriteBlend=1\n", "code_1=sx=0.5; sy=0.5;\n");
        let text = double(&flat(0.2, false), &flat(1.0, false), &block);
        let rgba = play(&mut engine, &text, 2);
        assert_eq!(at(&rgba, 32, 18), [255, 0, 0]);
        // An even mix of 0.2 and 1 beside the sprite.
        assert!(
            at(&rgba, 5, 5)[0].abs_diff(153) <= 2,
            "{:?}",
            at(&rgba, 5, 5)
        );
    }
}
