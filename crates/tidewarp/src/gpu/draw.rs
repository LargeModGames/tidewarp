//! Turns a draw list into triangles for the GPU, in batches of one blend mode.

use std::ops::Range;

use crate::draw::{DrawList, Prim};
use crate::raster::{CENTER_DIM, CENTER_RADIUS, Paint};

/// Clip-space position, color with alpha, texture coordinate, and the mode: 0 paint,
/// 1 previous frame tinted by the paint, 2 darken center.
pub(super) type DrawVertex = [f32; 9];

const PAINT: f32 = 0.0;
const TEXTURED: f32 = 1.0;
const DARKEN: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blend {
    /// `old + (c - old) * a`
    Alpha,
    /// `min(old + c * a, 1)`
    Additive,
    /// `old * c`
    Multiply,
}

impl Blend {
    pub(super) fn state(self) -> wgpu::BlendState {
        let (src_factor, dst_factor) = match self {
            Blend::Alpha => (
                wgpu::BlendFactor::SrcAlpha,
                wgpu::BlendFactor::OneMinusSrcAlpha,
            ),
            Blend::Additive => (wgpu::BlendFactor::SrcAlpha, wgpu::BlendFactor::One),
            Blend::Multiply => (wgpu::BlendFactor::Zero, wgpu::BlendFactor::Src),
        };
        wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor,
                dst_factor,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        }
    }

    fn of(paint: Paint) -> Blend {
        if paint.additive {
            Blend::Additive
        } else {
            Blend::Alpha
        }
    }
}

/// A run of vertices drawn with one blend mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Batch {
    pub(super) blend: Blend,
    pub(super) vertices: Range<u32>,
}

/// Fills `vertices` and `batches` with the primitives of `list`, in order.
pub(super) fn build(list: &DrawList, vertices: &mut Vec<DrawVertex>, batches: &mut Vec<Batch>) {
    vertices.clear();
    batches.clear();
    let mut out = Builder {
        width: list.width().max(1) as f32,
        height: list.height().max(1) as f32,
        vertices,
        batches,
    };
    for prim in list.prims() {
        match *prim {
            Prim::Line {
                ends,
                paints,
                thick,
            } => out.line(ends, paints, thick),
            Prim::Dot { p, paint, thick } => out.dot(p, paint, thick),
            Prim::Triangle {
                corners,
                paints,
                uvs,
            } => {
                if corners.iter().flatten().all(|v| v.is_finite()) {
                    let (mode, uvs) = match uvs {
                        Some(uvs) => (TEXTURED, uvs),
                        None => (PAINT, [[0.0; 2]; 3]),
                    };
                    let blend = Blend::of(paints[0]);
                    for k in 0..3 {
                        out.vertex(blend, corners[k], paints[k], uvs[k], mode);
                    }
                }
            }
            Prim::Frame {
                inset,
                thickness,
                paint,
            } => out.frame(inset, thickness, paint),
            Prim::DarkenCenter => out.darken_center(),
        }
    }
}

struct Builder<'a> {
    width: f32,
    height: f32,
    vertices: &'a mut Vec<DrawVertex>,
    batches: &'a mut Vec<Batch>,
}

