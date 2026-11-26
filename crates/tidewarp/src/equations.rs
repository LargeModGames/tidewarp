//! Runs a preset's init, per-frame and per-vertex code with MilkDrop's variable flow.

use std::fmt;

use crate::audio::Levels;
use crate::eel::{Context, EelError, Globals, Pool, Program, Rng};
use crate::preset::Preset;
use crate::vars::{FrameParams, V};

pub(crate) const Q_COUNT: usize = 32;
/// Evaluation steps for one run of init or per-frame code.
pub(crate) const FRAME_FUEL: u64 = 1 << 22;
/// Evaluation steps for all per-vertex runs of one frame together.
const VERTEX_FUEL: u64 = 1 << 24;

/// Values the host and the engine supply every frame; equations only read them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Inputs {
    pub(crate) time: f64,
    pub(crate) fps: f64,
    pub(crate) frame: f64,
    pub(crate) progress: f64,
    pub(crate) levels: Levels,
    pub(crate) mesh_x: f64,
    pub(crate) mesh_y: f64,
    pub(crate) pixels_x: f64,
    pub(crate) pixels_y: f64,
}

impl Inputs {
    /// `aspectx` and `aspecty`: multipliers that keep a preset's look at any aspect ratio.
    pub(crate) fn aspect(&self) -> (f64, f64) {
        let (w, h) = (self.pixels_x.max(1.0), self.pixels_y.max(1.0));
        if w >= h { (1.0, w / h) } else { (h / w, 1.0) }
    }
}

/// A code block that failed to compile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CodeError {
    pub(crate) block: String,
    pub(crate) error: EelError,
}

impl fmt::Display for CodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.block, self.error)
    }
}

pub(crate) fn compile(source: &str, pool: &mut Pool, block: &str) -> Result<Program, CodeError> {
    Program::compile(source, pool).map_err(|error| CodeError {
        block: block.to_string(),
        error,
    })
}

/// Slots of the read-only inputs in one pool.
#[derive(Debug, Clone)]
pub(crate) struct InputSlots {
    time: usize,
    fps: usize,
    frame: usize,
    progress: usize,
    levels: [usize; 6],
    mesh: [usize; 2],
    pixels: [usize; 2],
    aspect: [usize; 2],
}

impl InputSlots {
    pub(crate) fn new(pool: &mut Pool) -> InputSlots {
        InputSlots {
            time: pool.slot("time"),
            fps: pool.slot("fps"),
            frame: pool.slot("frame"),
            progress: pool.slot("progress"),
            levels: ["bass", "mid", "treb", "bass_att", "mid_att", "treb_att"]
                .map(|n| pool.slot(n)),
            mesh: ["meshx", "meshy"].map(|n| pool.slot(n)),
            pixels: ["pixelsx", "pixelsy"].map(|n| pool.slot(n)),
            aspect: ["aspectx", "aspecty"].map(|n| pool.slot(n)),
        }
    }

    pub(crate) fn write(&self, pool: &mut Pool, inputs: &Inputs) {
        pool.set(self.time, inputs.time);
        pool.set(self.fps, inputs.fps);
        pool.set(self.frame, inputs.frame);
        pool.set(self.progress, inputs.progress);
        let l = inputs.levels;
        for (slot, value) in self
            .levels
            .iter()
            .zip([l.bass, l.mid, l.treb, l.bass_att, l.mid_att, l.treb_att])
        {
            pool.set(*slot, value);
        }
        pool.set(self.mesh[0], inputs.mesh_x);
        pool.set(self.mesh[1], inputs.mesh_y);
        pool.set(self.pixels[0], inputs.pixels_x);
        pool.set(self.pixels[1], inputs.pixels_y);
        let (ax, ay) = inputs.aspect();
        pool.set(self.aspect[0], ax);
        pool.set(self.aspect[1], ay);
    }
}

/// Registers `prefix1` to `prefixN` in a pool.
pub(crate) fn numbered_slots<const N: usize>(pool: &mut Pool, prefix: &str) -> [usize; N] {
    std::array::from_fn(|i| pool.slot(&format!("{prefix}{}", i + 1)))
}

