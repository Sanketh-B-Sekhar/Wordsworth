# CLI Design

Wordsworth is a CLI-first tool for installing and managing Lipogram and Shakespeare.

## Commands

### `wordsworth`

```
Usage: wordsworth [OPTIONS] <command>

Commands:
  install      Install or update Lipogram and/or Shakespeare
  update       Check for and install available updates
  check        Check the current state of the installation
  doctor       Run diagnostics and report health
  repair       Repair a corrupted installation
  list         List installed versions
  switch       Switch between installed versions
  uninstall    Uninstall Lipogram and/or Shakespeare
  self-update  Update Wordsworth to the latest version
  components   List and query registered components (Phase 4.1)
  help         Print this message or help for a specific command
```

### `wordsworth install`

```
Install Lipogram and/or Shakespeare.

This is a guided workflow command that reports installation progress.
For exact-version installation, use `wordsworth component install`.

Flags:
  --install-dir <dir>        Custom installation directory (default: user-level)
```

**Behavior:**
- Detects the platform and reports it
- Checks release discovery
- Reports installation progress
- Use `wordsworth check` to verify the installation

### `wordsworth component install`

```
Install a specific version of a component.

Arguments:
  name         Component name: lipogram or shakespeare

Flags:
  --version    Exact semantic version to install (required)
  --channel    Release channel: "stable" or "preview" (default: "stable")
  --install-dir <dir>  Custom installation directory
  --yes        Skip safety confirmations
```

**Behavior:**
- Installs a specifically requested version of a component
- Does NOT automatically activate the installed version
- Does not overwrite an existing version directory
- Verifies SHA-256 checksum of downloaded assets
- Safely extracts archives with path traversal prevention

### `wordsworth update`

``` 
Check for and install available updates.

Flags:
  --channel <channel>        Release channel (default: "stable")
  --yes                      Skip safety confirmations
  --install-dir <dir>        Custom installation directory
```

**Behavior:**
- Checks for available updates for registered components
- Reports whether updates are available
- With `--yes`, installs available updates automatically

### `wordsworth check`

``` 
Check the current installation state.

Flags: none
```

**Behavior:**
- Reports whether each component is installed and active
- Reports installation directory

### `wordsworth doctor`

```
Run comprehensive diagnostics on the environment.

Flags:
  --lipogram   Diagnose Lipogram only
  --shakespeare  Diagnose Shakespeare only
  --full       Full check including environment, paths, dependencies
```

**Behavior:**
- Checks Rust toolchain availability
- Checks OS and architecture
- Checks installed Lipogram/Shakespeare versions
- Verifies PATH configuration
- Runs compatibility checks
- Reports findings with recommendations

### `wordsworth repair`

```
Repair a corrupted or broken installation.

Flags:
  --lipogram   Repair Lipogram only
  --shakespeare  Repair Shakespeare only
  --yes        Skip confirmations
```

**Behavior:**
- Detects corruption (missing binaries, mismatched versions, broken PATH)
- Attempts automatic repair (re-download, re-install)
- Preserves user data and configurations where possible
- Falls back to fresh installation if repair is not possible

### `wordsworth list`

```
List installed versions.

Flags:
  --lipogram   List only Lipogram versions
  --shakespeare  List only Shakespeare versions
  --installed  Show only installed versions (default)
  --available  Show available versions from release manifests
```

**Behavior:**
- Shows all installed versions of Lipogram and/or Shakespeare
- Shows available versions from release manifests
- Displays version, installation date, channel, and compatibility info

### `wordsworth switch`

```
Switch between installed versions.

Flags:
  --lipogram     Switch Lipogram version only
  --shakespeare  Switch Shakespeare version only
  --yes          Skip confirmations
```

**Behavior:**
- Lists installed versions if none specified
- Swaps the active version symlink/pointing
- Updates PATH to point to the new version
- Rolls back on failure

### `wordsworth uninstall`

```
Uninstall Lipogram and/or Shakespeare.

Flags:
  --lipogram   Uninstall Lipogram only
  --shakespeare  Uninstall Shakespeare only
  --yes        Skip confirmations
  --keep-state  Preserve installation state tracking
```

**Behavior:**
- Removes binaries from the installation directory
- Optionally removes state tracking
- Restores PATH if it was modified by Wordsworth
- Leaves unrelated user files untouched
- With `--yes`, skips confirmation prompt

### `wordsworth self-update`

```
Update Wordsworth to the latest version.

Flags:
  --yes        Skip confirmations
  --channel    Update channel (stable/preview)
```

**Behavior:**
- Fetches the latest Wordsworth binary from GitHub Releases
- Verifies signature/checksum (same model as Lipogram/Shakespeare)
- Backs up the current Wordsworth binary
- Atomically replaces the binary
- Roll back on failure

### `wordsworth components` (Phase 4.1 — Read-only)

```
Usage: wordsworth components <subcommand>

Subcommands:
  list        List all registered components
  info <name> Show detailed information about a component
```

**Behavior:**
- All commands are read-only — no changes to your system
- `list` shows all registered components with display name, channels, platforms, repository, and metadata
- `info <name>` shows detailed information for a specific component (case-insensitive)
- Unknown component names produce a clear error with the list of known components

**Examples:**
```
wordsworth components list
wordsworth components info lipogram
wordsworth components info shakespeare
```

### `wordsworth versions` (Phase 4.2 — Read-only)

```
Usage: wordsworth versions [component] [options]

Arguments:
  component    Component name: lipogram or shakespeare (optional)

Options:
  --installed  Show only installed versions
  --available  Show only available versions (requires release metadata)
  --channel    Release channel: stable or preview (default: stable)
```

