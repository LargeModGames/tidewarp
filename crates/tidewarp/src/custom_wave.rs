//! Custom waves: up to four waves per preset, each placed point by point by its own code.

use crate::audio::SPECTRUM_BINS;
use crate::draw::DrawList;
use crate::eel::{Pool, Program};
use crate::equations::{
    CodeError, InputSlots, Inputs, Q_COUNT, Shared, compile, numbered_slots, read_slots,
    write_slots,
};
use crate::preset::CustomWave;
use crate::raster::Paint;

pub(crate) const T_COUNT: usize = 8;
const MAX_SAMPLES: usize = 512;
/// A full-scale sample moves a default point this far, in screen units.
const DEFAULT_AMPLITUDE: f64 = 0.25;

/// Audio a custom wave reads its `value1` and `value2` from.
pub(crate) struct WaveData<'a> {
    pub(crate) left: &'a [f32],
    pub(crate) right: &'a [f32],
    pub(crate) spectrum: &'a [f32],
}

#[derive(Debug, Clone)]
pub(crate) struct WaveRuntime {
    settings: WaveSettings,
    frame_pool: Pool,
    frame_inputs: InputSlots,
    frame_color: [usize; 4],
    frame_samples: usize,
    frame_q: [usize; Q_COUNT],
    frame_t: [usize; T_COUNT],
    init: Program,
    per_frame: Program,
    point_pool: Pool,
    point_inputs: InputSlots,
    point_q: [usize; Q_COUNT],
    point_t: [usize; T_COUNT],
    /// `x, y, sample, value1, value2, r, g, b, a`.
    point_vars: [usize; 9],
    per_point: Program,
    sticky_t: [f64; T_COUNT],
}

#[derive(Debug, Clone, Copy)]
struct WaveSettings {
    samples: f64,
    sep: f64,
    spectrum: bool,
    dots: bool,
    thick: bool,
    additive: bool,
    scaling: f64,
    smoothing: f64,
    color: [f64; 4],
}

impl WaveRuntime {
    /// Compiles an enabled custom wave; returns `Ok(None)` for a disabled slot.
    pub(crate) fn compile(
        wave: &CustomWave,
        index: usize,
    ) -> Result<Option<WaveRuntime>, CodeError> {
        if wave.value("enabled", 0.0) == 0.0 {
            return Ok(None);
        }
        let settings = WaveSettings {
            samples: wave.value("samples", 512.0),
            sep: wave.value("sep", 0.0),
            spectrum: wave.value("bspectrum", 0.0) != 0.0,
            dots: wave.value("busedots", 0.0) != 0.0,
            thick: wave.value("bdrawthick", 0.0) != 0.0,
            additive: wave.value("badditive", 0.0) != 0.0,
            scaling: wave.value("scaling", 1.0),
            smoothing: wave.value("smoothing", 0.5),
            color: ["r", "g", "b", "a"].map(|c| wave.value(c, 1.0)),
        };
        let mut frame_pool = Pool::default();
        let frame_inputs = InputSlots::new(&mut frame_pool);
        let frame_color = ["r", "g", "b", "a"].map(|n| frame_pool.slot(n));
        let frame_samples = frame_pool.slot("samples");
        let frame_q = numbered_slots(&mut frame_pool, "q");
        let frame_t = numbered_slots(&mut frame_pool, "t");
        let init = compile(&wave.init, &mut frame_pool, &format!("wave_{index}_init"))?;
        let per_frame = compile(
            &wave.per_frame,
            &mut frame_pool,
            &format!("wave_{index}_per_frame"),
        )?;

        let mut point_pool = Pool::default();
        let point_inputs = InputSlots::new(&mut point_pool);
        let point_q = numbered_slots(&mut point_pool, "q");
        let point_t = numbered_slots(&mut point_pool, "t");
        let point_vars = ["x", "y", "sample", "value1", "value2", "r", "g", "b", "a"]
            .map(|n| point_pool.slot(n));
        let per_point = compile(
            &wave.per_point,
            &mut point_pool,
            &format!("wave_{index}_per_point"),
        )?;

        Ok(Some(WaveRuntime {
            settings,
            frame_pool,
            frame_inputs,
            frame_color,
            frame_samples,
            frame_q,
            frame_t,
            init,
            per_frame,
            point_pool,
            point_inputs,
            point_q,
            point_t,
            point_vars,
            per_point,
            sticky_t: [0.0; T_COUNT],
        }))
    }

