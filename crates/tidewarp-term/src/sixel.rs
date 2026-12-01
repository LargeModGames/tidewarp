//! Images as Sixel graphics, with a palette of up to 256 colors made for each frame.
//!
//! A frame with no more distinct colors than registers gets those colors exactly. Any
//! other frame gets a palette that k-means refines from frame to frame, so still areas
//! keep their colors, and an ordered dither between the two registers nearest to each
//! pixel, so smooth gradients do not break into bands.

use std::io::Write;

/// Sixel terminals have 256 color registers.
const COLORS: usize = 256;
/// The histogram, and the cache of the two registers nearest to each bin, have
/// 2^(3 * BITS) bins.
const BITS: u32 = 6;
/// The k-means steps for a frame: from the last frame's centers, or from a median cut.
const STEPS: usize = 2;
const FIRST_STEPS: usize = 3;
/// How many neighbors of each center the search from a known pair looks at.
const NEIGHBORS: usize = 8;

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

/// The 8x8 Bayer matrix, 0 to 63.
const BAYER: [[u8; 8]; 8] = {
    let mut table = [[0u8; 8]; 8];
    let mut y = 0;
    while y < 8 {
        let mut x = 0;
        while x < 8 {
            let v = x ^ y;
            table[y][x] = (((v & 1) << 5)
                | ((y & 1) << 4)
                | ((v & 2) << 2)
                | ((y & 2) << 1)
                | ((v & 4) >> 1)
                | ((y & 4) >> 2)) as u8;
            x += 1;
        }
        y += 1;
    }
    table
};

/// Reuses its buffers from frame to frame, and keeps the k-means centers so that the next
/// frame's palette starts from them.
#[derive(Debug, Default)]
pub struct Encoder {
    /// Each image pixel's register.
    indices: Vec<u8>,
    /// For each register, the sixel bits of each column in the current band.
    bits: Vec<u8>,
    /// The registers of this frame, as 0-100 percent.
    palette: Vec<[u8; 3]>,
    /// The open-addressed table of the exact colors: percent color + 1, 0 when empty.
    keys: Vec<u32>,
    /// The register of each `keys` slot.
    slots: Vec<u8>,
    /// Pixel count and channel sums of each histogram bin.
    bins: Vec<[u64; 4]>,
    /// The non-empty bins.
    samples: Vec<Sample>,
    /// The k-means centers.
    centers: Vec<[f32; 3]>,
    /// The register of each center.
    owner: Vec<u8>,
    /// The two centers nearest to each bin, as stamp << 16 | first << 8 | second. A pair
    /// from this frame or the last one is where the next search starts.
    nearest: Vec<u32>,
    /// The frame count that marks the pairs in `nearest`.
    stamp: u16,
}

/// The mean color of a histogram bin, with its pixel count.
#[derive(Debug, Clone, Copy)]
struct Sample {
    color: [f32; 3],
    weight: f32,
    bin: u32,
}

impl Encoder {
    /// Appends an RGBA image of `width` by `height` pixels, each pixel drawn as `scale` by
    /// `scale` terminal pixels. The height is cut to whole bands of six rows, so the image
    /// never reaches past the area it was sized for.
    ///
    /// Each Sixel pixel is `scale` terminal pixels tall through the pixel aspect ratio, so
    /// the terminal decodes one row per image row. The palette has at most `colors`
    /// entries, the registers the terminal has. The palette starts from the last frame's,
    /// so keep one encoder for one stream of frames.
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
        let count = width * rows;
        let colors = (colors as usize).clamp(2, COLORS);
        if !self.exact(rgba, count, colors) {
            self.quantize(rgba, count, colors);
            self.map(rgba, count, width);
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
        self.centers.clear();
        true
    }

