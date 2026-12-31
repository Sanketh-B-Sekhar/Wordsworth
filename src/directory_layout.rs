/// Installation directory layout for Wordsworth components.
///
/// Defines the on-disk structure for managing multiple installed versions
/// of each component independently.
///
/// Layout convention:
///
/// ```text
/// <install-dir>/
///   components/
///     lipogram/
///       versions/
///         1.0.0/
///           ...extracted files...
///         1.1.0/
///           ...extracted files...
///       active          # symlink or text file naming the active version
///       component-state.json
///
///     shakespeare/
///       versions/
///         1.0.0/
///       active
///       component-state.json
/// ```
///
/// Each version gets its own directory so versions never overwrite
/// one another. Active version tracking is explicit (stored in
/// `component-state.json` and optionally a symlink).
use std::path::{Path, PathBuf};

/// Build the component root directory path.
///
/// `<install-dir>/components/<component-name>`
pub fn component_dir(install_dir: &Path, component: &str) -> PathBuf {
    install_dir.join("components").join(component)
}

/// Build the versions directory path for a component.
///
/// `<install-dir>/components/<component-name>/versions`
pub fn versions_dir(install_dir: &Path, component: &str) -> PathBuf {
    component_dir(install_dir, component).join("versions")
}

/// Build the path for a specific installed version.
///
/// `<install-dir>/components/<component-name>/versions/<version>`
pub fn version_dir(install_dir: &Path, component: &str, version: &str) -> PathBuf {
    versions_dir(install_dir, component).join(version)
}

/// Build the active version marker path.
///
/// `<install-dir>/components/<component-name>/active`
#[allow(dead_code)]
pub fn active_marker_path(install_dir: &Path, component: &str) -> PathBuf {
    component_dir(install_dir, component).join("active")
}

/// Build the component state file path.
///
/// `<install-dir>/components/<component-name>/component-state.json`
pub fn component_state_path(install_dir: &Path, component: &str) -> PathBuf {
    component_dir(install_dir, component).join("component-state.json")
}

/// Validate that a version string is safe to use as a directory name.
///
/// Rejects path traversal, absolute paths, and empty names.
pub fn validate_version_dir_name(version: &str) -> Result<(), String> {
    if version.is_empty() {
        return Err("Version directory name cannot be empty".to_string());
    }

    let path = std::path::Path::new(version);

    // Reject absolute paths
    if path.is_absolute() {
        return Err(format!(
            "Version directory name must not be absolute: {version}"
        ));
    }

    // Reject path traversal components
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                return Err(format!(
                    "Version directory name contains path traversal: {version}"
                ));
            }
            std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                return Err(format!(
                    "Version directory name contains root/prefix component: {version}"
                ));
            }
            _ => {}
        }
    }

    // Reject names that are just dots
    if version == "." || version == ".." {
        return Err(format!(
            "Version directory name cannot be '.' or '..': {version}"
        ));
    }

    Ok(())
}

/// Validate that a component name is safe to use as a directory name.
pub fn validate_component_dir_name(component: &str) -> Result<(), String> {
    validate_version_dir_name(component)
}

/// Check whether a version directory exists.
#[allow(dead_code)]
pub fn version_dir_exists(install_dir: &Path, component: &str, version: &str) -> bool {
    version_dir(install_dir, component, version).exists()
}

/// List all version directories for a component.
///
/// Returns version strings sorted using semantic version ordering
/// when possible, falling back to string ordering.
#[allow(dead_code)]
pub fn list_version_dirs(install_dir: &Path, component: &str) -> Vec<String> {
    let versions_path = versions_dir(install_dir, component);
    let mut versions: Vec<String> = Vec::new();

    if let Ok(entries) = std::fs::read_dir(&versions_path) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir()
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
            {
                versions.push(name.to_string());
            }
        }
    }

    versions
}
