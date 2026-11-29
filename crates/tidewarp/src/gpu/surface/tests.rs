use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use super::*;
use crate::canvas::Canvas;
use crate::composite::composite;
use crate::draw::Prim;
use crate::equations::{Inputs, PresetCode, Shared};
use crate::gpu::{Mixer, NoiseTexture};
use crate::preset::Preset;
use crate::raster::Paint;
use crate::warp::WarpClock;

const NO_BLUR: [[f32; 2]; 3] = [[0.0, 1.0]; 3];
const WHITE: Paint = Paint {
    color: [1.0; 3],
    alpha: 1.0,
    additive: false,
};

/// The shared device with a lock that the test holds to its end, or `None` with a note when
/// the machine has no GPU adapter. The tests take turns: on a shared device, the poll of
/// another thread can run the map callback of a readback after this thread's poll returns.
fn gpu() -> Option<(MutexGuard<'static, ()>, &'static Gpu)> {
    static GPU: OnceLock<Result<Gpu, GpuError>> = OnceLock::new();
    static TURN: Mutex<()> = Mutex::new(());
    match GPU.get_or_init(|| Gpu::new(7)) {
        Ok(gpu) => {
            eprintln!("GPU test on {}", gpu.adapter_name());
            Some((TURN.lock().unwrap_or_else(PoisonError::into_inner), gpu))
        }
        Err(e) => {
            eprintln!("skipping a GPU test: {e}");
            None
        }
    }
}

fn params(text: &str) -> FrameParams {
    FrameParams::from_preset(&Preset::parse(text).unwrap())
}

fn rect(list: &mut DrawList, [x0, y0, x1, y1]: [f32; 4], paint: Paint) {
    for corners in [
        [[x0, y0], [x1, y0], [x1, y1]],
        [[x0, y0], [x1, y1], [x0, y1]],
    ] {
        list.push(Prim::Triangle {
            corners,
            paints: [paint; 3],
            uvs: None,
        });
    }
}

fn composited(gpu: &Gpu, surface: &mut Surface, params: &FrameParams, uniforms: &[u8]) -> Vec<Rgb> {
    read_with(&mut Mixer::new(gpu), gpu, surface, params, uniforms)
}

/// The display pass, read back through a mixer made earlier.
fn read_with(
    mixer: &mut Mixer,
    gpu: &Gpu,
    surface: &mut Surface,
    params: &FrameParams,
    uniforms: &[u8],
) -> Vec<Rgb> {
    let mut encoder = mixer.begin(gpu);
    let picture = surface.present(gpu, params, uniforms, &[], &mut encoder);
    let mut out = Vec::new();
    mixer.read(gpu, encoder, &picture, &mut out);
    out
}

/// The CPU path of one step, as `engine.rs` runs it.
fn cpu_step(
    canvas: &mut Canvas,
    previous: &mut Canvas,
    mesh: &Mesh,
    params: &FrameParams,
    draw: &DrawList,
) {
    std::mem::swap(canvas, previous);
    let decay = params.decay();
    mesh.apply(previous, canvas, decay, params.on(V::wrap));
    draw.execute(canvas, previous);
}

/// Mean absolute channel difference, and how many pixels differ by more than `limit`.
fn difference(a: &[Rgb], b: &[Rgb], limit: f32) -> (f32, usize) {
    assert_eq!(a.len(), b.len());
    let mut sum = 0.0;
    let mut over = 0;
    for (p, q) in a.iter().zip(b) {
        let d = [0, 1, 2].map(|k| (p[k] - q[k]).abs());
        sum += d.iter().sum::<f32>();
        if d.iter().any(|&d| d > limit) {
            over += 1;
        }
    }
    (sum / (a.len() * 3) as f32, over)
}

fn program(wgsl: &str, uniform: Option<(u32, u32)>, textures: Vec<ProgramTexture>) -> Program {
    Program {
        wgsl: wgsl.into(),
        entry: "ps_main".into(),
        uniform,
        textures,
    }
}

