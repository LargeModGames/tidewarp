//! Disk textures: the images a host adds by name, and the names a preset's samplers pick.

use crate::engine::{Error, MAX_SIDE};

/// Bytes a decoded image may allocate.
#[cfg(feature = "textures")]
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_accepts_four_bytes_per_pixel() {
        let image = TextureImage::new(2, 3, vec![7; 24]).unwrap();
        assert_eq!((image.width, image.height, image.rgba.len()), (2, 3, 24));
    }

    #[test]
    fn new_refuses_a_wrong_byte_count_and_sides_out_of_range() {
        for (w, h, len) in [
            (2, 3, 23),
            (0, 3, 0),
            (2, 0, 0),
            (MAX_SIDE + 1, 1, (MAX_SIDE + 1) * 4),
        ] {
            let len = len as usize;
            assert!(
                matches!(
                    TextureImage::new(w, h, vec![0; len]),
                    Err(Error::Texture(_))
                ),
                "{w}x{h} with {len} bytes"
            );
        }
    }

    #[cfg(feature = "textures")]
    fn encoded(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([(x * 40) as u8, (y * 40) as u8, 200, 255])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .to_rgb8()
            .write_to(&mut bytes, format)
            .unwrap();
        bytes.into_inner()
    }

    #[cfg(feature = "textures")]
    #[test]
    fn decode_reads_png_jpeg_and_tga() {
        for format in [
            image::ImageFormat::Png,
            image::ImageFormat::Jpeg,
            image::ImageFormat::Tga,
        ] {
            let image = TextureImage::decode(&encoded(format, 5, 3)).unwrap();
            assert_eq!((image.width, image.height), (5, 3), "{format:?}");
            assert_eq!(image.rgba.len(), 5 * 3 * 4);
            assert!(image.rgba.chunks(4).all(|p| p[3] == 255), "{format:?}");
            assert!(
                image.rgba[2].abs_diff(200) < 8,
                "{format:?}: {:?}",
                &image.rgba[..4]
            );
        }
    }

    #[cfg(feature = "textures")]
    #[test]
    fn decode_refuses_an_image_wider_than_max_side_and_bytes_that_are_no_image() {
        let wide = encoded(image::ImageFormat::Png, MAX_SIDE + 1, 1);
        assert!(matches!(
            TextureImage::decode(&wide),
            Err(Error::Texture(_))
        ));
        assert!(matches!(
            TextureImage::decode(b"not an image"),
            Err(Error::Texture(_))
        ));
    }
}
