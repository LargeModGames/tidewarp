//! Sprites: images that MilkDrop 3 presets and double presets draw over the picture. A
//! `[SPRITE1_BEGIN]` block names the image, places it and holds code that runs every step.

use std::borrow::Cow;

use crate::eel::{Pool, Program};
use crate::engine::STEP_SECONDS;
use crate::equations::{CodeError, InputSlots, Inputs, Shared, compile, read_slots, write_slots};

/// Blend modes from 0 to this number are known; others draw as mode 0.
pub(crate) const LAST_BLEND: u8 = 10;

/// One sprite block of a preset file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpriteDef {
    /// The file stem of the image in lowercase: the texture name the host adds it under.
    pub(crate) image: String,
    /// 0 draws over the finished picture. A higher layer draws into the preset's own
    /// image after its waves and shapes, so the next steps feed the sprite back and the
    /// preset's shaders work on it.
    pub(crate) layer: u8,
    pub(crate) blend: u8,
    pub(crate) alpha: f64,
    /// Red, green and blue of the color that blend mode 4 leaves out, 0 to 1.
    pub(crate) color_key: [f32; 3],
    /// Added to the `x` and `y` of the code.
    pub(crate) offset: [f64; 2],
    /// `SpriteSX` and `SpriteSY`: half of each is added to the `sx` and `sy` of the code.
    pub(crate) size: [f64; 2],
    /// Radians per second that the sprite turns, counter-clockwise.
    pub(crate) spin: f64,
    pub(crate) repeat: [f64; 2],
    pub(crate) code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    /// `[SPRITE1_BEGIN]`, or `[SPRITE1]` as one file spells it.
    Begin,
    End,
}

fn edge(line: &str) -> Option<Edge> {
    let name = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    let name = name.to_ascii_uppercase();
    let rest = name.strip_prefix("SPRITE")?;
    let suffix = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    match suffix {
        "_END" => Some(Edge::End),
        "" | "_BEGIN" if suffix.len() < rest.len() => Some(Edge::Begin),
        _ => None,
    }
}

/// The most sprites one preset text keeps; MilkDrop 3 files carry one or two, and each
/// sprite costs code and a draw every frame.
pub(crate) const MAX_SPRITES: usize = 16;

/// Takes the sprite blocks out of preset text: the text without them, which the preset
/// parser can read to its end, and the first [`MAX_SPRITES`] sprites. A block without an
/// image name is dropped.
pub(crate) fn take(text: &str) -> (Cow<'_, str>, Vec<SpriteDef>) {
    if !text.lines().any(|line| edge(line) == Some(Edge::Begin)) {
        return (Cow::Borrowed(text), Vec::new());
    }
    let mut kept = String::with_capacity(text.len());
    let mut sprites = Vec::new();
    let mut block: Option<String> = None;
    for line in text.split_inclusive('\n') {
        match (edge(line), block.as_mut()) {
            (Some(Edge::Begin), _) => block = Some(String::new()),
            (Some(Edge::End), Some(_)) => {
                let block = block.take();
                if sprites.len() < MAX_SPRITES {
                    sprites.extend(block.and_then(|b| parse(&b)));
                }
            }
            (_, Some(block)) => block.push_str(line),
            (_, None) => kept.push_str(line),
        }
    }
    sprites.extend(block.and_then(|b| parse(&b)));
    sprites.truncate(MAX_SPRITES);
    (Cow::Owned(kept), sprites)
}