pub(crate) fn read_slots<const N: usize>(pool: &Pool, slots: &[usize; N]) -> [f64; N] {
    slots.map(|s| pool.get(s))
}

pub(crate) fn write_slots<const N: usize>(pool: &mut Pool, slots: &[usize; N], values: &[f64; N]) {
    for (slot, value) in slots.iter().zip(values) {
        pool.set(*slot, *value);
    }
}

/// The motion values per-vertex code can change, for one vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Motion {
    pub(crate) zoom: f64,
    pub(crate) zoomexp: f64,
    pub(crate) rot: f64,
    pub(crate) warp: f64,
    pub(crate) cx: f64,
    pub(crate) cy: f64,
    pub(crate) dx: f64,
    pub(crate) dy: f64,
    pub(crate) sx: f64,
    pub(crate) sy: f64,
}

const MOTION_VARS: [V; 10] = [
    V::zoom,
    V::zoomexp,
    V::rot,
    V::warp,
    V::cx,
    V::cy,
    V::dx,
    V::dy,
    V::sx,
    V::sy,
];

impl Motion {
    pub(crate) fn from_params(params: &FrameParams) -> Motion {
        let [zoom, zoomexp, rot, warp, cx, cy, dx, dy, sx, sy] = MOTION_VARS.map(|v| params.get(v));
        Motion {
            zoom,
            zoomexp,
            rot,
            warp,
            cx,
            cy,
            dx,
            dy,
            sx,
            sy,
        }
    }

    fn to_array(self) -> [f64; 10] {
        [
            self.zoom,
            self.zoomexp,
            self.rot,
            self.warp,
            self.cx,
            self.cy,
            self.dx,
            self.dy,
            self.sx,
            self.sy,
        ]
    }
}

/// A preset's compiled init, per-frame and per-vertex code with its two variable pools.
#[derive(Debug, Clone)]
pub(crate) struct PresetCode {
    base: FrameParams,
    frame_pool: Pool,
    frame_vars: Vec<usize>,
    frame_inputs: InputSlots,
    frame_q_slots: [usize; Q_COUNT],
    init: Program,
    per_frame: Program,
    vertex_pool: Pool,
    vertex_motion: [usize; 10],
    vertex_inputs: InputSlots,
    vertex_q_slots: [usize; Q_COUNT],
    vertex_xy: [usize; 4],
    per_vertex: Program,
    sticky_q: [f64; Q_COUNT],
    frame_q: [f64; Q_COUNT],
    vertex_fuel: u64,
    frame_motion: Motion,
}

impl PresetCode {
    pub(crate) fn compile(preset: &Preset) -> Result<PresetCode, CodeError> {
        let mut frame_pool = Pool::default();
        let frame_vars = V::ALL.iter().map(|v| frame_pool.slot(v.name())).collect();
        let frame_inputs = InputSlots::new(&mut frame_pool);
        let frame_q_slots = numbered_slots(&mut frame_pool, "q");
        let init = compile(&preset.init, &mut frame_pool, "per_frame_init")?;
        let per_frame = compile(&preset.per_frame, &mut frame_pool, "per_frame")?;

        let mut vertex_pool = Pool::default();
        let vertex_motion = MOTION_VARS.map(|v| vertex_pool.slot(v.name()));
        let vertex_inputs = InputSlots::new(&mut vertex_pool);
        let vertex_q_slots = numbered_slots(&mut vertex_pool, "q");
        let vertex_xy = ["x", "y", "rad", "ang"].map(|n| vertex_pool.slot(n));
        let per_vertex = compile(&preset.per_vertex, &mut vertex_pool, "per_pixel")?;

        let base = FrameParams::from_preset(preset);
        let frame_motion = Motion::from_params(&base);
        Ok(PresetCode {
            base,
            frame_pool,
            frame_vars,
            frame_inputs,
            frame_q_slots,
            init,
            per_frame,
            vertex_pool,
            vertex_motion,
            vertex_inputs,
            vertex_q_slots,
            vertex_xy,
            per_vertex,
            sticky_q: [0.0; Q_COUNT],
            frame_q: [0.0; Q_COUNT],
            vertex_fuel: 0,
            frame_motion,
        })
    }

