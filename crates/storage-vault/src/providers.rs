//! Account-free, captcha-free anonymous storage providers and the size-based router.
//!
//! | Encrypted size   | Route                                   |
//! |------------------|-----------------------------------------|
//! | `< 200 MB`       | Catbox.moe → 0x0.st → x0.at             |
//! | `200 – 512 MB`   | 0x0.st → x0.at → Litterbox (72 h)       |
//! | `512 MB – 1 GB`  | Litterbox (72 h)                        |
//! | `1 – 50 GB`      | Bashupload                              |
//!
//! Hosts only ever receive opaque `blob.bin` ciphertext.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

/// HTTP User-Agent sent to every storage host.
pub const USER_AGENT: &str = "RustMesh/1.0";

const MB: u64 = 1024 * 1024;
const GB: u64 = 1024 * MB;

/// A storage host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider {
    Catbox,
    ZeroXZero,
    X0At,
    Litterbox,
    Bashupload,
    /// Local directory host (self-check sandbox, tests, headless daemon mirror).
    LocalDir,
}

impl Provider {
    pub fn display_name(self) -> &'static str {
        match self {
            Provider::Catbox => "Catbox.moe",
            Provider::ZeroXZero => "0x0.st",
            Provider::X0At => "x0.at",
            Provider::Litterbox => "Litterbox (72h)",
            Provider::Bashupload => "Bashupload",
            Provider::LocalDir => "Local",
        }
    }

    /// Whether uploads on this host expire on their own.
    pub fn is_expiring(self) -> bool {
        matches!(self, Provider::Litterbox | Provider::Bashupload | Provider::ZeroXZero | Provider::X0At)
    }

    /// Infer the provider from a URL.
    pub fn from_url(url: &str) -> Option<Self> {
        let host = url::Url::parse(url).ok()?.host_str()?.to_ascii_lowercase();
        Some(match host.as_str() {
            "files.catbox.moe" | "catbox.moe" => Provider::Catbox,
            "litter.catbox.moe" | "litterbox.catbox.moe" => Provider::Litterbox,
            "0x0.st" => Provider::ZeroXZero,
            "x0.at" => Provider::X0At,
            "bashupload.com" => Provider::Bashupload,
            _ => return None,
        })
    }
}

/// Where an encrypted blob was stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageLocation {
    pub provider: Provider,
    pub url: String,
}

/// Errors from uploads and downloads.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("file is too large ({0} bytes); maximum is 50 GB")]
    TooLarge(u64),
    #[error("{provider:?} upload failed: {reason}")]
    Upload { provider: Provider, reason: String },
    #[error("all storage providers failed: {0}")]
    AllFailed(String),
    #[error("download failed: {0}")]
    Download(String),
    #[error("download exceeded the expected size limit")]
    DownloadTooLarge,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Ordered list of providers to try for a blob of `size` bytes.
pub fn route_for_size(size: u64) -> Result<Vec<Provider>, StorageError> {
    Ok(match size {
        s if s < 200 * MB => vec![Provider::Catbox, Provider::ZeroXZero, Provider::X0At],
        s if s < 512 * MB => vec![Provider::ZeroXZero, Provider::X0At, Provider::Litterbox],
        s if s < GB => vec![Provider::Litterbox],
        s if s <= 50 * GB => vec![Provider::Bashupload],
        s => return Err(StorageError::TooLarge(s)),
    })
}

/// Retention preference for small uploads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retention {
    /// Prefer permanent hosts (Catbox).
    Permanent,
    /// Prefer the 72-hour Litterbox (dead-drops, expiring invites).
    Ephemeral72h,
}

/// Anything that can store and retrieve opaque blobs.
pub trait BlobHost: Send + Sync {
    fn put<'a>(&'a self, blob: Vec<u8>, retention: Retention) -> BoxFuture<'a, Result<StorageLocation, StorageError>>;
    fn get<'a>(&'a self, url: &'a str, max_len: u64) -> BoxFuture<'a, Result<Vec<u8>, StorageError>>;
}

/// Shared handle to a blob host.
pub type SharedBlobHost = Arc<dyn BlobHost>;

/// Install the `ring` rustls crypto provider once per process.
pub fn ensure_tls_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// The real HTTP router backed by public anonymous hosts.
#[derive(Clone)]
pub struct HttpBlobHost {
    client: reqwest::Client,
}

