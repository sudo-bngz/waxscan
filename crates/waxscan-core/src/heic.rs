//! HEIC/HEIF decoding, the default photo format on iPhones.
//!
//! The `image` crate has no HEVC decoder, so this goes through the system
//! libheif and is only compiled with the `heic` feature. Without it, HEIC
//! files are still recognised, to fail with a message that says what to do.

use image::DynamicImage;

use crate::error::Result;

/// Major brands of HEIF containers holding HEVC-coded or generic images.
/// AVIF shares the container but is left out: it is a different codec.
const BRANDS: &[&[u8; 4]] = &[
    b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"hevm", b"hevs", b"mif1", b"msf1",
];

/// Whether the buffer starts with an ISO-BMFF `ftyp` box of a HEIF brand.
pub(crate) fn is_heif(bytes: &[u8]) -> bool {
    bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && BRANDS.iter().any(|brand| &bytes[8..12] == brand.as_slice())
}

#[cfg(feature = "heic")]
pub(crate) fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    use image::RgbImage;
    use libheif_rs::{ColorSpace, HeifContext, LibHeif, RgbChroma};

    use crate::error::Error;

    let heif = |error: libheif_rs::HeifError| Error::Heic(error.to_string());

    let context = HeifContext::read_from_bytes(bytes).map_err(heif)?;
    let handle = context.primary_image_handle().map_err(heif)?;
    // Default decoding options apply the transformations stored in the file
    // (rotation, mirroring, crop), so the result is already upright.
    let decoded = LibHeif::new()
        .decode(&handle, ColorSpace::Rgb(RgbChroma::Rgb), None)
        .map_err(heif)?;
    let plane = decoded
        .planes()
        .interleaved
        .ok_or_else(|| Error::Heic("decoder returned no RGB plane".to_string()))?;

    // Rows are padded to `stride` bytes: copy only the pixels.
    let (width, height) = (plane.width as usize, plane.height as usize);
    let row_bytes = width * 3;
    if plane.stride < row_bytes
        || plane.data.len() < plane.stride * height.saturating_sub(1) + row_bytes
    {
        return Err(Error::Heic(
            "decoder returned a truncated RGB plane".to_string(),
        ));
    }
    let mut pixels = Vec::with_capacity(row_bytes * height);
    for row in plane.data.chunks(plane.stride).take(height) {
        pixels.extend_from_slice(&row[..row_bytes]);
    }

    RgbImage::from_raw(plane.width, plane.height, pixels)
        .map(DynamicImage::ImageRgb8)
        .ok_or_else(|| Error::Heic("decoded dimensions do not match the pixel data".to_string()))
}

#[cfg(not(feature = "heic"))]
pub(crate) fn decode(_bytes: &[u8]) -> Result<DynamicImage> {
    Err(crate::error::Error::Unsupported(
        "this is a HEIC photo, and this build of waxscan cannot read HEIC: \
         install libheif and rebuild with `--features heic`"
            .to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_heif_brands() {
        assert!(is_heif(b"\0\0\0\x18ftypheic\0\0\0\0"));
        assert!(is_heif(b"\0\0\0\x18ftypmif1\0\0\0\0"));
    }

    #[test]
    fn other_formats_are_not_heif() {
        assert!(!is_heif(b"\xFF\xD8\xFF\xE0\0\x10JFIF\0\x01"));
        assert!(!is_heif(b"\0\0\0\x1cftypavif\0\0\0\0"));
        assert!(!is_heif(b"\0\0\0\x18ftypisom\0\0\0\0"));
        assert!(!is_heif(b"ftyp"));
    }
}
