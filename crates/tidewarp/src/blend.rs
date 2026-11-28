//! The blend patterns of MilkDrop 3: the shapes a preset change or a double preset mixes
//! two images through.

/// The shape that a blend mixes two presets through. The names are the ones MilkDrop 3
/// writes as `blending_pattern` in `.milk2` files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlendPattern {
    /// A circle.
    Cercle,
    /// A straight edge that moves across the image.
    Side,
    /// Soft noise.
    Plasma,
    /// Noise with finer detail.
    Plasma2,
    /// Noise with the finest detail.
    Plasma3,
    /// A triangle.
    Triangle,
    /// A spiral with one arm.
    Snail,
    /// A spiral with two arms.
    Snail2,
    /// A spiral with three arms.
    Snail3,
    /// Two edges that move apart from the middle, like a curtain.
    Curtain,
    /// A circle around the middle of the image.
    Zoom,
    /// An edge that moves from top to bottom.
    Horizontal,
    /// An edge that moves from left to right.
    Vertical,
    /// Vertical stripes.
    LinesVertical,
    /// A star with five points.
    Stars,
    /// A square.
    Square,
    /// A grid of cells that change one by one.
    Patches,
    /// Rings.
    Donuts,
    /// A circle around one corner.
    Corner,
    /// An arrow head.
    Arrow,
}

impl BlendPattern {
    /// Every pattern.
    pub const ALL: &'static [BlendPattern] = &[
        BlendPattern::Cercle,
        BlendPattern::Side,
        BlendPattern::Plasma,
        BlendPattern::Plasma2,
        BlendPattern::Plasma3,
        BlendPattern::Triangle,
        BlendPattern::Snail,
        BlendPattern::Snail2,
        BlendPattern::Snail3,
        BlendPattern::Curtain,
        BlendPattern::Zoom,
        BlendPattern::Horizontal,
        BlendPattern::Vertical,
        BlendPattern::LinesVertical,
        BlendPattern::Stars,
        BlendPattern::Square,
        BlendPattern::Patches,
        BlendPattern::Donuts,
        BlendPattern::Corner,
        BlendPattern::Arrow,
    ];

    /// The name in `.milk2` files, in lowercase.
    pub fn name(self) -> &'static str {
        match self {
            BlendPattern::Cercle => "cercle",
            BlendPattern::Side => "side",
            BlendPattern::Plasma => "plasma",
            BlendPattern::Plasma2 => "plasma2",
            BlendPattern::Plasma3 => "plasma3",
            BlendPattern::Triangle => "triangle",
            BlendPattern::Snail => "snail",
            BlendPattern::Snail2 => "snail2",
            BlendPattern::Snail3 => "snail3",
            BlendPattern::Curtain => "curtain",
            BlendPattern::Zoom => "zoom",
            BlendPattern::Horizontal => "horizontal",
            BlendPattern::Vertical => "vertical",
            BlendPattern::LinesVertical => "linesvertical",
            BlendPattern::Stars => "stars",
            BlendPattern::Square => "square",
            BlendPattern::Patches => "patches",
            BlendPattern::Donuts => "donuts",
            BlendPattern::Corner => "corner",
            BlendPattern::Arrow => "arrow",
        }
    }

    /// The pattern with this name, compared without case; `None` for an unknown name.
    pub fn from_name(name: &str) -> Option<BlendPattern> {
        BlendPattern::ALL
            .iter()
            .copied()
            .find(|pattern| pattern.name().eq_ignore_ascii_case(name.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_is_found_by_its_name_in_any_case() {
        for &pattern in BlendPattern::ALL {
            assert_eq!(BlendPattern::from_name(pattern.name()), Some(pattern));
            let upper = pattern.name().to_ascii_uppercase();
            assert_eq!(BlendPattern::from_name(&upper), Some(pattern));
        }
        assert_eq!(BlendPattern::ALL.len(), 20);
    }

    #[test]
    fn an_unknown_name_is_no_pattern() {
        assert_eq!(BlendPattern::from_name("cross2"), None);
        assert_eq!(BlendPattern::from_name(""), None);
    }
}
