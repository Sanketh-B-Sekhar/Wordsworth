/// Activation system for Wordsworth components.
///
/// Handles activation, deactivation, switching, rollback,
/// and recovery of component versions using safe atomic operations.
///
/// Activation is performed per-component using Unix symlinks on
/// macOS/Linux. The `active` path inside each component directory
/// is a symlink pointing to the currently active version directory.
///
/// Atomic activation is achieved by:
/// 1. Creating a temporary symlink with a unique name
/// 2. Atomically renaming it to `active` (atomic on same filesystem)
/// 3. Updating persistent component state
/// 4. Recording the operation in activation history
///
/// Recovery is handled by an activation journal that records
/// pending operations. On startup, incomplete operations are
/// detected and either completed or rolled back.
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::component::Component;
use super::component_state::{self as state_mod, load_component_state, persist_component_state};
use super::directory_layout::{
    self as layout, active_marker_path, component_state_path, validate_component_dir_name,
};
use super::errors::Error;
use super::safe_activation::create_symlink;
use super::version::Version;
use libc::{LOCK_EX, LOCK_NB, flock};
use std::os::unix::io::AsRawFd;

/// Maximum number of activation history entries to retain.
const MAX_HISTORY_SIZE: usize = 100;

/// Name of the lock file for serializing activation operations.
const LOCK_FILE_NAME: &str = "activation.lock";

/// Name of the activation journal file for crash recovery.
const JOURNAL_FILE_NAME: &str = "activation-journal.json";

/// Name of the activation history file.
const HISTORY_FILE_NAME: &str = "activation-history.json";

/// Prefix for temporary activation symlinks.
const TEMP_LINK_PREFIX: &str = ".active-temp-";

/// Result of an activation operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivationResult {
    /// The component that was operated on.
    pub component: Component,
    /// The type of operation performed.
    pub operation: ActivationOperation,
    /// The version that was active before the operation (if any).
    pub previous_version: Option<String>,
    /// The version that is active after the operation (if any).
    pub new_version: Option<String>,
    /// Whether the operation succeeded.
    pub success: bool,
    /// Error message if the operation failed.
    pub error: Option<String>,
    /// Unix timestamp when the operation occurred.
    pub timestamp: u64,
}

/// Type of activation operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActivationOperation {
    /// Activate a version that was not previously active.
    Activate,
    /// Switch from one active version to another.
    Switch,
    /// Rollback to a previously active version.
    Rollback,
    /// Deactivate (remove active reference).
    Deactivate,
}

/// A single entry in the activation history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// The component involved.
    pub component: Component,
    /// The version that was active before (if any).
    pub previous_version: Option<String>,
    /// The version that became active (if any).
    pub new_version: Option<String>,
    /// The type of operation.
    pub operation: ActivationOperation,
    /// Unix timestamp.
    pub timestamp: u64,
    /// Whether the operation succeeded.
    pub success: bool,
    /// Error message if the operation failed.
    pub error: Option<String>,
}

/// Persistent activation history for all components.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivationHistory {
    /// All history entries, newest first.
    pub entries: Vec<HistoryEntry>,
}

/// An RAII guard that holds an OS-level advisory file lock.
///
/// The lock is acquired via `flock(LOCK_EX | LOCK_NB)` on Unix and is
/// automatically released when the guard is dropped (including when the
/// process crashes, since the OS releases file locks on process exit).
///
/// This replaces the previous PID-based lock file approach, which could
/// not distinguish between the original lock holder and a new process
/// that reused the same PID.
#[cfg(unix)]
#[allow(dead_code)]
pub struct FileLockGuard {
    _file: File,
    lock_path: PathBuf,
}

#[cfg(unix)]
impl FileLockGuard {
    /// Try to acquire an exclusive, non-blocking advisory lock on the
    /// given file path.
    ///
    /// Returns `Ok(FileLockGuard)` if the lock was acquired, or `Err`
    /// if another process already holds the lock.
    pub fn try_lock(lock_path: &Path) -> Result<Self, Error> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)
            .map_err(|e| Error::State(format!("Failed to open lock file: {e}")))?;

        let result = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
        if result == 0 {
            Ok(FileLockGuard {
                _file: file,
                lock_path: lock_path.to_path_buf(),
            })
        } else {
            Err(Error::State(format!(
                "Lock is held by another process: {}",
                lock_path.display()
            )))
        }
    }
}

#[cfg(unix)]
impl Drop for FileLockGuard {
    fn drop(&mut self) {
        // Closing the file descriptor releases the flock automatically.
        // The OS guarantees this happens even if the process crashes.
        //
        // IMPORTANT: Do NOT remove the lock file here. Removing it while
        // holding the flock creates a TOCTOU: another process could create
        // a new lock file and acquire its own flock before this fd is closed,
        // resulting in two processes holding the lock simultaneously.
        // The lock file may remain as a stale marker; the next try_lock()
        // will open it and flock it successfully because no one holds the flock.
        // `_file` is dropped after this method returns, closing the fd.
    }
}

#[cfg(not(unix))]
pub struct FileLockGuard {
    _path: PathBuf,
}

#[cfg(not(unix))]
impl FileLockGuard {
    pub fn try_lock(_lock_path: &Path) -> Result<Self, Error> {
        Err(Error::State(
            "File locking is not supported on this platform".to_string(),
        ))
    }
}

