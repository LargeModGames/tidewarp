//! What one step draws on top of the warped image, recorded so that any renderer can
//! draw it.

use crate::canvas::Canvas;
use crate::raster::{self, Paint};

/// Lines and dots are full strength on a canvas whose shorter side has this many pixels.
const REFERENCE_SIDE: f32 = 360.0;
/// Lines never get weaker than this, however small the canvas.
const MIN_LINE_WEIGHT: f32 = 0.25;

/// One drawing operation, in pixel coordinates with y down.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Prim {
    /// A line whose paint blends from the first paint to the second. The end pixel is
    /// left out, so that joined segments do not blend their shared point twice.
    Line {
        ends: [[f32; 2]; 2],
        paints: [Paint; 2],
        thick: bool,
    },
    /// A one-pixel dot, or a 2x2 dot when `thick`.
    Dot {
        p: [f32; 2],
        paint: Paint,
        thick: bool,
    },
    /// A filled triangle with paint interpolated between its corners. With `uvs` it
    /// shows the previous frame at those coordinates, tinted by the paint.
    Triangle {
        corners: [[f32; 2]; 3],
        paints: [Paint; 3],
        uvs: Option<[[f32; 2]; 3]>,
    },
    /// A frame `thickness` pixels wide that starts `inset` pixels from the edges.
    Frame {
        inset: usize,
        thickness: usize,
        paint: Paint,
    },
    /// Dims a small area at the center, so that bright feedback does not burn it out.
    DarkenCenter,
}

/// The primitives of one step, for a canvas of a known size.
#[derive(Debug, Clone, Default)]
pub(crate) struct DrawList {
    width: usize,
    height: usize,
    prims: Vec<Prim>,
}

impl DrawList {
    pub(crate) fn new(width: usize, height: usize) -> DrawList {
        DrawList {
            width,
            height,
            prims: Vec::new(),
        }
    }

    /// Empties the list for a canvas of this size.
    pub(crate) fn clear(&mut self, width: usize, height: usize) {
        self.width = width;
        self.height = height;
        self.prims.clear();
    }

    pub(crate) fn width(&self) -> usize {
        self.width
    }

    pub(crate) fn height(&self) -> usize {
        self.height
    }

    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    pub(crate) fn prims(&self) -> &[Prim] {
        &self.prims
    }

    pub(crate) fn push(&mut self, prim: Prim) {
        self.prims.push(prim);
    }

    /// Alpha factor for one-pixel lines and dots. On a small canvas a one-pixel line
    /// covers a larger part of the image, so it is drawn weaker to add about the same light.
    pub(crate) fn line_weight(&self) -> f32 {
        (self.width.min(self.height) as f32 / REFERENCE_SIDE).clamp(MIN_LINE_WEIGHT, 1.0)
    }

    /// Converts screen coordinates (`[0, 1]`, y up) to pixel coordinates (y down).
    pub(crate) fn to_pixels(&self, x: f64, y: f64) -> [f32; 2] {
        [
            (x * self.width as f64) as f32,
            ((1.0 - y) * self.height as f64) as f32,
        ]
    }

    pub(crate) fn line(&mut self, a: [f32; 2], b: [f32; 2], pa: Paint, pb: Paint, thick: bool) {
        self.push(Prim::Line {
            ends: [a, b],
            paints: [pa, pb],
            thick,
        });
    }

    pub(crate) fn dot(&mut self, p: [f32; 2], paint: Paint, thick: bool) {
        self.push(Prim::Dot { p, paint, thick });
    }

    /// A connected line through `points`, each with its own paint.
    pub(crate) fn polyline(&mut self, points: &[([f32; 2], Paint)], thick: bool) {
        for pair in points.windows(2) {
            self.line(pair[0].0, pair[1].0, pair[0].1, pair[1].1, thick);
        }
        if let Some((p, paint)) = points.last() {
            self.dot(*p, *paint, thick);
        }
    }

