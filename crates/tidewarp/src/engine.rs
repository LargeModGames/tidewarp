//! The public engine: loads presets, takes audio and renders frames into a host buffer.

use std::collections::HashMap;
use std::fmt;

use crate::audio::{Audio, WINDOW};
use crate::blend::{BlendPattern, Mask};
use crate::canvas::{Canvas, Rgb};
use crate::comfort::{ComfortMode, FlashLimiter, PHOTOSENSITIVE_BLEND_SECONDS};
use crate::composite::{composite, write_rgba};
use crate::custom_shape::ShapeRuntime;
use crate::custom_wave::{WaveData, WaveRuntime};
use crate::decor::{borders, motion_vectors};
use crate::draw::{DrawList, Prim};
use crate::eel::{self, Pool, Program};
use crate::equations::{CodeError, Inputs, PresetCode, STEP_FUEL, Shared};
use crate::milk2::{self, Mix};
use crate::preset::{CUSTOM_SLOTS, Join, MAX_PRESET_BYTES, ParseError, Preset};
use crate::sprite::{self, SpriteRuntime};
use crate::textures::{self, Stored, TextureImage};
use crate::vars::{FrameParams, Settings, V};
use crate::warp::{Mesh, WarpClock};
use crate::waves::{WaveInput, draw_builtin};
#[cfg(feature = "gpu")]
use crate::{
    gpu::{Gpu, Mixer, Picture, SpriteQuad},
    gpu_run::{GpuRun, GpuStep, Shaders},
};

/// The simulation advances in steps of this many seconds, whatever the frame rate.
pub const STEP_SECONDS: f64 = 1.0 / 60.0;
/// At most this many steps run in one call, so a long pause does not stall the host.
const MAX_STEPS_PER_RENDER: u32 = 8;
/// Custom shapes may test this many times the canvas area in pixels per step, all together.
const SHAPE_PIXELS_PER_AREA: u64 = 16;
/// Each custom shape leaves this many times the canvas area of the budget to every shape
/// after it.
const SHAPE_FLOOR_PER_AREA: u64 = 1;
/// Width and height are limited to this many pixels.
pub const MAX_SIDE: u32 = 4096;
/// Changes a preset's seed into the seed of the second preset of a double.
const SECOND_HALF_SEED: u64 = 0x9e37_79b9;

/// Engine settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Width of the rendered image in pixels, from 1 to [`MAX_SIDE`].
    pub width: u32,
    /// Height of the rendered image in pixels, from 1 to [`MAX_SIDE`].
    pub height: u32,
    /// Columns of the warp mesh. More columns give finer motion and cost more time.
    pub mesh_x: u32,
    /// Rows of the warp mesh.
    pub mesh_y: u32,
    /// Seed of the random numbers presets get from `rand()`.
    pub seed: u64,
    /// Load presets whose shaders this engine cannot run, and render them without those shaders.
    /// When false, such presets fail to load: with [`Error::NeedsShaders`] on an engine without
    /// a GPU, and with [`Error::Shader`] on a GPU engine when a shader does not translate.
    pub allow_shader_presets: bool,
    /// How the engine treats flashing light.
    pub comfort: ComfortMode,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            width: 320,
            height: 180,
            mesh_x: 48,
            mesh_y: 36,
            seed: 0,
            allow_shader_presets: false,
            comfort: ComfortMode::Off,
        }
    }
}

/// Identifies a preset loaded with [`Engine::load_preset`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PresetId {
    slot: usize,
    generation: u64,
}

/// How [`Engine::switch_to`] changes to the new preset.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Transition {
    /// Show the new preset at once.
    Cut,
    /// Cross-fade from the current preset over this many seconds.
    Blend(f64),
    /// Bring the new preset in through a blend pattern, as MilkDrop 3 changes presets.
    /// In [`ComfortMode::Photosensitive`] it is a cross-fade instead.
    Pattern {
        /// The shape the new preset grows through.
        pattern: BlendPattern,
        /// How long the change takes.
        seconds: f64,
        /// Turn the pattern around, as `blending_direction=-1` does in a `.milk2` file:
        /// the new preset then grows from the middle of a circle and not from the
        /// corners. Only `Cercle`, `Triangle`, `Patches` and `Corner` have two
        /// directions; the others ignore this.
        inward: bool,
    },
}

/// What happened during one call to [`Engine::render_into`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct FrameInfo {
    /// Simulation steps that ran during this call.
    pub steps: u32,
    /// True when the comfort limit slowed down a brightness change.
    pub flash_limited: bool,
}

/// Why the engine could not load a preset or render a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The preset text could not be parsed.
    Parse(ParseError),
    /// A block of preset code failed to compile. [`Engine::load_preset`] leaves out the
    /// statements that do not compile instead, so it does not return this error.
    Code {
        /// The block, for example `per_frame` or `wave_2_per_point`.
        block: String,
        /// What is wrong with it.
        message: String,
    },
    /// The preset needs pixel shaders, and the engine was not made with `Engine::with_gpu`
    /// (feature `gpu`).
    NeedsShaders,
    /// The id does not belong to a loaded preset.
    UnknownPreset,
    /// The pixel buffer is smaller than the image, or the stride is shorter than a row.
    BufferTooSmall,
    /// A preset shader did not translate to WGSL.
    Shader(String),
    /// The GPU could not be opened, rejected a preset's shaders, or stopped working. After
    /// a failure while rendering, make a new engine, or use [`Engine::new`] without a GPU.
    Gpu(String),
    /// A texture image has the wrong size, does not decode, or is too large for the GPU.
    Texture(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Parse(e) => write!(f, "cannot parse preset: {e}"),
            Error::Code { block, message } => write!(f, "error in {block}: {message}"),
            Error::NeedsShaders => write!(
                f,
                "preset needs pixel shaders; use Engine::with_gpu (feature gpu) or set allow_shader_presets"
            ),
            Error::UnknownPreset => write!(f, "no preset with this id is loaded"),
            Error::BufferTooSmall => write!(f, "pixel buffer is too small for the image"),
            Error::Shader(message) => write!(f, "preset shader error: {message}"),
            Error::Gpu(message) => write!(f, "GPU error: {message}"),
            Error::Texture(message) => write!(f, "texture error: {message}"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// The error with the half of a double preset it came from, 1 or 2, in its text.
    fn in_half(self, half: u8) -> Error {
        match self {
            Error::Code { block, message } => Error::Code {
                block: format!("preset{half}/{block}"),
                message,
            },
            Error::Shader(message) => Error::Shader(format!("preset{half}: {message}")),
            other => other,
        }
    }
}

impl From<ParseError> for Error {
    fn from(e: ParseError) -> Error {
        Error::Parse(e)
    }
}

impl From<CodeError> for Error {
    fn from(e: CodeError) -> Error {
        Error::Code {
            block: e.block,
            message: e.error.to_string(),
        }
    }
}

/// A statement that [`Engine::load_preset`] left out because it does not compile.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Skipped {
    /// The block, named as in [`Error::Code`], for example `per_frame` or `preset2/sprite1`.
    pub block: String,
    /// The code of the statement.
    pub text: String,
    /// What is wrong with it.
    pub message: String,
}

/// A loaded preset, compiled and ready to start.
#[derive(Debug, Clone)]
struct Template {
    code: PresetCode,
    waves: [Option<WaveRuntime>; CUSTOM_SLOTS],
    shapes: [Option<ShapeRuntime>; CUSTOM_SLOTS],
    settings: Settings,
    /// The texture behind each disk-texture sampler; `None` keeps the grey stand-in.
    picks: Vec<(String, Option<String>)>,
    /// The sprites of the preset. Layer 0 draws over its finished picture; higher layers
    /// draw into the preset's own image.
    sprites: Vec<SpriteRuntime>,
    /// The sprites of a double preset that draw over the mix of its two presets.
    over: Vec<SpriteRuntime>,
    /// The second preset of a double preset, and how the two mix.
    partner: Option<Box<(Template, Mix)>>,
    #[cfg(feature = "gpu")]
    shaders: Shaders,
}