fn texture(binding: u32, source: Source, filter: bool, wrap: bool, dims: u8) -> ProgramTexture {
    ProgramTexture {
        texture_binding: binding,
        sampler_binding: binding + 1,
        source,
        filter,
        wrap,
        dims,
    }
}

const WHITE_WGSL: &str =
    "@fragment fn ps_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";

#[test]
fn a_black_canvas_stays_black() {
    let Some((_turn, gpu)) = gpu() else { return };
    let mut surface = Surface::new(gpu, 40, 30, None, None).unwrap();
    let params = params("zoom=1.1\nrot=0.3\n");
    for _ in 0..3 {
        surface.step(
            gpu,
            &Mesh::new(8, 6),
            &params,
            &DrawList::new(40, 30),
            &[],
            NO_BLUR,
        );
    }
    let out = composited(gpu, &mut surface, &params, &[]);
    assert_eq!(out.len(), 40 * 30);
    assert!(out.iter().all(|p| *p == [0.0; 3]));
}

#[test]
fn decay_fades_dim_pixels_to_black_on_the_8_bit_canvas() {
    let Some((_turn, gpu)) = gpu() else { return };
    let mut list = DrawList::new(8, 8);
    rect(&mut list, [0.0, 0.0, 8.0, 8.0], WHITE);
    let params = params("fDecay=0.97\n");
    let mut surface = Surface::new(gpu, 8, 8, None, None).unwrap();
    let mesh = Mesh::new(2, 2);
    surface.step(gpu, &mesh, &params, &list, &[], NO_BLUR);
    let empty = DrawList::new(8, 8);
    for _ in 0..300 {
        surface.step(gpu, &mesh, &params, &empty, &[], NO_BLUR);
    }
    let out = composited(gpu, &mut surface, &params, &[]);
    assert!(out.iter().all(|p| *p == [0.0; 3]), "{:?}", out[0]);
}

#[test]
fn the_readback_starts_with_the_top_row() {
    let Some((_turn, gpu)) = gpu() else { return };
    // 37 pixels make a row that the copy has to pad.
    let mut surface = Surface::new(gpu, 37, 9, None, None).unwrap();
    let mut list = DrawList::new(37, 9);
    rect(&mut list, [0.0, 0.0, 10.0, 2.0], WHITE);
    let params = params("fDecay=1\n");
    surface.step(gpu, &Mesh::new(4, 3), &params, &list, &[], NO_BLUR);
    let out = composited(gpu, &mut surface, &params, &[]);
    for (i, p) in out.iter().enumerate() {
        let (x, y) = (i % 37, i / 37);
        let lit = x < 10 && y < 2;
        assert_eq!(*p, if lit { [1.0; 3] } else { [0.0; 3] }, "pixel {x},{y}");
    }
}

#[test]
fn simple_draws_match_the_cpu() {
    let Some((_turn, gpu)) = gpu() else { return };
    let (w, h) = (48, 32);
    let params = params("fDecay=1\nbTexWrap=1\n");
    let mesh = Mesh::new(6, 4);
    let red = Paint {
        color: [1.0, 0.2, 0.0],
        alpha: 0.8,
        additive: false,
    };
    let blue = Paint {
        color: [0.0, 0.3, 1.0],
        alpha: 0.6,
        additive: false,
    };
    let mut first = DrawList::new(w, h);
    first.push(Prim::Triangle {
        corners: [[2.3, 1.7], [30.6, 4.1], [9.2, 27.8]],
        paints: [red, blue, WHITE],
        uvs: None,
    });
    first.push(Prim::Frame {
        inset: 1,
        thickness: 2,
        paint: Paint {
            color: [0.2, 0.9, 0.4],
            alpha: 0.5,
            additive: true,
        },
    });
    first.dot([40.4, 20.7], WHITE, true);
    let mut second = DrawList::new(w, h);
    second.push(Prim::Triangle {
        corners: [[25.3, 10.2], [46.1, 12.6], [33.7, 30.4]],
        paints: [WHITE, red, WHITE],
        uvs: Some([[0.05, 0.05], [0.6, 0.1], [0.2, 0.8]]),
    });
    second.push(Prim::DarkenCenter);

    let mut surface = Surface::new(gpu, w as u32, h as u32, None, None).unwrap();
    let (mut canvas, mut previous) = (Canvas::new(w, h), Canvas::new(w, h));
    for list in [&first, &second] {
        surface.step(gpu, &mesh, &params, list, &[], NO_BLUR);
        cpu_step(&mut canvas, &mut previous, &mesh, &params, list);
    }
    let gpu_out = composited(gpu, &mut surface, &params, &[]);
    let mut cpu_out = Vec::new();
    composite(&canvas, &params, &mut cpu_out);
    let (mean, over) = difference(&gpu_out, &cpu_out, 4.0 / 255.0);
    eprintln!("simple draws: mean difference {mean}, {over} pixels over 4/255");
    assert!(mean < 0.003, "mean {mean}");
    assert!(over <= w * h / 100, "{over} pixels differ");
}

