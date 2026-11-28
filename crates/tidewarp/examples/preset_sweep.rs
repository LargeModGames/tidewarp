//! Plays every `.milk` and `.milk2` preset under the given folders for a few seconds on the
//! GPU, each on a fresh engine at 1280x720, and reports what fails: load errors, switch
//! errors, panics, render errors, black or frozen images, and slow frames. It writes one CSV
//! line per preset and prints the failure groups.
//!
//! ```text
//! cargo run --release --features gpu,textures --example preset_sweep -- <folder>...
//!     [--out FILE] [--shard I/N] [--steps N] [--textures DIR]
//! ```
//!
//! `--shard 2/4` takes every fourth preset from the third on, so four processes can
//! share the work.

use std::collections::BTreeMap;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Instant;

use tidewarp::{Config, Engine, Error, PresetId, STEP_SECONDS, Transition};

/// Presets size many effects in pixels, so a small image floods, empties or stalls them.
const SIZE: [u32; 2] = [1280, 720];
const RATE: u32 = 44_100;
/// The last steps of a run, where the image is judged for black and frozen.
const JUDGED: usize = 60;
const TEXTURE_EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "jfif", "png", "tga"];

struct Outcome {
    status: &'static str,
    detail: String,
    ms_per_frame: f64,
    luma: f64,
    motion: f64,
    /// Statements that `load_preset` left out.
    skipped: usize,
}

impl Outcome {
    fn failed(status: &'static str, error: Error) -> Outcome {
        Outcome {
            status,
            detail: error.to_string(),
            ms_per_frame: 0.0,
            luma: 0.0,
            motion: 0.0,
            skipped: 0,
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut folders, mut textures) = (Vec::new(), Vec::new());
    let (mut out, mut shard, mut steps) = (PathBuf::from("sweep.csv"), (0, 1), 180);
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value after the option");
        match arg.as_str() {
            "--out" => out = value().into(),
            "--textures" => textures.push(PathBuf::from(value())),
            "--steps" => steps = value().parse().expect("--steps N"),
            "--shard" => {
                let v = value();
                let (i, n) = v.split_once('/').expect("--shard I/N");
                shard = (i.parse().expect("I"), n.parse().expect("N"));
            }
            _ => folders.push(PathBuf::from(arg)),
        }
    }
    assert!(
        !folders.is_empty(),
        "usage: preset_sweep <folder>... [--out FILE] [--shard I/N] [--steps N] [--textures DIR]"
    );
    let steps = steps.max(JUDGED);

    let mut presets = Vec::new();
    for folder in &folders {
        collect(folder, &["milk", "milk2"], &mut presets);
    }
    presets.sort();
    let mine: Vec<&PathBuf> = presets
        .iter()
        .enumerate()
        .filter(|(i, _)| i % shard.1 == shard.0)
        .map(|(_, p)| p)
        .collect();
    let files = texture_files(&textures);
    let names: Vec<String> = files.keys().cloned().collect();
    eprintln!("{} presets, {} in this shard", presets.len(), mine.len());

    // A panic is reported in the CSV, not on stderr.
    std::panic::set_hook(Box::new(|_| {}));
    let mut csv = std::fs::File::create(&out).expect("the CSV file");
    writeln!(
        csv,
        "preset,status,detail,ms_per_frame,luma,motion,seconds,skipped"
    )
    .unwrap();
    let mut groups: BTreeMap<&str, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    let started = Instant::now();
    let mut skipped = 0;
    for (n, path) in mine.iter().enumerate() {
        let text = String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned();
        let clock = Instant::now();
        let outcome = match catch_unwind(AssertUnwindSafe(|| {
            play(&names, &text, &files, steps, SIZE)
        })) {
            Ok(outcome) => outcome,
            Err(payload) => {
                let message = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                Outcome {
                    status: "panic",
                    detail: message,
                    ms_per_frame: 0.0,
                    luma: 0.0,
                    motion: 0.0,
                    skipped: 0,
                }
            }
        };
        let name = path.strip_prefix(common(&folders, path)).unwrap_or(path);
        let detail = outcome.detail.replace([',', '\n', '\r'], " ");
        writeln!(
            csv,
            "{},{},{},{:.2},{:.1},{:.3},{:.2},{}",
            name.display().to_string().replace(',', " "),
            outcome.status,
            detail,
            outcome.ms_per_frame,
            outcome.luma,
            outcome.motion,
            clock.elapsed().as_secs_f64(),
            outcome.skipped
        )
        .unwrap();
        skipped += outcome.skipped;
        if outcome.status != "ok" {
            groups
                .entry(outcome.status)
                .or_default()
                .entry(group_key(&detail))
                .or_default()
                .push(name.display().to_string());
        }
        if (n + 1) % 100 == 0 {
            eprintln!(
                "{}/{} in {:.0} s",
                n + 1,
                mine.len(),
                started.elapsed().as_secs_f64()
            );
        }
    }
    let failed: usize = groups.values().flat_map(|g| g.values()).map(Vec::len).sum();
    println!(
        "{} presets, {} not ok, {} statements skipped, CSV in {}",
        mine.len(),
        failed,
        skipped,
        out.display()
    );
    for (status, by_detail) in &groups {
        let count: usize = by_detail.values().map(Vec::len).sum();
        println!("\n## {status}: {count}");
        let mut sorted: Vec<_> = by_detail.iter().collect();
        sorted.sort_by_key(|(_, list)| std::cmp::Reverse(list.len()));
        for (detail, list) in sorted.iter().take(20) {
            println!("{:5}  {detail}  (e.g. {})", list.len(), list[0]);
        }
    }
}

