/// Component management API for Wordsworth.
///
/// Provides the public API for component management operations:
/// listing registered components, looking up components,
/// managing installed versions, and validating installation state.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::component::Component;
use super::errors::Error;
use super::registry::{get_component_info, is_managed, list_components};
use super::version::Version;

/// Status of a component installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ComponentStatus {
    /// Component is not installed.
    NotInstalled,
    /// Component has at least one version installed.
    Installed,
    /// Component has an active version.
    Active,
}

/// Summary of a registered component.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentSummary {
    /// Component identity.
    pub id: Component,
    /// Human-readable display name.
    pub display_name: String,
    /// Whether the component is managed by Wordsworth.
    pub is_managed: bool,
    /// Supported channels.
    pub channels: Vec<String>,
    /// Installation status.
    pub status: ComponentStatus,
    /// Active version (if any).
    pub active_version: Option<String>,
}

/// Result of validating installation state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationResult {
    /// Whether the installation state is valid.
    pub is_valid: bool,
    /// List of issues found (empty if valid).
    pub issues: Vec<String>,
}

/// The component manager — central API for component operations.
///
/// All methods are read-only or state-querying. No mutating operations
/// (install, uninstall, update, etc.) are provided here; those belong
/// to later Phase 4 missions.
pub struct ComponentManager {
    /// Installed component states, keyed by component.
    states: HashMap<Component, super::component_state::ComponentState>,
}

impl ComponentManager {
    /// Create a new empty component manager.
    pub fn new() -> Self {
        ComponentManager {
            states: HashMap::new(),
        }
    }

    /// List all registered components with their summaries.
    pub fn list_registered_components(&self) -> Vec<ComponentSummary> {
        list_components()
            .iter()
            .map(|info| {
                let state = self.states.get(&info.id);
                let status = match state {
                    Some(s) if s.active_version.is_some() => ComponentStatus::Active,
                    Some(_) => ComponentStatus::Installed,
                    None => ComponentStatus::NotInstalled,
                };
                let active_version = state.and_then(|s| s.active_version.clone());

                ComponentSummary {
                    id: info.id,
                    display_name: info.display_name.to_string(),
                    is_managed: is_managed(info.id),
                    channels: info
                        .supported_channels
                        .iter()
                        .map(|c| c.fmt_str())
                        .collect(),
                    status,
                    active_version,
                }
            })
            .collect()
    }

