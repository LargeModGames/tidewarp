//! Drawing primitives on a canvas: blended pixels, lines, dots and filled triangles.

use crate::canvas::{Canvas, Rgb};

/// How a drawn color combines with what is already on the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Paint {
    pub(crate) color: Rgb,
    pub(crate) alpha: f32,
    pub(crate) additive: bool,
}

impl Paint {
    pub(crate) fn lerp(self, other: Paint, t: f32) -> Paint {
        Paint {
            color: std::array::from_fn(|k| self.color[k] + (other.color[k] - self.color[k]) * t),
            alpha: self.alpha + (other.alpha - self.alpha) * t,
            additive: self.additive,
        }
    }
}

/// Lines and dots are full strength on a canvas whose shorter side has this many pixels.
const REFERENCE_SIDE: f32 = 360.0;
/// Lines never get weaker than this, however small the canvas.
const MIN_LINE_WEIGHT: f32 = 0.25;

/// Alpha factor for one-pixel lines and dots. On a small canvas a one-pixel line covers
/// a larger part of the image, so it is drawn weaker to add about the same light.
pub(crate) fn line_weight(canvas: &Canvas) -> f32 {
    (canvas.width().min(canvas.height()) as f32 / REFERENCE_SIDE).clamp(MIN_LINE_WEIGHT, 1.0)
}

/// Converts screen coordinates (`[0, 1]`, y up) to pixel coordinates (y down).
pub(crate) fn to_pixels(canvas: &Canvas, x: f64, y: f64) -> [f32; 2] {
    [
        (x * canvas.width() as f64) as f32,
        ((1.0 - y) * canvas.height() as f64) as f32,
    ]
}

