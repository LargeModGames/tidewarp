//! Translates every warp and comp shader in a folder of presets to WGSL, checks it
//! with naga, and reports the failures grouped by message.
//!
//! ```text
//! cargo run --release --features gpu --example shader_corpus -- <preset folder> [--show N]
//! ```
//!
//! The shader module is crate-private, so this example compiles the preset parser
//! and the shader module from their source files.

#[allow(dead_code)]
#[path = "../src/preset.rs"]
mod preset;
#[allow(dead_code)]
#[path = "../src/shader/mod.rs"]
mod shader;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use naga::valid::{Capabilities, ValidationFlags, Validator};
use preset::Preset;
use shader::{Stage, translate};

const USAGE: &str = "usage: shader_corpus <preset folder> [--show N]";

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut root, mut show) = (None, 3);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--show" => match args.next().and_then(|n| n.parse().ok()) {
                Some(n) => show = n,
                None => usage(),
            },
            _ if root.is_none() && !arg.starts_with("--") => root = Some(PathBuf::from(arg)),
            _ => usage(),
        }
    }
    let Some(root) = root else { usage() };
    // naga's parser and the translator recurse; deep shaders need a big stack.
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || run(&root, show))
        .expect("spawn the worker thread")
        .join()
        .expect("the worker thread panicked");
}

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

/// Failures with the same message, and up to `show` examples of them.
#[derive(Default)]
struct Groups(BTreeMap<String, (usize, Vec<String>)>);

impl Groups {
    fn add(&mut self, key: String, show: usize, example: impl FnOnce() -> String) {
        let (count, examples) = self.0.entry(key).or_default();
        *count += 1;
        if examples.len() < show {
            examples.push(example());
        }
    }

    fn print(&self, title: &str) {
        if self.0.is_empty() {
            return;
        }
        let mut ranked: Vec<_> = self.0.iter().collect();
        ranked.sort_by_key(|(_, (count, _))| std::cmp::Reverse(*count));
        println!("== {title}: {} groups", ranked.len());
        for (message, (count, examples)) in ranked.into_iter().take(15) {
            println!("{count:>6}  {message}");
            for line in examples.iter().flat_map(|e| e.lines()) {
                println!("          {line}");
            }
        }
    }
}

fn run(root: &Path, show: usize) {
    let started = Instant::now();
    let mut presets = Vec::new();
    collect(root, &mut presets);
    presets.sort();
    let (mut shaders, mut translated, mut valid) = (0, 0, 0);
    let (mut translate_errors, mut naga_errors) = (Groups::default(), Groups::default());
    for path in &presets {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let Ok(preset) = Preset::parse(&String::from_utf8_lossy(&bytes)) else {
            continue;
        };
        let relative = path.strip_prefix(root).unwrap_or(path).display();
        for (stage, key, text) in [
            (Stage::Warp, "warp", &preset.warp_shader),
            (Stage::Comp, "comp", &preset.comp_shader),
        ] {
            if text.trim().is_empty() {
                continue;
            }
            shaders += 1;
            let name = format!("{relative} [{key}]");
            let wgsl = match translate(stage, text) {
                Ok(t) => t.wgsl,
                Err(e) => {
                    let message = e.to_string();
                    let first = message.lines().next().unwrap_or("").to_string();
                    let key = match first.split_once(", found") {
                        Some((head, _)) => format!("{head}, found ..."),
                        None => first,
                    };
                    translate_errors.add(key, show, || format!("{name}\n{message}"));
                    continue;
                }
            };
            translated += 1;
            match validate(&wgsl) {
                Ok(()) => valid += 1,
                Err(report) => {
                    let first = report.lines().find(|l| !l.trim().is_empty());
                    let key = first.unwrap_or("empty report").trim().to_string();
                    naga_errors.add(key, show, || format!("{name}\n{report}"));
                }
            }
        }
    }
    translate_errors.print("translation errors");
    naga_errors.print("naga errors");
    println!(
        "{} presets, {shaders} shaders, {translated} translated, {valid} naga-valid in {:.2?}",
        presets.len(),
        started.elapsed()
    );
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("milk"))
        {
            out.push(path);
        }
    }
}

/// Parses and validates the module the way wgpu does with default features.
fn validate(wgsl: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.emit_to_string(wgsl))?;
    Validator::new(ValidationFlags::all(), Capabilities::default())
        .validate(&module)
        .map_err(|e| e.emit_to_string(wgsl))?;
    Ok(())
}