/// Reads the lines of one block. Unknown keys are ignored.
fn parse(block: &str) -> Option<SpriteDef> {
    let mut def = SpriteDef {
        image: String::new(),
        layer: 0,
        blend: 0,
        alpha: 1.0,
        color_key: [0.0; 3],
        offset: [0.0; 2],
        size: [0.0; 2],
        spin: 0.0,
        repeat: [1.0; 2],
        code: String::new(),
    };
    let (mut turn, mut speed) = (0.0, 0.0);
    let mut code: Vec<(u32, &str)> = Vec::new();
    for line in block.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim_end_matches('\r');
        if let Some(number) = key.strip_prefix("code_").and_then(|n| n.parse().ok()) {
            code.push((number, value));
            continue;
        }
        let value = value.trim();
        match key.as_str() {
            "spritename" => def.image = stem(value),
            "spritecolorkey" => {
                let hex = value.trim_start_matches("0x").trim_start_matches("0X");
                if let Ok(rgb) = u32::from_str_radix(hex, 16) {
                    def.color_key = [16, 8, 0].map(|shift| ((rgb >> shift) & 0xff) as f32 / 255.0);
                }
            }
            _ => {
                let Some(number) = value.parse::<f64>().ok().filter(|n| n.is_finite()) else {
                    continue;
                };
                match key.as_str() {
                    "spritelayer" => def.layer = number.clamp(0.0, 255.0) as u8,
                    "spriteblend" => def.blend = number.clamp(0.0, 255.0) as u8,
                    "spritealpha" => def.alpha = number,
                    "spritex" => def.offset[0] = number,
                    "spritey" => def.offset[1] = number,
                    "spritesx" => def.size[0] = number,
                    "spritesy" => def.size[1] = number,
                    "spriterot" => turn = number,
                    "spritespeed" => speed = number,
                    "spriterepeatx" => def.repeat[0] = number,
                    "spriterepeaty" => def.repeat[1] = number,
                    _ => {}
                }
            }
        }
    }
    // `SpriteRot` is a mode: 1 turns one way at `SpriteSpeed`, 2 the other way.
    def.spin = match turn as i64 {
        1 => speed,
        2 => -speed,
        _ => 0.0,
    };
    code.sort_by_key(|(number, _)| *number);
    def.code = code
        .into_iter()
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n");
    (!def.image.is_empty()).then_some(def)
}

/// `sprites\Mandala1.png` as `mandala1`.
fn stem(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    stem.trim().to_ascii_lowercase()
}

/// The sprite variables the code reads and writes, with their start values.
const VARS: [(&str, f64); 16] = [
    ("x", 0.5),
    ("y", 0.5),
    ("sx", 1.0),
    ("sy", 1.0),
    ("rot", 0.0),
    ("r", 1.0),
    ("g", 1.0),
    ("b", 1.0),
    ("a", 1.0),
    ("flipx", 0.0),
    ("flipy", 0.0),
    ("repeatx", 1.0),
    ("repeaty", 1.0),
    ("blendmode", 0.0),
    ("burn", 1.0),
    ("done", 0.0),
];

/// Where and how a sprite is drawn in one step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SpriteDraw {
    /// The middle of the sprite: 0 to 1 from the left and from the top of the picture.
    pub(crate) center: [f32; 2],
    /// 1 makes the image as large as fits in the picture.
    pub(crate) scale: [f32; 2],
    /// Radians, counter-clockwise.
    pub(crate) rotation: f32,
    /// Red, green, blue and opacity, 0 to 1.
    pub(crate) tint: [f32; 4],
    pub(crate) repeat: [f32; 2],
    pub(crate) flip: [bool; 2],
    pub(crate) blend: u8,
}

/// A sprite with its compiled code and the values the code keeps between steps.
#[derive(Debug, Clone)]
pub(crate) struct SpriteRuntime {
    pub(crate) def: SpriteDef,
    pool: Pool,
    inputs: InputSlots,
    vars: [usize; 16],
    code: Program,
    steps: u64,
    done: bool,
}

impl SpriteRuntime {
    /// Compiles the code of sprite `number` of a preset, from 1.
    pub(crate) fn compile(def: SpriteDef, number: usize) -> Result<SpriteRuntime, CodeError> {
        let mut pool = Pool::default();
        let inputs = InputSlots::new(&mut pool);
        let vars = VARS.map(|(name, _)| pool.slot(name));
        let code = compile(&def.code, &mut pool, &format!("sprite{number}"))?;
        let mut start = VARS.map(|(_, value)| value);
        start[11] = def.repeat[0];
        start[12] = def.repeat[1];
        start[13] = f64::from(def.blend);
        write_slots(&mut pool, &vars, &start);
        Ok(SpriteRuntime {
            def,
            pool,
            inputs,
            vars,
            code,
            steps: 0,
            done: false,
        })
    }