impl Template {
    /// The names of the textures that this preset and its second half sample or draw as
    /// sprites.
    fn textures(&self) -> Vec<&str> {
        let picks = self.picks.iter().filter_map(|(_, name)| name.as_deref());
        let sprites = self.sprites.iter().chain(&self.over);
        let mut names: Vec<&str> = picks
            .chain(sprites.map(|sprite| sprite.def.image.as_str()))
            .collect();
        if let Some(partner) = &self.partner {
            names.extend(partner.0.textures());
        }
        names
    }
}

/// A place for one loaded preset. Unloading bumps the generation, so old ids stop working.
#[derive(Debug, Default)]
struct Slot {
    generation: u64,
    template: Option<Template>,
    skipped: Vec<Skipped>,
}

/// A running preset with its own feedback image. A double preset is one instance that
/// carries its second half as a partner.
#[derive(Debug)]
struct Instance {
    id: PresetId,
    template: Template,
    /// Width and height of the image in pixels.
    size: [usize; 2],
    /// The feedback images on the CPU; 1x1 placeholders when the preset runs on the GPU.
    canvas: Canvas,
    previous: Canvas,
    mesh: Mesh,
    params: FrameParams,
    /// What the last step drew on top of the warped image.
    draw: DrawList,
    partner: Option<Box<Partner>>,
    /// The GPU side of the preset, on an engine made with `Engine::with_gpu`.
    #[cfg(feature = "gpu")]
    gpu: Option<GpuRun>,
    /// The image and its size for each sprite of the template, then for each of its
    /// `over` sprites. A sprite without an image is not drawn.
    #[cfg(feature = "gpu")]
    sprite_images: Vec<Option<(wgpu::TextureView, [u32; 2])>>,
    #[cfg(feature = "gpu")]
    quads: Quads,
}

/// The sprites of one step, by where they are drawn.
#[cfg(feature = "gpu")]
#[derive(Debug, Default)]
struct Quads {
    /// Into the preset's own image, where the next steps feed them back.
    deep: Vec<SpriteQuad>,
    /// Over the preset's finished picture.
    top: Vec<SpriteQuad>,
    /// Over the mix of the two presets of a double.
    over: Vec<SpriteQuad>,
}

/// The second preset of a running double preset.
#[derive(Debug)]
struct Partner {
    half: Instance,
    mask: Mask,
    /// The share of the second preset, 0 to 1.
    progress: f32,
    /// The display image of one half while the two are mixed on the CPU.
    colors: Vec<Rgb>,
}

/// The preset that a blend fades out.
#[derive(Debug)]
struct Fade {
    old: Instance,
    /// Seconds since the blend started.
    elapsed: f64,
    /// Seconds the blend takes.
    total: f64,
    /// What the new preset comes in through: a pattern, or an even mix.
    mask: Mask,
}

/// Audio and timing shared by all running presets during one step.
struct StepInput<'a> {
    inputs: Inputs,
    left: &'a [f32],
    right: &'a [f32],
    spectrum: &'a [f32],
    #[cfg(feature = "gpu")]
    fft_levels: &'a [f32],
    #[cfg(feature = "gpu")]
    gpu: Option<&'a Gpu>,
}

impl Instance {
    /// The display pass on the CPU into `out`, one color per pixel; a double preset mixes
    /// its two halves.
    fn display(&mut self, out: &mut Vec<Rgb>) {
        composite(&self.canvas, &self.params, out);
        let size = self.size;
        if let Some(partner) = self.partner.as_mut() {
            partner.half.display(&mut partner.colors);
            // The second preset lies over the first one.
            std::mem::swap(out, &mut partner.colors);
            partner
                .mask
                .mix_into(out, &partner.colors, size, partner.progress);
        }
    }

