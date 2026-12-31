use semver::Version as SemVer;
/// Semantic version model for Wordsworth components.
///
/// Wraps the `semver::Version` type with Wordsworth-specific validation,
/// serialization, and comparison helpers.
///
/// Only valid semantic versions (as defined by the semver specification)
/// are accepted. Arbitrary strings are not valid semantic versions.
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

/// A semantic version for a Wordsworth-managed component.
///
/// This is a newtype wrapper around `semver::Version` that provides
/// stable identity, ordering, and serialization for component versions.
///
/// Serialized as a JSON string (e.g., `"1.0.0"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Version(pub SemVer);

/// Errors that can occur when working with component versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionError {
    /// The provided string is not a valid semantic version.
    InvalidVersion(String),
    /// The version is missing required components.
    IncompleteVersion(String),
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VersionError::InvalidVersion(s) => write!(f, "Invalid semantic version: {s}"),
            VersionError::IncompleteVersion(s) => write!(f, "Incomplete version: {s}"),
        }
    }
}

impl std::error::Error for VersionError {}

impl Version {
    /// Parse a semantic version from a string.
    ///
    /// Only strings that conform to the semver specification are accepted.
    /// Prerelease versions (e.g., `1.0.0-alpha.1`) are valid.
    ///
    /// # Errors
    ///
    /// Returns `VersionError::InvalidVersion` if the string is not a valid semver.
    pub fn parse(s: &str) -> Result<Self, VersionError> {
        SemVer::parse(s)
            .map(Self)
            .map_err(|e| VersionError::InvalidVersion(format!("{e}")))
    }

    /// Returns `true` if this version is a prerelease version.
    pub fn is_prerelease(&self) -> bool {
        !self.0.pre.is_empty()
    }

    /// Returns `true` if this version is a stable (non-prerelease) version.
    pub fn is_stable(&self) -> bool {
        self.0.pre.is_empty()
    }

    /// Get the major version number.
    pub fn major(&self) -> u64 {
        self.0.major
    }

    /// Get the minor version number.
    pub fn minor(&self) -> u64 {
        self.0.minor
    }

    /// Get the patch version number.
    pub fn patch(&self) -> u64 {
        self.0.patch
    }

    /// Get the prerelease identifier string, if any.
    pub fn prerelease(&self) -> Option<&str> {
        if self.0.pre.is_empty() {
            None
        } else {
            Some(self.0.pre.as_str())
        }
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(std::cmp::Ord::cmp(self, other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0)
    }
}

impl FromStr for Version {
    type Err = VersionError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

// Serialize as a JSON string (e.g., "1.0.0").
impl Serialize for Version {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

// Deserialize from a JSON string.
impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        SemVer::parse(&s)
            .map(Self)
            .map_err(|e| de::Error::custom(format!("Invalid semver: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version_parse_valid() {
        let v = Version::parse("1.0.0").unwrap();
        assert_eq!(v.major(), 1);
        assert_eq!(v.minor(), 0);
        assert_eq!(v.patch(), 0);
        assert!(!v.is_prerelease());
        assert!(v.is_stable());
    }

    #[test]
    fn test_version_parse_prerelease() {
        let v = Version::parse("1.0.0-alpha.1").unwrap();
        assert!(v.is_prerelease());
        assert!(!v.is_stable());
        assert_eq!(v.prerelease(), Some("alpha.1"));
    }

    #[test]
    fn test_version_parse_invalid() {
        let result = Version::parse("not-a-version");
        assert!(result.is_err());
        match result.unwrap_err() {
            VersionError::InvalidVersion(_) => {}
            _ => panic!("Expected InvalidVersion error"),
        }
    }

    #[test]
    fn test_version_parse_empty() {
        let result = Version::parse("");
        assert!(result.is_err());
    }

    #[test]
    fn test_version_comparison() {
        let v1 = Version::parse("1.0.0").unwrap();
        let v2 = Version::parse("2.0.0").unwrap();
        let v3 = Version::parse("1.0.0").unwrap();

        assert!(v1 < v2);
        assert!(v2 > v1);
        assert_eq!(v1, v3);
        assert_eq!(v1.cmp(&v3), Ordering::Equal);
        assert_eq!(v1.cmp(&v2), Ordering::Less);
    }

    #[test]
    fn test_version_prerelease_comparison() {
        // Prerelease versions are less than the release version
        let stable = Version::parse("1.0.0").unwrap();
        let pre = Version::parse("1.0.0-alpha.1").unwrap();
        assert!(pre < stable);
    }

    #[test]
    fn test_version_from_str() {
        let v: Version = "3.2.1".parse().unwrap();
        assert_eq!(v.major(), 3);
        assert_eq!(v.minor(), 2);
        assert_eq!(v.patch(), 1);
    }

    #[test]
    fn test_version_serialization_roundtrip() {
        let v = Version::parse("1.0.0").unwrap();
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(json, "\"1.0.0\"");
        let back: Version = serde_json::from_str(&json).unwrap();
        assert_eq!(v, back);
    }

    #[test]
    fn test_version_display() {
        let v = Version::parse("1.2.3").unwrap();
        assert_eq!(format!("{v}"), "1.2.3");
    }
}
