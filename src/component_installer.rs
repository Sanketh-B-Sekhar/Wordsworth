/// Exact-version component installation for Wordsworth.
///
/// Installs a specifically requested version of a component without
/// automatically activating it. Installation and activation are
/// separate operations.
///
/// The installation flow:
/// 1. Parse and validate the requested component and version
/// 2. Resolve the release from trusted metadata
/// 3. Resolve the platform/architecture asset
/// 4. Download the asset
/// 5. Verify SHA-256 checksum
/// 6. Safely extract the archive
/// 7. Validate the extracted installation
/// 8. Register the installed version in component state
/// 9. Persist installation metadata
/// 10. Report the result (no automatic activation)
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use super::component::{Channel, Component};
use super::directory_layout::{
    self as layout, validate_component_dir_name, validate_version_dir_name, version_dir,
};
use super::discovery::{FileSource, RawManifest, ReleaseSource};
use super::download::{DownloadError, download_asset};
#[cfg(test)]
use super::extraction::ExtractionError;
use super::extraction::extract_archive;
use super::manifest::{ReleaseManifest, compute_file_checksum};
use super::version::Version;

/// Result of an exact-version installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallResult {
    /// The component that was installed.
    pub component: Component,
    /// The version that was installed.
    pub version: Version,
    /// The installation directory for this version.
    pub install_dir: PathBuf,
    /// The release channel used.
    pub channel: Channel,
    /// Whether the version was already installed.
    pub already_installed: bool,
}

/// Errors that can occur during exact-version installation.
#[derive(Debug)]
pub enum InstallError {
    /// The component name is unknown.
    UnknownComponent(String),
    /// The version string is invalid.
    InvalidVersion(String),
    /// The requested version is already installed.
    AlreadyInstalled {
        component: Component,
        version: Version,
    },
    /// No release metadata found for the requested version.
    NoReleaseMetadata { version: String },
    /// No asset available for the current platform.
    NoAssetForPlatform,
    /// Download failed.
    DownloadFailed(DownloadError),
    /// Checksum verification failed.
    ChecksumMismatch { expected: String, actual: String },
    /// Archive extraction failed.
    ExtractionFailed(super::extraction::ExtractionError),
    /// Installation validation failed.
    ValidationFailed(String),
    /// State persistence failed.
    StateError(String),
    /// Directory creation failed.
    DirectoryError(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::UnknownComponent(s) => write!(f, "Unknown component: {s}"),
            InstallError::InvalidVersion(s) => write!(f, "Invalid version: {s}"),
            InstallError::AlreadyInstalled { component, version } => {
                write!(
                    f,
                    "Component {component} version {version} is already installed"
                )
            }
            InstallError::NoReleaseMetadata { version } => {
                write!(f, "No release metadata found for version {version}")
            }
            InstallError::NoAssetForPlatform => {
                write!(f, "No release asset available for the current platform")
            }
            InstallError::DownloadFailed(e) => write!(f, "Download failed: {e}"),
            InstallError::ChecksumMismatch { expected, actual } => {
                write!(f, "Checksum mismatch: expected {expected}, got {actual}")
            }
            InstallError::ExtractionFailed(e) => write!(f, "Extraction failed: {e}"),
            InstallError::ValidationFailed(s) => write!(f, "Installation validation failed: {s}"),
            InstallError::StateError(s) => write!(f, "State error: {s}"),
            InstallError::DirectoryError(s) => write!(f, "Directory error: {s}"),
        }
    }
}

impl std::error::Error for InstallError {}

/// Configuration for an exact-version installation.
#[derive(Debug, Clone)]
pub struct InstallConfig {
    /// Base installation directory.
    pub install_dir: PathBuf,
    /// Release channel to use.
    pub channel: Channel,
    /// Whether to skip confirmation prompts.
    pub yes: bool,
    /// Whether to allow `file://` URLs for downloads.
    ///
    /// This is `false` by default for security. Set to `true` only for
    /// test fixtures or local development where `file://` URLs are needed.
    /// Production installations should never allow `file://` downloads.
    pub allow_file_scheme: bool,
}

