//! The warp mesh: where each pixel of the new frame comes from in the previous one.

use crate::canvas::Canvas;
use crate::equations::{Motion, PresetCode, Shared};

/// The smallest zoom factor: a point that samples from farther away than this is off screen.
const MIN_ZOOM: f64 = 1e-9;
/// Each wave of `warp = 1` moves points by up to this much per step, in units of the
/// longer screen side.
const WARP_AMPLITUDE: f64 = 0.0035;

/// Timing and shape of the warp effect for one step.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WarpClock {
    pub(crate) time: f64,
    pub(crate) speed: f64,
    pub(crate) scale: f64,
}

/// A grid of points with their source coordinates in the previous frame.
#[derive(Debug, Clone)]
pub(crate) struct Mesh {
    cols: usize,
    rows: usize,
    /// Source texture coordinates, one per grid point, row by row.
    source: Vec<[f64; 2]>,
}

impl Mesh {
    /// A mesh with `cols` by `rows` cells.
    pub(crate) fn new(cols: usize, rows: usize) -> Mesh {
        let (cols, rows) = (cols.max(1), rows.max(1));
        let mut mesh = Mesh {
            cols,
            rows,
            source: vec![[0.0; 2]; (cols + 1) * (rows + 1)],
        };
        mesh.reset();
        mesh
    }

    /// The number of cells across and down; the grid has one more point each way.
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    pub(crate) fn cells(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// The screen position of a grid point, in `[0, 1]` with y down.
    pub(crate) fn position(&self, col: usize, row: usize) -> [f64; 2] {
        [col as f64 / self.cols as f64, row as f64 / self.rows as f64]
    }

    pub(crate) fn source(&self, col: usize, row: usize) -> [f64; 2] {
        self.source[row * (self.cols + 1) + col]
    }

    #[cfg(test)]
    pub(crate) fn set_source(&mut self, col: usize, row: usize, source: [f64; 2]) {
        self.source[row * (self.cols + 1) + col] = source;
    }

    /// Points every grid point at itself: no motion.
    pub(crate) fn reset(&mut self) {
        for row in 0..=self.rows {
            for col in 0..=self.cols {
                let p = self.position(col, row);
                self.source[row * (self.cols + 1) + col] = p;
            }
        }
    }

    /// Runs the per-vertex code for every grid point and stores where each point samples from.
    pub(crate) fn compute(
        &mut self,
        code: &mut PresetCode,
        shared: &mut Shared,
        clock: WarpClock,
        aspect: [f64; 2],
    ) {
        let waves = WarpWaves::new(clock);
        for row in 0..=self.rows {
            for col in 0..=self.cols {
                let [x, y] = self.position(col, row);
                let [px, py, rad, ang] = vertex_inputs([x, y], aspect);
                let motion = code.vertex([px, py, rad, ang], shared);
                self.source[row * (self.cols + 1) + col] =
                    source_point([x, y], rad, motion, &waves, aspect);
            }
        }
    }

    /// The source point of any screen position, interpolated from the grid.
    pub(crate) fn source_at(&self, x: f64, y: f64) -> [f64; 2] {
        let gx = (x.clamp(0.0, 1.0) * self.cols as f64).min(self.cols as f64 - 1e-9);
        let gy = (y.clamp(0.0, 1.0) * self.rows as f64).min(self.rows as f64 - 1e-9);
        let (col, row) = (gx.floor() as usize, gy.floor() as usize);
        let (tx, ty) = (gx - col as f64, gy - row as f64);
        let (a, b) = (self.source(col, row), self.source(col + 1, row));
        let (c, d) = (self.source(col, row + 1), self.source(col + 1, row + 1));
        std::array::from_fn(|k| {
            let top = a[k] + (b[k] - a[k]) * tx;
            let bottom = c[k] + (d[k] - c[k]) * tx;
            top + (bottom - top) * ty
        })
    }

    /// Draws the previous frame through the mesh into `out`, faded by `decay`.
    pub(crate) fn apply(&self, previous: &Canvas, out: &mut Canvas, decay: f32, wrap: bool) {
        let (width, height) = (out.width(), out.height());
        for py in 0..height {
            let gy = (py as f64 + 0.5) / height as f64 * self.rows as f64;
            let row = (gy.floor() as usize).min(self.rows - 1);
            let ty = gy - row as f64;
            for px in 0..width {
                let gx = (px as f64 + 0.5) / width as f64 * self.cols as f64;
                let col = (gx.floor() as usize).min(self.cols - 1);
                let tx = gx - col as f64;
                let (a, b) = (self.source(col, row), self.source(col + 1, row));
                let (c, d) = (self.source(col, row + 1), self.source(col + 1, row + 1));
                let lerp = |k: usize| {
                    let top = a[k] + (b[k] - a[k]) * tx;
                    let bottom = c[k] + (d[k] - c[k]) * tx;
                    top + (bottom - top) * ty
                };
                let color = previous.sample(lerp(0) as f32, lerp(1) as f32, wrap);
                out.set(px, py, color.map(|c| c * decay));
            }
        }
    }
}

/// The `x`, `y`, `rad` and `ang` the per-vertex code sees at screen point `p` (y down),
/// as measured on MilkDrop 2: `x` and `y` are in units of the longer side around the
/// center, so `rad` is 1 at the middle of the two short edges, and `ang` is in
/// `(-pi, pi]`, counterclockwise.
fn vertex_inputs(p: [f64; 2], aspect: [f64; 2]) -> [f64; 4] {
    let long = aspect[0].max(aspect[1]);
    let dx = (p[0] - 0.5) * aspect[0] / long;
    let dy = (0.5 - p[1]) * aspect[1] / long;
    [0.5 + dx, 0.5 - dy, 2.0 * dx.hypot(dy), dy.atan2(dx)]
}

/// The warp effect of one step: two plane waves per axis whose wave vectors drift with
/// time, as measured on MilkDrop 2.
#[derive(Debug, Clone, Copy)]
struct WarpWaves {
    t: f64,
    k: [f64; 4],
}

impl WarpWaves {
    fn new(clock: WarpClock) -> WarpWaves {
        let t = clock.time * clock.speed;
        let f = 1.0 / clock.scale.abs().max(0.01);
        let wave = |mean: f64, swing: f64, rate: f64, phase: f64| {
            f * (mean + swing * (rate * t + phase).cos())
        };
        WarpWaves {
            t,
            k: [
                wave(17.547, 6.004, 1.113, 0.701),
                wave(21.077, 6.004, 1.233, 2.980),
                wave(23.365, 8.012, 1.413, -2.589),
                wave(22.978, 8.002, 0.933, -1.297),
            ],
        }
    }