    /// Makes the palette of at most `colors` registers for the first `count` pixels and
    /// finds the two registers nearest to each histogram bin. The k-means steps start from
    /// the last frame's centers, or from a median cut when there are none.
    fn quantize(&mut self, rgba: &[u8], count: usize, colors: usize) {
        self.bins.resize(1 << (3 * BITS), [0; 4]);
        self.nearest.resize(1 << (3 * BITS), 0);
        self.samples.clear();
        for p in &rgba.as_chunks::<4>().0[..count] {
            let bin = bin(p);
            let entry = &mut self.bins[bin];
            if entry[0] == 0 {
                self.samples.push(Sample {
                    color: [0.0; 3],
                    weight: 0.0,
                    bin: bin as u32,
                });
            }
            entry[0] += 1;
            for k in 0..3 {
                entry[k + 1] += u64::from(p[k]);
            }
        }
        for sample in &mut self.samples {
            let [n, r, g, b] = std::mem::take(&mut self.bins[sample.bin as usize]);
            sample.weight = n as f32;
            sample.color = [r, g, b].map(|s| s as f32 / n as f32);
        }
        self.stamp = self.stamp.wrapping_add(1);
        let steps = if self.centers.is_empty() || self.centers.len() > colors {
            self.stamp = self.stamp.wrapping_add(2);
            self.centers = median_cut(&mut self.samples, colors);
            FIRST_STEPS
        } else {
            STEPS
        };
        for _ in 0..steps {
            self.refine(colors, true);
        }
        self.refine(colors, false);
    }

    /// Makes the palette from the centers and finds the two registers nearest to each
    /// sample. With `step`, then moves each center to the mean of the samples nearest to
    /// it. Centers that share a register or get no samples, and the centers missing up to
    /// `colors`, move to the samples with the largest weighted error.
    fn refine(&mut self, colors: usize, step: bool) {
        self.palette.clear();
        self.owner.clear();
        let mut own = vec![false; self.centers.len()];
        for (i, center) in self.centers.iter().enumerate() {
            let color = center.map(percent);
            let register = match self.palette.iter().position(|p| *p == color) {
                Some(r) => r,
                None => {
                    own[i] = true;
                    self.palette.push(color);
                    self.palette.len() - 1
                }
            };
            self.owner.push(register as u8);
        }
        let points = shown_centers(&self.centers);
        let ids: Vec<usize> = (0..points.len()).filter(|&i| own[i]).collect();
        let search = Search::new(&points, &ids);
        let close = neighbors(&points, &ids);
        let mut sums = vec![[0f64; 4]; points.len()];
        let mut errors: Vec<(f32, u32)> = Vec::with_capacity(self.samples.len());
        for (i, s) in self.samples.iter().enumerate() {
            let hint = self.nearest[s.bin as usize];
            let pair = (usize::from((hint >> 8) as u8), usize::from(hint as u8));
            let fresh = self.stamp.wrapping_sub((hint >> 16) as u16) <= 1;
            let (a, b, d) =
                if fresh && own.get(pair.0) == Some(&true) && own.get(pair.1) == Some(&true) {
                    local(&points, &close, pair, s.color)
                } else {
                    search.nearest2(s.color)
                };
            self.nearest[s.bin as usize] = u32::from(self.stamp) << 16 | (a as u32) << 8 | b as u32;
            if step {
                let sum = &mut sums[a];
                for (total, c) in sum.iter_mut().zip(s.color) {
                    *total += f64::from(c * s.weight);
                }
                sum[3] += f64::from(s.weight);
                errors.push((d * s.weight, i as u32));
            }
        }
        if !step {
            return;
        }
        let mut free = Vec::new();
        for (i, (center, sum)) in self.centers.iter_mut().zip(&sums).enumerate() {
            if sum[3] > 0.0 {
                *center = [0, 1, 2].map(|k| (sum[k] / sum[3]) as f32);
            } else {
                free.push(i);
            }
        }
        free.extend(self.centers.len()..colors.min(self.samples.len()));
        let n = free.len().min(errors.len());
        if n < errors.len() {
            errors.select_nth_unstable_by(n, |a, b| b.0.total_cmp(&a.0));
        }
        for (&slot, &(_, at)) in free.iter().zip(&errors[..n]) {
            let color = self.samples[at as usize].color;
            if slot < self.centers.len() {
                self.centers[slot] = color;
            } else {
                self.centers.push(color);
            }
        }
    }