fn new_engine(names: &[String], [width, height]: [u32; 2]) -> Engine {
    let config = Config {
        width,
        height,
        ..Config::default()
    };
    let mut engine = Engine::with_gpu(config).expect("a GPU");
    engine.set_texture_names(names.iter().cloned());
    engine
}

/// Plays one preset on a fresh engine, so its time, `rand()` and texture picks do not depend
/// on the presets before it.
fn play(
    names: &[String],
    text: &str,
    files: &BTreeMap<String, PathBuf>,
    steps: usize,
    size: [u32; 2],
) -> Outcome {
    let mut engine = new_engine(names, size);
    let id = match engine.load_preset(text) {
        Ok(id) => id,
        Err(e) => return Outcome::failed("load", e),
    };
    let skipped = engine.skipped(id).len();
    add_textures(&mut engine, id, files);
    if let Err(e) = engine.switch_to(id, Transition::Cut) {
        return Outcome::failed("switch", e);
    }
    let pixels = (size[0] * size[1]) as usize;
    let (mut rgba, mut previous) = (vec![0u8; pixels * 4], vec![0u8; pixels * 4]);
    let (mut luma, mut motion, mut seconds) = (0.0, 0.0, 0.0);
    for step in 0..steps {
        engine.push_pcm(&music(step, RATE), 2, RATE);
        let clock = Instant::now();
        let rendered =
            engine.render_into(step as f64 * STEP_SECONDS, &mut rgba, size[0] as usize * 4);
        seconds += clock.elapsed().as_secs_f64();
        if let Err(e) = rendered {
            return Outcome::failed("render", e);
        }
        if step >= steps - JUDGED {
            let mut sum = 0u64;
            let mut change = 0u64;
            for (now, before) in rgba
                .as_chunks::<4>()
                .0
                .iter()
                .zip(previous.as_chunks::<4>().0)
            {
                sum += u64::from(now[0]) + u64::from(now[1]) + u64::from(now[2]);
                change += (0..3)
                    .map(|c| u64::from(now[c].abs_diff(before[c])))
                    .sum::<u64>();
            }
            luma += sum as f64 / (pixels * 3) as f64;
            motion += change as f64 / (pixels * 3) as f64;
        }
        std::mem::swap(&mut rgba, &mut previous);
    }
    let (luma, motion) = (luma / JUDGED as f64, motion / JUDGED as f64);
    let ms_per_frame = seconds * 1000.0 / steps as f64;
    let status = if luma < 2.0 {
        "black"
    } else if motion < 0.05 {
        "frozen"
    } else if ms_per_frame > 16.0 {
        "slow"
    } else {
        "ok"
    };
    Outcome {
        status,
        detail: String::new(),
        ms_per_frame,
        luma,
        motion,
        skipped,
    }
}

/// A message with its numbers, quotes and names masked, so errors of one kind group.
fn group_key(detail: &str) -> String {
    let mut key = String::new();
    let mut quoted = false;
    for c in detail.chars() {
        match c {
            '`' | '\'' | '"' => {
                quoted = !quoted;
                key.push('…');
            }
            _ if quoted => {}
            c if c.is_ascii_digit() => {
                if !key.ends_with('#') {
                    key.push('#');
                }
            }
            c => key.push(c),
        }
    }
    key.chars().take(140).collect()
}

/// The folder `path` came from.
fn common<'a>(folders: &'a [PathBuf], path: &Path) -> &'a Path {
    folders
        .iter()
        .find(|f| path.starts_with(f))
        .map_or(Path::new(""), |f| f.as_path())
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
            .and_then(|e| e.to_str())
            .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
        {
            out.push(path);
        }
    }
}

/// The texture files under `dirs` by lowercase file stem; on a clash the first wins.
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

#[cfg(feature = "textures")]
fn add_textures(engine: &mut Engine, id: PresetId, files: &BTreeMap<String, PathBuf>) {
    for name in engine.textures_needed(id) {
        let Some(path) = files.get(&name) else {
            continue;
        };
        let image = std::fs::read(path)
            .ok()
            .and_then(|bytes| tidewarp::TextureImage::decode(&bytes).ok());
        if let Some(image) = image {
            let _ = engine.add_texture(&name, image);
        }
    }
}

#[cfg(not(feature = "textures"))]
fn add_textures(_: &mut Engine, _: PresetId, _: &BTreeMap<String, PathBuf>) {}

/// Stereo samples for one step: a kick on each beat at 120 bpm, a bass line, a chord and a
/// hi-hat, as in the contact sheet.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preset_is_judged_the_same_after_other_presets() {
        if let Err(e) = Engine::with_gpu(Config::default()) {
            eprintln!("skipping: no GPU adapter ({e})");
            return;
        }
        let text = "per_frame_1=wave_r = rand(100)/100; wave_b = 0.5 + 0.5*sin(time);\n\
                    fWaveAlpha=1\nfWaveScale=2\n";
        let files = BTreeMap::new();
        let alone = play(&[], text, &files, JUDGED, [160, 90]);
        let other = "per_frame_1=wave_g = rand(100)/100;\n";
        play(&[], other, &files, JUDGED, [160, 90]);
        let after = play(&[], text, &files, JUDGED, [160, 90]);
        assert_eq!((alone.luma, alone.motion), (after.luma, after.motion));
    }
}
