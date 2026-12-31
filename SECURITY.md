# Security Model

## Threat Model

Wordsworth deals with downloadable binaries and release metadata, creating several
potential attack vectors. This document covers the threat model and mitigations.

### 1. Compromised Release Assets

**Threat:** An attacker who compromises the GitHub repository or Release CDN could
serve malicious binaries as Lipogram or Shakespeare installers.

**Mitigation:**
- SHA-256 checksum verification of every downloaded archive.
- Signed release metadata (preferred) to confirm checksum authenticity.
- If only checksums are available (no signatures), the checksum must be verified
  against the official GitHub Release asset; man-in-the-middle or CDN compromise
  still possible but checksum prevents silent substitution.

### 2. Compromised Manifests

**Threat:** An attacker who can modify the release manifest can redirect downloads
to arbitrary URLs, serve malicious checksums, and specify false version numbers.

**Mitigation:**
- Manifests are fetched over HTTPS from GitHub Releases.
- Manifests MAY include a cryptographic signature, but signature verification is not yet implemented.
- Checksums verify asset integrity but do not establish publisher authenticity.
- Signed release metadata is deferred to a future phase.

### 3. Checksum Substitution

**Threat:** An attacker replaces both the archive and its checksum file, making
SHA-256 verification useless.

**Mitigation:**
- SHA-256 checksum by itself is NOT sufficient authentication if an attacker can
  replace both the asset and its checksum.
- **Solution:** Signed release metadata is planned but not yet implemented.
  When implemented, the manifest itself would be signed with a trusted
  public key. Until then, checksums verify asset integrity but do not
  establish publisher authenticity.
- Wordsworth does NOT yet verify manifest signatures. Checksums verify
  asset integrity but not publisher authenticity.

### 4. Signature Verification

**Goal:** Prevent compromised manifests and assets.

**Key Management:**
- A trusted public verification key is embedded in or bundled with Wordsworth at
  initial install. The key is generated during Wordsworth bootstrap.
- Key generation: RSA-2048 or Ed25519. Key generation is part of the bootstrap
  script, not embedded in Wordsworth source.
- Key storage: Platform-specific secure storage (Keychain on macOS, Credential
  Manager on Windows, Linux keyring).
- Key rotation: Supported via a rotation command; old keys are retained for
  backward-compatible verification of older manifests.
- Key recovery: If a key is lost, a recovery phrase or escrow procedure is required.

**Verification Flow:**
1. Fetch manifest from GitHub Releases over HTTPS.
2. Parse manifest and extract checksums. (Manifest signature verification is not yet implemented.)
3. Download each asset over HTTPS.
4. Verify each asset's SHA-256 checksum against manifest.
5. If checksum mismatch: refuse, roll back, report error.

### 5. Downgrade Attacks

**Threat:** An attacker forces Wordsworth to install older, vulnerable versions
of Lipogram or Shakespeare.

**Mitigation:**
- Wordsworth tracks the highest installed stable version per component.
- Release manifests include channel information (`stable` vs `preview`).
- Wordsworth preferentially selects from the `stable` channel unless explicitly
  requested via `--channel preview`.
- Version comparison uses semantic versioning; pre-release versions are treated
  as distinct from stable versions unless explicitly requested.

### 6. Malicious Archive Contents

**Threat:** A seemingly valid archive contains malicious scripts, binaries, or
post-install hooks that execute after installation.

**Mitigation:**
- Verify archive integrity (SHA-256) before extraction.
- Extract into a staging directory, NOT directly into the installation path.
- Verify the staged installation (check binary signatures, check embedded files).
- Activate only after verification passes.
- Never execute post-extraction hooks unless explicitly authorized.

### 7. Path Traversal

**Threat:** Archive contains files with `../` paths that overwrite arbitrary files
on the system.

**Mitigation:**
- Reject any archive entry whose extracted path would escape the target
  installation directory.
- Normalize all paths before extraction; reject if `..` components remain.
- Only allow extraction of known binary/file types (not scripts, shell configs,
  or executables from untrusted sources without additional vetting).