impl Default for InstallConfig {
    fn default() -> Self {
        InstallConfig {
            install_dir: dirs_home(),
            channel: Channel::Stable,
            yes: false,
            allow_file_scheme: false,
        }
    }
}

fn dirs_home() -> PathBuf {
    // Default to ~/wordsworth
    std::env::home_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("wordsworth")
}

/// The exact-version component installer.
///
/// Coordinates the installation of a specific component version
/// using trusted release metadata, download, verification, and
/// safe extraction.
pub struct ComponentInstaller<'a> {
    /// Release source for discovering release metadata.
    release_source: &'a dyn ReleaseSource,
    /// Installation configuration.
    config: InstallConfig,
}

impl<'a> ComponentInstaller<'a> {
    /// Create a new installer with the given release source and config.
    pub fn new(release_source: &'a dyn ReleaseSource, config: InstallConfig) -> Self {
        ComponentInstaller {
            release_source,
            config,
        }
    }

    /// Install a specific version of a component.
    ///
    /// Does not automatically activate the installed version.
    ///
    /// # Errors
    ///
    /// Returns an error if the component is unknown, the version is
    /// invalid, the release cannot be resolved, or any installation
    /// step fails.
    pub async fn install(
        &self,
        component_name: &str,
        version_str: &str,
    ) -> Result<InstallResult, InstallError> {
        // Step 1: Parse and validate the component
        let component = Component::parse(component_name).ok_or_else(|| {
            InstallError::UnknownComponent(format!(
                "{component_name}. Known components: lipogram, shakespeare"
            ))
        })?;

        // Step 2: Parse and validate the version
        let version = Version::parse(version_str)
            .map_err(|e| InstallError::InvalidVersion(format!("{version_str}: {e}")))?;

        // Step 3: Validate directory names
        validate_component_dir_name(component_name).map_err(InstallError::DirectoryError)?;
        validate_version_dir_name(version_str).map_err(InstallError::DirectoryError)?;

        // Step 4: Check if already installed
        let state_path = layout::component_state_path(&self.config.install_dir, component_name);
        let existing_state = match super::component_state::load_component_state(&state_path) {
            Ok(Some(s)) => s,
            Ok(None) => super::component_state::new_component_state(
                component,
                Some(self.config.install_dir.to_string_lossy().to_string()),
                Some(self.config.channel.fmt_str()),
            ),
            Err(e) => {
                return Err(InstallError::StateError(format!(
                    "Failed to load component state: {e}"
                )));
            }
        };

        if super::component_state::is_version_installed(&existing_state, &version) {
            return Err(InstallError::AlreadyInstalled { component, version });
        }

        // Step 5: Resolve release metadata
        let manifests = self
            .release_source
            .fetch_manifests()
            .map_err(|e| InstallError::StateError(format!("Release discovery failed: {e}")))?;

        if manifests.is_empty() {
            return Err(InstallError::NoReleaseMetadata {
                version: version_str.to_string(),
            });
        }

        // Filter manifests by component if component info is available.
        // This prevents installing Lipogram assets when requesting Shakespeare,
        // or vice versa. Manifests without component info are accepted
        // (backward compatible with cached data).
        let component_filtered: Vec<&RawManifest> = manifests
            .iter()
            .filter(|m| match &m.component {
                Some(c) => c == &component,
                None => true, // Accept manifests without component info
            })
            .collect();

        if component_filtered.is_empty() {
            return Err(InstallError::NoReleaseMetadata {
                version: version_str.to_string(),
            });
        }

        // Find a manifest matching the requested version
        let manifest_json = self.find_manifest_for_version(&component_filtered, version_str)?;

        // Parse and validate the manifest
        let manifest: ReleaseManifest = ReleaseManifest::parse(&manifest_json)
            .map_err(|e| InstallError::StateError(format!("Invalid release manifest: {e}")))?;

        // Verify the manifest version matches the requested version
        if manifest.version != version_str {
            return Err(InstallError::NoReleaseMetadata {
                version: version_str.to_string(),
            });
        }

        // Step 6: Resolve platform/architecture asset
        let platform = super::os::Os::from_consts_os(std::env::consts::OS)
            .ok_or(InstallError::NoAssetForPlatform)?;
        let arch = super::os::Arch::from_consts_arch(std::env::consts::ARCH)
            .ok_or(InstallError::NoAssetForPlatform)?;

        let platform_str = platform.to_string();
        let arch_str = arch.to_string();

        let asset = manifest
            .get_asset(&platform_str, &arch_str)
            .ok_or_else(|| InstallError::NoAssetForPlatform)?;

        // Step 7: Download the asset
        let platform_asset = super::asset::PlatformAsset {
            asset_url: asset.url.clone(),
            platform: asset.platform.clone(),
            arch: asset.arch.clone(),
            version: manifest.version.clone(),
            sha256: asset.checksum.clone(),
            size: Some(asset.size),
        };

        let download_result = download_asset(&platform_asset, self.config.allow_file_scheme, None)
            .map_err(InstallError::DownloadFailed)?;

        // Step 8: Verify SHA-256 checksum
        //
        // Checksum verification is mandatory. An empty checksum means the
        // release metadata does not provide a digest, so we cannot verify
        // the authenticity of the downloaded asset. Installation is refused
        // rather than silently skipping verification.
        if asset.checksum.is_empty() {
            let _ = std::fs::remove_file(&download_result.local_path);
            return Err(InstallError::ChecksumMismatch {
                expected: "<missing from release metadata>".to_string(),
                actual: "<cannot verify>".to_string(),
            });
        }

        let actual_checksum = compute_file_checksum(&download_result.local_path);
        if asset.checksum.to_lowercase() != actual_checksum.to_lowercase() {
            let _ = std::fs::remove_file(&download_result.local_path);
            return Err(InstallError::ChecksumMismatch {
                expected: asset.checksum.clone(),
                actual: actual_checksum,
            });
        }

        // Step 9: Create version directory and extract
        let target_version_dir = version_dir(&self.config.install_dir, component_name, version_str);

        if target_version_dir.exists() {
            let _ = std::fs::remove_file(&download_result.local_path);
            return Err(InstallError::AlreadyInstalled { component, version });
        }

        std::fs::create_dir_all(&target_version_dir).map_err(|e| {
            let _ = std::fs::remove_file(&download_result.local_path);
            InstallError::DirectoryError(format!("Failed to create version directory: {e}"))
        })?;

        if let Err(e) = extract_archive(&download_result.local_path, &target_version_dir) {
            let _ = std::fs::remove_file(&download_result.local_path);
            let _ = std::fs::remove_dir_all(&target_version_dir);
            return Err(InstallError::ExtractionFailed(e));
        }

        // Clean up downloaded archive after successful extraction
        let _ = std::fs::remove_file(&download_result.local_path);

        // Step 10: Validate the extracted installation
        if let Err(e) = self.validate_extracted_installation(&target_version_dir) {
            let _ = std::fs::remove_file(&download_result.local_path);
            let _ = std::fs::remove_dir_all(&target_version_dir);
            return Err(e);
        }

        // Step 11: Register in component state
        let mut new_state = existing_state;
        let version_dir_str = target_version_dir.to_string_lossy().to_string();

        super::component_state::record_installed_version(
            &mut new_state,
            &version,
            &version_dir_str,
            &self.config.channel.fmt_str(),
            Some(&format!("{platform_str}-{arch_str}")),
            false, // Do NOT auto-activate
        );

        // Step 12: Persist state atomically
        super::component_state::persist_component_state(&new_state, &state_path)
            .map_err(|e| InstallError::StateError(format!("Failed to persist state: {e}")))?;

        Ok(InstallResult {
            component,
            version,
            install_dir: target_version_dir,
            channel: self.config.channel.clone(),
            already_installed: false,
        })
    }

