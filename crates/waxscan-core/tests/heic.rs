//! HEIC decoding. The fixtures are 64x48 quadrants: red top-left, green
//! top-right, blue bottom-left, white bottom-right.

use waxscan_core::{Error, Photo};

const QUADRANTS: &[u8] = include_bytes!("fixtures/quadrants.heic");
/// Same pixels, flagged "rotate 90° clockwise to display", the way an
/// iPhone stores a portrait shot.
const PORTRAIT: &[u8] = include_bytes!("fixtures/portrait.heic");

#[cfg(feature = "heic")]
mod enabled {
    use super::*;
    use image::GenericImageView;

    const RED: [u8; 3] = [220, 30, 30];
    const GREEN: [u8; 3] = [30, 200, 30];
    const BLUE: [u8; 3] = [30, 30, 220];
    const WHITE: [u8; 3] = [240, 240, 240];

    /// HEVC is lossy: compare with a tolerance.
    fn assert_colour(photo: &Photo, x: u32, y: u32, expected: [u8; 3]) {
        let pixel = photo.image().get_pixel(x, y).0;
        for channel in 0..3 {
            let delta = (i32::from(pixel[channel]) - i32::from(expected[channel])).abs();
            assert!(
                delta <= 40,
                "pixel ({x}, {y}) is {:?}, expected about {expected:?}",
                &pixel[..3]
            );
        }
    }

    #[test]
    fn decodes_heic() {
        let photo = Photo::from_bytes("quadrants.heic", QUADRANTS).unwrap();
        assert_eq!((photo.image().width(), photo.image().height()), (64, 48));
        assert_colour(&photo, 8, 8, RED);
        assert_colour(&photo, 56, 8, GREEN);
        assert_colour(&photo, 8, 40, BLUE);
        assert_colour(&photo, 56, 40, WHITE);
    }

    #[test]
    fn rotation_stored_in_the_file_is_applied_once() {
        let photo = Photo::from_bytes("portrait.heic", PORTRAIT).unwrap();
        assert_eq!((photo.image().width(), photo.image().height()), (48, 64));
        // The landscape quadrants, turned a quarter clockwise.
        assert_colour(&photo, 8, 8, BLUE);
        assert_colour(&photo, 40, 8, RED);
        assert_colour(&photo, 8, 56, WHITE);
        assert_colour(&photo, 40, 56, GREEN);
    }

    #[test]
    fn opens_heic_from_disk_whatever_the_extension() {
        let path = std::env::temp_dir().join(format!("waxscan-heic-{}.jpg", std::process::id()));
        std::fs::write(&path, QUADRANTS).unwrap();
        let photo = Photo::open(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(photo.unwrap().image().width(), 64);
    }

    #[test]
    fn heic_photo_converts_to_jpeg_for_the_extractor() {
        let photo = Photo::from_bytes("quadrants.heic", QUADRANTS).unwrap();
        let jpeg = photo.to_jpeg(1568, 85).unwrap();
        assert_eq!(&jpeg[..3], &[0xFF, 0xD8, 0xFF]);
    }

    #[test]
    fn corrupt_heic_is_an_error_not_a_panic() {
        let error = Photo::from_bytes("cut.heic", &QUADRANTS[..200]).unwrap_err();
        assert!(matches!(error, Error::Heic(_)), "{error}");
    }
}

#[cfg(not(feature = "heic"))]
#[test]
fn heic_without_the_feature_says_how_to_enable_it() {
    let error = Photo::from_bytes("quadrants.heic", QUADRANTS).unwrap_err();
    assert!(matches!(error, Error::Unsupported(_)), "{error}");
    assert!(error.to_string().contains("--features heic"), "{error}");
    let _ = PORTRAIT;
}
