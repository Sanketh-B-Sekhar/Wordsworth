/// Persistent component state for Wordsworth.
///
/// Manages installation state for individual components with atomic writes,
/// safe loading, schema versioning, and corruption recovery.
///
/// Integrates with the existing `installation_state` persistence infrastructure.
use serde::{Deserialize, Serialize};
use std::path::Path;

use super::component::Component;
use super::errors::Error;
use super::version::Version;

/// Schema version for the component state file format.
///
/// Increment this when the state file structure changes.
/// Older state files will be treated as corrupted if they don't match.
pub const STATE_SCHEMA_VERSION: &str = "1.0.0";

/// Persistent state for a single component installation.
///
/// Tracks which versions are installed, which is active, and health status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentState {
    /// Schema version of this state file.
    pub schema_version: String,
    /// Component identity.
    pub component: Component,
    /// All installed versions (version string -> installation directory).
    pub installed_versions: Vec<InstalledVersionRecord>,
    /// The currently active version (if any).
    pub active_version: Option<String>,
    /// Installation directory root for this component.
    pub install_dir: Option<String>,
    /// Release channel this component tracks.
    pub channel: Option<String>,
    /// Last known health check result.
    pub health: Option<String>,
    /// Timestamp of last state update.
    pub last_update: Option<String>,
}

/// Record of a single installed version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstalledVersionRecord {
    /// Version string.
    pub version: String,
    /// Installation directory for this version.
    pub install_dir: String,
    /// Release channel.
    pub channel: String,
    /// Whether this version is the active one.
    pub is_active: bool,
    /// Platform/architecture identifier.
    pub platform: Option<String>,
    /// Health status of this installation.
    pub health: Option<String>,
}

/// Load component state from disk.
///
/// Returns `Ok(None)` if no state file exists (missing state).
/// Returns `Ok(Some(state))` if the state file is valid.
/// Returns `Err` if the state file exists but is corrupted or unreadable.
///
/// Corrupted state is not deleted — the error is returned to the caller.
pub fn load_component_state(state_path: &Path) -> Result<Option<ComponentState>, Error> {
    if !state_path.exists() {
        return Ok(None);
    }

    let content = std::fs::read_to_string(state_path)
        .map_err(|e| Error::State(format!("Failed to read component state file: {e}")))?;

    // Try to parse as JSON
    let state: ComponentState = serde_json::from_str(&content).map_err(|e| {
        Error::State(format!(
            "Failed to parse component state file (corrupted?): {e}"
        ))
    })?;

    // Validate schema version
    if state.schema_version != STATE_SCHEMA_VERSION {
        return Err(Error::State(format!(
            "Unsupported component state schema version: {} (expected {})",
            state.schema_version, STATE_SCHEMA_VERSION
        )));
    }

    Ok(Some(state))
}

/// Persist component state to disk atomically.
///
/// Uses write-to-temp-then-rename for crash safety.
pub fn persist_component_state(state: &ComponentState, state_path: &Path) -> Result<(), Error> {
    let mut state_to_save = state.clone();
    state_to_save.schema_version = STATE_SCHEMA_VERSION.to_string();
    state_to_save.last_update = Some(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs().to_string())
            .unwrap_or_default(),
    );

    let json = serde_json::to_string_pretty(&state_to_save)
        .map_err(|e| Error::State(format!("Failed to serialize component state: {e}")))?;

    // Write to temp file first, then rename for atomicity
    let temp_path = state_path.with_extension("tmp");
    let mut temp_file = std::fs::File::create(&temp_path)
        .map_err(|e| Error::State(format!("Failed to create temp state file: {e}")))?;

    use std::io::Write;
    if let Err(e) = temp_file.write_all(json.as_bytes()) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(Error::State(format!(
            "Failed to write component state: {e}"
        )));
    }

    temp_file.sync_all().map_err(|e| {
        let _ = std::fs::remove_file(&temp_path);
        Error::State(format!("Failed to sync component state file: {e}"))
    })?;

    std::fs::rename(&temp_path, state_path).map_err(|e| {
        let _ = std::fs::remove_file(&temp_path);
        Error::State(format!("Failed to rename component state file: {e}"))
    })?;

    Ok(())
}

