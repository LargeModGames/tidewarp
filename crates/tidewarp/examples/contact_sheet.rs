//! Renders `.milk` and `.milk2` presets from a folder on the GPU and writes one PNG with a grid of them.
//!
//! Usage: contact_sheet <preset folder> <out.png> [--count N] [--cols N] [--cell WxH]
//!     [--seconds S] [--skip N] [--cells DIR] [--list FILE] [--wav FILE]
//!     [--comfort off|photosensitive] [--music FILE] [--times T1,T2,...] [--stats FILE]
//!     [--textures DIR]
//!
//! The presets are spread evenly over the sorted folder, so a run shows a sample of
//! the whole collection. A legend with the name of each cell goes to stdout. An `out.png`
//! of `-` writes no grid, for a run that only wants the cells.
//! `--cells` also writes each cell as `NN.png`, `--list` writes the chosen preset
//! paths one per line, and `--wav` writes the test music, so another player can
//! render the same presets with the same sound for a side-by-side comparison.
//! `--music` plays a 16-bit PCM WAV file instead of the test music. `--times` gives
//! each preset one row with a frame at each of the times in seconds (cells are then
//! written as `NN_JJ.png`). `--stats` prints, for each preset, how much the image
//! moves and how strongly its brightness and motion follow the bass, and writes
//! the levels of every step to a CSV file. `--textures` (feature `textures`) loads the
//! disk textures the presets sample from the JPEG, PNG and TGA files under a folder,
//! by file name, and lists the ones it does not find; give it once per folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tidewarp::{ComfortMode, Config, Engine, PresetId, STEP_SECONDS, Transition};

const TEXTURE_EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "jfif", "png", "tga"];

const GAP: usize = 4;

struct Args {
    folder: PathBuf,
    out: Option<PathBuf>,
    count: usize,
    cols: usize,
    cell: (usize, usize),
    seconds: f64,
    skip: usize,
    cells: Option<PathBuf>,
    list: Option<PathBuf>,
    wav: Option<PathBuf>,
    comfort: ComfortMode,
    music: Option<PathBuf>,
    times: Vec<f64>,
    stats: Option<PathBuf>,
    textures: Vec<PathBuf>,
}

fn parse_args() -> Option<Args> {
    let mut it = std::env::args().skip(1);
    let mut args = Args {
        folder: it.next()?.into(),
        out: Some(it.next()?).filter(|out| out != "-").map(PathBuf::from),
        count: 24,
        cols: 6,
        cell: (320, 180),
        // Just after a beat, so the frame shows the presets reacting.
        seconds: 6.1,
        skip: 0,
        cells: None,
        list: None,
        wav: None,
        // A side-by-side check needs the presets as written, without motion or flash limits.
        comfort: ComfortMode::Off,
        music: None,
        times: Vec::new(),
        stats: None,
        textures: Vec::new(),
    };
    while let Some(flag) = it.next() {
        let value = it.next()?;
        match flag.as_str() {
            "--count" => args.count = value.parse().ok()?,
            "--cols" => args.cols = value.parse().ok()?,
            "--seconds" => args.seconds = value.parse().ok()?,
            "--skip" => args.skip = value.parse().ok()?,
            "--cells" => args.cells = Some(value.into()),
            "--list" => args.list = Some(value.into()),
            "--wav" => args.wav = Some(value.into()),
            "--music" => args.music = Some(value.into()),
            "--stats" => args.stats = Some(value.into()),
            "--textures" => args.textures.push(value.into()),
            "--times" => {
                args.times = value
                    .split(',')
                    .map(|t| t.trim().parse().ok().filter(|t: &f64| *t >= 0.0))
                    .collect::<Option<_>>()?;
            }
            "--comfort" => {
                args.comfort = match value.as_str() {
                    "off" => ComfortMode::Off,
                    "photosensitive" => ComfortMode::Photosensitive,
                    _ => return None,
                }
            }
            "--cell" => {
                let (w, h) = value.split_once('x')?;
                args.cell = (w.parse().ok()?, h.parse().ok()?);
            }
            _ => return None,
        }
    }
    (args.count > 0 && args.cols > 0 && args.cell.0 > 0 && args.cell.1 > 0).then_some(args)
}

fn collect(dir: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, extensions, out);
        } else if path
            .extension()
            .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
        {
            out.push(path);
        }
    }
}