### 8. Unsafe Executable Replacement

**Threat:** Wordsworth replaces an existing working Lipogram/Shakespeare
installation with a broken or malicious version.

**Mitigation:**
- Preserve the previous working installation before installing the new one.
- Keep a rollback backup (the prior version).
- Activate new installation atomically (e.g., symlink swap).
- If activation fails, automatically roll back to the previous version.
- Verify the staged installation before activation.

### 9. Self-Update Security

## 10. Release Authenticity Design (Phase 3.3)

### Evaluation of Secure Update Frameworks

**The Update Framework (TUF)** was evaluated for authenticating release metadata.
TUF is a mature, widely-adopted framework (used by Docker, Alpine, etc.) that provides
protection against metadata tampering, rollback attacks, and freeze attacks.

**Maintained Rust implementations** (e.g., `tuf`, `updatecask`) were also considered.
These would reduce the burden of implementing TUF from scratch.

### Design Decision: Custom Minimal Signed-Manifest (Phase 2/3)

After evaluation, Wordsworth 0.1.0 will use a **custom minimal signed-manifest
approach** for Phase 2 and Phase 3, with TUF migration planned for Phase 4 when
production signing keys are available.

**Reasons for this decision:**

1. **TUF complexity overhead**: TUF introduces additional complexity (root thresholds,
   snapshot metadata, target switches) that is disproportionate for Wordsworth 0.1.0's
   scope. The custom approach provides immediate value with less complexity.

2. **Production keys not available**: TUF requires a key management infrastructure
   (root keys, snapshot keys, target keys). Production signing keys are not available
   at this time. Implementing TUF without production keys would be speculative.

3. **Incremental approach**: The custom minimal signed-manifest allows Wordsworth to
   have metadata authentication now, with the option to migrate to TUF later.

### Custom Minimal Signed-Manifest Design

**Metadata authentication flow:**

1. **Manifest fetch**: Release manifest fetched from GitHub Releases over HTTPS
2. **Signature verification** (optional, Phase 2/3):
   - Manifest may include a `signature` field (base64-encoded)
   - The signature covers the `schema_version` + `channel` + `release` fields
   - If `signature` is present and valid: metadata is authenticated
   - If `signature` is absent or invalid: metadata is unauthenticated but
     checksums still provide asset integrity
   - **Never** claim unsigned metadata is authenticated

3. **Checksum verification** (always applied):
   - Each asset's SHA-256 checksum is verified against the downloaded archive
   - Checksums are contained within the (potentially unsigned) manifest
   - Checksum verification protects against asset tampering in transit

4. **Clear distinction**:

   - **Metadata authentication**: Verifies the manifest JSON has not been tampered
     with in transit. Provided by optional manifest signature.
   
   - **Asset integrity**: Verifies the downloaded archive has the expected content.
     Provided by SHA-256 checksums in the manifest.
   
   - **Cryptographic authenticity**: Verifies the signatures belong to trusted
     keys. Not yet available (deferred to Phase 4).

**Key management (Phase 2/3):**

- **Development/test keys**: May be embedded for testing purposes only
  - Clearly marked as `#[allow(dead_code)]` and not for production use
  - Never committed to public repositories
  - Separate from production key infrastructure
  
- **Production keys**: Not available for Phase 3.3
  - TUF migration planned for Phase 4 when production keys are available
  - Key generation, storage, and rotation will be documented in Phase 4 design

- **Key verification flow**:
  1. Fetch manifest from GitHub over HTTPS
  2. If manifest has `signature` field: attempt verification
  3. If signature valid: mark metadata as authenticated
  4. If signature invalid OR absent: mark metadata as unauthenticated
  5. **Regardless of signature status**: verify SHA-256 checksums on all assets
  6. Proceed with download only if checksums verify

### Limitations (Phase 2/3)

