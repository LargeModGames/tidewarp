//! Splitter for MilkDrop 3 `.milk2` double presets: two presets and a blend frozen at
//! one progress value.

use std::borrow::Cow;

use crate::blend::BlendPattern;
use crate::preset::{MAX_PRESET_BYTES, ParseError};

/// The parts of a double preset.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Double<'a> {
    /// The text of each preset, without sprite blocks.
    pub(crate) halves: [Cow<'a, str>; 2],
    pub(crate) mix: Mix,
    /// How many sprite blocks the file holds.
    pub(crate) sprites: usize,
}

/// How the two presets of a double are mixed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mix {
    /// `None` for a name this version does not know: an even mix all over the image.
    pub(crate) pattern: Option<BlendPattern>,
    /// The share of the second preset, 0 to 1.
    pub(crate) progress: f32,
    /// `blending_direction=-1`: the second preset grows from the inside.
    pub(crate) inward: bool,
    pub(crate) random: [f32; 5],
}

impl Default for Mix {
    fn default() -> Mix {
        Mix {
            pattern: None,
            progress: 0.5,
            inward: false,
            random: [0.5; 5],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marker {
    /// `[PRESET1_BEGIN]` or `[PRESET2_BEGIN]`, as 0 or 1.
    Begin(usize),
    End(usize),
    /// `[SPRITE1_BEGIN]`, or `[SPRITE1]` as one file spells it.
    SpriteBegin,
    SpriteEnd,
}

fn marker(line: &str) -> Option<Marker> {
    let name = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    let name = name.to_ascii_uppercase();
    match name.as_str() {
        "PRESET1_BEGIN" => return Some(Marker::Begin(0)),
        "PRESET2_BEGIN" => return Some(Marker::Begin(1)),
        "PRESET1_END" => return Some(Marker::End(0)),
        "PRESET2_END" => return Some(Marker::End(1)),
        _ => {}
    }
    let rest = name.strip_prefix("SPRITE")?;
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    match rest {
        "" | "_BEGIN" if rest.len() < name.len() - "SPRITE".len() => Some(Marker::SpriteBegin),
        "_END" => Some(Marker::SpriteEnd),
        _ => None,
    }
}

/// Splits `.milk2` text; `None` when the text has no `[PRESET1_BEGIN]` line, so it is an
/// ordinary preset.
pub(crate) fn split(text: &str) -> Option<Result<Double<'_>, ParseError>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut begin = [None; 2];
    let mut end = [None; 2];
    let mut sprites = 0;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        match marker(line) {
            Some(Marker::Begin(n)) if begin[n].is_none() => begin[n] = Some((start, at)),
            Some(Marker::End(n)) if end[n].is_none() => end[n] = Some(start),
            Some(Marker::SpriteBegin) => sprites += 1,
            _ => {}
        }
    }
    let (header_end, first) = begin[0]?;
    if text.len() > MAX_PRESET_BYTES {
        return Some(Err(ParseError::TooLarge));
    }
    let (Some(first_end), Some((second_begin, second)), Some(second_end)) =
        (end[0], begin[1], end[1])
    else {
        return Some(Err(ParseError::BrokenDouble));
    };
    if first > first_end || first_end > second_begin || second > second_end {
        return Some(Err(ParseError::BrokenDouble));
    }
    Some(Ok(Double {
        halves: [
            without_sprites(&text[first..first_end]),
            without_sprites(&text[second..second_end]),
        ],
        mix: header(&text[..header_end]),
        sprites,
    }))
}

/// `half` without its sprite blocks, which would end the preset parser early.
fn without_sprites(half: &str) -> Cow<'_, str> {
    if !half
        .lines()
        .any(|line| marker(line) == Some(Marker::SpriteBegin))
    {
        return Cow::Borrowed(half);
    }
    let mut kept = String::with_capacity(half.len());
    let mut in_sprite = false;
    for line in half.split_inclusive('\n') {
        match marker(line) {
            Some(Marker::SpriteBegin) => in_sprite = true,
            Some(Marker::SpriteEnd) => in_sprite = false,
            _ if !in_sprite => kept.push_str(line),
            _ => {}
        }
    }
    Cow::Owned(kept)
}

