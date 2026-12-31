# Testing Strategy

Wordsworth's testing strategy covers unit tests, integration tests, manifest validation,
compatibility resolution, platform detection, installation state tracking, and security
testing. The goal is meaningful tests that catch real bugs without fabricating results.

## Unit Testing Strategy

### Scope
Unit tests test individual modules in isolation with controlled inputs and outputs.
Each module has a well-defined set of unit tests.

### Test Organization
- Tests are placed in `src/` modules (e.g., `src/cli/tests.rs`, `src/os/tests.rs`).
- Each module's public API is unit-tested.
- Use `#[cfg(test)]` modules within source files for small tests.
- Larger test suites use `cargo test --all-targets`.

### Expected Unit Test Topics
- OS/architecture detection returns correct values for the host platform.
- Version string parsing produces expected `Semver` structs.
- Error types have correct display formatting.
- Checksum computation is deterministic.
- Manifest field parsing produces expected types.
- Platform normalization is consistent.

### Example Unit Test Pattern
```rust
#[cfg(test)]
mod tests {
    use wordsworth::os::detect_platform;

    #[test]
    fn detect_platform_returns_darwin_on_macos() {
        let platform = detect_platform();
        assert_eq!(platform.os, "darwin");
        assert_eq!(platform.arch, "arm64"); // or "x86_64"
    }
}
```
```

## Integration Testing Strategy

### Scope
Integration tests test end-to-end workflows: manifest fetching, download, verification,
installation, and activation. These require network access (or mocks) and a real
installation environment.

### Test Organization
- Integration tests are in `tests/` directory at the crate level.
- Each test exercises a complete command path.
- Tests use `cargo test --all-targets` or `cargo test --test <name>`.

### Expected Integration Test Topics
- `wordsworth install --help` runs without error.
- `wordsworth --help` displays correct usage information.
- `wordsworth --version` outputs the correct version.
- Installing a release to a temporary directory produces working binaries.
- Update workflow detects newer versions.
- Rollback after failed activation works correctly.
- Uninstall removes binaries and restores PATH.

### Example Integration Test Pattern
```rust
#[cfg(test)]
mod integration {
    use wordsworth::cli::{install, self};
    use std::process::Command;

    #[test]
    fn install_shows_help() {
        let output = Command::new("wordsworth")
            .args(&["install", "--help"])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("Install Lipogram and/or Shakespeare"));
    }
}
```
```

## Manifest Validation Tests

### Scope
Tests that validate release manifests are parsed correctly, contain required fields,
and conform to the schema.

### Test Organization
- Test data: JSON manifest files stored in `tests/data/manifests/`.
- Each manifest is either valid (should parse successfully) or invalid (should fail).
- Validation is performed with `cargo test --all-targets`.

### Expected Test Topics
- Valid manifest with all required fields parses successfully.
- Missing `schema_version` fails validation.
- Unknown `schema_version` is handled gracefully (warning, not crash).
- Missing `channel` field defaults to `"stable"`.
- Missing `release` field fails validation.
- Missing `signature` field is optional (warning, not crash for 1.0.0).
- Invalid JSON fails parse.
- Manifest with missing platform for current OS reports incompatibility.

### Example Manifest Test Pattern
```rust
#[test]
fn valid_manifest_parses() {
    let manifest = include_str!("tests/data/manifests/valid_1.0.0.json");
    let result = wordsworth::release::parse_manifest(manifest);
    assert!(result.is_ok());
}

#[test]
fn missing_schema_version_fails() {
    let manifest = r#"{}"#;
    let result = wordsworth::release::parse_manifest(manifest);
    assert!(result.is_err());
}
```
```

## Compatibility Resolution Tests

### Scope
Tests that Wordsworth correctly resolves Lipogram/Shakespeare compatibility,
selects compatible releases, and warns on incompatibility.

### Test Organization
- Use test manifests with various compatibility fields.
- Test with no installed components, one component, and both components.
- Test with compatible and incompatible version combinations.

### Expected Test Topics
- No installed components: any release is acceptable.
- One component installed: release matches that component is preferred.
- Both installed at compatible versions: release with matching compatibility is selected.
- Both installed at incompatible versions: warning is displayed, `--force` required.
- `--channel preview` includes preview releases in selection.

### Example Compatibility Test Pattern
```rust
#[test]
fn compatible_versions_selected() {
    let lipogram = Some("0.1.0".to_string());
    let shakespeare = Some("0.1.0".to_string());
    let release = wordsworth::release::Latest {
        version: "0.1.0".to_string(),
        compatibility: "lipogram-0.1.0/shakespeare-0.1.0".to_string(),
    };
    let result = wordsworth::compatibility::is_compatible(release, lipogram, shakespeare);
    assert!(result);
}