- Unsigned manifests are **not** claimed to be authenticated
- Checksums verify asset integrity but not provenance/cryptographic authenticity
- No replay attack protection beyond HTTPS
- No root/snapshot key hierarchy (TUF feature, deferred to Phase 4)
- Key rotation mechanism not implemented (TUF feature, deferred)

### Migration Path to TUF (Phase 4)

When production signing keys become available, Wordsworth will migrate from
the custom minimal signed-manifest to TUF with these steps:

1. Add TUF root and snapshot keys
2. Migrate manifest signatures to TUF format
3. Implement key rotation using TUF procedures
4. Add freeze/rollback attack protection
5. Update key management documentation

This migration will be documented in a separate Phase 4 design document.

---



**Threat:** Wordsworth's own self-update mechanism is compromised, causing it
to replace itself with a malicious version.

**Mitigation:**
- Self-update follows the same security model as Lipogram/Shakespeare updates:
  signed manifest, checksum verification.
- Wordsworth never self-updates without user confirmation (unless `--yes` is used).
- Self-update preserves the previous Wordsworth binary as rollback.
- Wordsworth's signature verification key is separate from Lipogram/Shakespeare keys.

## Key Management

### Key Generation (Bootstrap)

```bash
# Generates an Ed25519 key pair for manifest signature verification
# Key is stored in platform-specific secure storage

ed25519-keygen --output private_key.pem
ed25519-keygen --output public_key.pem --public
```

### Key Storage

- **macOS**: iCloud Keychain / macOS Keychain
- **Windows**: Credential Manager / DPAPI
- **Linux**: `$XDG_HOME/wordsworth/keys/` or system keyring (`secret-service`)

### Key Rotation

- Supported via `wordsworth key rotate` command.
- Old keys are retained for backward verification of old manifests.
- Rotation requires user confirmation.
- Recovery: If all keys are lost, a new key pair is generated and a new bootstrap
  is required.

### Key Recovery

- If the verification key is lost, Wordsworth refuses to verify manifests.
- Recovery procedure: user manually provides a trusted public key; Wordsworth
  imports it and resumes verification.
- Recovery is out-of-band (not automated) to prevent key-substitution attacks.

## Security Summary

| Threat | Mitigation |
|--------|-----------|
| Compromised assets | SHA-256 checksum verification |
| Compromised manifests | HTTPS fetch + checksum verification |
| Checksum substitution | SHA-256 checksum verification |
| Downgrade attacks | Channel tracking, version ordering |
| Malicious archives | Staging + verification + atomic activation |
| Path traversal | Path normalization + rejection |
| Unsafe executable replacement | Preserve previous + rollback + atomic activation |
| Self-update compromise | Same security model as component updates |
| Symlink attacks during activation | Atomic symlink swap via temp file + rename |
| Path traversal in activation targets | Canonical path verification ensures target stays within component directory |
| Concurrent activation races | Per-component lock files with stale-lock detection |
| Activation state corruption | Atomic state writes (write-to-temp-then-rename), journal-based recovery |
| Activation of damaged installations | Health check before activation; damaged versions rejected |
| Interrupted activation | Recovery journal detects and completes or rolls back incomplete operations |

## Activation Security Model

Activation uses Unix symlinks for atomic version switching on macOS/Linux:

1. **Atomic swap**: A temporary symlink is created with a unique name, then
   atomically renamed to `active`. This ensures no partial activation state
   is ever visible.

2. **Path validation**: Before activation, the target version directory's
   canonical path is verified to be within the component directory, preventing
   path traversal attacks.

3. **Health verification**: Versions marked as damaged or corrupted in state
   are refused activation.

4. **Lock serialization**: Per-component lock files prevent concurrent activation
   operations. Stale locks (dead PID) are automatically reclaimed.

5. **Recovery**: An activation journal records pending operations. If Wordsworth
   is interrupted during activation, the next invocation detects the incomplete
   operation and either completes it or rolls back to the previous state.

**Platform limitations:** Windows activation uses a placeholder strategy and is
not fully implemented. Symlink-based activation is only available on Unix-like
platforms.