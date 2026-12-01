//! MilkDrop 2 warp and comp shaders to WGSL, through wgslift.
//!
//! A preset's shader text is HLSL around a `shader_body { ... }` block. It becomes
//! a function that takes the per-vertex inputs and writes `ret`, called by an
//! entry that returns the colour, and wgslift translates it with the macros and
//! declarations MilkDrop gives every shader.

mod clock;
mod uniforms;

use std::fmt;
use std::sync::OnceLock;

use wgslift::syntax::ast::Item;
use wgslift::syntax::lexer::lex;
use wgslift::syntax::{FileId, Punct, Severity, TokenKind};

// The shader_corpus example includes this module without the engine, which uses these.
#[allow(unused_imports)]
pub(crate) use clock::ShaderClock;
#[allow(unused_imports)]
pub(crate) use uniforms::{FrameValues, write_uniforms};

/// Macros that every MilkDrop shader can use.
pub(crate) const PRELUDE: &str = include_str!("prelude.hlsl");

/// The HLSL name of the entry function, which calls [`BODY`] and returns `float4(ret, 1)`.
pub(crate) const ENTRY_POINT: &str = "shader_body";

/// The HLSL name of the function that `shader_body { ... }` becomes.
const BODY: &str = "_tidewarp_body";

/// Loop passes per invocation, summed over all loops: the largest corpus loop makes 16, ps_3_0 capped one at 255.
pub(crate) const LOOP_LIMIT: u32 = 1024;

/// The two shaders of a preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Writes back into the feedback canvas.
    Warp,
    /// Draws the canvas to the screen.
    Comp,
}

impl Stage {
    /// The per-vertex inputs as (type, name), at `TEXCOORD0` on. The guide lists
    /// `uv_orig` only for warp, but comp shaders read it too, so comp takes it and
    /// the renderer passes the unwarped `uv` there.
    fn inputs(self) -> &'static [(&'static str, &'static str)] {
        const WARP: [(&str, &str); 4] = [
            ("float2", "uv"),
            ("float2", "uv_orig"),
            ("float", "rad"),
            ("float", "ang"),
        ];
        const COMP: [(&str, &str); 5] = [
            ("float2", "uv"),
            ("float2", "uv_orig"),
            ("float", "rad"),
            ("float", "ang"),
            ("float3", "hue_shader"),
        ];
        match self {
            Stage::Warp => &WARP,
            Stage::Comp => &COMP,
        }
    }
}

/// A translated shader.
#[derive(Debug, Clone)]
pub(crate) struct Translated {
    pub(crate) wgsl: String,
    pub(crate) reflection: wgslift::Reflection,
    /// One entry per `reflection.textures` binding, same order: what it samples and how.
    pub(crate) textures: Vec<TextureSource>,
}

/// What one sampler reads, with its filter and wrap mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TextureSource {
    pub(crate) kind: TextureKind,
    /// Bilinear when true, point sampling when false.
    pub(crate) filter: bool,
    /// Wraps outside `[0, 1]` when true, clamps when false.
    pub(crate) wrap: bool,
}

/// The texture behind a sampler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TextureKind {
    /// The canvas: the previous frame in warp, the new frame in comp.
    Main,
    /// A blurred canvas, 1 to 3.
    Blur(u8),
    Noise(NoiseKind),
    /// The spectrum behind `get_fft` and `get_fft_hz`, a row of levels on a log frequency axis.
    Spectrum,
    /// A disk texture by name, lowercase, without `sampler_` and the filter prefix.
    User(String),
}

/// The six noise textures MilkDrop always offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum NoiseKind {
    Lq,
    LqLite,
    Mq,
    Hq,
    VolLq,
    VolHq,
}

/// Why a shader did not translate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShaderError(pub(crate) String);

impl fmt::Display for ShaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Translates the joined `warp_N=` or `comp_N=` lines of a preset to WGSL.
pub(crate) fn translate(stage: Stage, text: &str) -> Result<Translated, ShaderError> {
    let source = wrapped(stage, text)?;
    let options = wgslift::Options {
        entry_point: ENTRY_POINT.to_string(),
        dialect: wgslift::Dialect::d3d9_legacy(),
        prelude: Some(PRELUDE.to_string()),
        predeclare: predeclared().to_vec(),
        loop_limit: Some(LOOP_LIMIT),
        ..Default::default()
    };
    let output = wgslift::translate("shader", &source, options).map_err(|failed| {
        let first = failed
            .diagnostics
            .iter()
            .find(|d| d.severity == Severity::Error)
            .or(failed.diagnostics.first());
        ShaderError(
            first.map_or("translation failed without a diagnostic".to_string(), |d| {
                d.display(&failed.files).to_string()
            }),
        )
    })?;
    let textures = output
        .reflection
        .textures
        .iter()
        .map(|t| TextureSource::of_sampler(&t.name))
        .collect();
    Ok(Translated {
        wgsl: output.wgsl,
        reflection: output.reflection,
        textures,
    })
}

/// The HLSL that wgslift translates for `text`, without the prelude and the predeclared items.
pub(crate) fn wrapped(stage: Stage, text: &str) -> Result<String, ShaderError> {
    wrap(stage, until_last_brace(text))
}

/// The shader up to its last `}`: MilkDrop ignores a signature after the body.
fn until_last_brace(text: &str) -> &str {
    let mut ignored = Vec::new();
    lex(FileId(0), text, &mut ignored)
        .iter()
        .rev()
        .find(|t| t.is(Punct::RBrace))
        .map_or(text, |t| &text[..t.span.end as usize])
}