pub(crate) fn blend(canvas: &mut Canvas, x: i64, y: i64, paint: Paint) {
    if x < 0 || y < 0 || x >= canvas.width() as i64 || y >= canvas.height() as i64 {
        return;
    }
    let alpha = paint.alpha.clamp(0.0, 1.0);
    if alpha <= 0.0 || !alpha.is_finite() {
        return;
    }
    let (x, y) = (x as usize, y as usize);
    let old = canvas.get(x, y);
    let new = std::array::from_fn(|k| {
        let c = paint.color[k];
        let c = if c.is_finite() {
            c.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if paint.additive {
            (old[k] + c * alpha).min(1.0)
        } else {
            old[k] + (c - old[k]) * alpha
        }
    });
    canvas.set(x, y, new);
}

/// A one-pixel dot, or a 2x2 dot when `thick`.
pub(crate) fn dot(canvas: &mut Canvas, p: [f32; 2], paint: Paint, thick: bool) {
    if !(p[0].is_finite() && p[1].is_finite()) {
        return;
    }
    let (x, y) = (p[0].floor() as i64, p[1].floor() as i64);
    blend(canvas, x, y, paint);
    if thick {
        blend(canvas, x + 1, y, paint);
        blend(canvas, x, y + 1, paint);
        blend(canvas, x + 1, y + 1, paint);
    }
}

/// A line from `a` to `b` whose paint blends from `pa` to `pb`. The end pixel is left out
/// so that joined segments do not blend their shared point twice.
pub(crate) fn line(
    canvas: &mut Canvas,
    a: [f32; 2],
    b: [f32; 2],
    pa: Paint,
    pb: Paint,
    thick: bool,
) {
    if !(a.iter().chain(&b).all(|v| v.is_finite())) {
        return;
    }
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let Some((t0, t1)) = clip(a, [dx, dy], canvas) else {
        return;
    };
    let (start, length) = ([a[0] + dx * t0, a[1] + dy * t0], t1 - t0);
    let steps = ((dx.abs().max(dy.abs()) * length).ceil() as usize).max(1);
    let mut last = None;
    for i in 0..steps {
        let s = i as f32 / steps as f32;
        let p = [start[0] + dx * length * s, start[1] + dy * length * s];
        let pixel = (p[0].floor() as i64, p[1].floor() as i64);
        if last == Some(pixel) {
            continue;
        }
        last = Some(pixel);
        dot(canvas, p, pa.lerp(pb, t0 + length * s), thick);
    }
}

/// Clips the segment `a + t * d`, `t` in `[0, 1]`, to the canvas plus a two-pixel margin
/// (Liang-Barsky). Returns the visible range of `t`, or `None` when nothing is visible.
fn clip(a: [f32; 2], d: [f32; 2], canvas: &Canvas) -> Option<(f32, f32)> {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    let limits = [
        (-d[0], a[0] + 2.0),
        (d[0], canvas.width() as f32 + 2.0 - a[0]),
        (-d[1], a[1] + 2.0),
        (d[1], canvas.height() as f32 + 2.0 - a[1]),
    ];
    for (p, q) in limits {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    (t0 <= t1).then_some((t0, t1))
}

/// Charges the bounding box of a triangle, clipped to the canvas, against `pixels`.
/// Returns the box as `[min_x, max_x, min_y, max_y]`, or `None` when the budget is spent.
pub(crate) fn spend_pixels(
    canvas: &Canvas,
    corners: [[f32; 2]; 3],
    pixels: &mut u64,
) -> Option<[i64; 4]> {
    let [a, b, c] = corners;
    let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as i64;
    let max_x = a[0].max(b[0]).max(c[0]).ceil().min(canvas.width() as f32) as i64;
    let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as i64;
    let max_y = a[1].max(b[1]).max(c[1]).ceil().min(canvas.height() as f32) as i64;
    let area = (max_x - min_x).max(0) as u64 * (max_y - min_y).max(0) as u64;
    if area > *pixels {
        *pixels = 0;
        return None;
    }
    *pixels -= area;
    Some([min_x, max_x, min_y, max_y])
}

/// A connected line through `points`, each with its own paint.
pub(crate) fn polyline(canvas: &mut Canvas, points: &[([f32; 2], Paint)], thick: bool) {
    for pair in points.windows(2) {
        line(canvas, pair[0].0, pair[1].0, pair[0].1, pair[1].1, thick);
    }
    if let Some((p, paint)) = points.last() {
        dot(canvas, *p, *paint, thick);
    }
}

/// A filled triangle with paint interpolated between its corners. Its bounding box is
/// charged against the pixel budget `pixels`.
pub(crate) fn triangle(canvas: &mut Canvas, corners: [([f32; 2], Paint); 3], pixels: &mut u64) {
    let [(a, pa), (b, pb), (c, pc)] = corners;
    if !(a.iter().chain(&b).chain(&c).all(|v| v.is_finite())) {
        return;
    }
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
    if area.abs() < 1e-6 {
        return;
    }
    let Some([min_x, max_x, min_y, max_y]) = spend_pixels(canvas, [a, b, c], pixels) else {
        return;
    };
    for y in min_y..max_y {
        for x in min_x..max_x {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let w0 = ((b[0] - p[0]) * (c[1] - p[1]) - (c[0] - p[0]) * (b[1] - p[1])) / area;
            let w1 = ((c[0] - p[0]) * (a[1] - p[1]) - (a[0] - p[0]) * (c[1] - p[1])) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let paint = Paint {
                color: std::array::from_fn(|k| {
                    pa.color[k] * w0 + pb.color[k] * w1 + pc.color[k] * w2
                }),
                alpha: pa.alpha * w0 + pb.alpha * w1 + pc.alpha * w2,
                additive: pa.additive,
            };
            blend(canvas, x, y, paint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Paint = Paint {
        color: [1.0; 3],
        alpha: 1.0,
        additive: false,
    };

    fn lit(canvas: &Canvas) -> usize {
        canvas.pixels().iter().filter(|p| p[0] > 0.0).count()
    }

    #[test]
    fn a_line_covers_the_pixels_between_its_ends() {
        let mut canvas = Canvas::new(10, 10);
        line(&mut canvas, [0.5, 5.5], [9.5, 5.5], WHITE, WHITE, false);
        assert!((0..9).all(|x| canvas.get(x, 5)[0] == 1.0));
        assert_eq!(lit(&canvas), 9);
    }

    #[test]
    fn thick_lines_cover_more_pixels() {
        let mut thin = Canvas::new(10, 10);
        let mut thick = Canvas::new(10, 10);
        line(&mut thin, [1.0, 1.0], [8.0, 6.0], WHITE, WHITE, false);
        line(&mut thick, [1.0, 1.0], [8.0, 6.0], WHITE, WHITE, true);
        assert!(lit(&thick) > lit(&thin));
    }

    #[test]
    fn alpha_and_additive_blending() {
        let mut canvas = Canvas::new(1, 1);
        canvas.fill([0.5; 3]);
        blend(
            &mut canvas,
            0,
            0,
            Paint {
                alpha: 0.5,
                ..WHITE
            },
        );
        assert_eq!(canvas.get(0, 0), [0.75; 3]);
        blend(
            &mut canvas,
            0,
            0,
            Paint {
                additive: true,
                alpha: 0.5,
                ..WHITE
            },
        );
        assert_eq!(canvas.get(0, 0), [1.0; 3]);
    }

    #[test]
    fn drawing_outside_or_with_bad_numbers_is_ignored() {
        let mut canvas = Canvas::new(4, 4);
        line(
            &mut canvas,
            [-100.0, -100.0],
            [-50.0, -80.0],
            WHITE,
            WHITE,
            true,
        );
        line(
            &mut canvas,
            [f32::NAN, 0.0],
            [2.0, 2.0],
            WHITE,
            WHITE,
            false,
        );
        dot(&mut canvas, [f32::INFINITY, 1.0], WHITE, false);
        blend(
            &mut canvas,
            1,
            1,
            Paint {
                alpha: f32::NAN,
                ..WHITE
            },
        );
        assert_eq!(lit(&canvas), 0);
        // A line with huge coordinates is clamped to a bounded number of steps.
        line(&mut canvas, [0.0, 0.0], [1e30, 1e30], WHITE, WHITE, false);
    }

    #[test]
    fn a_triangle_fills_its_inside_with_interpolated_color() {
        let mut canvas = Canvas::new(20, 20);
        let red = Paint {
            color: [1.0, 0.0, 0.0],
            ..WHITE
        };
        let blue = Paint {
            color: [0.0, 0.0, 1.0],
            ..WHITE
        };
        triangle(
            &mut canvas,
            [([0.0, 0.0], red), ([20.0, 0.0], blue), ([0.0, 20.0], red)],
            &mut { u64::MAX },
        );
        assert!(canvas.get(1, 1)[0] > 0.8);
        assert!(canvas.get(17, 1)[2] > 0.8);
        assert_eq!(canvas.get(18, 18), [0.0; 3]);
    }

    #[test]
    fn triangles_stop_when_the_pixel_budget_is_spent() {
        let mut canvas = Canvas::new(20, 20);
        let corners = [
            ([0.0, 0.0], WHITE),
            ([20.0, 0.0], WHITE),
            ([0.0, 20.0], WHITE),
        ];
        let mut pixels = 300;
        triangle(&mut canvas, corners, &mut pixels);
        assert_eq!(pixels, 0);
        assert_eq!(canvas.get(1, 1), [0.0; 3]);
        let mut pixels = 400;
        triangle(&mut canvas, corners, &mut pixels);
        assert_eq!(pixels, 0);
        assert_eq!(canvas.get(1, 1), [1.0; 3]);
    }

    #[test]
    fn long_lines_are_clipped_without_gaps() {
        let mut canvas = Canvas::new(20, 20);
        // A line from far off screen across row 10: every visible pixel is drawn.
        line(&mut canvas, [-1e6, 10.5], [1e6, 10.5], WHITE, WHITE, false);
        assert!((0..20).all(|x| canvas.get(x, 10)[0] == 1.0));
        let mut off = Canvas::new(20, 20);
        line(&mut off, [-1e6, -50.0], [1e6, -50.0], WHITE, WHITE, false);
        assert!(off.pixels().iter().all(|p| *p == [0.0; 3]));
    }

    #[test]
    fn lines_are_weaker_on_small_canvases() {
        assert_eq!(line_weight(&Canvas::new(1920, 1080)), 1.0);
        assert_eq!(line_weight(&Canvas::new(320, 180)), 0.5);
        assert_eq!(line_weight(&Canvas::new(80, 48)), MIN_LINE_WEIGHT);
    }

    #[test]
    fn screen_coordinates_put_y_up() {
        let canvas = Canvas::new(100, 50);
        assert_eq!(to_pixels(&canvas, 0.25, 1.0), [25.0, 0.0]);
        assert_eq!(to_pixels(&canvas, 0.0, 0.0), [0.0, 50.0]);
    }
}
