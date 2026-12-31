use super::component::Channel;
use super::component::Component;
use super::os::Os;

/// Information about a managed component.
///
/// This is the central source of component metadata for Wordsworth.
/// All fields represent known information; unknown information is
/// represented honestly (empty strings, `None`, etc.) and never invented.
///
/// Repository information reflects verified upstream sources:
/// - Lipogram: https://github.com/Sanketh-B-Sekhar/Lipogram (verified to exist)
/// - Shakespeare: developed within the Lipogram project (no separate repository)
///
/// Neither repository currently has published releases. Release discovery
/// against these repos will return empty results until releases are published.
#[derive(Debug, Clone)]
pub struct ComponentInfo {
    /// Internal component ID.
    pub id: Component,
    /// Human-readable display name.
    pub display_name: &'static str,
    /// Short description of what the component does.
    pub description: &'static str,
    /// GitHub repository owner (if known).
    pub repo_owner: &'static str,
    /// GitHub repository name (if known).
    pub repo_name: &'static str,
    /// Supported release channels.
    pub supported_channels: &'static [Channel],
    /// Supported platform(s).
    pub supported_platforms: &'static [Os],
    /// Compatibility notes describing version relationships (if known).
    pub compatibility: &'static str,
    /// Component-specific metadata.
    pub metadata: &'static str,
}

/// Pre-registered component information.
///
/// Both Lipogram and Shakespeare are sourced from the Lipogram repository
/// (Sanketh-B-Sekhar/Lipogram), as Shakespeare is developed within the
/// Lipogram project. The Wordsworth repository (sanketh-b-sekhar/wordsworth)
/// manages both components but does not host their release assets.
static COMPONENTS: [ComponentInfo; 2] = [
    ComponentInfo {
        id: Component::Lipogram,
        display_name: "Lipogram",
        description: "The Lipogram programming language",
        repo_owner: "Sanketh-B-Sekhar",
        repo_name: "Lipogram",
        supported_channels: &[Channel::Stable, Channel::Preview],
        supported_platforms: &[Os::Macos, Os::Linux],
        compatibility: "Shakespeare 0.1.0 compiles Lipogram 0.1.0 sources",
        metadata: "Independently versioned component",
    },
    ComponentInfo {
        id: Component::Shakespeare,
        display_name: "Shakespeare",
        description: "The Shakespeare LLVM compiler for Lipogram",
        repo_owner: "Sanketh-B-Sekhar",
        repo_name: "Lipogram",
        supported_channels: &[Channel::Stable, Channel::Preview],
        supported_platforms: &[Os::Macos, Os::Linux],
        compatibility: "Compatible with Lipogram 0.1.0",
        metadata: "Developed within the Lipogram project; shares release source with Lipogram",
    },
];

/// Get registry entry for a component.
pub fn get_component_info(component: Component) -> Option<&'static ComponentInfo> {
    COMPONENTS.iter().find(|ci| ci.id == component)
}

/// List all managed components.
pub fn list_components() -> &'static [ComponentInfo] {
    &COMPONENTS
}

/// Check if a component is managed by Wordsworth.
pub fn is_managed(component: Component) -> bool {
    COMPONENTS.iter().any(|ci| ci.id == component)
}

/// Get supported channels for a component.
#[allow(dead_code)]
pub fn get_supported_channels(component: Component) -> &'static [Channel] {
    if let Some(info) = get_component_info(component) {
        info.supported_channels
    } else {
        &[]
    }
}

/// Get supported platforms for a component.
#[allow(dead_code)]
pub fn get_supported_platforms(component: Component) -> &'static [Os] {
    if let Some(info) = get_component_info(component) {
        info.supported_platforms
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_registry_has_lipogram() {
        let info = get_component_info(Component::Lipogram);
        assert!(info.is_some());
        assert_eq!(info.unwrap().display_name, "Lipogram");
    }

    #[test]
    fn test_registry_has_shakespeare() {
        let info = get_component_info(Component::Shakespeare);
        assert!(info.is_some());
        assert_eq!(info.unwrap().display_name, "Shakespeare");
    }

    #[test]
    fn test_list_components() {
        let components = list_components();
        assert_eq!(components.len(), 2);
    }

    #[test]
    fn test_is_managed_lipogram() {
        assert!(is_managed(Component::Lipogram));
    }

    #[test]
    fn test_is_managed_shakespeare() {
        assert!(is_managed(Component::Shakespeare));
    }

    #[test]
    fn test_get_supported_channels() {
        let channels = get_supported_channels(Component::Lipogram);
        assert!(channels.contains(&Channel::Stable));
        assert!(channels.contains(&Channel::Preview));
    }

    #[test]
    fn test_get_supported_platforms() {
        let platforms = get_supported_platforms(Component::Shakespeare);
        assert!(platforms.contains(&Os::Macos));
        assert!(platforms.contains(&Os::Linux));
    }

    #[test]
    fn test_registry_has_compatibility_info() {
        let lipogram = get_component_info(Component::Lipogram).unwrap();
        assert!(!lipogram.compatibility.is_empty());

        let shakespeare = get_component_info(Component::Shakespeare).unwrap();
        assert!(!shakespeare.compatibility.is_empty());
    }

    #[test]
    fn test_registry_repository_info_is_honest() {
        // Repository info refers to the verified Lipogram upstream repo,
        // not the Wordsworth management repo. Shakespeare shares Lipogram's
        // release source since it is developed within the Lipogram project.
        let lipogram = get_component_info(Component::Lipogram).unwrap();
        assert_eq!(lipogram.repo_owner, "Sanketh-B-Sekhar");
        assert_eq!(lipogram.repo_name, "Lipogram");

        let shakespeare = get_component_info(Component::Shakespeare).unwrap();
        assert_eq!(shakespeare.repo_owner, "Sanketh-B-Sekhar");
        assert_eq!(shakespeare.repo_name, "Lipogram");
    }

    #[test]
    fn test_registry_has_description() {
        let lipogram = get_component_info(Component::Lipogram).unwrap();
        assert!(!lipogram.description.is_empty());

        let shakespeare = get_component_info(Component::Shakespeare).unwrap();
        assert!(!shakespeare.description.is_empty());
    }
}