#[test]
fn straight_lines_light_the_pixels_the_cpu_lights() {
    let Some((_turn, gpu)) = gpu() else { return };
    let params = params("fDecay=1\n");
    let mut list = DrawList::new(20, 20);
    list.line([0.5, 5.5], [9.5, 5.5], WHITE, WHITE, false);
    list.line([12.2, 2.3], [12.7, 17.6], WHITE, WHITE, true);
    let mut surface = Surface::new(gpu, 20, 20, None, None).unwrap();
    surface.step(gpu, &Mesh::new(2, 2), &params, &list, &[], NO_BLUR);
    let gpu_out = composited(gpu, &mut surface, &params, &[]);
    let (mut canvas, mut previous) = (Canvas::new(20, 20), Canvas::new(20, 20));
    cpu_step(&mut canvas, &mut previous, &Mesh::new(2, 2), &params, &list);
    let mut cpu_out = Vec::new();
    composite(&canvas, &params, &mut cpu_out);
    assert_eq!(difference(&gpu_out, &cpu_out, 0.5).1, 0);
}

#[test]
fn an_md1_preset_stays_close_to_the_cpu() {
    let Some((_turn, gpu)) = gpu() else { return };
    let (w, h) = (64, 36);
    let preset = Preset::parse("zoom=1.04\nrot=0.2\nfDecay=0.96\nbTexWrap=1\n").unwrap();
    let mut code = PresetCode::compile(&preset).unwrap();
    let mut shared = Shared::new(1);
    let inputs = Inputs {
        time: 0.0,
        fps: 30.0,
        frame: 0.0,
        progress: 0.0,
        levels: Default::default(),
        mesh_x: 16.0,
        mesh_y: 12.0,
        pixels_x: w as f64,
        pixels_y: h as f64,
    };
    code.init(&inputs, &mut shared);
    let params = code.run_frame(&inputs, &mut shared);
    let mut mesh = Mesh::new(16, 12);
    let clock = WarpClock {
        time: 0.0,
        speed: 1.0,
        scale: 1.0,
    };
    mesh.compute(&mut code, &mut shared, clock, [w as f64 / h as f64, 1.0]);

    let mut first = DrawList::new(w, h);
    first.push(Prim::Triangle {
        corners: [[10.3, 4.6], [50.2, 9.1], [22.8, 31.4]],
        paints: [
            WHITE,
            Paint {
                color: [1.0, 0.0, 0.5],
                ..WHITE
            },
            WHITE,
        ],
        uvs: None,
    });
    first.polyline(&[([5.0, 30.0], WHITE), ([60.0, 5.0], WHITE)], true);
    let empty = DrawList::new(w, h);

    let mut surface = Surface::new(gpu, w as u32, h as u32, None, None).unwrap();
    let (mut canvas, mut previous) = (Canvas::new(w, h), Canvas::new(w, h));
    for step in 0..8 {
        let list = if step == 0 { &first } else { &empty };
        surface.step(gpu, &mesh, &params, list, &[], NO_BLUR);
        cpu_step(&mut canvas, &mut previous, &mesh, &params, list);
    }
    let gpu_out = composited(gpu, &mut surface, &params, &[]);
    let mut cpu_out = Vec::new();
    composite(&canvas, &params, &mut cpu_out);
    let (mean, over) = difference(&gpu_out, &cpu_out, 0.1);
    let brightness = cpu_out.iter().flatten().sum::<f32>() / (cpu_out.len() * 3) as f32;
    eprintln!(
        "MilkDrop 1 preset after 8 steps: mean difference {mean} (CPU mean brightness {brightness}), {over} pixels over 0.1"
    );
    assert!(brightness > 0.05);
    assert!(mean < 0.02, "mean {mean}");
    assert!(over <= w * h / 20, "{over} pixels differ");
}

