use std::io::Cursor;

use image::error::{LimitError, LimitErrorKind};
use image::{DynamicImage, ImageError, ImageDecoder, ImageFormat, ImageReader, ImageResult, Limits};

const SIDE_LIMIT: u32 = 20_000;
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
