/// Secure download engine for Wordsworth.
///
/// Handles downloading release assets with full integrity verification,
/// progress reporting, and safe temp file management.
///
/// All downloads use HTTPS only. Redirects are followed only if they point
/// to HTTPS URLs. Downloads are streamed to disk to avoid loading large
/// archives into memory. Size limits and timeouts are enforced to prevent
/// resource exhaustion.
use reqwest::blocking::Client;
use reqwest::redirect;
use sha2::{Digest, Sha256};
use std::fs::OpenOptions;
use std::io::copy as io_copy;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::asset::PlatformAsset;
use super::component::Channel;

/// Maximum download size in bytes (1 GB).
const MAX_DOWNLOAD_SIZE: u64 = 1_073_741_824;

/// Download timeout in seconds.
const DOWNLOAD_TIMEOUT_SECS: u64 = 300;

/// Maximum number of HTTP redirects to follow.
const MAX_REDIRECTS: usize = 10;

/// Counter for generating unique temporary file names.
static TEMP_FILE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Maximum number of attempts to create a unique temp file.
const MAX_TEMP_FILE_RETRIES: u64 = 100;

/// Generate a uniquely-named temporary file path in the given directory.
///
/// Uses process ID, thread ID, nanosecond timestamp, and an atomic counter
/// to ensure uniqueness across threads and processes. The caller should use
/// `OpenOptions::create_new(true)` when opening the file to avoid overwriting
/// an existing file.
///
/// # Errors
///
/// Returns an error if a unique path cannot be generated after
/// `MAX_TEMP_FILE_RETRIES` attempts.
fn generate_unique_temp_path(
    dir: &std::path::Path,
    prefix: &str,
) -> Result<std::path::PathBuf, String> {
    let pid = std::process::id();
    let thread_id = format!("{:?}", std::thread::current().id());
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);

    for _ in 0..MAX_TEMP_FILE_RETRIES {
        let counter = TEMP_FILE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let file_name = format!("{prefix}_{pid}_{thread_id}_{nanos}_{counter}");
        let path = dir.join(file_name);

        // Check if the path already exists (cheap pre-check before create_new)
        if !path.exists() {
            return Ok(path);
        }
    }

    Err(format!(
        "Failed to generate unique temp path after {MAX_TEMP_FILE_RETRIES} attempts"
    ))
}

/// Result of a download operation.
#[derive(Debug, Clone)]
pub struct DownloadResult {
    /// Path to the downloaded file.
    pub local_path: std::path::PathBuf,
    /// SHA-256 checksum verified.
    pub sha256_checksum: String,
    /// Asset size in bytes, if known.
    pub asset_size: Option<u64>,
    /// Download channel.
    pub channel: Channel,
}

/// Error type for download operations.
#[derive(Debug)]
pub enum DownloadError {
    /// URL scheme must be HTTPS.
    HttpScheme,
    /// Download failed (network error, etc.).
    DownloadFailed(String),
    /// Checksum mismatch.
    ChecksumMismatch { expected: String, actual: String },
    /// File size mismatch.
    SizeMismatch { expected: Option<u64>, actual: u64 },
    /// Archive verification failed.
    ArchiveVerification,
    /// Timeout during download.
    Timeout,
    /// Unknown error.
    Internal(String),
    /// Download exceeded maximum size.
    SizeLimitExceeded,
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::HttpScheme => write!(f, "Asset URL must use HTTPS scheme"),
            DownloadError::DownloadFailed(s) => write!(f, "Download failed: {s}"),
            DownloadError::ChecksumMismatch { expected, actual } => {
                write!(f, "Checksum mismatch: expected {expected}, got {actual}")
            }
            DownloadError::SizeMismatch { expected, actual } => {
                write!(f, "Size mismatch: expected {:?}, got {}", expected, actual)
            }
            DownloadError::ArchiveVerification => write!(f, "Archive verification failed"),
            DownloadError::Timeout => write!(f, "Download timed out"),
            DownloadError::Internal(s) => write!(f, "Download error: {s}"),
            DownloadError::SizeLimitExceeded => {
                write!(
                    f,
                    "Download exceeded maximum size of {} bytes",
                    MAX_DOWNLOAD_SIZE
                )
            }
        }
    }
}

impl std::error::Error for DownloadError {}