#[test]
fn alpha_and_additive_blending_follow_the_cpu_rules() {
    let Some((_turn, gpu)) = gpu() else { return };
    let mut list = DrawList::new(30, 10);
    let grey = Paint {
        color: [0.5; 3],
        ..WHITE
    };
    let half = Paint {
        alpha: 0.5,
        ..WHITE
    };
    let added = Paint {
        additive: true,
        ..half
    };
    rect(&mut list, [0.0, 0.0, 30.0, 10.0], grey);
    rect(&mut list, [0.0, 0.0, 10.0, 10.0], half);
    rect(&mut list, [10.0, 0.0, 20.0, 10.0], added);
    rect(
        &mut list,
        [20.0, 0.0, 30.0, 10.0],
        Paint {
            color: [0.2; 3],
            ..added
        },
    );
    let params = params("fDecay=1\n");
    let mut surface = Surface::new(gpu, 30, 10, None, None).unwrap();
    surface.step(gpu, &Mesh::new(2, 2), &params, &list, &[], NO_BLUR);
    let out = composited(gpu, &mut surface, &params, &[]);
    for (x, expected) in [(5, 0.75), (15, 1.0), (25, 0.6)] {
        let got = out[5 * 30 + x][0];
        assert!(
            (got - expected).abs() < 1.5 / 255.0,
            "x {x}: {got} != {expected}"
        );
    }
}

#[test]
fn a_program_in_the_wgslift_shape_reads_its_uniform_main_and_noise() {
    let Some((_turn, gpu)) = gpu() else { return };
    let wgsl = "diagnostic(off, derivative_uniformity);
struct Uniforms { value: vec4<f32>, }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var main_texture: texture_2d<f32>;
@group(0) @binding(2) var main_sampler: sampler;
@group(0) @binding(3) var noise_texture: texture_2d<f32>;
@group(0) @binding(4) var noise_sampler: sampler;
@fragment
fn ps_main(@location(0) uv: vec2<f32>, @location(4) hue_shader: vec3<f32>) -> @location(0) vec4<f32> {
    let main = textureSample(main_texture, main_sampler, uv).rgb;
    let noise = textureSample(noise_texture, noise_sampler, uv).g;
    return vec4<f32>(u.value.x, noise, u.value.z + main.r + hue_shader.r * 0.0, 1.0);
}";
    let comp = program(
        wgsl,
        Some((0, 16)),
        vec![
            texture(1, Source::Main, true, false, 2),
            texture(3, Source::Noise(NoiseTexture::Lq), false, true, 2),
        ],
    );
    // As wide as the noise texture, so that each pixel center is a texel center.
    let mut surface = Surface::new(gpu, 256, 256, None, Some(comp)).unwrap();
    let uniforms: [f32; 4] = [0.25, 0.0, 0.75, 0.0];
    let out = composited(
        gpu,
        &mut surface,
        &FrameParams::default(),
        bytemuck::cast_slice(&uniforms),
    );
    let noise = &crate::gpu::noise::generate(7)[0];
    for (i, p) in out.iter().enumerate() {
        let (x, y) = (i % 256, i / 256);
        let texel = noise[i * 4 + 1];
        let expected = [64.0 / 255.0, f32::from(texel) / 255.0, 191.0 / 255.0];
        assert_eq!(*p, expected, "pixel {x},{y}");
    }
}

