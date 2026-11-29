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

/// Draws a grid of short lines that show where the image is moving. As on MilkDrop 2, the
/// grid starts at `(i + 0.25) / (n - 0.75)` and the field is drawn mirrored top to bottom.
pub(crate) fn motion_vectors(list: &mut DrawList, params: &FrameParams, mesh: &Mesh) {
    let mut paint = paint(params, [V::mv_r, V::mv_g, V::mv_b, V::mv_a]);
    paint.alpha *= list.line_weight();
    let nx = params.get(V::mv_x).clamp(0.0, 64.0);
    let ny = params.get(V::mv_y).clamp(0.0, 48.0);
    if paint.alpha <= 0.0 || nx < 1.0 || ny < 1.0 {
        return;
    }
    // A trail length of 1 reaches exactly where the point was one frame ago.
    let length = params.get(V::mv_l).clamp(0.0, 5.0);
    let (w, h) = (list.width() as f64, list.height() as f64);
    let start = |i: usize, n: f64| (i as f64 + 0.25) / (n - 0.75);
    for row in 0..ny.floor() as usize {
        let y = start(row, ny) - params.get(V::mv_dy);
        if !(0.0..1.0).contains(&y) {
            continue;
        }
        for col in 0..nx.floor() as usize {
            let x = start(col, nx) + params.get(V::mv_dx);
            if !(0.0..1.0).contains(&x) {
                continue;
            }
            let source = mesh.source_at(x, 1.0 - y);
            let end = [
                x + (source[0] - x) * length,
                y - (source[1] - (1.0 - y)) * length,
            ];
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

    /// The motion vector lines in pixels, for a mesh whose sources are moved by `shift`.
    fn vector_ends(text: &str, shift: [f64; 2]) -> Vec<[[f32; 2]; 2]> {
        let mut mesh = Mesh::new(4, 4);
        mesh.reset();
        for row in 0..=4 {
            for col in 0..=4 {
                let [x, y] = mesh.position(col, row);
                mesh.set_source(col, row, [x + shift[0], y + shift[1]]);
            }
        }
        let mut list = DrawList::new(100, 100);
        motion_vectors(&mut list, &params(text), &mesh);
        list.prims()
            .iter()
            .filter_map(|p| match p {
                Prim::Line { ends, .. } => Some(*ends),
                _ => None,
            })
            .collect()
    }

    fn near(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
    }

    #[test]
    fn motion_vectors_point_toward_the_source() {
        let lines = vector_ends(
            "mv_a=1\nnMotionVectorsX=1.5\nnMotionVectorsY=1.5\nmv_l=1\n",
            [-0.05, 0.0],
        );
        assert_eq!(lines.len(), 1);
        let third = 100.0 / 3.0;
        assert!(near(lines[0][0], [third, third]), "{lines:?}");
        assert!(near(lines[0][1], [third - 5.0, third]), "{lines:?}");
    }

    #[test]
    fn motion_vectors_sit_on_milkdrops_grid() {
        let lines = vector_ends(
            "mv_a=1\nnMotionVectorsX=4\nnMotionVectorsY=3\nmv_l=1\n",
            [0.0; 2],
        );
        let starts: Vec<[f32; 2]> = lines.iter().map(|l| l[0]).collect();
        // Columns at (i + 0.25) / 3.25 and rows at (i + 0.25) / 2.25; the one at 1.0 is left out.
        assert_eq!(starts.len(), 6, "{starts:?}");
        for (x, y) in [(0.25 / 3.25, 0.25 / 2.25), (2.25 / 3.25, 1.25 / 2.25)] {
            let p = [(x * 100.0) as f32, (y * 100.0) as f32];
            assert!(starts.iter().any(|s| near(*s, p)), "{p:?} in {starts:?}");
        }
        let shifted = vector_ends(
            "mv_a=1\nnMotionVectorsX=4\nnMotionVectorsY=3\nmv_l=1\nmv_dx=0.3\nmv_dy=0.1\n",
            [0.0; 2],
        );
        assert_eq!(shifted.len(), 9, "{shifted:?}");
        let corner = [
            ((0.25 / 3.25 + 0.3) * 100.0) as f32,
            ((1.0 - 0.1) * 100.0) as f32,
        ];
        assert!(shifted.iter().any(|l| near(l[0], corner)), "{shifted:?}");
        assert!(vector_ends("mv_a=1\nnMotionVectorsX=1\nnMotionVectorsY=1\n", [0.0; 2]).is_empty());
    }

    #[test]
    fn motion_vectors_are_mirrored_top_to_bottom() {
        // The image moves down: MilkDrop draws the vectors pointing down too.
        let lines = vector_ends(
            "mv_a=1\nnMotionVectorsX=1.5\nnMotionVectorsY=1.5\nmv_l=1\n",
            [0.0, -0.05],
        );
        assert_eq!(lines.len(), 1);
        assert!(lines[0][1][1] > lines[0][0][1] + 4.9, "{lines:?}");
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
