use std::io::Cursor;

use image::error::{LimitError, LimitErrorKind};
use image::{DynamicImage, ImageError, ImageDecoder, ImageFormat, ImageReader, ImageResult, Limits};

const SIDE_LIMIT: u32 = 20_000;
const SMALLEST_PREVIEW: u32 = 32 * 32;
const SAME_COLOR: u8 = 12;
const MEMORY_LIMIT: u64 = 1024 * 1024 * 1024;

pub fn picture_mime(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::WebP => Some("image/webp"),
        _ => None,
    }
}

pub fn shrink_picture(bytes: &[u8], side: u32) -> Result<Vec<u8>, String> {
    shrink(bytes, side).map_err(|error| error.to_string())
}

pub fn is_blank_preview(bytes: &[u8]) -> bool {
    let Some(picture) = image::load_from_memory(bytes).ok().map(|picture| picture.into_rgba8()) else {
        return false;
    };
    let pixels = picture.width() * picture.height();
    let background = picture.get_pixel(0, 0);
    let drawn = || picture.pixels().filter(|pixel| pixel.0.iter().zip(background.0).any(|(a, b)| a.abs_diff(b) > SAME_COLOR));
    let count = drawn().count();
    let broken = drawn().filter(|pixel| pixel.0[0] > 200 && pixel.0[1] < 60 && pixel.0[2] > 200).count();
    pixels >= SMALLEST_PREVIEW && (count < pixels as usize / 200 || broken * 5 > count * 4)
}

fn shrink(bytes: &[u8], side: u32) -> ImageResult<Vec<u8>> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(SIDE_LIMIT);
    limits.max_image_height = Some(SIDE_LIMIT);
    limits.max_alloc = Some(MEMORY_LIMIT);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    if decoder.total_bytes() > MEMORY_LIMIT {
        return Err(ImageError::Limits(LimitError::from_kind(LimitErrorKind::InsufficientMemory)));
    }
    let orientation = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    if picture.width() > side || picture.height() > side {
        picture = picture.thumbnail(side, side);
    }
    picture.apply_orientation(orientation);
    let picture = match picture.color().has_alpha() {
        true => DynamicImage::from(picture.into_rgba8()),
        false => DynamicImage::from(picture.into_rgb8()),
    };
    let mut small = Cursor::new(Vec::new());
    picture.write_to(&mut small, ImageFormat::Png)?;
    Ok(small.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_with_nothing_worth_seeing_is_blank() {
        let preview = |drawn: u32, color: [u8; 3]| {
            let paint = |x: u32, y: u32| if y * 128 + x >= 128 * 128 - drawn { image::Rgb(color) } else { image::Rgb([82, 82, 82]) };
            let mut bytes = Cursor::new(Vec::new());
            image::RgbImage::from_fn(128, 128, paint).write_to(&mut bytes, ImageFormat::Png).unwrap();
            bytes.into_inner()
        };
        let skin = [200, 180, 190];
        assert!(is_blank_preview(&preview(0, skin)) && is_blank_preview(&preview(20, skin)));
        assert!(!is_blank_preview(&preview(400, skin)));
        assert!(is_blank_preview(&preview(4000, [255, 0, 255])), "Unity paints what has no shader in magenta");
        assert!(!is_blank_preview(b"not a picture"));
    }

    #[test]
    fn a_large_picture_shrinks_to_fit_and_a_small_one_keeps_its_size() {
        let picture = |width, height| {
            let mut bytes = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(width, height).write_to(&mut bytes, ImageFormat::Jpeg).unwrap();
            bytes.into_inner()
        };
        let size = |bytes: Vec<u8>| {
            let small = image::load_from_memory_with_format(&shrink_picture(&bytes, 480).unwrap(), ImageFormat::Png).unwrap();
            (small.width(), small.height())
        };

        assert_eq!(size(picture(1920, 960)), (480, 240));
        assert_eq!(size(picture(64, 100)), (64, 100));
        assert!(shrink_picture(b"not a picture", 480).is_err());
    }
}