    /// Sets each pixel's register by an ordered dither between the two registers nearest
    /// to its bin: the second one where the 8x8 Bayer threshold is below the pixel's
    /// position on the line between them.
    fn map(&mut self, rgba: &[u8], count: usize, width: usize) {
        let points = shown_centers(&self.centers);
        for (i, p) in rgba.as_chunks::<4>().0[..count].iter().enumerate() {
            let pair = self.nearest[bin(p)];
            let (mut a, mut b) = (usize::from((pair >> 8) as u8), usize::from(pair as u8));
            let f = [p[0], p[1], p[2]].map(f32::from);
            if distance(points[b], f) < distance(points[a], f) {
                (a, b) = (b, a);
            }
            let (pa, pb) = (points[a], points[b]);
            let ab = [0, 1, 2].map(|k| pb[k] - pa[k]);
            let length = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
            let mut index = a;
            if length > 0.0 {
                let along = (0..3).map(|k| (f[k] - pa[k]) * ab[k]).sum::<f32>() / length;
                let threshold = (f32::from(BAYER[i / width % 8][i % width % 8]) + 0.5) / 64.0;
                if along > threshold {
                    index = b;
                }
            }
            self.indices[i] = self.owner[index];
        }
    }
}

fn bin(p: &[u8; 4]) -> usize {
    let shift = 8 - BITS;
    (usize::from(p[0] >> shift) << (2 * BITS))
        | (usize::from(p[1] >> shift) << BITS)
        | usize::from(p[2] >> shift)
}

/// The color each center's register shows, on the 0-255 scale.
fn shown_centers(centers: &[[f32; 3]]) -> Vec<[f32; 3]> {
    centers
        .iter()
        .map(|c| c.map(|v| shown(percent(v))))
        .collect()
}

/// The nearest [`NEIGHBORS`] of each of the points `ids` among them.
fn neighbors(points: &[[f32; 3]], ids: &[usize]) -> Vec<[u8; NEIGHBORS]> {
    let mut close = vec![[0u8; NEIGHBORS]; points.len()];
    for &i in ids {
        let mut best = [(f32::MAX, i as u8); NEIGHBORS];
        for &j in ids {
            let d = distance(points[i], points[j]);
            if j != i && d < best[NEIGHBORS - 1].0 {
                let mut at = NEIGHBORS - 1;
                while at > 0 && best[at - 1].0 > d {
                    best[at] = best[at - 1];
                    at -= 1;
                }
                best[at] = (d, j as u8);
            }
        }
        close[i] = best.map(|(_, j)| j);
    }
    close
}

/// The nearest two points to `q` near a pair that was nearest before: the pair and their
/// neighbors, and then the neighbors of each new nearest, until the nearest stays. Returns
/// them with the squared distance to the nearest.
fn local(
    points: &[[f32; 3]],
    close: &[[u8; NEIGHBORS]],
    (a, b): (usize, usize),
    q: [f32; 3],
) -> (usize, usize, f32) {
    let mut best = (distance(points[a], q), a);
    let mut second = (distance(points[b], q), b);
    if second.0 < best.0 {
        (best, second) = (second, best);
    }
    let consider = |i: usize, best: &mut (f32, usize), second: &mut (f32, usize)| {
        if i == best.1 || i == second.1 {
            return;
        }
        let d = distance(points[i], q);
        if d < best.0 {
            *second = *best;
            *best = (d, i);
        } else if d < second.0 {
            *second = (d, i);
        }
    };
    for &i in &close[second.1] {
        consider(usize::from(i), &mut best, &mut second);
    }
    let mut from = usize::MAX;
    while from != best.1 {
        from = best.1;
        for &i in &close[from] {
            consider(usize::from(i), &mut best, &mut second);
        }
    }
    (best.1, second.1, best.0)
}

/// The points `ids` sorted along their widest channel, for nearest-point queries that stop
/// once that channel alone is farther than the second best.
struct Search {
    axis: usize,
    sorted: Vec<([f32; 3], usize)>,
}