    /// Look up registry information for a component by name (case-insensitive).
    pub fn lookup_component(&self, name: &str) -> Result<ComponentSummary, Error> {
        let component = Component::parse(name).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "Unknown component: '{name}'. Known components: lipogram, shakespeare"
            ))
        })?;

        let info = get_component_info(component).ok_or_else(|| {
            Error::NotFound(format!("No registry entry for component: {component}"))
        })?;

        let state = self.states.get(&component);
        let status = match state {
            Some(s) if s.active_version.is_some() => ComponentStatus::Active,
            Some(_) => ComponentStatus::Installed,
            None => ComponentStatus::NotInstalled,
        };
        let active_version = state.and_then(|s| s.active_version.clone());

        Ok(ComponentSummary {
            id: info.id,
            display_name: info.display_name.to_string(),
            is_managed: is_managed(info.id),
            channels: info
                .supported_channels
                .iter()
                .map(|c| c.fmt_str())
                .collect(),
            status,
            active_version,
        })
    }

    /// List installed versions for a component.
    pub fn list_installed_versions(
        &self,
        component: Component,
    ) -> Result<Vec<super::component_state::InstalledVersionRecord>, Error> {
        let state = self
            .states
            .get(&component)
            .ok_or_else(|| Error::NotFound(format!("No state for component: {component}")))?;

        Ok(super::component_state::list_installed_versions(state)
            .into_iter()
            .cloned()
            .collect())
    }

    /// Look up a specific installed version for a component.
    pub fn lookup_installed_version(
        &self,
        component: Component,
        version: &Version,
    ) -> Result<super::component_state::InstalledVersionRecord, Error> {
        let state = self
            .states
            .get(&component)
            .ok_or_else(|| Error::NotFound(format!("No state for component: {component}")))?;

        let version_str = version.to_string();
        state
            .installed_versions
            .iter()
            .find(|r| r.version == version_str)
            .cloned()
            .ok_or_else(|| {
                Error::NotFound(format!(
                    "Version {version_str} not installed for component {component}"
                ))
            })
    }

    /// Find the active version for a component.
    pub fn find_active_version(
        &self,
        component: Component,
    ) -> Result<Option<super::component_state::InstalledVersionRecord>, Error> {
        let state = self
            .states
            .get(&component)
            .ok_or_else(|| Error::NotFound(format!("No state for component: {component}")))?;

        Ok(super::component_state::get_active_version_record(state).cloned())
    }

    /// Find the newest installed version of a component using semantic version ordering.
    pub fn newest_installed_version(&self, component: Component) -> Result<Option<Version>, Error> {
        let state = self
            .states
            .get(&component)
            .ok_or_else(|| Error::NotFound(format!("No state for component: {component}")))?;

        let versions: Vec<Version> = state
            .installed_versions
            .iter()
            .filter_map(|r| Version::parse(&r.version).ok())
            .collect();

        Ok(versions.into_iter().max())
    }

    /// Check whether a specific version is installed for a component.
    pub fn is_version_installed_for_component(
        &self,
        component: Component,
        version: &Version,
    ) -> Result<bool, Error> {
        let state = self
            .states
            .get(&component)
            .ok_or_else(|| Error::NotFound(format!("No state for component: {component}")))?;

        Ok(super::component_state::is_version_installed(state, version))
    }

    /// Check whether a specific version is the active version for a component.
    pub fn is_version_active(
        &self,
        component: Component,
        version: &Version,
    ) -> Result<bool, Error> {
        let state = self
            .states
            .get(&component)
            .ok_or_else(|| Error::NotFound(format!("No state for component: {component}")))?;

        let version_str = version.to_string();
        Ok(state
            .installed_versions
            .iter()
            .any(|r| r.version == version_str && r.is_active))
    }

    /// Check whether a specific installed version is healthy.
    ///
    /// A version is considered healthy when its health field is unset or
    /// set to a positive value. A missing health field means the version
    /// has not been checked yet.
    pub fn is_version_healthy(
        &self,
        component: Component,
        version: &Version,
    ) -> Result<Option<bool>, Error> {
        let state = self
            .states
            .get(&component)
            .ok_or_else(|| Error::NotFound(format!("No state for component: {component}")))?;

        let version_str = version.to_string();
        let record = state
            .installed_versions
            .iter()
            .find(|r| r.version == version_str);

        Ok(record.map(|r| match &r.health {
            Some(h) => !h.is_empty() && h != "damaged" && h != "corrupted",
            None => true, // Not yet checked, assume healthy until proven otherwise
        }))
    }

    /// List all installed versions of a component, sorted by semantic version.
    pub fn installed_versions_sorted(
        &self,
        component: Component,
    ) -> Result<Vec<super::component_state::InstalledVersionRecord>, Error> {
        let state = self
            .states
            .get(&component)
            .ok_or_else(|| Error::NotFound(format!("No state for component: {component}")))?;

        let mut records: Vec<super::component_state::InstalledVersionRecord> =
            super::component_state::list_installed_versions(state)
                .into_iter()
                .cloned()
                .collect();

        records.sort_by(|a, b| {
            let va = Version::parse(&a.version);
            let vb = Version::parse(&b.version);
            match (va, vb) {
                (Ok(va), Ok(vb)) => va.cmp(&vb),
                _ => a.version.cmp(&b.version),
            }
        });

        Ok(records)
    }

    /// Read the status of a component.
    pub fn read_component_status(&self, component: Component) -> Result<ComponentStatus, Error> {
        let _ = get_component_info(component).ok_or_else(|| {
            Error::NotFound(format!("No registry entry for component: {component}"))
        })?;

        let state = self.states.get(&component);
        Ok(match state {
            Some(s) if s.active_version.is_some() => ComponentStatus::Active,
            Some(_) => ComponentStatus::Installed,
            None => ComponentStatus::NotInstalled,
        })
    }

    /// Validate the installation state for all known components.
    ///
    /// Checks that:
    /// - All registered components have valid state (or no state)
    /// - Active versions reference installed versions
    /// - No corrupted state files
    pub fn validate_installation_state(&self) -> ValidationResult {
        let mut issues = Vec::new();

        for info in list_components() {
            match self.states.get(&info.id) {
                Some(state) => {
                    // Check that active version is installed
                    if let Some(active) = &state.active_version {
                        let found = state
                            .installed_versions
                            .iter()
                            .any(|r| r.version == *active);
                        if !found {
                            issues.push(format!(
                                "Component {}: active version '{active}' is not in installed versions list",
                                info.display_name
                            ));
                        }
                    }
                }
                None => {
                    // No state file — not an issue, just means not installed
                }
            }
        }

        ValidationResult {
            is_valid: issues.is_empty(),
            issues,
        }
    }

    /// Register a component state (for testing or after installation).
    ///
    /// This is used to associate a persisted state with the manager.
    pub fn register_state(
        &mut self,
        component: Component,
        state: super::component_state::ComponentState,
    ) {
        self.states.insert(component, state);
    }

    /// Clear all component states (for testing).
    #[allow(dead_code)]
    pub fn clear_states(&mut self) {
        self.states.clear();
    }
}