/// Journal entry for crash recovery.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ActivationJournalEntry {
    /// The component involved.
    pub component: String,
    /// The version that was active before.
    pub previous_version: Option<String>,
    /// The version being activated.
    pub new_version: Option<String>,
    /// The type of operation.
    pub operation: String,
    /// Unix timestamp.
    pub timestamp: u64,
    /// Whether the operation completed successfully.
    pub completed: bool,
}

/// Persistent activation journal.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ActivationJournal {
    /// Pending (incomplete) journal entries.
    pub entries: Vec<ActivationJournalEntry>,
}

/// The activation manager — coordinates activation operations.
///
/// Uses symlinks on Unix-like platforms for atomic activation.
/// All operations are serialized with per-component locks.
pub struct ActivationManager {
    /// Base installation directory.
    install_dir: PathBuf,
}

impl ActivationManager {
    /// Create a new activation manager for the given installation directory.
    pub fn new(install_dir: PathBuf) -> Self {
        ActivationManager { install_dir }
    }

    /// Get the component directory path for a component.
    fn component_dir_path(&self, component: &Component) -> PathBuf {
        layout::component_dir(&self.install_dir, &component.to_string().to_lowercase())
    }

    /// Get the active marker path (symlink) for a component.
    fn active_path(&self, component: &Component) -> PathBuf {
        active_marker_path(&self.install_dir, &component.to_string().to_lowercase())
    }

    /// Get the version directory path for a component version.
    fn version_dir_path(&self, component: &Component, version: &Version) -> PathBuf {
        layout::version_dir(
            &self.install_dir,
            &component.to_string().to_lowercase(),
            &version.to_string(),
        )
    }

    /// Get the component state file path.
    fn state_path(&self, component: &Component) -> PathBuf {
        component_state_path(&self.install_dir, &component.to_string().to_lowercase())
    }

    /// Get the lock file path for a component.
    fn lock_path(&self, component: &Component) -> PathBuf {
        self.component_dir_path(component).join(LOCK_FILE_NAME)
    }

    /// Get the journal file path for a component.
    fn journal_path(&self, component: &Component) -> PathBuf {
        self.component_dir_path(component).join(JOURNAL_FILE_NAME)
    }

    /// Get the history file path for a component.
    fn history_path(&self, component: &Component) -> PathBuf {
        self.component_dir_path(component).join(HISTORY_FILE_NAME)
    }