impl Search {
    fn new(points: &[[f32; 3]], ids: &[usize]) -> Search {
        let spread = |k: usize| {
            let (low, high) = ids.iter().fold((f32::MAX, f32::MIN), |(l, h), &i| {
                (l.min(points[i][k]), h.max(points[i][k]))
            });
            high - low
        };
        let axis = (0..3)
            .max_by(|&a, &b| spread(a).total_cmp(&spread(b)))
            .unwrap_or(0);
        let mut sorted: Vec<([f32; 3], usize)> = ids.iter().map(|&i| (points[i], i)).collect();
        sorted.sort_unstable_by(|a, b| a.0[axis].total_cmp(&b.0[axis]));
        Search { axis, sorted }
    }

    /// The nearest and second nearest point to `q`, and the squared distance to the
    /// nearest. Both are the nearest when there is one point.
    fn nearest2(&self, q: [f32; 3]) -> (usize, usize, f32) {
        let axis = self.axis;
        let mut best = (f32::MAX, 0);
        let mut second = (f32::MAX, 0);
        let start = self.sorted.partition_point(|s| s.0[axis] < q[axis]);
        let (mut down, mut up) = (start, start);
        loop {
            let below = (down > 0).then(|| q[axis] - self.sorted[down - 1].0[axis]);
            let above = self.sorted.get(up).map(|s| s.0[axis] - q[axis]);
            let (gap, go_up) = match (below, above) {
                (Some(b), Some(a)) => (a.min(b), a < b),
                (Some(b), None) => (b, false),
                (None, Some(a)) => (a, true),
                (None, None) => break,
            };
            if gap * gap >= second.0 {
                break;
            }
            let (p, i) = if go_up {
                up += 1;
                self.sorted[up - 1]
            } else {
                down -= 1;
                self.sorted[down]
            };
            let d = distance(p, q);
            if d < best.0 {
                second = best;
                best = (d, i);
            } else if d < second.0 {
                second = (d, i);
            }
        }
        if second.0 == f32::MAX {
            second = best;
        }
        (best.1, second.1, best.0)
    }
}

/// The decoded 0-255 value of a 0-100 register value.
fn shown(percent: u8) -> f32 {
    f32::from(((u16::from(percent) * 255 + 50) / 100) as u8)
}