impl HttpBlobHost {
    pub fn new() -> Result<Self, StorageError> {
        ensure_tls_provider();
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| StorageError::Download(e.to_string()))?;
        Ok(Self { client })
    }

    fn part(blob: Vec<u8>) -> reqwest::multipart::Part {
        reqwest::multipart::Part::bytes(blob)
            .file_name(crate::package::BLOB_NAME)
            .mime_str("application/octet-stream")
            .expect("static mime")
    }

    async fn text_response(provider: Provider, resp: reqwest::Response) -> Result<String, StorageError> {
        let status = resp.status();
        let body = resp.text().await.map_err(|e| StorageError::Upload { provider, reason: e.to_string() })?;
        if !status.is_success() {
            return Err(StorageError::Upload { provider, reason: format!("HTTP {status}: {}", body.trim()) });
        }
        Ok(body)
    }

    /// Upload to one specific provider.
    pub async fn upload_to(&self, provider: Provider, blob: Vec<u8>) -> Result<StorageLocation, StorageError> {
        let err = |reason: String| StorageError::Upload { provider, reason };
        let url = match provider {
            Provider::Catbox => {
                let form = reqwest::multipart::Form::new().text("reqtype", "fileupload").part("fileToUpload", Self::part(blob));
                let resp =
                    self.client.post("https://catbox.moe/user/api.php").multipart(form).send().await.map_err(|e| err(e.to_string()))?;
                Self::text_response(provider, resp).await?
            }
            Provider::Litterbox => {
                let form = reqwest::multipart::Form::new()
                    .text("reqtype", "fileupload")
                    .text("time", "72h")
                    .part("fileToUpload", Self::part(blob));
                let resp = self
                    .client
                    .post("https://litterbox.catbox.moe/resources/internals/api.php")
                    .multipart(form)
                    .send()
                    .await
                    .map_err(|e| err(e.to_string()))?;
                Self::text_response(provider, resp).await?
            }
            Provider::ZeroXZero => {
                let form = reqwest::multipart::Form::new().part("file", Self::part(blob));
                let resp = self.client.post("https://0x0.st").multipart(form).send().await.map_err(|e| err(e.to_string()))?;
                Self::text_response(provider, resp).await?
            }
            Provider::X0At => {
                let form = reqwest::multipart::Form::new().part("file", Self::part(blob));
                let resp = self.client.post("https://x0.at/").multipart(form).send().await.map_err(|e| err(e.to_string()))?;
                Self::text_response(provider, resp).await?
            }
            Provider::Bashupload => {
                let resp = self.client.put("https://bashupload.com/blob.bin").body(blob).send().await.map_err(|e| err(e.to_string()))?;
                let body = Self::text_response(provider, resp).await?;
                extract_first_url(&body).ok_or_else(|| err(format!("no URL in response: {}", body.trim())))?
            }
            Provider::LocalDir => return Err(err("LocalDir is not an HTTP provider".into())),
        };
        let url = url.trim().to_string();
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return Err(err(format!("unexpected response: {url}")));
        }
        Ok(StorageLocation { provider, url })
    }

    /// Upload using the size router, falling back through providers in order.
    pub async fn upload(&self, blob: Vec<u8>, retention: Retention) -> Result<StorageLocation, StorageError> {
        let mut route = route_for_size(blob.len() as u64)?;
        if retention == Retention::Ephemeral72h && blob.len() < GB as usize {
            route.retain(|p| *p != Provider::Litterbox);
            route.insert(0, Provider::Litterbox);
        }
        let mut errors = Vec::new();
        for provider in route {
            match self.upload_to(provider, blob.clone()).await {
                Ok(loc) => return Ok(loc),
                Err(e) => {
                    tracing::warn!(?provider, error = %e, "storage provider failed, trying next");
                    errors.push(e.to_string());
                }
            }
        }
        Err(StorageError::AllFailed(errors.join("; ")))
    }

    /// Download a blob, refusing anything larger than `max_len`.
    pub async fn download(&self, url: &str, max_len: u64) -> Result<Vec<u8>, StorageError> {
        use futures::StreamExt;
        let resp = self.client.get(url).send().await.map_err(|e| StorageError::Download(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(StorageError::Download(format!("HTTP {}", resp.status())));
        }
        if resp.content_length().is_some_and(|l| l > max_len) {
            return Err(StorageError::DownloadTooLarge);
        }
        let mut out = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| StorageError::Download(e.to_string()))?;
            if out.len() as u64 + chunk.len() as u64 > max_len {
                return Err(StorageError::DownloadTooLarge);
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
}

impl BlobHost for HttpBlobHost {
    fn put<'a>(&'a self, blob: Vec<u8>, retention: Retention) -> BoxFuture<'a, Result<StorageLocation, StorageError>> {
        Box::pin(self.upload(blob, retention))
    }
    fn get<'a>(&'a self, url: &'a str, max_len: u64) -> BoxFuture<'a, Result<Vec<u8>, StorageError>> {
        Box::pin(self.download(url, max_len))
    }
}