/// The texture files under `dirs` by lowercase file stem; on a clash the first folder wins,
/// then the first path in sorted order.
fn texture_files(dirs: &[PathBuf]) -> BTreeMap<String, PathBuf> {
    let mut files = BTreeMap::new();
    for dir in dirs {
        let mut paths = Vec::new();
        collect(dir, &TEXTURE_EXTENSIONS, &mut paths);
        paths.sort();
        for path in paths {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                files.entry(stem.to_ascii_lowercase()).or_insert(path);
            }
        }
    }
    files
}

/// Decodes and adds the textures preset `id` needs; returns the added names and the missing ones.
#[cfg(feature = "textures")]
fn add_textures(
    engine: &mut Engine,
    id: PresetId,
    files: &BTreeMap<String, PathBuf>,
) -> (Vec<String>, Vec<String>) {
    let (mut added, mut missing) = (Vec::new(), Vec::new());
    for name in engine.textures_needed(id) {
        let Some(path) = files.get(&name) else {
            missing.push(name);
            continue;
        };
        let result = std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| tidewarp::TextureImage::decode(&bytes).map_err(|e| e.to_string()))
            .and_then(|image| engine.add_texture(&name, image).map_err(|e| e.to_string()));
        match result {
            Ok(()) => added.push(name),
            Err(e) => {
                eprintln!("cannot use {}: {e}", path.display());
                missing.push(name);
            }
        }
    }
    (added, missing)
}

#[cfg(not(feature = "textures"))]
fn add_textures(
    _: &mut Engine,
    _: PresetId,
    _: &BTreeMap<String, PathBuf>,
) -> (Vec<String>, Vec<String>) {
    (Vec::new(), Vec::new())
}

/// Stereo samples for one step: a kick on each beat at 120 bpm over a steady bass line
/// and chord, and a hi-hat. The bed keeps the levels near their average between beats.
fn music(step: usize, rate: u32) -> Vec<f32> {
    let frames = (f64::from(rate) * STEP_SECONDS) as usize;
    let start = step * frames;
    let mut noise = (step as u32).wrapping_mul(2_654_435_761) | 1;
    (0..frames)
        .flat_map(|i| {
            let t = (start + i) as f32 / rate as f32;
            let beat = (t * 2.0).fract();
            let kick = (beat * -18.0).exp() * (t * 55.0 * std::f32::consts::TAU).sin();
            let bass = 0.25 * (t * 110.0 * std::f32::consts::TAU).sin();
            let chord = 0.08
                * [440.0, 554.4, 659.3]
                    .iter()
                    .map(|f| (t * f * std::f32::consts::TAU).sin())
                    .sum::<f32>();
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let hat = ((noise as f32 / u32::MAX as f32) - 0.5)
                * 0.3
                * ((beat * 4.0).fract() * -30.0).exp();
            let s = (kick * 0.8 + bass + chord + hat).clamp(-1.0, 1.0);
            [s, s]
        })
        .collect()
}

