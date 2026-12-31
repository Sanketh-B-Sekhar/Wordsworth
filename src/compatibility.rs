use super::component::Channel;
use super::os::{Arch, Os};
use super::version::Version as WordsworthVersion;
/// Compatibility resolution for Wordsworth releases.
///
/// Handles compatibility checking between Lipogram and Shakespeare versions,
/// including version constraint parsing and validation.
use serde::{Deserialize, Serialize};

/// A version constraint that can be applied to release versions.
///
/// Supports matching any version, exact versions, or minimum versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VersionConstraint {
    /// Any version matches.
    Any,
    /// Exact version must match.
    Exact(WordsworthVersion),
    /// Version must be at least this minimum.
    Minimum(WordsworthVersion),
}

impl VersionConstraint {
    /// Parse a constraint string into a VersionConstraint.
    ///
    /// Supported formats:
    /// - `"*"` matches any version
    /// - `"0.1.0"` exact version match
    /// - `">=0.1.0"` minimum version
    pub fn parse(constraint: &str) -> Result<Self, String> {
        let trimmed = constraint.trim();
        match trimmed {
            "*" => Ok(VersionConstraint::Any),
            s if s.starts_with(">=") => {
                let ver_str = &s[2..];
                let ver = WordsworthVersion::parse(ver_str)
                    .map_err(|e| format!("Invalid minimum version constraint: {e}"))?;
                Ok(VersionConstraint::Minimum(ver))
            }
            _ => {
                // Try to parse as an exact version
                let ver = WordsworthVersion::parse(trimmed)
                    .map_err(|e| format!("Invalid version constraint: {e}"))?;
                Ok(VersionConstraint::Exact(ver))
            }
        }
    }

    /// Check if a given version satisfies this constraint.
    pub fn matches(&self, version: &WordsworthVersion) -> bool {
        match self {
            VersionConstraint::Any => true,
            VersionConstraint::Exact(exact) => version == exact,
            VersionConstraint::Minimum(minimum) => version >= minimum,
        }
    }
}

impl std::fmt::Display for VersionConstraint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VersionConstraint::Any => write!(f, "*"),
            VersionConstraint::Exact(v) => write!(f, "={v}"),
            VersionConstraint::Minimum(v) => write!(f, ">={v}"),
        }
    }
}

/// A declaration of compatibility for a release.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompatibilityDeclaration {
    /// The Lipogram version requirement.
    pub lipogram_version: VersionConstraint,
    /// The Shakespeare version requirement.
    pub shakespeare_version: VersionConstraint,
}

impl CompatibilityDeclaration {
    /// Parse a compatibility declaration string.
    ///
    /// Format: `"lipogram-0.1.0/shakespeare-0.2.0"` or `"*"`
    pub fn parse(declaration: &str) -> Result<Self, String> {
        let trimmed = declaration.trim();
        if trimmed == "*" {
            return Ok(CompatibilityDeclaration {
                lipogram_version: VersionConstraint::Any,
                shakespeare_version: VersionConstraint::Any,
            });
        }

        // Expected format: "lipogram-X.Y.Z/shakespeare-A.B.C"
        let parts: Vec<&str> = trimmed.split('/').collect();
        if parts.len() != 2 {
            return Err(format!(
                "Invalid compatibility declaration format: {trimmed}"
            ));
        }

        // Strip component prefixes if present
        let lipogram_str = parts[0].strip_prefix("lipogram-").unwrap_or(parts[0]);
        let shakespeare_str = parts[1].strip_prefix("shakespeare-").unwrap_or(parts[1]);

        let lipogram = VersionConstraint::parse(lipogram_str)?;
        let shakespeare = VersionConstraint::parse(shakespeare_str)?;

        Ok(CompatibilityDeclaration {
            lipogram_version: lipogram,
            shakespeare_version: shakespeare,
        })
    }

    /// Check if a Lipogram/Shakespeare pair is compatible.
    pub fn is_compatible(
        &self,
        lipogram_version: &WordsworthVersion,
        shakespeare_version: &WordsworthVersion,
    ) -> bool {
        self.lipogram_version.matches(lipogram_version)
            && self.shakespeare_version.matches(shakespeare_version)
    }
}

