//! A running preset on the GPU: its translated shaders, its per-frame shader values
//! and its [`Surface`].

use std::collections::HashMap;

use wgslift::SamplerDim;
use wgslift::reflection::UniformBuffer;

use crate::audio::{FftSmoothing, Levels};
use crate::draw::DrawList;
use crate::engine::{Error, STEP_SECONDS};
use crate::equations::Q_COUNT;
use crate::gpu::{
    Gpu, NoiseTexture, Picture, Program, ProgramTexture, Source, SpriteQuad, Surface,
};
use crate::preset::Preset;
use crate::shader::{
    self, FrameValues, NoiseKind, ShaderClock, Stage, TextureKind, Translated, write_uniforms,
};
use crate::vars::{FrameParams, Settings};
use crate::warp::Mesh;

/// The entry point name of every translated preset shader.
const ENTRY: &str = "shader_body";

/// A preset shader ready for the GPU, with the layout of its uniforms.
#[derive(Debug, Clone)]
struct Shader {
    program: Program,
    uniforms: Option<UniformBuffer>,
}

/// The warp and comp shaders of a preset; `None` uses the built-in shader.
#[derive(Debug, Clone, Default)]
pub(crate) struct Shaders {
    warp: Option<Shader>,
    comp: Option<Shader>,
}

impl Shaders {
    /// Translates the preset's shader text. An empty shader keeps the built-in one.
    pub(crate) fn translate(preset: &Preset) -> Result<Shaders, Error> {
        let one = |stage: Stage, text: &str| -> Result<Option<Shader>, Error> {
            if text.trim().is_empty() {
                return Ok(None);
            }
            let translated = shader::translate(stage, text).map_err(|e| Error::Shader(e.0))?;
            Ok(Some(Shader::from(translated)))
        };
        Ok(Shaders {
            warp: one(Stage::Warp, &preset.warp_shader)?,
            comp: one(Stage::Comp, &preset.comp_shader)?,
        })
    }

    /// The disk textures the shaders sample in 2D, by sampler name, each once.
    pub(crate) fn user_textures(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for t in [&self.warp, &self.comp]
            .into_iter()
            .flatten()
            .flat_map(|s| &s.program.textures)
        {
            if let Source::User(name) = &t.source
                && t.dims == 2
                && !names.contains(name)
            {
                names.push(name.clone());
            }
        }
        names
    }
}

impl From<Translated> for Shader {
    fn from(t: Translated) -> Shader {
        let textures = t
            .reflection
            .textures
            .iter()
            .zip(&t.textures)
            .map(|(binding, use_)| ProgramTexture {
                texture_binding: binding.texture_binding,
                sampler_binding: binding.sampler_binding,
                source: match &use_.kind {
                    TextureKind::Main => Source::Main,
                    TextureKind::Blur(n) => Source::Blur(*n),
                    TextureKind::Noise(kind) => Source::Noise(noise(*kind)),
                    TextureKind::Spectrum => Source::Spectrum,
                    TextureKind::User(name) => Source::User(name.clone()),
                },
                filter: use_.filter,
                wrap: use_.wrap,
                dims: if binding.dim == SamplerDim::D3 { 3 } else { 2 },
            })
            .collect();
        let uniforms = t.reflection.uniform_buffer;
        Shader {
            program: Program {
                wgsl: t.wgsl,
                entry: ENTRY.to_string(),
                uniform: uniforms.as_ref().map(|u| (u.binding, u.size)),
                textures,
            },
            uniforms,
        }
    }
}

fn noise(kind: NoiseKind) -> NoiseTexture {
    match kind {
        NoiseKind::Lq => NoiseTexture::Lq,
        NoiseKind::LqLite => NoiseTexture::LqLite,
        NoiseKind::Mq => NoiseTexture::Mq,
        NoiseKind::Hq => NoiseTexture::Hq,
        NoiseKind::VolLq => NoiseTexture::VolLq,
        NoiseKind::VolHq => NoiseTexture::VolHq,
    }
}