    /// Find a manifest JSON string that matches the requested version.
    fn find_manifest_for_version(
        &self,
        manifests: &[&RawManifest],
        version: &str,
    ) -> Result<String, InstallError> {
        for manifest in manifests {
            // Quick check: does the JSON contain the version string?
            if manifest.json.contains(version) {
                // Try to parse and verify the version field matches
                match serde_json::from_str::<ReleaseManifest>(&manifest.json) {
                    Ok(parsed) if parsed.version == version => {
                        return Ok(manifest.json.clone());
                    }
                    Ok(_) => continue,
                    Err(_) => continue,
                }
            }
        }

        Err(InstallError::NoReleaseMetadata {
            version: version.to_string(),
        })
    }

    /// Validate an extracted installation directory.
    ///
    /// Checks that the directory exists and contains expected files.
    fn validate_extracted_installation(&self, dir: &Path) -> Result<(), InstallError> {
        if !dir.exists() {
            return Err(InstallError::ValidationFailed(format!(
                "Installation directory does not exist: {}",
                dir.display()
            )));
        }

        if !dir.is_dir() {
            return Err(InstallError::ValidationFailed(format!(
                "Installation path is not a directory: {}",
                dir.display()
            )));
        }

        // Check that the directory is not empty (has at least one entry)
        let mut entries = std::fs::read_dir(dir).map_err(|e| {
            InstallError::ValidationFailed(format!("Failed to read installation directory: {e}"))
        })?;

        if entries.next().is_none() {
            return Err(InstallError::ValidationFailed(
                "Installation directory is empty".to_string(),
            ));
        }

        Ok(())
    }
}