**Behavior:**
- All commands are read-only — no changes to your system
- Without a component argument, lists all registered components with their version status
- With a component argument, shows detailed version information for that component
- `--installed` filters to only locally installed versions
- `--available` filters to only versions available from release metadata
- `--channel` filters available versions by release channel
- Installed-version listing works without network access
- Available-version listing requires release metadata (fixtures or network)

**Examples:**
```
wordsworth versions
wordsworth versions lipogram
wordsworth versions lipogram --installed
wordsworth versions lipogram --available
wordsworth versions lipogram --channel preview
```

### `wordsworth component install` (Phase 4.2)

```
Usage: wordsworth component install <name> --version <version> [options]

Arguments:
  name         Component name: lipogram or shakespeare

Options:
  --version    Exact semantic version to install (required)
  --channel    Release channel: stable or preview (default: stable)
  --yes        Skip safety confirmations
  --install-dir Custom installation directory
```

**Behavior:**
- Installs a specifically requested version of a component
- Does NOT automatically activate the installed version
- Installation and activation are separate operations
- Does not overwrite an existing version directory
- Reports clearly if the version is already installed
- Requires release metadata for the requested version
- Verifies SHA-256 checksum of downloaded assets
- Safely extracts archives with path traversal prevention

**Examples:**
```
wordsworth component install lipogram --version 1.2.0
wordsworth component install shakespeare --version 1.0.0 --channel preview
```

### `wordsworth switch` (Phase 4.3)

```
Usage: wordsworth switch <name> <version>

Arguments:
  name      Component name: lipogram or shakespeare
  version   Exact semantic version to switch to
```

**Behavior:**
- Switches the active version to the specified installed version
- The previous active version remains installed
- Does not download anything — version must already be installed
- Does not modify release-channel preferences
- Switching to the already-active version is handled gracefully

**Examples:**
```
wordsworth switch lipogram 1.0.0
wordsworth switch shakespeare 2.0.0
```

### `wordsworth deactivate` (Phase 4.3)

```
Usage: wordsworth deactivate <name>

Arguments:
  name      Component name: lipogram or shakespeare
```

**Behavior:**
- Removes the active version reference for a component
- Preserves all installed versions
- Does not delete any installation directories
- Reports if component was not active

**Examples:**
```
wordsworth deactivate lipogram
wordsworth deactivate shakespeare
```

### `wordsworth rollback` (Phase 4.3)

```
Usage: wordsworth rollback <name>

Arguments:
  name      Component name: lipogram or shakespeare
```

**Behavior:**
- Restores the previously active version using activation history
- Verifies the rollback target still exists and is valid
- Does not delete the currently installed version
- Reports if no rollback target is available

**Examples:**
```
wordsworth rollback lipogram
wordsworth rollback shakespeare
```

### `wordsworth update` (Phase 4.3)

```
Usage: wordsworth update [component] [options]

Arguments:
  component  Component name: lipogram or shakespeare (optional)

Options:
  --version    Exact semantic version to update to
  --channel    Release channel: stable or preview (default: stable)
  --all        Check/update all components
  --dry-run    Show what would be done without making changes
  --check      Check for available updates without installing

**Behavior:**
- Checks for available updates for registered components
- Without arguments, shows available updates for all components
- With a component argument, shows updates for that component only
- --version installs a specific version
- --check reports available updates without making changes
- --dry-run shows what would be done without making changes
- Installed versions are preserved; new versions are installed alongside

**Examples:**
```
wordsworth update --check
wordsworth update lipogram --version 2.0.0
wordsworth update --all --dry-run
```

### `wordsworth active` (Phase 4.3)

```
Usage: wordsworth active [name]

Arguments:
  name      Component name: lipogram or shakespeare (optional)
```

**Behavior:**
- Shows the currently active version for a component
- Without a component argument, shows active versions for all components
- Reports if a component is not active

**Examples:**
```
wordsworth active
wordsworth active lipogram
wordsworth active shakespeare
```

### `wordsworth history` (Phase 4.3)

```
Usage: wordsworth history [name]

Arguments:
  name      Component name: lipogram or shakespeare (optional)
```

**Behavior:**
- Shows activation history including operations, timestamps, and results
- Without a component argument, shows history for all components
- History is read-only and does not modify state

**Examples:**
```
wordsworth history
wordsworth history lipogram
```

## Exit Codes

| Code | Meaning |
|------|---------|
| 0 | Success / healthy |
| 1 | General error / failure |
| 2 | Validation error (invalid arguments, version mismatch) |
| 3 | Installation not found / not installed |
| 4 | Download failure |
| 5 | Integrity verification failure (checksum/signature mismatch) |
| 6 | Permission error (insufficient privileges) |
| 7 | User cancelled / confirmation refused |

## Safety Confirmations

High-risk operations (install, uninstall, self-update, repair) require confirmation
by default. The `--yes` flag skips all confirmations.

Operations that modify PATH, replace binaries, or remove installations require
confirmation unless `--yes` is used.

For `install`, the confirmation prompt shows:
- Which components will be installed
- Which versions (or "latest compatible")
- Installation directory
- Whether existing installations will be preserved

For `uninstall`, the confirmation prompt shows:
- Which components will be uninstalled
- Whether PATH will be restored
- Whether state tracking will be preserved

Users can configure a default `--yes` behavior via an environment variable or
config file (future feature).

## Error Handling

Errors use structured error types with exit codes:
- `wordsworth install --lipogram 2>&1; echo $?` returns appropriate exit code
- Error messages are descriptive and actionable
- Errors include error codes for programmatic parsing