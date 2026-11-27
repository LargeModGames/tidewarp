//! Images as Sixel graphics, with a palette of up to 256 colors made from each frame by
//! median cut, so that a dark frame gets its dark shades and a colorful frame its colors.

use std::io::Write;

/// Sixel terminals have 256 color registers.
const COLORS: usize = 256;

/// Reuses its buffers from frame to frame.
#[derive(Debug, Default)]
pub struct Encoder {
    /// Each pixel's color as 0xRRGGBB, with its position in the image.
    pixels: Vec<(u32, u32)>,
    /// Each image pixel's palette index.
    indices: Vec<u8>,
    /// For each color, the sixel bits of each column in the current band.
    bits: Vec<u8>,
}

/// Pixels `start..end` of the sorted list, with their widest channel.
#[derive(Debug, Clone, Copy)]
struct ColorBox {
    start: usize,
    end: usize,
    /// The bit shift of the widest channel in 0xRRGGBB.
    shift: u32,
    range: u32,
}

impl Encoder {
    /// Appends an RGBA image of `width` by `height` pixels, each pixel drawn as `scale` by
    /// `scale` terminal pixels. The height is cut to whole bands of six rows, so the image
    /// never reaches past the area it was sized for.
    ///
    /// Each Sixel pixel is `scale` terminal pixels tall through the pixel aspect ratio, so
    /// the terminal decodes one row per image row. The palette has at most `colors`
    /// entries, the registers the terminal has.
    pub fn encode(
        &mut self,
        rgba: &[u8],
        (width, height): (u32, u32),
        scale: u32,
        colors: u32,
        out: &mut Vec<u8>,
    ) {
        let (width, height) = (width as usize, height as usize);
        let scale = scale.max(1) as usize;
        let rows = if height >= 6 { height / 6 * 6 } else { height };
        let palette = self.quantize(rgba, width * rows, (colors as usize).clamp(2, COLORS));
        let _ = write!(out, "\x1bPq\"{scale};1;{};{rows}", width * scale);
        let percent = |c: u8| (u32::from(c) * 100 + 127) / 255;
        for (i, [r, g, b]) in palette.iter().enumerate() {
            let _ = write!(
                out,
                "#{i};2;{};{};{}",
                percent(*r),
                percent(*g),
                percent(*b)
            );
        }
        self.bits.resize(COLORS * width, 0);
        let mut used = Vec::with_capacity(COLORS);
        let mut seen = [false; COLORS];
        for band in 0..rows.div_ceil(6) {
            for (bit, y) in (band * 6..(band * 6 + 6).min(rows)).enumerate() {
                for x in 0..width {
                    let color = usize::from(self.indices[y * width + x]);
                    if !seen[color] {
                        seen[color] = true;
                        used.push(color);
                    }
                    self.bits[color * width + x] |= 1 << bit;
                }
            }
            for &color in &used {
                let _ = write!(out, "#{color}");
                let bits = &mut self.bits[color * width..(color + 1) * width];
                let mut run = (0u8, 0usize);
                for cell in bits.iter_mut() {
                    let char = 63 + std::mem::take(cell);
                    if char == run.0 {
                        run.1 += scale;
                    } else {
                        write_run(out, run);
                        run = (char, scale);
                    }
                }
                if run.0 != b'?' {
                    write_run(out, run);
                }
                out.push(b'$');
                seen[color] = false;
            }
            used.clear();
            out.push(b'-');
        }
        out.extend_from_slice(b"\x1b\\");
    }

    /// Splits the first `count` pixels into at most `colors` boxes, each time the box with
    /// the widest range times pixel count at the median of that channel. Fills `indices`
    /// and returns the average color of each box.
    fn quantize(&mut self, rgba: &[u8], count: usize, colors: usize) -> Vec<[u8; 3]> {
        self.pixels.clear();
        self.pixels.extend(
            rgba.as_chunks::<4>()
                .0
                .iter()
                .take(count)
                .enumerate()
                .map(|(i, p)| {
                    let color = u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]);
                    (color, i as u32)
                }),
        );
        let count = self.pixels.len();
        let mut boxes = vec![measure(&self.pixels, 0, count)];
        while boxes.len() < colors {
            let Some(at) = (0..boxes.len())
                .filter(|&i| boxes[i].range > 0)
                .max_by_key(|&i| {
                    u64::from(boxes[i].range) * (boxes[i].end - boxes[i].start) as u64
                })
            else {
                break;
            };
            let ColorBox {
                start, end, shift, ..
            } = boxes[at];
            let mid = start + (end - start) / 2;
            self.pixels[start..end]
                .select_nth_unstable_by_key(mid - start, |&(color, _)| (color >> shift) & 255);
            boxes[at] = measure(&self.pixels, start, mid);
            boxes.push(measure(&self.pixels, mid, end));
        }
        self.indices.resize(count, 0);
        boxes
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let mut sum = [0u64; 3];
                for &(color, at) in &self.pixels[b.start..b.end] {
                    self.indices[at as usize] = i as u8;
                    for (k, s) in sum.iter_mut().enumerate() {
                        *s += u64::from((color >> (16 - 8 * k)) & 255);
                    }
                }
                let n = (b.end - b.start).max(1) as u64;
                sum.map(|s| ((s + n / 2) / n) as u8)
            })
            .collect()
    }
}

