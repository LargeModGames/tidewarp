//! The six noise textures shader presets sample, made from the engine seed.

/// Size and smoothness of one noise texture.
#[derive(Debug, Clone, Copy)]
pub(super) struct NoiseSpec {
    pub(super) side: u32,
    pub(super) dims: u8,
    /// Texels per random value along each axis.
    cell: u32,
}

/// In the order of `NoiseTexture`: lq, lq_lite, mq, hq, vol_lq, vol_hq.
pub(super) const SPECS: [NoiseSpec; 6] = [
    NoiseSpec {
        side: 256,
        dims: 2,
        cell: 1,
    },
    NoiseSpec {
        side: 32,
        dims: 2,
        cell: 1,
    },
    NoiseSpec {
        side: 256,
        dims: 2,
        cell: 4,
    },
    NoiseSpec {
        side: 256,
        dims: 2,
        cell: 8,
    },
    NoiseSpec {
        side: 32,
        dims: 3,
        cell: 1,
    },
    NoiseSpec {
        side: 32,
        dims: 3,
        cell: 4,
    },
];

/// RGBA8 texels of each texture in `SPECS`, row by row and slice by slice.
pub(super) fn generate(seed: u64) -> Vec<Vec<u8>> {
    let mut rng = SplitMix(seed ^ 0x6e6f_6973_6573_6565);
    SPECS.iter().map(|spec| texels(&mut rng, *spec)).collect()
}

struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// Random values on a grid `cell` texels apart, wrapping, blended with smoothstep weights.
fn texels(rng: &mut SplitMix, spec: NoiseSpec) -> Vec<u8> {
    let side = spec.side as usize;
    let cell = spec.cell.max(1) as usize;
    let grid = (side / cell).max(1);
    let (depth, grid_depth) = if spec.dims == 3 { (side, grid) } else { (1, 1) };
    let values: Vec<[u8; 4]> = (0..grid * grid * grid_depth)
        .map(|_| {
            let b = rng.next().to_le_bytes();
            [b[0], b[1], b[2], b[3]]
        })
        .collect();
    let split = |i: usize, size: usize| {
        let (i0, t) = (i / cell, (i % cell) as f32 / cell as f32);
        (i0 % size, (i0 + 1) % size, t * t * (3.0 - 2.0 * t))
    };
    let mut out = Vec::with_capacity(side * side * depth * 4);
    for z in 0..depth {
        let (z0, z1, tz) = split(z, grid_depth);
        for y in 0..side {
            let (y0, y1, ty) = split(y, grid);
            for x in 0..side {
                let (x0, x1, tx) = split(x, grid);
                let at = |x: usize, y: usize, z: usize| values[(z * grid + y) * grid + x];
                for k in 0..4 {
                    let plane = |z: usize| {
                        let row = |y: usize| {
                            let (a, b) = (f32::from(at(x0, y, z)[k]), f32::from(at(x1, y, z)[k]));
                            a + (b - a) * tx
                        };
                        row(y0) + (row(y1) - row(y0)) * ty
                    };
                    let v = plane(z0) + (plane(z1) - plane(z0)) * tz;
                    out.push(v.round().clamp(0.0, 255.0) as u8);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mean absolute difference of horizontally neighbouring red values.
    fn roughness(texels: &[u8], side: usize) -> f64 {
        let mut sum = 0.0;
        for row in texels.chunks(side * 4) {
            for pair in row.chunks(4).collect::<Vec<_>>().windows(2) {
                sum += (f64::from(pair[0][0]) - f64::from(pair[1][0])).abs();
            }
        }
        sum / (texels.len() / 4) as f64
    }

    #[test]
    fn every_texture_has_the_documented_size() {
        let textures = generate(1);
        for (texels, spec) in textures.iter().zip(SPECS) {
            let depth = if spec.dims == 3 { spec.side } else { 1 };
            assert_eq!(texels.len(), (spec.side * spec.side * depth * 4) as usize);
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_noise() {
        assert_eq!(generate(42), generate(42));
        assert_ne!(generate(42), generate(43));
    }

    #[test]
    fn smoother_textures_change_less_between_neighbours() {
        let textures = generate(5);
        let (lq, mq, hq) = (
            roughness(&textures[0], 256),
            roughness(&textures[2], 256),
            roughness(&textures[3], 256),
        );
        assert!(lq > 60.0, "lq {lq}");
        assert!(mq < lq / 3.0, "mq {mq} lq {lq}");
        assert!(hq < mq * 0.75, "hq {hq} mq {mq}");
        assert!(roughness(&textures[5], 32) < roughness(&textures[4], 32) / 3.0);
    }
}
