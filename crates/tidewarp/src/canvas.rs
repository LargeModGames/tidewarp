//! A floating-point RGB image with filtered sampling.

pub(crate) type Rgb = [f32; 3];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<Rgb>,
}

impl Canvas {
    pub(crate) fn new(width: usize, height: usize) -> Canvas {
        let (width, height) = (width.max(1), height.max(1));
        Canvas {
            width,
            height,
            pixels: vec![[0.0; 3]; width * height],
        }
    }

    pub(crate) fn width(&self) -> usize {
        self.width
    }

    pub(crate) fn height(&self) -> usize {
        self.height
    }

    #[cfg(test)]
    pub(crate) fn pixels(&self) -> &[Rgb] {
        &self.pixels
    }

    pub(crate) fn get(&self, x: usize, y: usize) -> Rgb {
        self.pixels[y * self.width + x]
    }

    pub(crate) fn set(&mut self, x: usize, y: usize, color: Rgb) {
        self.pixels[y * self.width + x] = color;
    }

    #[cfg(test)]
    pub(crate) fn fill(&mut self, color: Rgb) {
        self.pixels.fill(color);
    }

    /// A copy of the image scaled to a new size.
    pub(crate) fn resized(&self, width: usize, height: usize) -> Canvas {
        let mut out = Canvas::new(width, height);
        let (w, h) = (out.width, out.height);
        for y in 0..h {
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let v = (y as f32 + 0.5) / h as f32;
                out.set(x, y, self.sample(u, v, false));
            }
        }
        out
    }

    /// Bilinear sample at texture coordinates in `[0, 1]`, wrapping or clamping at the edges.
    pub(crate) fn sample(&self, u: f32, v: f32, wrap: bool) -> Rgb {
        if !(u.is_finite() && v.is_finite()) {
            return [0.0; 3];
        }
        let fx = u * self.width as f32 - 0.5;
        let fy = v * self.height as f32 - 0.5;
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let index = |i: f32, size: usize| -> usize {
            let size_i = size as i64;
            let i = i as i64;
            if wrap {
                i.rem_euclid(size_i) as usize
            } else {
                i.clamp(0, size_i - 1) as usize
            }
        };
        let (xa, xb) = (index(x0, self.width), index(x0 + 1.0, self.width));
        let (ya, yb) = (index(y0, self.height), index(y0 + 1.0, self.height));
        let (a, b) = (self.get(xa, ya), self.get(xb, ya));
        let (c, d) = (self.get(xa, yb), self.get(xb, yb));
        std::array::from_fn(|k| {
            let top = a[k] + (b[k] - a[k]) * tx;
            let bottom = c[k] + (d[k] - c[k]) * tx;
            top + (bottom - top) * ty
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_a_pixel_center_returns_that_pixel() {
        let mut canvas = Canvas::new(4, 2);
        canvas.set(1, 1, [1.0, 0.5, 0.25]);
        assert_eq!(canvas.sample(1.5 / 4.0, 1.5 / 2.0, false), [1.0, 0.5, 0.25]);
    }

    #[test]
    fn sampling_between_pixels_blends_them() {
        let mut canvas = Canvas::new(2, 1);
        canvas.set(1, 0, [1.0, 1.0, 1.0]);
        let mid = canvas.sample(0.5, 0.5, false);
        assert!((mid[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn edges_wrap_or_clamp() {
        let mut canvas = Canvas::new(4, 1);
        canvas.set(0, 0, [1.0, 0.0, 0.0]);
        // Just past the right edge: clamping repeats the last pixel, wrapping reads the first.
        assert_eq!(canvas.sample(1.1, 0.5, false), [0.0, 0.0, 0.0]);
        assert!(canvas.sample(1.125, 0.5, true)[0] > 0.99);
    }

    #[test]
    fn non_finite_coordinates_sample_black() {
        let mut canvas = Canvas::new(2, 2);
        canvas.fill([1.0; 3]);
        assert_eq!(canvas.sample(f32::NAN, 0.5, true), [0.0; 3]);
        assert_eq!(canvas.sample(0.5, f32::INFINITY, false), [0.0; 3]);
    }

    #[test]
    fn zero_sizes_become_one_pixel() {
        let canvas = Canvas::new(0, 0);
        assert_eq!((canvas.width(), canvas.height()), (1, 1));
        assert_eq!(canvas.sample(-5.0, 9.0, true), [0.0; 3]);
    }
}