fn main() {
    let Some(args) = parse_args() else {
        eprintln!(
            "usage: contact_sheet <preset folder> <out.png> [--count N] [--cols N] [--cell WxH] [--seconds S] [--skip N] [--cells DIR] [--list FILE] [--wav FILE] [--comfort off|photosensitive] [--music FILE] [--times T1,T2,...] [--stats FILE] [--textures DIR]"
        );
        std::process::exit(2);
    };
    if !args.textures.is_empty() && !cfg!(feature = "textures") {
        eprintln!("--textures needs the textures feature: --features gpu,textures");
        std::process::exit(2);
    }
    let texture_files = texture_files(&args.textures);
    let mut presets = Vec::new();
    collect(&args.folder, &["milk", "milk2"], &mut presets);
    presets.sort();
    let presets: Vec<PathBuf> = presets.into_iter().skip(args.skip).collect();
    if presets.is_empty() {
        eprintln!("no .milk or .milk2 files under {}", args.folder.display());
        std::process::exit(1);
    }
    let count = args.count.min(presets.len());
    let picks: Vec<&PathBuf> = (0..count)
        .map(|k| &presets[k * presets.len() / count])
        .collect();
    let music_file = args.music.as_ref().map(|path| {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| read_wav(&bytes))
            .unwrap_or_else(|| {
                eprintln!("cannot read {} as a 16-bit PCM WAV file", path.display());
                std::process::exit(1);
            })
    });
    let to_step = |seconds: f64| (seconds / STEP_SECONDS).round().max(1.0) as usize;
    let snapshots: Vec<usize> = if args.times.is_empty() {
        vec![to_step(args.seconds)]
    } else {
        args.times.iter().map(|&t| to_step(t)).collect()
    };
    let steps = snapshots.iter().copied().max().unwrap_or(1);
    let cols = if args.times.is_empty() {
        args.cols
    } else {
        snapshots.len()
    };
    let written = (|| -> std::io::Result<()> {
        if let Some(list) = &args.list {
            let lines: Vec<String> = picks.iter().map(|p| p.display().to_string()).collect();
            std::fs::write(list, lines.join("\n") + "\n")?;
        }
        if let Some(wav_path) = &args.wav {
            // Two seconds more than a run, so a player that starts late still has sound.
            let samples: Vec<f32> = (0..steps + 60).flat_map(|s| music(s, 44_100)).collect();
            std::fs::write(wav_path, wav(&samples, 44_100))?;
        }
        if let Some(dir) = &args.cells {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    })();
    if let Err(e) = written {
        eprintln!("cannot write the extra outputs: {e}");
        std::process::exit(1);
    }

    let (cw, ch) = args.cell;
    let mut engine = match Engine::with_gpu(Config {
        width: cw as u32,
        height: ch as u32,
        comfort: args.comfort,
        ..Config::default()
    }) {
        Ok(engine) => engine,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    println!("GPU: {}", engine.gpu_name().unwrap_or("?"));
    if !args.textures.is_empty() {
        println!("{} texture files", texture_files.len());
        engine.set_texture_names(texture_files.keys().cloned());
    }

    let per_preset = snapshots.len();
    let rows = (count * per_preset).div_ceil(cols);
    let (sheet_w, sheet_h) = (cols * cw + (cols + 1) * GAP, rows * ch + (rows + 1) * GAP);
    let mut sheet = vec![24u8; args.out.as_ref().map_or(0, |_| sheet_w * sheet_h * 3)];
    let mut rgba = vec![0u8; cw * ch * 4];
    let mut place = |rgba: &[u8], cell: usize| {
        let (row, col) = (cell / cols, cell % cols);
        let (x0, y0) = (GAP + col * (cw + GAP), GAP + row * (ch + GAP));
        if !sheet.is_empty() {
            for y in 0..ch {
                for x in 0..cw {
                    let s = (y * cw + x) * 4;
                    let d = ((y0 + y) * sheet_w + x0 + x) * 3;
                    sheet[d..d + 3].copy_from_slice(&rgba[s..s + 3]);
                }
            }
        }
        if let Some(dir) = &args.cells {
            let rgb: Vec<u8> = rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            let name = if args.times.is_empty() {
                format!("{cell:02}.png")
            } else {
                format!("{:02}_{:02}.png", cell / per_preset, cell % per_preset)
            };
            let path = dir.join(name);
            if let Err(e) = std::fs::write(&path, png(cw, ch, &rgb)) {
                eprintln!("cannot write {}: {e}", path.display());
            }
        }
    };
    let mut csv = String::from("preset,time,bass,mid,luma,motion\n");
    let started = std::time::Instant::now();
    for (k, path) in picks.iter().enumerate() {
        let name = path
            .strip_prefix(&args.folder)
            .unwrap_or(path)
            .display()
            .to_string();
        let text = String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned();
        let mut stats = Stats::default();
        let mut missing = Vec::new();
        let result = engine.load_preset(&text).and_then(|id| {
            let added;
            (added, missing) = add_textures(&mut engine, id, &texture_files);
            let switched = engine.switch_to(id, Transition::Cut);
            for name in &added {
                engine.remove_texture(name);
            }
            switched?;
            for step in 0..steps {
                let (samples, channels, rate) = match &music_file {
                    Some(m) => (m.step(step), m.channels, m.rate),
                    None => (music(step, 44_100), 2, 44_100),
                };
                engine.push_pcm(&samples, channels, rate);
                engine.render_into(step as f64 * STEP_SECONDS, &mut rgba, cw * 4)?;
                if args.stats.is_some() {
                    stats.add(step as f64 * STEP_SECONDS, &samples, channels, rate, &rgba);
                }
                for (j, _) in snapshots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| **s == step + 1)
                {
                    place(&rgba, k * per_preset + j);
                }
            }
            engine.unload_preset(id)
        });
        let first = k * per_preset;
        let (row, col) = (first / cols, first % cols);
        match &result {
            Ok(()) => {
                println!("{k:3} r{} c{}  {name}", row + 1, col + 1);
                if !args.textures.is_empty() && !missing.is_empty() {
                    println!("      missing textures: {}", missing.join(", "));
                }
                if args.stats.is_some() {
                    println!("      {}", stats.summary());
                    for [time, bass, mid, luma, motion] in &stats.rows {
                        csv.push_str(&format!(
                            "\"{}\",{time:.4},{bass:.5},{mid:.5},{luma:.2},{motion:.3}\n",
                            name.replace('"', "\"\"")
                        ));
                    }
                }
            }
            Err(e) => {
                println!("{k:3} r{} c{}  {name}  FAILED: {e}", row + 1, col + 1);
                rgba.chunks_mut(4)
                    .for_each(|p| p.copy_from_slice(&[90, 0, 0, 255]));
                for j in 0..per_preset {
                    place(&rgba, first + j);
                }
            }
        }
    }
    println!(
        "{count} presets, {steps} steps each, {:.1}s",
        started.elapsed().as_secs_f64()
    );
    if let Some(out) = &args.out {
        if let Err(e) = std::fs::write(out, png(sheet_w, sheet_h, &sheet)) {
            eprintln!("cannot write {}: {e}", out.display());
            std::process::exit(1);
        }
        println!("wrote {}", out.display());
    }
    if let Some(path) = &args.stats
        && let Err(e) = std::fs::write(path, csv)
    {
        eprintln!("cannot write {}: {e}", path.display());
        std::process::exit(1);
    }
}