fn extract_first_url(body: &str) -> Option<String> {
    body.split_whitespace()
        .find(|w| w.starts_with("https://") || w.starts_with("http://"))
        .map(|w| w.trim_end_matches(['"', '\'', ')', ',']).to_string())
}

/// A blob host backed by a local directory, addressed with `rustmesh-local://<name>` URLs.
/// Used by `--self-check`, tests and the headless daemon's mirror.
#[derive(Clone, Debug)]
pub struct LocalDirHost {
    dir: PathBuf,
}

impl LocalDirHost {
    pub fn new(dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }
}

impl BlobHost for LocalDirHost {
    fn put<'a>(&'a self, blob: Vec<u8>, _retention: Retention) -> BoxFuture<'a, Result<StorageLocation, StorageError>> {
        Box::pin(async move {
            let mut id = [0u8; 16];
            getrandom::fill(&mut id).expect("OS RNG");
            let name = format!("{}.bin", hex::encode(id));
            tokio::fs::write(self.dir.join(&name), blob).await?;
            Ok(StorageLocation { provider: Provider::LocalDir, url: format!("rustmesh-local://{name}") })
        })
    }

    fn get<'a>(&'a self, url: &'a str, max_len: u64) -> BoxFuture<'a, Result<Vec<u8>, StorageError>> {
        Box::pin(async move {
            let name = url
                .strip_prefix("rustmesh-local://")
                .filter(|n| !n.contains('/') && !n.contains('\\') && !n.contains(".."))
                .ok_or_else(|| StorageError::Download(format!("not a local URL: {url}")))?;
            let data = tokio::fs::read(self.dir.join(name)).await?;
            if data.len() as u64 > max_len {
                return Err(StorageError::DownloadTooLarge);
            }
            Ok(data)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing_table_matches_spec() {
        assert_eq!(route_for_size(10).unwrap()[0], Provider::Catbox);
        assert_eq!(route_for_size(300 * MB).unwrap()[0], Provider::ZeroXZero);
        assert_eq!(route_for_size(300 * MB).unwrap()[2], Provider::Litterbox);
        assert_eq!(route_for_size(700 * MB).unwrap(), vec![Provider::Litterbox]);
        assert_eq!(route_for_size(5 * GB).unwrap(), vec![Provider::Bashupload]);
        assert!(route_for_size(51 * GB).is_err());
    }

    #[test]
    fn provider_from_url() {
        assert_eq!(Provider::from_url("https://files.catbox.moe/abc.bin"), Some(Provider::Catbox));
        assert_eq!(Provider::from_url("https://litter.catbox.moe/abc.bin"), Some(Provider::Litterbox));
        assert_eq!(Provider::from_url("https://0x0.st/Hx.bin"), Some(Provider::ZeroXZero));
        assert_eq!(Provider::from_url("https://example.com/x"), None);
    }

    #[test]
    fn bashupload_url_extraction() {
        let body = "\n\nUploaded 1 file, 10 bytes\n\nwget https://bashupload.com/AbCd/blob.bin\n";
        assert_eq!(extract_first_url(body).unwrap(), "https://bashupload.com/AbCd/blob.bin");
    }

    #[tokio::test]
    async fn local_host_roundtrip_and_path_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let host = LocalDirHost::new(dir.path()).unwrap();
        let loc = host.put(b"opaque".to_vec(), Retention::Permanent).await.unwrap();
        assert_eq!(host.get(&loc.url, 1024).await.unwrap(), b"opaque");
        assert!(host.get("rustmesh-local://../etc/passwd", 1024).await.is_err());
        assert!(matches!(host.get(&loc.url, 2).await, Err(StorageError::DownloadTooLarge)));
    }
}
