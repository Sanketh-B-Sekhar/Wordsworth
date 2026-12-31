# Wordsworth Architecture

## Overview

Wordsworth is a standalone Rust CLI application for installing, managing, updating, repairing, and uninstalling:
- **Lipogram** — the programming language
- **Shakespeare** — its native LLVM compiler

Wordship is independent of both projects. It obtains official release information and binaries from GitHub Releases rather than requiring source code or build environments.

## Module Structure

The project is organized as a single Rust crate (`wordsworth`) with internally separated modules. This keeps dependencies minimal while maintaining clear boundaries for future separation into a workspace if needed.

```
/src/
  main.rs                  # CLI entry point + module declarations + re-exports
  component.rs             # Component identity (Lipogram, Shakespeare) — Phase 4.1
  registry.rs              # Central component registry (ComponentInfo) — Phase 4.1
  version.rs               # Semantic version model — Phase 4.1
  component_state.rs       # Persistent component state (atomic, schema-versioned) — Phase 4.1
  component_manager.rs     # Component management API — Phase 4.1
  os.rs                    # OS and architecture detection
  compatibility.rs         # Lipogram/Shakespeare compatibility resolution
  discovery.rs             # Release discovery (GitHub API, file fixtures)
  download.rs              # Download management with integrity verification
  extraction.rs            # Secure archive extraction (path traversal prevention)
  component_installer.rs   # Exact-version installation engine (sync, no Tokio)
  installation_state.rs    # Installation state persistence (atomic, transitions)
  manifest.rs              # Release manifest parsing and validation
  activation.rs            # Activation/switching/rollback/history with OS-level flock
  safe_activation.rs       # Platform activation, symlink safety, rollback
  asset.rs                 # Release asset representation
  errors.rs                # Structured error types
```

## Key Design Principles

### 1. CLI-First with Guided UX
- Default experience is guided and beginner-friendly
- Advanced users can use flags: `--yes`, `--channel`, `--version`, `--install-dir`
- All commands have sensible defaults

### 2. Release Discovery is Dynamic
- Wordsworth never hardcodes version numbers or download URLs
- It discovers compatible releases from GitHub API or pre-generated manifests
- Forward-compatible schema versioning for release manifests
- Component-isolated asset identification: assets are associated with their
  component via filename convention (`<component>-<version>-<platform>-<arch>`)
  before platform/architecture selection, ensuring Lipogram assets are never
  confused with Shakespeare assets even when both share a release repository

### 3. Safety by Design
- Download into temporary storage
- Verify integrity before installation
- Extract safely (reject path traversal)
- Install into staging directories
- Verify staged installation
- Activate atomically where supported
- Preserve previous working installation
- Roll back automatically after failed activation

### 4. Security Model
- SHA-256 checksums are necessary but not sufficient for publisher authentication
  (an attacker who can replace both asset and checksum can defeat verification)
- Signed release metadata is not yet implemented; production signing keys
  are not available
- Checksums verify asset integrity in transit but do not establish provenance
- Key generation, storage, rotation, and recovery are deferred to future phases

### 5. Platform Support
- Detection is automatic via `std::env::consts`
- macOS ARM64: natively tested
- macOS x86_64: compiles, not natively tested
- Linux ARM64: compiles, not natively tested
- Linux x86_64: compiles, not natively tested
- Windows ARM64: compiles, activation not implemented
- Windows x86_64: compiles, activation not implemented
- Activation via symlink swap is Unix-only (macOS/Linux)

### 6. Version Independence
- Lipogram and Shakespeare have independently managed versions
- Compatibility between versions is respected
- Wordsworth tracks compatibility relationships in release manifests

## Module Boundaries (Rationale)

| Module | Responsibility | Why Separate |
|--------|---------------|--------------|
| `cli` | Command parsing, dispatch, --help, --version | Isolates user-facing logic; easy to swap UI frameworks |
| `os` | OS/arch detection, platform normalization | Platform logic is self-contained and testable |
| `release` | GitHub API integration, manifest fetching, schema evolution | Release protocol may change; isolates network logic |
| `compatibility` | Lipogram/Shakespeare version mapping, compatibility rules | Version compatibility logic may evolve independently |
| `download` | HTTP download with resume, progress reporting, cancellation | Download logic is reuseable and can be swapped (blocking vs async) |
| `verify` | SHA-256 checksum verification, signature verification | Cryptography details may change; isolates security-critical code |
| `archive` | Safe extraction, path traversal prevention, temporary staging | Extraction is platform-specific and security-critical |
| `installation` | Staging directory management, activation, symlink atomics | Installation paths and activation vary by OS |
| `environment` | PATH manipulation, shell integration, env var configuration | Environment modification is platform-specific and risky |
| `state` | Installation state file (JSON), rollback history, active version tracking | State persistence is its own concern; can be swapped without affecting other modules |
| `errors` | Error types, codes, formatting, context | Centralized error handling ensures consistent user messages |
| `logging` | Structured logging, log levels, log file rotation | Logging is cross-cutting concern; isolated for swap-out |