    fn write_base(&mut self, inputs: &Inputs) {
        for (v, slot) in V::ALL.iter().zip(&self.frame_vars) {
            self.frame_pool.set(*slot, self.base.get(*v));
        }
        self.frame_inputs.write(&mut self.frame_pool, inputs);
    }

    /// Runs the init code once; the q values it leaves become the sticky q values.
    pub(crate) fn init(&mut self, inputs: &Inputs, globals: &mut Globals, rng: &mut Rng) {
        self.write_base(inputs);
        let mut fuel = FRAME_FUEL;
        self.init.run(&mut Context {
            pool: &mut self.frame_pool,
            globals,
            rng,
            fuel: &mut fuel,
        });
        self.sticky_q = read_slots(&self.frame_pool, &self.frame_q_slots);
        self.frame_q = self.sticky_q;
    }

    /// Runs the per-frame code from the static values and returns the frame's variables.
    pub(crate) fn run_frame(
        &mut self,
        inputs: &Inputs,
        globals: &mut Globals,
        rng: &mut Rng,
    ) -> FrameParams {
        self.write_base(inputs);
        write_slots(&mut self.frame_pool, &self.frame_q_slots, &self.sticky_q);
        let mut fuel = FRAME_FUEL;
        self.per_frame.run(&mut Context {
            pool: &mut self.frame_pool,
            globals,
            rng,
            fuel: &mut fuel,
        });
        self.frame_q = read_slots(&self.frame_pool, &self.frame_q_slots);
        let mut params = self.base.clone();
        for (v, slot) in V::ALL.iter().zip(&self.frame_vars) {
            params.set(*v, self.frame_pool.get(*slot));
        }

        self.frame_motion = Motion::from_params(&params);
        self.vertex_inputs.write(&mut self.vertex_pool, inputs);
        write_slots(&mut self.vertex_pool, &self.vertex_q_slots, &self.frame_q);
        self.vertex_fuel = VERTEX_FUEL;
        params
    }

    /// The q values as the per-frame code left them; custom waves and shapes start from these.
    pub(crate) fn frame_q(&self) -> &[f64; Q_COUNT] {
        &self.frame_q
    }

    pub(crate) fn has_per_vertex(&self) -> bool {
        !self.per_vertex.is_empty()
    }