/// What one step gives the GPU besides the mesh and the draw list.
pub(crate) struct GpuStep<'a> {
    pub(crate) params: &'a FrameParams,
    pub(crate) levels: Levels,
    pub(crate) q: &'a [f64; Q_COUNT],
    /// The `get_fft` levels of this step before smoothing.
    pub(crate) fft_levels: &'a [f32],
    /// The sprites to draw into the preset's image in this step.
    pub(crate) sprites: &'a [SpriteQuad],
}

/// A preset running on the GPU.
pub(crate) struct GpuRun {
    surface: Surface,
    shaders: Shaders,
    clock: ShaderClock,
    /// Smooths the `get_fft` levels, when a shader samples them.
    fft: Option<FftSmoothing>,
    values: FrameValues,
    warp_bytes: Vec<u8>,
    comp_bytes: Vec<u8>,
    /// Steps since the preset started; shader `time` counts from the start of the preset.
    steps: u64,
    size: [u32; 2],
    /// Width and height of the bound disk textures by sampler name, for `texsize_<name>`.
    user_sizes: HashMap<String, [f32; 2]>,
}

impl GpuRun {
    pub(crate) fn new(
        gpu: &Gpu,
        width: u32,
        height: u32,
        shaders: Shaders,
        seed: u64,
        settings: &Settings,
        user: HashMap<String, (wgpu::TextureView, [u32; 2])>,
    ) -> Result<GpuRun, Error> {
        let program = |s: &Option<Shader>| s.as_ref().map(|s| s.program.clone());
        let mut surface = Surface::new(
            gpu,
            width,
            height,
            program(&shaders.warp),
            program(&shaders.comp),
        )
        .map_err(|e| Error::Gpu(e.0))?;
        let user_sizes = user
            .iter()
            .map(|(name, (_, [w, h]))| (name.clone(), [*w as f32, *h as f32]))
            .collect();
        if !user.is_empty() {
            let views = user.into_iter().map(|(name, (view, _))| (name, view));
            surface
                .set_user_textures(gpu, views.collect())
                .map_err(|e| Error::Gpu(e.0))?;
        }
        Ok(GpuRun {
            user_sizes,
            fft: surface
                .samples_spectrum()
                .then(|| FftSmoothing::new(settings.fft_attack, settings.fft_decay)),
            surface,
            shaders,
            clock: ShaderClock::new(seed),
            values: FrameValues::default(),
            warp_bytes: Vec::new(),
            comp_bytes: Vec::new(),
            steps: 0,
            size: [width, height],
        })
    }

