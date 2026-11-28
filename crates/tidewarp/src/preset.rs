//! Parser for the `.milk` preset file format.

use std::collections::HashMap;
use std::fmt;

/// Number of custom waves and custom shapes a preset can define.
pub(crate) const CUSTOM_SLOTS: usize = 4;

/// Presets larger than this are rejected before parsing.
pub(crate) const MAX_PRESET_BYTES: usize = 4 * 1024 * 1024;

/// A parsed preset: numeric settings, equation code and shader text.
#[derive(Debug, Clone, Default)]
pub(crate) struct Preset {
    /// Numeric settings keyed by lowercase name, for example `fdecay` or `zoom`.
    pub(crate) values: HashMap<String, f64>,
    pub(crate) init: String,
    pub(crate) per_frame: String,
    pub(crate) per_vertex: String,
    pub(crate) waves: [CustomWave; CUSTOM_SLOTS],
    pub(crate) shapes: [CustomShape; CUSTOM_SLOTS],
    pub(crate) warp_shader: String,
    pub(crate) comp_shader: String,
}

/// One custom wave: its `wavecode_N_*` settings and its code.
#[derive(Debug, Clone, Default)]
pub(crate) struct CustomWave {
    pub(crate) values: HashMap<String, f64>,
    pub(crate) init: String,
    pub(crate) per_frame: String,
    pub(crate) per_point: String,
}

/// One custom shape: its `shapecode_N_*` settings and its code.
#[derive(Debug, Clone, Default)]
pub(crate) struct CustomShape {
    pub(crate) values: HashMap<String, f64>,
    pub(crate) init: String,
    pub(crate) per_frame: String,
}

/// Why a preset could not be parsed. Later versions may add reasons, so a `match` needs a
/// wildcard arm:
///
/// ```compile_fail,E0004
/// fn reason(e: tidewarp::ParseError) -> &'static str {
///     match e {
///         tidewarp::ParseError::TooLarge => "too large",
///         tidewarp::ParseError::Empty => "empty",
///     }
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParseError {
    /// The text is larger than the parser accepts.
    TooLarge,
    /// The text contains no setting and no code.
    Empty,
    /// A `.milk2` double preset lacks a `[PRESETn_BEGIN]` or `[PRESETn_END]` line, or has
    /// them out of order.
    BrokenDouble,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::TooLarge => write!(f, "preset is larger than {MAX_PRESET_BYTES} bytes"),
            ParseError::Empty => write!(f, "preset contains no settings and no code"),
            ParseError::BrokenDouble => write!(
                f,
                "double preset lacks a [PRESETn_BEGIN] or [PRESETn_END] line, or has them out of order"
            ),
        }
    }
}

impl std::error::Error for ParseError {}

/// Which block a numbered code line belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Block {
    Init,
    PerFrame,
    PerVertex,
    WaveInit(usize),
    WavePerFrame(usize),
    WavePerPoint(usize),
    ShapeInit(usize),
    ShapePerFrame(usize),
    WarpShader,
    CompShader,
}

/// How the numbered lines of an equation block become one text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Join {
    /// One line per numbered key.
    Lines,
    /// The lines run together, without their `//` and `\\` comments. Some presets split a
    /// name or a number over two keys (`mid/11` then `99;`) and only load this way.
    Direct,
}

impl Preset {
    /// Parses preset text. Unknown keys and malformed lines are ignored.
    pub(crate) fn parse(text: &str) -> Result<Preset, ParseError> {
        Preset::parse_with(text, Join::Lines)
    }

    /// Parses preset text, joining equation lines as `join` says. Shader lines always
    /// keep their line breaks.
    pub(crate) fn parse_with(text: &str, join: Join) -> Result<Preset, ParseError> {
        if text.len() > MAX_PRESET_BYTES {
            return Err(ParseError::TooLarge);
        }
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);

        let mut preset = Preset::default();
        let mut lines: HashMap<Block, Vec<(u32, String)>> = HashMap::new();
        let mut seen_section = false;
        let mut found_anything = false;