    /// Adds a triangle and charges its bounding box, clipped to the canvas, against
    /// the pixel budget `pixels`. A degenerate triangle costs nothing; a triangle over
    /// the budget spends the rest of it and is left out.
    pub(crate) fn triangle(
        &mut self,
        corners: [[f32; 2]; 3],
        paints: [Paint; 3],
        uvs: Option<[[f32; 2]; 3]>,
        pixels: &mut u64,
    ) {
        let [a, b, c] = corners;
        if !(a.iter().chain(&b).chain(&c).all(|v| v.is_finite())) {
            return;
        }
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
        if area.abs() < 1e-6 {
            return;
        }
        let [min_x, max_x, min_y, max_y] = raster::bounds(self.width, self.height, corners);
        let cost = (max_x - min_x).max(0) as u64 * (max_y - min_y).max(0) as u64;
        if cost > *pixels {
            *pixels = 0;
            return;
        }
        *pixels -= cost;
        self.push(Prim::Triangle {
            corners,
            paints,
            uvs,
        });
    }

    /// Draws the list on `canvas`, in order. Textured triangles read `previous`.
    pub(crate) fn execute(&self, canvas: &mut Canvas, previous: &Canvas) {
        for prim in &self.prims {
            match *prim {
                Prim::Line {
                    ends,
                    paints,
                    thick,
                } => raster::line(canvas, ends[0], ends[1], paints[0], paints[1], thick),
                Prim::Dot { p, paint, thick } => raster::dot(canvas, p, paint, thick),
                Prim::Triangle {
                    corners,
                    paints,
                    uvs: None,
                } => raster::triangle(canvas, corners, paints),
                Prim::Triangle {
                    corners,
                    paints,
                    uvs: Some(uvs),
                } => raster::textured_triangle(canvas, previous, corners, uvs, paints),
                Prim::Frame {
                    inset,
                    thickness,
                    paint,
                } => raster::frame(canvas, inset, thickness, paint),
                Prim::DarkenCenter => raster::darken_center(canvas),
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

    #[test]
    fn triangles_stop_when_the_pixel_budget_is_spent() {
        let corners = [[0.0, 0.0], [20.0, 0.0], [0.0, 20.0]];
        let mut list = DrawList::new(20, 20);
        let mut pixels = 300;
        list.triangle(corners, [WHITE; 3], None, &mut pixels);
        assert_eq!(pixels, 0);
        assert!(list.prims().is_empty());
        let mut pixels = 400;
        list.triangle(corners, [WHITE; 3], None, &mut pixels);
        assert_eq!(pixels, 0);
        let mut canvas = Canvas::new(20, 20);
        list.execute(&mut canvas, &Canvas::new(20, 20));
        assert_eq!(canvas.get(1, 1), [1.0; 3]);
    }

    #[test]
    fn degenerate_or_broken_triangles_cost_nothing() {
        let mut list = DrawList::new(20, 20);
        let mut pixels = 100;
        list.triangle(
            [[0.0, 0.0], [5.0, 5.0], [10.0, 10.0]],
            [WHITE; 3],
            None,
            &mut pixels,
        );
        list.triangle(
            [[f32::NAN, 0.0], [5.0, 0.0], [0.0, 5.0]],
            [WHITE; 3],
            None,
            &mut pixels,
        );
        assert_eq!(pixels, 100);
        assert!(list.prims().is_empty());
    }

    #[test]
    fn lines_are_weaker_on_small_canvases() {
        assert_eq!(DrawList::new(1920, 1080).line_weight(), 1.0);
        assert_eq!(DrawList::new(320, 180).line_weight(), 0.5);
        assert_eq!(DrawList::new(80, 48).line_weight(), MIN_LINE_WEIGHT);
    }

    #[test]
    fn screen_coordinates_put_y_up() {
        let list = DrawList::new(100, 50);
        assert_eq!(list.to_pixels(0.25, 1.0), [25.0, 0.0]);
        assert_eq!(list.to_pixels(0.0, 0.0), [0.0, 50.0]);
    }

    #[test]
    fn a_polyline_is_segments_and_an_end_dot() {
        let mut list = DrawList::new(10, 10);
        list.polyline(
            &[
                ([0.0, 0.0], WHITE),
                ([5.0, 0.0], WHITE),
                ([5.0, 5.0], WHITE),
            ],
            true,
        );
        let kinds: Vec<_> = list
            .prims()
            .iter()
            .map(|p| matches!(p, Prim::Line { .. }))
            .collect();
        assert_eq!(kinds, [true, true, false]);
    }
}