impl Builder<'_> {
    /// Adds one vertex at a pixel position.
    fn vertex(&mut self, blend: Blend, p: [f32; 2], paint: Paint, uv: [f32; 2], mode: f32) {
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        let [r, g, b] = paint.color.map(finite);
        let at = self.vertices.len() as u32;
        self.vertices.push([
            p[0] / self.width * 2.0 - 1.0,
            1.0 - p[1] / self.height * 2.0,
            r,
            g,
            b,
            finite(paint.alpha),
            uv[0],
            uv[1],
            mode,
        ]);
        match self.batches.last_mut() {
            Some(batch) if batch.blend == blend => batch.vertices.end = at + 1,
            _ => self.batches.push(Batch {
                blend,
                vertices: at..at + 1,
            }),
        }
    }

    /// Two triangles over the corners `c`, in order around the quad.
    fn quad(
        &mut self,
        blend: Blend,
        c: [[f32; 2]; 4],
        paints: [Paint; 4],
        uvs: [[f32; 2]; 4],
        mode: f32,
    ) {
        for k in [0, 1, 2, 0, 2, 3] {
            self.vertex(blend, c[k], paints[k], uvs[k], mode);
        }
    }

    fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, paint: Paint) {
        let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        self.quad(Blend::of(paint), corners, [paint; 4], [[0.0; 2]; 4], PAINT);
    }

    /// The pixel that holds `p`, or the 2x2 block from it when `thick`.
    fn dot(&mut self, p: [f32; 2], paint: Paint, thick: bool) {
        if !(p[0].is_finite() && p[1].is_finite()) {
            return;
        }
        let (x, y) = (p[0].floor(), p[1].floor());
        if x < -2.0 || y < -2.0 || x > self.width + 1.0 || y > self.height + 1.0 {
            return;
        }
        let size = if thick { 2.0 } else { 1.0 };
        self.rect(x, y, x + size, y + size, paint);
    }

    /// A quad one pixel across the line's minor axis (two when `thick`), from `a` to `b`.
    fn line(&mut self, ends: [[f32; 2]; 2], paints: [Paint; 2], thick: bool) {
        let [a, b] = ends;
        if !(a.iter().chain(&b).all(|v| v.is_finite())) {
            return;
        }
        let d = [b[0] - a[0], b[1] - a[1]];
        let Some((t0, t1)) = clip(a, d, self.width, self.height) else {
            return;
        };
        let start = [a[0] + d[0] * t0, a[1] + d[1] * t0];
        let (pa, pb) = (paints[0].lerp(paints[1], t0), paints[0].lerp(paints[1], t1));
        // Index of the major and the minor axis.
        let (major, minor) = if d[0].abs() >= d[1].abs() {
            (0, 1)
        } else {
            (1, 0)
        };
        let run = d[major] * (t1 - t0);
        if run.abs() < 1.0 {
            // Shorter than a pixel: the CPU still draws the pixel at its start.
            self.dot(start, pa, thick);
            return;
        }
        // The CPU steps `ceil(|run|)` times from the start and leaves out the end point,
        // so the pixels along the major axis run from the start's pixel to the last step's.
        let step = run / run.abs().ceil();
        let last = start[major] + run - step;
        let (mut lo, mut hi) = (
            start[major].min(last).floor(),
            start[major].max(last).floor() + 1.0,
        );
        let slope = d[minor] / d[major];
        // A thick line is a run of 2x2 dots: its center is half a pixel further on both
        // axes, it is one pixel longer, and two neighbouring dots overlap in each column.
        let (shift, half) = if thick {
            (0.5, 1.0 + slope.abs() / 2.0)
        } else {
            (0.0, 0.5)
        };
        if thick {
            hi += 1.0;
        }
        if run < 0.0 {
            (lo, hi) = (hi, lo);
        }
        let point = |m: f32, side: f32| {
            let mut p = [0.0; 2];
            p[major] = m;
            p[minor] = start[minor] + (m - shift - start[major]) * slope + shift + side * half;
            p
        };
        let paint_at = |m: f32| pa.lerp(pb, ((m - start[major]) / run).clamp(0.0, 1.0));
        let (pl, ph) = (paint_at(lo), paint_at(hi));
        self.quad(
            Blend::of(pa),
            [
                point(lo, -1.0),
                point(hi, -1.0),
                point(hi, 1.0),
                point(lo, 1.0),
            ],
            [pl, ph, ph, pl],
            [[0.0; 2]; 4],
            PAINT,
        );
    }

    /// The same pixels as `raster::frame`, as up to four rectangles.
    fn frame(&mut self, inset: usize, thickness: usize, paint: Paint) {
        let (w, h) = (self.width as usize, self.height as usize);
        if thickness == 0 || paint.alpha <= 0.0 || inset * 2 >= w.min(h) {
            return;
        }
        let (x0, x1, y0, y1) = (inset, w - inset, inset, h - inset);
        let inner_x = (
            (inset + thickness).min(w),
            w.saturating_sub(inset + thickness),
        );
        let inner_y = (
            (inset + thickness).min(h),
            h.saturating_sub(inset + thickness),
        );
        let f = |v: usize| v as f32;
        if inner_x.0 >= inner_x.1 || inner_y.0 >= inner_y.1 {
            self.rect(f(x0), f(y0), f(x1), f(y1), paint);
            return;
        }
        self.rect(f(x0), f(y0), f(x1), f(inner_y.0), paint);
        self.rect(f(x0), f(inner_y.1), f(x1), f(y1), paint);
        self.rect(f(x0), f(inner_y.0), f(inner_x.0), f(inner_y.1), paint);
        self.rect(f(inner_x.1), f(inner_y.0), f(x1), f(inner_y.1), paint);
    }

    /// A square around the center whose texture coordinates run from -1 to 1, so that
    /// the fragment knows its distance in radii; the color carries the dimming.
    fn darken_center(&mut self) {
        let radius = CENTER_RADIUS * self.width.min(self.height);
        let (cx, cy) = (self.width / 2.0, self.height / 2.0);
        let (x0, x1, y0, y1) = (cx - radius, cx + radius, cy - radius, cy + radius);
        let paint = Paint {
            color: [CENTER_DIM, 0.0, 0.0],
            alpha: 1.0,
            additive: false,
        };
        self.quad(
            Blend::Multiply,
            [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
            [paint; 4],
            [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]],
            DARKEN,
        );
    }
}