## Phase 4.3: Component Activation, Version Switching, and Safe Rollback

Phase 4.3 extends the component management foundation with activation,
switching, deactivation, rollback, and recovery capabilities:

### `activation.rs` — Activation System

Provides the central activation API with the `ActivationManager` struct:

- `activate(component, version)` — activates an installed version via atomic symlink swap
- `deactivate(component)` — removes the active symlink, preserves all versions
- `switch(component, version)` — switches active version with previous version preservation
- `rollback(component)` — restores the previously active version from history
- `get_active(component)` — returns the currently active version
- `get_history(component)` — returns activation history for a component
- `get_all_history()` — returns activation history for all components
- `recover()` — recovers from interrupted activation operations

**Atomic activation flow:**
1. Validate component and version against registry and state
2. Acquire per-component lock (stale-lock safe)
3. Write journal entry (incomplete)
4. Create temporary symlink, atomically rename to `active`
5. Verify symlink target exists
6. Update and persist component state atomically
7. Mark journal complete, clear journal
8. Record in activation history
9. Release lock

**Locking:** Uses OS-level advisory file locking (`flock(LOCK_EX | LOCK_NB)`
on Unix) via RAII `FileLockGuard`. Locks are automatically released on
process exit (including crashes). Stale lock files without a held flock
do not block new acquisitions.

**Recovery:** On invocation, checks for incomplete journal entries and either
completes or rolls back based on filesystem and state inspection.

### `directory_layout.rs` — Installation Directory Layout

Defines the on-disk structure for managing multiple installed versions of each
component independently:

```
<install-dir>/
  components/
    lipogram/
      versions/
        1.0.0/
        1.1.0/
      active          # symlink to active version directory
      component-state.json
      activation-history.json
      activation.lock   # lock file for serialization

    shakespeare/
      versions/
        1.0.0/
      active
      component-state.json
```

Provides path construction, validation, and traversal prevention for:
- Component directories (`component_dir`)
- Version directories (`version_dir`, `versions_dir`)
- Active version markers (`active_marker_path`)
- Component state files (`component_state_path`)
- Version directory name validation (`validate_version_dir_name`)
- Component directory name validation (`validate_component_dir_name`)

### `component_installer.rs` — Exact-Version Installation

Installs a specifically requested version of a component without automatically
activating it. The `ComponentInstaller` coordinates:

1. Component name parsing and validation
2. Semantic version parsing and validation
3. Directory name validation (path traversal prevention)
4. Already-installed detection
5. Release metadata resolution from `ReleaseSource`
6. Platform/architecture asset resolution
7. Asset download with `download_asset`
8. SHA-256 checksum verification
9. Safe archive extraction with `extract_archive`
10. Extracted installation validation
11. Component state registration (`record_installed_version`)
12. Atomic state persistence (`persist_component_state`)

**Key design decision: Installation and activation are separate operations.**
The installer never activates a newly installed version.

### `component_manager.rs` — Version Inventory APIs

Extended with version inventory methods:
- `newest_installed_version()` — finds the newest installed version using semantic ordering
- `is_version_installed_for_component()` — checks if a version is installed
- `is_version_active()` — checks if a version is the active version
- `is_version_healthy()` — checks if a version is healthy
- `installed_versions_sorted()` — lists installed versions sorted by semver

### CLI: `wordsworth versions`, `wordsworth component install`, and activation commands

Read-only version listing:
- `wordsworth versions` — all components with version status
- `wordsworth versions lipogram` — versions for Lipogram
- `wordsworth versions lipogram --installed` — only installed versions
- `wordsworth versions lipogram --available` — only available versions
- `wordsworth versions lipogram --channel preview` — filter by channel

