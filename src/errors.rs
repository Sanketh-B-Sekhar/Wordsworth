/// Error type for Wordsworth.
///
/// This enum provides a structured error type used throughout the application
/// for consistent error handling and reporting.
#[derive(Debug)]
pub enum Error {
    InvalidArgument(String),
    Io(std::io::Error),
    VersionParse(String),
    ChecksumMismatch { expected: String, actual: String },
    SignatureVerification,
    ReleaseManifest(String),
    Compatibility(String),
    Download(String),
    ArchiveExtraction(String),
    Installation(String),
    Environment(String),
    State(String),
    Permission(String),
    NotFound(String),
    Cancelled,
    Internal(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::InvalidArgument(s) => write!(f, "Invalid argument: {s}"),
            Error::Io(e) => write!(f, "IO error: {e}"),
            Error::VersionParse(s) => write!(f, "Version parsing error: {s}"),
            Error::ChecksumMismatch { expected, actual } => {
                write!(f, "Checksum mismatch: expected {expected}, got {actual}")
            }
            Error::SignatureVerification => write!(f, "Signature verification failed"),
            Error::ReleaseManifest(s) => write!(f, "Release manifest error: {s}"),
            Error::Compatibility(s) => write!(f, "Compatibility error: {s}"),
            Error::Download(s) => write!(f, "Download error: {s}"),
            Error::ArchiveExtraction(s) => write!(f, "Archive extraction error: {s}"),
            Error::Installation(s) => write!(f, "Installation error: {s}"),
            Error::Environment(s) => write!(f, "Environment error: {s}"),
            Error::State(s) => write!(f, "State error: {s}"),
            Error::Permission(s) => write!(f, "Permission error: {s}"),
            Error::NotFound(s) => write!(f, "Not found: {s}"),
            Error::Cancelled => write!(f, "Operation cancelled"),
            Error::Internal(s) => write!(f, "Internal error: {s}"),
        }
    }
}

impl std::error::Error for Error {}
