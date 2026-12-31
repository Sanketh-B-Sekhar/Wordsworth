# Wordsworth

Wordsworth is the official installation and toolchain manager for the Lipogram programming language and its native Shakespeare LLVM compiler.

## Overview

Wordsworth installs, manages, updates, repairs, and uninstalls:

- **Lipogram** — the programming language
- **Shakespeare** — its native LLVM compiler

Wordsworth is independent of both projects. It obtains official release information and binaries from GitHub Releases rather than requiring source code or build environments.

## Installation

```bash
cargo build --release
```

The binary is produced at `target/release/wordsworth`.

## Quick Start

```bash
# See available commands
wordsworth --help

# Check version
wordsworth --version

# List registered components
wordsworth components list

# Get info about a component
wordsworth components info lipogram
wordsworth components info shakespeare

# List available versions for a component
wordsworth versions lipogram --available

# Install a specific version (live GitHub releases not yet published for upstream repos)
wordsworth component install lipogram --version 1.0.0

# Check installation status
wordsworth check
```

## Commands

| Command | Description | Status |
|---------|-------------|--------|
| `install` | Install a specific component version using real release discovery | Implemented |
| `update` | Check for and install available updates | Implemented |
| `check` | Verify the installation status of all components | Implemented |
| `doctor` | Run diagnostics and report health | Implemented |
| `repair` | Repair a corrupted installation | Not implemented |
| `list` | List installed and available component versions | Implemented |
| `switch` | Switch between installed component versions | Implemented |
| `uninstall` | Uninstall a specific component version | Implemented |
| `self-update` | Update Wordsworth to the latest version | Not implemented |
| `components` | List and query registered components (Phase 4.1) | Implemented |
| `versions` | List installed and available component versions (Phase 4.2) | Implemented |
| `component install` | Install a specific version of a component (Phase 4.2) | Implemented |
| `component uninstall` | Uninstall a specific version of a component (Phase 4.2) | Implemented |
| `deactivate` | Deactivate a component's active version (Phase 4.3) | Implemented |
| `rollback` | Rollback to a previously active version (Phase 4.3) | Implemented |
| `active` | Show active component versions (Phase 4.3) | Implemented |
| `history` | Show activation history (Phase 4.3) | Implemented |
| `env` | Print shell export commands to add Wordsworth components to PATH | Implemented |
| `help` | Print help message | Implemented |

### `wordsworth env`

```bash
wordsworth env --install-dir /path/to/wordsworth
```

Outputs `export PATH="..."` commands for the active version directories of each
installed component. Use `eval "$(wordsworth env)"` in your shell to make
installed executables available on PATH.

Example:

```bash
eval "$(wordsworth env --install-dir ~/.wordsworth)"
```

If no components are installed, the command prints a message with installation
instructions instead.

### `wordsworth versions` (Phase 4.2 — Read-only)

```
wordsworth versions
wordsworth versions lipogram
wordsworth versions lipogram --installed
wordsworth versions shakespeare --available --channel preview
```

### `wordsworth component install` (Phase 4.2)

```
wordsworth component install lipogram --version 1.2.0
wordsworth component install shakespeare --version 1.0.0 --channel preview
```

These commands install a specific version without automatically activating it.

### `wordsworth component uninstall` (Phase 4.2)

```bash
wordsworth component uninstall lipogram --version 1.2.0
wordsworth component uninstall shakespeare --version 1.0.0
```

Safely uninstalls a specific version of a component. Refuses to remove the
active version — deactivate it first. Validates that the version directory
is inside the component directory before removal, preventing path traversal.
Uses per-component locking to prevent concurrent operations.

### `wordsworth switch` (Phase 4.3)

```
wordsworth switch lipogram 1.0.0
wordsworth switch shakespeare 2.0.0
```

Switches the active version to the specified installed version. The previous
version remains installed and can be switched back to.

### `wordsworth deactivate` (Phase 4.3)

```
wordsworth deactivate lipogram
wordsworth deactivate shakespeare
```

Removes the active version reference while preserving all installed versions.

