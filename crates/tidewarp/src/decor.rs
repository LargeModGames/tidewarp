//! Borders, motion vectors and the darkened center.

use crate::canvas::Canvas;
use crate::raster::{Paint, blend, line, line_weight};
use crate::vars::{FrameParams, V};
use crate::warp::Mesh;

/// A motion vector shows this many steps of motion when `mv_l = 1`.
const VECTOR_STEPS: f64 = 4.0;
/// Radius of the darkened center, as a fraction of the shorter side.
const CENTER_RADIUS: f32 = 0.12;
/// How much the very center is dimmed per step.
const CENTER_DIM: f32 = 0.04;

fn paint(params: &FrameParams, channels: [V; 4]) -> Paint {
    let [r, g, b, a] = channels.map(|v| params.get(v).clamp(0.0, 1.0) as f32);
    Paint {
        color: [r, g, b],
        alpha: a,
        additive: false,
    }
}

/// Fills a frame `thickness` pixels wide that starts `inset` pixels from the edges.
fn frame(canvas: &mut Canvas, inset: usize, thickness: usize, paint: Paint) {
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

/// Draws the outer border at the edges and the inner border just inside it.
pub(crate) fn borders(canvas: &mut Canvas, params: &FrameParams) {
    let side = canvas.width().min(canvas.height()) as f64;
    // A border thinner than a pixel still draws one pixel, so small canvases keep it.
    let thickness = |v: V| (params.get(v).clamp(0.0, 0.5) * side).ceil() as usize;
    let outer = thickness(V::ob_size);
    let inner = thickness(V::ib_size);
    frame(
        canvas,
        0,
        outer,
        paint(params, [V::ob_r, V::ob_g, V::ob_b, V::ob_a]),
    );
    frame(
        canvas,
        outer,
        inner,
        paint(params, [V::ib_r, V::ib_g, V::ib_b, V::ib_a]),
    );
}

/// Draws a grid of short lines that show where the image is moving.
pub(crate) fn motion_vectors(canvas: &mut Canvas, params: &FrameParams, mesh: &Mesh) {
    let mut paint = paint(params, [V::mv_r, V::mv_g, V::mv_b, V::mv_a]);
    paint.alpha *= line_weight(canvas);
    let cols = params.get(V::mv_x).clamp(0.0, 64.0).floor() as usize;
    let rows = params.get(V::mv_y).clamp(0.0, 48.0).floor() as usize;
    if paint.alpha <= 0.0 || cols == 0 || rows == 0 {
        return;
    }
    let length = params.get(V::mv_l).clamp(0.0, 5.0) * VECTOR_STEPS;
    let (w, h) = (canvas.width() as f64, canvas.height() as f64);
    for row in 0..rows {
        for col in 0..cols {
            let x = (col as f64 + 0.5 + params.get(V::mv_dx)) / cols as f64;
            let y = (row as f64 + 0.5 + params.get(V::mv_dy)) / rows as f64;
            if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
                continue;
            }
            let source = mesh.source_at(x, y);
            let end = [x + (source[0] - x) * length, y + (source[1] - y) * length];
            let a = [(x * w) as f32, (y * h) as f32];
            let b = [(end[0] * w) as f32, (end[1] * h) as f32];
            line(canvas, a, b, paint, paint, false);
        }
    }
}

/// Dims a small area at the center, so that bright feedback does not burn it out.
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
    use crate::preset::Preset;

    fn params(text: &str) -> FrameParams {
        FrameParams::from_preset(&Preset::parse(text).unwrap())
    }

    #[test]
    fn borders_cover_the_edges_and_leave_the_middle() {
        let p = params("ob_size=0.1\nob_r=1\nob_a=1\nib_size=0.1\nib_b=1\nib_a=1\n");
        let mut canvas = Canvas::new(50, 50);
        borders(&mut canvas, &p);
        assert_eq!(canvas.get(0, 25), [1.0, 0.0, 0.0]);
        assert_eq!(canvas.get(4, 25), [1.0, 0.0, 0.0]);
        assert_eq!(canvas.get(5, 25), [0.0, 0.0, 1.0]);
        assert_eq!(canvas.get(9, 25), [0.0, 0.0, 1.0]);
        assert_eq!(canvas.get(25, 25), [0.0; 3]);
    }

    #[test]
    fn a_border_thinner_than_a_pixel_still_draws_one_pixel() {
        let mut canvas = Canvas::new(90, 90);
        borders(&mut canvas, &params("ib_size=0.005\nib_r=1\nib_a=1\n"));
        assert_eq!(canvas.get(0, 45), [1.0, 0.0, 0.0]);
        assert_eq!(canvas.get(1, 45), [0.0; 3]);
    }

    #[test]
    fn zero_size_or_alpha_draws_no_border() {
        let mut canvas = Canvas::new(20, 20);
        borders(
            &mut canvas,
            &params("ob_size=0\nob_a=1\nib_size=0.2\nib_a=0\n"),
        );
        assert!(canvas.pixels().iter().all(|p| *p == [0.0; 3]));
    }

    #[test]
    fn motion_vectors_point_toward_the_source() {
        let p = params("mv_a=1\nnMotionVectorsX=1\nnMotionVectorsY=1\nmv_l=1\n");
        let mut mesh = Mesh::new(4, 4);
        mesh.reset();
        // Shift every source point 0.05 to the left: the vector must reach left of the center.
        for row in 0..=4 {
            for col in 0..=4 {
                let [x, y] = mesh.position(col, row);
                mesh.set_source(col, row, [x - 0.05, y]);
            }
        }
        let mut canvas = Canvas::new(100, 100);
        motion_vectors(&mut canvas, &p, &mesh);
        assert!(canvas.get(40, 50)[0] > 0.0);
        assert_eq!(canvas.get(60, 50), [0.0; 3]);
    }

    #[test]
    fn darken_center_dims_only_the_center() {
        let mut canvas = Canvas::new(100, 100);
        canvas.fill([1.0; 3]);
        darken_center(&mut canvas);
        assert!(canvas.get(50, 50)[0] < 0.97);
        assert_eq!(canvas.get(5, 5), [1.0; 3]);
    }
}
