/// Release manifest representation for Wordsworth.
///
/// Handles parsing, validation, and schema enforcement of release manifests.
///
/// ## Security Model
///
/// Wordsworth uses SHA-256 checksums to verify asset integrity. However,
/// SHA-256 checksums alone do NOT authenticate release metadata. An attacker
/// who can modify both the release manifest and its checksums can defeat
/// checksum-only verification.
///
/// Release manifests MAY include an optional `signature` field containing a
/// base64-encoded cryptographic signature. Signature verification is NOT
/// yet implemented — the field is stored but never verified. When present,
/// the signature is ignored. When absent, Wordsworth proceeds with
/// checksum-only verification.
///
/// No production signing keys are embedded in Wordsworth. Signature
/// verification is deferred to a future phase.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Schema version of the release manifest.
pub const SCHEMA_VERSION: &str = "1.0.0";

/// A raw manifest before validation.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct RawManifest {
    /// The JSON string of the manifest.
    pub json: String,
    /// The URL or path where this was fetched from.
    pub source_url: String,
}

/// A validated release manifest.
///
/// This struct describes a release and its associated assets across all
/// supported platforms. Repository information in manifests reflects the
/// Wordsworth project repository; separate repository URLs for individual
/// components (Lipogram, Shakespeare) are not yet verified and are not
/// claimed here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseManifest {
    /// The schema version of this manifest.
    pub schema_version: String,
    /// The version of the release.
    pub version: String,
    /// The date of the release.
    pub released: String,
    /// The URL of the release.
    pub url: String,
    /// Optional base64-encoded signature of the manifest, used for metadata
    /// authentication. When absent, metadata authenticity is not established
    /// and checksums alone are used for asset integrity verification.
    pub signature: Option<String>,
    /// The Linux x86_64 asset.
    pub linux_x86_64: Asset,
    /// The Linux ARM64 asset.
    pub linux_arm64: Asset,
    /// The macOS x86_64 asset.
    pub macos_x86_64: Asset,
    /// The macOS ARM64 asset.
    pub macos_arm64: Asset,
    /// The Windows x86_64 asset.
    pub windows_x86_64: Asset,
    /// The Windows ARM64 asset.
    pub windows_arm64: Asset,
}

/// A single asset within a manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    /// The URL of the asset.
    pub url: String,
    /// The platform this asset is for.
    pub platform: String,
    /// The architecture this asset is for.
    pub arch: String,
    /// The SHA-256 checksum of the asset.
    pub checksum: String,
    /// The size of the asset in bytes.
    pub size: u64,
}

impl ReleaseManifest {
    /// Parse a raw manifest JSON string into a validated ReleaseManifest.
    ///
    /// # Errors
    ///
    /// Returns an error if the JSON is invalid, the schema version is unknown,
    /// or required fields are missing.
    pub fn parse(json: &str) -> Result<Self, String> {
        let manifest: Self =
            serde_json::from_str(json).map_err(|e| format!("Invalid JSON: {e}"))?;

        // Validate schema version
        if manifest.schema_version != SCHEMA_VERSION {
            return Err(format!(
                "Unknown schema version: {}. Expected {}",
                manifest.schema_version, SCHEMA_VERSION
            ));
        }

        // Validate that required assets are present
        let _ = (
            &manifest.linux_x86_64,
            &manifest.linux_arm64,
            &manifest.macos_x86_64,
            &manifest.macos_arm64,
            &manifest.windows_x86_64,
            &manifest.windows_arm64,
        );

        Ok(manifest)
    }

    /// Get the asset for a specific platform and architecture.
    pub fn get_asset(&self, os: &str, arch: &str) -> Option<&Asset> {
        match (os, arch) {
            ("linux", "x86_64") => Some(&self.linux_x86_64),
            ("linux", "arm64") => Some(&self.linux_arm64),
            ("macos", "x86_64") => Some(&self.macos_x86_64),
            ("macos", "arm64") => Some(&self.macos_arm64),
            ("windows", "x86_64") => Some(&self.windows_x86_64),
            ("windows", "arm64") => Some(&self.windows_arm64),
            _ => None,
        }
    }

    /// Verify the checksum of a downloaded file.
    ///
    /// # Errors
    ///
    /// Returns an error if the actual checksum doesn't match the expected.
    pub fn verify_checksum(&self, expected: &str, file_path: &Path) -> Result<(), String> {
        let actual = compute_file_checksum(file_path);

        if expected.to_lowercase() != actual.to_lowercase() {
            return Err(format!(
                "Checksum mismatch: expected {}, got {}",
                expected, actual
            ));
        }

        Ok(())
    }
}

/// Compute the SHA-256 checksum of a file.
pub fn compute_file_checksum(file_path: &Path) -> String {
    let file = match std::fs::read(file_path) {
        Ok(f) => f,
        Err(_) => return "".to_string(),
    };
    let mut hasher = Sha256::new();
    hasher.update(&file);
    let result = hasher.finalize();
    format!("{:x}", result)
}

/// Load a manifest from a file path.
#[allow(dead_code)]
pub fn load_manifest_from_file(path: &Path) -> Result<ReleaseManifest, String> {
    let json =
        std::fs::read_to_string(path).map_err(|e| format!("Failed to read manifest file: {e}"))?;
    ReleaseManifest::parse(&json)
}
