//! Prints the HLSL that tidewarp gives wgslift for one shader of a preset, as one
//! file: the MilkDrop macros, the declarations that the shader does not make, and
//! the shader with `shader_body` wrapped. The wgslift CLI and the wgslift
//! playground translate this file as tidewarp does.
//!
//! ```text
//! cargo run --features gpu --example shader_source -- <preset.milk> warp|comp [--wgsl] > warp.hlsl
//! wgslift warp.hlsl --entry shader_body --loop-limit 1024 --validate
//! ```
//!
//! With `--wgsl`, it prints the WGSL that tidewarp makes instead.

#[allow(dead_code)]
#[path = "../src/preset.rs"]
mod preset;
#[allow(dead_code)]
#[path = "../src/shader/mod.rs"]
mod shader;

use std::collections::HashSet;

use preset::Preset;
use shader::Stage;
use wgslift::syntax::ast::Item;

const USAGE: &str = "usage: shader_source <preset.milk> warp|comp [--wgsl]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let wgsl = args.iter().any(|a| a == "--wgsl");
    let rest: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--wgsl")
        .collect();
    let [path, stage] = rest[..] else { fail(USAGE) };
    let stage = match stage {
        "warp" => Stage::Warp,
        "comp" => Stage::Comp,
        _ => fail(USAGE),
    };
    let bytes = std::fs::read(path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
    let preset = Preset::parse(&String::from_utf8_lossy(&bytes))
        .unwrap_or_else(|e| fail(&format!("{path}: {e}")));
    let text = match stage {
        Stage::Warp => &preset.warp_shader,
        Stage::Comp => &preset.comp_shader,
    };
    if text.trim().is_empty() {
        fail(&format!("{path} has no {} shader", rest[1]));
    }
    let output = if wgsl {
        shader::translate(stage, text).map(|t| t.wgsl)
    } else {
        shader::wrapped(stage, text).map(|source| standalone(&source))
    };
    match output {
        Ok(text) => print!("{text}"),
        Err(e) => fail(&e.to_string()),
    }
}

fn fail(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}

/// The prelude, then the predeclared items that `source` does not declare, then `source`.
fn standalone(source: &str) -> String {
    let parsed = wgslift::syntax::parse(
        "shader",
        source,
        wgslift::syntax::Options {
            prelude: Some(shader::PRELUDE.to_string()),
            ..Default::default()
        },
    );
    let declared: HashSet<&str> = parsed
        .unit
        .items
        .iter()
        .flat_map(|item| match item {
            Item::Variable(v) => v.declarators.iter().map(|d| d.name.name.as_str()).collect(),
            Item::Function(f) => vec![f.name.name.as_str()],
            _ => Vec::new(),
        })
        .collect();
    let mut out = format!("{}\n", shader::PRELUDE);
    for (name, decl) in shader::predeclared() {
        if !declared.contains(name.as_str()) {
            out.push_str(decl);
            out.push('\n');
        }
    }
    out.push_str(source);
    out
}
