//! Custom shapes: filled, bordered polygons, optionally textured with the previous frame.

use crate::custom_wave::T_COUNT;
use crate::draw::DrawList;
use crate::eel::{Pool, Program};
use crate::equations::{
    CodeError, InputSlots, Inputs, Q_COUNT, Shared, compile, numbered_slots, read_slots,
    write_slots,
};
use crate::preset::CustomShape;
use crate::raster::Paint;

const MAX_INSTANCES: usize = 1024;

/// The shape variables, in the order of [`SHAPE_VARS`].
#[derive(Debug, Clone, Copy)]
enum S {
    Sides,
    Thick,
    Additive,
    X,
    Y,
    Rad,
    Ang,
    Textured,
    TexZoom,
    TexAng,
    R,
    G,
    B,
    A,
    R2,
    G2,
    B2,
    A2,
    BorderR,
    BorderG,
    BorderB,
    BorderA,
}

/// Variable name, file key and default of each shape variable.
const SHAPE_VARS: [(&str, &str, f64); 22] = [
    ("sides", "sides", 4.0),
    ("thick", "thickoutline", 0.0),
    ("additive", "additive", 0.0),
    ("x", "x", 0.5),
    ("y", "y", 0.5),
    ("rad", "rad", 0.1),
    ("ang", "ang", 0.0),
    ("textured", "textured", 0.0),
    ("tex_zoom", "tex_zoom", 1.0),
    ("tex_ang", "tex_ang", 0.0),
    ("r", "r", 1.0),
    ("g", "g", 0.0),
    ("b", "b", 0.0),
    ("a", "a", 1.0),
    ("r2", "r2", 0.0),
    ("g2", "g2", 1.0),
    ("b2", "b2", 0.0),
    ("a2", "a2", 0.0),
    ("border_r", "border_r", 1.0),
    ("border_g", "border_g", 1.0),
    ("border_b", "border_b", 1.0),
    ("border_a", "border_a", 0.1),
];

#[derive(Debug, Clone)]
pub(crate) struct ShapeRuntime {
    base: [f64; 22],
    instances: usize,
    pool: Pool,
    inputs: InputSlots,
    vars: [usize; 22],
    instance: usize,
    num_inst: usize,
    q: [usize; Q_COUNT],
    t: [usize; T_COUNT],
    init: Program,
    per_frame: Program,
    sticky_t: [f64; T_COUNT],
}

impl ShapeRuntime {
    /// Compiles an enabled custom shape; returns `Ok(None)` for a disabled slot.
    pub(crate) fn compile(
        shape: &CustomShape,
        index: usize,
    ) -> Result<Option<ShapeRuntime>, CodeError> {
        if shape.value("enabled", 0.0) == 0.0 {
            return Ok(None);
        }
        let base = SHAPE_VARS.map(|(_, key, default)| shape.value(key, default));
        let instances = shape
            .value("num_inst", 1.0)
            .clamp(1.0, MAX_INSTANCES as f64) as usize;
        let mut pool = Pool::default();
        let inputs = InputSlots::new(&mut pool);
        let vars = SHAPE_VARS.map(|(name, _, _)| pool.slot(name));
        let instance = pool.slot("instance");
        let num_inst = pool.slot("num_inst");
        let q = numbered_slots(&mut pool, "q");
        let t = numbered_slots(&mut pool, "t");
        let init = compile(&shape.init, &mut pool, &format!("shape_{index}_init"))?;
        let per_frame = compile(
            &shape.per_frame,
            &mut pool,
            &format!("shape_{index}_per_frame"),
        )?;
        Ok(Some(ShapeRuntime {
            base,
            instances,
            pool,
            inputs,
            vars,
            instance,
            num_inst,
            q,
            t,
            init,
            per_frame,
            sticky_t: [0.0; T_COUNT],
        }))
    }

    /// Runs the init code once, with the q values the preset's init code left.
    pub(crate) fn init(&mut self, inputs: &Inputs, q: &[f64; Q_COUNT], shared: &mut Shared) {
        self.inputs.write(&mut self.pool, inputs);
        write_slots(&mut self.pool, &self.vars, &self.base);
        write_slots(&mut self.pool, &self.q, q);
        self.pool.set(self.num_inst, self.instances as f64);
        self.pool.set(self.instance, 0.0);
        shared.run_init(&self.init, &mut self.pool);
        self.sticky_t = read_slots(&self.pool, &self.t);
    }