    /// Adds the display pass on the GPU to `encoder`, and for a double preset the mix of
    /// its halves; `None` for a preset that runs on the CPU.
    #[cfg(feature = "gpu")]
    fn present(
        &mut self,
        gpu: &Gpu,
        mixer: &mut Mixer,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Option<Picture> {
        let run = self.gpu.as_mut()?;
        let own = run.present(gpu, &self.params, &self.quads.top, encoder);
        let size = self.size;
        let Some(partner) = self.partner.as_mut() else {
            return Some(own);
        };
        let second = partner.half.present(gpu, mixer, encoder)?;
        let weight = partner.mask.gpu_weight(gpu, size, partner.progress);
        let mixed = mixer.mix(gpu, encoder, &second, &own, weight);
        mixed.draw_sprites(gpu, encoder, &self.quads.over);
        Some(mixed)
    }

    /// Calls `f` on this preset and, for a double preset, on its second half.
    fn each_half(&mut self, f: &mut impl FnMut(&mut Instance)) {
        f(self);
        if let Some(partner) = self.partner.as_mut() {
            partner.half.each_half(f);
        }
    }

    fn new(id: PresetId, template: Template, config: &Config, on_gpu: bool) -> Instance {
        let (w, h) = (config.width as usize, config.height as usize);
        let (cw, ch) = if on_gpu { (1, 1) } else { (w, h) };
        Instance {
            id,
            template,
            size: [w, h],
            canvas: Canvas::new(cw, ch),
            previous: Canvas::new(cw, ch),
            mesh: Mesh::new(config.mesh_x as usize, config.mesh_y as usize),
            params: FrameParams::default(),
            draw: DrawList::new(w, h),
            partner: None,
            #[cfg(feature = "gpu")]
            gpu: None,
            #[cfg(feature = "gpu")]
            sprite_images: Vec::new(),
            #[cfg(feature = "gpu")]
            quads: Quads::default(),
        }
    }

    fn init(&mut self, inputs: &Inputs, shared: &mut Shared) {
        let t = &mut self.template;
        t.code.init(inputs, shared);
        let q = *t.code.frame_q();
        for wave in t.waves.iter_mut().flatten() {
            wave.init(inputs, &q, shared);
        }
        for shape in t.shapes.iter_mut().flatten() {
            shape.init(inputs, &q, shared);
        }
        if let Some(partner) = self.partner.as_mut() {
            partner.half.init(inputs, shared);
        }
    }

    /// Runs one step, of both halves for a double preset, and reports whether preset code
    /// ran out of fuel.
    fn step(&mut self, input: &StepInput<'_>, shared: &mut Shared) -> bool {
        let mut out_of_fuel = self.step_alone(input, shared);
        if let Some(partner) = self.partner.as_mut() {
            out_of_fuel |= partner.half.step(input, shared);
        }
        out_of_fuel
    }

    /// Runs one step of this preset with its own fuel.
    fn step_alone(&mut self, input: &StepInput<'_>, shared: &mut Shared) -> bool {
        let inputs = &input.inputs;
        let t = &mut self.template;
        shared.fuel = STEP_FUEL;
        self.params = t.code.run_frame(inputs, shared);
        let [w, h] = self.size.map(|s| s as f64);
        let side = w.min(h);
        let clock = WarpClock {
            time: inputs.time,
            speed: t.settings.warp_speed,
            scale: t.settings.warp_scale,
        };
        let aspect = [w / side, h / side];
        self.mesh.compute(&mut t.code, shared, clock, aspect);

        self.draw.clear(self.size[0], self.size[1]);
        if self.params.on(V::darken_center) {
            self.draw.push(Prim::DarkenCenter);
        }

        let wave_input = WaveInput {
            left: input.left,
            right: input.right,
            spectrum: input.spectrum,
            levels: inputs.levels,
            time: inputs.time,
            aspect: w / h,
        };
        // Shapes first, then the custom waves and the built-in wave on top, as MilkDrop draws them.
        let q = *t.code.frame_q();
        let mut pixels = SHAPE_PIXELS_PER_AREA * (w * h) as u64;
        let floor = SHAPE_FLOOR_PER_AREA * (w * h) as u64;
        let shapes = t.shapes.iter().flatten().count() as u64;
        for (i, shape) in t.shapes.iter_mut().flatten().enumerate() {
            let mut allowed = pixels.saturating_sub(floor * (shapes - 1 - i as u64));
            let before = allowed;
            shape.draw(&mut self.draw, inputs, &q, shared, &mut allowed);
            pixels -= before - allowed;
        }
        let data = WaveData {
            left: input.left,
            right: input.right,
            spectrum: input.spectrum,
        };
        for wave in t.waves.iter_mut().flatten() {
            wave.draw(&mut self.draw, inputs, &q, &data, shared);
        }
        draw_builtin(&mut self.draw, &self.params, &t.settings, &wave_input);
        motion_vectors(&mut self.draw, &self.params, &self.mesh);
        borders(&mut self.draw, &self.params);

        #[cfg(feature = "gpu")]
        if let (Some(run), Some(gpu)) = (self.gpu.as_mut(), input.gpu) {
            self.quads = Quads::default();
            let screen = [w as f32, h as f32];
            let own = t.sprites.iter_mut().map(|sprite| (sprite, false));
            let over = t.over.iter_mut().map(|sprite| (sprite, true));
            for ((sprite, over), image) in own.chain(over).zip(&self.sprite_images) {
                let Some((view, size)) = image else {
                    continue;
                };
                let Some(draw) = sprite.run(inputs, shared) else {
                    continue;
                };
                let quad = SpriteQuad {
                    image: view.clone(),
                    corners: sprite::corners(&draw, screen, size.map(|side| side as f32)),
                    tint: draw.tint,
                    color_key: sprite.def.color_key,
                    blend: draw.blend,
                    repeats: draw.repeat != [1.0, 1.0],
                };
                match (over, sprite.def.layer) {
                    (true, _) => self.quads.over.push(quad),
                    (false, 0) => self.quads.top.push(quad),
                    (false, _) => self.quads.deep.push(quad),
                }
            }
            let step = GpuStep {
                params: &self.params,
                levels: inputs.levels,
                q: &q,
                fft_levels: input.fft_levels,
                sprites: &self.quads.deep,
            };
            run.step(gpu, &self.mesh, &self.draw, &step);
            // Read after the sprite code, so a looping sprite throttles like a looping preset.
            return shared.fuel == 0;
        }
        std::mem::swap(&mut self.canvas, &mut self.previous);
        let decay = self.params.decay();
        self.mesh.apply(
            &self.previous,
            &mut self.canvas,
            decay,
            self.params.on(V::wrap),
        );
        self.draw.execute(&mut self.canvas, &self.previous);
        shared.fuel == 0
    }
}

/// Five numbers from 0 to 1 for the random part of a pattern transition.
fn pattern_randoms(seed: u64, transition: u64) -> [f32; 5] {
    let mut state = seed ^ transition.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    std::array::from_fn(|_| {
        // SplitMix64.
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    })
}

/// The compiled equations, waves and shapes of a preset.
type Compiled = (
    PresetCode,
    [Option<WaveRuntime>; CUSTOM_SLOTS],
    [Option<ShapeRuntime>; CUSTOM_SLOTS],
);

/// Makes `code` compile: it stays when it compiles, else becomes `direct` when that compiles,
/// else keeps only its statements that compile and adds the others to `skipped`.
fn lenient(block: String, code: &mut String, direct: Option<&str>, skipped: &mut Vec<Skipped>) {
    let compiles = |code: &str| Program::compile(code, &mut Pool::default()).is_ok();
    if compiles(code) {
        return;
    }
    if let Some(direct) = direct.filter(|direct| compiles(direct)) {
        *code = direct.to_string();
        return;
    }
    let salvaged = eel::salvage(code);
    *code = salvaged.kept;
    skipped.extend(salvaged.dropped.into_iter().map(|(text, error)| Skipped {
        block: block.clone(),
        text,
        message: error.to_string(),
    }));
}

fn compile(preset: &Preset) -> Result<Compiled, Error> {
    let code = PresetCode::compile(preset)?;
    let mut waves: [Option<WaveRuntime>; CUSTOM_SLOTS] = Default::default();
    let mut shapes: [Option<ShapeRuntime>; CUSTOM_SLOTS] = Default::default();
    for i in 0..CUSTOM_SLOTS {
        waves[i] = WaveRuntime::compile(&preset.waves[i], i)?;
        shapes[i] = ShapeRuntime::compile(&preset.shapes[i], i)?;
    }
    Ok((code, waves, shapes))
}

/// A MilkDrop-format visualizer that renders into a buffer the host owns.
pub struct Engine {
    config: Config,
    audio: Audio,
    shared: Shared,
    /// Loaded presets by id slot; [`Engine::unload_preset`] frees a slot for the next load.
    templates: Vec<Slot>,
    active: Option<Instance>,
    /// The preset being faded out.
    fading: Option<Fade>,
    /// Pattern transitions so far; each one gets its own random numbers.
    transitions: u64,
    last_time: Option<f64>,
    backlog: f64,
    steps: u64,
    sim_time: f64,
    left: Vec<f32>,
    right: Vec<f32>,
    colors: Vec<Rgb>,
    fade_colors: Vec<Rgb>,
    flash: FlashLimiter,
    /// What [`Engine::set_texture_names`] offered, normalized.
    texture_names: Vec<String>,
    /// What [`Engine::add_texture`] added, by lowercase name.
    textures: HashMap<String, Stored>,
    #[cfg(feature = "gpu")]
    gpu: Option<Gpu>,
    /// Mixes the running presets on the GPU and reads the frame back.
    #[cfg(feature = "gpu")]
    mixer: Option<Mixer>,
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine")
            .field("config", &self.config)
            .field(
                "presets",
                &self
                    .templates
                    .iter()
                    .filter(|s| s.template.is_some())
                    .count(),
            )
            .field("steps", &self.steps)
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// Creates an engine with no preset loaded.
    pub fn new(config: Config) -> Engine {
        let config = Config {
            width: config.width.clamp(1, MAX_SIDE),
            height: config.height.clamp(1, MAX_SIDE),
            mesh_x: config.mesh_x.clamp(1, 192),
            mesh_y: config.mesh_y.clamp(1, 144),
            ..config
        };
        Engine {
            shared: Shared::new(config.seed),
            config,
            audio: Audio::default(),
            templates: Vec::new(),
            active: None,
            fading: None,
            transitions: 0,
            last_time: None,
            backlog: 0.0,
            steps: 0,
            sim_time: 0.0,
            left: vec![0.0; WINDOW],
            right: vec![0.0; WINDOW],
            colors: Vec::new(),
            fade_colors: Vec::new(),
            flash: FlashLimiter::default(),
            texture_names: Vec::new(),
            textures: HashMap::new(),
            #[cfg(feature = "gpu")]
            gpu: None,
            #[cfg(feature = "gpu")]
            mixer: None,
        }
    }

    /// Creates an engine that renders on the GPU and plays presets with pixel shaders.
    #[cfg(feature = "gpu")]
    pub fn with_gpu(config: Config) -> Result<Engine, Error> {
        let mut engine = Engine::new(config);
        let gpu = Gpu::new(engine.config.seed).map_err(|e| Error::Gpu(e.0))?;
        engine.mixer = Some(Mixer::new(&gpu));
        gpu.check().map_err(|e| Error::Gpu(e.0))?;
        engine.gpu = Some(gpu);
        engine.resize(engine.config.width, engine.config.height);
        Ok(engine)
    }

    /// The name of the GPU adapter, on an engine made with [`Engine::with_gpu`].
    #[cfg(feature = "gpu")]
    pub fn gpu_name(&self) -> Option<&str> {
        self.gpu.as_ref().map(Gpu::adapter_name)
    }

    /// Changes the comfort limits from the next step on.
    pub fn set_comfort(&mut self, mode: ComfortMode) {
        self.config.comfort = mode;
    }

