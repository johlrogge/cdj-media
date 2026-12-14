//! [`Artwork`]: a track's cover image, as the stick holds it (ADR-024).

/// The JPEG start-of-image marker.
const JPEG_SOI: [u8; 2] = [0xff, 0xd8];
/// The PNG file signature.
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// A track's cover image: its bytes as stored, never decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Artwork {
    /// The image file's bytes.
    pub bytes: Vec<u8>,
    /// The image format, from the first bytes only.
    pub format: ImageFormat,
    /// Which of the stick's two images this is.
    pub variant: ArtworkVariant,
}

/// An image's format, sniffed from its magic bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImageFormat {
    /// JPEG: starts `FF D8`.
    Jpeg,
    /// PNG: starts with the PNG signature.
    Png,
    /// Anything else.
    Unknown,
}

impl ImageFormat {
    /// The format of an image starting with `bytes`.
    pub fn sniff(bytes: &[u8]) -> Self {
        if bytes.starts_with(&JPEG_SOI) {
            Self::Jpeg
        } else if bytes.starts_with(&PNG_SIGNATURE) {
            Self::Png
        } else {
            Self::Unknown
        }
    }
}

/// Which image of a track's artwork: rekordbox writes a small one, which the artwork row
/// names, and a large one next to it, `_m` before the extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ArtworkVariant {
    /// The `_m` image, 240×240 in rekordbox's exports.
    Large,
    /// The image the artwork row names, 80×80 in rekordbox's exports.
    Standard,
}
