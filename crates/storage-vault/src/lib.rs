//! # storage-vault
//!
//! Zero-knowledge file pipeline for RustMesh. Files are stripped of metadata,
//! compressed with Zstd, encrypted in RAM with a fresh XChaCha20-Poly1305 key and
//! uploaded as an opaque `blob.bin` to account-free hosts chosen by size.
#![forbid(unsafe_code)]

pub mod package;
pub mod providers;

pub use package::{AttachmentKind, AttachmentMeta, PackageError, PreparedAttachment, blob_checksum, open_attachment, prepare_attachment};
pub use providers::{
    BlobHost, HttpBlobHost, LocalDirHost, Provider, Retention, SharedBlobHost, StorageError, StorageLocation, USER_AGENT,
    ensure_tls_provider, route_for_size,
};

/// Package and upload an attachment through any [`BlobHost`], returning complete metadata.
pub async fn upload_attachment(
    host: &dyn BlobHost,
    filename: &str,
    data: &[u8],
) -> Result<AttachmentMeta, Box<dyn std::error::Error + Send + Sync>> {
    let prepared = prepare_attachment(filename, data)?;
    let mut meta = prepared.meta;
    let location = host.put(prepared.blob, Retention::Permanent).await?;
    meta.location = Some(location);
    Ok(meta)
}

/// Download and decrypt an attachment through any [`BlobHost`].
pub async fn download_attachment(host: &dyn BlobHost, meta: &AttachmentMeta) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let loc = meta.location.as_ref().ok_or("attachment has no storage location")?;
    let blob = host.get(&loc.url, meta.encrypted_size + 1024).await?;
    Ok(open_attachment(meta, &blob)?)
}