    /// Runs the code for one step; `None` once the code has set `done`. `time` and `frame`
    /// count from the start of the sprite.
    pub(crate) fn run(&mut self, inputs: &Inputs, shared: &mut Shared) -> Option<SpriteDraw> {
        if self.done {
            return None;
        }
        let time = self.steps as f64 * STEP_SECONDS;
        let inputs = Inputs {
            time,
            frame: self.steps as f64,
            ..*inputs
        };
        self.steps += 1;
        self.inputs.write(&mut self.pool, &inputs);
        shared.run(&self.code, &mut self.pool);
        let [
            x,
            y,
            sx,
            sy,
            rot,
            r,
            g,
            b,
            a,
            flipx,
            flipy,
            repeatx,
            repeaty,
            blend,
            _,
            done,
        ] = read_slots(&self.pool, &self.vars);
        self.done = done != 0.0;
        let def = &self.def;
        let unit = |v: f64| {
            if v.is_finite() {
                v.clamp(0.0, 1.0) as f32
            } else {
                0.0
            }
        };
        Some(SpriteDraw {
            center: [(x + def.offset[0]) as f32, (y + def.offset[1]) as f32],
            scale: [
                (sx + def.size[0] / 2.0) as f32,
                (sy + def.size[1] / 2.0) as f32,
            ],
            rotation: (rot + def.spin * time) as f32,
            tint: [unit(r), unit(g), unit(b), unit(a * def.alpha)],
            repeat: [repeatx as f32, repeaty as f32],
            flip: [flipx != 0.0, flipy != 0.0],
            blend: if (0.0..=f64::from(LAST_BLEND)).contains(&blend) {
                blend as u8
            } else {
                0
            },
        })
    }
}

