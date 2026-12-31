# Installation Design

Wordsworth's installation engine is designed around safety, atomicity, and rollback.
Every operation follows a strict protocol to prevent data loss and corruption.

## Core Principles

### 1. Download into Temporary Storage
- All archives are downloaded to a temporary directory (OS temp path).
- Download progress is reported to stderr/stdout.
- If the download is interrupted, Wordsworth resumes from the byte offset where it left off.
- If the download fails completely, the partial file is discarded.

### 2. Verify Integrity Before Installation
- After download completes, SHA-256 checksum is computed and compared against
  the manifest's checksum.
- If checksum verification fails, the partial download is discarded and Wordsworth
  reports the error.
- If signed manifests are available, the manifest signature is verified first.

### 3. Extract Safely
- Archives are extracted into a staging directory, NOT the final installation path.
- Path traversal is rejected: any archive entry whose normalized path would escape
  the staging directory is discarded.
- Only regular files and directories are extracted; symlinks, executables, and
  scripts from untrusted archives are not followed or executed.
- Archive members are checked for absolute paths; these are rejected.

### 4. Install into Staging Directories
- The staged installation resides in a temporary directory beneath the staging path.
- The directory structure mirrors the final installation layout.
- A `manifest.json` is written to the staging directory recording:
  - Original release manifest data
  - SHA-256 checksums verified
  - Installation timestamp
  - Source URL

### 5. Verify the Staged Installation
- Before activating, Wordsworth verifies the staged installation:
  - Check that expected binaries exist and are executable
  - Check that version strings match the expected version
  - For Shakespeare: run `shakespeare --version` or `shakespeare check` on a test file
  - For Lipogram: run a basic syntax check
- If verification fails, the staged installation is discarded and Wordsworth
  reports the error, offering to retry or roll back.

### 6. Activate Installations Atomically Where Supported
- On macOS/Linux: atomic activation is achieved via symlink swap.
  - A symlink (e.g., `current`) points to the active installation directory.
  - Activation: update the symlink to point to the new staged directory.
  - This is atomic at the filesystem level (on APFS, ext4, etc.).
- On Windows: atomic activation via move/replace file operations.
- The previous symlink target is preserved as the rollback point.

### 7. Preserve the Previous Working Installation
- Before activation, the currently active installation is identified.
- If a previous version exists, it is moved to a `previous/` subdirectory within
  the installation root (or kept as the symlink target prior to the swap).
- The rollback backup includes all binaries and metadata from the previous version.
- Backup is created atomically (symlink swap preserves this).