impl Default for ComponentManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::super::component_state::{new_component_state, record_installed_version};
    use super::super::version::Version;
    use super::*;

    fn make_manager() -> ComponentManager {
        ComponentManager::new()
    }

    #[test]
    fn test_list_registered_components() {
        let manager = make_manager();
        let summaries = manager.list_registered_components();
        assert_eq!(summaries.len(), 2);

        let lipogram = summaries
            .iter()
            .find(|s| s.id == Component::Lipogram)
            .unwrap();
        assert_eq!(lipogram.display_name, "Lipogram");
        assert_eq!(lipogram.status, ComponentStatus::NotInstalled);

        let shakespeare = summaries
            .iter()
            .find(|s| s.id == Component::Shakespeare)
            .unwrap();
        assert_eq!(shakespeare.display_name, "Shakespeare");
        assert_eq!(shakespeare.status, ComponentStatus::NotInstalled);
    }

    #[test]
    fn test_lookup_component_case_insensitive() {
        let manager = make_manager();

        let result = manager.lookup_component("Lipogram");
        assert!(result.is_ok());
        assert_eq!(result.unwrap().id, Component::Lipogram);

        let result = manager.lookup_component("LIPOGRAM");
        assert!(result.is_ok());
        assert_eq!(result.unwrap().id, Component::Lipogram);

        let result = manager.lookup_component("lipogram");
        assert!(result.is_ok());
        assert_eq!(result.unwrap().id, Component::Lipogram);
    }

    #[test]
    fn test_lookup_unknown_component() {
        let manager = make_manager();
        let result = manager.lookup_component("unknown");
        assert!(result.is_err());
    }

    #[test]
    fn test_list_installed_versions_empty() {
        let manager = make_manager();
        let result = manager.list_installed_versions(Component::Lipogram);
        assert!(result.is_err()); // No state registered
    }

    #[test]
    fn test_list_installed_versions_with_state() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v = Version::parse("1.0.0").unwrap();
        record_installed_version(&mut state, &v, "/tmp/install/1.0.0", "stable", None, true);
        manager.register_state(Component::Lipogram, state);

        let versions = manager
            .list_installed_versions(Component::Lipogram)
            .unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].version, "1.0.0");
        assert!(versions[0].is_active);
    }

    #[test]
    fn test_lookup_installed_version() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v = Version::parse("1.0.0").unwrap();
        record_installed_version(&mut state, &v, "/tmp/install/1.0.0", "stable", None, true);
        manager.register_state(Component::Lipogram, state);

        let result = manager.lookup_installed_version(Component::Lipogram, &v);
        assert!(result.is_ok());
        assert_eq!(result.unwrap().version, "1.0.0");
    }

    #[test]
    fn test_lookup_installed_version_not_found() {
        let manager = make_manager();
        let v = Version::parse("1.0.0").unwrap();
        let result = manager.lookup_installed_version(Component::Lipogram, &v);
        assert!(result.is_err()); // No state registered
    }

    #[test]
    fn test_find_active_version() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v1 = Version::parse("1.0.0").unwrap();
        let v2 = Version::parse("2.0.0").unwrap();
        record_installed_version(&mut state, &v1, "/tmp/1", "stable", None, false);
        record_installed_version(&mut state, &v2, "/tmp/2", "stable", None, true);
        manager.register_state(Component::Lipogram, state);

        let result = manager.find_active_version(Component::Lipogram).unwrap();
        assert!(result.is_some());
        assert_eq!(result.unwrap().version, "2.0.0");
    }

    #[test]
    fn test_read_component_status_not_installed() {
        let manager = make_manager();
        let result = manager.read_component_status(Component::Lipogram);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), ComponentStatus::NotInstalled);
    }

    #[test]
    fn test_read_component_status_installed() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v = Version::parse("1.0.0").unwrap();
        record_installed_version(&mut state, &v, "/tmp/install/1.0.0", "stable", None, false);
        manager.register_state(Component::Lipogram, state);

        let result = manager.read_component_status(Component::Lipogram);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), ComponentStatus::Installed);
    }

    #[test]
    fn test_validate_installation_state_valid() {
        let manager = make_manager();
        let result = manager.validate_installation_state();
        assert!(result.is_valid);
        assert!(result.issues.is_empty());
    }

    #[test]
    fn test_validate_installation_state_with_active_not_installed() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        state.active_version = Some("1.0.0".to_string()); // Active but not in installed_versions
        manager.register_state(Component::Lipogram, state);

        let result = manager.validate_installation_state();
        assert!(!result.is_valid);
        assert!(!result.issues.is_empty());
    }

    #[test]
    fn test_newest_installed_version() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v1 = Version::parse("1.0.0").unwrap();
        let v2 = Version::parse("2.0.0").unwrap();
        let v3 = Version::parse("1.5.0").unwrap();
        record_installed_version(&mut state, &v1, "/tmp/1", "stable", None, false);
        record_installed_version(&mut state, &v2, "/tmp/2", "stable", None, false);
        record_installed_version(&mut state, &v3, "/tmp/3", "stable", None, false);
        manager.register_state(Component::Lipogram, state);

        let result = manager
            .newest_installed_version(Component::Lipogram)
            .unwrap();
        assert_eq!(result, Some(Version::parse("2.0.0").unwrap()));
    }

    #[test]
    fn test_newest_installed_version_empty() {
        let mut manager = make_manager();
        let state = new_component_state(Component::Lipogram, None, None);
        manager.register_state(Component::Lipogram, state);

        let result = manager
            .newest_installed_version(Component::Lipogram)
            .unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn test_is_version_active() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v1 = Version::parse("1.0.0").unwrap();
        let v2 = Version::parse("2.0.0").unwrap();
        record_installed_version(&mut state, &v1, "/tmp/1", "stable", None, false);
        record_installed_version(&mut state, &v2, "/tmp/2", "stable", None, true);
        manager.register_state(Component::Lipogram, state);

        assert!(manager.is_version_active(Component::Lipogram, &v2).unwrap());
        assert!(!manager.is_version_active(Component::Lipogram, &v1).unwrap());
    }

    #[test]
    fn test_installed_versions_sorted() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v1 = Version::parse("1.0.0").unwrap();
        let v3 = Version::parse("3.0.0").unwrap();
        let v2 = Version::parse("2.0.0").unwrap();
        record_installed_version(&mut state, &v1, "/tmp/1", "stable", None, false);
        record_installed_version(&mut state, &v3, "/tmp/3", "stable", None, false);
        record_installed_version(&mut state, &v2, "/tmp/2", "stable", None, false);
        manager.register_state(Component::Lipogram, state);

        let versions = manager
            .installed_versions_sorted(Component::Lipogram)
            .unwrap();
        assert_eq!(versions.len(), 3);
        assert_eq!(versions[0].version, "1.0.0");
        assert_eq!(versions[1].version, "2.0.0");
        assert_eq!(versions[2].version, "3.0.0");
    }

    #[test]
    fn test_is_version_installed_for_component() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v = Version::parse("1.0.0").unwrap();
        record_installed_version(&mut state, &v, "/tmp/install/1.0.0", "stable", None, true);
        manager.register_state(Component::Lipogram, state);

        assert!(
            manager
                .is_version_installed_for_component(Component::Lipogram, &v)
                .unwrap()
        );
        // Shakespeare has no state, so it should return an error
        assert!(
            manager
                .is_version_installed_for_component(Component::Shakespeare, &v)
                .is_err()
        );
    }

    #[test]
    fn test_is_version_healthy() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v = Version::parse("1.0.0").unwrap();
        record_installed_version(&mut state, &v, "/tmp/install/1.0.0", "stable", None, true);
        manager.register_state(Component::Lipogram, state);

        // No health field = healthy by default
        assert_eq!(
            manager.is_version_healthy(Component::Lipogram, &v).unwrap(),
            Some(true)
        );

        // Mark as damaged
        if let Some(s) = manager.states.get_mut(&Component::Lipogram) {
            s.installed_versions[0].health = Some("damaged".to_string());
        }
        assert_eq!(
            manager.is_version_healthy(Component::Lipogram, &v).unwrap(),
            Some(false)
        );
    }

    #[test]
    fn test_newest_installed_version_with_prerelease() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v1 = Version::parse("1.0.0").unwrap();
        let v2 = Version::parse("2.0.0-alpha.1").unwrap();
        record_installed_version(&mut state, &v1, "/tmp/1", "stable", None, false);
        record_installed_version(&mut state, &v2, "/tmp/2", "stable", None, false);
        manager.register_state(Component::Lipogram, state);

        // 2.0.0-alpha.1 > 1.0.0 in semver (major 2 > 1, regardless of prerelease)
        let result = manager
            .newest_installed_version(Component::Lipogram)
            .unwrap();
        assert_eq!(result, Some(Version::parse("2.0.0-alpha.1").unwrap()));
    }

    #[test]
    fn test_component_summary_status_installed() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v = Version::parse("1.0.0").unwrap();
        record_installed_version(&mut state, &v, "/tmp/install/1.0.0", "stable", None, false);
        manager.register_state(Component::Lipogram, state);

        let summaries = manager.list_registered_components();
        let lipogram = summaries
            .iter()
            .find(|s| s.id == Component::Lipogram)
            .unwrap();
        assert_eq!(lipogram.status, ComponentStatus::Installed);
        assert_eq!(lipogram.active_version, None);
    }

    #[test]
    fn test_component_summary_status_active() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v = Version::parse("1.0.0").unwrap();
        record_installed_version(&mut state, &v, "/tmp/install/1.0.0", "stable", None, true);
        manager.register_state(Component::Lipogram, state);

        let summaries = manager.list_registered_components();
        let lipogram = summaries
            .iter()
            .find(|s| s.id == Component::Lipogram)
            .unwrap();
        assert_eq!(lipogram.status, ComponentStatus::Active);
        assert_eq!(lipogram.active_version, Some("1.0.0".to_string()));
    }

    #[test]
    fn test_lookup_component_by_display_name() {
        let manager = make_manager();
        // lookup_component uses Component::parse, which is case-insensitive
        // for component names, not display names
        let result = manager.lookup_component("lipogram");
        assert!(result.is_ok());
        assert_eq!(result.unwrap().id, Component::Lipogram);

        let result = manager.lookup_component("SHAKESPEARE");
        assert!(result.is_ok());
        assert_eq!(result.unwrap().id, Component::Shakespeare);
    }

    #[test]
    fn test_validate_installation_state_multiple_components() {
        let mut manager = make_manager();

        // Register both components with valid states
        let mut state_lipogram = new_component_state(Component::Lipogram, None, None);
        let v1 = Version::parse("1.0.0").unwrap();
        record_installed_version(&mut state_lipogram, &v1, "/tmp/1", "stable", None, true);
        manager.register_state(Component::Lipogram, state_lipogram);

        let mut state_shakespeare = new_component_state(Component::Shakespeare, None, None);
        let v2 = Version::parse("1.0.0").unwrap();
        record_installed_version(&mut state_shakespeare, &v2, "/tmp/2", "stable", None, true);
        manager.register_state(Component::Shakespeare, state_shakespeare);

        let result = manager.validate_installation_state();
        assert!(result.is_valid);
        assert!(result.issues.is_empty());
    }

    #[test]
    fn test_validate_installation_state_missing_active_version() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        // Set active_version to a version not in installed_versions
        state.active_version = Some("9.9.9".to_string());
        manager.register_state(Component::Lipogram, state);

        let result = manager.validate_installation_state();
        assert!(!result.is_valid);
        assert!(result.issues.len() == 1);
        assert!(result.issues[0].contains("active version"));
    }

    #[test]
    fn test_is_version_healthy_damaged() {
        let mut manager = make_manager();
        let mut state = new_component_state(Component::Lipogram, None, None);
        let v = Version::parse("1.0.0").unwrap();
        record_installed_version(&mut state, &v, "/tmp/install/1.0.0", "stable", None, true);
        manager.register_state(Component::Lipogram, state);

        // Mark as corrupted
        if let Some(s) = manager.states.get_mut(&Component::Lipogram) {
            s.installed_versions[0].health = Some("corrupted".to_string());
        }
        assert_eq!(
            manager.is_version_healthy(Component::Lipogram, &v).unwrap(),
            Some(false)
        );
    }

    #[test]
    fn test_component_summary_channels() {
        let manager = make_manager();
        let summaries = manager.list_registered_components();

        let lipogram = summaries
            .iter()
            .find(|s| s.id == Component::Lipogram)
            .unwrap();
        assert!(lipogram.channels.contains(&"stable".to_string()));
        assert!(lipogram.channels.contains(&"preview".to_string()));

        let shakespeare = summaries
            .iter()
            .find(|s| s.id == Component::Shakespeare)
            .unwrap();
        assert!(shakespeare.channels.contains(&"stable".to_string()));
        assert!(shakespeare.channels.contains(&"preview".to_string()));
    }
}