/// Result of compatibility resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct CompatibilityResult {
    /// Whether the combination is compatible.
    pub compatible: bool,
    /// Reason if incompatible (empty if compatible).
    pub reason: Option<String>,
    /// Whether the combination uses preview versions.
    pub uses_preview: bool,
}

/// Compatibility resolver for checking component version compatibility.
///
/// The resolver considers both components' requirements, release channels,
/// and platform support. It never silently chooses an incompatible combination.
#[allow(dead_code)]
pub struct CompatibilityResolver;

#[allow(dead_code)]
impl CompatibilityResolver {
    /// Create a new compatibility resolver.
    pub fn new() -> Self {
        CompatibilityResolver
    }

    /// Check if a Lipogram/Shakespeare version pair is compatible.
    ///
    /// Returns a `CompatibilityResult` explaining whether the combination
    /// is compatible and why if not.
    pub fn resolve(
        &self,
        declaration: &CompatibilityDeclaration,
        lipogram_version: &WordsworthVersion,
        shakespeare_version: &WordsworthVersion,
    ) -> CompatibilityResult {
        let lipogram_ok = declaration.lipogram_version.matches(lipogram_version);
        let shakespeare_ok = declaration.shakespeare_version.matches(shakespeare_version);

        let uses_preview = lipogram_version.is_prerelease() || shakespeare_version.is_prerelease();

        match (lipogram_ok, shakespeare_ok) {
            (true, true) => CompatibilityResult {
                compatible: true,
                reason: None,
                uses_preview,
            },
            (false, true) => CompatibilityResult {
                compatible: false,
                reason: Some(format!(
                    "Lipogram version {} does not satisfy requirement {}",
                    lipogram_version, declaration.lipogram_version
                )),
                uses_preview,
            },
            (true, false) => CompatibilityResult {
                compatible: false,
                reason: Some(format!(
                    "Shakespeare version {} does not satisfy requirement {}",
                    shakespeare_version, declaration.shakespeare_version
                )),
                uses_preview,
            },
            (false, false) => CompatibilityResult {
                compatible: false,
                reason: Some(format!(
                    "Neither version satisfies requirements: Lipogram {} needs {}, Shakespeare {} needs {}",
                    lipogram_version,
                    declaration.lipogram_version,
                    shakespeare_version,
                    declaration.shakespeare_version
                )),
                uses_preview,
            },
        }
    }

    /// Check channel compatibility: stable channel must not include prereleases.
    #[allow(dead_code)]
    pub fn check_channel_compatibility(
        &self,
        channel: Channel,
        lipogram_version: &WordsworthVersion,
        shakespeare_version: &WordsworthVersion,
    ) -> Result<(), String> {
        if channel == Channel::Stable
            && (lipogram_version.is_prerelease() || shakespeare_version.is_prerelease())
        {
            return Err(format!(
                "Channel 'stable' does not allow prerelease versions: Lipogram {} ({}), Shakespeare {} ({})",
                lipogram_version,
                if lipogram_version.is_prerelease() {
                    "prerelease"
                } else {
                    "stable"
                },
                shakespeare_version,
                if shakespeare_version.is_prerelease() {
                    "prerelease"
                } else {
                    "stable"
                }
            ));
        }
        Ok(())
    }

    /// Check platform compatibility: the given OS/arch must be supported.
    #[allow(dead_code)]
    pub fn check_platform_compatibility(
        &self,
        os: Os,
        arch: Arch,
        lipogram_platforms: &[Os],
        shakespeare_platforms: &[Os],
    ) -> Result<(), String> {
        let lipogram_ok = lipogram_platforms.contains(&os);
        let shakespeare_ok = shakespeare_platforms.contains(&os);

        if !lipogram_ok || !shakespeare_ok {
            return Err(format!(
                "Platform {os}-{} is not supported by both components: Lipogram supports {:?}, Shakespeare supports {:?}",
                arch, lipogram_platforms, shakespeare_platforms
            ));
        }
        Ok(())
    }
}

impl Default for CompatibilityResolver {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::super::version::Version;
    use super::*;