/// Install a specific version of a component using a file-based release source.
///
/// This is a convenience function for testing and for installations
/// where release metadata is available as local fixture files.
#[allow(dead_code)]
pub async fn install_from_file_source(
    manifest_dir: &Path,
    install_dir: &Path,
    component_name: &str,
    version_str: &str,
    channel: Channel,
) -> Result<InstallResult, InstallError> {
    let source = FileSource {
        manifest_dir: manifest_dir.to_path_buf(),
    };

    let config = InstallConfig {
        install_dir: install_dir.to_path_buf(),
        channel,
        yes: true,
        allow_file_scheme: true,
    };

    let installer = ComponentInstaller::new(&source, config);
    installer.install(component_name, version_str).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::{Channel, Component};
    use crate::component_state::{is_version_installed, load_component_state};
    #[allow(unused_imports)]
    use crate::directory_layout::{component_state_path, version_dir};
    use crate::discovery::FileSource;
    use crate::version::Version;
    use std::env;

    #[allow(dead_code)]
    fn make_config() -> InstallConfig {
        InstallConfig {
            install_dir: env::temp_dir().join("wordsworth_install_test"),
            channel: Channel::Stable,
            yes: true,
            allow_file_scheme: true,
        }
    }

    #[test]
    fn test_validate_version_dir_name() {
        assert!(validate_version_dir_name("1.0.0").is_ok());
        assert!(validate_version_dir_name("2.0.0-beta.1").is_ok());
        assert!(validate_version_dir_name("").is_err());
        assert!(validate_version_dir_name("/tmp").is_err());
        assert!(validate_version_dir_name("..").is_err());
        assert!(validate_version_dir_name("../evil").is_err());
    }

    #[test]
    fn test_validate_component_dir_name() {
        assert!(validate_component_dir_name("lipogram").is_ok());
        assert!(validate_component_dir_name("shakespeare").is_ok());
        assert!(validate_component_dir_name("").is_err());
    }

    #[test]
    fn test_find_manifest_for_version() {
        let temp_dir = env::temp_dir().join("wordsworth_installer_fixture_test");
        let _ = std::fs::create_dir_all(&temp_dir);

        // Write a fixture manifest
        let manifest_json = r#"{
            "schema_version": "1.0.0",
            "version": "1.0.0",
            "released": "2024-01-01",
            "url": "https://example.com/releases/v1.0.0",
            "linux_x86_64": {
                "url": "https://example.com/releases/v1.0.0/linux-x86_64.tar.gz",
                "platform": "linux",
                "arch": "x86_64",
                "checksum": "abc123",
                "size": 1000
            },
            "linux_arm64": {
                "url": "https://example.com/releases/v1.0.0/linux-arm64.tar.gz",
                "platform": "linux",
                "arch": "arm64",
                "checksum": "abc123",
                "size": 1000
            },
            "macos_x86_64": {
                "url": "https://example.com/releases/v1.0.0/macos-x86_64.tar.gz",
                "platform": "macos",
                "arch": "x86_64",
                "checksum": "abc123",
                "size": 1000
            },
            "macos_arm64": {
                "url": "https://example.com/releases/v1.0.0/macos-arm64.tar.gz",
                "platform": "macos",
                "arch": "arm64",
                "checksum": "abc123",
                "size": 1000
            },
            "windows_x86_64": {
                "url": "https://example.com/releases/v1.0.0/windows-x86_64.tar.gz",
                "platform": "windows",
                "arch": "x86_64",
                "checksum": "abc123",
                "size": 1000
            },
            "windows_arm64": {
                "url": "https://example.com/releases/v1.0.0/windows-arm64.tar.gz",
                "platform": "windows",
                "arch": "arm64",
                "checksum": "abc123",
                "size": 1000
            }
        }"#;
        std::fs::write(temp_dir.join("lipogram-1.0.0.json"), manifest_json).unwrap();

        let source = FileSource {
            manifest_dir: temp_dir,
        };
        let config = InstallConfig {
            install_dir: env::temp_dir().join("wordsworth_installer_test"),
            channel: Channel::Stable,
            yes: true,
            allow_file_scheme: false,
        };
        let installer = ComponentInstaller::new(&source, config);

        // Test finding existing version
        let manifests = source.fetch_manifests().unwrap();
        assert!(!manifests.is_empty());
        let manifest_refs: Vec<&RawManifest> = manifests.iter().collect();

        let result = installer.find_manifest_for_version(&manifest_refs, "1.0.0");
        assert!(result.is_ok());
        let found = result.unwrap();
        assert!(found.contains("\"version\": \"1.0.0\""));

        // Test finding non-existent version
        let result = installer.find_manifest_for_version(&manifest_refs, "2.0.0");
        assert!(result.is_err());
        match result.unwrap_err() {
            InstallError::NoReleaseMetadata { version } => {
                assert_eq!(version, "2.0.0");
            }
            _ => panic!("Expected NoReleaseMetadata error"),
        }
    }

    #[test]
    fn test_install_error_display() {
        let err = InstallError::UnknownComponent("gremln".to_string());
        let display = format!("{err}");
        assert!(display.contains("Unknown component"));

        let err = InstallError::InvalidVersion("not-a-version".to_string());
        let display = format!("{err}");
        assert!(display.contains("Invalid version"));

        let err = InstallError::NoAssetForPlatform;
        let display = format!("{err}");
        assert!(display.contains("No release asset available"));
    }

    #[test]
    fn test_install_result_fields() {
        let component = Component::Lipogram;
        let version = Version::parse("1.0.0").unwrap();
        let result = InstallResult {
            component,
            version: version.clone(),
            install_dir: env::temp_dir().join("wordsworth/test/1.0.0"),
            channel: Channel::Stable,
            already_installed: false,
        };
        assert_eq!(result.component, Component::Lipogram);
        assert_eq!(result.version, version);
        assert!(!result.already_installed);
    }

    #[test]
    fn test_install_error_display_all_variants() {
        let err = InstallError::UnknownComponent("test".to_string());
        assert!(format!("{err}").contains("Unknown component"));

        let err = InstallError::InvalidVersion("bad".to_string());
        assert!(format!("{err}").contains("Invalid version"));

        let err = InstallError::AlreadyInstalled {
            component: Component::Lipogram,
            version: Version::parse("1.0.0").unwrap(),
        };
        assert!(format!("{err}").contains("already installed"));

        let err = InstallError::NoReleaseMetadata {
            version: "2.0.0".to_string(),
        };
        assert!(format!("{err}").contains("No release metadata"));

        let err = InstallError::NoAssetForPlatform;
        assert!(format!("{err}").contains("No release asset available"));

        let err = InstallError::DownloadFailed(DownloadError::HttpScheme);
        assert!(format!("{err}").contains("Download failed"));

        let err = InstallError::ChecksumMismatch {
            expected: "abc".to_string(),
            actual: "def".to_string(),
        };
        assert!(format!("{err}").contains("Checksum mismatch"));

        let err =
            InstallError::ExtractionFailed(ExtractionError::PathTraversal("test".to_string()));
        assert!(format!("{err}").contains("Extraction failed"));

        let err = InstallError::DownloadFailed(DownloadError::HttpScheme);
        assert!(format!("{err}").contains("Download failed"));

        let err = InstallError::DownloadFailed(DownloadError::SizeLimitExceeded);
        assert!(format!("{err}").contains("Download failed"));
    }

    #[test]
    fn test_install_error_display_validation() {
        let err = InstallError::ValidationFailed("bad install".to_string());
        assert!(format!("{err}").contains("Installation validation failed"));

        let err = InstallError::StateError("bad state".to_string());
        assert!(format!("{err}").contains("State error"));

        let err = InstallError::DirectoryError("bad dir".to_string());
        assert!(format!("{err}").contains("Directory error"));
    }

    #[test]
    fn test_install_error_from_download_error() {
        let err = InstallError::DownloadFailed(DownloadError::Timeout);
        assert!(format!("{err}").contains("Download failed"));

        let err = InstallError::DownloadFailed(DownloadError::SizeLimitExceeded);
        assert!(format!("{err}").contains("Download failed"));
    }

    #[test]
    fn test_full_install_from_file_source() {
        let temp_dir = env::temp_dir().join(format!(
            "wordsworth_install_integration_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&temp_dir);
        let install_dir = temp_dir.join("install");
        let manifest_dir = env::current_dir()
            .unwrap()
            .join("tests")
            .join("fixtures")
            .join("manifests");

        let source = FileSource { manifest_dir };
        let config = InstallConfig {
            install_dir: install_dir.clone(),
            channel: Channel::Stable,
            yes: true,
            allow_file_scheme: true,
        };
        let installer = ComponentInstaller::new(&source, config);

        let result = futures::executor::block_on(installer.install("lipogram", "1.0.0"));
        assert!(result.is_ok(), "Install should succeed: {result:?}");
        let result = result.unwrap();
        assert_eq!(result.component, Component::Lipogram);
        assert_eq!(result.version, Version::parse("1.0.0").unwrap());
        assert_eq!(result.channel, Channel::Stable);
        assert!(!result.already_installed);

        // Verify version directory exists
        let version_dir = layout::version_dir(&install_dir, "lipogram", "1.0.0");
        assert!(version_dir.exists(), "Version directory should exist");
        assert!(
            version_dir.is_dir(),
            "Version directory should be a directory"
        );

        // Verify state file exists and has correct content
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        assert!(state_path.exists(), "State file should exist");
        let loaded = load_component_state(&state_path).unwrap().unwrap();
        assert_eq!(loaded.component, Component::Lipogram);
        // Installation does not auto-activate; activation is a separate step
        assert_eq!(loaded.active_version, None);
        assert_eq!(loaded.installed_versions.len(), 1);
        assert!(!loaded.installed_versions[0].is_active);
        assert_eq!(loaded.installed_versions[0].version, "1.0.0");
        assert_eq!(loaded.installed_versions[0].channel, "stable");

        // Verify installed version is recorded
        assert!(is_version_installed(
            &loaded,
            &Version::parse("1.0.0").unwrap()
        ));
    }

    #[test]
    fn test_install_already_installed_version() {
        let temp_dir =
            env::temp_dir().join(format!("wordsworth_install_dup_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&temp_dir);
        let install_dir = temp_dir.join("install");
        let manifest_dir = env::current_dir()
            .unwrap()
            .join("tests")
            .join("fixtures")
            .join("manifests");

        let source = FileSource { manifest_dir };
        let config = InstallConfig {
            install_dir: install_dir.clone(),
            channel: Channel::Stable,
            yes: true,
            allow_file_scheme: true,
        };
        let installer = ComponentInstaller::new(&source, config);

        // Install first time
        let result = futures::executor::block_on(installer.install("lipogram", "1.0.0"));
        assert!(result.is_ok(), "First install should succeed: {result:?}");

        // Install same version again - should fail
        let result = futures::executor::block_on(installer.install("lipogram", "1.0.0"));
        assert!(result.is_err(), "Installing same version should fail");
        match result.unwrap_err() {
            InstallError::AlreadyInstalled { component, version } => {
                assert_eq!(component, Component::Lipogram);
                assert_eq!(version, Version::parse("1.0.0").unwrap());
            }
            _ => panic!("Expected AlreadyInstalled error"),
        }
    }

    #[test]
    fn test_install_multiple_versions() {
        let temp_dir =
            env::temp_dir().join(format!("wordsworth_install_multi_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&temp_dir);
        let install_dir = temp_dir.join("install");
        let manifest_dir = env::current_dir()
            .unwrap()
            .join("tests")
            .join("fixtures")
            .join("manifests");

        let source = FileSource { manifest_dir };
        let config = InstallConfig {
            install_dir: install_dir.clone(),
            channel: Channel::Stable,
            yes: true,
            allow_file_scheme: true,
        };
        let installer = ComponentInstaller::new(&source, config);

        // Install version 1.0.0 first
        let result = futures::executor::block_on(installer.install("lipogram", "1.0.0"));
        assert!(result.is_ok(), "Install 1.0.0 should succeed: {result:?}");

        // Install version 2.0.0 second
        let result = futures::executor::block_on(installer.install("lipogram", "2.0.0"));
        assert!(result.is_ok(), "Install 2.0.0 should succeed: {result:?}");

        // Verify both versions are installed
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let state = load_component_state(&state_path).unwrap().unwrap();
        assert_eq!(state.installed_versions.len(), 2);

        // Verify both version directories exist
        let v1_dir = layout::version_dir(&install_dir, "lipogram", "1.0.0");
        let v2_dir = layout::version_dir(&install_dir, "lipogram", "2.0.0");
        assert!(v1_dir.exists(), "Version 1.0.0 directory should exist");
        assert!(v2_dir.exists(), "Version 2.0.0 directory should exist");

        // Neither version is active (installation does not auto-activate)
        assert_eq!(state.active_version, None);
        assert!(!state.installed_versions.iter().any(|r| r.is_active));
        assert_eq!(state.installed_versions.len(), 2);
    }

    #[test]
    fn test_install_unknown_component() {
        let temp_dir =
            env::temp_dir().join(format!("wordsworth_install_unknown_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&temp_dir);
        let install_dir = temp_dir.join("install");
        let manifest_dir = env::current_dir()
            .unwrap()
            .join("tests")
            .join("fixtures")
            .join("manifests");

        let source = FileSource { manifest_dir };
        let config = InstallConfig {
            install_dir: install_dir.clone(),
            channel: Channel::Stable,
            yes: true,
            allow_file_scheme: true,
        };
        let installer = ComponentInstaller::new(&source, config);

        let result = futures::executor::block_on(installer.install("unknown", "1.0.0"));
        assert!(result.is_err(), "Install unknown component should fail");
        match result.unwrap_err() {
            InstallError::UnknownComponent(s) => {
                assert!(s.contains("unknown"));
            }
            _ => panic!("Expected UnknownComponent error"),
        }
    }

    #[test]
    fn test_install_invalid_version() {
        let temp_dir =
            env::temp_dir().join(format!("wordsworth_install_invalid_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&temp_dir);
        let install_dir = temp_dir.join("install");
        let manifest_dir = env::current_dir()
            .unwrap()
            .join("tests")
            .join("fixtures")
            .join("manifests");

        let source = FileSource { manifest_dir };
        let config = InstallConfig {
            install_dir: install_dir.clone(),
            channel: Channel::Stable,
            yes: true,
            allow_file_scheme: true,
        };
        let installer = ComponentInstaller::new(&source, config);

        let result = futures::executor::block_on(installer.install("lipogram", "not-a-version"));
        assert!(result.is_err(), "Install invalid version should fail");
        match result.unwrap_err() {
            InstallError::InvalidVersion(_) => {}
            _ => panic!("Expected InvalidVersion error"),
        }
    }

    #[test]
    fn test_install_rejects_empty_checksum() {
        let temp_dir = env::temp_dir().join(format!(
            "wordsworth_install_empty_checksum_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&temp_dir);
        let install_dir = temp_dir.join("install");
        let manifest_dir = temp_dir.join("manifests");
        let _ = std::fs::create_dir_all(&manifest_dir);

        // Create a manifest with empty checksum using a unique version
        // All 6 platform assets required by ReleaseManifest schema
        // macos_arm64 points to a real archive but has empty checksum
        let dummy_asset = serde_json::json!({
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        });
        let empty_checksum_manifest = serde_json::json!({
            "schema_version": "1.0.0",
            "version": "0.0.1-empty-checksum",
            "released": "2024-01-01",
            "url": "file:///tmp/nonexistent.tar.gz",
            "linux_x86_64": dummy_asset,
            "linux_arm64": dummy_asset,
            "macos_x86_64": dummy_asset,
            "macos_arm64": {
                "url": "file:///Users/apple/Documents/Wordsworth/tests/fixtures/archives/lipogram-1.0.0-macos-arm64.tar.gz",
                "platform": "macos",
                "arch": "arm64",
                "checksum": "",
                "size": 516
            },
            "windows_x86_64": dummy_asset,
            "windows_arm64": dummy_asset
        });
        let manifest_path = manifest_dir.join("empty-checksum-0.0.1.json");
        std::fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&empty_checksum_manifest).unwrap(),
        )
        .unwrap();

        let source = FileSource { manifest_dir };
        let config = InstallConfig {
            install_dir: install_dir.clone(),
            channel: Channel::Stable,
            yes: true,
            allow_file_scheme: true,
        };
        let installer = ComponentInstaller::new(&source, config);

        let result =
            futures::executor::block_on(installer.install("lipogram", "0.0.1-empty-checksum"));
        assert!(result.is_err(), "Install with empty checksum should fail");
        match result.unwrap_err() {
            InstallError::ChecksumMismatch { expected, actual } => {
                assert_eq!(expected, "<missing from release metadata>");
                assert_eq!(actual, "<cannot verify>");
            }
            e => panic!("Expected ChecksumMismatch error, got {e:?}"),
        }

        // Clean up
        let _ = std::fs::remove_file(&manifest_path);
    }

    #[test]
    fn test_install_rejects_mismatched_checksum() {
        let temp_dir = env::temp_dir().join(format!(
            "wordsworth_install_bad_checksum_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&temp_dir);
        let install_dir = temp_dir.join("install");
        let manifest_dir = temp_dir.join("manifests");
        let _ = std::fs::create_dir_all(&manifest_dir);

        // Create a manifest with wrong checksum using a unique version
        // All 6 platform assets required by ReleaseManifest schema
        let dummy_asset = serde_json::json!({
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        });
        let bad_checksum_manifest = serde_json::json!({
            "schema_version": "1.0.0",
            "version": "0.0.1-bad-checksum",
            "released": "2024-01-01",
            "url": "file:///tmp/nonexistent.tar.gz",
            "linux_x86_64": dummy_asset,
            "linux_arm64": dummy_asset,
            "macos_x86_64": dummy_asset,
            "macos_arm64": {
                "url": "file:///Users/apple/Documents/Wordsworth/tests/fixtures/archives/lipogram-1.0.0-macos-arm64.tar.gz",
                "platform": "macos",
                "arch": "arm64",
                "checksum": "0000000000000000000000000000000000000000000000000000000000000000",
                "size": 516
            },
            "windows_x86_64": dummy_asset,
            "windows_arm64": dummy_asset
        });
        let manifest_path = manifest_dir.join("bad-checksum-0.0.1.json");
        std::fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&bad_checksum_manifest).unwrap(),
        )
        .unwrap();

        let source = FileSource { manifest_dir };
        let config = InstallConfig {
            install_dir: install_dir.clone(),
            channel: Channel::Stable,
            yes: true,
            allow_file_scheme: true,
        };
        let installer = ComponentInstaller::new(&source, config);

        let result =
            futures::executor::block_on(installer.install("lipogram", "0.0.1-bad-checksum"));
        assert!(
            result.is_err(),
            "Install with mismatched checksum should fail"
        );
        match result.unwrap_err() {
            InstallError::ChecksumMismatch { expected, actual } => {
                assert_eq!(
                    expected,
                    "0000000000000000000000000000000000000000000000000000000000000000"
                );
                assert_ne!(actual, expected);
            }
            e => panic!("Expected ChecksumMismatch error, got {e:?}"),
        }

        // Clean up
        let _ = std::fs::remove_file(&manifest_path);
    }
}