        for raw in text.lines() {
            let line = raw.trim_end_matches('\r');
            if line.trim_start().starts_with('[') {
                if seen_section {
                    break;
                }
                seen_section = true;
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            if key.is_empty() {
                continue;
            }
            found_anything = true;

            if let Some((block, index)) = code_block(&key) {
                let value = match block {
                    Block::WarpShader | Block::CompShader => {
                        value.strip_prefix('`').unwrap_or(value)
                    }
                    _ => value,
                };
                lines
                    .entry(block)
                    .or_default()
                    .push((index, value.to_string()));
                continue;
            }
            let Ok(number) = value.trim().parse::<f64>() else {
                continue;
            };
            if !number.is_finite() {
                continue;
            }
            if let Some((slot, name)) = slot_key(&key, "wavecode_") {
                preset.waves[slot].values.insert(name.to_string(), number);
            } else if let Some((slot, name)) = slot_key(&key, "shapecode_") {
                preset.shapes[slot].values.insert(name.to_string(), number);
            } else {
                preset.values.insert(key, number);
            }
        }

        if !found_anything {
            return Err(ParseError::Empty);
        }

        for (block, mut numbered) in lines {
            // A stable sort keeps the file order for duplicate numbers; the last one wins.
            numbered.sort_by_key(|(index, _)| *index);
            numbered.dedup_by(|later, earlier| {
                if later.0 == earlier.0 {
                    std::mem::swap(later, earlier);
                    true
                } else {
                    false
                }
            });
            let direct =
                join == Join::Direct && !matches!(block, Block::WarpShader | Block::CompShader);
            let joined = numbered
                .into_iter()
                .map(
                    |(_, text)| match ["//", "\\\\"].iter().filter_map(|c| text.find(c)).min() {
                        Some(at) if direct => text[..at].to_string(),
                        _ => text,
                    },
                )
                .collect::<Vec<_>>()
                .join(if direct { "" } else { "\n" });
            *preset.block_text(block) = joined;
        }
        Ok(preset)
    }

    /// Reads a numeric setting by any of its names, with a default.
    pub(crate) fn value(&self, names: &[&str], default: f64) -> f64 {
        names
            .iter()
            .find_map(|name| self.values.get(*name).copied())
            .unwrap_or(default)
    }

    /// The code blocks that run, with the names that compile errors give them.
    pub(crate) fn code_mut(&mut self) -> Vec<(String, &mut String)> {
        let mut blocks = vec![
            ("per_frame_init".to_string(), &mut self.init),
            ("per_frame".to_string(), &mut self.per_frame),
            ("per_pixel".to_string(), &mut self.per_vertex),
        ];
        for (i, wave) in self.waves.iter_mut().enumerate() {
            if wave.value("enabled", 0.0) != 0.0 {
                blocks.push((format!("wave_{i}_init"), &mut wave.init));
                blocks.push((format!("wave_{i}_per_frame"), &mut wave.per_frame));
                blocks.push((format!("wave_{i}_per_point"), &mut wave.per_point));
            }
        }
        for (i, shape) in self.shapes.iter_mut().enumerate() {
            if shape.value("enabled", 0.0) != 0.0 {
                blocks.push((format!("shape_{i}_init"), &mut shape.init));
                blocks.push((format!("shape_{i}_per_frame"), &mut shape.per_frame));
            }
        }
        blocks
    }

    fn block_text(&mut self, block: Block) -> &mut String {
        match block {
            Block::Init => &mut self.init,
            Block::PerFrame => &mut self.per_frame,
            Block::PerVertex => &mut self.per_vertex,
            Block::WaveInit(i) => &mut self.waves[i].init,
            Block::WavePerFrame(i) => &mut self.waves[i].per_frame,
            Block::WavePerPoint(i) => &mut self.waves[i].per_point,
            Block::ShapeInit(i) => &mut self.shapes[i].init,
            Block::ShapePerFrame(i) => &mut self.shapes[i].per_frame,
            Block::WarpShader => &mut self.warp_shader,
            Block::CompShader => &mut self.comp_shader,
        }
    }
}