    #[test]
    fn test_version_constraint_parse_any() {
        let c = VersionConstraint::parse("*").unwrap();
        assert!(c.matches(&Version::parse("1.0.0").unwrap()));
        assert!(c.matches(&Version::parse("9.9.9").unwrap()));
    }

    #[test]
    fn test_version_constraint_parse_exact() {
        let c = VersionConstraint::parse("1.0.0").unwrap();
        assert!(c.matches(&Version::parse("1.0.0").unwrap()));
        assert!(!c.matches(&Version::parse("2.0.0").unwrap()));
    }

    #[test]
    fn test_version_constraint_parse_minimum() {
        let c = VersionConstraint::parse(">=1.0.0").unwrap();
        assert!(c.matches(&Version::parse("1.0.0").unwrap()));
        assert!(c.matches(&Version::parse("2.0.0").unwrap()));
        assert!(!c.matches(&Version::parse("0.9.0").unwrap()));
    }

    #[test]
    fn test_version_constraint_parse_invalid() {
        let result = VersionConstraint::parse("not-a-version");
        assert!(result.is_err());
    }

    #[test]
    fn test_compatibility_declaration_parse() {
        let decl = CompatibilityDeclaration::parse("lipogram-0.1.0/shakespeare-0.1.0").unwrap();
        assert!(
            decl.lipogram_version
                .matches(&Version::parse("0.1.0").unwrap())
        );
        assert!(
            decl.shakespeare_version
                .matches(&Version::parse("0.1.0").unwrap())
        );
        assert!(
            !decl
                .lipogram_version
                .matches(&Version::parse("0.2.0").unwrap())
        );
    }

    #[test]
    fn test_compatibility_declaration_parse_any() {
        let decl = CompatibilityDeclaration::parse("*").unwrap();
        assert!(
            decl.lipogram_version
                .matches(&Version::parse("1.0.0").unwrap())
        );
        assert!(
            decl.shakespeare_version
                .matches(&Version::parse("1.0.0").unwrap())
        );
    }

    #[test]
    fn test_compatibility_declaration_parse_invalid() {
        let result = CompatibilityDeclaration::parse("invalid");
        assert!(result.is_err());
    }

    #[test]
    fn test_compatibility_resolver_compatible() {
        let resolver = CompatibilityResolver::new();
        let decl = CompatibilityDeclaration::parse("lipogram-0.1.0/shakespeare-0.1.0").unwrap();
        let result = resolver.resolve(
            &decl,
            &Version::parse("0.1.0").unwrap(),
            &Version::parse("0.1.0").unwrap(),
        );
        assert!(result.compatible);
        assert!(result.reason.is_none());
    }

    #[test]
    fn test_compatibility_resolver_incompatible_lipogram() {
        let resolver = CompatibilityResolver::new();
        let decl = CompatibilityDeclaration::parse("lipogram-0.1.0/shakespeare-0.1.0").unwrap();
        let result = resolver.resolve(
            &decl,
            &Version::parse("0.2.0").unwrap(),
            &Version::parse("0.1.0").unwrap(),
        );
        assert!(!result.compatible);
        assert!(result.reason.is_some());
        assert!(result.reason.unwrap().contains("Lipogram"));
    }

    #[test]
    fn test_compatibility_resolver_incompatible_shakespeare() {
        let resolver = CompatibilityResolver::new();
        let decl = CompatibilityDeclaration::parse("lipogram-0.1.0/shakespeare-0.1.0").unwrap();
        let result = resolver.resolve(
            &decl,
            &Version::parse("0.1.0").unwrap(),
            &Version::parse("0.2.0").unwrap(),
        );
        assert!(!result.compatible);
        assert!(result.reason.is_some());
        assert!(result.reason.unwrap().contains("Shakespeare"));
    }

    #[test]
    fn test_compatibility_resolver_prerelease() {
        let resolver = CompatibilityResolver::new();
        let decl = CompatibilityDeclaration::parse("*").unwrap();
        let result = resolver.resolve(
            &decl,
            &Version::parse("1.0.0-alpha.1").unwrap(),
            &Version::parse("1.0.0").unwrap(),
        );
        assert!(result.compatible);
        assert!(result.uses_preview);
    }