    /// The offset at screen point `p` (y down) for `warp = 1`, in units of [`WARP_AMPLITUDE`].
    fn offset(&self, p: [f64; 2]) -> [f64; 2] {
        let (t, [k0, k1, k2, k3]) = (self.t, self.k);
        let (x, y) = (p[0] - 0.5, p[1] - 0.5);
        [
            (k0 * x + k1 * y - 0.753 * t).cos() + (k2 * x + k3 * y + 0.3335 * t).sin(),
            (k2 * x - k3 * y + 0.825 * t).sin() + (k1 * x - k0 * y - 0.375 * t).cos(),
        ]
    }
}

/// Where the point at `p` samples from in the previous frame, given the motion values.
fn source_point(p: [f64; 2], rad: f64, m: Motion, waves: &WarpWaves, aspect: [f64; 2]) -> [f64; 2] {
    // Square units around the screen center, so that zoom and rotation stay round. MilkDrop 2
    // zooms about the screen center whatever `cx` and `cy` say.
    let mut u = (p[0] - 0.5) * aspect[0];
    let mut v = (p[1] - 0.5) * aspect[1];

    // As measured on MilkDrop 2, the zoom is raised to zoomexp^(2 rad - 1): plain zoom at
    // rad = 0.5, growing outward when zoomexp > 1. The power has no limit, so a zoomexp of
    // 0 pulls a disc of rad 0.5 into the center point and leaves the rest alone. A negative
    // zoomexp has no power: only a zoom of 1 survives it.
    let curve = if m.zoomexp < 0.0 {
        f64::NAN
    } else {
        m.zoomexp.powf(2.0 * rad - 1.0)
    };
    let factor = m.zoom.abs().max(1e-6).powf(curve);
    if factor.is_nan() {
        // MilkDrop 2 samples the corner of the frame for every such point.
        return [0.0, 0.0];
    }
    // A negative zoom mirrors the image through the center, so only the magnitude has a floor.
    let zoom = m.zoom.signum() * factor.max(MIN_ZOOM);
    u /= zoom;
    v /= zoom;

    // Stretch and rotation work about (cx, cy). MilkDrop 2 measures the offsets of cx, cy, dx
    // and dy in units of the longer side.
    let long = aspect[0].max(aspect[1]);
    let (ox, oy) = ((m.cx - 0.5) * long, (m.cy - 0.5) * long);
    u -= ox;
    v -= oy;
    if m.sx.abs() > 1e-9 {
        u /= m.sx;
    }
    if m.sy.abs() > 1e-9 {
        v /= m.sy;
    }

    // `rot` is in radians per step, as MilkDrop 2 turns it per frame.
    let angle = m.rot;
    let (sin, cos) = angle.sin_cos();
    // Sampling from a point turned the other way makes the image turn by `angle`.
    (u, v) = (u * cos - v * sin + ox, u * sin + v * cos + oy);

    if m.warp != 0.0 {
        let [wu, wv] = waves.offset(p);
        // The offset is the same in pixels on both axes, sized by the longer side.
        u += m.warp * WARP_AMPLITUDE * long * wu;
        v += m.warp * WARP_AMPLITUDE * long * wv;
    }

    let x = u / aspect[0] + 0.5 - m.dx * long / aspect[0];
    let y = v / aspect[1] + 0.5 - m.dy * long / aspect[1];
    // A source point this far off screen is noise anyway; the limit keeps the f32
    // conversion finite and precise.
    if x.is_finite() && y.is_finite() {
        [x.clamp(-16.0, 17.0), y.clamp(-16.0, 17.0)]
    } else {
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equations::Inputs;
    use crate::preset::Preset;

    const CLOCK: WarpClock = WarpClock {
        time: 0.0,
        speed: 1.0,
        scale: 1.0,
    };

    fn still() -> Motion {
        Motion {
            zoom: 1.0,
            zoomexp: 1.0,
            rot: 0.0,
            warp: 0.0,
            cx: 0.5,
            cy: 0.5,
            dx: 0.0,
            dy: 0.0,
            sx: 1.0,
            sy: 1.0,
        }
    }

    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
    }

    #[test]
    fn no_motion_samples_the_same_point() {
        let p = [0.3, 0.8];
        assert!(close(
            source_point(p, 0.5, still(), &WarpWaves::new(CLOCK), [1.0, 1.0]),
            p
        ));
    }

    #[test]
    fn zooming_in_samples_closer_to_the_center() {
        let m = Motion {
            zoom: 1.1,
            ..still()
        };
        let s = source_point([0.9, 0.5], 0.5, m, &WarpWaves::new(CLOCK), [1.0, 1.0]);
        assert!((s[0] - (0.5 + 0.4 / 1.1)).abs() < 1e-9);
    }

    #[test]
    fn zoom_exponent_edges_match_milkdrop_2_captures() {
        // Source points read from MilkDrop 2 at 640x360 with zoom = 1.1 (0.9 where noted).
        let aspect = [16.0 / 9.0, 1.0];
        let at = |zoom: f64, zoomexp: f64, pixel: [f64; 2]| {
            let p = [(pixel[0] + 0.5) / 640.0, (pixel[1] + 0.5) / 360.0];
            let [.., rad, _] = vertex_inputs(p, aspect);
            let m = Motion {
                zoom,
                zoomexp,
                ..still()
            };
            (p, source_point(p, rad, m, &WarpWaves::new(CLOCK), aspect))
        };
        let near =
            |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01;
        for (zoomexp, pixel, expected) in [
            (0.0, [240.0, 180.0], [0.5, 0.5]),
            (0.0, [320.0, 60.0], [0.5, 0.5]),
            (0.01, [240.0, 180.0], [0.451, 0.502]),
            (10.0, [40.0, 40.0], [0.3176, 0.3412]),
            (10.0, [600.0, 180.0], [0.757, 0.502]),
            (100.0, [600.0, 180.0], [0.522, 0.502]),
            (100.0, [40.0, 40.0], [0.5, 0.5]),
        ] {
            let (_, s) = at(1.1, zoomexp, pixel);
            assert!(near(s, expected), "zoomexp {zoomexp} at {pixel:?}: {s:?}");
        }
        // Outside the disc of zoomexp = 0 nothing moves.
        let (p, s) = at(1.1, 0.0, [100.0, 180.0]);
        assert!(close(s, p), "{s:?}");
        // A zoom below 1 raised without limit samples from far off screen, on the same side.
        let (_, s) = at(0.9, 100.0, [600.0, 300.0]);
        assert!(s[0] > 2.0 && s[1] > 2.0, "{s:?}");
        let (_, s) = at(0.9, 0.01, [330.0, 170.0]);
        assert!(s[0] > 2.0 && s[1] < -1.0, "{s:?}");
        // A negative zoomexp gives every point the frame corner, unless zoom is 1.
        for zoomexp in [-0.5, -1.0, -2.0] {
            assert_eq!(at(1.1, zoomexp, [300.0, 100.0]).1, [0.0, 0.0]);
            let (p, s) = at(1.0, zoomexp, [300.0, 100.0]);
            assert!(close(s, p), "{s:?}");
        }
    }

    #[test]
    fn every_zoom_and_zoom_exponent_gives_a_finite_source_point() {
        let values = [
            -1e300, -2.0, -1.0, -1e-300, 0.0, 1e-300, 0.5, 1.0, 2.0, 1e300,
        ];
        for zoom in values {
            for zoomexp in values {
                for p in [[0.0, 0.0], [0.5, 0.5], [0.5, 0.2], [0.75, 0.5], [1.0, 1.0]] {
                    let aspect = [16.0 / 9.0, 1.0];
                    let [.., rad, _] = vertex_inputs(p, aspect);
                    let m = Motion {
                        zoom,
                        zoomexp,
                        ..still()
                    };
                    let s = source_point(p, rad, m, &WarpWaves::new(CLOCK), aspect);
                    assert!(
                        s[0].is_finite() && s[1].is_finite(),
                        "{zoom} {zoomexp} {p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn negative_zoom_mirrors_through_the_center() {
        let m = Motion {
            zoom: -1.0,
            ..still()
        };
        let s = source_point(
            [0.9, 0.3],
            0.5,
            m,
            &WarpWaves::new(CLOCK),
            [16.0 / 9.0, 1.0],
        );
        assert!(close(s, [0.1, 0.7]), "{s:?}");
    }

    #[test]
    fn rot_and_dy_match_milkdrop_2_on_a_wide_screen() {
        // Displacements read from MilkDrop 2 at 640x360: rot = 0.1 at (0.1, 0.5) and dy = 0.02.
        let clock = WarpClock {
            time: 0.0,
            speed: 1.0,
            scale: 1.0,
        };
        let aspect = [16.0 / 9.0, 1.0];
        let near =
            |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 0.004 && (a[1] - b[1]).abs() < 0.004;
        let turned = Motion {
            rot: 0.1,
            ..still()
        };
        let s = source_point([0.1, 0.5], 0.4, turned, &WarpWaves::new(clock), aspect);
        assert!(near(s, [0.101, 0.431]), "{s:?}");
        let moved = Motion {
            dy: 0.02,
            ..still()
        };
        let s = source_point([0.5, 0.5], 0.0, moved, &WarpWaves::new(clock), aspect);
        assert!(near(s, [0.5, 0.465]), "{s:?}");
    }

    #[test]
    fn zoom_centers_on_the_screen_whatever_cx_and_cy_say() {
        // Read from MilkDrop 2 at 640x360: zoom = 1.3 with cx = 0.1, cy = 0.2.
        let m = Motion {
            zoom: 1.3,
            cx: 0.1,
            cy: 0.2,
            ..still()
        };
        let s = source_point(
            [0.1, 0.2],
            0.5,
            m,
            &WarpWaves::new(CLOCK),
            [16.0 / 9.0, 1.0],
        );
        assert!(near_milkdrop(s, [0.192, 0.272]), "{s:?}");
    }

    #[test]
    fn stretch_and_rotation_center_on_cx_cy_in_units_of_the_longer_side() {
        // Read from MilkDrop 2 at 640x360 and 360x640 with every motion value set.
        let m = Motion {
            zoom: 1.3,
            rot: 0.3,
            dx: 0.05,
            dy: 0.05,
            sx: 0.8,
            sy: 1.2,
            cx: 0.1,
            cy: 0.2,
            ..still()
        };
        let wide = [16.0 / 9.0, 1.0];
        let tall = [1.0, 16.0 / 9.0];
        for (aspect, p, expected) in [
            (wide, [0.1, 0.2], [0.120, 0.184]),
            (wide, [0.5, 0.5], [0.455, 0.565]),
            (tall, [0.1, 0.2], [0.153, 0.288]),
            (tall, [0.5, 0.5], [0.421, 0.536]),
        ] {
            let s = source_point(p, 0.5, m, &WarpWaves::new(CLOCK), aspect);
            assert!(near_milkdrop(s, expected), "{aspect:?} {p:?}: {s:?}");
        }
    }

    /// Within the 2/255 step of the 8-bit colors the MilkDrop 2 readings came through.
    fn near_milkdrop(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.008 && (a[1] - b[1]).abs() < 0.008
    }

    #[test]
    fn dx_moves_the_image_to_the_right() {
        let m = Motion {
            dx: 0.01,
            ..still()
        };
        // The pixel at x samples from x - dx, so content moves right.
        assert!(close(
            source_point([0.5, 0.5], 0.0, m, &WarpWaves::new(CLOCK), [1.0, 1.0]),
            [0.49, 0.5]
        ));
    }

    #[test]
    fn rotation_keeps_the_distance_in_square_units() {
        let m = Motion {
            rot: 1.0,
            ..still()
        };
        let aspect = [16.0 / 9.0, 1.0];
        let s = source_point([0.75, 0.5], 0.5, m, &WarpWaves::new(CLOCK), aspect);
        let before = (0.25 * aspect[0]).hypot(0.0);
        let after = ((s[0] - 0.5) * aspect[0]).hypot((s[1] - 0.5) * aspect[1]);
        assert!((before - after).abs() < 1e-9);
    }

    #[test]
    fn bad_motion_values_fall_back_to_no_motion() {
        let m = Motion {
            sx: 0.0,
            zoom: f64::INFINITY,
            ..still()
        };
        let p = [0.2, 0.2];
        let s = source_point(p, 0.4, m, &WarpWaves::new(CLOCK), [1.0, 1.0]);
        assert!(s[0].is_finite() && s[1].is_finite());
    }

    #[test]
    fn extreme_motion_stays_bounded() {
        for m in [
            Motion {
                dx: 1e300,
                ..still()
            },
            Motion {
                zoom: 1e-300,
                ..still()
            },
            Motion {
                zoom: 2.0,
                zoomexp: -50.0,
                ..still()
            },
            Motion {
                zoom: 2.0,
                zoomexp: 0.01,
                ..still()
            },
        ] {
            let s = source_point([0.5, 0.501], 0.001, m, &WarpWaves::new(CLOCK), [1.0, 1.0]);
            assert!(s.iter().all(|v| (-16.0..=17.0).contains(v)), "{s:?}");
        }
    }

    #[test]
    fn identity_mesh_with_full_decay_copies_the_image() {
        let mut previous = Canvas::new(8, 6);
        previous.set(3, 2, [1.0, 0.5, 0.0]);
        let mut out = Canvas::new(8, 6);
        Mesh::new(4, 3).apply(&previous, &mut out, 1.0, false);
        for (a, b) in out.pixels().iter().zip(previous.pixels()) {
            assert!(
                a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5),
                "{a:?} != {b:?}"
            );
        }
    }

    #[test]
    fn decay_fades_the_image() {
        let mut previous = Canvas::new(2, 2);
        previous.fill([1.0; 3]);
        let mut out = Canvas::new(2, 2);
        Mesh::new(2, 2).apply(&previous, &mut out, 0.5, false);
        assert!(out.pixels().iter().all(|p| (p[0] - 0.5).abs() < 1e-6));
    }

    #[test]
    fn vertex_inputs_match_the_guide() {
        let preset = Preset::parse("warp=0\nper_pixel_1=dx = rad; dy = ang;\n").unwrap();
        let mut code = PresetCode::compile(&preset).unwrap();
        let mut shared = Shared::new(1);
        let inputs = Inputs {
            time: 0.0,
            fps: 30.0,
            frame: 0.0,
            progress: 0.0,
            levels: Default::default(),
            mesh_x: 2.0,
            mesh_y: 2.0,
            pixels_x: 10.0,
            pixels_y: 10.0,
        };
        code.init(&inputs, &mut shared);
        code.run_frame(&inputs, &mut shared);
        let mut mesh = Mesh::new(2, 2);
        mesh.compute(&mut code, &mut shared, CLOCK, [1.0, 1.0]);
        // The top-middle point: rad 1 (the middle of an edge) and ang pi/2 (above the center).
        let top = mesh.source(1, 0);
        assert!((0.5 - top[0] - 1.0).abs() < 1e-9);
        assert!((0.0 - top[1] - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    }

    #[test]
    fn vertex_inputs_measure_y_in_widths_on_a_wide_screen() {
        // Read from MilkDrop 2 at 1280x720: rad 1 at the right edge, 0.5625 at the top and
        // bottom, ang -pi/2 below the center, y 0.219 at the top.
        let wide = [16.0 / 9.0, 1.0];
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let [_, _, rad, ang] = vertex_inputs([1.0, 0.5], wide);
        assert!(near(rad, 1.0) && near(ang, 0.0));
        let [x, y, rad, ang] = vertex_inputs([0.5, 0.0], wide);
        assert!(near(x, 0.5) && near(y, 0.21875) && near(rad, 0.5625));
        assert!(near(ang, std::f64::consts::FRAC_PI_2));
        let [_, y, _, ang] = vertex_inputs([0.5, 1.0], wide);
        assert!(near(y, 0.78125) && near(ang, -std::f64::consts::FRAC_PI_2));
    }

    #[test]
    fn vertex_inputs_measure_x_in_heights_on_a_tall_screen() {
        // Read from MilkDrop 2 at 360x640: rad 1 at the top and bottom edges, 0.5625 at the
        // left and right, x 0.219 at the left, y 0 at the top.
        let tall = [1.0, 16.0 / 9.0];
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let [x, y, rad, ang] = vertex_inputs([0.5, 0.0], tall);
        assert!(near(x, 0.5) && near(y, 0.0) && near(rad, 1.0));
        assert!(near(ang, std::f64::consts::FRAC_PI_2));
        let [x, y, rad, ang] = vertex_inputs([0.0, 0.5], tall);
        assert!(near(x, 0.21875) && near(y, 0.5) && near(rad, 0.5625));
        assert!(near(ang, std::f64::consts::PI));
    }

    #[test]
    fn zoomexp_raises_the_zoom_to_zoomexp_to_the_2_rad_minus_1() {
        // MilkDrop 2 at zoom 1.05, zoomexp 3 zooms by 1.05^2.843 at rad 0.975 and by
        // 1.05 at rad 0.5.
        let m = Motion {
            zoom: 1.05,
            zoomexp: 3.0,
            ..still()
        };
        let zoom_at = |rad: f64| {
            let s = source_point([0.9, 0.5], rad, m, &WarpWaves::new(CLOCK), [1.0, 1.0]);
            0.4 / (s[0] - 0.5)
        };
        assert!((zoom_at(0.975).ln() / 1.05f64.ln() - 2.843).abs() < 0.01);
        assert!((zoom_at(0.5) - 1.05).abs() < 1e-9);
    }

    #[test]
    fn the_warp_effect_matches_milkdrop_2() {
        // Offsets read from MilkDrop 2 at 1280x720 with warp = 1: a still field at scale 1,
        // and a moving one at scale 2.853, 4.675 s in.
        let wide = [16.0 / 9.0, 1.0];
        let warp = Motion {
            warp: 1.0,
            ..still()
        };
        let still_clock = WarpClock {
            time: 0.0,
            speed: 0.0,
            scale: 1.0,
        };
        let moving = WarpClock {
            time: 4.675,
            speed: 1.0,
            scale: 2.853,
        };
        let cases = [
            (still_clock, [0.2504, 0.2507], [-0.00045, 0.00417]),
            (still_clock, [0.5004, 0.5007], [0.00345, 0.00618]),
            (still_clock, [0.7816, 0.6951], [-0.00387, 0.00473]),
            (still_clock, [0.1566, 0.8340], [-0.00136, 0.00002]),
            (moving, [0.2504, 0.2507], [-0.00071, -0.00008]),
            (moving, [0.7816, 0.6951], [0.00023, -0.00699]),
        ];
        for (clock, p, offset) in cases {
            let s = source_point(p, 0.5, warp, &WarpWaves::new(clock), wide);
            let got = [s[0] - p[0], s[1] - p[1]];
            assert!(
                (got[0] - offset[0]).abs() < 4e-4 && (got[1] - offset[1]).abs() < 4e-4,
                "{p:?}: {got:?} vs {offset:?}"
            );
        }
    }
}