Exact-version installation:
- `wordsworth component install lipogram --version 1.2.0`
- `wordsworth component install shakespeare --version 1.0.0 --channel preview`

Safe uninstall:
- `wordsworth component uninstall lipogram --version 1.2.0`
- `wordsworth component uninstall shakespeare --version 1.0.0`

Activation commands (Phase 4.3):
- `wordsworth switch lipogram 1.0.0` — switch to version 1.0.0
- `wordsworth deactivate lipogram` — deactivate active version
- `wordsworth rollback lipogram` — rollback to previous version
- `wordsworth active lipogram` — show active version
- `wordsworth active` — show active versions for all components
- `wordsworth history lipogram` — show activation history
- `wordsworth history` — show all activation history

## Phase 4.1: Component Management Foundation

Phase 4.1 establishes the component management foundation with the following modules:

### `component.rs` — Component Identity

Defines the `Component` enum (`Lipogram`, `Shakespeare`) with:
- Stable identifiers and human-readable display names
- Case-insensitive string parsing (`Component::parse("LIPROGRAM")` → `Some(Lipogram)`)
- `Display`, `Debug`, `Clone`, `PartialEq`, `Eq`, `Hash` implementations
- `Serialize` / `Deserialize` support
- `FromStr` implementation for ergonomic parsing
- `Channel` enum (`Stable`, `Preview`) for release channels

### `registry.rs` — Central Component Registry

Maintains `ComponentInfo` for each registered component, describing:
- Component identity and display name
- Repository information (honest about what is verified vs unknown)
- Supported release channels
- Supported platforms (macOS, Linux)
- Compatibility notes (e.g., "Shakespeare 0.1.0 compiles Lipogram 0.1.0 sources")
- Component metadata

Provides lookup functions: `get_component_info`, `list_components`, `is_managed`, `get_supported_channels`, `get_supported_platforms`.

### `version.rs` — Semantic Version Model

Newtype wrapper around `semver::Version` providing:
- Strict semantic version parsing (arbitrary strings rejected)
- Version comparison (`Ord`, `PartialOrd`)
- Prerelease version handling (`is_prerelease`, `is_stable`)
- `Serialize` / `Deserialize` as JSON strings
- `FromStr` implementation
- `VersionError` for invalid version strings

### `component_state.rs` — Persistent Component State

Manages per-component installation state with:
- **Atomic writes** (write-to-temp-then-rename)
- **Safe loading** with missing-state handling (`Ok(None)` when no file exists)
- **Corrupted-state handling** (returns error, does not delete corrupted files)
- **Schema versioning** (`STATE_SCHEMA_VERSION = "1.0.0"`)
- Tracks installed versions, active version, install directory, channel, health
- Functions: `load_component_state`, `persist_component_state`, `new_component_state`, `record_installed_version`, `set_active_version`

### `component_manager.rs` — Component Management API

Provides read-only management operations:
- `list_registered_components()` — all registered components with summaries
- `lookup_component(name)` — case-insensitive component lookup
- `list_installed_versions(component)` — installed versions for a component
- `lookup_installed_version(component, version)` — specific installed version
- `find_active_version(component)` — active version record
- `read_component_status(component)` — NotInstalled / Installed / Active
- `validate_installation_state()` — validates all component states

### CLI: `wordsworth components`

Read-only commands:
- `wordsworth components` — show help
- `wordsworth components list` — list all registered components
- `wordsworth components info lipogram` — detailed info for Lipogram
- `wordsworth components info shakespeare` — detailed info for Shakespeare
- `wordsworth components info <unknown>` — clear error for unknown components

## Future Extension Pathways

- **Workspace split**: When the project grows, split into `wordsworth-core`, `wordsworth-cli`, `wordsworth-bootstrap` crates
- **Async download**: Swap `download` module for async implementation using `reqwest` or `ureq`
- **Keyring integration**: Integrate with system keyring for signature verification key storage
- **Plugin system**: Allow third-party release channel providers via a simple trait interface
- **CI integration**: Add GitHub Actions for release verification and regression testing

## Notes on Lipogram/Shakespeare Versioning

- Lipogram version: `0.1.0` (current), managed independently
- Shakespeare version: `0.1.0` (current), managed independently
- Compatibility: Shakespeare 0.1.0 compiles Lipogram 0.1.0 sources
- Wordsworth tracks compatibility in release manifests
- Future releases may have breaking compatibility; Wordsworth will warn and refuse incompatible combinations