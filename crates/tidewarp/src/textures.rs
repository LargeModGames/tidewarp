//! Disk textures: the images a host adds by name, and the names a preset's samplers pick.

use crate::eel::Rng;
use crate::engine::{Error, MAX_SIDE};

/// Bytes a decoded image may allocate.
#[cfg(feature = "textures")]
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;

/// How many random samplers there are: `rand00` to `rand15`.
const RAND_SAMPLERS: u32 = 16;

/// Sampler names that are not disk textures, after `sampler_` and the filter prefix.
const BUILT_IN: [&str; 11] = [
    "main",
    "blur1",
    "blur2",
    "blur3",
    "tidewarp_fft",
    "noise_lq",
    "noise_lq_lite",
    "noise_mq",
    "noise_hq",
    "noisevol_lq",
    "noisevol_hq",
];

/// An image for [`Engine::add_texture`](crate::Engine::add_texture): RGBA8 rows, top row first.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextureImage {
    /// Width in pixels, from 1 to [`MAX_SIDE`].
    pub width: u32,
    /// Height in pixels, from 1 to [`MAX_SIDE`].
    pub height: u32,
    /// Four bytes per pixel, `width * height * 4` in all.
    pub rgba: Vec<u8>,
}

impl TextureImage {
    /// Checks the size: each side from 1 to [`MAX_SIDE`], and four bytes per pixel.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<TextureImage, Error> {
        let image = TextureImage {
            width,
            height,
            rgba,
        };
        image.check()?;
        Ok(image)
    }

    /// Decodes a JPEG, PNG or TGA file. Images wider or taller than [`MAX_SIDE`] are refused
    /// before they are decoded.
    #[cfg(feature = "textures")]
    #[cfg_attr(docsrs, doc(cfg(feature = "textures")))]
    pub fn decode(bytes: &[u8]) -> Result<TextureImage, Error> {
        let failed = |e: image::ImageError| Error::Texture(e.to_string());
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| Error::Texture(e.to_string()))?;
        if reader.format().is_none() {
            // TGA files have no signature to guess from.
            reader.set_format(image::ImageFormat::Tga);
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_DECODE_BYTES);
        reader.limits(limits);
        let rgba = reader.decode().map_err(failed)?.into_rgba8();
        TextureImage::new(rgba.width(), rgba.height(), rgba.into_raw())
    }

    pub(crate) fn check(&self) -> Result<(), Error> {
        let sides = 1..=MAX_SIDE;
        if !sides.contains(&self.width) || !sides.contains(&self.height) {
            return Err(Error::Texture(format!(
                "a texture is {}x{}, each side must be 1 to {MAX_SIDE}",
                self.width, self.height
            )));
        }
        let bytes = u64::from(self.width) * u64::from(self.height) * 4;
        if self.rgba.len() as u64 != bytes {
            return Err(Error::Texture(format!(
                "a {}x{} texture needs {bytes} bytes, not {}",
                self.width,
                self.height,
                self.rgba.len()
            )));
        }
        Ok(())
    }
}

/// The disk textures that the shader texts name with `sampler_`, lowercase, each once, without
/// the filter prefix. Comments are skipped; a sampler hidden behind a `#define` still counts.
/// A GPU engine reads them from the translated shaders instead, after the preprocessor.
pub(crate) fn sampled(shaders: &[&str]) -> Vec<String> {
    let mut names = Vec::new();
    for text in shaders {
        for word in identifiers(text) {
            let word = word.to_ascii_lowercase();
            let Some(rest) = word.strip_prefix("sampler_").filter(|r| *r != "state") else {
                continue;
            };
            let name = match rest.get(..3) {
                Some("fw_" | "fc_" | "pw_" | "pc_") => &rest[3..],
                _ => rest,
            };
            if !name.is_empty() && !BUILT_IN.contains(&name) && !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// The identifiers of HLSL text outside `//` and `/* */` comments.
fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() {
            let rest = &bytes[at..];
            if rest.starts_with(b"//") {
                at += rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
            } else if rest.starts_with(b"/*") {
                at += rest
                    .windows(2)
                    .skip(2)
                    .position(|w| w == b"*/")
                    .map_or(rest.len(), |p| p + 4);
            } else if rest[0].is_ascii_alphabetic() || rest[0] == b'_' {
                let len = rest
                    .iter()
                    .position(|&b| !(b.is_ascii_alphanumeric() || b == b'_'))
                    .unwrap_or(rest.len());
                at += len;
                return Some(&text[at - len..at]);
            } else if rest[0].is_ascii_digit() {
                at += rest
                    .iter()
                    .position(|&b| !(b.is_ascii_alphanumeric() || b == b'_' || b == b'.'))
                    .unwrap_or(rest.len());
            } else {
                at += 1;
            }
        }
        None
    })
}

/// The name prefix a `rand00` to `rand15` sampler picks from, `""` for any name.
fn rand_prefix(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("rand")?;
    let number: u32 = rest
        .get(..2)
        .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))?
        .parse()
        .ok()?;
    if number >= RAND_SAMPLERS {
        return None;
    }
    match &rest[2..] {
        "" => Some(""),
        suffix => suffix.strip_prefix('_'),
    }
}

/// The texture behind each sampler name: itself, or for a `randNN` sampler a random one of
/// `offered` that starts with its prefix, different from the other random picks while
/// enough names are left. `None` keeps the grey stand-in.
pub(crate) fn pick(
    samplers: &[String],
    offered: &[String],
    seed: u64,
) -> Vec<(String, Option<String>)> {
    // The generator ignores the lowest seed bit, where the preset slot is, so mix it in.
    let mut rng = Rng::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29));
    let mut order: Vec<&String> = samplers.iter().collect();
    order.sort();
    let mut chosen: Vec<&String> = Vec::new();
    let mut picks: Vec<(String, Option<String>)> = Vec::new();
    for sampler in order {
        let Some(prefix) = rand_prefix(sampler) else {
            picks.push((sampler.clone(), Some(sampler.clone())));
            continue;
        };
        let candidates: Vec<&String> = offered.iter().filter(|n| n.starts_with(prefix)).collect();
        let fresh: Vec<&String> = candidates
            .iter()
            .copied()
            .filter(|n| !chosen.contains(n))
            .collect();
        let pool = if fresh.is_empty() { candidates } else { fresh };
        let choice =
            (!pool.is_empty()).then(|| pool[(rng.next_u64() % pool.len() as u64) as usize]);
        chosen.extend(choice);
        picks.push((sampler.clone(), choice.cloned()));
    }
    picks
}

/// A texture the host added; on a GPU engine, its uploaded copy and size.
pub(crate) struct Stored {
    #[cfg(feature = "gpu")]
    pub(crate) gpu: Option<(wgpu::TextureView, [u32; 2])>,
}

/// Lowercase, sorted names without repeats.
pub(crate) fn normalize(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = names.into_iter().map(|n| n.to_ascii_lowercase()).collect();
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests;
