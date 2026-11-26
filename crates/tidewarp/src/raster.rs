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

/// The bounding box of a triangle, clipped to a `width` by `height` canvas, as
/// `[min_x, max_x, min_y, max_y]`.
pub(crate) fn bounds(width: usize, height: usize, corners: [[f32; 2]; 3]) -> [i64; 4] {
    let [a, b, c] = corners;
    [
        a[0].min(b[0]).min(c[0]).floor().max(0.0) as i64,
        a[0].max(b[0]).max(c[0]).ceil().min(width as f32) as i64,
        a[1].min(b[1]).min(c[1]).floor().max(0.0) as i64,
        a[1].max(b[1]).max(c[1]).ceil().min(height as f32) as i64,
    ]
}

/// Calls `pixel` with each pixel whose center is inside the triangle, and its
/// barycentric weights for the three corners.
fn fill(
    canvas: &mut Canvas,
    corners: [[f32; 2]; 3],
    mut pixel: impl FnMut(&mut Canvas, i64, i64, [f32; 3]),
) {
    let [a, b, c] = corners;
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
    if area.abs() < 1e-6 || !area.is_finite() {
        return;
    }
    let [min_x, max_x, min_y, max_y] = bounds(canvas.width(), canvas.height(), corners);
    for y in min_y..max_y {
        for x in min_x..max_x {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let w0 = ((b[0] - p[0]) * (c[1] - p[1]) - (c[0] - p[0]) * (b[1] - p[1])) / area;
            let w1 = ((c[0] - p[0]) * (a[1] - p[1]) - (a[0] - p[0]) * (c[1] - p[1])) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            pixel(canvas, x, y, [w0, w1, w2]);
        }
    }
}

/// The paint at barycentric weights `w` between three corner paints.
fn mix(paints: [Paint; 3], w: [f32; 3]) -> Paint {
    let [pa, pb, pc] = paints;
    Paint {
        color: std::array::from_fn(|k| {
            pa.color[k] * w[0] + pb.color[k] * w[1] + pc.color[k] * w[2]
        }),
        alpha: pa.alpha * w[0] + pb.alpha * w[1] + pc.alpha * w[2],
        additive: pa.additive,
    }
}

/// A filled triangle with paint interpolated between its corners.
pub(crate) fn triangle(canvas: &mut Canvas, corners: [[f32; 2]; 3], paints: [Paint; 3]) {
    fill(canvas, corners, |canvas, x, y, w| {
        blend(canvas, x, y, mix(paints, w));
    });
}

/// A filled triangle that shows `previous` at the interpolated `uvs`, tinted by the
/// interpolated paint.
pub(crate) fn textured_triangle(
    canvas: &mut Canvas,
    previous: &Canvas,
    corners: [[f32; 2]; 3],
    uvs: [[f32; 2]; 3],
    paints: [Paint; 3],
) {
    let [ua, ub, uc] = uvs;
    fill(canvas, corners, |canvas, x, y, w| {
        let u = ua[0] * w[0] + ub[0] * w[1] + uc[0] * w[2];
        let v = ua[1] * w[0] + ub[1] * w[1] + uc[1] * w[2];
        let texel = previous.sample(u, v, true);
        let tint = mix(paints, w);
        let paint = Paint {
            color: std::array::from_fn(|k| texel[k] * tint.color[k]),
            ..tint
        };
        blend(canvas, x, y, paint);
    });
}

/// Fills a frame `thickness` pixels wide that starts `inset` pixels from the edges.
pub(crate) fn frame(canvas: &mut Canvas, inset: usize, thickness: usize, paint: Paint) {
    let (w, h) = (canvas.width(), canvas.height());
    if thickness == 0 || paint.alpha <= 0.0 || inset * 2 >= w.min(h) {
        return;
    }
    let outer_x = inset..w - inset;
    let outer_y = inset..h - inset;
    let inner_x = (inset + thickness).min(w)..w.saturating_sub(inset + thickness);
    let inner_y = (inset + thickness).min(h)..h.saturating_sub(inset + thickness);
    for y in outer_y {
        for x in outer_x.clone() {
            if inner_x.contains(&x) && inner_y.contains(&y) {
                continue;
            }
            blend(canvas, x as i64, y as i64, paint);
        }
    }
}

/// Radius of the darkened center, as a fraction of the shorter side.
pub(crate) const CENTER_RADIUS: f32 = 0.12;
/// How much the very center is dimmed per step.
pub(crate) const CENTER_DIM: f32 = 0.04;

/// Dims a small area at the center, most at the very center.
pub(crate) fn darken_center(canvas: &mut Canvas) {
    let (w, h) = (canvas.width(), canvas.height());
    let radius = CENTER_RADIUS * w.min(h) as f32;
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let (x0, x1) = (
        (cx - radius).floor().max(0.0) as usize,
        ((cx + radius).ceil() as usize).min(w),
    );
    let (y0, y1) = (
        (cy - radius).floor().max(0.0) as usize,
        ((cy + radius).ceil() as usize).min(h),
    );
    for y in y0..y1 {
        for x in x0..x1 {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            if d < radius {
                let factor = 1.0 - CENTER_DIM * (1.0 - d / radius);
                let p = canvas.get(x, y);
                canvas.set(x, y, p.map(|c| c * factor));
            }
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
            [[0.0, 0.0], [20.0, 0.0], [0.0, 20.0]],
            [red, blue, red],
        );
        assert!(canvas.get(1, 1)[0] > 0.8);
        assert!(canvas.get(17, 1)[2] > 0.8);
        assert_eq!(canvas.get(18, 18), [0.0; 3]);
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
}