    /// A failed resize keeps the old size and marks the device unusable.
    pub(crate) fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        match self.surface.resize(gpu, width, height) {
            Ok(()) => self.size = [width, height],
            Err(e) => gpu.record(e),
        }
    }

    /// Starts from the current image of `old`; a failure marks the device unusable.
    pub(crate) fn start_from(&mut self, gpu: &Gpu, old: &GpuRun) {
        if let Err(e) = self.surface.start_from(gpu, &old.surface) {
            gpu.record(e);
        }
    }

    /// One simulation step: the shader values, then warp, draw list and blur.
    pub(crate) fn step(&mut self, gpu: &Gpu, mesh: &Mesh, draw: &DrawList, input: &GpuStep<'_>) {
        self.fill_values(input);
        let [w, h] = self.size.map(|s| s as f32);
        let size_of = |name: &str| -> [f32; 2] {
            match name {
                "blur1" => [w / 2.0, h / 2.0],
                "blur2" => [w / 4.0, h / 4.0],
                "blur3" => [w / 8.0, h / 8.0],
                _ => self.user_sizes.get(name).copied().unwrap_or([1.0, 1.0]),
            }
        };
        for (shader, bytes) in [
            (&self.shaders.warp, &mut self.warp_bytes),
            (&self.shaders.comp, &mut self.comp_bytes),
        ] {
            if let Some(buffer) = shader.as_ref().and_then(|s| s.uniforms.as_ref()) {
                write_uniforms(buffer, &self.values, &size_of, bytes);
            }
        }
        if let Some(fft) = self.fft.as_mut() {
            fft.update(input.fft_levels);
            self.surface.write_spectrum(gpu, fft.values());
        }
        let ranges = std::array::from_fn(|n| [self.values.blur_min[n], self.values.blur_max[n]]);
        self.surface.sprites.clear();
        self.surface.sprites.extend_from_slice(input.sprites);
        self.surface
            .step(gpu, mesh, input.params, draw, &self.warp_bytes, ranges);
        self.steps += 1;
    }

    /// Adds the display pass to `encoder`, with `sprites` over it, and gives the picture
    /// it draws.
    pub(crate) fn present(
        &mut self,
        gpu: &Gpu,
        params: &FrameParams,
        sprites: &[SpriteQuad],
        encoder: &mut wgpu::CommandEncoder,
    ) -> Picture {
        self.surface
            .present(gpu, params, &self.comp_bytes, sprites, encoder)
    }

    fn fill_values(&mut self, input: &GpuStep<'_>) {
        let time = self.steps as f64 * STEP_SECONDS;
        let v = &mut self.values;
        self.clock.fill(time as f32, self.steps, v);
        let l = input.levels;
        v.time = time as f32;
        v.fps = (1.0 / STEP_SECONDS) as f32;
        v.frame = self.steps as f32;
        v.progress = 0.0;
        v.bass = l.bass as f32;
        v.mid = l.mid as f32;
        v.treb = l.treb as f32;
        v.vol = ((l.bass + l.mid + l.treb) / 3.0) as f32;
        v.bass_att = l.bass_att as f32;
        v.mid_att = l.mid_att as f32;
        v.treb_att = l.treb_att as f32;
        v.vol_att = ((l.bass_att + l.mid_att + l.treb_att) / 3.0) as f32;
        v.q = std::array::from_fn(|i| input.q[i] as f32);
        let [w, h] = self.size.map(|s| s as f32);
        v.texsize = [w, h, 1.0 / w, 1.0 / h];
        // Multiplies UVs so that a square image fills the screen without stretching.
        let m = w.max(h);
        v.aspect = [w / m, h / m, m / w, m / h];
        v.blur_min = [0.0; 3];
        v.blur_max = [1.0; 3];
    }
}