fn measure(pixels: &[(u32, u32)], start: usize, end: usize) -> ColorBox {
    let (mut low, mut high) = ([255u32; 3], [0u32; 3]);
    for &(color, _) in &pixels[start..end] {
        for k in 0..3 {
            let value = (color >> (16 - 8 * k)) & 255;
            low[k] = low[k].min(value);
            high[k] = high[k].max(value);
        }
    }
    let widest = (0..3)
        .max_by_key(|&k| high[k].saturating_sub(low[k]))
        .unwrap_or(0);
    ColorBox {
        start,
        end,
        shift: 16 - 8 * widest as u32,
        range: high[widest].saturating_sub(low[widest]),
    }
}

fn write_run(out: &mut Vec<u8>, (char, len): (u8, usize)) {
    if len > 3 {
        let _ = write!(out, "!{len}");
        out.push(char);
    } else {
        out.extend(std::iter::repeat_n(char, len));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sixel(rgba: &[u8], width: u32, height: u32, scale: u32) -> String {
        let mut out = Vec::new();
        Encoder::default().encode(rgba, (width, height), scale, 256, &mut out);
        String::from_utf8(out).unwrap()
    }

    /// The palette entries, such as `#0;2;100;100;100`, and the part after them.
    fn split(text: &str) -> (Vec<&str>, &str) {
        let mut entries = Vec::new();
        let mut rest = &text[text.find('#').unwrap()..];
        loop {
            let digits = rest[1..].find(|c: char| !c.is_ascii_digit()).unwrap() + 1;
            if !rest[digits..].starts_with(";2;") {
                return (entries, rest);
            }
            let end = rest[1..].find('#').map_or(rest.len(), |i| i + 1);
            entries.push(&rest[..end]);
            rest = &rest[end..];
        }
    }

    #[test]
    fn a_white_image_is_one_color_in_one_band() {
        let rgba = [255u8; 2 * 6 * 4];
        let text = sixel(&rgba, 2, 6, 1);
        assert!(text.starts_with("\x1bPq\"1;1;2;6"), "{text}");
        let (palette, body) = split(&text);
        assert_eq!(palette, ["#0;2;100;100;100"]);
        assert_eq!(body, "#0~~$-\x1b\\");
    }

    #[test]
    fn scaled_pixels_repeat_across_and_grow_down_through_the_aspect_ratio() {
        let rgba = [255u8; 2 * 3 * 4];
        let text = sixel(&rgba, 2, 3, 2);
        // Three rows of two pixels each: the bits of rows 0 to 2 (63 + 7 = 'F').
        assert!(text.starts_with("\x1bPq\"2;1;4;3"), "{text}");
        assert_eq!(split(&text).1, "#0!4F$-\x1b\\");
    }

    #[test]
    fn the_height_is_cut_to_whole_bands() {
        let rgba = [0u8; 8 * 4];
        let text = sixel(&rgba, 1, 8, 1);
        assert!(text.starts_with("\x1bPq\"1;1;1;6"), "{text}");
        assert_eq!(split(&text).1.matches('-').count(), 1);
    }

    #[test]
    fn two_colors_share_a_column_with_their_own_bits() {
        // Rows 0 to 2 white, rows 3 to 5 black: white has bits 0-2 (63 + 7 = 'F'), black
        // bits 3-5 (63 + 56 = 'w'). The lower half of the split, black, is color 0.
        let mut rgba = vec![255u8; 6 * 4];
        rgba[12..].fill(0);
        let text = sixel(&rgba, 1, 6, 1);
        let (palette, body) = split(&text);
        assert_eq!(palette, ["#0;2;0;0;0", "#1;2;100;100;100"]);
        assert_eq!(body, "#1F$#0w$-\x1b\\");
    }

    #[test]
    fn a_dark_gradient_keeps_every_shade() {
        let rgba: Vec<u8> = (0..60u8).flat_map(|b| [0, 0, b, 255]).collect();
        let text = sixel(&rgba, 60, 1, 1);
        assert_eq!(split(&text).0.len(), 60);
    }

    #[test]
    fn a_colorful_image_gets_256_colors() {
        let rgba: Vec<u8> = (0..64u32 * 64)
            .flat_map(|i| {
                [
                    (i % 64 * 4) as u8,
                    (i / 64 * 4) as u8,
                    (i * 7 % 256) as u8,
                    255,
                ]
            })
            .collect();
        let text = sixel(&rgba, 64, 64, 1);
        assert_eq!(split(&text).0.len(), COLORS);
        let mut out = Vec::new();
        Encoder::default().encode(&rgba, (64, 64), 1, 16, &mut out);
        assert_eq!(split(&String::from_utf8(out).unwrap()).0.len(), 16);
    }
}