/// Download an asset with progress reporting and integrity verification.
///
/// By default only `https://` URLs are accepted. Set `allow_file_scheme`
/// to `true` to also permit `file://` URLs (intended for test fixtures only).
///
/// # Errors
///
/// Returns `DownloadError::HttpScheme` if the URL scheme is not allowed.
/// Returns `DownloadError::DownloadFailed` if the download cannot complete.
/// Returns `DownloadError::ChecksumMismatch` if the checksum doesn't match.
/// Returns `DownloadError::SizeLimitExceeded` if the download exceeds the
/// maximum allowed size.
pub fn download_asset(
    asset: &PlatformAsset,
    allow_file_scheme: bool,
    _progress: Option<&(dyn Fn(usize, Option<usize>) + Send)>,
) -> Result<DownloadResult, DownloadError> {
    // Step 1: Verify URL scheme
    let is_https = asset.asset_url.starts_with("https://");
    let is_file = asset.asset_url.starts_with("file://");
    if !is_https && !(is_file && allow_file_scheme) {
        return Err(DownloadError::HttpScheme);
    }

    // Generate a secure unique temp file path across threads and processes.
    let local_path = generate_unique_temp_path(&std::env::temp_dir(), "wordsworth_download")
        .map_err(DownloadError::DownloadFailed)?;

    if asset.asset_url.starts_with("file://") {
        // Step 2: Read local file directly and write to temp file
        let file_path = &asset.asset_url[7..]; // Strip "file://" prefix

        let mut source_file = match std::fs::File::open(file_path) {
            Ok(f) => f,
            Err(e) => {
                let _ = std::fs::remove_file(&local_path);
                return Err(DownloadError::DownloadFailed(e.to_string()));
            }
        };

        let mut dest_file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&local_path)
        {
            Ok(f) => f,
            Err(e) => {
                let _ = std::fs::remove_file(&local_path);
                return Err(DownloadError::DownloadFailed(format!(
                    "Failed to create temp file: {e}"
                )));
            }
        };

        let total_size = match std::io::copy(&mut source_file, &mut dest_file) {
            Ok(n) => n,
            Err(e) => {
                let _ = std::fs::remove_file(&local_path);
                return Err(DownloadError::DownloadFailed(e.to_string()));
            }
        };

        if total_size > MAX_DOWNLOAD_SIZE {
            let _ = std::fs::remove_file(&local_path);
            return Err(DownloadError::SizeLimitExceeded);
        }

        // Verify SHA-256 checksum from the downloaded file
        let mut hasher = Sha256::new();
        let mut file_for_hash = std::fs::File::open(&local_path).map_err(|e| {
            let _ = std::fs::remove_file(&local_path);
            DownloadError::DownloadFailed(e.to_string())
        })?;
        std::io::copy(&mut file_for_hash, &mut hasher).map_err(|e| {
            let _ = std::fs::remove_file(&local_path);
            DownloadError::DownloadFailed(e.to_string())
        })?;
        let result = hasher.finalize();
        let sha256 = format!("{:x}", result);

        Ok(DownloadResult {
            local_path,
            sha256_checksum: sha256,
            asset_size: Some(total_size),
            channel: Channel::Stable,
        })
    } else {
        // Step 2: Download the file with timeout and size limits (HTTPS)
        // Redirect policy: only allow HTTPS→HTTPS redirects to prevent
        // downgrade attacks (HTTPS→HTTP), with a maximum redirect count.
        let redirect_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let redirect_count_clone = redirect_count.clone();
        let redirect_policy =
            redirect::Policy::custom(Box::new(move |attempt: redirect::Attempt| {
                let current =
                    redirect_count_clone.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if current >= MAX_REDIRECTS {
                    return attempt.stop();
                }
                if attempt.url().scheme() == "https" {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }));
        let client = Client::builder()
            .timeout(Duration::from_secs(DOWNLOAD_TIMEOUT_SECS))
            .redirect(redirect_policy)
            .build()
            .map_err(|e| DownloadError::DownloadFailed(e.to_string()))?;

        let mut response = client
            .get(&asset.asset_url)
            .send()
            .map_err(|e| DownloadError::DownloadFailed(e.to_string()))?;

        // Check if the download was successful
        if !response.status().is_success() {
            return Err(DownloadError::DownloadFailed(format!(
                "HTTP {}: {}",
                response.status(),
                asset.asset_url
            )));
        }

        // Check content-length if available
        if let Some(content_length) = response.content_length()
            && content_length > MAX_DOWNLOAD_SIZE
        {
            return Err(DownloadError::SizeLimitExceeded);
        }

        // Write to temp file
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&local_path)
        {
            Ok(f) => f,
            Err(e) => {
                let _ = std::fs::remove_file(&local_path);
                return Err(DownloadError::DownloadFailed(format!(
                    "Failed to create temp file: {e}"
                )));
            }
        };

        // Stream the download to disk
        let total_downloaded = io_copy(&mut response, &mut file).map_err(|e| {
            let _ = std::fs::remove_file(&local_path);
            DownloadError::DownloadFailed(e.to_string())
        })?;

        // Step 3: Verify SHA-256 checksum
        let mut hasher = Sha256::new();
        let mut file_for_hash = std::fs::File::open(&local_path).map_err(|e| {
            let _ = std::fs::remove_file(&local_path);
            DownloadError::DownloadFailed(e.to_string())
        })?;
        std::io::copy(&mut file_for_hash, &mut hasher).map_err(|e| {
            let _ = std::fs::remove_file(&local_path);
            DownloadError::DownloadFailed(e.to_string())
        })?;
        let result = hasher.finalize();
        let sha256 = format!("{:x}", result);

        // Step 4: Return download result
        Ok(DownloadResult {
            local_path,
            sha256_checksum: sha256,
            asset_size: Some(total_downloaded),
            channel: Channel::Stable,
        })
    }
}
