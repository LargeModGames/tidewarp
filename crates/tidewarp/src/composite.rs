//! The display pass: video echo, gamma and the color filters. It does not feed back.

use crate::canvas::{Canvas, Rgb};
use crate::vars::{FrameParams, V};

/// Composites the feedback image into `out`, one color per canvas pixel.
pub(crate) fn composite(canvas: &Canvas, params: &FrameParams, out: &mut Vec<Rgb>) {
    let (w, h) = (canvas.width(), canvas.height());
    out.clear();
    out.reserve(w * h);
    let echo_alpha = params.get(V::echo_alpha).clamp(0.0, 1.0) as f32;
    let echo_zoom = params.get(V::echo_zoom).abs().max(1e-3) as f32;
    let orient = params.get(V::echo_orient).floor().rem_euclid(4.0) as u8;
    let gamma = params.get(V::gamma).clamp(0.0, 8.0) as f32;
    let (brighten, darken) = (params.on(V::brighten), params.on(V::darken));
    let (solarize, invert) = (params.on(V::solarize), params.on(V::invert));
    for y in 0..h {
        for x in 0..w {
            let mut color = canvas.get(x, y);
            if echo_alpha > 0.0 {
                let mut u = (x as f32 + 0.5) / w as f32;
                let mut v = (y as f32 + 0.5) / h as f32;
                if orient & 1 != 0 {
                    u = 1.0 - u;
                }
                if orient & 2 != 0 {
                    v = 1.0 - v;
                }
                let echo = canvas.sample(
                    0.5 + (u - 0.5) / echo_zoom,
                    0.5 + (v - 0.5) / echo_zoom,
                    false,
                );
                color = std::array::from_fn(|k| color[k] + (echo[k] - color[k]) * echo_alpha);
            }
            color = color.map(|c| {
                let mut c = (c * gamma).clamp(0.0, 1.0);
                if brighten {
                    c = c.sqrt();
                }
                if darken {
                    c *= c;
                }
                if solarize {
                    c = (c * (1.0 - c) * 4.0).clamp(0.0, 1.0);
                }
                if invert {
                    c = 1.0 - c;
                }
                c
            });
            out.push(color);
        }
    }
}

/// Lays `colors` over `under`: each pixel shows `colors` by its weight, 0 to 1, and `under`
/// by the rest.
pub(crate) fn mix_into(colors: &mut [Rgb], under: &[Rgb], weight: impl Fn(usize) -> f32) {
    for (i, (color, under)) in colors.iter_mut().zip(under).enumerate() {
        let t = weight(i);
        // Exact at both ends: weight 0 gives `under` and weight 1 gives `colors`.
        *color = std::array::from_fn(|k| under[k] * (1.0 - t) + color[k] * t);
    }
}

/// Writes colors as 8-bit RGBA rows, `stride` bytes apart, with alpha 255.
pub(crate) fn write_rgba(colors: &[Rgb], width: usize, rgba: &mut [u8], stride: usize) {
    for (row, line) in colors.chunks(width).enumerate() {
        let start = row * stride;
        for (x, color) in line.iter().enumerate() {
            let at = start + x * 4;
            for k in 0..3 {
                let c = if color[k].is_finite() {
                    color[k].clamp(0.0, 1.0)
                } else {
                    0.0
                };
                rgba[at + k] = (c * 255.0 + 0.5) as u8;
            }
            rgba[at + 3] = 255;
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

    fn gradient() -> Canvas {
        let mut canvas = Canvas::new(4, 4);
        for y in 0..4 {
            for x in 0..4 {
                canvas.set(x, y, [x as f32 / 4.0, y as f32 / 4.0, 0.5]);
            }
        }
        canvas
    }

    #[test]
    fn default_settings_pass_the_image_through() {
        let canvas = gradient();
        let mut out = Vec::new();
        composite(&canvas, &params("zoom=1\n"), &mut out);
        assert_eq!(out, canvas.pixels());
    }

    #[test]
    fn gamma_scales_and_clamps() {
        let mut canvas = Canvas::new(1, 1);
        canvas.fill([0.25, 0.75, 0.0]);
        let mut out = Vec::new();
        composite(&canvas, &params("fGammaAdj=2\n"), &mut out);
        assert_eq!(out[0], [0.5, 1.0, 0.0]);
    }

    #[test]
    fn filters_change_the_colors() {
        let mut canvas = Canvas::new(1, 1);
        canvas.fill([0.25, 0.5, 1.0]);
        let mut out = Vec::new();
        composite(&canvas, &params("bInvert=1\n"), &mut out);
        assert_eq!(out[0], [0.75, 0.5, 0.0]);
        composite(&canvas, &params("bBrighten=1\n"), &mut out);
        assert_eq!(out[0], [0.5, 0.5f32.sqrt(), 1.0]);
        composite(&canvas, &params("bDarken=1\n"), &mut out);
        assert_eq!(out[0], [0.0625, 0.25, 1.0]);
        composite(&canvas, &params("bSolarize=1\n"), &mut out);
        assert_eq!(out[0], [0.75, 1.0, 0.0]);
    }

    #[test]
    fn a_flipped_echo_mixes_in_the_mirrored_image() {
        let canvas = gradient();
        let mut out = Vec::new();
        composite(
            &canvas,
            &params("fVideoEchoAlpha=1\nfVideoEchoZoom=1\nnVideoEchoOrientation=1\n"),
            &mut out,
        );
        // Fully opaque echo flipped on x: the left column shows the right column.
        assert!((out[0][0] - 0.75).abs() < 1e-6);
        assert!((out[3][0] - 0.0).abs() < 1e-6);
    }

    #[test]
    fn a_mix_shows_each_pixel_by_its_weight() {
        let mut colors = vec![[1.0, 0.5, 0.0]; 3];
        let under = vec![[0.0, 0.5, 1.0]; 3];
        mix_into(&mut colors, &under, |i| i as f32 / 2.0);
        assert_eq!(colors, [[0.0, 0.5, 1.0], [0.5, 0.5, 0.5], [1.0, 0.5, 0.0]]);
    }

    #[test]
    fn rgba_rows_respect_the_stride() {
        let colors = [[1.0, 0.0, 0.5], [0.0, 1.0, f32::NAN]];
        let mut rgba = vec![7u8; 2 * 12];
        write_rgba(&colors, 1, &mut rgba, 12);
        assert_eq!(&rgba[0..4], &[255, 0, 128, 255]);
        assert_eq!(&rgba[4..12], &[7; 8]);
        assert_eq!(&rgba[12..16], &[0, 255, 0, 255]);
    }
}