/// Create a new empty component state for a component.
pub fn new_component_state(
    component: Component,
    install_dir: Option<String>,
    channel: Option<String>,
) -> ComponentState {
    ComponentState {
        schema_version: STATE_SCHEMA_VERSION.to_string(),
        component,
        installed_versions: Vec::new(),
        active_version: None,
        install_dir,
        channel,
        health: None,
        last_update: None,
    }
}

/// Add an installed version record to the state.
pub fn record_installed_version(
    state: &mut ComponentState,
    version: &Version,
    install_dir: &str,
    channel: &str,
    platform: Option<&str>,
    is_active: bool,
) {
    let version_str = version.to_string();

    // If this is the active version, deactivate all others
    if is_active {
        for record in &mut state.installed_versions {
            record.is_active = false;
        }
        state.active_version = Some(version_str.clone());
    }

    // Remove any existing record for this version
    state
        .installed_versions
        .retain(|r| r.version != version_str);

    state.installed_versions.push(InstalledVersionRecord {
        version: version_str,
        install_dir: install_dir.to_string(),
        channel: channel.to_string(),
        is_active,
        platform: platform.map(|p| p.to_string()),
        health: None,
    });
}

/// Set the active version.
pub fn set_active_version(state: &mut ComponentState, version: &Version) -> Result<(), Error> {
    let version_str = version.to_string();

    // Verify the version is installed
    if !state
        .installed_versions
        .iter()
        .any(|r| r.version == version_str)
    {
        return Err(Error::NotFound(format!(
            "Version {version_str} is not installed for component {}",
            state.component
        )));
    }

    for record in &mut state.installed_versions {
        record.is_active = record.version == version_str;
    }
    state.active_version = Some(version_str);

    Ok(())
}

/// Get the active version record, if any.
pub fn get_active_version_record(state: &ComponentState) -> Option<&InstalledVersionRecord> {
    state.installed_versions.iter().find(|r| r.is_active)
}

/// Check if a version is installed.
pub fn is_version_installed(state: &ComponentState, version: &Version) -> bool {
    state
        .installed_versions
        .iter()
        .any(|r| r.version == version.to_string())
}