### 8. Roll Back Automatically After Failed Activation
- If the activated installation is later found to be non-functional (e.g., binaries
  don't run, compatibility checks fail), Wordsworth automatically rolls back to the
  previous version.
- Rollback is triggered on the next Wordsworth operation, or immediately if the
  user invokes `wordsworth repair`.
- Rollback uses the preserved previous installation; no re-download required.

### 9. Prevent Concurrent Installation Operations
- Wordsworth uses a lock file (`.wordsworth-lock`) in the user's data directory.
- Only one Wordsworth operation runs at a time.
- If another Wordsworth process is detected, the new operation exits with exit code 6
  and a message: "Another Wordsworth operation is in progress. Please wait and try again."
- Lock is released when the operation completes, even on failure or interruption.

### 10. Avoid Modifying Unrelated User Files
- Wordsworth only modifies files in its own installation directory and state directory.
- PATH modifications are scoped to Wordsworth's own shims/bin directories.
- No modification of shell configuration files (`.bashrc`, `.zshrc`, etc.) without
  explicit user consent.
- No modification of system-wide environment files without `--yes` or explicit confirmation.

### 11. Avoid Unnecessary Administrator Privileges
- Default installation is user-level (e.g., `~/wordsworth/`, `~/.local/wordsworth/`).
- No `sudo` or administrator privileges required for normal operation.
- If a task genuinely requires elevated privileges (e.g., system-wide PATH modification),
  Wordsworth prompts the user and explains why.
- On Windows, Wordsworth avoids modifying `PATH` in system registry; uses user-level
  PATH modification instead.

## Error Recovery

### Interrupted Downloads
- If the download is interrupted, Wordsworth resumes from the last known byte offset.
- If the server doesn't support range requests, the download restarts from the beginning.
- Partial downloads are always verified; if verification fails, restart from beginning.

### Network Failures
- Downloads have a reasonable timeout (configurable, default 5 minutes).
- On timeout, Wordsworth reports the failure and offers to retry.
- Failed downloads are discarded; partial files are not kept.

### Disk-Space Limitations
- Before downloading, Wordsworth checks available disk space.
- If insufficient space, Wordsworth reports the shortage and aborts.
- The required space is: archive size + staging buffer (2x archive size for safety).

### Permission Errors
- If a write operation fails due to permissions, Wordsworth reports the error.
- User is asked if they want to try a different installation directory.
- `--yes` skips the prompt and reports the error.

## Rollback Protocol

1. **Before activation**: Preserve the previous working installation as `previous/`.
2. **Activation**: Atomic symlink swap to new staged directory.
3. **Verification after activation**: Wordsworth checks the new installation.
4. **If verification fails**:
   - Roll back: swap symlink back to `previous/`.
   - Report to user: "Installation failed. Rolled back to previous version."
   - Offer to retry with a different version or investigate.
5. **If the user invokes `wordsworth repair`**:
   - Repair attempts to fix the current installation.
   - If repair fails, roll back to previous.
   - If no previous exists, fresh install is offered.

## Example Workflow: Install

```
1. User runs: wordsworth install
2. Wordsworth fetches release manifest from GitHub.
3. Wordsworth discovers latest compatible release for OS/arch.
4. Wordsworth downloads archive to /tmp/wordsworth-*.
5. Wordsworth verifies SHA-256 checksum.
6. Wordsworth extracts archive to staging directory /tmp/wordsworth-stage-*.
7. Wordsworth verifies staged installation (binaries exist, version matches).
8. Wordsworth preserves previous installation: mv current current/previous/
9. Wordsworth activates: atomic symlink swap to staging directory.
10. Wordsworth verifies activated installation.
11. If all success: report "Lipogram 0.1.0 and Shakespeare 0.1.0 installed successfully."
12. If any step fails:
    - Discard staging directory.
    - Restore previous installation if it was preserved.
    - Report error with exit code.
    - Offer to retry or investigate.
```

## Example Workflow: Update

```
1. User runs: wordsworth update
2. Wordsworth fetches release manifest.
3. Wordsworth checks if newer versions are available.
4. If newer versions available: prompt user (or --yes to proceed).
5. If user agrees: steps 4-11 from "Install" workflow execute.
6. If no newer versions: report "You have the latest versions."
7. If check fails: report error, offer to investigate.
```

## Example Workflow: Rollback

```
1. User runs: wordsworth repair (or Wordsworth detects failure auto-rollback)
2. Wordsworth checks if current installation is functional.
3. If current is broken:
   a. Wordsworth swaps symlink back to previous/.
   b. Reports "Rolled back to previous version."
   c. If no previous exists: reports "No rollback available; installing fresh."
4. If current is functional: reports "Installation is healthy. No rollback needed."
```

## Staging Directory Layout

```
/tmp/wordsworth-stage-UUID/
  manifest.json          # Release manifest data, checksums, timestamps
  lipogram/              # Extracted Lipogram binaries/libraries
      lipogram           # The Lipogram interpreter binary
      ...                # Other files
  shakespeare/           # Extracted Shakespeare binaries/libraries
      shakespeare        # The Shakespeare compiler binary
      ...                # Other files
  metadata.json          # Additional install metadata
```

The staging directory is deleted after successful activation (or kept on failure
for debugging, respecting a `--keep-stage` flag if provided).