/// The bass level, brightness and motion of each step of one preset, for `--stats`.
#[derive(Default)]
struct Stats {
    low: f32,
    mid_low: f32,
    mid_high: f32,
    previous: Vec<u8>,
    /// Time in seconds, bass RMS, mid RMS (300 Hz to 3 kHz), mean luma (0-255), mean color
    /// change per step (0-255).
    rows: Vec<[f64; 5]>,
}

impl Stats {
    fn add(&mut self, time: f64, samples: &[f32], channels: u8, rate: u32, rgba: &[u8]) {
        let pole = |hz: f32| 1.0 - (-std::f32::consts::TAU * hz / rate as f32).exp();
        let (a, a_low, a_high) = (pole(150.0), pole(300.0), pole(3000.0));
        let frames = samples.chunks(usize::from(channels));
        let count = frames.len().max(1) as f32;
        let (mut energy, mut energy_mid) = (0.0, 0.0);
        for frame in frames {
            let x = frame.iter().sum::<f32>() / f32::from(channels);
            self.low += a * (x - self.low);
            energy += self.low * self.low;
            self.mid_low += a_low * (x - self.mid_low);
            self.mid_high += a_high * (x - self.mid_high);
            let band = self.mid_high - self.mid_low;
            energy_mid += band * band;
        }
        let pixels = rgba.as_chunks::<4>().0;
        let n = pixels.len().max(1) as f64;
        let luma = pixels
            .iter()
            .map(|p| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]))
            .sum::<f64>()
            / n;
        let motion = if self.previous.len() == rgba.len() {
            pixels
                .iter()
                .zip(self.previous.as_chunks::<4>().0)
                .map(|(p, q)| (0..3).map(|c| f64::from(p[c].abs_diff(q[c]))).sum::<f64>())
                .sum::<f64>()
                / (n * 3.0)
        } else {
            0.0
        };
        self.previous.clear();
        self.previous.extend_from_slice(rgba);
        self.rows.push([
            time,
            f64::from((energy / count).sqrt()),
            f64::from((energy_mid / count).sqrt()),
            luma,
            motion,
        ]);
    }

    /// The summary after the first second: mean motion, mean and spread of the
    /// brightness, and the best correlation of brightness and of motion with the bass,
    /// and of motion with the mid band,
    /// for a delay of 0 to 10 steps.
    fn summary(&self) -> String {
        let rows = &self.rows[self.rows.len().min(60)..];
        let column = |i: usize| rows.iter().map(|r| r[i]).collect::<Vec<f64>>();
        let (bass, mid, luma, motion) = (column(1), column(2), column(3), column(4));
        let (r_mid, lag_mid) = best_lag(&mid, &motion);
        let (r_luma, lag_luma) = best_lag(&bass, &luma);
        let (r_motion, lag_motion) = best_lag(&bass, &motion);
        format!(
            "motion {:.2} (sd {:.2})  luma {:.1} (sd {:.1})  r(bass,luma) {r_luma:+.2} at {lag_luma}  r(bass,motion) {r_motion:+.2} at {lag_motion}  r(mid,motion) {r_mid:+.2} at {lag_mid}",
            mean(&motion),
            sd(&motion),
            mean(&luma),
            sd(&luma),
        )
    }
}

