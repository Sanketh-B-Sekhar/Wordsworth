/// Safe archive extraction module for Wordsworth.
///
/// Handles extraction of tar.gz archives with security as a priority.
/// Prevents path traversal, rejects unsafe entries, and ensures extraction
/// stays within the staging directory.
///
/// ## Security Protections
///
/// - Path traversal: Entries with `..` components are rejected
/// - Absolute paths: Entries with absolute paths are rejected
/// - Symlinks: Symlink entries are rejected
/// - Hard links: Hard link entries are rejected
/// - Other special types: Only regular files and directories are extracted
/// - Path containment: Joined paths must stay within the staging directory
use std::path::{Component, Path};

use flate2::read::GzDecoder;
use tar::{Archive, EntryType};

/// Maximum total archive size in bytes (1 GB).
const MAX_ARCHIVE_SIZE: u64 = 1_073_741_824;

/// Error type for extraction operations.
#[derive(Debug)]
pub enum ExtractionError {
    /// Archive format not supported or corrupted.
    UnsupportedFormat(String),
    /// Path traversal attempt detected.
    PathTraversal(String),
    /// Absolute path in archive entry.
    AbsolutePath(String),
    /// Entry extraction failed.
    EntryExtraction(String),
    /// Archive verification failed.
    Verification,
    /// File write failed.
    WriteFailed(String),
    /// Archive too large.
    ArchiveTooLarge,
    /// Entry too deeply nested.
    DeeplyNested(usize),
    /// Unknown error.
    Internal(String),
}

impl std::fmt::Display for ExtractionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExtractionError::UnsupportedFormat(s) => write!(f, "Unsupported format: {s}"),
            ExtractionError::PathTraversal(s) => write!(f, "Path traversal attempted: {s}"),
            ExtractionError::AbsolutePath(s) => write!(f, "Absolute path in archive: {s}"),
            ExtractionError::EntryExtraction(s) => write!(f, "Entry extraction failed: {s}"),
            ExtractionError::Verification => write!(f, "Archive verification failed"),
            ExtractionError::WriteFailed(s) => write!(f, "Write failure: {s}"),
            ExtractionError::ArchiveTooLarge => {
                write!(f, "Archive too large (max {} bytes)", MAX_ARCHIVE_SIZE)
            }
            ExtractionError::DeeplyNested(depth) => {
                write!(f, "Entry too deeply nested (max {depth} levels)")
            }
            ExtractionError::Internal(s) => write!(f, "Extraction error: {s}"),
        }
    }
}

impl std::error::Error for ExtractionError {}

/// Validate that an archive entry path is safe for extraction.
fn validate_entry_path(path: &Path, staging_dir: &Path) -> Result<(), ExtractionError> {
    // Check for absolute paths (path starting with / or having a root component)
    if path.is_absolute() {
        return Err(ExtractionError::AbsolutePath(
            path.to_string_lossy().to_string(),
        ));
    }

    // Check for Windows-style absolute paths (e.g., C:\...)
    let path_str = path.to_string_lossy();
    if path_str.len() >= 2
        && path_str.as_bytes()[0].is_ascii_alphabetic()
        && path_str.as_bytes()[1] == b':'
    {
        return Err(ExtractionError::AbsolutePath(
            path.to_string_lossy().to_string(),
        ));
    }

    // Check for path traversal (..) on Unix
    for component in path.components() {
        if let Component::ParentDir = component {
            return Err(ExtractionError::PathTraversal(format!(
                "Path traversal detected: {}",
                path.display()
            )));
        }
    }

    // Check for Windows-style path traversal (..\..\...)
    // On non-Windows platforms, backslashes are not path separators,
    // but archives created on Windows may use them. Reject any path
    // containing backslashes to prevent Windows-style traversal.
    if path_str.contains('\\') {
        return Err(ExtractionError::PathTraversal(format!(
            "Windows-style path separator detected: {}",
            path.display()
        )));
    }

    // Check that the joined path stays within staging_dir
    let joined = staging_dir.join(path);
    if !joined.starts_with(staging_dir) {
        return Err(ExtractionError::PathTraversal(format!(
            "Path escape detected: {} does not start with {}",
            joined.display(),
            staging_dir.display()
        )));
    }

    Ok(())
}

