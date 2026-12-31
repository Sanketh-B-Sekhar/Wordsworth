/// Platform detection enums for Wordsworth.
///
/// Explicit `Os` (Macos/Linux/Windows) and `Arch` (Arm64/X86_64) types
/// rather than scattered string comparisons.
#[derive(Debug, Clone, PartialEq)]
pub enum Os {
    /// macOS operating system.
    Macos,
    /// Linux operating system.
    Linux,
    /// Windows operating system.
    Windows,
}

impl Os {
    /// Convert from std::env::consts::OS string.
    pub fn from_consts_os(os: &str) -> Option<Self> {
        match os.to_lowercase().as_str() {
            "macos" | "darwin" => Some(Self::Macos),
            "linux" => Some(Self::Linux),
            "windows" => Some(Self::Windows),
            _ => None,
        }
    }

    /// Check if this OS is supported on the current host.
    pub fn is_supported_on_this_host() -> bool {
        Self::from_consts_os(std::env::consts::OS)
            .is_some_and(|os| matches!(os, Self::Macos | Self::Linux))
    }
}

impl std::fmt::Display for Os {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Os::Macos => write!(f, "macos"),
            Os::Linux => write!(f, "linux"),
            Os::Windows => write!(f, "windows"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Arch {
    /// ARM 64-bit architecture.
    Arm64,
    /// x86-64 architecture.
    X86_64,
}

impl Arch {
    /// Convert from std::env::consts::ARCH string.
    pub fn from_consts_arch(arch: &str) -> Option<Self> {
        match arch.to_lowercase().as_str() {
            "aarch64" | "arm64" => Some(Self::Arm64),
            "x86_64" => Some(Self::X86_64),
            _ => None,
        }
    }

    /// Check if this arch is supported on the current host.
    pub fn is_supported_on_this_host() -> bool {
        Arch::from_consts_arch(std::env::consts::ARCH)
            .is_some_and(|arch| matches!(arch, Self::Arm64 | Self::X86_64))
    }
}

impl std::fmt::Display for Arch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Arch::Arm64 => write!(f, "arm64"),
            Arch::X86_64 => write!(f, "x86_64"),
        }
    }
}