/// The corners of a sprite as clip-space x and y with texture u and v, in the order top
/// left, top right, bottom left, bottom right of the image. `screen` and `image` are sizes
/// in pixels.
pub(crate) fn corners(draw: &SpriteDraw, screen: [f32; 2], image: [f32; 2]) -> [[f32; 4]; 4] {
    // At scale 1 the image is as large as fits in the picture.
    let fit = (screen[0] / image[0].max(1.0)).min(screen[1] / image[1].max(1.0));
    let half = [
        image[0] * fit / 2.0 * draw.scale[0],
        image[1] * fit / 2.0 * draw.scale[1],
    ];
    let center = [draw.center[0] * screen[0], draw.center[1] * screen[1]];
    let (sin, cos) = draw.rotation.sin_cos();
    let u = if draw.flip[0] {
        [draw.repeat[0], 0.0]
    } else {
        [0.0, draw.repeat[0]]
    };
    let v = if draw.flip[1] {
        [draw.repeat[1], 0.0]
    } else {
        [0.0, draw.repeat[1]]
    };
    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(right, down)| {
        let dx = if right == 1 { half[0] } else { -half[0] };
        let dy = if down == 1 { half[1] } else { -half[1] };
        // Counter-clockwise on a screen whose y runs down.
        let px = center[0] + dx * cos + dy * sin;
        let py = center[1] - dx * sin + dy * cos;
        [
            px / screen[0] * 2.0 - 1.0,
            1.0 - py / screen[1] * 2.0,
            u[right],
            v[down],
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "[SPRITE1_BEGIN]\r\nSpriteName=sprites\\Mandala1.png\r\n\
        SpriteColorKey=0x10FF80\r\nSpriteLayer=1\r\nSpriteBlend=4\r\nSpriteAlpha=0.250000\r\n\
        SpriteBurn=1\r\nSpriteX=0.540000\r\nSpriteY=-0.210000\r\nSpriteSX=-0.500000\r\n\
        SpriteSY=-0.500000\r\nSpriteRot=2.000000\r\nSpriteSpeed=0.300000\r\n\
        SpriteRepeatX=1.000000\r\nSpriteRepeatY=2.000000\r\n\
        code_2=sx=new_scale;\r\ncode_1=new_scale=1.0+0.1*bass_att;\r\ncode_3=sy=new_scale;\r\n\
        [SPRITE1_END]\r\n";

    fn inputs() -> Inputs {
        Inputs {
            time: 100.0,
            fps: 60.0,
            frame: 6000.0,
            progress: 0.0,
            levels: Default::default(),
            mesh_x: 48.0,
            mesh_y: 36.0,
            pixels_x: 320.0,
            pixels_y: 180.0,
        }
    }

    fn sprite(code: &str) -> SpriteRuntime {
        let block = format!("SpriteName=a.png\nSpriteBlend=2\n{code}");
        SpriteRuntime::compile(parse(&block).unwrap(), 1).unwrap()
    }

    #[test]
    fn a_block_gives_the_image_the_placement_and_the_code_in_order() {
        let text = format!("[preset00]\nzoom=1.5\n{BLOCK}FFTAttack=0.25\n");
        let (kept, sprites) = take(&text);
        assert_eq!(kept, "[preset00]\nzoom=1.5\nFFTAttack=0.25\n");
        assert_eq!(
            sprites,
            [SpriteDef {
                image: "mandala1".to_string(),
                layer: 1,
                blend: 4,
                alpha: 0.25,
                color_key: [16.0 / 255.0, 1.0, 128.0 / 255.0],
                offset: [0.54, -0.21],
                size: [-0.5, -0.5],
                spin: -0.3,
                repeat: [1.0, 2.0],
                code: "new_scale=1.0+0.1*bass_att;\nsx=new_scale;\nsy=new_scale;".to_string(),
            }]
        );
    }

    #[test]
    fn a_preset_keeps_at_most_the_capped_number_of_sprites() {
        let text = "[SPRITE1_BEGIN]\nSpriteName=a.png\n[SPRITE1_END]\n".repeat(MAX_SPRITES * 3);
        let (kept, sprites) = take(&text);
        assert!(kept.is_empty());
        assert_eq!(sprites.len(), MAX_SPRITES);
    }

    #[test]
    fn text_without_sprites_is_kept_as_it_is() {
        let text = "[preset00]\nzoom=1.5\n";
        assert!(
            matches!(take(text), (Cow::Borrowed(kept), sprites) if kept == text && sprites.is_empty())
        );
    }

    #[test]
    fn a_bare_opening_marker_an_open_end_and_two_blocks_are_read() {
        let text = "[SPRITE1]\nSpriteName=sprites\\a.jpg\n[SPRITE1_END]\nzoom=2\n\
            [sprite2_begin]\nSpriteName=b.jfif\ncode_1=a=0.5;\n";
        let (kept, sprites) = take(text);
        assert_eq!(kept, "zoom=2\n");
        let images: Vec<_> = sprites.iter().map(|s| s.image.as_str()).collect();
        assert_eq!(images, ["a", "b"]);
    }

    #[test]
    fn a_block_without_an_image_and_lines_that_only_look_like_markers_are_no_sprites() {
        let (_, sprites) = take("[SPRITE1_BEGIN]\nSpriteBlend=4\n[SPRITE1_END]\n");
        assert!(sprites.is_empty());
        for line in [
            "[preset00]",
            "[SPRITE]",
            "[SPRITES_BEGIN]",
            "[SPRITE1_BEGIN",
            "SPRITE1_END]",
        ] {
            assert_eq!(edge(line), None, "{line}");
        }
        assert_eq!(edge(" [Sprite7_End]\r\n"), Some(Edge::End));
    }

    #[test]
    fn the_code_moves_scales_and_fades_the_sprite_from_the_documented_start_values() {
        let mut shared = Shared::new(1);
        let draw = sprite("").run(&inputs(), &mut shared).unwrap();
        assert_eq!(
            draw,
            SpriteDraw {
                center: [0.5, 0.5],
                scale: [1.0, 1.0],
                rotation: 0.0,
                tint: [1.0; 4],
                repeat: [1.0, 1.0],
                flip: [false, false],
                blend: 2,
            }
        );
        let code = "code_1=x=0.25; y=0.75; sx=2; sy=0.5; rot=1.5; a=0.5; r=0.25; flipx=1;\n\
            code_2=blendmode=4;\n";
        let draw = sprite(code).run(&inputs(), &mut shared).unwrap();
        assert_eq!((draw.center, draw.scale), ([0.25, 0.75], [2.0, 0.5]));
        assert_eq!((draw.rotation, draw.tint), (1.5, [0.25, 1.0, 1.0, 0.5]));
        assert_eq!((draw.flip, draw.blend), ([true, false], 4));
    }

    #[test]
    fn the_keys_of_the_block_shift_scale_spin_and_dim_what_the_code_sets() {
        let mut shared = Shared::new(1);
        let mut sprite = SpriteRuntime::compile(parse(BLOCK).unwrap(), 1).unwrap();
        let mut last = None;
        for _ in 0..61 {
            last = sprite.run(&inputs(), &mut shared);
        }
        let draw = last.unwrap();
        assert!((draw.center[0] - 1.04).abs() < 1e-6 && (draw.center[1] - 0.29).abs() < 1e-6);
        // new_scale is 1.1 at the normal level of 1, and half of SpriteSX is added.
        assert!((draw.scale[0] - 0.85).abs() < 1e-6, "{:?}", draw.scale);
        // One second at -0.3 radians per second.
        assert!((draw.rotation + 0.3).abs() < 1e-6, "{}", draw.rotation);
        assert_eq!(draw.tint[3], 0.25);
    }

    #[test]
    fn time_counts_from_the_start_of_the_sprite_and_values_stay_between_steps() {
        let mut shared = Shared::new(1);
        let mut sprite = sprite("code_1=x = x + 0.1; rot = time; done = above(frame, 1);\n");
        let first = sprite.run(&inputs(), &mut shared).unwrap();
        assert!((first.center[0] - 0.6).abs() < 1e-6 && first.rotation == 0.0);
        let second = sprite.run(&inputs(), &mut shared).unwrap();
        assert!((second.center[0] - 0.7).abs() < 1e-6);
        assert!((f64::from(second.rotation) - STEP_SECONDS).abs() < 1e-6);
        sprite.run(&inputs(), &mut shared);
        assert_eq!(sprite.run(&inputs(), &mut shared), None);
    }

    #[test]
    fn code_that_does_not_compile_names_the_sprite() {
        let def = parse("SpriteName=a.png\ncode_1=x = (;\n").unwrap();
        let error = SpriteRuntime::compile(def, 1).unwrap_err();
        assert_eq!(error.block, "sprite1");
    }

    fn draw(scale: [f32; 2], rotation: f32) -> SpriteDraw {
        SpriteDraw {
            center: [0.5, 0.5],
            scale,
            rotation,
            tint: [1.0; 4],
            repeat: [1.0, 1.0],
            flip: [false, false],
            blend: 0,
        }
    }

    #[test]
    fn at_scale_1_the_image_is_as_large_as_fits_and_keeps_its_shape() {
        // A square image on a 200 by 100 screen is 100 pixels wide: half of the width.
        let square = corners(&draw([1.0, 1.0], 0.0), [200.0, 100.0], [64.0, 64.0]);
        assert_eq!(square[0], [-0.5, 1.0, 0.0, 0.0]);
        assert_eq!(square[3], [0.5, -1.0, 1.0, 1.0]);
        // A wide image fills the width and half of the height.
        let wide = corners(&draw([1.0, 1.0], 0.0), [200.0, 100.0], [400.0, 100.0]);
        assert_eq!(wide[0], [-1.0, 0.5, 0.0, 0.0]);
        let half = corners(&draw([0.5, 0.5], 0.0), [200.0, 100.0], [64.0, 64.0]);
        assert_eq!(half[0], [-0.25, 0.5, 0.0, 0.0]);
    }

    #[test]
    fn a_quarter_turn_moves_the_top_left_corner_to_the_bottom_left() {
        let turn = std::f32::consts::FRAC_PI_2;
        let turned = corners(&draw([1.0, 1.0], turn), [100.0, 100.0], [64.0, 64.0]);
        let [x, y, u, v] = turned[0];
        assert!((x + 1.0).abs() < 1e-5 && (y + 1.0).abs() < 1e-5, "{x} {y}");
        assert_eq!([u, v], [0.0, 0.0]);
    }

    #[test]
    fn a_flip_and_a_repeat_change_the_texture_coordinates() {
        let mut sprite = draw([1.0, 1.0], 0.0);
        sprite.flip = [true, false];
        sprite.repeat = [2.0, 3.0];
        let quad = corners(&sprite, [100.0, 100.0], [64.0, 64.0]);
        assert_eq!(&quad[0][2..], [2.0, 0.0]);
        assert_eq!(&quad[3][2..], [0.0, 3.0]);
    }
}