#[test]
fn a_warp_program_writes_the_canvas_from_the_previous_one() {
    let Some((_turn, gpu)) = gpu() else { return };
    let wgsl = "struct U { add: vec4<f32>, }
@group(0) @binding(2) var<uniform> u: U;
@group(0) @binding(0) var main_texture: texture_2d<f32>;
@group(0) @binding(1) var main_sampler: sampler;
@fragment
fn ps_main(@location(0) uv: vec2<f32>, @location(1) uv_orig: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(main_texture, main_sampler, uv).rgb * 0.5 + u.add.rgb, 1.0);
}";
    let warp = program(
        wgsl,
        Some((2, 16)),
        vec![texture(0, Source::Main, true, true, 2)],
    );
    let mut surface = Surface::new(gpu, 16, 16, Some(warp), None).unwrap();
    let (mesh, params, list) = (
        Mesh::new(4, 4),
        FrameParams::default(),
        DrawList::new(16, 16),
    );
    for add in [[0.5f32, 0.0, 0.0, 0.0], [0.0, 0.25, 0.0, 0.0]] {
        surface.step(
            gpu,
            &mesh,
            &params,
            &list,
            bytemuck::cast_slice(&add),
            NO_BLUR,
        );
    }
    let out = composited(gpu, &mut surface, &params, &[]);
    for p in out {
        let close = |v: f32, e: f32| (v - e).abs() < 2.0 / 255.0;
        assert!(
            close(p[0], 0.25) && close(p[1], 0.25) && p[2] == 0.0,
            "{p:?}"
        );
    }
}

#[test]
fn blur_levels_are_stored_in_their_ranges() {
    let Some((_turn, gpu)) = gpu() else { return };
    let white = program(WHITE_WGSL, None, vec![]);
    let wgsl = "@group(0) @binding(0) var b1: texture_2d<f32>;
@group(0) @binding(1) var s1: sampler;
@group(0) @binding(2) var b2: texture_2d<f32>;
@group(0) @binding(3) var s2: sampler;
@group(0) @binding(4) var b3: texture_2d<f32>;
@group(0) @binding(5) var s3: sampler;
@fragment
fn ps_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(b1, s1, uv).r, textureSample(b2, s2, uv).g, textureSample(b3, s3, uv).b, 1.0);
}";
    let comp = program(
        wgsl,
        None,
        (1..=3)
            .map(|n| texture(u32::from(n - 1) * 2, Source::Blur(n), true, false, 2))
            .collect(),
    );
    let mut surface = Surface::new(gpu, 40, 24, Some(white), Some(comp)).unwrap();
    let ranges = [[0.0, 2.0], [0.0, 1.0], [0.0, 4.0]];
    let params = FrameParams::default();
    let list = DrawList::new(40, 24);
    surface.step(gpu, &Mesh::new(4, 4), &params, &list, &[], ranges);
    let out = composited(gpu, &mut surface, &params, &[]);
    let expected = [0.5, 1.0, 0.25];
    for p in out {
        assert!(
            (0..3).all(|k| (p[k] - expected[k]).abs() < 2.0 / 255.0),
            "{p:?}"
        );
    }
}

#[test]
fn resize_keeps_the_image() {
    let Some((_turn, gpu)) = gpu() else { return };
    let mut list = DrawList::new(40, 20);
    rect(&mut list, [0.0, 0.0, 20.0, 20.0], WHITE);
    let params = params("fDecay=1\n");
    let mut surface = Surface::new(gpu, 40, 20, None, None).unwrap();
    let mesh = Mesh::new(4, 4);
    surface.step(gpu, &mesh, &params, &list, &[], NO_BLUR);
    surface.resize(gpu, 20, 10).unwrap();
    let out = composited(gpu, &mut surface, &params, &[]);
    assert_eq!(out.len(), 200);
    assert_eq!(out[5 * 20 + 3], [1.0; 3]);
    assert_eq!(out[5 * 20 + 16], [0.0; 3]);
    surface.step(gpu, &mesh, &params, &DrawList::new(20, 10), &[], NO_BLUR);
    assert_eq!(composited(gpu, &mut surface, &params, &[]), out);
}