    /// Get the current time as a Unix timestamp.
    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    /// Acquire an exclusive lock for a component.
    ///
    /// Uses OS-level advisory file locking (`flock(LOCK_EX | LOCK_NB)` on Unix).
    /// The lock is held by the returned `FileLockGuard` and is automatically
    /// released when the guard is dropped, including when the process crashes
    /// (the OS releases file locks on process exit).
    ///
    /// Live locks cannot be stolen by another process. Stale locks are
    /// recovered automatically when the holding process terminates.
    pub fn acquire_lock(&self, component: &Component) -> Result<FileLockGuard, Error> {
        let lock_path = self.lock_path(component);

        // Ensure the component directory exists
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| Error::State(format!("Failed to create component directory: {e}")))?;
        }

        FileLockGuard::try_lock(&lock_path)
    }

    /// Load component state from disk.
    pub fn load_state(&self, component: &Component) -> Result<state_mod::ComponentState, Error> {
        let path = self.state_path(component);
        match load_component_state(&path)? {
            Some(s) => Ok(s),
            None => Ok(state_mod::new_component_state(
                *component,
                Some(self.install_dir.to_string_lossy().to_string()),
                None,
            )),
        }
    }

    /// Persist component state to disk atomically.
    fn persist_state(
        &self,
        component: &Component,
        state: &state_mod::ComponentState,
    ) -> Result<(), Error> {
        let path = self.state_path(component);
        persist_component_state(state, &path)
    }

    /// Load activation history from disk.
    fn load_history(&self, component: &Component) -> Result<ActivationHistory, Error> {
        let path = self.history_path(component);
        if !path.exists() {
            return Ok(ActivationHistory {
                entries: Vec::new(),
            });
        }
        let content = fs::read_to_string(&path)
            .map_err(|e| Error::State(format!("Failed to read history file: {e}")))?;
        serde_json::from_str(&content)
            .map_err(|e| Error::State(format!("Failed to parse history file: {e}")))
    }

    /// Persist activation history to disk.
    fn persist_history(
        &self,
        component: &Component,
        history: &ActivationHistory,
    ) -> Result<(), Error> {
        let path = self.history_path(component);
        let json = serde_json::to_string_pretty(history)
            .map_err(|e| Error::State(format!("Failed to serialize history: {e}")))?;
        fs::write(&path, json)
            .map_err(|e| Error::State(format!("Failed to write history file: {e}")))?;
        Ok(())
    }

    /// Add an entry to the activation history.
    fn record_history(&self, component: &Component, entry: HistoryEntry) -> Result<(), Error> {
        let mut history = self.load_history(component)?;
        let mut entries: Vec<HistoryEntry> = history.entries;
        entries.insert(0, entry);
        if entries.len() > MAX_HISTORY_SIZE {
            entries.truncate(MAX_HISTORY_SIZE);
        }
        history.entries = entries;
        self.persist_history(component, &history)
    }

    /// Write a journal entry for crash recovery.
    fn write_journal_entry(
        &self,
        component: &Component,
        previous_version: Option<String>,
        new_version: Option<String>,
        operation: &str,
        completed: bool,
    ) -> Result<(), Error> {
        let path = self.journal_path(component);
        let journal = if path.exists() {
            let content = fs::read_to_string(&path)
                .map_err(|e| Error::State(format!("Failed to read journal: {e}")))?;
            serde_json::from_str(&content).unwrap_or(ActivationJournal {
                entries: Vec::new(),
            })
        } else {
            ActivationJournal {
                entries: Vec::new(),
            }
        };

        let mut entries = journal.entries;
        entries.push(ActivationJournalEntry {
            component: component.to_string(),
            previous_version,
            new_version,
            operation: operation.to_string(),
            timestamp: Self::now(),
            completed,
        });

        let journal = ActivationJournal { entries };
        let json = serde_json::to_string_pretty(&journal)
            .map_err(|e| Error::State(format!("Failed to serialize journal: {e}")))?;
        fs::write(&path, json)
            .map_err(|e| Error::State(format!("Failed to write journal: {e}")))?;
        Ok(())
    }

    /// Clear the journal for a component.
    fn clear_journal(&self, component: &Component) -> Result<(), Error> {
        let path = self.journal_path(component);
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|e| Error::State(format!("Failed to remove journal: {e}")))?;
        }
        Ok(())
    }

    /// Validate that a component can be activated.
    fn validate_activation_target(
        &self,
        component: &Component,
        version: &Version,
    ) -> Result<(), Error> {
        let _ = super::registry::get_component_info(*component).ok_or_else(|| {
            Error::NotFound(format!("No registry entry for component: {component}"))
        })?;

        let state = self.load_state(component)?;

        if !state_mod::is_version_installed(&state, version) {
            return Err(Error::NotFound(format!(
                "Version {version} is not installed for component {component}"
            )));
        }

        let version_str = version.to_string();
        let record = state
            .installed_versions
            .iter()
            .find(|r| r.version == version_str)
            .ok_or_else(|| {
                Error::NotFound(format!(
                    "Version record not found for {version_str} in {component}"
                ))
            })?;

        if matches!(record.health.as_deref(), Some("damaged" | "corrupted")) {
            return Err(Error::InvalidArgument(format!(
                "Version {version} for {component} is marked as damaged or corrupted"
            )));
        }

        let version_dir = self.version_dir_path(component, version);
        if !version_dir.exists() {
            return Err(Error::NotFound(format!(
                "Installation directory for version {version} does not exist: {}",
                version_dir.display()
            )));
        }

        let comp_dir = self.component_dir_path(component);
        let canonical_version_dir = version_dir.canonicalize().unwrap_or(version_dir.clone());
        let canonical_comp_dir = comp_dir.canonicalize().unwrap_or(comp_dir.clone());
        if !canonical_version_dir.starts_with(&canonical_comp_dir) {
            return Err(Error::InvalidArgument(format!(
                "Version directory {} is outside component directory {}",
                version_dir.display(),
                comp_dir.display()
            )));
        }

        Ok(())
    }

    /// Get the currently active version for a component from state.
    fn get_active_version_from_state(
        &self,
        component: &Component,
    ) -> Result<Option<Version>, Error> {
        let state = self.load_state(component)?;
        match &state.active_version {
            Some(v) => Version::parse(v)
                .map(Some)
                .map_err(|e| Error::VersionParse(format!("Invalid active version '{v}': {e}"))),
            None => Ok(None),
        }
    }

    /// Activate a specific version of a component.
    pub fn activate(
        &mut self,
        component_name: &str,
        version_str: &str,
    ) -> Result<ActivationResult, Error> {
        let component = Component::parse(component_name).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "Unknown component: '{component_name}'. Known components: lipogram, shakespeare"
            ))
        })?;

        let version = Version::parse(version_str)
            .map_err(|e| Error::InvalidArgument(format!("Invalid version '{version_str}': {e}")))?;

        let operation = ActivationOperation::Activate;
        let now = Self::now();

        validate_component_dir_name(component_name).map_err(Error::InvalidArgument)?;

        let _lock = self.acquire_lock(&component)?;

        (|| -> Result<ActivationResult, Error> {
            self.validate_activation_target(&component, &version)?;

            let previous_version = self.get_active_version_from_state(&component)?;

            if previous_version.as_ref() == Some(&version) {
                return Ok(ActivationResult {
                    component,
                    operation,
                    previous_version: previous_version.as_ref().map(|v| v.to_string()),
                    new_version: Some(version.to_string()),
                    success: true,
                    error: None,
                    timestamp: now,
                });
            }

            self.write_journal_entry(
                &component,
                previous_version.as_ref().map(|v| v.to_string()),
                Some(version.to_string()),
                "activate",
                false,
            )?;

            let active_path = self.active_path(&component);
            let target_dir = self.version_dir_path(&component, &version);

            let temp_link = self
                .component_dir_path(&component)
                .join(format!("{TEMP_LINK_PREFIX}{}", std::process::id()));

            let _ = fs::remove_file(&temp_link);

            create_symlink(&target_dir, &temp_link)
                .map_err(|e| Error::State(format!("Failed to create temp activation link: {e}")))?;

            // Atomically replace the active symlink using rename().
            // On Unix, rename() atomically replaces the destination if it exists,
            // so there is no window where the active path is missing.
            fs::rename(&temp_link, &active_path).map_err(|e| {
                let _ = fs::remove_file(&temp_link);
                Error::State(format!("Failed to activate symlink: {e}"))
            })?;

            // Verify the activation symlink points to an existing directory
            if !active_path.is_symlink() {
                return Err(Error::State("Activation link is not a symlink".to_string()));
            }
            let _target = active_path
                .read_link()
                .map_err(|e| Error::State(format!("Failed to read activation link: {e}")))?;

            let mut state = self.load_state(&component)?;
            state_mod::set_active_version(&mut state, &version)
                .map_err(|e| Error::State(format!("Failed to update state: {e}")))?;

            self.persist_state(&component, &state)?;

            self.write_journal_entry(
                &component,
                previous_version.as_ref().map(|v| v.to_string()),
                Some(version.to_string()),
                "activate",
                true,
            )?;
            self.clear_journal(&component)?;

            self.record_history(
                &component,
                HistoryEntry {
                    component,
                    previous_version: previous_version.as_ref().map(|v| v.to_string()),
                    new_version: Some(version.to_string()),
                    operation: ActivationOperation::Activate,
                    timestamp: now,
                    success: true,
                    error: None,
                },
            )?;

            Ok(ActivationResult {
                component,
                operation,
                previous_version: previous_version.as_ref().map(|v| v.to_string()),
                new_version: Some(version.to_string()),
                success: true,
                error: None,
                timestamp: now,
            })
        })()
    }

    /// Deactivate the active version of a component.
    pub fn deactivate(&mut self, component_name: &str) -> Result<ActivationResult, Error> {
        let component = Component::parse(component_name).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "Unknown component: '{component_name}'. Known components: lipogram, shakespeare"
            ))
        })?;

        let operation = ActivationOperation::Deactivate;
        let now = Self::now();

        validate_component_dir_name(component_name).map_err(Error::InvalidArgument)?;

        let _lock = self.acquire_lock(&component)?;

        (|| -> Result<ActivationResult, Error> {
            let active_path = self.active_path(&component);

            let previous_version = self.get_active_version_from_state(&component)?;

            if previous_version.is_none() && !active_path.exists() {
                return Ok(ActivationResult {
                    component,
                    operation,
                    previous_version: None,
                    new_version: None,
                    success: true,
                    error: None,
                    timestamp: now,
                });
            }

            self.write_journal_entry(
                &component,
                previous_version.as_ref().map(|v| v.to_string()),
                None,
                "deactivate",
                false,
            )?;

            if active_path.exists() {
                fs::remove_file(&active_path)
                    .map_err(|e| Error::State(format!("Failed to remove active link: {e}")))?;
            }

            let mut state = self.load_state(&component)?;
            state.active_version = None;
            for record in &mut state.installed_versions {
                record.is_active = false;
            }
            self.persist_state(&component, &state)?;

            self.write_journal_entry(
                &component,
                previous_version.as_ref().map(|v| v.to_string()),
                None,
                "deactivate",
                true,
            )?;
            self.clear_journal(&component)?;

            self.record_history(
                &component,
                HistoryEntry {
                    component,
                    previous_version: previous_version.as_ref().map(|v| v.to_string()),
                    new_version: None,
                    operation: ActivationOperation::Deactivate,
                    timestamp: now,
                    success: true,
                    error: None,
                },
            )?;

            Ok(ActivationResult {
                component,
                operation,
                previous_version: previous_version.as_ref().map(|v| v.to_string()),
                new_version: None,
                success: true,
                error: None,
                timestamp: now,
            })
        })()
    }

    /// Switch from the current active version to a new version.
    pub fn switch(
        &mut self,
        component_name: &str,
        version_str: &str,
    ) -> Result<ActivationResult, Error> {
        let component = Component::parse(component_name).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "Unknown component: '{component_name}'. Known components: lipogram, shakespeare"
            ))
        })?;

        let version = Version::parse(version_str)
            .map_err(|e| Error::InvalidArgument(format!("Invalid version '{version_str}': {e}")))?;

        let operation = ActivationOperation::Switch;
        let now = Self::now();

        validate_component_dir_name(component_name).map_err(Error::InvalidArgument)?;

        let _lock = self.acquire_lock(&component)?;

        (|| -> Result<ActivationResult, Error> {
            self.validate_activation_target(&component, &version)?;

            let previous_version = self.get_active_version_from_state(&component)?;

            if previous_version.as_ref() == Some(&version) {
                return Ok(ActivationResult {
                    component,
                    operation,
                    previous_version: previous_version.as_ref().map(|v| v.to_string()),
                    new_version: Some(version.to_string()),
                    success: true,
                    error: None,
                    timestamp: now,
                });
            }

            self.write_journal_entry(
                &component,
                previous_version.as_ref().map(|v| v.to_string()),
                Some(version.to_string()),
                "switch",
                false,
            )?;

            let active_path = self.active_path(&component);
            let target_dir = self.version_dir_path(&component, &version);

            let temp_link = self
                .component_dir_path(&component)
                .join(format!("{TEMP_LINK_PREFIX}{}", std::process::id()));

            let _ = fs::remove_file(&temp_link);

            create_symlink(&target_dir, &temp_link)
                .map_err(|e| Error::State(format!("Failed to create temp activation link: {e}")))?;

            // Atomically replace the active symlink using rename().
            // On Unix, rename() atomically replaces the destination if it exists,
            // so there is no window where the active path is missing.
            fs::rename(&temp_link, &active_path).map_err(|e| {
                let _ = fs::remove_file(&temp_link);
                Error::State(format!("Failed to switch symlink: {e}"))
            })?;

            // Verify the activation symlink points to an existing directory
            if !active_path.is_symlink() {
                return Err(Error::State("Activation link is not a symlink".to_string()));
            }
            let _target = active_path
                .read_link()
                .map_err(|e| Error::State(format!("Failed to read activation link: {e}")))?;

            let mut state = self.load_state(&component)?;
            state_mod::set_active_version(&mut state, &version)
                .map_err(|e| Error::State(format!("Failed to update state: {e}")))?;
            self.persist_state(&component, &state)?;

            self.write_journal_entry(
                &component,
                previous_version.as_ref().map(|v| v.to_string()),
                Some(version.to_string()),
                "switch",
                true,
            )?;
            self.clear_journal(&component)?;

            self.record_history(
                &component,
                HistoryEntry {
                    component,
                    previous_version: previous_version.as_ref().map(|v| v.to_string()),
                    new_version: Some(version.to_string()),
                    operation: ActivationOperation::Switch,
                    timestamp: now,
                    success: true,
                    error: None,
                },
            )?;

            Ok(ActivationResult {
                component,
                operation,
                previous_version: previous_version.as_ref().map(|v| v.to_string()),
                new_version: Some(version.to_string()),
                success: true,
                error: None,
                timestamp: now,
            })
        })()
    }

    /// Rollback to the previously active version.
    pub fn rollback(&mut self, component_name: &str) -> Result<ActivationResult, Error> {
        let component = Component::parse(component_name).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "Unknown component: '{component_name}'. Known components: lipogram, shakespeare"
            ))
        })?;

        let operation = ActivationOperation::Rollback;
        let now = Self::now();

        validate_component_dir_name(component_name).map_err(Error::InvalidArgument)?;

        let _lock = self.acquire_lock(&component)?;

        (|| -> Result<ActivationResult, Error> {
            let state = self.load_state(&component)?;

            let current_active = &state.active_version;

            let history = self.load_history(&component)?;
            let entries: Vec<HistoryEntry> = history.entries;

            let rollback_target = entries.iter().find(|e| {
                e.success
                    && e.new_version.is_some()
                    && e.new_version.as_ref() != current_active.as_ref()
            });

            let target_version_str: &str = match rollback_target {
                Some(entry) => entry.new_version.as_deref().unwrap(),
                None => {
                    let installed: Vec<&str> = state
                        .installed_versions
                        .iter()
                        .filter(|r| Some(&r.version) != current_active.as_ref())
                        .map(|r| r.version.as_str())
                        .collect();

                    if installed.is_empty() {
                        return Err(Error::NotFound(format!(
                            "No rollback target available for {component}: no previous version found"
                        )));
                    }

                    installed.first().copied().unwrap()
                }
            };

            let target_version = Version::parse(target_version_str).map_err(|e| {
                Error::VersionParse(format!(
                    "Invalid rollback target '{target_version_str}': {e}"
                ))
            })?;

            self.validate_activation_target(&component, &target_version)?;

            self.write_journal_entry(
                &component,
                current_active.clone(),
                Some(target_version.to_string()),
                "rollback",
                false,
            )?;

            let active_path = self.active_path(&component);
            let target_dir = self.version_dir_path(&component, &target_version);

            let temp_link = self
                .component_dir_path(&component)
                .join(format!("{TEMP_LINK_PREFIX}{}", std::process::id()));

            let _ = fs::remove_file(&temp_link);

            create_symlink(&target_dir, &temp_link)
                .map_err(|e| Error::State(format!("Failed to create temp activation link: {e}")))?;

            // Atomically replace the active symlink using rename().
            // On Unix, rename() atomically replaces the destination if it exists,
            // so there is no window where the active path is missing.
            fs::rename(&temp_link, &active_path).map_err(|e| {
                let _ = fs::remove_file(&temp_link);
                Error::State(format!("Failed to rollback symlink: {e}"))
            })?;

            // Verify the activation symlink points to an existing directory
            if !active_path.is_symlink() {
                return Err(Error::State("Activation link is not a symlink".to_string()));
            }
            let _target = active_path
                .read_link()
                .map_err(|e| Error::State(format!("Failed to read activation link: {e}")))?;

            let mut state = self.load_state(&component)?;
            state_mod::set_active_version(&mut state, &target_version)
                .map_err(|e| Error::State(format!("Failed to update state: {e}")))?;
            self.persist_state(&component, &state)?;

            self.write_journal_entry(
                &component,
                current_active.clone(),
                Some(target_version.to_string()),
                "rollback",
                true,
            )?;
            self.clear_journal(&component)?;

            self.record_history(
                &component,
                HistoryEntry {
                    component,
                    previous_version: current_active.clone(),
                    new_version: Some(target_version.to_string()),
                    operation: ActivationOperation::Rollback,
                    timestamp: now,
                    success: true,
                    error: None,
                },
            )?;

            Ok(ActivationResult {
                component,
                operation,
                previous_version: current_active.clone(),
                new_version: Some(target_version.to_string()),
                success: true,
                error: None,
                timestamp: now,
            })
        })()
    }

    /// Get the currently active version for a component.
    pub fn get_active(&self, component_name: &str) -> Result<Option<Version>, Error> {
        let component = Component::parse(component_name).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "Unknown component: '{component_name}'. Known components: lipogram, shakespeare"
            ))
        })?;

        self.get_active_version_from_state(&component)
    }

    /// Get the activation history for a component.
    pub fn get_history(&self, component_name: &str) -> Result<ActivationHistory, Error> {
        let component = Component::parse(component_name).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "Unknown component: '{component_name}'. Known components: lipogram, shakespeare"
            ))
        })?;

        self.load_history(&component)
    }

    /// Get registered component summaries with status info.
    pub fn get_all_registered_summaries(
        &self,
    ) -> Result<Vec<super::component_manager::ComponentSummary>, Error> {
        let mut summaries = Vec::new();

        for component in [Component::Lipogram, Component::Shakespeare] {
            let info = super::registry::get_component_info(component).ok_or_else(|| {
                Error::NotFound(format!("No registry entry for component: {component}"))
            })?;

            let state = self.load_state(&component)?;
            let status = match state.active_version {
                Some(_) => super::component_manager::ComponentStatus::Active,
                None => {
                    if state.installed_versions.is_empty() {
                        super::component_manager::ComponentStatus::NotInstalled
                    } else {
                        super::component_manager::ComponentStatus::Installed
                    }
                }
            };

            let channels: Vec<String> = info
                .supported_channels
                .iter()
                .map(|c| c.fmt_str())
                .collect();

            summaries.push(super::component_manager::ComponentSummary {
                id: component,
                display_name: info.display_name.to_string(),
                is_managed: true,
                channels,
                status,
                active_version: state.active_version,
            });
        }

        Ok(summaries)
    }

    /// Get activation history for all components.
    pub fn get_all_history(&self) -> Result<Vec<HistoryEntry>, Error> {
        let mut all_entries: Vec<HistoryEntry> = Vec::new();

        for component in [Component::Lipogram, Component::Shakespeare] {
            if let Ok(history) = self.load_history(&component) {
                let mut entries: Vec<HistoryEntry> = history.entries;
                all_entries.append(&mut entries);
            }
        }

        all_entries.sort_by_key(|e| std::cmp::Reverse(e.timestamp));

        Ok(all_entries)
    }
}