/// List all installed versions.
pub fn list_installed_versions(state: &ComponentState) -> Vec<&InstalledVersionRecord> {
    state.installed_versions.iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn test_new_component_state() {
        let state = new_component_state(
            Component::Lipogram,
            Some("/tmp/install".to_string()),
            Some("stable".to_string()),
        );
        assert_eq!(state.component, Component::Lipogram);
        assert_eq!(state.schema_version, STATE_SCHEMA_VERSION);
        assert!(state.installed_versions.is_empty());
        assert!(state.active_version.is_none());
        assert_eq!(state.install_dir, Some("/tmp/install".to_string()));
        assert_eq!(state.channel, Some("stable".to_string()));
    }

    #[test]
    fn test_record_installed_version() {
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v = Version::parse("1.0.0").unwrap();

        record_installed_version(
            &mut state,
            &v,
            "/tmp/install/1.0.0",
            "stable",
            Some("darwin-arm64"),
            true,
        );

        assert!(is_version_installed(&state, &v));
        assert_eq!(state.active_version, Some("1.0.0".to_string()));
        assert!(state.installed_versions[0].is_active);
    }

    #[test]
    fn test_record_second_version_deactivates_first() {
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v1 = Version::parse("1.0.0").unwrap();
        let v2 = Version::parse("2.0.0").unwrap();

        record_installed_version(&mut state, &v1, "/tmp/install/1.0.0", "stable", None, true);
        assert!(state.installed_versions[0].is_active);

        record_installed_version(&mut state, &v2, "/tmp/install/2.0.0", "stable", None, true);

        // First version should no longer be active
        assert!(!state.installed_versions[0].is_active);
        // Second version should be active
        assert!(state.installed_versions[1].is_active);
        assert_eq!(state.active_version, Some("2.0.0".to_string()));
    }

    #[test]
    fn test_set_active_version() {
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v1 = Version::parse("1.0.0").unwrap();
        let v2 = Version::parse("2.0.0").unwrap();

        record_installed_version(&mut state, &v1, "/tmp/1", "stable", None, false);
        record_installed_version(&mut state, &v2, "/tmp/2", "stable", None, false);

        set_active_version(&mut state, &v1).unwrap();
        assert_eq!(state.active_version, Some("1.0.0".to_string()));
        assert!(state.installed_versions[0].is_active);
        assert!(!state.installed_versions[1].is_active);
    }

    #[test]
    fn test_set_active_version_not_installed() {
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v = Version::parse("1.0.0").unwrap();

        let result = set_active_version(&mut state, &v);
        assert!(result.is_err());
    }

    #[test]
    fn test_load_nonexistent_state() {
        let path = Path::new("/tmp/wordsworth_component_nonexistent_state.json");
        let result = load_component_state(path);
        assert!(result.is_ok());
        assert!(result.unwrap().is_none());
    }

    #[test]
    fn test_persist_and_load_state() {
        let temp_dir = env::temp_dir().join("wordsworth_component_state_test");
        let _ = std::fs::create_dir_all(&temp_dir);
        let state_path = temp_dir.join("component_state.json");

        let mut state = new_component_state(
            Component::Shakespeare,
            Some("/tmp/install".to_string()),
            Some("preview".to_string()),
        );
        let v = Version::parse("0.1.0").unwrap();
        record_installed_version(
            &mut state,
            &v,
            "/tmp/install/0.1.0",
            "preview",
            Some("darwin-arm64"),
            true,
        );

        // Persist
        let result = persist_component_state(&state, &state_path);
        assert!(result.is_ok(), "Persist should succeed: {result:?}");

        // Load
        let loaded = load_component_state(&state_path);
        assert!(loaded.is_ok(), "Load should succeed: {loaded:?}");
        let loaded = loaded.unwrap().unwrap();
        assert_eq!(loaded.component, Component::Shakespeare);
        assert_eq!(loaded.schema_version, STATE_SCHEMA_VERSION);
        assert_eq!(loaded.active_version, Some("0.1.0".to_string()));
        assert_eq!(loaded.installed_versions.len(), 1);
        assert!(loaded.installed_versions[0].is_active);
    }

    #[test]
    fn test_corrupted_state_is_error() {
        let temp_dir = env::temp_dir().join("wordsworth_component_corrupt_test");
        let _ = std::fs::create_dir_all(&temp_dir);
        let state_path = temp_dir.join("corrupt_state.json");

        // Write invalid JSON
        std::fs::write(&state_path, "this is not json").unwrap();

        let result = load_component_state(&state_path);
        assert!(result.is_err(), "Corrupted state should be an error");

        // Corrupted state should NOT be deleted
        assert!(
            state_path.exists(),
            "Corrupted state file should still exist"
        );
    }

    #[test]
    fn test_wrong_schema_version_is_error() {
        let temp_dir = env::temp_dir().join("wordsworth_component_schema_test");
        let _ = std::fs::create_dir_all(&temp_dir);
        let state_path = temp_dir.join("wrong_schema.json");

        // Write valid JSON with wrong schema version
        let json = serde_json::to_string(&ComponentState {
            schema_version: "9.9.9".to_string(),
            component: Component::Lipogram,
            installed_versions: Vec::new(),
            active_version: None,
            install_dir: None,
            channel: None,
            health: None,
            last_update: None,
        })
        .unwrap();
        std::fs::write(&state_path, &json).unwrap();

        let result = load_component_state(&state_path);
        assert!(result.is_err(), "Wrong schema version should be an error");
    }
}