impl CustomWave {
    /// Reads a `wavecode_N_*` setting by its lowercase suffix, with a default.
    pub(crate) fn value(&self, name: &str, default: f64) -> f64 {
        self.values.get(name).copied().unwrap_or(default)
    }
}

impl CustomShape {
    /// Reads a `shapecode_N_*` setting by its lowercase suffix, with a default.
    pub(crate) fn value(&self, name: &str, default: f64) -> f64 {
        self.values.get(name).copied().unwrap_or(default)
    }
}

/// Recognizes a numbered code line key and returns its block and line number.
fn code_block(key: &str) -> Option<(Block, u32)> {
    let simple = [
        ("per_frame_init_", Block::Init),
        ("per_frame_", Block::PerFrame),
        ("per_pixel_", Block::PerVertex),
        ("warp_", Block::WarpShader),
        ("comp_", Block::CompShader),
    ];
    for (prefix, block) in simple {
        if let Some(rest) = key.strip_prefix(prefix) {
            return rest.parse().ok().map(|n| (block, n));
        }
    }
    for (prefix, kinds) in [
        ("wave_", ["init", "per_frame", "per_point"]),
        ("shape_", ["init", "per_frame", ""]),
    ] {
        let Some(rest) = key.strip_prefix(prefix) else {
            continue;
        };
        let (slot, rest) = rest.split_once('_')?;
        let slot: usize = slot.parse().ok().filter(|s| *s < CUSTOM_SLOTS)?;
        for (kind_index, kind) in kinds.iter().enumerate() {
            if kind.is_empty() {
                continue;
            }
            let Some(number) = rest.strip_prefix(kind) else {
                continue;
            };
            let Ok(number) = number.parse() else {
                continue;
            };
            let block = match (prefix, kind_index) {
                ("wave_", 0) => Block::WaveInit(slot),
                ("wave_", 1) => Block::WavePerFrame(slot),
                ("wave_", _) => Block::WavePerPoint(slot),
                (_, 0) => Block::ShapeInit(slot),
                _ => Block::ShapePerFrame(slot),
            };
            return Some((block, number));
        }
        return None;
    }
    None
}

