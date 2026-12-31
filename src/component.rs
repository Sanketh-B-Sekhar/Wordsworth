/// Component identity system for Wordsworth.
///
/// Stable internal identifiers for Wordsworth-managed components.
///
/// Component names are parsed case-insensitively. Aliases may be
/// registered for convenience but must not create ambiguous identities:
/// each alias maps to exactly one component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Component {
    /// Lipogram installation.
    Lipogram,
    /// Shakespeare installation.
    Shakespeare,
}

impl Component {
    /// Human-readable display name.
    pub fn display_name(&self) -> &'static str {
        match self {
            Component::Lipogram => "Lipogram",
            Component::Shakespeare => "Shakespeare",
        }
    }

    /// Case-insensitive parsing from a string.
    ///
    /// Returns `None` if the string does not match any known component
    /// name or alias.
    pub fn parse(s: &str) -> Option<Self> {
        COMPONENT_ALIASES
            .iter()
            .find(|(alias, _)| alias.eq_ignore_ascii_case(s))
            .map(|(_, comp)| *comp)
    }

    /// Check if a string represents a valid component.
    pub fn is_valid(s: &str) -> bool {
        Self::parse(s).is_some()
    }

    /// Get all known components as a static slice.
    pub fn components() -> &'static [Component] {
        static COMPONENTS: [Component; 2] = [Component::Lipogram, Component::Shakespeare];
        &COMPONENTS
    }
}

impl std::fmt::Display for Component {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.display_name())
    }
}

impl std::str::FromStr for Component {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or_else(|| format!("Unknown component: '{s}'"))
    }
}

impl std::fmt::LowerHex for Component {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let val = match self {
            Component::Lipogram => 0u8,
            Component::Shakespeare => 1u8,
        };
        write!(f, "{:x}", val)
    }
}

/// Aliases for component names.
///
/// Each alias maps to exactly one component. This mapping is case-insensitive.
/// Aliases are provided for user convenience but must not create ambiguous
/// identities: no alias may map to more than one component, and no component
/// may have two aliases that differ only in case.
static COMPONENT_ALIASES: &[(&str, Component)] = &[
    ("lipogram", Component::Lipogram),
    ("shakespeare", Component::Shakespeare),
    ("lipogram-lang", Component::Lipogram),
    ("shakespeare-llvm", Component::Shakespeare),
];

/// Release channel for Wordsworth components.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Channel {
    /// Stable release channel.
    Stable,
    /// Preview/beta release channel.
    Preview,
}

impl Channel {
    /// Format as string.
    pub fn fmt_str(&self) -> String {
        match self {
            Channel::Stable => "stable".to_string(),
            Channel::Preview => "preview".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lipogram_identity() {
        let comp = Component::Lipogram;
        assert_eq!(comp.display_name(), "Lipogram");
        assert_eq!(comp, Component::Lipogram);
    }

    #[test]
    fn test_shakespeare_identity() {
        let comp = Component::Shakespeare;
        assert_eq!(comp.display_name(), "Shakespeare");
        assert_eq!(comp, Component::Shakespeare);
    }

    #[test]
    fn test_case_insensitive_parsing() {
        assert_eq!(Component::parse("lipogram"), Some(Component::Lipogram));
        assert_eq!(Component::parse("Lipogram"), Some(Component::Lipogram));
        assert_eq!(Component::parse("LIPOGRAM"), Some(Component::Lipogram));
        assert_eq!(
            Component::parse("shakespeare"),
            Some(Component::Shakespeare)
        );
        assert_eq!(
            Component::parse("SHAKESPEARE"),
            Some(Component::Shakespeare)
        );
    }

    #[test]
    fn test_alias_parsing() {
        assert_eq!(Component::parse("lipogram-lang"), Some(Component::Lipogram));
        assert_eq!(
            Component::parse("shakespeare-llvm"),
            Some(Component::Shakespeare)
        );
    }

    #[test]
    fn test_alias_case_insensitive() {
        assert_eq!(
            Component::parse(&"lipogram".to_uppercase()),
            Some(Component::Lipogram)
        );
        assert_eq!(
            Component::parse(&"shakespeare".to_uppercase()),
            Some(Component::Shakespeare)
        );
    }

    #[test]
    fn test_unknown_component() {
        assert_eq!(Component::parse("unknown"), None);
    }

    #[test]
    fn test_is_valid() {
        assert!(Component::is_valid("Lipogram"));
        assert!(Component::is_valid("lipogram"));
        assert!(!Component::is_valid("gremln"));
    }

    #[test]
    fn test_from_str() {
        let comp: Component = "Lipogram".parse().unwrap();
        assert_eq!(comp, Component::Lipogram);

        let comp: Component = "shakespeare".parse().unwrap();
        assert_eq!(comp, Component::Shakespeare);
    }

    #[test]
    fn test_components() {
        let components = Component::components();
        assert_eq!(components.len(), 2);
        assert!(components.contains(&Component::Lipogram));
        assert!(components.contains(&Component::Shakespeare));
    }
}

#[cfg(test)]
mod channel_tests {
    use super::*;

    #[test]
    fn test_stable_default() {
        assert_eq!(Channel::Stable.fmt_str(), "stable");
    }

    #[test]
    fn test_preview_fmt() {
        assert_eq!(Channel::Preview.fmt_str(), "preview");
    }
}
