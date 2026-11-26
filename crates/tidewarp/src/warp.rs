//! The warp mesh: where each pixel of the new frame comes from in the previous one.

use crate::canvas::Canvas;
use crate::equations::{Motion, PresetCode, Shared};

/// The zoom curve of `zoomexp` never raises `zoom` to a higher power than this.
const MAX_ZOOM_CURVE: f64 = 8.0;
/// `warp = 1` moves points by up to about this much per step, in screen units.
const WARP_AMPLITUDE: f64 = 0.004;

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
        for row in 0..=self.rows {
            for col in 0..=self.cols {
                let [x, y] = self.position(col, row);
                let (du, dv) = (x - 0.5, 0.5 - y);
                let rad = (du * du + dv * dv).sqrt() / std::f64::consts::FRAC_1_SQRT_2;
                let ang = dv.atan2(du).rem_euclid(std::f64::consts::TAU);
                let motion = code.vertex([x, y, rad, ang], shared);
                self.source[row * (self.cols + 1) + col] =
                    source_point([x, y], rad, motion, clock, aspect);
            }
        }
    }

    /// Moves every source point toward its own position; 1 keeps the motion, 0 removes it.
    pub(crate) fn scale_motion(&mut self, factor: f64) {
        for row in 0..=self.rows {
            for col in 0..=self.cols {
                let p = self.position(col, row);
                let s = &mut self.source[row * (self.cols + 1) + col];
                *s = [p[0] + (s[0] - p[0]) * factor, p[1] + (s[1] - p[1]) * factor];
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

    /// Each point's motion this step, in screen units: position minus source.
    pub(crate) fn displacements(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        (0..=self.rows).flat_map(move |row| {
            (0..=self.cols).map(move |col| {
                let p = self.position(col, row);
                let s = self.source(col, row);
                [p[0] - s[0], p[1] - s[1]]
            })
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

/// Where the point at `p` samples from in the previous frame, given the motion values.
fn source_point(p: [f64; 2], rad: f64, m: Motion, clock: WarpClock, aspect: [f64; 2]) -> [f64; 2] {
    // Work in square units around the motion center so that zoom and rotation stay round.
    let mut u = (p[0] - m.cx) * aspect[0];
    let mut v = (p[1] - m.cy) * aspect[1];

    // The zoom grows with the radius when zoomexp > 1 and shrinks when it is < 1. The
    // limits keep the curve from exploding at the center for small zoomexp.
    let curve = rad
        .max(0.05)
        .powf((m.zoomexp - 1.0).clamp(-4.0, 4.0))
        .min(MAX_ZOOM_CURVE);
    let zoom = m.zoom.max(1e-6).powf(curve);
    u /= zoom;
    v /= zoom;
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
    (u, v) = (u * cos - v * sin, u * sin + v * cos);

    if m.warp != 0.0 {
        let t = clock.time * clock.speed;
        let f = 1.0 / clock.scale.abs().max(0.01);
        let (x, y) = (p[0], p[1]);
        let wu = (t * 1.13 + y * f * 4.1).sin() + (t * 0.73 - x * f * 3.7).cos();
        let wv = (t * 0.97 + x * f * 4.3).cos() + (t * 1.29 + y * f * 3.3).sin();
        u += m.warp * WARP_AMPLITUDE * 0.5 * wu * aspect[0];
        v += m.warp * WARP_AMPLITUDE * 0.5 * wv * aspect[1];
    }

    let x = u / aspect[0] + m.cx - m.dx;
    // MilkDrop 2 measures `dy` in widths, like `dx`.
    let y = v / aspect[1] + m.cy - m.dy * aspect[0] / aspect[1];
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
        assert!(close(source_point(p, 0.5, still(), CLOCK, [1.0, 1.0]), p));
    }

    #[test]
    fn zooming_in_samples_closer_to_the_center() {
        let m = Motion {
            zoom: 1.1,
            ..still()
        };
        let s = source_point([0.9, 0.5], 0.5, m, CLOCK, [1.0, 1.0]);
        assert!((s[0] - (0.5 + 0.4 / 1.1)).abs() < 1e-9);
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
        let s = source_point([0.1, 0.5], 0.4, turned, clock, aspect);
        assert!(near(s, [0.101, 0.431]), "{s:?}");
        let moved = Motion {
            dy: 0.02,
            ..still()
        };
        let s = source_point([0.5, 0.5], 0.0, moved, clock, aspect);
        assert!(near(s, [0.5, 0.465]), "{s:?}");
    }

    #[test]
    fn dx_moves_the_image_to_the_right() {
        let m = Motion {
            dx: 0.01,
            ..still()
        };
        // The pixel at x samples from x - dx, so content moves right.
        assert!(close(
            source_point([0.5, 0.5], 0.0, m, CLOCK, [1.0, 1.0]),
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
        let s = source_point([0.75, 0.5], 0.5, m, CLOCK, aspect);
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
        let s = source_point(p, 0.4, m, CLOCK, [1.0, 1.0]);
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
            let s = source_point([0.5, 0.501], 0.001, m, CLOCK, [1.0, 1.0]);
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
    fn scale_motion_zero_removes_all_motion() {
        let preset = Preset::parse("zoom=1.2\nrot=0.5\n").unwrap();
        let mut code = PresetCode::compile(&preset).unwrap();
        let mut shared = Shared::new(1);
        let inputs = Inputs {
            time: 0.0,
            fps: 30.0,
            frame: 0.0,
            progress: 0.0,
            levels: Default::default(),
            mesh_x: 4.0,
            mesh_y: 4.0,
            pixels_x: 64.0,
            pixels_y: 64.0,
        };
        code.init(&inputs, &mut shared);
        code.run_frame(&inputs, &mut shared);
        let mut mesh = Mesh::new(4, 4);
        mesh.compute(&mut code, &mut shared, CLOCK, [1.0, 1.0]);
        assert!(mesh.displacements().any(|d| d[0].abs() > 1e-6));
        mesh.scale_motion(0.0);
        assert!(
            mesh.displacements()
                .all(|d| d[0].abs() < 1e-12 && d[1].abs() < 1e-12)
        );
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
        // The top-middle point: rad 0.707 (the middle of an edge) and ang pi/2 (above the center).
        let top = mesh.source(1, 0);
        let expected_rad = 0.5 / std::f64::consts::FRAC_1_SQRT_2;
        assert!((0.5 - top[0] - expected_rad).abs() < 1e-9);
        assert!((0.0 - top[1] - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    }
}
