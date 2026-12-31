# Compatibility Design

Wordsworth manages two independently-versioned components: Lipogram (the language)
and Shakespeare (the compiler). Compatibility between their versions must be respected.

## Version Model

Each component has an independent version following semantic versioning:
- `Lipogram` version: e.g., `0.1.0`, `0.2.0`, `1.0.0-beta.1`
- `Shakespeare` version: e.g., `0.1.0`, `0.2.0`

Wordsworth tracks both versions independently and reports both in all commands.

## Compatibility Matrix

A release manifest includes a `compatibility` field that describes which Lipogram
and Shakespeare versions work together.

| Compatibility String | Meaning |
|---------------------|---------|
| `lipogram-0.1.0/shakespeare-0.1.0` | Lipogram 0.1.0 + Shakespeare 0.1.0 (tested combination) |
| `lipogram-0.1.0/shakespeare-0.2.0` | Lipogram 0.1.0 + Shakespeare 0.2.0 (may or may not work) |
| `*` | Any combination (unspecified; Wordsworth warns) |

Wordsworth uses the `compatibility` field to:

1. **Select compatible releases**: When installing, Wordsworth prefers releases
   whose compatibility field matches the currently installed versions.
2. **Warn on incompatibility**: If no compatible release is found, Wordsworth warns
   the user and offers to install with `--force`.
3. **Report compatibility status**: `wordsworth check` and `wordsworth list` report
   the compatibility status of installed versions.

## Forward and Backward Compatibility

- **Backward compatible**: Newer Lipogram source code compiles with older Shakespeare
  (deferred feature; Shakespeare 0.1.0 is the baseline).
- **Forward compatible**: Older Lipogram source code compiles with newer Shakespeare
  (deferred feature; may produce errors with new language features).
- **Breaking changes**: Major version bumps (e.g., 0.x.y -> 1.0.0) may introduce
  incompatibility. Wordsworth warns and requires explicit confirmation.

## Version Ranges

Wordsworth does NOT currently support version ranges (e.g., "install latest 0.1.x").
Users must specify exact versions or use "latest compatible."

Wordsworth may support range queries in future versions via the compatibility field.

## Example Compatibility Scenarios

### Scenario 1: Fresh Install (nothing installed)
```
Wordsworth has no installed components.
Any compatible release is acceptable.
Wordsworth selects the latest stable release.
```

### Scenario 2: Lipogram Installed, Shakespeare Not
```
Lipogram 0.1.0 is installed.
Wordsworth looks for a release where:
  - compatibility includes lipogram-0.1.0
  - shakespeare_version is optional (or matches a compatible Shakespeare)
Wordsworth may install Shakespeare as part of the same operation.
```

### Scenario 3: Both Installed at Compatible Versions
```
Lipogram 0.1.0 + Shakespeare 0.1.0 are installed.
Wordsworth verifies compatibility matches.
Wordsworth reports "Installed versions are compatible."
Wordsworth offers to install the same version (no change) or a newer compatible release.
```

### Scenario 4: Both Installed at Incompatible Versions
```
Lipogram 0.1.0 + Shakespeare 0.2.0 are installed.
Wordsworth detects the mismatch.
Wordsworth warns: "WARNING: Lipogram 0.1.0 and Shakespeare 0.2.0 may be incompatible."
Wordsworth offers:
  - Run `wordsworth repair` to fix the compatibility.
  - Install a new compatible release (replaces one or both).
  - Ignore with `--force`.
```

### Scenario 5: Update to Newer Versions
```
Installed: Lipogram 0.1.0 + Shakespeare 0.1.0.
Wordsworth finds: release with version 0.2.0, compatibility "lipogram-0.2.0/shakespeare-0.2.0".
Wordsworth: "A newer compatible release (0.2.0) is available. Current: 0.1.0. Update?"
```

## Version Comparison

Wordsworth uses semantic versioning comparison for:
- Determining if a newer version is available.
- Deciding whether to offer an update.
- Rolling back to a previous version if the new one is broken.

Comparison follows `semver` conventions:
- `0.1.0` < `0.2.0` < `0.10.0` < `1.0.0`
- Pre-release versions (e.g., `0.1.0-alpha`) are treated as distinct from release versions.
- By default, Wordsworth only considers `stable` channel versions; `preview` versions
  require `--channel preview`.

## Wordsworth's Own Version

Wordsworth also has its own version (e.g., `0.1.0`), which is separate from
Lipogram and Shakespeare versions. Wordsworth's version is displayed via
`wordsworth --version` and tracked in the installation state.

Wordsworth's version is incremented for:
- New features or commands.
- Changes to the release manifest schema.
- Changes to the CLI structure.
- Bug fixes that affect user-visible behavior.