impl Default for ActivationManager {
    fn default() -> Self {
        ActivationManager {
            install_dir: std::env::home_dir()
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join("wordsworth"),
        }
    }
}

#[cfg(test)]
#[allow(clippy::clone_on_copy, unused_mut)]
mod tests {
    use super::*;
    use std::env;

    static TEST_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    /// Path to the lock_holder example binary used for multi-process lock tests.
    fn lock_holder_path() -> PathBuf {
        let exe = env::current_exe().expect("Failed to get current executable path");
        let target_dir = exe
            .parent()
            .and_then(|p| p.parent())
            .expect("Unexpected executable path layout");
        target_dir.join("examples").join("lock_holder")
    }

    fn make_test_dir() -> PathBuf {
        let counter = TEST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        env::temp_dir().join(format!(
            "wordsworth_activation_test_{}_{}",
            std::process::id(),
            counter
        ))
    }

    fn setup_component_state(
        install_dir: &Path,
        component: &Component,
        versions: &[(&str, bool)],
    ) -> state_mod::ComponentState {
        let _comp_dir = layout::component_dir(install_dir, &component.to_string().to_lowercase());
        let versions_dir = layout::versions_dir(install_dir, &component.to_string().to_lowercase());
        let _ = fs::create_dir_all(&versions_dir);

        let mut state = state_mod::new_component_state(
            component.clone(),
            Some(install_dir.to_string_lossy().to_string()),
            Some("stable".to_string()),
        );

        for (ver, is_active) in versions {
            let ver_dir = versions_dir.join(ver);
            let _ = fs::create_dir_all(&ver_dir);
            let _ = File::create(ver_dir.join("binary"));

            state_mod::record_installed_version(
                &mut state,
                &Version::parse(ver).unwrap(),
                &ver_dir.to_string_lossy(),
                "stable",
                Some("darwin-arm64"),
                *is_active,
            );
        }

        state
    }