    /// Runs the init code once, with the q values the preset's init code left.
    /// Writes the inputs, q values and the wave's settings into the frame pool.
    fn write_base(&mut self, inputs: &Inputs, q: &[f64; Q_COUNT]) {
        self.frame_inputs.write(&mut self.frame_pool, inputs);
        for (slot, value) in self.frame_color.iter().zip(self.settings.color) {
            self.frame_pool.set(*slot, value);
        }
        self.frame_pool
            .set(self.frame_samples, self.settings.samples);
        write_slots(&mut self.frame_pool, &self.frame_q, q);
    }

    /// Runs the init code once, with the q values the preset's init code left.
    pub(crate) fn init(&mut self, inputs: &Inputs, q: &[f64; Q_COUNT], shared: &mut Shared) {
        self.write_base(inputs, q);
        shared.run_init(&self.init, &mut self.frame_pool);
        self.sticky_t = read_slots(&self.frame_pool, &self.frame_t);
    }

    /// Runs the per-frame and per-point code and draws the wave. When the step's fuel runs
    /// out, it draws only the points computed so far.
    pub(crate) fn draw(
        &mut self,
        list: &mut DrawList,
        inputs: &Inputs,
        q: &[f64; Q_COUNT],
        data: &WaveData<'_>,
        shared: &mut Shared,
    ) {
        let s = self.settings;
        self.write_base(inputs, q);
        write_slots(&mut self.frame_pool, &self.frame_t, &self.sticky_t);
        shared.run(&self.per_frame, &mut self.frame_pool);
        if shared.fuel == 0 {
            return;
        }
        let color = self.frame_color.map(|slot| self.frame_pool.get(slot));
        let count = self
            .frame_pool
            .get(self.frame_samples)
            .clamp(0.0, MAX_SAMPLES as f64) as usize;
        if count < 2 {
            return;
        }

        let (value1, value2) = self.values(data, count);
        self.point_inputs.write(&mut self.point_pool, inputs);
        let frame_q = read_slots(&self.frame_pool, &self.frame_q);
        let frame_t = read_slots(&self.frame_pool, &self.frame_t);
        write_slots(&mut self.point_pool, &self.point_q, &frame_q);
        write_slots(&mut self.point_pool, &self.point_t, &frame_t);

        let mut points = Vec::with_capacity(count);
        for i in 0..count {
            let sample = i as f64 / (count - 1) as f64;
            let defaults = [
                sample,
                0.5 + value1[i] * DEFAULT_AMPLITUDE,
                sample,
                value1[i],
                value2[i],
                color[0],
                color[1],
                color[2],
                color[3],
            ];
            write_slots(&mut self.point_pool, &self.point_vars, &defaults);
            if !self.per_point.is_empty() {
                shared.run(&self.per_point, &mut self.point_pool);
                if shared.fuel == 0 {
                    break;
                }
            }
            let [x, y, _, _, _, r, g, b, a] = read_slots(&self.point_pool, &self.point_vars);
            let paint = Paint {
                color: [r, g, b].map(|c| c.clamp(0.0, 1.0) as f32),
                alpha: a.clamp(0.0, 1.0) as f32,
                additive: s.additive,
            };
            let (x, y) = square_units(x, y, list.width(), list.height());
            points.push((list.to_pixels(x, y), paint));
        }

        if s.dots {
            for (p, paint) in &points {
                list.dot(*p, *paint, s.thick);
            }
        } else {
            list.polyline(&points, s.thick);
        }
    }

