//! Retail barcode decoding (EAN-13, EAN-8, UPC-A, UPC-E).
//!
//! A barcode is the closest thing to an exact Discogs key, so it is tried
//! before any text extraction. Plenty of 12"s have none: a miss is normal.

use std::collections::HashSet;

use rxing::{BarcodeFormat, DecodeHints};

use crate::photo::Photo;

/// Barcodes wider than this are downscaled before decoding: the 1D readers
/// scan rows, so extra resolution only costs time.
const MAX_DECODE_EDGE: u32 = 2000;

/// Decode a retail barcode from the photo, if one is readable.
pub fn decode(photo: &Photo) -> Option<String> {
    let image = photo.image();
    let longest = image.width().max(image.height());
    let (luma, width, height) = if longest > MAX_DECODE_EDGE {
        let small = image.resize(
            MAX_DECODE_EDGE,
            MAX_DECODE_EDGE,
            image::imageops::FilterType::Triangle,
        );
        Photo::from_image(photo.name(), small).to_luma()
    } else {
        photo.to_luma()
    };

    let mut hints = DecodeHints {
        PossibleFormats: Some(HashSet::from([
            BarcodeFormat::EAN_13,
            BarcodeFormat::EAN_8,
            BarcodeFormat::UPC_A,
            BarcodeFormat::UPC_E,
        ])),
        TryHarder: Some(true),
        ..DecodeHints::default()
    };

    rxing::helpers::detect_in_luma_with_hints(luma, width, height, None, &mut hints)
        .ok()
        .map(|result| result.getText().to_string())
        .filter(|text| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()))
}

/// Spellings worth trying on Discogs for one decoded barcode.
///
/// A UPC-A is an EAN-13 with a leading zero, and submitters enter either
/// form, so both are tried.
pub fn variants(barcode: &str) -> Vec<String> {
    let mut out = vec![barcode.to_string()];
    if barcode.len() == 13 {
        if let Some(upc) = barcode.strip_prefix('0') {
            out.push(upc.to_string());
        }
    } else if barcode.len() == 12 {
        out.push(format!("0{barcode}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, GrayImage, Luma};
    use rxing::{MultiFormatWriter, Writer};

    fn render(contents: &str, format: BarcodeFormat) -> Photo {
        let matrix = MultiFormatWriter
            .encode(contents, &format, 400, 120)
            .expect("encode barcode");
        let margin = 40;
        let mut img = GrayImage::from_pixel(
            matrix.getWidth() + 2 * margin,
            matrix.getHeight() + 2 * margin,
            Luma([255]),
        );
        for y in 0..matrix.getHeight() {
            for x in 0..matrix.getWidth() {
                if matrix.get(x, y) {
                    img.put_pixel(x + margin, y + margin, Luma([0]));
                }
            }
        }
        Photo::from_image("barcode", DynamicImage::ImageLuma8(img))
    }

    #[test]
    fn decodes_ean13() {
        let photo = render("5901234123457", BarcodeFormat::EAN_13);
        assert_eq!(decode(&photo).as_deref(), Some("5901234123457"));
    }

    #[test]
    fn blank_image_has_no_barcode() {
        let img = GrayImage::from_pixel(300, 300, Luma([255]));
        let photo = Photo::from_image("blank", DynamicImage::ImageLuma8(img));
        assert_eq!(decode(&photo), None);
    }

    #[test]
    fn variants_cover_upc_and_ean() {
        assert_eq!(
            variants("0602547378781"),
            vec!["0602547378781", "602547378781"]
        );
        assert_eq!(
            variants("602547378781"),
            vec!["602547378781", "0602547378781"]
        );
        assert_eq!(variants("5901234123457"), vec!["5901234123457"]);
    }
}
