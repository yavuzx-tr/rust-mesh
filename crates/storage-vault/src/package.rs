//! Client-side attachment packaging: metadata stripping, BlurHash, Zstd, XChaCha20-Poly1305.

use std::io::Cursor;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use image::{GenericImageView, ImageFormat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::providers::StorageLocation;

const AAD: &[u8] = b"rustmesh-attachment-v1";
/// Zstd level: fast enough for multi-GB files while still useful for text/documents.
const ZSTD_LEVEL: i32 = 3;
/// Name of the opaque blob uploaded to storage hosts (reveals nothing about the content).
pub const BLOB_NAME: &str = "blob.bin";

/// Broad attachment category used by the UI to pick a renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttachmentKind {
    Image,
    Video,
    Audio,
    File,
}

impl AttachmentKind {
    pub fn from_filename(name: &str) -> Self {
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => AttachmentKind::Image,
            "mp4" | "m4v" | "mov" | "webm" | "mkv" => AttachmentKind::Video,
            "mp3" | "ogg" | "opus" | "wav" | "flac" | "m4a" | "aac" => AttachmentKind::Audio,
            _ => AttachmentKind::File,
        }
    }
}

/// Everything a recipient needs to fetch, decrypt and render an attachment.
/// This struct travels **inside** the end-to-end encrypted message, never in plaintext.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentMeta {
    /// Random 128-bit identifier (hex).
    pub id: String,
    /// Exact original filename, restored on "Download Original".
    pub filename: String,
    pub kind: AttachmentKind,
    pub original_size: u64,
    pub encrypted_size: u64,
    /// SHA-256 of the original bytes (after metadata stripping), hex.
    pub sha256: String,
    pub blurhash: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Whether Zstd was applied before encryption.
    pub compressed: bool,
    /// Per-file random XChaCha20-Poly1305 key.
    pub key: [u8; 32],
    /// Where the encrypted blob lives (set after upload).
    pub location: Option<StorageLocation>,
}

impl AttachmentMeta {
    pub fn cipher_name(&self) -> &'static str {
        "XChaCha20-Poly1305 (256-bit key, 192-bit nonce)"
    }
}

/// A packaged attachment: the opaque encrypted blob plus its metadata.
pub struct PreparedAttachment {
    pub blob: Vec<u8>,
    pub meta: AttachmentMeta,
}

/// Errors from packaging or opening attachments.
#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    #[error("compression failed: {0}")]
    Compression(String),
    #[error("decryption failed: wrong key or tampered blob")]
    Decryption,
    #[error("integrity check failed: SHA-256 mismatch")]
    Integrity,
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("OS RNG");
    b
}

/// Strip EXIF/GPS/XMP metadata by decoding and re-encoding the pixels.
/// Returns the cleaned bytes and (width, height). Non-decodable images pass through unchanged.
pub fn strip_image_metadata(filename: &str, data: &[u8]) -> (Vec<u8>, Option<(u32, u32)>) {
    let Ok(format) = image::guess_format(data) else { return (data.to_vec(), None) };
    // GIF re-encoding would drop animation frames; keep the original bytes.
    if format == ImageFormat::Gif {
        let dims = image::load_from_memory(data).ok().map(|i| i.dimensions());
        return (data.to_vec(), dims);
    }
    let Ok(img) = image::load_from_memory_with_format(data, format) else { return (data.to_vec(), None) };
    let dims = img.dimensions();
    let mut out = Cursor::new(Vec::with_capacity(data.len()));
    let encoded = match format {
        ImageFormat::Jpeg => {
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92);
            img.to_rgb8().write_with_encoder(enc).is_ok()
        }
        ImageFormat::Png | ImageFormat::WebP | ImageFormat::Bmp => img.write_to(&mut out, ImageFormat::Png).is_ok(),
        _ => false,
    };
    if encoded {
        let _ = filename;
        (out.into_inner(), Some(dims))
    } else {
        (data.to_vec(), Some(dims))
    }
}

/// Compute a 4×3 component BlurHash for an image.
pub fn compute_blurhash(data: &[u8]) -> Option<String> {
    let img = image::load_from_memory(data).ok()?;
    let small = img.thumbnail(32, 32).to_rgba8();
    blurhash::encode(4, 3, small.width(), small.height(), small.as_raw()).ok()
}