#[test]
fn broken_programs_are_errors_not_panics() {
    let Some((_turn, gpu)) = gpu() else { return };
    let broken = program("this is not wgsl", None, vec![]);
    assert!(Surface::new(gpu, 8, 8, Some(broken), None).is_err());
    let missing_uniform = program(
        "struct U { v: vec4<f32>, }
@group(0) @binding(0) var<uniform> u: U;
@fragment fn ps_main() -> @location(0) vec4<f32> { return u.v; }",
        None,
        vec![],
    );
    assert!(Surface::new(gpu, 8, 8, None, Some(missing_uniform)).is_err());
    let flat_volume = program(
        WHITE_WGSL,
        None,
        vec![texture(
            0,
            Source::Noise(NoiseTexture::VolHq),
            true,
            true,
            2,
        )],
    );
    assert!(Surface::new(gpu, 8, 8, Some(flat_volume), None).is_err());
    let blur4 = program(
        WHITE_WGSL,
        None,
        vec![texture(0, Source::Blur(4), true, true, 2)],
    );
    assert!(Surface::new(gpu, 8, 8, Some(blur4), None).is_err());
}

#[test]
fn resizing_past_the_device_limit_keeps_the_old_size() {
    let Some((_turn, gpu)) = gpu() else { return };
    let side = gpu.device.limits().max_texture_dimension_2d;
    let params = params("fDecay=1\n");
    let mut surface = Surface::new(gpu, 8, 4, None, None).unwrap();
    let error = surface.resize(gpu, side + 1, 4).unwrap_err();
    assert!(error.0.contains("limit"), "{error}");
    assert!(Surface::new(gpu, side + 1, 4, None, None).is_err());
    assert_eq!(composited(gpu, &mut surface, &params, &[]).len(), 32);
    assert_eq!(gpu.check(), Ok(()));
}

#[test]
fn an_error_outside_an_error_scope_does_not_panic() {
    let Ok(gpu) = Gpu::new(7) else { return };
    let side = gpu.device.limits().max_texture_dimension_2d;
    let _ = super::super::target(&gpu.device, side + 1, 1, false);
    assert!(gpu.check().is_err());
    assert!(Surface::new(&gpu, 8, 4, None, None).is_err());
}

#[test]
fn a_lost_device_fails_the_next_surface() {
    let Ok(gpu) = Gpu::new(7) else { return };
    let params = params("fDecay=1\n");
    let mut surface = Surface::new(&gpu, 8, 4, None, None).unwrap();
    let mut mixer = Mixer::new(&gpu);
    gpu.device.destroy();
    read_with(&mut mixer, &gpu, &mut surface, &params, &[]);
    let error = gpu.check().unwrap_err();
    assert!(error.0.contains("lost"), "{error}");
    assert!(Surface::new(&gpu, 8, 4, None, None).is_err());
    assert!(surface.resize(&gpu, 16, 8).is_err());
}

