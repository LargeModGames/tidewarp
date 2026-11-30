//! Images as Sixel graphics, with a palette of up to 256 colors made from each frame by
//! median cut, so that a dark frame gets its dark shades and a colorful frame its colors.
//! A frame with no more distinct colors than registers gets those colors exactly.

use std::io::Write;

/// Sixel terminals have 256 color registers.
const COLORS: usize = 256;

/// The value 0-100 a Sixel color register stores for each 0-255 channel value.
const PERCENT: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = ((i * 100 + 127) / 255) as u8;
        i += 1;
    }
    table
};

/// Reuses its buffers from frame to frame.
#[derive(Debug, Default)]
pub struct Encoder {
    /// Each pixel's color as 0xRRGGBB, with its position in the image.
    pixels: Vec<(u32, u32)>,
    /// Each image pixel's palette index.
    indices: Vec<u8>,
    /// For each color, the sixel bits of each column in the current band.
    bits: Vec<u8>,
    /// The registers of this frame, as 0-100 percent.
    palette: Vec<[u8; 3]>,
    /// The open-addressed table of the exact colors: percent color + 1, 0 when empty.
    keys: Vec<u32>,
    /// The register of each `keys` slot.
    slots: Vec<u8>,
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
        let (count, colors) = (width * rows, (colors as usize).clamp(2, COLORS));
        if !self.exact(rgba, count, colors) {
            let palette = self.quantize(rgba, count, colors);
            self.palette = palette
                .iter()
                .map(|c| c.map(|v| PERCENT[usize::from(v)]))
                .collect();
        }
        let _ = write!(out, "\x1bPq\"{scale};1;{};{rows}", width * scale);
        for (i, [r, g, b]) in self.palette.iter().enumerate() {
            let _ = write!(out, "#{i};2;{r};{g};{b}");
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

    /// Gives each distinct percent color its own register when there are at most `colors`
    /// of them. Fills `palette` and `indices` and returns true, or returns false.
    fn exact(&mut self, rgba: &[u8], count: usize, colors: usize) -> bool {
        let size = 4 * COLORS;
        self.keys.clear();
        self.keys.resize(size, 0);
        self.slots.resize(size, 0);
        self.indices.resize(count, 0);
        self.palette.clear();
        let mut last = (0u32, 0u8);
        for (i, p) in rgba.as_chunks::<4>().0[..count].iter().enumerate() {
            let [r, g, b] = [p[0], p[1], p[2]].map(|c| PERCENT[usize::from(c)]);
            let key = (u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)) + 1;
            if key != last.0 {
                let mut slot = (key.wrapping_mul(0x9E37_79B1) >> 22) as usize;
                loop {
                    if self.keys[slot] == key {
                        break;
                    }
                    if self.keys[slot] == 0 {
                        if self.palette.len() == colors {
                            return false;
                        }
                        self.keys[slot] = key;
                        self.slots[slot] = self.palette.len() as u8;
                        self.palette.push([r, g, b]);
                        break;
                    }
                    slot = (slot + 1) % size;
                }
                last = (key, self.slots[slot]);
            }
            self.indices[i] = last.1;
        }
        true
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

    /// Decodes a scale 1 image to RGB, as a terminal shows it.
    fn decode(text: &str, width: usize, height: usize) -> Vec<[u8; 3]> {
        let (entries, body) = split(text);
        let palette: Vec<[u8; 3]> = entries
            .iter()
            .map(|e| {
                let v: Vec<u32> = e.split(';').skip(2).map(|n| n.parse().unwrap()).collect();
                [0, 1, 2].map(|k| ((v[k] * 255 + 50) / 100) as u8)
            })
            .collect();
        let mut image = vec![[0u8; 3]; width * height];
        let (mut x, mut band, mut color) = (0, 0, 0);
        let mut chars = body.bytes().peekable();
        let number = |chars: &mut std::iter::Peekable<std::str::Bytes>| {
            let mut n = 0;
            while let Some(c) = chars.next_if(u8::is_ascii_digit) {
                n = n * 10 + usize::from(c - b'0');
            }
            n
        };
        while let Some(c) = chars.next() {
            let (repeat, char) = match c {
                b'#' => {
                    color = number(&mut chars);
                    continue;
                }
                b'$' => {
                    x = 0;
                    continue;
                }
                b'-' => {
                    (x, band) = (0, band + 1);
                    continue;
                }
                b'!' => (number(&mut chars), chars.next().unwrap()),
                b'?'..=b'~' => (1, c),
                _ => break,
            };
            for _ in 0..repeat {
                for bit in 0..6 {
                    if (char - b'?') & 1 << bit != 0 {
                        image[(band * 6 + bit) * width + x] = palette[color];
                    }
                }
                x += 1;
            }
        }
        image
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
        // bits 3-5 (63 + 56 = 'w'). White comes first, so it is color 0.
        let mut rgba = vec![255u8; 6 * 4];
        rgba[12..].fill(0);
        let text = sixel(&rgba, 1, 6, 1);
        let (palette, body) = split(&text);
        assert_eq!(palette, ["#0;2;100;100;100", "#1;2;0;0;0"]);
        assert_eq!(body, "#0F$#1w$-\x1b\\");
    }

    #[test]
    fn a_dark_gradient_keeps_every_shade_a_register_can_hold() {
        let rgba: Vec<u8> = (0..60u8).flat_map(|b| [0, 0, b, 255]).collect();
        let text = sixel(&rgba, 60, 1, 1);
        assert_eq!(split(&text).0.len(), usize::from(PERCENT[59]) + 1);
    }

    #[test]
    fn an_image_with_no_more_colors_than_registers_gets_them_exactly() {
        // 125 colors that a 0-100 register holds exactly.
        let levels = [0u8, 64, 128, 191, 255];
        let colors: Vec<[u8; 3]> = (0..125)
            .map(|i| [levels[i / 25], levels[i / 5 % 5], levels[i % 5]])
            .collect();
        let rgba: Vec<u8> = (0..125 * 12)
            .flat_map(|i| {
                let [r, g, b] = colors[(i * 7 + i / 125) % 125];
                [r, g, b, 255]
            })
            .collect();
        let text = sixel(&rgba, 125, 12, 1);
        assert_eq!(split(&text).0.len(), 125);
        let decoded = decode(&text, 125, 12);
        for (pixel, shown) in rgba.as_chunks::<4>().0.iter().zip(&decoded) {
            assert_eq!(&pixel[..3], shown);
        }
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