impl std::fmt::Debug for GpuRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuRun")
            .field("size", &self.size)
            .field("steps", &self.steps)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use crate::{Config, Engine, Error, Transition};

    const SHADER_PRESET: &str = "[preset00]\nfDecay=0.98\nzoom=1.01\nfWaveAlpha=1\nnWaveMode=2\n\
        per_frame_1=q1 = 0.5 + 0.5*sin(time);\n\
        warp_1=`shader_body {\n\
        warp_2=`ret = tex2D(sampler_main, uv).xyz * 0.97;\n\
        warp_3=`ret += tex2D(sampler_noise_lq, uv_orig).xyz * 0.02;\n\
        warp_4=`}\n\
        comp_1=`shader_body {\n\
        comp_2=`ret = tex2D(sampler_main, uv).xyz + GetBlur1(uv) * 0.5;\n\
        comp_3=`ret *= float3(q1, 1, 1) * hue_shader + 0.2;\n\
        comp_4=`}\n";

    fn gpu_engine() -> Option<Engine> {
        let config = Config {
            width: 64,
            height: 36,
            ..Config::default()
        };
        match Engine::with_gpu(config) {
            Ok(engine) => Some(engine),
            Err(e) => {
                eprintln!("skipping: no GPU adapter ({e})");
                None
            }
        }
    }

    #[test]
    fn a_gpu_engine_plays_a_preset_with_warp_and_comp_shaders() {
        let Some(mut engine) = gpu_engine() else {
            return;
        };
        let id = engine.load_preset(SHADER_PRESET).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        let mut rgba = vec![0u8; 64 * 36 * 4];
        for frame in 0..20 {
            let samples: Vec<f32> = (0..2940)
                .map(|k| ((frame * 1470 + k / 2) as f32 * 0.03).sin() * 0.6)
                .collect();
            engine.push_pcm(&samples, 2, 44_100);
            engine
                .render_into(f64::from(frame) / 30.0, &mut rgba, 64 * 4)
                .unwrap();
        }
        let lit = rgba
            .chunks(4)
            .filter(|p| p[0] > 10 || p[1] > 10 || p[2] > 10)
            .count();
        assert!(lit > 64 * 36 / 2, "only {lit} pixels lit");
    }

    /// The centre pixel after `frames` frames of a 440 Hz tone, 30 frames per second.
    fn fft_pixel(engine: &mut Engine, attack: f64, amplitude: f32, frames: usize) -> [u8; 3] {
        let preset = format!(
            "[preset00]\nFFTAttack={attack}\nFFTDecay=0.7\n\
             comp_1=`shader_body {{ ret = float3(get_fft_hz(440.0), get_fft_hz(4000.0), get_fft(0.0)); }}\n"
        );
        let id = engine.load_preset(&preset).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        let mut rgba = vec![0u8; 64 * 36 * 4];
        for frame in 0..frames {
            let samples: Vec<f32> = (frame * 1470..(frame + 1) * 1470)
                .flat_map(|i| {
                    let v = amplitude * (std::f32::consts::TAU * 440.0 * i as f32 / 44_100.0).sin();
                    [v, v]
                })
                .collect();
            engine.push_pcm(&samples, 2, 44_100);
            engine
                .render_into(frame as f64 / 30.0, &mut rgba, 64 * 4)
                .unwrap();
        }
        let at = (18 * 64 + 32) * 4;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    }

    #[test]
    fn get_fft_and_get_fft_hz_follow_the_music_on_the_gpu() {
        let Some(mut engine) = gpu_engine() else {
            return;
        };
        let [at_440, at_4k, _] = fft_pixel(&mut engine, 0.5, 0.5, 30);
        assert!(at_440 > 120 && at_4k < 20, "440 Hz {at_440}, 4 kHz {at_4k}");
        let Some(mut quiet) = gpu_engine() else {
            return;
        };
        assert_eq!(fft_pixel(&mut quiet, 0.5, 0.0, 30), [0, 0, 0]);
    }

    #[test]
    fn fft_attack_from_the_preset_slows_the_rise_on_the_gpu() {
        let (Some(mut fast), Some(mut slow)) = (gpu_engine(), gpu_engine()) else {
            return;
        };
        let quick = fft_pixel(&mut fast, 0.0, 0.5, 2)[0];
        let lagging = fft_pixel(&mut slow, 0.95, 0.5, 2)[0];
        assert!(
            quick > lagging + 40,
            "attack 0 {quick}, attack 0.95 {lagging}"
        );
    }

    #[test]
    fn a_shader_that_does_not_translate_names_the_problem() {
        let Some(mut engine) = gpu_engine() else {
            return;
        };
        let broken = "[preset00]\nwarp_1=`shader_body { ret = nothing_here; }\n";
        assert!(
            matches!(engine.load_preset(broken), Err(Error::Shader(m)) if m.contains("nothing_here"))
        );
    }

    #[test]
    fn milkdrop_1_presets_run_on_the_gpu_with_the_built_in_shaders() {
        let Some(mut engine) = gpu_engine() else {
            return;
        };
        let id = engine.load_preset(crate::presets::ALL[0].text).unwrap();
        engine.switch_to(id, Transition::Blend(1.0)).unwrap();
        let mut rgba = vec![0u8; 64 * 36 * 4];
        for frame in 0..10 {
            engine
                .render_into(f64::from(frame) / 30.0, &mut rgba, 64 * 4)
                .unwrap();
        }
        engine.resize(80, 40);
        let mut bigger = vec![0u8; 80 * 40 * 4];
        engine.render_into(1.0, &mut bigger, 80 * 4).unwrap();
    }

    #[test]
    fn a_shader_loop_that_never_ends_still_renders_a_frame() {
        let Some(mut engine) = gpu_engine() else {
            return;
        };
        let endless = "[preset00]\n\
            warp_1=`shader_body { float i = 0; while (i < 1) { i = i * 1; } ret = 0.5; }\n\
            comp_1=`shader_body { for (;;) { ret += 0.001; } }\n";
        let id = engine.load_preset(endless).unwrap();
        engine.switch_to(id, Transition::Cut).unwrap();
        let mut rgba = vec![0u8; 64 * 36 * 4];
        engine.render_into(0.0, &mut rgba, 64 * 4).unwrap();
        assert!(rgba.chunks(4).all(|p| p[0] > 200), "{:?}", &rgba[..4]);
    }
}