    /// The `value1` and `value2` series: scaled, smoothed samples or spectrum bins.
    fn values(&self, data: &WaveData<'_>, count: usize) -> (Vec<f64>, Vec<f64>) {
        let s = self.settings;
        let pick = |source: &[f32], i: usize, offset: usize| -> f64 {
            if source.is_empty() {
                return 0.0;
            }
            let span = if s.spectrum {
                source.len().min(SPECTRUM_BINS)
            } else {
                source.len()
            };
            let index = (i * span / count)
                .saturating_add(offset)
                .min(source.len() - 1);
            f64::from(source[index])
        };
        // Any `sep` at least as long as the data reads its last sample.
        let sep = s.sep.clamp(0.0, MAX_SAMPLES as f64 * 4.0) as usize;
        let (first, second) = if s.spectrum {
            (data.spectrum, data.spectrum)
        } else {
            (data.left, data.right)
        };
        let keep = s.smoothing.clamp(0.0, 0.98);
        let smooth = |values: Vec<f64>| -> Vec<f64> {
            let mut current = values.first().copied().unwrap_or(0.0);
            values
                .into_iter()
                .map(|v| {
                    current = current * keep + v * (1.0 - keep);
                    current
                })
                .collect()
        };
        let v1 = smooth((0..count).map(|i| pick(first, i, 0) * s.scaling).collect());
        let v2 = smooth(
            (0..count)
                .map(|i| pick(second, i, sep) * s.scaling)
                .collect(),
        );
        (v1, v2)
    }
}

