/// Installation state management for Wordsworth.
///
/// Persists installation state between runs to support crash recovery
/// and rollback. State is stored in a JSON file at a well-known location.
///
/// State transitions are explicit and validated. The state file is
/// atomically updated to prevent corruption on process interruption.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum InstallationState {
    /// No Lipogram/Shakespeare installed
    NotInstalled,
    /// Downloading release assets
    Downloading,
    /// Extracting archive into staging
    Extracting,
    /// Files staged, ready for activation
    Staging,
    /// Staging validated, ready for activation
    Prepared,
    /// Performing installation activation
    Activating,
    /// Installation active and verified
    Active,
    /// Installation failed
    Failed,
    /// Recovery needed from interrupted state
    RecoveryRequired,
}

/// Persisted state data stored in the JSON file.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PersistedState {
    /// Current installation state.
    pub state: InstallationState,
    /// Version of the installed Lipogram.
    pub lipogram_version: Option<String>,
    /// Version of the installed Shakespeare.
    pub shakespeare_version: Option<String>,
    /// Installation directory path.
    pub install_dir: Option<String>,
    /// Timestamp of last state update.
    pub last_update: Option<String>,
}

/// Load persisted installation state from disk.
pub fn load_state(state_path: &std::path::Path) -> Result<Option<PersistedState>, super::Error> {
    if !state_path.exists() {
        return Ok(None);
    }

    let content = std::fs::read_to_string(state_path)
        .map_err(|e| super::Error::State(format!("Failed to read state file: {e}")))?;
    let state: PersistedState = serde_json::from_str(&content)
        .map_err(|e| super::Error::State(format!("Failed to parse state file: {e}")))?;

    Ok(Some(state))
}

/// Persist installation state to disk atomically.
pub fn persist_state(
    state: &PersistedState,
    state_path: &std::path::Path,
) -> Result<(), super::Error> {
    // Write to a temp file first, then rename for atomicity
    let temp_path = state_path.with_extension("tmp");

    let json = serde_json::to_string(state)
        .map_err(|e| super::Error::Internal(format!("Failed to serialize state: {e}")))?;

    // Write temp file
    let mut temp_file = std::fs::File::create(&temp_path)
        .map_err(|e| super::Error::Internal(format!("Failed to create temp state file: {e}")))?;

    // Write JSON with a trailing newline
    if let Err(e) = std::io::Write::write_all(&mut temp_file, json.as_bytes()) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(super::Error::Internal(format!(
            "Failed to write state: {e}"
        )));
    }

    // Sync to disk
    temp_file.sync_all().map_err(|e| {
        let _ = std::fs::remove_file(&temp_path);
        super::Error::Internal(format!("Failed to sync state file: {}", e))
    })?;

    // Atomic rename
    std::fs::rename(&temp_path, state_path).map_err(|e| {
        let _ = std::fs::remove_file(&temp_path);
        super::Error::Internal(format!("Failed to rename state file: {}", e))
    })?;

    Ok(())
}

/// Transition to a new state, validating that the transition is allowed.
pub fn transition_state(
    current: &InstallationState,
    target: InstallationState,
) -> Result<(), super::Error> {
    // Define valid state transitions
    static VALID_TRANSITIONS: &[(&InstallationState, &InstallationState)] = &[
        (
            &InstallationState::NotInstalled,
            &InstallationState::Downloading,
        ),
        (
            &InstallationState::Downloading,
            &InstallationState::Extracting,
        ),
        (&InstallationState::Extracting, &InstallationState::Staging),
        (&InstallationState::Staging, &InstallationState::Prepared),
        (&InstallationState::Prepared, &InstallationState::Activating),
        (&InstallationState::Activating, &InstallationState::Active),
        (
            &InstallationState::Active,
            &InstallationState::RecoveryRequired,
        ),
        (
            &InstallationState::Failed,
            &InstallationState::RecoveryRequired,
        ),
    ];

    // Check if the transition is valid
    if VALID_TRANSITIONS
        .iter()
        .any(|(from, to)| **from == *current && **to == target)
    {
        Ok(())
    } else {
        Err(super::Error::State(format!(
            "Invalid state transition from {:?} to {:?}",
            current, target
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_state_persistence() {
        let temp_dir = std::env::temp_dir().join("wordsworth_state_test");
        let _ = std::fs::create_dir_all(&temp_dir);
        let state_path = temp_dir.join("state.json");

        let persisted = PersistedState {
            state: InstallationState::NotInstalled,
            lipogram_version: None,
            shakespeare_version: None,
            install_dir: None,
            last_update: None,
        };

        let result = persist_state(&persisted, &state_path);
        assert!(result.is_ok(), "Persist state should succeed");

        let loaded = load_state(&state_path);
        assert!(loaded.is_ok(), "Load state should succeed");
        let loaded = loaded.unwrap();
        assert!(loaded.is_some(), "Should have loaded state");
        let loaded = loaded.unwrap();
        assert_eq!(loaded.state, InstallationState::NotInstalled);
    }

    #[test]
    fn test_load_nonexistent_state() {
        let path = std::path::Path::new("/tmp/wordsworth_nonexistent_state.json");
        let result = load_state(path);
        assert!(result.is_ok());
        assert!(result.unwrap().is_none());
    }

    #[test]
    fn test_valid_transitions() {
        let result = transition_state(
            &InstallationState::NotInstalled,
            InstallationState::Downloading,
        );
        assert!(result.is_ok());

        let result = transition_state(
            &InstallationState::Downloading,
            InstallationState::Extracting,
        );
        assert!(result.is_ok());

        let result = transition_state(&InstallationState::Active, InstallationState::NotInstalled);
        assert!(result.is_err());
    }
}
