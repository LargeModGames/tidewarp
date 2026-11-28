//! Borders and motion vectors.

use crate::draw::{DrawList, Prim};
use crate::raster::Paint;
use crate::vars::{FrameParams, V};
use crate::warp::Mesh;

fn paint(params: &FrameParams, channels: [V; 4]) -> Paint {
    let [r, g, b, a] = channels.map(|v| params.get(v).clamp(0.0, 1.0) as f32);
    Paint {
        color: [r, g, b],
        alpha: a,
        additive: false,
    }
}

/// Draws the outer border at the edges and the inner border just inside it.
pub(crate) fn borders(list: &mut DrawList, params: &FrameParams) {
    let side = list.width().min(list.height()) as f64;
    // A border thinner than a pixel still draws one pixel, so small canvases keep it.
    let thickness = |v: V| (params.get(v).clamp(0.0, 0.5) * side).ceil() as usize;
    let outer = thickness(V::ob_size);
    let inner = thickness(V::ib_size);
    list.push(Prim::Frame {
        inset: 0,
        thickness: outer,
        paint: paint(params, [V::ob_r, V::ob_g, V::ob_b, V::ob_a]),
    });
    list.push(Prim::Frame {
        inset: outer,
        thickness: inner,
        paint: paint(params, [V::ib_r, V::ib_g, V::ib_b, V::ib_a]),
    });
}

/// Draws a grid of short lines that show where the image is moving.
pub(crate) fn motion_vectors(list: &mut DrawList, params: &FrameParams, mesh: &Mesh) {
    let mut paint = paint(params, [V::mv_r, V::mv_g, V::mv_b, V::mv_a]);
    paint.alpha *= list.line_weight();
    let cols = params.get(V::mv_x).clamp(0.0, 64.0).floor() as usize;
    let rows = params.get(V::mv_y).clamp(0.0, 48.0).floor() as usize;
    if paint.alpha <= 0.0 || cols == 0 || rows == 0 {
        return;
    }
    // A trail length of 1 reaches exactly where the point was one frame ago.
    let length = params.get(V::mv_l).clamp(0.0, 5.0);
    let (w, h) = (list.width() as f64, list.height() as f64);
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
            list.line(a, b, paint, paint, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::preset::Preset;
    use crate::raster::darken_center;

    fn params(text: &str) -> FrameParams {
        FrameParams::from_preset(&Preset::parse(text).unwrap())
    }

    fn drawn(w: usize, h: usize, record: impl FnOnce(&mut DrawList)) -> Canvas {
        let mut list = DrawList::new(w, h);
        record(&mut list);
        let mut canvas = Canvas::new(w, h);
        list.execute(&mut canvas, &Canvas::new(w, h));
        canvas
    }

    #[test]
    fn borders_cover_the_edges_and_leave_the_middle() {
        let p = params("ob_size=0.1\nob_r=1\nob_a=1\nib_size=0.1\nib_b=1\nib_a=1\n");
        let canvas = drawn(50, 50, |list| borders(list, &p));
        assert_eq!(canvas.get(0, 25), [1.0, 0.0, 0.0]);
        assert_eq!(canvas.get(4, 25), [1.0, 0.0, 0.0]);
        assert_eq!(canvas.get(5, 25), [0.0, 0.0, 1.0]);
        assert_eq!(canvas.get(9, 25), [0.0, 0.0, 1.0]);
        assert_eq!(canvas.get(25, 25), [0.0; 3]);
    }

    #[test]
    fn a_border_thinner_than_a_pixel_still_draws_one_pixel() {
        let p = params("ib_size=0.005\nib_r=1\nib_a=1\n");
        let canvas = drawn(90, 90, |list| borders(list, &p));
        assert_eq!(canvas.get(0, 45), [1.0, 0.0, 0.0]);
        assert_eq!(canvas.get(1, 45), [0.0; 3]);
    }

    #[test]
    fn zero_size_or_alpha_draws_no_border() {
        let p = params("ob_size=0\nob_a=1\nib_size=0.2\nib_a=0\n");
        let canvas = drawn(20, 20, |list| borders(list, &p));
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
        let canvas = drawn(100, 100, |list| motion_vectors(list, &p, &mesh));
        assert!(canvas.get(47, 50)[0] > 0.0);
        assert_eq!(canvas.get(60, 50), [0.0; 3]);
    }

    #[test]
    fn a_trail_length_of_one_spans_one_frame_of_motion() {
        let p = params("mv_a=1\nnMotionVectorsX=1\nnMotionVectorsY=1\nmv_l=1\n");
        let mut mesh = Mesh::new(4, 4);
        mesh.reset();
        for row in 0..=4 {
            for col in 0..=4 {
                let [x, y] = mesh.position(col, row);
                mesh.set_source(col, row, [x - 0.05, y]);
            }
        }
        let canvas = drawn(100, 100, |list| motion_vectors(list, &p, &mesh));
        assert!(canvas.get(46, 50)[0] > 0.0);
        assert_eq!(canvas.get(42, 50), [0.0; 3]);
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