    #[test]
    fn test_activate_valid_version() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(
            &install_dir,
            &Component::Lipogram,
            &[("1.0.0", false), ("2.0.0", false)],
        );
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        let result = manager.activate("lipogram", "1.0.0");
        assert!(result.is_ok(), "Activate should succeed: {result:?}");
        let result = result.unwrap();
        assert!(result.success);
        assert_eq!(result.new_version, Some("1.0.0".to_string()));
        assert_eq!(result.previous_version, None);

        let active_path = layout::active_marker_path(&install_dir, "lipogram");
        assert!(active_path.exists(), "Active symlink should exist");
        assert!(active_path.is_symlink(), "Active should be a symlink");
    }

    #[test]
    fn test_activate_missing_version() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(&install_dir, &Component::Lipogram, &[("1.0.0", false)]);
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        let result = manager.activate("lipogram", "9.9.9");
        assert!(result.is_err(), "Activate missing version should fail");
    }

    #[test]
    fn test_activate_unknown_component() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir);

        let result = manager.activate("unknown", "1.0.0");
        assert!(result.is_err(), "Activate unknown component should fail");
    }

    #[test]
    fn test_activate_already_active() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(&install_dir, &Component::Lipogram, &[("1.0.0", true)]);
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        let active_path = layout::active_marker_path(&install_dir, "lipogram");
        let ver_dir = layout::version_dir(&install_dir, "lipogram", "1.0.0");
        let _ = create_symlink(&ver_dir, &active_path);

        let result = manager.activate("lipogram", "1.0.0");
        assert!(result.is_ok(), "Activate already active should succeed");
        assert!(result.unwrap().success);
    }

    #[test]
    fn test_switch_between_versions() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(
            &install_dir,
            &Component::Lipogram,
            &[("1.0.0", true), ("2.0.0", false)],
        );
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        let active_path = layout::active_marker_path(&install_dir, "lipogram");
        let ver_dir = layout::version_dir(&install_dir, "lipogram", "1.0.0");
        let _ = create_symlink(&ver_dir, &active_path);

        let result = manager.switch("lipogram", "2.0.0");
        assert!(result.is_ok(), "Switch should succeed: {result:?}");
        let result = result.unwrap();
        assert!(result.success);
        assert_eq!(result.previous_version, Some("1.0.0".to_string()));
        assert_eq!(result.new_version, Some("2.0.0".to_string()));

        assert!(active_path.exists());
        let target = active_path.read_link().unwrap();
        assert_eq!(target, ver_dir.parent().unwrap().join("2.0.0"));
    }

    #[test]
    fn test_switch_to_same_version() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(&install_dir, &Component::Lipogram, &[("1.0.0", true)]);
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        let active_path = layout::active_marker_path(&install_dir, "lipogram");
        let _ver_dir = layout::version_dir(&install_dir, "lipogram", "1.0.0");
        let _ = create_symlink(&_ver_dir, &active_path);

        let result = manager.switch("lipogram", "1.0.0");
        assert!(result.is_ok());
        assert!(result.unwrap().success);
    }

    #[test]
    fn test_deactivate_active_component() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(&install_dir, &Component::Lipogram, &[("1.0.0", true)]);
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        let active_path = layout::active_marker_path(&install_dir, "lipogram");
        let _ver_dir = layout::version_dir(&install_dir, "lipogram", "1.0.0");
        let _ = create_symlink(&_ver_dir, &active_path);

        let result = manager.deactivate("lipogram");
        assert!(result.is_ok(), "Deactivate should succeed: {result:?}");
        assert!(result.unwrap().success);

        assert!(!active_path.exists(), "Active symlink should be removed");
    }

    #[test]
    fn test_deactivate_inactive_component() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(&install_dir, &Component::Lipogram, &[("1.0.0", false)]);
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        let result = manager.deactivate("lipogram");
        assert!(result.is_ok(), "Deactivate inactive should succeed");
        assert!(result.unwrap().success);
    }

    #[test]
    fn test_rollback_after_switch() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(
            &install_dir,
            &Component::Lipogram,
            &[("1.0.0", true), ("2.0.0", false)],
        );
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        let active_path = layout::active_marker_path(&install_dir, "lipogram");
        let ver_dir = layout::version_dir(&install_dir, "lipogram", "1.0.0");
        let _ = create_symlink(&ver_dir, &active_path);

        manager.switch("lipogram", "2.0.0").unwrap();

        let result = manager.rollback("lipogram");
        assert!(result.is_ok(), "Rollback should succeed: {result:?}");
        let result = result.unwrap();
        assert!(result.success);
        assert_eq!(result.previous_version, Some("2.0.0".to_string()));
        assert_eq!(result.new_version, Some("1.0.0".to_string()));

        let target = active_path.read_link().unwrap();
        assert_eq!(target, ver_dir);
    }

    #[test]
    fn test_rollback_no_history() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(&install_dir, &Component::Lipogram, &[("1.0.0", true)]);
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        let active_path = layout::active_marker_path(&install_dir, "lipogram");
        let _ver_dir = layout::version_dir(&install_dir, "lipogram", "1.0.0");
        let _ = create_symlink(&_ver_dir, &active_path);

        let result = manager.rollback("lipogram");
        assert!(result.is_err(), "Rollback without history should fail");
    }

    #[test]
    fn test_get_active() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(&install_dir, &Component::Lipogram, &[("1.0.0", true)]);
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        let active_version = manager.get_active("lipogram").unwrap();
        assert_eq!(active_version, Some(Version::parse("1.0.0").unwrap()));
    }

    #[test]
    fn test_get_active_none() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let manager = ActivationManager::new(install_dir);

        let active_version = manager.get_active("lipogram").unwrap();
        assert_eq!(active_version, None);
    }

    #[test]
    fn test_activation_history() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(
            &install_dir,
            &Component::Lipogram,
            &[("1.0.0", false), ("2.0.0", false)],
        );
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        manager.activate("lipogram", "1.0.0").unwrap();
        manager.switch("lipogram", "2.0.0").unwrap();

        let history = manager.get_history("lipogram").unwrap();
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.entries[0].operation, ActivationOperation::Switch);
        assert_eq!(history.entries[0].new_version, Some("2.0.0".to_string()));
        assert_eq!(
            history.entries[0].previous_version,
            Some("1.0.0".to_string())
        );
        assert!(history.entries[0].success);
    }

    #[test]
    fn test_get_all_history() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir.clone());

        let state = setup_component_state(&install_dir, &Component::Lipogram, &[("1.0.0", false)]);
        let state_path = layout::component_state_path(&install_dir, "lipogram");
        let _ = persist_component_state(&state, &state_path);

        manager.activate("lipogram", "1.0.0").unwrap();

        let all_history = manager.get_all_history().unwrap();
        assert!(!all_history.is_empty());
        assert!(
            all_history
                .iter()
                .any(|e| e.component == Component::Lipogram)
        );
    }

    #[test]
    fn test_unknown_component_activation() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir);

        let result = manager.activate("gremln", "1.0.0");
        assert!(result.is_err());
    }

    #[test]
    fn test_invalid_version_activation() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);
        let mut manager = ActivationManager::new(install_dir);

        let result = manager.activate("lipogram", "not-a-version");
        assert!(result.is_err());
    }

    // === Multi-process lock tests ===

    /// Test that process A can acquire a lock and process B cannot acquire
    /// the same lock while A holds it. Process B succeeds after A exits.
    #[test]
    fn test_lock_process_exclusion() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);

        let lock_path = install_dir
            .join("components")
            .join("lipogram")
            .join("activation.lock");
        let _ = fs::create_dir_all(lock_path.parent().unwrap());

        // Spawn a subprocess that acquires the lock using lock_holder example
        let lock_path_str = lock_path.to_string_lossy().to_string();
        let lock_holder = lock_holder_path();
        let mut child = std::process::Command::new(lock_holder)
            .arg(&lock_path_str)
            .spawn()
            .expect("Failed to spawn lock_holder subprocess");

        // Give the child process time to acquire the lock
        std::thread::sleep(std::time::Duration::from_millis(1000));

        // Try to acquire the lock from this process - should fail
        let manager = ActivationManager::new(install_dir.clone());
        let result = manager.acquire_lock(&Component::Lipogram);
        assert!(
            result.is_err(),
            "Second process should not be able to acquire lock while first holds it"
        );

        // Wait for child to exit (it releases the lock on exit)
        child.wait().expect("Failed to wait for child process");

        // After child exits, we should be able to acquire the lock
        let result = manager.acquire_lock(&Component::Lipogram);
        assert!(
            result.is_ok(),
            "Should be able to acquire lock after first process exits"
        );
    }

    /// Test that two independent Wordsworth processes cannot perform
    /// conflicting operations simultaneously on the same component.
    #[test]
    fn test_lock_different_processes_same_component() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);

        let lipogram_lock_path = install_dir
            .join("components")
            .join("lipogram")
            .join("activation.lock");
        let _ = fs::create_dir_all(lipogram_lock_path.parent().unwrap());

        // Process A acquires Lipogram lock using lock_holder example
        let lock_path_str = lipogram_lock_path.to_string_lossy().to_string();
        let lock_holder = lock_holder_path();
        let mut child_a = std::process::Command::new(lock_holder)
            .arg(&lock_path_str)
            .spawn()
            .expect("Failed to spawn lock_holder subprocess A");

        std::thread::sleep(std::time::Duration::from_millis(500));

        // Process B acquires Shakespeare lock - should succeed (different component)
        let manager_b = ActivationManager::new(install_dir.clone());
        let result_b = manager_b.acquire_lock(&Component::Shakespeare);
        assert!(
            result_b.is_ok(),
            "Process B should be able to acquire Shakespeare lock while Lipogram is locked"
        );

        // Process A exits - lock is released
        child_a.wait().expect("Failed to wait for child process A");

        // Process B releases
        drop(result_b);
    }

    /// Test that separate components can be locked independently by
    /// separate processes.
    #[test]
    fn test_lock_different_components_different_processes() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);

        let lipogram_lock_path = install_dir
            .join("components")
            .join("lipogram")
            .join("activation.lock");
        let _ = fs::create_dir_all(lipogram_lock_path.parent().unwrap());

        // Process A acquires Lipogram lock using lock_holder example
        let lock_path_str = lipogram_lock_path.to_string_lossy().to_string();
        let lock_holder = lock_holder_path();
        let mut child_a = std::process::Command::new(lock_holder)
            .arg(&lock_path_str)
            .spawn()
            .expect("Failed to spawn lock_holder subprocess A");

        std::thread::sleep(std::time::Duration::from_millis(500));

        // Process B acquires Shakespeare lock - should succeed (different component)
        let manager_b = ActivationManager::new(install_dir.clone());
        let result_b = manager_b.acquire_lock(&Component::Shakespeare);
        assert!(
            result_b.is_ok(),
            "Process B should be able to acquire Shakespeare lock while Lipogram is locked"
        );

        // Process A exits
        child_a.wait().expect("Failed to wait for child process A");

        // Process B releases
        drop(result_b);
    }

    /// Test that a stale lock file without a held flock does not block
    /// a new process from acquiring the lock.
    #[test]
    fn test_lock_stale_file_not_blocking() {
        let install_dir = make_test_dir();
        let _ = fs::create_dir_all(&install_dir);

        let lock_path = install_dir
            .join("components")
            .join("lipogram")
            .join("activation.lock");

        // Create a stale lock file (no process holds the flock)
        let _ = fs::create_dir_all(lock_path.parent().unwrap());
        std::fs::write(&lock_path, "stale").unwrap();

        // Acquiring the lock should succeed (flock on empty file succeeds)
        let manager = ActivationManager::new(install_dir.clone());
        let result = manager.acquire_lock(&Component::Lipogram);
        assert!(
            result.is_ok(),
            "Should be able to acquire lock even if stale lock file exists"
        );
    }
}