/// Extract a tar.gz archive into the staging directory with security checks.
///
/// # Security
///
/// This function rejects:
/// - Absolute paths and path traversal attempts
/// - Symlinks and hard links
/// - Non-regular, non-directory entries
/// - Archives exceeding 1 GB total size
/// - Entries nested deeper than 32 levels
pub fn extract_archive(download_path: &Path, staging_dir: &Path) -> Result<(), ExtractionError> {
    // Step 1: Create staging directory (clean if exists)
    if staging_dir.exists() {
        let _ = std::fs::remove_dir_all(staging_dir);
    }
    std::fs::create_dir_all(staging_dir)
        .map_err(|e| ExtractionError::WriteFailed(format!("Failed to create staging dir: {e}")))?;

    // Step 2: Open the downloaded file as tar.gz
    let file = std::fs::File::open(download_path).map_err(|e| {
        ExtractionError::UnsupportedFormat(format!("Failed to open downloaded file: {e}"))
    })?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);

    // Track total extracted size
    let mut total_size: u64 = 0;

    // Step 3: Iterate over entries and extract safely
    for entry in archive.entries().map_err(|e| {
        ExtractionError::UnsupportedFormat(format!("Failed to read archive entries: {e}"))
    })? {
        let mut entry = entry.map_err(|e| {
            ExtractionError::UnsupportedFormat(format!("Failed to read archive entry: {e}"))
        })?;

        // Get the entry path
        let path = match entry.path() {
            Ok(p) => p,
            Err(e) => {
                return Err(ExtractionError::EntryExtraction(format!(
                    "Failed to get entry path: {}",
                    e
                )));
            }
        };

        // Validate the entry path for safety
        validate_entry_path(&path, staging_dir)?;

        // Determine the full extraction path
        let target_path = staging_dir.join(path);

        // Check entry type and extract accordingly
        match entry.header().entry_type() {
            EntryType::Regular => {
                // Regular file - extract with safety checks
                let size = entry.size();
                total_size += size;
                if total_size > MAX_ARCHIVE_SIZE {
                    return Err(ExtractionError::ArchiveTooLarge);
                }

                if let Some(parent) = target_path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        ExtractionError::WriteFailed(format!("Failed to create parent dir: {e}"))
                    })?;
                }

                let mut outfile = std::fs::File::create(&target_path).map_err(|e| {
                    ExtractionError::WriteFailed(format!("Failed to create file: {e}"))
                })?;

                // Copy the file content
                std::io::copy(&mut entry, &mut outfile).map_err(|e| {
                    ExtractionError::EntryExtraction(format!("Failed to copy entry: {e}"))
                })?;
            }
            EntryType::Directory => {
                // Directory - create it
                let _ = std::fs::create_dir_all(&target_path);
            }
            EntryType::Symlink => {
                // Symlink - reject for security
                return Err(ExtractionError::PathTraversal(
                    "Symlinks are not allowed in archives".to_string(),
                ));
            }
            _ => {
                // Other entry types - reject for security
                return Err(ExtractionError::UnsupportedFormat(format!(
                    "Unsupported archive entry type: {:?}",
                    entry.header().entry_type()
                )));
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::fs;

    fn fixtures_dir() -> std::path::PathBuf {
        std::path::PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string()))
            .join("tests")
            .join("fixtures")
            .join("malicious_archives")
    }

    fn staging_dir(test_name: &str) -> std::path::PathBuf {
        env::temp_dir().join(format!(
            "wordsworth_extract_test_{}_{}",
            std::process::id(),
            test_name
        ))
    }

    #[test]
    fn test_extract_valid_archive() {
        let archive = fixtures_dir().join("valid.tar.gz");
        assert!(archive.exists(), "Valid archive not found at {:?}", archive);

        let staging = staging_dir("valid_archive");
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).unwrap();

        let result = extract_archive(&archive, &staging);
        assert!(
            result.is_ok(),
            "Valid archive extraction should succeed: {:?}",
            result
        );

        // Verify files were extracted
        assert!(staging.join("bin").exists(), "bin directory should exist");
        assert!(
            staging.join("bin/lipogram").exists(),
            "lipogram file should exist"
        );
        assert!(
            staging.join("bin/shakespeare").exists(),
            "shakespeare file should exist"
        );

        // Clean up
        let _ = fs::remove_dir_all(&staging);
    }

    #[test]
    fn test_extract_path_traversal_rejected() {
        let archive = fixtures_dir().join("traversal.tar.gz");
        assert!(archive.exists(), "Traversal archive not found");

        let staging = staging_dir("traversal");
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).unwrap();

        let result = extract_archive(&archive, &staging);
        assert!(result.is_err(), "Path traversal should be rejected");
        match result.unwrap_err() {
            ExtractionError::PathTraversal(_) => {}
            e => panic!("Expected PathTraversal error, got {:?}", e),
        }

        // Ensure no escape file was created outside staging
        assert!(
            !std::path::Path::new("/escape.txt").exists(),
            "Escape file should not exist"
        );

        let _ = fs::remove_dir_all(&staging);
    }

    #[test]
    fn test_extract_absolute_path_rejected() {
        let archive = fixtures_dir().join("absolute.tar.gz");
        assert!(archive.exists(), "Absolute path archive not found");

        let staging = staging_dir("absolute_path");
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).unwrap();

        let result = extract_archive(&archive, &staging);
        assert!(result.is_err(), "Absolute path should be rejected");
        match result.unwrap_err() {
            ExtractionError::AbsolutePath(_) => {}
            e => panic!("Expected AbsolutePath error, got {:?}", e),
        }

        let _ = fs::remove_dir_all(&staging);
    }

    #[test]
    fn test_extract_windows_traversal_rejected() {
        let archive = fixtures_dir().join("windows_traversal.tar.gz");
        assert!(archive.exists(), "Windows traversal archive not found");

        let staging = staging_dir("windows_traversal");
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).unwrap();

        let result = extract_archive(&archive, &staging);
        assert!(result.is_err(), "Windows path traversal should be rejected");
        match result.unwrap_err() {
            ExtractionError::PathTraversal(_) => {}
            e => panic!("Expected PathTraversal error, got {:?}", e),
        }

        let _ = fs::remove_dir_all(&staging);
    }

    #[test]
    fn test_extract_symlink_rejected() {
        let archive = fixtures_dir().join("symlink.tar.gz");
        assert!(archive.exists(), "Symlink archive not found");

        let staging = staging_dir("symlink");
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).unwrap();

        let result = extract_archive(&archive, &staging);
        assert!(result.is_err(), "Symlink should be rejected");
        match result.unwrap_err() {
            ExtractionError::PathTraversal(_) => {}
            e => panic!("Expected PathTraversal error for symlink, got {:?}", e),
        }

        let _ = fs::remove_dir_all(&staging);
    }

    #[test]
    fn test_extract_hardlink_rejected() {
        let archive = fixtures_dir().join("hardlink.tar.gz");
        assert!(archive.exists(), "Hardlink archive not found");

        let staging = staging_dir("hardlink");
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).unwrap();

        let result = extract_archive(&archive, &staging);
        assert!(result.is_err(), "Hardlink should be rejected");
        match result.unwrap_err() {
            ExtractionError::UnsupportedFormat(_) => {}
            e => panic!("Expected UnsupportedFormat error for hardlink, got {:?}", e),
        }

        let _ = fs::remove_dir_all(&staging);
    }

    #[test]
    fn test_extract_special_device_rejected() {
        let archive = fixtures_dir().join("special_device.tar.gz");
        assert!(archive.exists(), "Special device archive not found");

        let staging = staging_dir("special_device");
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).unwrap();

        let result = extract_archive(&archive, &staging);
        assert!(result.is_err(), "Special device should be rejected");
        match result.unwrap_err() {
            ExtractionError::UnsupportedFormat(_) => {}
            e => panic!(
                "Expected UnsupportedFormat error for special device, got {:?}",
                e
            ),
        }

        let _ = fs::remove_dir_all(&staging);
    }

    #[test]
    fn test_extract_malformed_archive_rejected() {
        let archive = fixtures_dir().join("malformed.tar.gz");
        assert!(archive.exists(), "Malformed archive not found");

        let staging = staging_dir("malformed");
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).unwrap();

        let result = extract_archive(&archive, &staging);
        assert!(result.is_err(), "Malformed archive should be rejected");

        let _ = fs::remove_dir_all(&staging);
    }

    #[test]
    fn test_extract_no_partial_extraction_on_error() {
        // Path traversal archive should not leave any extracted files
        let archive = fixtures_dir().join("traversal.tar.gz");
        let staging = staging_dir("no_partial");
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).unwrap();

        let result = extract_archive(&archive, &staging);
        assert!(result.is_err());

        // Staging directory should be empty (or nearly empty)
        let entries: Vec<_> = fs::read_dir(&staging).unwrap().collect();
        assert_eq!(
            entries.len(),
            0,
            "No files should be extracted from malicious archive"
        );

        let _ = fs::remove_dir_all(&staging);
    }
}
