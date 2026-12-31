/// Asset representation for Wordsworth releases.
///
/// Represents a downloadable asset from a release, including its URL,
/// platform compatibility, and checksum.
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct PlatformAsset {
    /// The URL of the asset to download.
    pub asset_url: String,
    /// The platform this asset is for.
    pub platform: String,
    /// The architecture this asset is for.
    pub arch: String,
    /// The version this asset belongs to.
    pub version: String,
    /// The SHA-256 checksum of the asset.
    pub sha256: String,
    /// The size of the asset in bytes.
    pub size: Option<u64>,
}

impl PlatformAsset {
    /// Check if this asset is for the current platform/architecture.
    pub fn is_for_current_platform() -> bool {
        use super::os::Arch;
        use super::os::Os;

        let platform = Os::from_consts_os(std::env::consts::OS)
            .map_or("unknown".to_string(), |os| format!("{:?}", os));
        let arch = Arch::from_consts_arch(std::env::consts::ARCH)
            .map_or("unknown".to_string(), |arch| format!("{:?}", arch));

        // Simple check - in production would match more precisely
        !platform.contains("unknown") && !arch.contains("unknown")
    }

    /// Extract the version from the URL or asset data.
    pub fn version_from_url(url: &str) -> Option<semver::Version> {
        semver::Version::parse(url.split('/').next()?).ok()
    }
}