#[test]
fn incompatible_versions_warn() {
    let lipogram = Some("0.1.0".to_string());
    let shakespeare = Some("0.2.0".to_string());
    let release = wordsworth::release::Latest {
        version: "0.2.0".to_string(),
        compatibility: "lipogram-0.2.0/shakespeare-0.2.0".to_string(),
    };
    let result = wordsworth::compatibility::is_compatible(release, lipogram, shakespeare);
    assert!(!result);
}
```
```

## Platform Detection Tests

### Scope
Tests that Wordsworth correctly detects the OS and architecture.

### Test Organization
- Test on the host platform (macOS ARM64 in this environment).
- Platform detection is deterministic for the host.
- Future: cross-platform testing via CI.

### Expected Test Topics
- `wordsworth os detect` returns the correct platform.
- Architecture is detected as `arm64` or `x86_64`.
- OS is detected as `darwin`, `linux`, or `windows`.
- Detection is consistent across multiple calls.

### Example Platform Test Pattern
```rust
#[test]
fn platform_detection_is_consistent() {
    let platform1 = wordsworth::os::detect_platform();
    let platform2 = wordsworth::os::detect_platform();
    assert_eq!(platform1, platform2);
}
```
```

## Installation-State Tests

### Scope
Tests that Wordsworth's installation state tracking (version tracking, rollback history,
active symlink) is correct.

### Test Organization
- Use a temporary directory for each test to avoid side effects.
- State is stored in JSON files; tests verify JSON round-trip.
- Tests clean up after themselves.

### Expected Test Topics
- Installation state JSON is written and read correctly.
- Active version is tracked after installation.
- Rollback history is maintained.
- Switching between versions updates the active version.
- Uninstall clears state appropriately.

### Example State Test Pattern
```rust
#[test]
fn state_json_roundtrip() {
    let state = wordsworth::state::InstallState {
        lipogram_version: Some("0.1.0".to_string()),
        shakespeare_version: Some("0.1.0".to_string()),
        active_version: "0.1.0".to_string(),
    };
    let json = serde_json::to_string(&state).unwrap();
    let parsed: wordsworth::state::InstallState = serde_json::from_str(&json).unwrap();
    assert_eq!(state, parsed);
}
```
```

## Security Testing Strategy

### Scope
Tests that verify Wordsworth's security model is upheld: checksum verification,
signature verification, path traversal prevention, and downgrade attack prevention.

### Test Organization
- Security tests are in a `tests/security/` subdirectory or marked with `#[cfg(test)]`.
- Tests use mock manifests and assets.
- Some security tests intentionally trigger failure modes to verify correct behavior.

### Expected Test Topics
- Invalid checksum: installation is rejected, error is reported.
- Missing checksum: warning displayed, user confirmation required.
- Invalid manifest signature: installation refused, `--trust-untrusted` required.
- Path traversal in archive: entries are rejected, extraction aborts.
- Downgrade attack: Wordsworth refuses to install older version than currently installed
  without `--force`.
- Tampered download: detected via checksum mismatch.

### Example Security Test Pattern
```rust
#[test]
fn invalid_checksum_rejected() {
    let manifest = include_str!("tests/data/manifests/invalid_checksum.json");
    let result = wordsworth::release::parse_and_validate(manifest);
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("checksum"));
}

#[test]
fn path_traversal_rejected() {
    let archive = include_bytes!("tests/data/archives/path_traversal.tar.gz");
    let result = wordsworth::archive::extract(archive, temp_dir);
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("path traversal"));
}
```
```

## Failure-Injection Testing Strategy

### Scope
Intentionally induce failures to verify Wordsworth's error handling and recovery.

### Methods
- Simulate network failures (block DNS, throttle bandwidth).
- Corrupt downloaded archives (modify checksum or archive contents).
- Provide manifests with invalid signatures.
- Create archives with path traversal entries.
- Simulate insufficient disk space.
- Simulate permission errors (run as non-root, attempt user-level install).

### Expected Behavior
- All failure modes are gracefully handled.
- User is informed of the failure and what to do.
- No partial or corrupt state is left behind (or left in a known recoverable state).
- Rollback works when applicable.
- `--yes` flag behaves correctly (skips confirmations, may skip some safety checks).

### Example Failure-Injection Pattern
```rust
#[test]
fn network_failure_handled() {
    // Mock the GitHub API to return a network error.
    // Wordsworth should report the error and offer to retry.
    let result = wordsworth::release::fetch_manifest("https://invalid.example.com/manifest");
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("network"));
}
```