#[test]
fn grid_inputs_match_milkdrop_2_captures() {
    use std::f32::consts::PI;
    // (shader, canvas, pixel, rad, ang) read from Milkwave frames of shaders that show
    // rad and ang.
    let samples = [
        (Polar::Warp, [640.0, 400.0], [576, 205], 0.800, -0.025),
        (Polar::Warp, [640.0, 400.0], [320, 40], 0.500, 1.565),
        (Polar::Warp, [640.0, 400.0], [64, 40], 0.943, 2.587),
        (Polar::Warp, [480.0, 480.0], [432, 432], 1.131, -0.788),
        (Polar::Comp, [640.0, 400.0], [576, 205], 0.679, 0.025),
        (Polar::Comp, [640.0, 400.0], [320, 40], 0.423, 4.706),
        (Polar::Comp, [640.0, 400.0], [64, 40], 0.800, 3.720),
        (Polar::Comp, [480.0, 480.0], [432, 432], 0.805, 0.776),
    ];
    for (polar, size, pixel, want_rad, want_ang) in samples {
        let p = [0, 1].map(|k| (f64::from(pixel[k]) + 0.5) / size[k]);
        let (rad, ang) = rad_ang(polar, p, size, false);
        assert!(
            (rad - want_rad).abs() < 0.01,
            "{polar:?} {pixel:?}: rad {rad}"
        );
        assert!(
            (ang - want_ang).abs() < 0.03,
            "{polar:?} {pixel:?}: ang {ang}"
        );
    }
    let tall = [360.0, 640.0];
    assert!((rad_ang(Polar::Warp, [0.5, 0.0], tall, false).0 - 1.0).abs() < 1e-6);
    assert!((rad_ang(Polar::Comp, [0.0, 1.0], tall, false).0 - 1.0).abs() < 1e-6);
    // The middle row is a point of the cells above it and of the cells below it.
    let wide = [640.0, 360.0];
    assert_eq!(rad_ang(Polar::Warp, [0.0, 0.5], wide, false).1, PI);
    assert_eq!(rad_ang(Polar::Warp, [0.0, 0.5], wide, true).1, -PI);
    assert_eq!(rad_ang(Polar::Comp, [1.0, 0.5], wide, false).1, 2.0 * PI);
    assert_eq!(rad_ang(Polar::Comp, [1.0, 0.5], wide, true).1, 0.0);
}

#[test]
fn hue_matches_milkdrop_2_captures() {
    // (time, point, color) read from Milkwave frames of a comp shader that shows hue_shader.
    let samples = [
        (5.027, [0.0, 0.0], [1.000, 0.866, 0.685]),
        (5.027, [1.0, 1.0], [0.858, 0.803, 1.000]),
        (5.027, [0.25, 0.25], [0.906, 0.882, 0.819]),
        (20.031, [0.0, 0.0], [0.984, 1.000, 0.724]),
        (45.043, [1.0, 1.0], [1.000, 0.740, 0.740]),
        (90.039, [0.25, 0.25], [0.937, 0.835, 0.929]),
    ];
    for (time, p, want) in samples {
        let got = hue(p, &hue_corners(time));
        for k in 0..3 {
            assert!(
                (got[k] - want[k]).abs() < 0.03,
                "t {time} at {p:?}: {got:?} vs {want:?}"
            );
        }
    }
    let corner = hue([1.0, 0.0], &hue_corners(12.0));
    assert!((corner.iter().fold(0.0f32, |a, &c| a.max(c)) - 1.0).abs() < 1e-6);
    assert!(corner.iter().all(|&c| c > 0.64));
}

#[test]
fn the_readback_waits_for_the_latest_frame_only_until_the_deadline() {
    let timeout = |deadline| match frame_wait(deadline) {
        wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(timeout),
        } => timeout,
        other => panic!("{other:?}"),
    };
    let now = Instant::now();
    assert!(timeout(now + READBACK_LIMIT) <= READBACK_LIMIT);
    assert_eq!(timeout(now), Duration::ZERO);
}

#[test]
fn a_map_callback_that_another_thread_runs_late_still_counts_before_the_deadline() {
    let deadline = || Instant::now() + READBACK_LIMIT;
    let (sender, receiver) = mpsc::channel();
    let late = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        sender.send(Ok(())).unwrap();
    });
    assert!(mapped(&receiver, deadline()));
    late.join().unwrap();
    let (_sender, receiver) = mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();
    assert!(!mapped(&receiver, Instant::now()));
    let (sender, receiver) = mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();
    drop(sender);
    assert!(!mapped(&receiver, deadline()));
}
