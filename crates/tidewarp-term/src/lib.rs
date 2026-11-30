//! Fast Kitty and Sixel encoders for animated RGBA frames in a terminal.
//!
//! The encoders write escape sequences into a `Vec<u8>` that you send to the terminal
//! after you move the cursor to the top-left cell of the image area. They keep no
//! terminal state and read no replies, so they fit next to any TUI library.
//!
//! ```
//! use tidewarp_term::{Protocol, fit, kitty, sixel};
//!
//! // An area of 80 by 24 cells of 10 by 20 pixels.
//! let size = fit(Protocol::Sixel, (80, 24), (10, 20));
//! let rgba = vec![0u8; (size.width * size.height * 4) as usize];
//! let mut out = Vec::new();
//! let mut encoder = sixel::Encoder::default();
//! encoder.encode(&rgba, (size.width, size.height), size.scale, 256, &mut out);
//! // Or, for a Kitty terminal:
//! out.clear();
//! kitty::encode(&rgba, (size.width, size.height), (80, 24), 1, &mut out);
//! ```

pub mod kitty;
pub mod sixel;

/// An image protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// The Kitty graphics protocol: the terminal scales the image to the cell area.
    Kitty,
    /// Sixel: the image is drawn pixel for pixel, enlarged by [`Size::scale`].
    Sixel,
}

/// The size to render a frame at for an area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels; a whole number of six-row Sixel bands when it is 6 or more.
    pub height: u32,
    /// Each pixel is this many terminal pixels wide and high. Pass it to the Sixel
    /// encoder; Kitty terminals scale by themselves.
    pub scale: u32,
}

/// The most pixels [`fit`] asks to render for Sixel. More costs encode time and terminal
/// bandwidth for a picture that whole-pixel enlargement and 256 colors do not make sharper.
pub const MAX_PIXELS: u32 = 100_000;

/// The most pixels [`fit`] asks to render for Kitty. The terminal scales the image
/// smoothly in full color, so a large window shows the extra detail.
pub const KITTY_MAX_PIXELS: u32 = 400_000;

/// The render size for an area of `cols` by `rows` cells of `cell` pixels (width, height):
/// the area at the smallest whole `scale` that stays within [`MAX_PIXELS`], or
/// [`KITTY_MAX_PIXELS`] for Kitty.
pub fn fit(protocol: Protocol, (cols, rows): (u16, u16), cell: (u32, u32)) -> Size {
    let width = u32::from(cols.max(1)) * cell.0.max(1);
    let height = u32::from(rows.max(1)) * cell.1.max(1);
    let budget = match protocol {
        Protocol::Kitty => KITTY_MAX_PIXELS,
        Protocol::Sixel => MAX_PIXELS,
    };
    let scale = (1..)
        .find(|s| (width / s) * (height / s) <= budget)
        .unwrap_or(1);
    let mut height = (height / scale).max(1);
    if protocol == Protocol::Sixel && height >= 6 {
        height -= height % 6;
    }
    Size {
        width: (width / scale).max(1),
        height,
        scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_area_stays_within_the_budget() {
        let size = fit(Protocol::Sixel, (120, 35), (10, 20));
        assert_eq!(size.scale, 3);
        assert_eq!((size.width, size.height), (400, 228));
        assert!(size.width * size.height <= MAX_PIXELS);
    }

    #[test]
    fn kitty_gets_a_larger_budget_than_sixel() {
        // A 1140x1005 pixel area: Sixel needs scale 4, Kitty scale 2.
        let (sixel, kitty) = (
            fit(Protocol::Sixel, (114, 45), (10, 22)),
            fit(Protocol::Kitty, (114, 45), (10, 22)),
        );
        assert_eq!((sixel.scale, kitty.scale), (4, 2));
        assert_eq!((kitty.width, kitty.height), (570, 495));
        assert!(kitty.width * kitty.height <= KITTY_MAX_PIXELS);
    }

    #[test]
    fn a_small_area_renders_pixel_for_pixel() {
        let size = fit(Protocol::Kitty, (20, 5), (10, 20));
        assert_eq!((size.width, size.height, size.scale), (200, 100, 1));
    }

    #[test]
    fn only_sixel_rounds_the_height_to_bands() {
        assert_eq!(fit(Protocol::Sixel, (10, 1), (10, 23)).height, 18);
        assert_eq!(fit(Protocol::Kitty, (10, 1), (10, 23)).height, 23);
    }
}