    /// Runs the per-frame code once per instance and draws each instance. It stops when
    /// the step's fuel or the pixel budget `pixels` runs out.
    pub(crate) fn draw(
        &mut self,
        list: &mut DrawList,
        inputs: &Inputs,
        q: &[f64; Q_COUNT],
        shared: &mut Shared,
        pixels: &mut u64,
    ) {
        self.inputs.write(&mut self.pool, inputs);
        self.pool.set(self.num_inst, self.instances as f64);
        for instance in 0..self.instances {
            write_slots(&mut self.pool, &self.vars, &self.base);
            write_slots(&mut self.pool, &self.q, q);
            write_slots(&mut self.pool, &self.t, &self.sticky_t);
            self.pool.set(self.instance, instance as f64);
            shared.run(&self.per_frame, &mut self.pool);
            if shared.fuel == 0 || *pixels == 0 {
                return;
            }
            let values = read_slots(&self.pool, &self.vars);
            draw_shape(list, &values, pixels);
        }
    }
}

fn paint(values: &[f64; 22], channels: [S; 4], additive: bool) -> Paint {
    let [r, g, b, a] = channels.map(|c| values[c as usize].clamp(0.0, 1.0) as f32);
    Paint {
        color: [r, g, b],
        alpha: a,
        additive,
    }
}