    /// Runs the per-vertex code for one mesh point. Call after [`PresetCode::run_frame`].
    pub(crate) fn vertex(&mut self, xy: [f64; 4], globals: &mut Globals, rng: &mut Rng) -> Motion {
        if !self.has_per_vertex() || self.vertex_fuel == 0 {
            return self.frame_motion;
        }
        write_slots(
            &mut self.vertex_pool,
            &self.vertex_motion,
            &self.frame_motion.to_array(),
        );
        write_slots(&mut self.vertex_pool, &self.vertex_xy, &xy);
        self.per_vertex.run(&mut Context {
            pool: &mut self.vertex_pool,
            globals,
            rng,
            fuel: &mut self.vertex_fuel,
        });
        let [zoom, zoomexp, rot, warp, cx, cy, dx, dy, sx, sy] =
            read_slots(&self.vertex_pool, &self.vertex_motion);
        Motion {
            zoom,
            zoomexp,
            rot,
            warp,
            cx,
            cy,
            dx,
            dy,
            sx,
            sy,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(time: f64) -> Inputs {
        Inputs {
            time,
            fps: 30.0,
            frame: time * 30.0,
            progress: 0.0,
            levels: Levels::default(),
            mesh_x: 32.0,
            mesh_y: 24.0,
            pixels_x: 320.0,
            pixels_y: 180.0,
        }
    }

    fn code(text: &str) -> PresetCode {
        PresetCode::compile(&Preset::parse(text).unwrap()).unwrap()
    }

    #[test]
    fn per_frame_code_starts_from_the_static_values_each_frame() {
        let mut code = code("zoom=1.1\nper_frame_1=zoom = zoom + 0.1;\n");
        let (mut globals, mut rng) = (Globals::default(), Rng::new(1));
        code.init(&inputs(0.0), &mut globals, &mut rng);
        for frame in 0..3 {
            let params = code.run_frame(&inputs(f64::from(frame)), &mut globals, &mut rng);
            assert!((params.get(V::zoom) - 1.2).abs() < 1e-12);
        }
    }

    #[test]
    fn user_variables_persist_between_frames() {
        let mut code = code("per_frame_init_1=n = 10;\nper_frame_1=n = n + 1; dx = n;\n");
        let (mut globals, mut rng) = (Globals::default(), Rng::new(1));
        code.init(&inputs(0.0), &mut globals, &mut rng);
        code.run_frame(&inputs(0.0), &mut globals, &mut rng);
        let params = code.run_frame(&inputs(0.1), &mut globals, &mut rng);
        assert_eq!(params.get(V::dx), 12.0);
    }

    #[test]
    fn q_values_reset_to_the_init_values_every_frame() {
        let mut code = code("per_frame_init_1=q1 = 5;\nper_frame_1=q1 = q1 + 1; q2 = q2 + 1;\n");
        let (mut globals, mut rng) = (Globals::default(), Rng::new(1));
        code.init(&inputs(0.0), &mut globals, &mut rng);
        for _ in 0..3 {
            code.run_frame(&inputs(0.0), &mut globals, &mut rng);
            assert_eq!(code.frame_q()[0], 6.0);
            assert_eq!(code.frame_q()[1], 1.0);
        }
    }

    #[test]
    fn inputs_are_visible_to_equations() {
        let mut code = code("per_frame_1=dx = time + bass*10 + meshx*100 + aspecty*1000;\n");
        let (mut globals, mut rng) = (Globals::default(), Rng::new(1));
        let mut i = inputs(0.5);
        i.levels.bass = 2.0;
        code.init(&i, &mut globals, &mut rng);
        let params = code.run_frame(&i, &mut globals, &mut rng);
        let expected = 0.5 + 20.0 + 3200.0 + (320.0 / 180.0) * 1000.0;
        assert!((params.get(V::dx) - expected).abs() < 1e-9);
    }

    #[test]
    fn per_vertex_code_starts_each_vertex_from_the_frame_values() {
        let mut code = code(
            "zoom=1\nper_frame_1=q3 = 0.5;\nper_pixel_1=zoom = zoom + rad*q3; q4 = q4 + 1; dx = q4;\n",
        );
        let (mut globals, mut rng) = (Globals::default(), Rng::new(1));
        code.init(&inputs(0.0), &mut globals, &mut rng);
        code.run_frame(&inputs(0.0), &mut globals, &mut rng);
        let first = code.vertex([0.5, 0.5, 0.0, 0.0], &mut globals, &mut rng);
        let second = code.vertex([1.0, 1.0, 1.0, 0.0], &mut globals, &mut rng);
        assert_eq!(first.zoom, 1.0);
        assert_eq!(second.zoom, 1.5);
        // Q values carry over from vertex to vertex within a frame.
        assert_eq!((first.dx, second.dx), (1.0, 2.0));
        code.run_frame(&inputs(0.0), &mut globals, &mut rng);
        assert_eq!(code.vertex([0.0; 4], &mut globals, &mut rng).dx, 1.0);
    }

    #[test]
    fn without_per_vertex_code_every_vertex_gets_the_frame_motion() {
        let mut code = code("rot=0.2\n");
        let (mut globals, mut rng) = (Globals::default(), Rng::new(1));
        code.init(&inputs(0.0), &mut globals, &mut rng);
        code.run_frame(&inputs(0.0), &mut globals, &mut rng);
        assert!(!code.has_per_vertex());
        assert_eq!(
            code.vertex([0.3, 0.3, 0.2, 1.0], &mut globals, &mut rng)
                .rot,
            0.2
        );
    }

    #[test]
    fn compile_errors_name_the_block() {
        let err =
            PresetCode::compile(&Preset::parse("per_pixel_1=zoom = (;\n").unwrap()).unwrap_err();
        assert_eq!(err.block, "per_pixel");
    }

    #[test]
    fn aspect_follows_the_window_shape() {
        let mut wide = inputs(0.0);
        assert_eq!(wide.aspect(), (1.0, 320.0 / 180.0));
        (wide.pixels_x, wide.pixels_y) = (100.0, 200.0);
        assert_eq!(wide.aspect(), (2.0, 1.0));
    }
}
