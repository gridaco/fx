//! The canonical output formats of `image.generate`.

use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Svg,
    Gif,
}

impl ImageFormat {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "png" => Some(Self::Png),
            "svg" => Some(Self::Svg),
            "gif" => Some(Self::Gif),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Gif => "gif",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Svg => "image/svg+xml",
            Self::Gif => "image/gif",
        }
    }

    pub fn feature(self) -> &'static str {
        match self {
            Self::Png => "png_output",
            Self::Svg => "svg_output",
            Self::Gif => "gif_output",
        }
    }

    /// Routes authored before format selection implicitly supported PNG.
    pub fn is_supported(self, features: &BTreeSet<String>) -> bool {
        features.contains(self.feature())
            || self == Self::Png
                && !features.contains(Self::Svg.feature())
                && !features.contains(Self::Gif.feature())
    }
}