    #[test]
    fn test_channel_compatibility_stable_no_prerelease() {
        let resolver = CompatibilityResolver::new();
        let result = resolver.check_channel_compatibility(
            Channel::Stable,
            &Version::parse("1.0.0-alpha.1").unwrap(),
            &Version::parse("1.0.0").unwrap(),
        );
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("stable"));
    }

    #[test]
    fn test_channel_compatibility_stable_ok() {
        let resolver = CompatibilityResolver::new();
        let result = resolver.check_channel_compatibility(
            Channel::Stable,
            &Version::parse("1.0.0").unwrap(),
            &Version::parse("1.0.0").unwrap(),
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_channel_compatibility_preview_allows_prerelease() {
        let resolver = CompatibilityResolver::new();
        let result = resolver.check_channel_compatibility(
            Channel::Preview,
            &Version::parse("1.0.0-alpha.1").unwrap(),
            &Version::parse("1.0.0").unwrap(),
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_platform_compatibility_ok() {
        let resolver = CompatibilityResolver::new();
        let result = resolver.check_platform_compatibility(
            Os::Macos,
            Arch::Arm64,
            &[Os::Macos, Os::Linux],
            &[Os::Macos, Os::Linux],
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_platform_compatibility_not_supported() {
        let resolver = CompatibilityResolver::new();
        let result = resolver.check_platform_compatibility(
            Os::Windows,
            Arch::X86_64,
            &[Os::Macos, Os::Linux],
            &[Os::Macos, Os::Linux],
        );
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("windows"));
    }

    #[test]
    fn test_compatible_pair_fixture_versions() {
        let resolver = CompatibilityResolver::new();
        let decl = CompatibilityDeclaration::parse("lipogram-1.0.0/shakespeare-1.0.0").unwrap();
        let result = resolver.resolve(
            &decl,
            &Version::parse("1.0.0").unwrap(),
            &Version::parse("1.0.0").unwrap(),
        );
        assert!(result.compatible);
        assert!(result.reason.is_none());
        assert!(!result.uses_preview);
    }

    #[test]
    fn test_compatible_pair_newer_versions() {
        let resolver = CompatibilityResolver::new();
        let decl = CompatibilityDeclaration::parse("lipogram-2.0.0/shakespeare-1.0.0").unwrap();
        let result = resolver.resolve(
            &decl,
            &Version::parse("2.0.0").unwrap(),
            &Version::parse("1.0.0").unwrap(),
        );
        assert!(result.compatible);
        assert!(result.reason.is_none());
    }

    #[test]
    fn test_incompatible_pair_fixture_versions() {
        let resolver = CompatibilityResolver::new();
        let decl = CompatibilityDeclaration::parse("lipogram-1.0.0/shakespeare-1.0.0").unwrap();
        let result = resolver.resolve(
            &decl,
            &Version::parse("2.0.0").unwrap(),
            &Version::parse("1.0.0").unwrap(),
        );
        assert!(!result.compatible);
        assert!(result.reason.is_some());
        assert!(result.reason.unwrap().contains("Lipogram"));
    }

    #[test]
    fn test_any_constraint_matches_all_fixture_versions() {
        let resolver = CompatibilityResolver::new();
        let decl = CompatibilityDeclaration::parse("*").unwrap();
        let result = resolver.resolve(
            &decl,
            &Version::parse("1.0.0").unwrap(),
            &Version::parse("2.0.0").unwrap(),
        );
        assert!(result.compatible);

        let result = resolver.resolve(
            &decl,
            &Version::parse("2.0.0").unwrap(),
            &Version::parse("1.0.0").unwrap(),
        );
        assert!(result.compatible);
    }

    #[test]
    fn test_minimum_constraint_with_fixture_versions() {
        let resolver = CompatibilityResolver::new();
        let decl = CompatibilityDeclaration::parse("lipogram->=1.0.0/shakespeare->=1.0.0").unwrap();
        let result = resolver.resolve(
            &decl,
            &Version::parse("2.0.0").unwrap(),
            &Version::parse("2.0.0").unwrap(),
        );
        assert!(result.compatible);

        let result = resolver.resolve(
            &decl,
            &Version::parse("0.9.0").unwrap(),
            &Version::parse("1.0.0").unwrap(),
        );
        assert!(!result.compatible);
    }
}
