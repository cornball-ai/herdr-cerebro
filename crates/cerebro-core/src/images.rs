// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::io::Cursor;

const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;
const MAX_SOURCE_DIMENSION: u32 = 4096;

/// Decode with limits, crop to a centred square and encode as PNG.
pub fn square_png(bytes: &[u8], size: u32) -> Option<Vec<u8>> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_DIMENSION);
    limits.max_image_height = Some(MAX_SOURCE_DIMENSION);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image =
        reader
            .decode()
            .ok()?
            .resize_to_fill(size, size, image::imageops::FilterType::Triangle);
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

#[test]
fn crop_is_square_and_rejects_non_images() -> Result<(), image::ImageError> {
    assert!(square_png(b"not an image", 32).is_none());
    let mut input = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(40, 20).write_to(&mut input, image::ImageFormat::Png)?;
    let data = square_png(input.get_ref(), 16).unwrap_or_default();
    let output = image::load_from_memory(&data)?;
    assert_eq!((output.width(), output.height()), (16, 16));
    Ok(())
}
