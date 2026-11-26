//! Public avatar and guild icon processing: center-crop, Lanczos3 resize to 128×128, WebP.
//!
//! Avatars are intentionally **public and unencrypted** so any peer can render them
//! without a key exchange.

use std::io::Cursor;

use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ExtendedColorType, GenericImageView};

/// Edge length of processed avatars and guild icons.
pub const AVATAR_SIZE: u32 = 128;

/// Errors produced while processing an avatar.
#[derive(Debug, thiserror::Error)]
pub enum AvatarError {
    #[error("unsupported or corrupt image: {0}")]
    Decode(String),
    #[error("image encoding failed: {0}")]
    Encode(String),
    #[error("image is too large to process ({0} bytes, max 20 MiB)")]
    TooLarge(usize),
}

/// Center-crop to a square, resize with Lanczos3 to 128×128 and encode as WebP.
/// Decoding and re-encoding also strips all EXIF/GPS metadata.
pub fn process_avatar(input: &[u8]) -> Result<Vec<u8>, AvatarError> {
    if input.len() > 20 * 1024 * 1024 {
        return Err(AvatarError::TooLarge(input.len()));
    }
    let img = image::load_from_memory(input).map_err(|e| AvatarError::Decode(e.to_string()))?;
    let square = center_square(&img);
    let resized = square.resize_exact(AVATAR_SIZE, AVATAR_SIZE, FilterType::Lanczos3).to_rgba8();
    let mut out = Cursor::new(Vec::with_capacity(16 * 1024));
    WebPEncoder::new_lossless(&mut out)
        .encode(resized.as_raw(), AVATAR_SIZE, AVATAR_SIZE, ExtendedColorType::Rgba8)
        .map_err(|e| AvatarError::Encode(e.to_string()))?;
    Ok(out.into_inner())
}

/// Banner size (5:2).
pub const BANNER_W: u32 = 960;
pub const BANNER_H: u32 = 384;

/// Center-crop to 5:2, resize to 960×384 and encode as WebP (metadata stripped).
pub fn process_banner(input: &[u8]) -> Result<Vec<u8>, AvatarError> {
    if input.len() > 20 * 1024 * 1024 {
        return Err(AvatarError::TooLarge(input.len()));
    }
    let img = image::load_from_memory(input).map_err(|e| AvatarError::Decode(e.to_string()))?;
    let resized = img.resize_to_fill(BANNER_W, BANNER_H, FilterType::Lanczos3).to_rgba8();
    let mut out = Cursor::new(Vec::with_capacity(64 * 1024));
    WebPEncoder::new_lossless(&mut out)
        .encode(resized.as_raw(), BANNER_W, BANNER_H, ExtendedColorType::Rgba8)
        .map_err(|e| AvatarError::Encode(e.to_string()))?;
    Ok(out.into_inner())
}

fn center_square(img: &DynamicImage) -> DynamicImage {
    let (w, h) = img.dimensions();
    let side = w.min(h);
    img.crop_imm((w - side) / 2, (h - side) / 2, side, side)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn produces_128_webp() {
        let src: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_fn(300, 200, |x, y| Rgba([(x % 255) as u8, (y % 255) as u8, 128, 255]));
        let mut png = Cursor::new(Vec::new());
        src.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let webp = process_avatar(png.get_ref()).unwrap();
        assert_eq!(&webp[0..4], b"RIFF");
        assert_eq!(&webp[8..12], b"WEBP");
        let decoded = image::load_from_memory(&webp).unwrap();
        assert_eq!(decoded.dimensions(), (128, 128));
    }

    #[test]
    fn rejects_garbage() {
        assert!(process_avatar(b"not an image").is_err());
    }
}
