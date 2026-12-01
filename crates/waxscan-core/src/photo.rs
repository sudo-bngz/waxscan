use std::io::Cursor;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageReader};

use crate::error::Result;
use crate::heic;

/// A decoded photo of a label or sleeve, upright (EXIF orientation applied).
#[derive(Debug, Clone)]
pub struct Photo {
    name: String,
    image: DynamicImage,
}

impl Photo {
    /// Load a photo from disk. The format is sniffed from the content, not
    /// from the extension.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        Self::from_bytes(path.display().to_string(), &std::fs::read(path)?)
    }

    /// Decode a photo from an in-memory buffer (upload, camera frame).
    pub fn from_bytes(name: impl Into<String>, bytes: &[u8]) -> Result<Self> {
        let name = name.into();
        if heic::is_heif(bytes) {
            // libheif applies the rotation stored in the file itself.
            return Ok(Self {
                name,
                image: heic::decode(bytes)?,
            });
        }
        let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
        Self::decode(name, reader)
    }

    pub fn from_image(name: impl Into<String>, image: DynamicImage) -> Self {
        Self {
            name: name.into(),
            image,
        }
    }

    fn decode<R: std::io::BufRead + std::io::Seek>(
        name: String,
        reader: ImageReader<R>,
    ) -> Result<Self> {
        let mut decoder = reader.into_decoder()?;
        // Phone cameras store the sensor frame plus a rotation flag; without
        // this, half the photos reach the extractor sideways.
        let orientation = decoder.orientation()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        Ok(Self { name, image })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn image(&self) -> &DynamicImage {
        &self.image
    }

    /// Re-encode as JPEG, downscaled so the longest edge is at most
    /// `max_edge` pixels. Never upscales.
    pub fn to_jpeg(&self, max_edge: u32, quality: u8) -> Result<Vec<u8>> {
        let longest = self.image.width().max(self.image.height());
        let rgb = if longest > max_edge {
            self.image
                .resize(max_edge, max_edge, FilterType::Triangle)
                .to_rgb8()
        } else {
            self.image.to_rgb8()
        };
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, quality).encode_image(&rgb)?;
        Ok(out)
    }

    /// 8-bit luminance buffer with its width and height.
    pub fn to_luma(&self) -> (Vec<u8>, u32, u32) {
        let luma = self.image.to_luma8();
        let (width, height) = luma.dimensions();
        (luma.into_raw(), width, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbImage;

    #[test]
    fn jpeg_is_downscaled_to_max_edge() {
        let photo = Photo::from_image("t", DynamicImage::ImageRgb8(RgbImage::new(400, 200)));
        let jpeg = photo.to_jpeg(100, 80).unwrap();
        let back = Photo::from_bytes("back", &jpeg).unwrap();
        assert_eq!((back.image().width(), back.image().height()), (100, 50));
    }

    #[test]
    fn jpeg_is_not_upscaled() {
        let photo = Photo::from_image("t", DynamicImage::ImageRgb8(RgbImage::new(40, 20)));
        let jpeg = photo.to_jpeg(100, 80).unwrap();
        let back = Photo::from_bytes("back", &jpeg).unwrap();
        assert_eq!((back.image().width(), back.image().height()), (40, 20));
    }
}