/// Splits `wavecode_2_samples` into slot 2 and `samples`.
fn slot_key<'a>(key: &'a str, prefix: &str) -> Option<(usize, &'a str)> {
    let rest = key.strip_prefix(prefix)?;
    let (slot, name) = rest.split_once('_')?;
    let slot: usize = slot.parse().ok().filter(|s| *s < CUSTOM_SLOTS)?;
    Some((slot, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "[preset00]\r\n\
fDecay=0.960000\r\n\
zoom=1.010000\r\n\
per_frame_init_1=q1 = 2;\r\n\
per_frame_2=rot = rot + 0.1;\r\n\
per_frame_1=zoom = zoom + 0.01*bass;\r\n\
per_pixel_1=zoom = zoom + rad*0.1;\r\n\
wavecode_0_enabled=1\r\n\
wavecode_0_samples=512\r\n\
wave_0_per_point1=x = sample;\r\n\
wave_0_per_frame1=r = 1;\r\n\
shapecode_3_sides=5\r\n\
shape_3_per_frame1=ang = time;\r\n\
shape_3_init1=t1 = 1;\r\n\
warp_1=`shader_body\r\n\
warp_2=`{ ret = 0; }\r\n";

    #[test]
    fn parses_settings_code_and_shaders() {
        let preset = Preset::parse(SAMPLE).unwrap();
        assert_eq!(preset.values["fdecay"], 0.96);
        assert_eq!(preset.values["zoom"], 1.01);
        assert_eq!(preset.init, "q1 = 2;");
        assert_eq!(
            preset.per_frame,
            "zoom = zoom + 0.01*bass;\nrot = rot + 0.1;"
        );
        assert_eq!(preset.per_vertex, "zoom = zoom + rad*0.1;");
        assert_eq!(preset.waves[0].value("samples", 0.0), 512.0);
        assert_eq!(preset.waves[0].per_point, "x = sample;");
        assert_eq!(preset.waves[0].per_frame, "r = 1;");
        assert_eq!(preset.shapes[3].value("sides", 0.0), 5.0);
        assert_eq!(preset.shapes[3].per_frame, "ang = time;");
        assert_eq!(preset.shapes[3].init, "t1 = 1;");
        assert_eq!(preset.warp_shader, "shader_body\n{ ret = 0; }");
        assert!(preset.comp_shader.is_empty());
    }

    #[test]
    fn code_lines_join_in_numeric_order() {
        let text = "per_frame_10=c;\nper_frame_2=b;\nper_frame_1=a;\n";
        assert_eq!(Preset::parse(text).unwrap().per_frame, "a;\nb;\nc;");
    }

    #[test]
    fn a_direct_join_runs_code_lines_together_without_comments() {
        let text = "per_frame_1=x=mid/11\nper_frame_2=99; // note\nper_frame_3=\\\\z=2;\n\
            per_frame_4=y=1; \\\\ w\nwarp_1=`a // keep\nwarp_2=`b\n";
        let preset = Preset::parse_with(text, Join::Direct).unwrap();
        assert_eq!(preset.per_frame, "x=mid/1199; y=1; ");
        assert_eq!(preset.warp_shader, "a // keep\nb");
    }

    #[test]
    fn duplicate_line_numbers_keep_the_last_line() {
        let text = "per_frame_1=a;\nper_frame_1=b;\nper_frame_2=c;\n";
        assert_eq!(Preset::parse(text).unwrap().per_frame, "b;\nc;");
    }

    #[test]
    fn keys_are_case_insensitive() {
        let preset = Preset::parse("FDECAY=0.5\nPer_Frame_1=x=1;\n").unwrap();
        assert_eq!(preset.values["fdecay"], 0.5);
        assert_eq!(preset.per_frame, "x=1;");
    }

    #[test]
    fn code_values_keep_equals_signs() {
        let preset = Preset::parse("per_frame_1=a = b == c;\n").unwrap();
        assert_eq!(preset.per_frame, "a = b == c;");
    }

    #[test]
    fn malformed_and_unknown_lines_are_ignored() {
        let text = "garbage line\nzoom=abc\nwavecode_9_samples=5\nshape_7_per_frame1=x=1;\n\
                    per_frame_x=y;\nrot=nan\ndecay=0.9\n";
        let preset = Preset::parse(text).unwrap();
        assert!(!preset.values.contains_key("zoom"));
        assert!(!preset.values.contains_key("rot"));
        assert_eq!(preset.values["decay"], 0.9);
        assert!(preset.per_frame.is_empty());
        assert!(preset.shapes.iter().all(|s| s.per_frame.is_empty()));
    }

    #[test]
    fn a_second_section_ends_the_preset() {
        let text = "[preset00]\nzoom=1.1\n[preset01]\nzoom=2.0\n";
        assert_eq!(Preset::parse(text).unwrap().values["zoom"], 1.1);
    }

    #[test]
    fn byte_order_mark_is_skipped() {
        let preset = Preset::parse("\u{feff}zoom=1.5\n").unwrap();
        assert_eq!(preset.values["zoom"], 1.5);
    }

    #[test]
    fn empty_text_is_an_error() {
        assert_eq!(Preset::parse("").unwrap_err(), ParseError::Empty);
        assert_eq!(
            Preset::parse("[preset00]\n\nno equals\n").unwrap_err(),
            ParseError::Empty
        );
    }

    #[test]
    fn oversized_text_is_an_error() {
        let text = "a".repeat(MAX_PRESET_BYTES + 1);
        assert_eq!(Preset::parse(&text).unwrap_err(), ParseError::TooLarge);
    }

    #[test]
    fn value_falls_back_through_aliases_to_the_default() {
        let preset = Preset::parse("fdecay=0.9\n").unwrap();
        assert_eq!(preset.value(&["decay", "fdecay"], 1.0), 0.9);
        assert_eq!(preset.value(&["gamma", "fgammaadj"], 2.0), 2.0);
    }
}