fn draw_shape(list: &mut DrawList, v: &[f64; 22], pixels: &mut u64) {
    let get = |s: S| v[s as usize];
    let sides = get(S::Sides).clamp(3.0, 100.0).floor() as usize;
    let additive = get(S::Additive) != 0.0;
    let center_paint = paint(v, [S::R, S::G, S::B, S::A], additive);
    let rim_paint = paint(v, [S::R2, S::G2, S::B2, S::A2], additive);
    let mut border_paint = paint(
        v,
        [S::BorderR, S::BorderG, S::BorderB, S::BorderA],
        additive,
    );
    border_paint.alpha *= list.line_weight();
    let (width, height) = (list.width() as f32, list.height() as f32);
    let center = list.to_pixels(get(S::X), get(S::Y));
    // `rad = 1` reaches half of the shorter side, as in MilkDrop.
    let radius = get(S::Rad) as f32 * width.min(height) * 0.5;
    if !(center[0].is_finite() && center[1].is_finite() && radius.is_finite()) {
        return;
    }
    // As measured on MilkDrop 2: the first corner sits at ang + 45 degrees and a larger
    // ang turns the shape clockwise on screen.
    let rim: Vec<[f32; 2]> = (0..=sides)
        .map(|k| {
            let angle = get(S::Ang) as f32
                + std::f32::consts::FRAC_PI_4
                + k as f32 * std::f32::consts::TAU / sides as f32;
            [
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]
        })
        .collect();

    if center_paint.alpha > 0.0 || rim_paint.alpha > 0.0 {
        let textured = get(S::Textured) != 0.0;
        let zoom = (get(S::TexZoom) as f32).abs().max(1e-3);
        let rad = get(S::Rad) as f32;
        let (sin, cos) = ((get(S::Ang) - get(S::TexAng)) as f32).sin_cos();
        // As measured on MilkDrop 2: the shape shows the previous frame around the
        // screen center, its rim at half the shorter side / tex_zoom whatever its
        // radius, turned by ang - tex_ang.
        let uv = |p: [f32; 2]| {
            let scale = 1.0 / (rad * zoom);
            let (dx, dy) = ((p[0] - center[0]) * scale, (p[1] - center[1]) * scale);
            [
                0.5 + (dx * cos + dy * sin) / width,
                0.5 + (dy * cos - dx * sin) / height,
            ]
        };
        for pair in rim.windows(2) {
            let corners = [center, pair[0], pair[1]];
            let uvs = textured.then(|| corners.map(uv));
            list.triangle(corners, [center_paint, rim_paint, rim_paint], uvs, pixels);
        }
    }
    if border_paint.alpha > 0.0 {
        let points: Vec<_> = rim.iter().map(|p| (*p, border_paint)).collect();
        list.polyline(&points, get(S::Thick) != 0.0);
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
            time: 0.0,
            fps: 30.0,
            frame: 0.0,
            progress: 0.0,
            levels: Levels::default(),
            mesh_x: 8.0,
            mesh_y: 6.0,
            pixels_x: 100.0,
            pixels_y: 100.0,
        }
    }

    fn shape(body: &str) -> ShapeRuntime {
        let preset = Preset::parse(&format!("shapecode_0_enabled=1\n{body}")).unwrap();
        ShapeRuntime::compile(&preset.shapes[0], 0)
            .unwrap()
            .unwrap()
    }

    fn draw(shape: &mut ShapeRuntime, previous: &Canvas) -> Canvas {
        let mut list = DrawList::new(100, 100);
        let mut shared = Shared::new(1);
        shape.init(&inputs(), &[0.0; Q_COUNT], &mut shared);
        shape.draw(&mut list, &inputs(), &[0.0; Q_COUNT], &mut shared, &mut {
            u64::MAX
        });
        let mut canvas = Canvas::new(100, 100);
        list.execute(&mut canvas, previous);
        canvas
    }

    #[test]
    fn huge_instanced_shapes_stop_at_the_pixel_budget() {
        let mut s = shape(
            "shapecode_0_num_inst=1024\nshapecode_0_sides=100\nshapecode_0_rad=5\nshapecode_0_a2=1\n",
        );
        let mut list = DrawList::new(100, 100);
        let mut shared = Shared::new(1);
        let mut pixels = 16 * 100 * 100;
        let start = std::time::Instant::now();
        s.draw(
            &mut list,
            &inputs(),
            &[0.0; Q_COUNT],
            &mut shared,
            &mut pixels,
        );
        assert_eq!(pixels, 0);
        assert!(start.elapsed().as_secs() < 2);
    }

    #[test]
    fn init_code_sees_num_inst() {
        let mut s = shape(
            "shapecode_0_num_inst=7\nshape_0_init1=t1 = num_inst;\nshape_0_per_frame1=seen = t1;\n",
        );
        draw(&mut s, &Canvas::new(10, 10));
        let seen = s.pool.slot("seen");
        assert_eq!(s.pool.get(seen), 7.0);
    }

    #[test]
    fn a_filled_shape_blends_center_to_rim_color() {
        let mut s = shape(
            "shapecode_0_sides=40\nshapecode_0_rad=0.8\nshapecode_0_r=1\nshapecode_0_g=0\nshapecode_0_b=0\n\
             shapecode_0_a=1\nshapecode_0_r2=0\nshapecode_0_g2=0\nshapecode_0_b2=1\nshapecode_0_a2=1\nshapecode_0_border_a=0\n",
        );
        let canvas = draw(&mut s, &Canvas::new(100, 100));
        let center = canvas.get(50, 50);
        let near_rim = canvas.get(87, 50);
        assert!(center[0] > 0.9 && center[2] < 0.1);
        assert!(near_rim[2] > 0.8);
        assert_eq!(canvas.get(2, 2), [0.0; 3]);
    }

    #[test]
    fn a_negative_rad_draws_the_shape_point_reflected() {
        let filled = |rad: &str, x, y| {
            let mut s = shape(&format!(
                "shapecode_0_sides=3\nshapecode_0_rad={rad}\nshapecode_0_a2=1\n"
            ));
            draw(&mut s, &Canvas::new(100, 100)).get(x, y)[0] > 0.0
        };
        assert!(filled("0.4", 61, 61) && !filled("0.4", 39, 39));
        assert!(filled("-0.4", 39, 39) && !filled("-0.4", 61, 61));
    }

    #[test]
    fn the_first_corner_sits_at_ang_plus_45_degrees_turning_clockwise() {
        let filled = |sides: u32, ang: f32, x, y| {
            let mut s = shape(&format!(
                "shapecode_0_sides={sides}\nshapecode_0_ang={ang}\nshapecode_0_rad=0.4\nshapecode_0_a2=1\n"
            ));
            draw(&mut s, &Canvas::new(100, 100)).get(x, y)[0] > 0.0
        };
        // A square with ang = 0 stands on its side: corners on the diagonals.
        assert!(filled(4, 0.0, 63, 63) && !filled(4, 0.0, 68, 50));
        // A triangle with ang = 45 degrees points straight down.
        let down = std::f32::consts::FRAC_PI_4;
        assert!(filled(3, down, 50, 67) && !filled(3, down, 50, 33));
    }

    #[test]
    fn y_counts_from_the_bottom() {
        let mut s = shape("shapecode_0_y=0.1\nshapecode_0_rad=0.05\nshapecode_0_a2=1\n");
        let canvas = draw(&mut s, &Canvas::new(100, 100));
        assert!(canvas.get(50, 90)[0] > 0.0);
        assert_eq!(canvas.get(50, 10), [0.0; 3]);
    }

    #[test]
    fn instances_run_the_code_once_each() {
        let mut s = shape(
            "shapecode_0_num_inst=4\nshapecode_0_rad=0.03\nshapecode_0_border_a=0\n\
             shape_0_per_frame1=x = 0.125 + instance*0.25; y = 0.5; total = total + 1;\n",
        );
        let canvas = draw(&mut s, &Canvas::new(100, 100));
        for x in [12, 37, 62, 87] {
            assert!(canvas.get(x, 50)[0] > 0.0, "instance at {x} missing");
        }
        let total = s.pool.slot("total");
        assert_eq!(s.pool.get(total), 4.0);
    }

    #[test]
    fn a_textured_shape_shows_the_previous_frame() {
        let mut previous = Canvas::new(100, 100);
        previous.fill([0.0, 1.0, 0.0]);
        let mut s = shape(
            "shapecode_0_textured=1\nshapecode_0_rad=0.3\nshapecode_0_r=1\nshapecode_0_g=1\nshapecode_0_b=1\n\
             shapecode_0_r2=1\nshapecode_0_g2=1\nshapecode_0_b2=1\nshapecode_0_a2=1\nshapecode_0_border_a=0\n",
        );
        let canvas = draw(&mut s, &previous);
        assert!(canvas.get(50, 50)[1] > 0.9);
        assert!(canvas.get(50, 50)[0] < 0.1);
    }

    #[test]
    fn a_textured_shape_maps_the_frame_center_to_its_center_scaled_by_rad_and_zoom() {
        // Red holds x and green holds y, so a pixel shows where it was sampled.
        let mut previous = Canvas::new(100, 100);
        for y in 0..100 {
            for x in 0..100 {
                previous.set(
                    x,
                    y,
                    [(x as f32 + 0.5) / 100.0, (y as f32 + 0.5) / 100.0, 0.0],
                );
            }
        }
        let sampled = |extra: &str| {
            let mut s = shape(&format!(
                "shapecode_0_textured=1\nshapecode_0_sides=60\nshapecode_0_x=0.25\nshapecode_0_rad=0.5\n\
                 shapecode_0_tex_zoom=1\nshapecode_0_r=1\nshapecode_0_g=1\nshapecode_0_b=1\nshapecode_0_a=1\n\
                 shapecode_0_r2=1\nshapecode_0_g2=1\nshapecode_0_b2=1\n\
                 shapecode_0_a2=1\nshapecode_0_border_a=0\n{extra}"
            ));
            let canvas = draw(&mut s, &previous);
            // 10 pixels left of the center at (25, 50), which samples 10 / (rad * tex_zoom) = 20 pixels away.
            canvas.get(15, 50)
        };
        let close = |a: f32, b: f32| (a - b).abs() < 0.02;
        let plain = sampled("");
        assert!(close(plain[0], 0.3) && close(plain[1], 0.5), "{plain:?}");
        let turned = sampled(&format!(
            "shapecode_0_ang={}\n",
            std::f32::consts::FRAC_PI_2
        ));
        assert!(close(turned[0], 0.5) && close(turned[1], 0.7), "{turned:?}");
    }

    #[test]
    fn the_border_is_drawn_without_a_fill() {
        let mut s = shape(
            "shapecode_0_a=0\nshapecode_0_a2=0\nshapecode_0_border_a=1\nshapecode_0_rad=0.3\nshapecode_0_sides=4\n",
        );
        let canvas = draw(&mut s, &Canvas::new(100, 100));
        assert_eq!(canvas.get(50, 50), [0.0; 3]);
        // The border is a one-pixel line, drawn weaker on this small canvas.
        assert!(canvas.pixels().iter().any(|p| p[0] > 0.2));
    }

    #[test]
    fn t_values_reset_to_the_init_values_for_each_instance() {
        let mut s = shape(
            "shapecode_0_num_inst=3\nshape_0_init1=t1 = 2;\nshape_0_per_frame1=t1 = t1 + 1; last = t1;\n",
        );
        draw(&mut s, &Canvas::new(10, 10));
        let last = s.pool.slot("last");
        assert_eq!(s.pool.get(last), 3.0);
    }
}