/// Turns `shader_body { ... }` into the function [`BODY`], which takes the inputs
/// and sets `ret` to 0 before the body, and appends the entry that calls it and
/// returns `float4(ret, 1)`, since an RGBA target needs four components. Line
/// numbers stay the same.
fn wrap(stage: Stage, shader: &str) -> Result<String, ShaderError> {
    let mut ignored = Vec::new();
    let tokens = lex(FileId(0), shader, &mut ignored);
    let body = tokens
        .iter()
        .position(|t| t.kind == TokenKind::Ident && t.text == "shader_body")
        .ok_or_else(|| ShaderError("the shader has no shader_body".to_string()))?;
    let brace = tokens[body + 1..]
        .first()
        .filter(|t| t.is(Punct::LBrace))
        .ok_or_else(|| ShaderError("shader_body is not followed by `{`".to_string()))?;
    let (name_start, name_end) = (
        tokens[body].span.start as usize,
        tokens[body].span.end as usize,
    );
    let brace_end = brace.span.end as usize;
    let inputs = stage.inputs();
    let params: Vec<String> = inputs
        .iter()
        .map(|(ty, name)| format!("{ty} {name}"))
        .collect();
    let entry_params: Vec<String> = inputs
        .iter()
        .enumerate()
        .map(|(i, (ty, name))| format!("{ty} {name} : TEXCOORD{i}"))
        .collect();
    let args: Vec<&str> = inputs.iter().map(|(_, name)| *name).collect();
    Ok(format!(
        "{}void {BODY}({}, out float3 ret){} ret = 0;{}\n\
         float4 {ENTRY_POINT}({}) : COLOR0 {{ float3 ret; {BODY}({}, ret); return float4(ret, 1); }}\n",
        &shader[..name_start],
        params.join(", "),
        &shader[name_end..brace_end],
        &shader[brace_end..],
        entry_params.join(", "),
        args.join(", "),
    ))
}

/// The declarations MilkDrop gives every shader, as (name, HLSL text) pairs for
/// `Options::predeclare`.
pub(crate) fn predeclared() -> &'static [(String, String)] {
    static DECLS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    DECLS.get_or_init(|| {
        let text = include_str!("predeclare.hlsl");
        let parsed = wgslift::syntax::parse("predeclare.hlsl", text, Default::default());
        parsed
            .unit
            .items
            .iter()
            .filter_map(|item| {
                let (name, span, variable) = match item {
                    Item::Variable(v) => (&v.declarators.first()?.name.name, v.span, true),
                    Item::Function(f) => (&f.name.name, f.span, false),
                    _ => return None,
                };
                let mut decl = text[span.start as usize..span.end as usize].to_string();
                if variable && !decl.ends_with(';') {
                    decl.push(';');
                }
                Some((name.clone(), decl))
            })
            .collect()
    })
}

impl TextureSource {
    /// Reads a sampler name such as `sampler_pc_main` or `sampler_billy`.
    fn of_sampler(name: &str) -> TextureSource {
        let name = name.to_ascii_lowercase();
        let rest = name.strip_prefix("sampler_").unwrap_or(&name);
        let (filter, wrap, rest) = match rest.get(..3) {
            Some("fw_") => (true, true, &rest[3..]),
            Some("fc_") => (true, false, &rest[3..]),
            Some("pw_") => (false, true, &rest[3..]),
            Some("pc_") => (false, false, &rest[3..]),
            _ => (true, true, rest),
        };
        let kind = match rest {
            "main" => TextureKind::Main,
            "blur1" => TextureKind::Blur(1),
            "blur2" => TextureKind::Blur(2),
            "blur3" => TextureKind::Blur(3),
            "tidewarp_fft" => TextureKind::Spectrum,
            _ => NoiseKind::of_name(rest)
                .map_or_else(|| TextureKind::User(rest.to_string()), TextureKind::Noise),
        };
        TextureSource { kind, filter, wrap }
    }
}

impl NoiseKind {
    const ALL: [NoiseKind; 6] = [
        NoiseKind::Lq,
        NoiseKind::LqLite,
        NoiseKind::Mq,
        NoiseKind::Hq,
        NoiseKind::VolLq,
        NoiseKind::VolHq,
    ];

    /// The texture name after `sampler_` and `texsize_`.
    fn name(self) -> &'static str {
        match self {
            NoiseKind::Lq => "noise_lq",
            NoiseKind::LqLite => "noise_lq_lite",
            NoiseKind::Mq => "noise_mq",
            NoiseKind::Hq => "noise_hq",
            NoiseKind::VolLq => "noisevol_lq",
            NoiseKind::VolHq => "noisevol_hq",
        }
    }

    fn of_name(name: &str) -> Option<NoiseKind> {
        NoiseKind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// Width, height and depth in texels; depth 1 for the 2D textures. The renderer
    /// creates the textures at this size and `texsize_noise_*` reports it. The guide
    /// gives 256, 32, 64, 32, 32 and 8 random values per side and about 4 texels per
    /// value at medium and 8 at high quality; vol_hq takes 4, as in the DX11 port.
    pub(crate) fn size(self) -> [u32; 3] {
        match self {
            NoiseKind::Lq | NoiseKind::Mq | NoiseKind::Hq => [256, 256, 1],
            NoiseKind::LqLite => [32, 32, 1],
            NoiseKind::VolLq | NoiseKind::VolHq => [32, 32, 32],
        }
    }
}

#[cfg(test)]
mod tests;