### `wordsworth rollback` (Phase 4.3)

```
wordsworth rollback lipogram
wordsworth rollback shakespeare
```

Restores the previously active version using activation history.

### `wordsworth active` (Phase 4.3)

```
wordsworth active
wordsworth active lipogram
wordsworth active shakespeare
```

Shows the currently active version for a component or all components.

### `wordsworth history` (Phase 4.3)

```
wordsworth history
wordsworth history lipogram
```

Shows activation history including operations, timestamps, and results.

### `wordsworth components` (Phase 4.1 — Read-only)

```
wordsworth components list
wordsworth components info lipogram
wordsworth components info shakespeare
```

These commands query the component registry and report component metadata. They make no changes to your system.

## Architecture

Wordsworth follows a safety-first design:

1. **Download → Verify → Stage → Activate → Rollback on failure**
2. **Dynamic release discovery** from GitHub API (never hardcodes versions or URLs)
3. **SHA-256 checksum verification** of every downloaded asset
4. **Component-isolated asset identification** via filename convention
5. **User-level installation** by default (no administrator privileges required)
6. **Atomic activation** via symlink swap (macOS/Linux)
7. **Per-component locking** via OS-level `flock` for concurrency safety

See `ARCHITECTURE.md` for the full architecture document.

## Security

See `SECURITY.md` for the threat model and security design.

**Trust boundary:** Wordsworth verifies SHA-256 checksums of downloaded assets against release metadata. However, checksums alone do not authenticate the publisher — an attacker who can replace both the asset and its checksum can defeat verification. Signed release metadata is not yet implemented; production signing keys are not available.

## Release Discovery

Wordsworth discovers releases from GitHub API using a synchronous, blocking HTTP client (no Tokio runtime required). Release discovery:

- **Filters by channel**: stable excludes prereleases and drafts; preview includes only published prereleases
- **Filters by component**: assets are identified by filename convention (`<component>-<version>-<platform>-<arch>.tar.gz`), ensuring Lipogram assets are never confused with Shakespeare assets
- **Filters by platform and architecture**: only assets matching the current host are considered installable
- **Validates checksums**: GitHub SHA-256 digest metadata is parsed and validated; releases without valid digests are skipped
- **Supports offline mode**: cached metadata is used when network is unavailable

## Channels

- **stable**: Only published, non-prerelease, non-draft releases
- **preview**: Only published prerelease releases (not drafts)
- **Drafts are never installable** regardless of channel

## Platform Support

Wordsworth detects and installs for:

- macOS ARM64 (tested natively)
- macOS x86_64 (compiles, not natively tested)
- Linux ARM64 (compiles, not natively tested)
- Linux x86_64 (compiles, not natively tested)
- Windows ARM64 (compiles, activation not implemented)
- Windows x86_64 (compiles, activation not implemented)

Activation via symlink swap is available on Unix-like platforms (macOS, Linux). Windows activation is not implemented.

## Release Artifact Naming

Release artifacts follow the naming convention:

```
wordsworth-<os>-<arch>
```

For example:
- `wordsworth-macos-arm64` — macOS ARM64 binary
- `wordsworth-macos-x86_64` — macOS x86_64 binary

Each release artifact is accompanied by a SHA-256 checksum file
(`<artifact_name>.sha256`) for integrity verification.

## Project Status

- **Phase 1** (complete): Project scaffold, CLI foundation, platform detection
- **Phase 2-3** (complete): Download engine, archive extraction, release manifests, installation engine
- **Phase 4.1** (complete): Component identity, component registry, version model, persistent state, management API, CLI `components` subcommand
- **Phase 4.2** (complete): Component version management, CLI `versions` and `component install/uninstall` subcommands
- **Phase 4.3** (complete): Component activation, switching, deactivation, rollback, history, per-component locking
- **Phase 4.10** (complete): Runtime independence (sync `reqwest::blocking` client, no Tokio runtime), final CLI verification, real `install`/`check`/`doctor`/`list`/`uninstall` commands, `env` added to main help

## License

See the LICENSE file (if present) or contact the project maintainer.