fn percent(value: f32) -> u8 {
    (value.clamp(0.0, 255.0) * 100.0 / 255.0).round() as u8
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

/// Splits the samples into at most `colors` boxes, each time the box with the largest
/// weighted error at the weighted median of its widest channel. Returns each box's mean.
fn median_cut(samples: &mut [Sample], colors: usize) -> Vec<[f32; 3]> {
    let mut boxes = vec![measure(samples, 0, samples.len())];
    while boxes.len() < colors {
        let Some(at) = (0..boxes.len())
            .filter(|&i| boxes[i].end - boxes[i].start > 1)
            .max_by(|&a, &b| boxes[a].error.total_cmp(&boxes[b].error))
        else {
            break;
        };
        let ColorBox {
            start,
            end,
            channel,
            ..
        } = boxes[at];
        let part = &mut samples[start..end];
        part.sort_unstable_by(|a, b| a.color[channel].total_cmp(&b.color[channel]));
        let total: f32 = part.iter().map(|s| s.weight).sum();
        let (mut acc, mut mid) = (0.0, start + 1);
        for (i, s) in part[..part.len() - 1].iter().enumerate() {
            acc += s.weight;
            mid = start + i + 1;
            if acc >= total / 2.0 {
                break;
            }
        }
        boxes[at] = measure(samples, start, mid);
        boxes.push(measure(samples, mid, end));
    }
    boxes.iter().map(|b| b.mean).collect()
}

/// Samples `start..end`, with their mean, weighted error and widest channel.
#[derive(Debug, Clone, Copy)]
struct ColorBox {
    start: usize,
    end: usize,
    mean: [f32; 3],
    error: f32,
    channel: usize,
}

fn measure(samples: &[Sample], start: usize, end: usize) -> ColorBox {
    let (mut sum, mut square, mut weight) = ([0f64; 3], [0f64; 3], 0f64);
    for s in &samples[start..end] {
        let w = f64::from(s.weight);
        weight += w;
        for k in 0..3 {
            let c = f64::from(s.color[k]);
            sum[k] += w * c;
            square[k] += w * c * c;
        }
    }
    let weight = weight.max(1e-9);
    let spread = [0, 1, 2].map(|k| square[k] - sum[k] * sum[k] / weight);
    let channel = (0..3)
        .max_by(|&a, &b| spread[a].total_cmp(&spread[b]))
        .unwrap_or(0);
    ColorBox {
        start,
        end,
        mean: sum.map(|s| (s / weight) as f32),
        error: spread.iter().sum::<f64>() as f32,
        channel,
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

    /// A smooth image of `width` by `height` with more colors than registers.
    fn gradient(width: u32, height: u32) -> Vec<u8> {
        (0..width * height)
            .flat_map(|i| {
                let (x, y) = (i % width, i / width);
                [
                    (x * 255 / width) as u8,
                    (y * 255 / height) as u8,
                    (128 + x / 4) as u8,
                    255,
                ]
            })
            .collect()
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
    fn a_colorful_image_gets_256_different_registers() {
        let text = sixel(&gradient(64, 64), 64, 60, 1);
        let palette = split(&text).0;
        assert_eq!(palette.len(), COLORS);
        let colors: std::collections::HashSet<&str> = palette
            .iter()
            .map(|e| &e[e.find(";2;").unwrap()..])
            .collect();
        assert_eq!(colors.len(), COLORS);
        let mut out = Vec::new();
        Encoder::default().encode(&gradient(64, 64), (64, 64), 1, 16, &mut out);
        assert_eq!(split(&String::from_utf8(out).unwrap()).0.len(), 16);
    }

    #[test]
    fn a_gradient_decodes_close_to_its_source_in_8x8_blocks() {
        // With 64 registers the gradient needs dither: the 8x8 blocks of the decoded image
        // average close to the source. The corners lie outside every pair of registers.
        let (width, height) = (128, 48);
        let rgba = gradient(width as u32, height as u32);
        let mut out = Vec::new();
        Encoder::default().encode(&rgba, (width as u32, height as u32), 1, 64, &mut out);
        let decoded = decode(&String::from_utf8(out).unwrap(), width, height);
        let mut errors = Vec::new();
        for (bx, by) in (0..width / 8).flat_map(|x| (0..height / 8).map(move |y| (x, y))) {
            for k in 0..3 {
                let (mut source, mut shown) = (0f32, 0f32);
                for (x, y) in (0..8).flat_map(|x| (0..8).map(move |y| (x, y))) {
                    let at = (by * 8 + y) * width + bx * 8 + x;
                    source += f32::from(rgba[at * 4 + k]);
                    shown += f32::from(decoded[at][k]);
                }
                errors.push((source - shown).abs() / 64.0);
            }
        }
        let mean = errors.iter().sum::<f32>() / errors.len() as f32;
        let most = errors.iter().copied().fold(0.0, f32::max);
        assert!(mean < 2.0 && most < 12.0, "mean {mean}, most {most}");
    }

    #[test]
    fn an_unchanged_frame_keeps_its_palette_and_dither() {
        let rgba = gradient(64, 48);
        let mut encoder = Encoder::default();
        let frames: Vec<Vec<u8>> = (0..12)
            .map(|_| {
                let mut out = Vec::new();
                encoder.encode(&rgba, (64, 48), 1, 256, &mut out);
                out
            })
            .collect();
        assert_eq!(frames[10], frames[11]);
    }

    #[test]
    fn the_dither_is_the_same_for_the_same_frame() {
        let rgba = gradient(64, 48);
        let encode = || {
            let mut out = Vec::new();
            Encoder::default().encode(&rgba, (64, 48), 1, 16, &mut out);
            out
        };
        assert_eq!(encode(), encode());
    }
}