fn mean(x: &[f64]) -> f64 {
    x.iter().sum::<f64>() / x.len().max(1) as f64
}

fn sd(x: &[f64]) -> f64 {
    let m = mean(x);
    (x.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}

fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let (ma, mb) = (mean(a), mean(b));
    let cov: f64 = a.iter().zip(b).map(|(x, y)| (x - ma) * (y - mb)).sum();
    let norm = (a.iter().map(|x| (x - ma) * (x - ma)).sum::<f64>()
        * b.iter().map(|y| (y - mb) * (y - mb)).sum::<f64>())
    .sqrt();
    if norm > 0.0 { cov / norm } else { 0.0 }
}

/// The strongest correlation of `response` with `cause` delayed by 0 to 10 steps.
fn best_lag(cause: &[f64], response: &[f64]) -> (f64, usize) {
    (0..=10usize.min(cause.len().saturating_sub(2)))
        .map(|lag| {
            let n = cause.len() - lag;
            (correlation(&cause[..n], &response[lag..]), lag)
        })
        .fold(
            (0.0, 0),
            |best, c| if c.0.abs() > best.0.abs() { c } else { best },
        )
}

/// Interleaved samples from a WAV file.
struct Music {
    samples: Vec<f32>,
    channels: u8,
    rate: u32,
}

impl Music {
    /// The samples for one step, with silence after the end of the file.
    fn step(&self, step: usize) -> Vec<f32> {
        let at = |s: usize| {
            (s as f64 * f64::from(self.rate) * STEP_SECONDS).round() as usize
                * usize::from(self.channels)
        };
        let (start, end) = (at(step), at(step + 1));
        let mut out =
            self.samples[start.min(self.samples.len())..end.min(self.samples.len())].to_vec();
        out.resize(end - start, 0.0);
        out
    }
}

/// Reads a 16-bit PCM WAV file.
fn read_wav(bytes: &[u8]) -> Option<Music> {
    if bytes.get(0..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let u16_at = |b: &[u8], i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let mut format = None;
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        let body = &bytes[pos + 8..(pos + 8).saturating_add(len).min(bytes.len())];
        match &bytes[pos..pos + 4] {
            b"fmt " => {
                let tag = u16_at(body, 0)?;
                let channels = u8::try_from(u16_at(body, 2)?).ok()?;
                let rate = u32::from_le_bytes(body.get(4..8)?.try_into().ok()?);
                if !matches!(tag, 1 | 0xfffe) || u16_at(body, 14)? != 16 || channels == 0 {
                    return None;
                }
                format = Some((channels, rate));
            }
            b"data" => {
                let (channels, rate) = format?;
                let samples = body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&b| f32::from(i16::from_le_bytes(b)) / 32_768.0)
                    .collect();
                return Some(Music {
                    samples,
                    channels,
                    rate,
                });
            }
            _ => {}
        }
        pos = pos.saturating_add(8 + len + (len & 1));
    }
    None
}

/// A 16-bit PCM WAV file from interleaved stereo samples.
fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes());
    }
    out
}

/// An RGB PNG with uncompressed deflate blocks.
fn png(width: usize, height: usize, rgb: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((width * 3 + 1) * height);
    for row in rgb.chunks(width * 3) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(i + 1 == blocks.len()));
        let len = block.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    for (kind, data) in [(b"IHDR", &ihdr), (b"IDAT", &zlib), (b"IEND", &Vec::new())] {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