/// Stretches the shorter axis away from the centre by `long / short`, so that one unit
/// spans as many pixels on both axes and a circle of radius 0.3 is round, as in MilkDrop.
fn square_units(x: f64, y: f64, width: usize, height: usize) -> (f64, f64) {
    let (w, h) = (width.max(1) as f64, height.max(1) as f64);
    if w >= h {
        (x, 0.5 + (y - 0.5) * w / h)
    } else {
        (0.5 + (x - 0.5) * h / w, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Levels;
    use crate::canvas::Canvas;
    use crate::preset::Preset;

    fn inputs() -> Inputs {
        Inputs {
            time: 1.0,
            fps: 30.0,
            frame: 30.0,
            progress: 0.0,
            levels: Levels::default(),
            mesh_x: 8.0,
            mesh_y: 6.0,
            pixels_x: 64.0,
            pixels_y: 64.0,
        }
    }

    fn wave(body: &str) -> WaveRuntime {
        let preset = Preset::parse(&format!(
            "wavecode_0_enabled=1\nwavecode_0_samples=64\n{body}"
        ))
        .unwrap();
        WaveRuntime::compile(&preset.waves[0], 0).unwrap().unwrap()
    }

    fn draw_on(
        wave: &mut WaveRuntime,
        canvas: &mut Canvas,
        inputs: &Inputs,
        q: &[f64; Q_COUNT],
        data: &WaveData<'_>,
        shared: &mut Shared,
    ) {
        let mut list = DrawList::new(canvas.width(), canvas.height());
        wave.draw(&mut list, inputs, q, data, shared);
        list.execute(canvas, &Canvas::new(canvas.width(), canvas.height()));
    }

    fn lit(canvas: &Canvas) -> usize {
        canvas
            .pixels()
            .iter()
            .filter(|p| p.iter().any(|c| *c > 0.0))
            .count()
    }

    fn data() -> (Vec<f32>, Vec<f32>) {
        (vec![0.0; 512], vec![0.0; 512])
    }

    #[test]
    fn disabled_waves_compile_to_nothing() {
        let preset = Preset::parse("wavecode_0_enabled=0\nwave_0_per_point1=x=1;\n").unwrap();
        assert!(WaveRuntime::compile(&preset.waves[0], 0).unwrap().is_none());
    }

    #[test]
    fn default_points_draw_a_horizontal_line() {
        let mut wave = wave("");
        let (samples, spectrum) = data();
        let data = WaveData {
            left: &samples,
            right: &samples,
            spectrum: &spectrum,
        };
        let mut canvas = Canvas::new(64, 64);
        let mut shared = Shared::new(1);
        draw_on(
            &mut wave,
            &mut canvas,
            &inputs(),
            &[0.0; Q_COUNT],
            &data,
            &mut shared,
        );
        assert!((0..60).all(|x| canvas.get(x, 32)[0] > 0.0));
    }

    #[test]
    fn per_point_code_places_points_and_carries_variables() {
        // A vertical line at x = 0.25; `n` counts points and carries from point to point.
        let mut wave = wave("wave_0_per_point1=x = 0.25; y = sample; n = n + 1; q5 = n;\n");
        let (samples, spectrum) = data();
        let data = WaveData {
            left: &samples,
            right: &samples,
            spectrum: &spectrum,
        };
        let mut canvas = Canvas::new(64, 64);
        let mut shared = Shared::new(1);
        draw_on(
            &mut wave,
            &mut canvas,
            &inputs(),
            &[0.0; Q_COUNT],
            &data,
            &mut shared,
        );
        assert!((1..60).all(|y| canvas.get(16, y)[0] > 0.0));
        assert_eq!(
            lit(&canvas),
            (0..64).filter(|y| canvas.get(16, *y)[0] > 0.0).count()
        );
        let n = wave.point_pool.slot("n");
        assert_eq!(wave.point_pool.get(n), 64.0);
    }

    #[test]
    fn t_values_flow_from_init_through_per_frame_to_points() {
        let mut wave = wave(
            "wave_0_init1=t1 = 0.75;\n\
             wave_0_per_frame1=t2 = t1 + 0.1; t1 = 0;\n\
             wave_0_per_point1=x = t2; y = 0.5;\n",
        );
        let mut shared = Shared::new(1);
        wave.init(&inputs(), &[0.0; Q_COUNT], &mut shared);
        let (samples, spectrum) = data();
        let data = WaveData {
            left: &samples,
            right: &samples,
            spectrum: &spectrum,
        };
        for _ in 0..2 {
            let mut canvas = Canvas::new(100, 100);
            draw_on(
                &mut wave,
                &mut canvas,
                &inputs(),
                &[0.0; Q_COUNT],
                &data,
                &mut shared,
            );
            // t1 resets to its init value each frame, so the wave stays at x = 0.85.
            assert!(canvas.get(85, 50)[0] > 0.0);
        }
    }

    fn lit_box(canvas: &Canvas) -> [usize; 4] {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..canvas.height() {
            for x in 0..canvas.width() {
                if canvas.get(x, y)[0] > 0.0 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        [x0, y0, x1, y1]
    }

    fn draw_sized(body: &str, width: usize, height: usize) -> Canvas {
        let mut wave = wave(body);
        let (samples, spectrum) = data();
        let data = WaveData {
            left: &samples,
            right: &samples,
            spectrum: &spectrum,
        };
        let mut canvas = Canvas::new(width, height);
        let mut shared = Shared::new(1);
        draw_on(
            &mut wave,
            &mut canvas,
            &inputs(),
            &[0.0; Q_COUNT],
            &data,
            &mut shared,
        );
        canvas
    }

    #[test]
    fn the_shorter_axis_is_stretched_by_the_aspect_ratio() {
        // Milkwave at 960x400 draws y = 0.4 on row 296; a tall canvas swaps the axes.
        let wide = draw_sized("wave_0_per_point1=x = 0.2 + 0.6*sample; y = 0.4;\n", 96, 40);
        assert_eq!(lit_box(&wide), [19, 29, 76, 29]);
        let tall = draw_sized("wave_0_per_point1=x = 0.6; y = 0.2 + 0.6*sample;\n", 40, 96);
        assert_eq!(lit_box(&tall), [29, 19, 29, 76]);
    }

    #[test]
    fn a_wave_is_full_strength_on_a_small_canvas() {
        let canvas = draw_sized("wave_0_per_point1=x = sample; y = 0.5;\n", 80, 48);
        assert_eq!(canvas.get(40, 24), [1.0; 3]);
    }

    #[test]
    fn a_circle_is_round_on_a_wide_canvas() {
        let canvas = draw_sized(
            "wave_0_per_point1=x = 0.5 + 0.2*cos(sample*6.2832); y = 0.5 + 0.2*sin(sample*6.2832);\n",
            160,
            90,
        );
        let [x0, y0, x1, y1] = lit_box(&canvas);
        let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
        assert!(w.abs_diff(h) <= 1 && w.abs_diff(64) <= 1, "{w}x{h}");
    }

    #[test]
    fn q_values_come_from_the_preset() {
        let mut wave = wave("wave_0_per_frame1=a = q3;\n");
        let (samples, spectrum) = data();
        let data = WaveData {
            left: &samples,
            right: &samples,
            spectrum: &spectrum,
        };
        let mut q = [0.0; Q_COUNT];
        let mut shared = Shared::new(1);
        let mut canvas = Canvas::new(32, 32);
        draw_on(&mut wave, &mut canvas, &inputs(), &q, &data, &mut shared);
        assert_eq!(lit(&canvas), 0);
        q[2] = 1.0;
        draw_on(&mut wave, &mut canvas, &inputs(), &q, &data, &mut shared);
        assert!(lit(&canvas) > 0);
    }

    #[test]
    fn spectrum_mode_reads_the_spectrum() {
        let mut wave =
            wave("wavecode_0_bSpectrum=1\nwavecode_0_smoothing=0\nwave_0_per_point1=y = value1;\n");
        let samples = vec![0.0; 512];
        let spectrum = vec![0.8; 512];
        let data = WaveData {
            left: &samples,
            right: &samples,
            spectrum: &spectrum,
        };
        let mut canvas = Canvas::new(50, 50);
        let mut shared = Shared::new(1);
        draw_on(
            &mut wave,
            &mut canvas,
            &inputs(),
            &[0.0; Q_COUNT],
            &data,
            &mut shared,
        );
        // y = 0.8 is about ten pixels below the top.
        assert!(canvas.get(25, 9)[0] > 0.0 || canvas.get(25, 10)[0] > 0.0);
    }

    #[test]
    fn a_huge_sep_reads_the_last_sample() {
        let mut wave = wave("wavecode_0_sep=1e300\nwavecode_0_smoothing=0\n");
        let (samples, spectrum) = data();
        let data = WaveData {
            left: &samples,
            right: &samples,
            spectrum: &spectrum,
        };
        let mut canvas = Canvas::new(32, 32);
        let mut shared = Shared::new(1);
        draw_on(
            &mut wave,
            &mut canvas,
            &inputs(),
            &[0.0; Q_COUNT],
            &data,
            &mut shared,
        );
        assert!(lit(&canvas) > 0);
    }

    #[test]
    fn too_few_samples_draw_nothing() {
        let mut wave = wave("wave_0_per_frame1=samples = 1;\n");
        let (samples, spectrum) = data();
        let data = WaveData {
            left: &samples,
            right: &samples,
            spectrum: &spectrum,
        };
        let mut canvas = Canvas::new(32, 32);
        let mut shared = Shared::new(1);
        draw_on(
            &mut wave,
            &mut canvas,
            &inputs(),
            &[0.0; Q_COUNT],
            &data,
            &mut shared,
        );
        assert_eq!(lit(&canvas), 0);
    }
}