    /// The settings the engine runs with, after clamping.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Parses and compiles `.milk` preset text, or the text of a MilkDrop 3 `.milk2` double
    /// preset, which plays as one preset: its two presets run together and mix through its
    /// blend pattern. Reading the file is up to the host. A statement that does not compile
    /// is left out, so the rest of its block still runs; [`Engine::skipped`] lists them.
    pub fn load_preset(&mut self, text: &str) -> Result<PresetId, Error> {
        // Before anything reads the text, so sprite blocks cannot carry a preset past it.
        if text.len() > MAX_PRESET_BYTES {
            return Err(Error::Parse(ParseError::TooLarge));
        }
        let slot = self
            .templates
            .iter()
            .position(|s| s.template.is_none())
            .unwrap_or(self.templates.len());
        let id = PresetId {
            slot,
            generation: self.templates.get(slot).map_or(0, |s| s.generation),
        };
        let seed = self.preset_seed(id);
        let mut skipped = Vec::new();
        let template = match milk2::split(text) {
            None => self.compile_template(text, seed, "", &mut skipped)?,
            Some(double) => {
                let double = double?;
                let [first, second] = double.halves;
                let mut template = self
                    .compile_template(first, seed, "preset1/", &mut skipped)
                    .map_err(|e| e.in_half(1))?;
                let mut partner = self
                    .compile_template(second, seed ^ SECOND_HALF_SEED, "preset2/", &mut skipped)
                    .map_err(|e| e.in_half(2))?;
                // A sprite of the double as a whole: layer 0 goes over the mix of the two
                // presets, a higher layer into the image of both.
                for (index, mut def) in double.sprites.into_iter().enumerate() {
                    let block = format!("sprite{}", index + 1);
                    lenient(block, &mut def.code, None, &mut skipped);
                    let sprite = SpriteRuntime::compile(def, index + 1)?;
                    if sprite.def.layer == 0 {
                        template.over.push(sprite);
                    } else {
                        partner.sprites.push(sprite.clone());
                        template.sprites.push(sprite);
                    }
                }
                template.partner = Some(Box::new((partner, double.mix)));
                template
            }
        };
        if slot == self.templates.len() {
            self.templates.push(Slot::default());
        }
        self.templates[slot].template = Some(template);
        self.templates[slot].skipped = skipped;
        Ok(id)
    }