/// Clips the segment `a + t * d`, `t` in `[0, 1]`, to the canvas plus a two-pixel margin.
/// Returns the visible range of `t`, or `None` when nothing is visible.
fn clip(a: [f32; 2], d: [f32; 2], width: f32, height: f32) -> Option<(f32, f32)> {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    let limits = [
        (-d[0], a[0] + 2.0),
        (d[0], width + 2.0 - a[0]),
        (-d[1], a[1] + 2.0),
        (d[1], height + 2.0 - a[1]),
    ];
    for (p, q) in limits {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    (t0 <= t1).then_some((t0, t1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Paint = Paint {
        color: [1.0; 3],
        alpha: 1.0,
        additive: false,
    };

    fn built(list: &DrawList) -> (Vec<DrawVertex>, Vec<Batch>) {
        let (mut vertices, mut batches) = (Vec::new(), Vec::new());
        build(list, &mut vertices, &mut batches);
        (vertices, batches)
    }

    #[test]
    fn consecutive_primitives_with_one_blend_share_a_batch() {
        let mut list = DrawList::new(10, 10);
        list.dot([1.0, 1.0], WHITE, false);
        list.dot([2.0, 1.0], WHITE, false);
        list.dot(
            [3.0, 1.0],
            Paint {
                additive: true,
                ..WHITE
            },
            false,
        );
        list.push(Prim::DarkenCenter);
        list.dot([4.0, 1.0], WHITE, false);
        let (vertices, batches) = built(&list);
        let blends: Vec<_> = batches.iter().map(|b| b.blend).collect();
        assert_eq!(
            blends,
            [Blend::Alpha, Blend::Additive, Blend::Multiply, Blend::Alpha]
        );
        assert_eq!(batches[0].vertices, 0..12);
        assert_eq!(
            batches.last().unwrap().vertices.end as usize,
            vertices.len()
        );
    }

    #[test]
    fn pixel_positions_map_to_clip_space_with_y_up() {
        let mut list = DrawList::new(20, 10);
        list.dot([0.0, 0.0], WHITE, false);
        let (vertices, _) = built(&list);
        assert_eq!(&vertices[0][..2], &[-1.0, 1.0]);
        assert_eq!(&vertices[2][..2], &[-0.9, 0.8]);
    }

    #[test]
    fn broken_or_far_primitives_add_nothing() {
        let mut list = DrawList::new(10, 10);
        list.dot([f32::NAN, 1.0], WHITE, false);
        list.line([0.0, 0.0], [f32::INFINITY, 1.0], WHITE, WHITE, true);
        list.line([-100.0, -50.0], [100.0, -50.0], WHITE, WHITE, false);
        list.dot([1e9, 1.0], WHITE, true);
        assert!(built(&list).0.is_empty());
    }

    #[test]
    fn a_frame_with_a_hole_is_four_rectangles() {
        let mut list = DrawList::new(20, 20);
        list.push(Prim::Frame {
            inset: 1,
            thickness: 2,
            paint: WHITE,
        });
        assert_eq!(built(&list).0.len(), 24);
        let mut solid = DrawList::new(20, 20);
        solid.push(Prim::Frame {
            inset: 0,
            thickness: 10,
            paint: WHITE,
        });
        assert_eq!(built(&solid).0.len(), 6);
    }
}