/// Package bytes for upload: strip metadata (images), BlurHash, Zstd, encrypt with a fresh key.
pub fn prepare_attachment(filename: &str, data: &[u8]) -> Result<PreparedAttachment, PackageError> {
    let kind = AttachmentKind::from_filename(filename);
    let (clean, dims, blurhash) = if kind == AttachmentKind::Image {
        let (clean, dims) = strip_image_metadata(filename, data);
        let bh = compute_blurhash(&clean);
        (clean, dims, bh)
    } else {
        (data.to_vec(), None, None)
    };
    let sha256 = hex::encode(Sha256::digest(&clean));
    let compressed = zstd::bulk::compress(&clean, ZSTD_LEVEL).map_err(|e| PackageError::Compression(e.to_string()))?;
    let (payload, is_compressed) = if compressed.len() < clean.len() { (compressed, true) } else { (clean.clone(), false) };
    let key = Zeroizing::new(random_bytes::<32>());
    let nonce = random_bytes::<24>();
    let cipher = XChaCha20Poly1305::new(key.as_ref().into());
    let ct = cipher.encrypt(XNonce::from_slice(&nonce), Payload { msg: &payload, aad: AAD }).map_err(|_| PackageError::Decryption)?;
    let mut blob = Vec::with_capacity(24 + ct.len());
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&ct);
    let meta = AttachmentMeta {
        id: hex::encode(random_bytes::<16>()),
        filename: filename.to_string(),
        kind,
        original_size: clean.len() as u64,
        encrypted_size: blob.len() as u64,
        sha256,
        blurhash,
        width: dims.map(|d| d.0),
        height: dims.map(|d| d.1),
        compressed: is_compressed,
        key: *key,
        location: None,
    };
    Ok(PreparedAttachment { blob, meta })
}

/// Decrypt, decompress and integrity-check a downloaded blob.
pub fn open_attachment(meta: &AttachmentMeta, blob: &[u8]) -> Result<Vec<u8>, PackageError> {
    if blob.len() < 24 + 16 {
        return Err(PackageError::Decryption);
    }
    let (nonce, ct) = blob.split_at(24);
    let cipher = XChaCha20Poly1305::new((&meta.key).into());
    let plain =
        Zeroizing::new(cipher.decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: AAD }).map_err(|_| PackageError::Decryption)?);
    let data = if meta.compressed {
        let cap = usize::try_from(meta.original_size).unwrap_or(usize::MAX);
        zstd::bulk::decompress(&plain, cap).map_err(|e| PackageError::Compression(e.to_string()))?
    } else {
        plain.to_vec()
    };
    if hex::encode(Sha256::digest(&data)) != meta.sha256 {
        return Err(PackageError::Integrity);
    }
    Ok(data)
}

/// SHA-256 of an encrypted blob, shown in the "View Source / Storage Origin" panel.
pub fn blob_checksum(blob: &[u8]) -> String {
    hex::encode(Sha256::digest(blob))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_preserves_filename_and_bytes() {
        let data = b"RustMesh attachment payload ".repeat(500);
        let prepared = prepare_attachment("report final.txt", &data).unwrap();
        assert!(prepared.meta.compressed);
        assert_eq!(prepared.meta.filename, "report final.txt");
        assert_ne!(prepared.blob, data);
        assert_eq!(open_attachment(&prepared.meta, &prepared.blob).unwrap(), data);
    }

    #[test]
    fn tampering_and_wrong_key_fail() {
        let prepared = prepare_attachment("a.bin", &[7u8; 4096]).unwrap();
        let mut blob = prepared.blob.clone();
        blob[30] ^= 0xff;
        assert!(matches!(open_attachment(&prepared.meta, &blob), Err(PackageError::Decryption)));
        let mut meta = prepared.meta.clone();
        meta.key[0] ^= 1;
        assert!(open_attachment(&meta, &prepared.blob).is_err());
    }

    #[test]
    fn image_gets_blurhash_and_dimensions() {
        let img = image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([x as u8 * 4, y as u8 * 5, 90]));
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, ImageFormat::Png).unwrap();
        let prepared = prepare_attachment("photo.png", png.get_ref()).unwrap();
        assert_eq!(prepared.meta.kind, AttachmentKind::Image);
        assert_eq!((prepared.meta.width, prepared.meta.height), (Some(64), Some(48)));
        assert!(prepared.meta.blurhash.is_some());
        let back = open_attachment(&prepared.meta, &prepared.blob).unwrap();
        assert!(image::load_from_memory(&back).is_ok());
    }

    #[test]
    fn kinds() {
        assert_eq!(AttachmentKind::from_filename("clip.MP4"), AttachmentKind::Video);
        assert_eq!(AttachmentKind::from_filename("song.flac"), AttachmentKind::Audio);
        assert_eq!(AttachmentKind::from_filename("x.tar.gz"), AttachmentKind::File);
    }
}