    /// Parses and compiles one preset; `seed` makes its random texture picks. The statements
    /// it leaves out go to `skipped`, with `half` before their block names.
    fn compile_template(
        &self,
        text: &str,
        seed: u64,
        half: &str,
        skipped: &mut Vec<Skipped>,
    ) -> Result<Template, Error> {
        let (text, sprites) = sprite::take(text);
        let text = text.as_ref();
        let mut preset = Preset::parse(text)?;
        let settings = Settings::from_preset(&preset);
        let scanned = || textures::sampled(&[&preset.warp_shader, &preset.comp_shader]);
        #[cfg(feature = "gpu")]
        let (shaders, samplers) = match self.gpu {
            Some(_) => match Shaders::translate(&preset) {
                Ok(shaders) => {
                    let samplers = shaders.user_textures();
                    (shaders, samplers)
                }
                Err(_) if self.config.allow_shader_presets => (Shaders::default(), scanned()),
                Err(e) => return Err(e),
            },
            None => (Shaders::default(), scanned()),
        };
        #[cfg(not(feature = "gpu"))]
        let samplers = scanned();
        if settings.has_shaders && !self.config.allow_shader_presets && !self.on_gpu() {
            return Err(Error::NeedsShaders);
        }
        let mut direct = Preset::parse_with(text, Join::Direct)?;
        for ((block, code), (_, direct)) in preset.code_mut().into_iter().zip(direct.code_mut()) {
            lenient(format!("{half}{block}"), code, Some(direct), skipped);
        }
        let (code, waves, shapes) = compile(&preset)?;
        let picks = textures::pick(&samplers, &self.texture_names, seed);
        let sprites = sprites
            .into_iter()
            .enumerate()
            .map(|(index, mut def)| {
                lenient(
                    format!("{half}sprite{}", index + 1),
                    &mut def.code,
                    None,
                    skipped,
                );
                SpriteRuntime::compile(def, index + 1)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Template {
            code,
            waves,
            shapes,
            settings,
            picks,
            sprites,
            over: Vec::new(),
            partner: None,
            #[cfg(feature = "gpu")]
            shaders,
        })
    }

    /// Offers texture names, such as the file stems of a texture folder, compared without
    /// case. The `sampler_randNN` samplers of presets loaded after this pick from them.
    pub fn set_texture_names(&mut self, names: impl IntoIterator<Item = String>) {
        self.texture_names = textures::normalize(names);
    }

    /// The lowercase names of the textures a loaded preset samples and the host has not added
    /// yet, with its random samplers resolved; empty for an unknown id. The random choice is
    /// made once by [`Engine::load_preset`], so [`Engine::switch_to`] binds the same textures.
    pub fn textures_needed(&self, id: PresetId) -> Vec<String> {
        let Some(template) = self
            .templates
            .get(id.slot)
            .filter(|s| s.generation == id.generation)
            .and_then(|s| s.template.as_ref())
        else {
            return Vec::new();
        };
        let mut names: Vec<String> = template
            .textures()
            .into_iter()
            .filter(|name| !self.textures.contains_key(*name))
            .map(str::to_string)
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Adds a texture by name, compared without case, replacing one of the same name. Presets
    /// switched to after this sample it; running presets keep the textures they started with.
    /// A GPU engine uploads it once and keeps no copy in memory; an engine without a GPU
    /// records only the name, because nothing samples it there.
    pub fn add_texture(&mut self, name: &str, image: TextureImage) -> Result<(), Error> {
        image.check()?;
        let stored = Stored {
            #[cfg(feature = "gpu")]
            gpu: match self.gpu.as_ref() {
                Some(gpu) if image.width.max(image.height) > gpu.max_side() => {
                    return Err(Error::Texture(format!(
                        "a {}x{} texture is larger than the GPU's limit of {}",
                        image.width,
                        image.height,
                        gpu.max_side()
                    )));
                }
                Some(gpu) => {
                    let view = gpu
                        .upload(image.width, image.height, &image.rgba)
                        .map_err(|e| Error::Gpu(e.0))?;
                    Some((view, [image.width, image.height]))
                }
                None => None,
            },
        };
        self.textures.insert(name.to_ascii_lowercase(), stored);
        Ok(())
    }

    /// Frees a texture added by [`Engine::add_texture`]; false when there was none of that name.
    /// A running preset that samples it keeps its copy until it stops.
    pub fn remove_texture(&mut self, name: &str) -> bool {
        self.textures.remove(&name.to_ascii_lowercase()).is_some()
    }

    fn slot(&mut self, id: PresetId) -> Option<&mut Slot> {
        self.templates
            .get_mut(id.slot)
            .filter(|s| s.generation == id.generation && s.template.is_some())
    }

    /// The seed of one loaded preset's random choices.
    fn preset_seed(&self, id: PresetId) -> u64 {
        self.config.seed ^ id.slot as u64 ^ id.generation.rotate_left(32)
    }

    /// [`MAX_SIDE`], or the GPU's limit when that is lower.
    fn max_side(&self) -> u32 {
        #[cfg(feature = "gpu")]
        if let Some(gpu) = self.gpu.as_ref() {
            return MAX_SIDE.min(gpu.max_side());
        }
        MAX_SIDE
    }

    fn on_gpu(&self) -> bool {
        #[cfg(feature = "gpu")]
        {
            self.gpu.is_some()
        }
        #[cfg(not(feature = "gpu"))]
        {
            false
        }
    }

    /// Starts a loaded preset. Its init code runs now. In [`ComfortMode::Photosensitive`] every
    /// change is a blend of at least five seconds.
    pub fn switch_to(&mut self, id: PresetId, transition: Transition) -> Result<(), Error> {
        let transition = match (self.config.comfort, transition) {
            (
                ComfortMode::Photosensitive,
                Transition::Blend(s) | Transition::Pattern { seconds: s, .. },
            ) if s.is_finite() => Transition::Blend(s.max(PHOTOSENSITIVE_BLEND_SECONDS)),
            (ComfortMode::Photosensitive, _) => Transition::Blend(PHOTOSENSITIVE_BLEND_SECONDS),
            (_, other) => other,
        };
        let template = self
            .slot(id)
            .and_then(|s| s.template.clone())
            .ok_or(Error::UnknownPreset)?;
        let mut instance = self.instantiate(id, template, self.preset_seed(id))?;
        let inputs = self.inputs();
        instance.init(&inputs, &mut self.shared);
        let current = self.active.replace(instance);
        // During a blend, the preset that is more visible now becomes the one to fade out.
        let old = match (self.fading.take(), current) {
            (Some(fade), Some(current)) if fade.elapsed / fade.total < 0.5 => {
                drop(current);
                Some(fade.old)
            }
            (_, current) => current,
        };
        let (seconds, mask) = match transition {
            Transition::Cut => (0.0, Mask::new(None, false, [0.5; 5])),
            Transition::Blend(seconds) => (seconds, Mask::new(None, false, [0.5; 5])),
            Transition::Pattern {
                pattern,
                seconds,
                inward,
            } => {
                self.transitions += 1;
                let random = pattern_randoms(self.config.seed, self.transitions);
                (seconds, Mask::new(Some(pattern), inward, random))
            }
        };
        self.fading = match old {
            Some(old) if seconds > 0.0 && seconds.is_finite() => {
                if let Some(active) = self.active.as_mut() {
                    // The new preset starts from the old image, so the fade has no black gap.
                    #[cfg(feature = "gpu")]
                    let gpu = self.gpu.as_ref();
                    active.each_half(&mut |half| {
                        half.canvas = old.canvas.clone();
                        #[cfg(feature = "gpu")]
                        if let (Some(run), Some(old_run), Some(gpu)) =
                            (half.gpu.as_mut(), old.gpu.as_ref(), gpu)
                        {
                            run.start_from(gpu, old_run);
                        }
                    });
                }
                Some(Fade {
                    old,
                    elapsed: 0.0,
                    total: seconds,
                    mask,
                })
            }
            _ => None,
        };
        Ok(())
    }

    /// A running copy of a loaded preset, with its GPU side on a GPU engine; `seed` makes
    /// the random numbers of its shaders. A double preset gets its second half as a partner.
    #[cfg_attr(not(feature = "gpu"), allow(clippy::only_used_in_recursion))]
    fn instantiate(
        &self,
        id: PresetId,
        mut template: Template,
        seed: u64,
    ) -> Result<Instance, Error> {
        let partner = template.partner.take();
        let mut instance = Instance::new(id, template, &self.config, self.on_gpu());
        #[cfg(feature = "gpu")]
        if let Some(gpu) = self.gpu.as_ref() {
            let user = instance
                .template
                .picks
                .iter()
                .filter_map(|(sampler, name)| {
                    let copy = self.textures.get(name.as_ref()?)?.gpu.clone()?;
                    Some((sampler.clone(), copy))
                })
                .collect();
            let run = GpuRun::new(
                gpu,
                self.config.width,
                self.config.height,
                instance.template.shaders.clone(),
                seed,
                &instance.template.settings,
                user,
            )?;
            instance.gpu = Some(run);
            let sprites = instance.template.sprites.iter();
            instance.sprite_images = sprites
                .chain(&instance.template.over)
                .map(|sprite| self.textures.get(&sprite.def.image)?.gpu.clone())
                .collect();
        }
        if let Some(partner) = partner {
            let (half, mix) = *partner;
            let half = self.instantiate(id, half, seed ^ SECOND_HALF_SEED)?;
            instance.partner = Some(Box::new(Partner {
                half,
                mask: Mask::new(mix.pattern, mix.inward, mix.random),
                progress: mix.progress,
                colors: Vec::new(),
            }));
        }
        Ok(instance)
    }

    /// Adds audio. `interleaved` holds `channels` samples per frame in `[-1, 1]`.
    pub fn push_pcm(&mut self, interleaved: &[f32], channels: u8, sample_rate: u32) {
        self.audio.push(interleaved, channels, sample_rate);
    }

    /// Changes the image size, from 1 to [`MAX_SIDE`] per side, or to the GPU's limit when
    /// that is lower. The running presets keep their image, scaled to the new size.
    pub fn resize(&mut self, width: u32, height: u32) {
        let side = self.max_side();
        self.config.width = width.clamp(1, side);
        self.config.height = height.clamp(1, side);
        let (w, h) = (self.config.width as usize, self.config.height as usize);
        #[cfg(feature = "gpu")]
        let gpu = self.gpu.as_ref();
        let fading = self.fading.as_mut().map(|fade| &mut fade.old);
        for instance in self.active.iter_mut().chain(fading) {
            instance.each_half(&mut |half| {
                half.size = [w, h];
                #[cfg(feature = "gpu")]
                if let (Some(run), Some(gpu)) = (half.gpu.as_mut(), gpu) {
                    run.resize(gpu, w as u32, h as u32);
                    return;
                }
                half.canvas = half.canvas.resized(w, h);
                half.previous = half.previous.resized(w, h);
            });
        }
    }

    /// Frees a loaded preset. A running copy keeps playing; the id stops working.
    pub fn unload_preset(&mut self, id: PresetId) -> Result<(), Error> {
        let slot = self.slot(id).ok_or(Error::UnknownPreset)?;
        slot.template = None;
        slot.skipped = Vec::new();
        slot.generation += 1;
        Ok(())
    }

    /// The statements that [`Engine::load_preset`] left out of a loaded preset, in file
    /// order; empty for an unknown id.
    pub fn skipped(&self, id: PresetId) -> &[Skipped] {
        self.templates
            .get(id.slot)
            .filter(|s| s.generation == id.generation && s.template.is_some())
            .map_or(&[], |s| &s.skipped)
    }

    /// The preset that is playing, or fading in, now.
    pub fn current_preset(&self) -> Option<PresetId> {
        self.active.as_ref().map(|a| a.id)
    }

    fn inputs(&self) -> Inputs {
        Inputs {
            time: self.sim_time,
            fps: 1.0 / STEP_SECONDS,
            frame: self.steps as f64,
            progress: 0.0,
            levels: self.audio.levels(),
            mesh_x: f64::from(self.config.mesh_x),
            mesh_y: f64::from(self.config.mesh_y),
            pixels_x: f64::from(self.config.width),
            pixels_y: f64::from(self.config.height),
        }
    }

    /// Runs one step and reports whether a running preset ran out of fuel.
    fn step(&mut self) -> bool {
        self.audio.analyze(STEP_SECONDS);
        self.audio.waveform(0, &mut self.left);
        self.audio.waveform(1, &mut self.right);
        let input = StepInput {
            inputs: self.inputs(),
            left: &self.left,
            right: &self.right,
            spectrum: self.audio.spectrum(),
            #[cfg(feature = "gpu")]
            fft_levels: self.audio.fft_levels(),
            #[cfg(feature = "gpu")]
            gpu: self.gpu.as_ref(),
        };
        let mut out_of_fuel = false;
        if let Some(active) = self.active.as_mut() {
            out_of_fuel |= active.step(&input, &mut self.shared);
        }
        if let Some(fade) = self.fading.as_mut() {
            out_of_fuel |= fade.old.step(&input, &mut self.shared);
            fade.elapsed += STEP_SECONDS;
            if fade.elapsed >= fade.total {
                self.fading = None;
            }
        }
        self.steps += 1;
        self.sim_time += STEP_SECONDS;
        out_of_fuel
    }

    /// Fills `colors` with the frame on the CPU.
    fn display(&mut self) {
        match self.active.as_mut() {
            Some(active) => active.display(&mut self.colors),
            None => {
                let pixels = self.config.width as usize * self.config.height as usize;
                self.colors.clear();
                self.colors.resize(pixels, [0.0; 3]);
            }
        }
        if let Some(fade) = self.fading.as_mut() {
            fade.old.display(&mut self.fade_colors);
            let size = [self.config.width as usize, self.config.height as usize];
            let t = (fade.elapsed / fade.total).clamp(0.0, 1.0) as f32;
            fade.mask
                .mix_into(&mut self.colors, &self.fade_colors, size, t);
        }
    }

    /// Fills `colors` with the frame from the GPU: every display pass and mix in one
    /// submit, then one readback. `None` when the presets run on the CPU.
    #[cfg(feature = "gpu")]
    fn present(&mut self) -> Option<()> {
        let (gpu, mixer) = (self.gpu.as_ref()?, self.mixer.as_mut()?);
        let mut encoder = mixer.begin(gpu);
        let mut picture = self.active.as_mut()?.present(gpu, mixer, &mut encoder)?;
        if let Some(fade) = self.fading.as_mut() {
            let under = fade.old.present(gpu, mixer, &mut encoder)?;
            let size = [self.config.width as usize, self.config.height as usize];
            let t = (fade.elapsed / fade.total).clamp(0.0, 1.0) as f32;
            let weight = fade.mask.gpu_weight(gpu, size, t);
            picture = mixer.mix(gpu, &mut encoder, &picture, &under, weight);
        }
        mixer.read(gpu, encoder, &picture, &mut self.colors);
        Some(())
    }

    /// Advances the simulation to `time_seconds` and writes the image as RGBA rows into `rgba`.
    ///
    /// `time_seconds` is the host's clock; only differences between calls matter. A preset whose
    /// code runs out of fuel runs one step per call, so it slows down instead of stalling the host.
    /// Rows start `stride` bytes apart, and each row holds `width * 4` bytes.
    pub fn render_into(
        &mut self,
        time_seconds: f64,
        rgba: &mut [u8],
        stride: usize,
    ) -> Result<FrameInfo, Error> {
        let (w, h) = (self.config.width as usize, self.config.height as usize);
        let needed = stride.checked_mul(h - 1).and_then(|n| n.checked_add(w * 4));
        if stride < w * 4 || needed.is_none_or(|n| rgba.len() < n) {
            return Err(Error::BufferTooSmall);
        }

        let elapsed = match self.last_time {
            Some(last) if time_seconds.is_finite() => (time_seconds - last).max(0.0),
            _ => STEP_SECONDS,
        };
        if time_seconds.is_finite() {
            self.last_time = Some(time_seconds);
        }
        self.backlog = (self.backlog + elapsed).min(STEP_SECONDS * f64::from(MAX_STEPS_PER_RENDER));
        let mut steps = 0;
        while self.backlog >= STEP_SECONDS - 1e-9 {
            self.backlog -= STEP_SECONDS;
            steps += 1;
            if self.step() {
                // A preset that spends all its fuel slows down instead of stalling the host.
                self.backlog = 0.0;
            }
        }

        #[cfg(feature = "gpu")]
        let shown = self.present().is_some();
        #[cfg(not(feature = "gpu"))]
        let shown = false;
        if !shown {
            self.display();
        }
        #[cfg(feature = "gpu")]
        if let Some(gpu) = self.gpu.as_ref() {
            gpu.check().map_err(|e| Error::Gpu(e.0))?;
        }
        let mut flash_limited = false;
        if steps > 0 || self.flash.shown().len() != self.colors.len() {
            flash_limited = self.flash.apply(
                &mut self.colors,
                w,
                h,
                f64::from(steps) * STEP_SECONDS,
                self.config.comfort,
            );
        } else if self.flash.shown().len() == self.colors.len() {
            // No step ran, so the image has not changed: show the frame the limiter let through.
            self.colors.copy_from_slice(self.flash.shown());
        }
        write_rgba(&self.colors, w, rgba, stride);
        Ok(FrameInfo {
            steps,
            flash_limited,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod double;
    mod pattern;
    mod sprites;

    const SIMPLE: &str = "[preset00]\nfDecay=0.9\nzoom=1.02\nfWaveAlpha=1\nnWaveMode=0\n\
        per_frame_1=wave_r = 0.5 + 0.5*sin(time);\nper_pixel_1=rot = rot + rad*0.1;\n";

    fn engine() -> Engine {
        Engine::new(Config {
            width: 64,
            height: 36,
            mesh_x: 16,
            mesh_y: 12,
            ..Config::default()
        })
    }

    fn render(engine: &mut Engine, time: f64) -> Vec<u8> {
        let mut rgba = vec![0u8; 64 * 36 * 4];
        engine.render_into(time, &mut rgba, 64 * 4).unwrap();
        rgba
    }

    fn tone(frames: usize) -> Vec<f32> {
        (0..frames * 2)
            .map(|i| ((i / 2) as f32 * 0.05).sin() * 0.5)
            .collect()
    }

    #[test]
    fn renders_black_before_any_preset() {
        let mut engine = engine();
        let rgba = render(&mut engine, 0.0);
        assert!(rgba.chunks(4).all(|p| p == [0, 0, 0, 255]));
    }

    #[test]
    fn a_running_preset_draws_into_the_buffer() {
        let mut engine = engine();
        let id = engine.load_preset(SIMPLE).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        engine.push_pcm(&tone(2048), 2, 44_100);
        let mut rgba = Vec::new();
        for frame in 0..10 {
            rgba = render(&mut engine, f64::from(frame) / 30.0);
        }
        assert!(rgba.chunks(4).any(|p| p[0] > 0 || p[1] > 0 || p[2] > 0));
    }

    #[test]
    fn a_huge_instanced_shape_leaves_pixel_budget_for_the_shapes_after_it() {
        let text = "[preset00]\nfDecay=0\nfWaveAlpha=0\n\
            shapecode_0_enabled=1\nshapecode_0_num_inst=1024\nshapecode_0_sides=100\n\
            shapecode_0_rad=5\nshapecode_0_r=0\nshapecode_0_a=1\n\
            shapecode_1_enabled=1\nshapecode_1_rad=0.2\nshapecode_1_g=1\nshapecode_1_r=0\n\
            shapecode_1_a=1\nshapecode_1_r2=0\nshapecode_1_g2=1\nshapecode_1_a2=1\n";
        let mut engine = engine();
        let id = engine.load_preset(text).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        let mut rgba = Vec::new();
        for frame in 0..3 {
            rgba = render(&mut engine, f64::from(frame) / 30.0);
        }
        let center = (18 * 64 + 32) * 4;
        assert!(rgba[center + 1] > 200, "{:?}", &rgba[center..center + 4]);
    }

    #[test]
    fn steps_follow_the_clock_not_the_call_rate() {
        let mut engine = engine();
        let id = engine.load_preset(SIMPLE).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        let mut rgba = vec![0u8; 64 * 36 * 4];
        let first = engine.render_into(10.0, &mut rgba, 256).unwrap();
        assert_eq!(first.steps, 1);
        // Calls at 240 Hz run a step only every fourth call.
        let steps: u32 = (1..=12)
            .map(|i| {
                engine
                    .render_into(10.0 + f64::from(i) / 240.0, &mut rgba, 256)
                    .unwrap()
                    .steps
            })
            .sum();
        assert_eq!(steps, 3);
        // A long pause runs at most MAX_STEPS_PER_RENDER steps.
        assert_eq!(
            engine.render_into(100.0, &mut rgba, 256).unwrap().steps,
            MAX_STEPS_PER_RENDER
        );
    }

    #[test]
    fn a_preset_that_runs_out_of_fuel_runs_one_step_per_call() {
        let mut engine = engine();
        let id = engine
            .load_preset("per_frame_1=loop(1048576, loop(1048576, x = x + 1));\n")
            .unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        let mut rgba = vec![0u8; 64 * 36 * 4];
        engine.render_into(0.0, &mut rgba, 256).unwrap();
        assert_eq!(engine.render_into(100.0, &mut rgba, 256).unwrap().steps, 1);
        assert_eq!(engine.render_into(200.0, &mut rgba, 256).unwrap().steps, 1);
    }

    #[test]
    fn the_same_seed_and_input_give_the_same_image() {
        let run = || {
            let mut engine = engine();
            let id = engine
                .load_preset("per_frame_1=wave_r = rand(100)/100;\nfWaveAlpha=1\n")
                .unwrap();
            engine.switch_to(id, Transition::Cut).unwrap();
            engine.push_pcm(&tone(1024), 2, 44_100);
            (0..5)
                .map(|f| render(&mut engine, f64::from(f) / 30.0))
                .last()
                .unwrap()
        };
        assert_eq!(run(), run());
    }

    /// The block and code of each statement that loading `text` leaves out.
    fn skips(text: &str) -> Vec<(String, String)> {
        let mut engine = engine();
        let id = engine.load_preset(text).unwrap();
        let skipped = engine.skipped(id);
        skipped
            .iter()
            .map(|s| (s.block.clone(), s.text.clone()))
            .collect()
    }

    #[test]
    fn a_preset_that_splits_a_name_over_two_lines_loads_without_a_skip() {
        let split = "[preset00]\nper_frame_1=wave_r = 0.5 + 0.5*sin(ti\nper_frame_2=me);\n";
        assert!(skips(split).is_empty());
        let commented = split.replace("per_frame_2=", "per_frame_2=\\\\note\nper_frame_3=");
        assert!(skips(&commented).is_empty());
        let elsewhere = format!("{split}per_pixel_1=zoom = (;\n");
        assert_eq!(
            skips(&elsewhere),
            [("per_pixel".to_string(), "zoom = (;".to_string())]
        );
    }

    #[test]
    fn a_preset_with_slips_in_its_code_loads_and_skips_only_the_bad_statements() {
        for (code, count) in [
            ("per_pixel_1=q2=below(rad,.-53);", 0),
            ("per_pixel_1=zoom=zoom+.10*sin(rad+.+15.15);", 0),
            (
                "shapecode_0_enabled=1\nshape_0_per_frame1=additive=above(sin(time*200),0.99l);",
                0,
            ),
            (
                "shapecode_0_enabled=1\nshape_0_per_frame1=x=if(_aboeq(rand(2),1),1,-1);",
                0,
            ),
            (
                "per_pixel_1=zoom=1.01;\nper_pixel_2=\\\\rot=sin(rot*10);",
                0,
            ),
            (
                "per_frame_1=gamma=1 + bass*bass_att\nper_frame_2=zoom=1.01;",
                0,
            ),
            ("per_frame_1=zoom = 1.01 @ 2;\nper_frame_2=rot = 0.1;", 1),
            ("per_frame_1=x = sin(1;\nper_frame_2=zoom=1.01;", 1),
            ("per_frame_init_1=q1=1;\nper_frame_init_2=per_frame_1=", 1),
            (
                "per_frame_1=y=if(equal(frame%20,0), 0 = 0.01*rand(100), y);",
                0,
            ),
            ("per_frame_1=x=bnot(schange) * blank;; * (fastpace);;", 1),
            ("wavecode_1_enabled=1\nwave_1_per_point1=x = (;", 1),
            ("wavecode_2_enabled=0\nwave_2_per_point1=x = (;", 0),
        ] {
            assert_eq!(
                skips(&format!("[preset00]\n{code}\n")).len(),
                count,
                "{code}"
            );
        }
        assert_eq!(
            skips("wavecode_1_enabled=1\nwave_1_per_point1=x = (;\n"),
            [("wave_1_per_point".to_string(), "x = (;".to_string())]
        );
    }

    #[test]
    fn shader_presets_are_rejected_unless_allowed() {
        let text = "zoom=1\nwarp_1=`shader_body { ret = 1; }\n";
        assert_eq!(engine().load_preset(text).unwrap_err(), Error::NeedsShaders);
        let mut lenient = Engine::new(Config {
            allow_shader_presets: true,
            ..Config::default()
        });
        assert!(lenient.load_preset(text).is_ok());
    }

    #[test]
    fn the_needs_shaders_message_points_to_the_gpu_engine() {
        let message = Error::NeedsShaders.to_string();
        assert!(message.contains("Engine::with_gpu"), "{message}");
    }

    #[test]
    fn a_preset_too_large_is_refused_also_when_sprite_blocks_make_up_the_excess() {
        let block = "[SPRITE1_BEGIN]\nSpriteName=a.png\n[SPRITE1_END]\n";
        let text = format!(
            "[preset00]\nzoom=1\n{}",
            block.repeat(MAX_PRESET_BYTES / block.len() + 1)
        );
        assert!(matches!(
            engine().load_preset(&text),
            Err(Error::Parse(ParseError::TooLarge))
        ));
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn a_sprite_that_runs_out_of_fuel_runs_one_step_per_call() {
        let Some(mut engine) = gpu_engine(Config {
            width: 64,
            height: 36,
            ..Config::default()
        }) else {
            return;
        };
        engine.set_texture_names(["dot".to_string()]);
        let id = engine
            .load_preset(
                "[preset00]\nzoom=1\n[SPRITE1_BEGIN]\nSpriteName=dot.png\n\
                 code_1=loop(1048576, loop(1048576, x = x + 1));\n[SPRITE1_END]\n",
            )
            .unwrap();
        let dot = crate::TextureImage::new(1, 1, vec![255; 4]).unwrap();
        engine.add_texture("dot", dot).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        let mut rgba = vec![0u8; 64 * 36 * 4];
        engine.render_into(0.0, &mut rgba, 256).unwrap();
        assert_eq!(engine.render_into(100.0, &mut rgba, 256).unwrap().steps, 1);
    }

    #[cfg(feature = "gpu")]
    fn gpu_engine(config: Config) -> Option<Engine> {
        match Engine::with_gpu(config) {
            Ok(engine) => Some(engine),
            Err(e) => {
                eprintln!("skipping: no GPU adapter ({e})");
                None
            }
        }
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn a_gpu_engine_that_allows_shader_presets_plays_untranslatable_ones_without_shaders() {
        let Some(mut engine) = gpu_engine(Config {
            width: 64,
            height: 36,
            allow_shader_presets: true,
            ..Config::default()
        }) else {
            return;
        };
        let broken = "[preset00]\nwarp_1=`shader_body { ret = nothing_here; }\n";
        let id = engine.load_preset(broken).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        render(&mut engine, 0.0);
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn a_lost_device_fails_render_into_also_after_a_resize() {
        let Some(mut engine) = gpu_engine(Config {
            width: 64,
            height: 36,
            ..Config::default()
        }) else {
            return;
        };
        let id = engine.load_preset(SIMPLE).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        render(&mut engine, 0.0);
        engine.gpu.as_ref().unwrap().destroy_device();
        let mut rgba = vec![0u8; 64 * 36 * 4];
        let result = engine.render_into(0.1, &mut rgba, 64 * 4);
        assert!(matches!(result, Err(Error::Gpu(_))), "{result:?}");
        engine.resize(16, 8);
        let result = engine.render_into(0.2, &mut rgba, 16 * 4);
        assert!(matches!(result, Err(Error::Gpu(_))), "{result:?}");
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn a_blend_on_the_gpu_starts_the_new_preset_from_the_old_image() {
        let Some(mut engine) = gpu_engine(Config {
            width: 32,
            height: 16,
            ..Config::default()
        }) else {
            return;
        };
        let keep = "comp_1=`shader_body { ret = tex2D(sampler_main, uv).xyz; }\n";
        let white = engine
            .load_preset(&format!(
                "[preset00]\nwarp_1=`shader_body {{ ret = 1; }}\n{keep}"
            ))
            .unwrap();
        let next = engine
            .load_preset(&format!(
                "[preset00]\nwarp_1=`shader_body {{ ret = tex2D(sampler_main, uv).xyz; }}\n{keep}"
            ))
            .unwrap();
        engine.switch_to(white, Transition::Cut).unwrap();
        render(&mut engine, 0.0);
        render(&mut engine, 0.1);
        engine.switch_to(next, Transition::Blend(1.0)).unwrap();
        let (gpu, mixer) = (engine.gpu.as_ref().unwrap(), engine.mixer.as_mut().unwrap());
        let mut encoder = mixer.begin(gpu);
        let active = engine.active.as_mut().unwrap();
        let picture = active.present(gpu, mixer, &mut encoder).unwrap();
        let mut colors = Vec::new();
        mixer.read(gpu, encoder, &picture, &mut colors);
        assert!(colors.iter().all(|c| c[0] > 0.9), "{:?}", &colors[..1]);
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn a_fade_on_the_gpu_mixes_the_two_presets_by_its_progress() {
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
        let white = engine.load_preset(&flat(1)).unwrap();
        let black = engine.load_preset(&flat(0)).unwrap();
        engine.switch_to(white, Transition::Cut).unwrap();
        render(&mut engine, 0.0);
        engine.switch_to(black, Transition::Blend(1.0)).unwrap();
        // 15 of the 60 steps of the fade: black shows by a quarter.
        let mut rgba = Vec::new();
        for step in 1..=15 {
            rgba = render(&mut engine, f64::from(step) * STEP_SECONDS);
        }
        let odd: Vec<_> = rgba
            .chunks(4)
            .enumerate()
            .filter(|(_, p)| p[0].abs_diff(191) > 2)
            .take(6)
            .collect();
        assert!(odd.is_empty(), "{odd:?}");
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn gpu_presets_keep_no_cpu_image_but_draw_at_the_full_size() {
        let Some(mut engine) = gpu_engine(Config {
            width: 64,
            height: 36,
            ..Config::default()
        }) else {
            return;
        };
        let a = engine.load_preset(SIMPLE).unwrap();
        let b = engine.load_preset("zoom=1\n").unwrap();
        engine.switch_to(a, Transition::Cut).unwrap();
        render(&mut engine, 0.0);
        engine.switch_to(b, Transition::Blend(1.0)).unwrap();
        engine.resize(80, 40);
        let mut rgba = vec![0u8; 80 * 40 * 4];
        engine.render_into(1.0 / 30.0, &mut rgba, 80 * 4).unwrap();
        let fading = engine.fading.as_ref().map(|fade| &fade.old);
        for instance in engine.active.iter().chain(fading) {
            for canvas in [&instance.canvas, &instance.previous] {
                assert_eq!(canvas.pixels().len(), 1);
            }
            assert_eq!((instance.draw.width(), instance.draw.height()), (80, 40));
        }
    }

    #[test]
    fn errors_name_the_problem() {
        let mut engine = engine();
        assert_eq!(
            engine.load_preset("").unwrap_err(),
            Error::Parse(ParseError::Empty)
        );
        assert_eq!(
            engine
                .switch_to(
                    PresetId {
                        slot: 99,
                        generation: 0
                    },
                    Transition::Cut
                )
                .unwrap_err(),
            Error::UnknownPreset
        );
    }

    #[test]
    fn a_small_buffer_is_an_error() {
        let mut engine = engine();
        let mut small = vec![0u8; 10];
        assert_eq!(
            engine.render_into(0.0, &mut small, 256).unwrap_err(),
            Error::BufferTooSmall
        );
        let mut rgba = vec![0u8; 64 * 36 * 4];
        assert_eq!(
            engine.render_into(0.0, &mut rgba, 100).unwrap_err(),
            Error::BufferTooSmall
        );
    }

    #[test]
    fn a_wider_stride_leaves_the_padding_alone() {
        let mut engine = engine();
        let stride = 64 * 4 + 8;
        let mut rgba = vec![9u8; stride * 36];
        engine.render_into(0.0, &mut rgba, stride).unwrap();
        assert_eq!(&rgba[64 * 4..stride], &[9; 8]);
    }

    #[test]
    fn a_blend_fades_and_then_ends() {
        let mut engine = engine();
        let a = engine.load_preset(SIMPLE).unwrap();
        let b = engine.load_preset("fDecay=0.5\nfWaveAlpha=0\n").unwrap();
        engine.switch_to(a, Transition::Cut).unwrap();
        for f in 0..5 {
            render(&mut engine, f64::from(f) / 30.0);
        }
        engine.switch_to(b, Transition::Blend(0.5)).unwrap();
        assert!(engine.fading.is_some());
        for f in 5..30 {
            render(&mut engine, f64::from(f) / 30.0);
        }
        assert!(engine.fading.is_none());
    }

    #[test]
    fn resize_changes_the_image_size() {
        let mut engine = engine();
        let id = engine.load_preset(SIMPLE).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        engine.resize(10, 5);
        let mut rgba = vec![0u8; 10 * 5 * 4];
        assert!(engine.render_into(0.0, &mut rgba, 40).is_ok());
    }

    #[test]
    fn photosensitive_mode_turns_cuts_into_slow_blends() {
        let mut engine = Engine::new(Config {
            width: 64,
            height: 36,
            mesh_x: 16,
            mesh_y: 12,
            comfort: ComfortMode::Photosensitive,
            ..Config::default()
        });
        let first = engine.load_preset("zoom=1.3\nrot=2\n").unwrap();
        let other = engine.load_preset("zoom=1\n").unwrap();
        engine.switch_to(first, Transition::Cut).unwrap();
        engine.switch_to(other, Transition::Cut).unwrap();
        assert!(
            matches!(engine.fading, Some(Fade { total, .. }) if total >= PHOTOSENSITIVE_BLEND_SECONDS)
        );
    }

    #[test]
    fn comfort_off_is_the_default_and_keeps_cuts() {
        let mut engine = engine();
        assert_eq!(engine.config().comfort, ComfortMode::Off);
        let first = engine.load_preset("zoom=1.3\n").unwrap();
        let other = engine.load_preset("zoom=1\n").unwrap();
        engine.switch_to(first, Transition::Cut).unwrap();
        engine.switch_to(other, Transition::Cut).unwrap();
        assert!(engine.fading.is_none());
    }

    #[test]
    fn a_huge_stride_is_an_error_not_an_overflow() {
        let mut engine = engine();
        let mut rgba = vec![0u8; 64 * 36 * 4];
        assert_eq!(
            engine
                .render_into(0.0, &mut rgba, usize::MAX / 2)
                .unwrap_err(),
            Error::BufferTooSmall
        );
    }

    #[test]
    fn sizes_are_limited() {
        let mut engine = Engine::new(Config {
            width: u32::MAX,
            height: 0,
            ..Config::default()
        });
        assert_eq!(
            (engine.config().width, engine.config().height),
            (MAX_SIDE, 1)
        );
        engine.resize(0, u32::MAX);
        assert_eq!(
            (engine.config().width, engine.config().height),
            (1, MAX_SIDE)
        );
    }

    #[test]
    fn resize_keeps_the_image() {
        let mut engine = engine();
        let id = engine.load_preset(SIMPLE).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        engine.push_pcm(&tone(2048), 2, 44_100);
        for frame in 0..10 {
            render(&mut engine, f64::from(frame) / 30.0);
        }
        engine.resize(32, 18);
        let mut rgba = vec![0u8; 32 * 18 * 4];
        engine.render_into(10.0 / 30.0, &mut rgba, 32 * 4).unwrap();
        assert!(rgba.chunks(4).any(|p| p[0] > 0 || p[1] > 0 || p[2] > 0));
    }

    #[test]
    fn unloaded_presets_cannot_start_but_running_ones_continue() {
        let mut engine = engine();
        let id = engine.load_preset(SIMPLE).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        engine.unload_preset(id).unwrap();
        assert_eq!(engine.unload_preset(id).unwrap_err(), Error::UnknownPreset);
        assert_eq!(
            engine.switch_to(id, Transition::Cut).unwrap_err(),
            Error::UnknownPreset
        );
        assert_eq!(engine.current_preset(), Some(id));
        render(&mut engine, 0.0);
    }

    #[test]
    fn unloading_frees_the_slot_for_the_next_preset_and_the_old_id_stays_dead() {
        let mut engine = engine();
        let first = engine.load_preset(SIMPLE).unwrap();
        engine.unload_preset(first).unwrap();
        for _ in 0..100 {
            let id = engine.load_preset(SIMPLE).unwrap();
            engine.unload_preset(id).unwrap();
        }
        assert_eq!(engine.templates.len(), 1);
        let reused = engine.load_preset(SIMPLE).unwrap();
        assert_ne!(reused, first);
        assert_eq!(
            engine.switch_to(first, Transition::Cut).unwrap_err(),
            Error::UnknownPreset
        );
        assert_eq!(
            engine.unload_preset(first).unwrap_err(),
            Error::UnknownPreset
        );
        engine.switch_to(reused, Transition::Cut).unwrap();
    }

    #[test]
    fn switching_early_in_a_blend_keeps_fading_out_the_visible_preset() {
        let mut engine = engine();
        let a = engine.load_preset(SIMPLE).unwrap();
        let b = engine.load_preset("zoom=1\n").unwrap();
        let c = engine.load_preset("zoom=1.01\n").unwrap();
        engine.switch_to(a, Transition::Cut).unwrap();
        engine.switch_to(b, Transition::Blend(2.0)).unwrap();
        render(&mut engine, 0.0);
        engine.switch_to(c, Transition::Blend(2.0)).unwrap();
        assert_eq!(engine.current_preset(), Some(c));
        assert!(matches!(engine.fading, Some(Fade { ref old, .. }) if old.id == a));
    }

    #[test]
    fn non_finite_times_do_not_break_the_clock() {
        let mut engine = engine();
        let mut rgba = vec![0u8; 64 * 36 * 4];
        engine.render_into(f64::NAN, &mut rgba, 256).unwrap();
        engine.render_into(f64::INFINITY, &mut rgba, 256).unwrap();
        assert!(engine.render_into(1.0, &mut rgba, 256).unwrap().steps <= MAX_STEPS_PER_RENDER);
    }
}