/// Reads the lines before the first preset. Unknown keys and free text are ignored.
fn header(text: &str) -> Mix {
    let mut mix = Mix::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if key == "blending_pattern" {
            mix.pattern = BlendPattern::from_name(value);
            continue;
        }
        let Ok(number) = value.parse::<f32>() else {
            continue;
        };
        if !number.is_finite() {
            continue;
        }
        match key.as_str() {
            "blending_progress" => mix.progress = number.clamp(0.0, 1.0),
            "blending_direction" => mix.inward = number < 0.0,
            _ => {
                let slot = key
                    .strip_prefix("random_")
                    .and_then(|n| n.parse::<usize>().ok())
                    .and_then(|n| n.checked_sub(1));
                if let Some(slot) = slot.filter(|&slot| slot < mix.random.len()) {
                    mix.random[slot] = number.clamp(0.0, 1.0);
                }
            }
        }
    }
    mix
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset::Preset;

    const DOUBLE: &str = "Created with MILKDROP 3.30 on 03/12/2023 at 14:47:11\n\
        sprite=1\n\
        blending_pattern=snail\n\
        blending_progress=0.44\n\
        blending_direction=-1\n\
        random_1=0.1\nrandom_2=0.2\nrandom_3=0.3\nrandom_4=0.4\nrandom_5=0.9\n\
        \n\
        [PRESET1_BEGIN]\nNAME=first\n[preset00]\nfDecay=0.9\nzoom=1.5\n[PRESET1_END]\n\
        \n\
        [PRESET2_BEGIN]\nNAME=second\n[preset00]\nfDecay=0.8\nzoom=0.5\n[PRESET2_END]\n\
        \n\
        [SPRITE1_BEGIN]\nSpriteName=sprites\\x.png\ncode_1=a=1.0;\n[SPRITE1_END]\n";

    fn double(text: &str) -> Double<'_> {
        split(text).expect("a double").expect("splits")
    }

    #[test]
    fn an_ordinary_preset_is_not_a_double() {
        assert_eq!(split("[preset00]\nfDecay=0.9\n"), None);
        assert_eq!(split(""), None);
    }

    #[test]
    fn the_header_and_both_presets_come_through() {
        let double = double(DOUBLE);
        assert_eq!(
            double.mix,
            Mix {
                pattern: Some(BlendPattern::Snail),
                progress: 0.44,
                inward: true,
                random: [0.1, 0.2, 0.3, 0.4, 0.9],
            }
        );
        assert_eq!(double.sprites, 1);
        let zooms = double
            .halves
            .each_ref()
            .map(|half| Preset::parse(half).unwrap().value(&["zoom"], 0.0));
        assert_eq!(zooms, [1.5, 0.5]);
    }

    #[test]
    fn a_missing_header_gives_the_defaults_and_an_unknown_pattern_is_none() {
        let text = "blending_pattern=cross2\nblending_progress=7\nrandom_9=0.1\n\
            [PRESET1_BEGIN]\nzoom=1\n[PRESET1_END]\n[PRESET2_BEGIN]\nzoom=2\n[PRESET2_END]\n";
        assert_eq!(
            double(text).mix,
            Mix {
                progress: 1.0,
                ..Mix::default()
            }
        );
        let bare = "[PRESET1_BEGIN]\nzoom=1\n[PRESET1_END]\n[PRESET2_BEGIN]\nzoom=2\n[PRESET2_END]";
        assert_eq!(double(bare).mix, Mix::default());
    }

    #[test]
    fn carriage_returns_a_byte_order_mark_and_marker_case_are_accepted() {
        let text = format!("\u{feff}{}", DOUBLE.replace('\n', "\r\n"))
            .replace("[PRESET2_BEGIN]", "[preset2_begin]");
        let double = double(&text);
        assert_eq!(double.mix.pattern, Some(BlendPattern::Snail));
        assert_eq!(
            Preset::parse(&double.halves[1])
                .unwrap()
                .value(&["zoom"], 0.0),
            0.5
        );
    }

    #[test]
    fn a_missing_or_misplaced_marker_is_a_broken_double() {
        for broken in [
            DOUBLE.replace("[PRESET2_END]\n", ""),
            DOUBLE.replace("[PRESET1_END]\n", ""),
            DOUBLE.replace("[PRESET2_BEGIN]\n", ""),
            "[PRESET1_BEGIN]\n[PRESET2_BEGIN]\n[PRESET1_END]\n[PRESET2_END]\n".to_string(),
        ] {
            assert_eq!(
                split(&broken),
                Some(Err(ParseError::BrokenDouble)),
                "{broken}"
            );
        }
    }

    #[test]
    fn a_double_larger_than_the_limit_is_too_large() {
        let text = format!("{DOUBLE}{}", " ".repeat(MAX_PRESET_BYTES));
        assert_eq!(split(&text), Some(Err(ParseError::TooLarge)));
    }

    #[test]
    fn a_sprite_block_inside_a_preset_is_cut_out_and_the_keys_after_it_stay() {
        for open in ["[SPRITE1_BEGIN]", "[SPRITE1]", "[sprite12_begin]"] {
            let text = format!(
                "[PRESET1_BEGIN]\n[preset00]\nzoom=1.5\n{open}\nSpriteX=3\ncode_1=a=1.0;\n\
                 [SPRITE1_END]\nFFTAttack=0.25\n[PRESET1_END]\n\
                 [PRESET2_BEGIN]\n[preset00]\nzoom=2\n[PRESET2_END]\n"
            );
            let double = double(&text);
            assert_eq!(double.sprites, 1, "{open}");
            let first = Preset::parse(&double.halves[0]).unwrap();
            assert_eq!(first.value(&["fftattack"], 0.0), 0.25, "{open}");
            assert_eq!(first.value(&["spritex"], 0.0), 0.0, "{open}");
            assert!(matches!(double.halves[1], Cow::Borrowed(_)));
        }
    }

    #[test]
    fn section_names_that_only_look_like_markers_are_not_markers() {
        for line in [
            "[preset00]",
            "[SPRITE]",
            "[SPRITES_BEGIN]",
            "[SPRITE1_BEGIN",
            "SPRITE1_END]",
        ] {
            assert_eq!(marker(line), None, "{line}");
        }
        assert_eq!(marker(" [Sprite7_End]\r\n"), Some(Marker::SpriteEnd));
    }

    /// Checks the splitter against the 147 double presets of MilkDrop 3, which are not in
    /// the repository. `TIDEWARP_MILK3_DATA` names a folder with `presets/milk2/*.milk2`
    /// and `split/<stem>.p1.milk` and `.p2.milk`, each half as its own file.
    #[test]
    #[ignore = "needs the MilkDrop 3 preset files: set TIDEWARP_MILK3_DATA"]
    fn the_milkdrop_3_double_presets_split_as_counted() {
        let root = std::env::var_os("TIDEWARP_MILK3_DATA").expect("set TIDEWARP_MILK3_DATA");
        let root = std::path::PathBuf::from(root);
        let read = |path: &std::path::Path| {
            String::from_utf8_lossy(&std::fs::read(path).unwrap()).replace('\r', "")
        };
        let mut files: Vec<_> = std::fs::read_dir(root.join("presets/milk2"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "milk2"))
            .collect();
        files.sort();
        assert_eq!(files.len(), 147);

        let mut counts = std::collections::BTreeMap::new();
        let (mut inward, mut with_sprites, mut sprites) = (0, 0, 0);
        for path in &files {
            let text = read(path);
            let double = double(&text);
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let pattern = double
                .mix
                .pattern
                .unwrap_or_else(|| panic!("{name}: no pattern"));
            *counts.entry(pattern.name()).or_insert(0) += 1;
            assert!((0.14..=0.81).contains(&double.mix.progress), "{name}");
            assert!(
                double.mix.random.iter().all(|r| (0.0..=1.0).contains(r)),
                "{name}"
            );
            assert_ne!(double.mix.random, [0.5; 5], "{name}");
            inward += usize::from(double.mix.inward);
            with_sprites += usize::from(double.sprites > 0);
            sprites += double.sprites;
            for (n, half) in double.halves.iter().enumerate() {
                let alone = read(&root.join(format!("split/{name}.p{}.milk", n + 1)));
                assert_eq!(
                    half.trim(),
                    without_sprites(&alone).trim(),
                    "{name} half {}",
                    n + 1
                );
                assert!(Preset::parse(half).is_ok(), "{name} half {}", n + 1);
            }
        }
        let expected = [
            ("arrow", 1),
            ("cercle", 50),
            ("corner", 1),
            ("curtain", 6),
            ("donuts", 1),
            ("horizontal", 4),
            ("linesvertical", 2),
            ("patches", 1),
            ("plasma", 13),
            ("plasma2", 7),
            ("plasma3", 5),
            ("side", 20),
            ("snail", 8),
            ("snail2", 4),
            ("snail3", 1),
            ("square", 1),
            ("stars", 2),
            ("triangle", 12),
            ("vertical", 3),
            ("zoom", 5),
        ];
        assert_eq!(counts.into_iter().collect::<Vec<_>>(), expected);
        assert_eq!((inward, with_sprites, sprites), (69, 24, 25));

        let manda = files
            .iter()
            .find(|path| path.to_string_lossy().contains("Manda3"))
            .expect("the file with a sprite block inside its first preset");
        let text = read(manda);
        let first = Preset::parse(&double(&text).halves[0]).unwrap();
        assert!(first.values.contains_key("fftattack"));
    }
}
