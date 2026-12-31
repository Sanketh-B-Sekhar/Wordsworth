# Release Manifest Schema

Wordsworth uses machine-readable release manifests to discover and verify compatible
releases of Lipogram and Shakespeare.

## Schema Version

| Version | Description |
|---------|-------------|
| `1.0.0` | Initial schema. Baseline for Wordsworth 0.1.0. |

Manifests use semantic versioning for the schema itself. Wordsworth rejects manifests
with unknown schema versions (unless forward-compatible handling is implemented).

## Top-Level Fields

| Field | Type | Description |
|-------|------|-------------|
| `schema_version` | `string` | Must be `"1.0.0"` for this schema. Future-proofing. |
| `channel` | `string` | Release channel: `"stable"` or `"preview"`. |
| `release` | `object` | Contains release-specific data. |
| `generated_at` | `string` | ISO 8601 timestamp of manifest generation. |
| `signature` | `string` | Base64-encoded signature of the manifest JSON (over `schema_version` + `channel` + `release`). |

## Release Object

| Field | Type | Description |
|-------|------|-------------|
| `version` | `string` | Full release version (e.g., `"0.1.0"` or `"0.1.0-preview.1"`). |
| `lipogram_version` | `string` | Lipogram version supported by this release. |
| `shakespeare_version` | `string` | Shakespeare version supported by this release. |
| `compatibility` | `string` | compatibility relationship, e.g., `"lipogram-0.1.0/shakespeare-0.1.0"`. |
| `minimum_os_version` | `string` | Minimum OS version (e.g., `"10.15"`, `"11"`). |
| `platforms` | `object` | Platform-to-asset mapping. Keys are `os-arch` tuples, e.g., `"darwin-arm64"`, `"linux-x86_64"`, `"windows-x86_64"`. |
| `minimum_runtime_components` | `array` | Optional list of required runtime components (e.g., `"llvm-20"`). |

## Platform Asset Object

Each platform key maps to an asset object:

| Field | Type | Description |
|-------|------|-------------|
| `asset_url` | `string` | Download URL for the archive (GitHub Releases API link). |
| `sha256_checksum` | `string` | Lowercase hex SHA-256 checksum of the downloaded archive. |
| `signature` | `string` | Optional Base64-encoded cryptographic signature of the archive. |
| `lipogram_installer` | `string` | Optional path/name within archive for Lipogram installer binary. |
| `shakespeare_installer` | `string` | Optional path/name within archive for Shakespeare compiler binary. |

## Compatibility Resolution

Wordsworth uses the `compatibility` field to determine if a release is compatible with
the currently installed versions of Lipogram and Shakespeare.

- If no Lipogram/Shakespeare is installed, any release is acceptable.
- If Lipogram and/or Shakespeare are installed, Wordsworth selects the release whose
  `compatibility` field matches the installed combination.
- If no matching release is found, Wordsworth warns the user and offers to install an
  incompatible release with `--yes --force`.

## Forward Compatibility

- Wordsworth 0.1.0 reads schema version `1.0.0`.
- Future schema versions (e.g., `1.1.0`, `2.0.0`) will be read with a best-effort approach:
  unknown fields are silently ignored; known fields are required.
- Wordsworth warns if the manifest schema version is newer than what it was designed for,
  but still attempts to parse supported fields.

## Example Manifest

```json
{
  "schema_version": "1.0.0",
  "channel": "stable",
  "release": {
    "version": "0.1.0",
    "lipogram_version": "0.1.0",
    "shakespeare_version": "0.1.0",
    "compatibility": "lipogram-0.1.0/shakespeare-0.1.0",
    "minimum_os_version": "10.15",
    "platforms": {
      "darwin-arm64": {
        "asset_url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/0.1.0/wordsworth-0.1.0-darwin-arm64.tar.gz",
        "sha256_checksum": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "signature": "base64-encoded-rsa-sigma"
      },
      "linux-x86_64": {
        "asset_url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/0.1.0/wordsworth-0.1.0-linux-x86_64.tar.gz",
        "sha256_checksum": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
      }
    },
    "minimum_runtime_components": ["llvm-20"]
  },
  "signature": "base64-encoded-manifest-signature"
}
```

## What Is NOT in the Manifest (Currently)

- Do not hardcode actual release URLs, checksums, or binaries in Wordsworth.
- Wordsworth discovers these dynamically from the GitHub repository or API.
- The manifest schema may be extended in future versions without breaking Wordsworth 0.1.0,
  as unknown fields are ignored.