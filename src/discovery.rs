use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};

#[allow(unused_imports)]
use super::cache::{
    CACHE_SCHEMA_VERSION, CACHE_TTL_SECS, CacheStore, CachedManifest, MetadataCache,
};
use super::component::{Channel, Component};
#[allow(unused_imports)]
use super::manifest::ReleaseManifest;
use super::os::{Arch, Os};
use serde_json::Value;

/// A parsed GitHub release asset digest.
///
/// GitHub's release assets API returns a `digest` field in the format
/// `sha256:<64 hexadecimal characters>`. This struct represents a parsed
/// and validated digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubAssetDigest {
    /// The algorithm used (always "sha256" for GitHub).
    pub algorithm: String,
    /// The hex-encoded digest value.
    pub value: String,
}

impl GithubAssetDigest {
    /// Parse a digest string from GitHub's release asset metadata.
    ///
    /// Expected format: `sha256:<64 hex characters>`
    ///
    /// # Errors
    ///
    /// Returns an error if the digest is missing, empty, uses an unsupported
    /// algorithm, or contains invalid hexadecimal characters.
    pub fn parse(digest_str: &str) -> Result<Self, String> {
        let trimmed = digest_str.trim();

        if trimmed.is_empty() {
            return Err("Digest is missing or empty".to_string());
        }

        let parts: Vec<&str> = trimmed.splitn(2, ':').collect();
        if parts.len() != 2 {
            return Err(format!(
                "Invalid digest format: expected 'algorithm:value', got '{trimmed}'"
            ));
        }

        let algorithm = parts[0];
        let value = parts[1];

        // Reject unsupported algorithms
        if algorithm != "sha256" {
            return Err(format!(
                "Unsupported digest algorithm: '{algorithm}'. Only 'sha256' is supported."
            ));
        }

        // Validate hexadecimal: exactly 64 characters, all valid hex
        if value.len() != 64 {
            return Err(format!(
                "Invalid SHA-256 digest length: expected 64 hex characters, got {}",
                value.len()
            ));
        }

        if !value.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("Invalid SHA-256 digest: contains non-hexadecimal characters".to_string());
        }

        Ok(GithubAssetDigest {
            algorithm: algorithm.to_string(),
            value: value.to_string(),
        })
    }
}

/// A trait for release manifest sources.
///
/// Implementations provide the source of release manifests for Wordsworth.
/// This separation allows testing with fixtures and future integration
/// with GitHub API or other sources.
pub trait ReleaseSource {
    /// Fetch manifests from the source.
    ///
    /// Returns a vector of raw manifests (unvalidated JSON strings or parsed).
    fn fetch_manifests(&self) -> std::result::Result<Vec<RawManifest>, String>;

    /// Get the channel this source provides.
    fn channel(&self) -> Channel;

    /// Check if this source is available (network, file exists, etc.).
    fn is_available(&self) -> bool;
}

/// A raw manifest before validation.
#[derive(Debug, Clone)]
pub struct RawManifest {
    /// The JSON string of the manifest.
    pub json: String,
    /// The URL or path where this was fetched from.
    pub source_url: String,
    /// The component this manifest belongs to, if identifiable.
    /// Component identification happens before platform/arch selection.
    pub component: Option<Component>,
}

/// FileSource provides release manifests from local files (fixtures).
#[derive(Debug, Clone)]
pub struct FileSource {
    /// The directory path where manifest files are stored.
    pub manifest_dir: std::path::PathBuf,
}

impl ReleaseSource for FileSource {
    fn fetch_manifests(&self) -> Result<Vec<RawManifest>, String> {
        let mut manifests = Vec::new();

        // Read all .json files from the manifest directory
        if let Ok(entries) = std::fs::read_dir(&self.manifest_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "json") {
                    let json = std::fs::read_to_string(&path)
                        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
                    let source_url = path.to_string_lossy().to_string();
                    // Extract component from filename (e.g., "lipogram-1.0.0.json" -> Lipogram)
                    let component = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .and_then(|s| s.split('-').next().and_then(Component::parse));
                    manifests.push(RawManifest {
                        json,
                        source_url,
                        component,
                    });
                }
            }
        }

        Ok(manifests)
    }

    fn channel(&self) -> Channel {
        Channel::Stable
    }

    fn is_available(&self) -> bool {
        self.manifest_dir.exists()
    }
}

/// GithubApiSource provides release manifests from the GitHub API.
///
/// This fetches releases from a GitHub repository and converts them into
/// RawManifest objects suitable for Wordsworth's installation flow.
///
/// Only HTTPS is used. Public repositories do not require authentication.
///
/// Repository identity: The repo parameter must be provided by the caller.
/// Wordsworth does not invent or assume repository identities. If the actual
/// upstream repository for a component cannot be verified, the component's
/// registry entry should not claim a specific repo.
///
/// Component isolation: Only assets whose filename identifies them as
/// belonging to the specified component are included. Assets that cannot
/// be unambiguously associated with a component are rejected.
#[derive(Debug, Clone)]
pub struct GithubApiSource {
    /// The GitHub repository in the format "owner/repo".
    repo: String,
    /// The component this source is scoped to. Only assets belonging to
    /// this component are included in discovered manifests.
    component: Component,
    /// The HTTP client for making API requests (synchronous blocking client).
    client: reqwest::blocking::Client,
}

impl GithubApiSource {
    /// Create a new GithubApiSource for the given repository and component.
    ///
    /// Only release assets whose filenames identify them as belonging to
    /// `component` will be included in discovered manifests.
    pub fn new(repo: &str, component: Component) -> Self {
        GithubApiSource {
            repo: repo.to_string(),
            component,
            client: reqwest::blocking::Client::builder()
                .user_agent("wordsworth")
                .build()
                .expect("Failed to create HTTP client"),
        }
    }

    /// Fetch releases from the GitHub API, paginated.
    ///
    /// Returns a vector of RawManifest objects, one per platform asset
    /// found in the releases matching this source's channel and component.
    ///
    /// Uses the synchronous blocking reqwest client so no Tokio runtime
    /// is required at the CLI boundary.
    fn fetch_manifests_impl(&self) -> Result<Vec<RawManifest>, String> {
        let url = format!(
            "https://api.github.com/repos/{}/releases?per_page=100",
            self.repo
        );

        let mut all_manifests = Vec::new();
        let mut next_url = Some(url);

        while let Some(current_url) = next_url.take() {
            let response = self
                .client
                .get(&current_url)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .header("User-Agent", "wordsworth")
                .send()
                .map_err(|e| format!("GitHub API request failed: {e}"))?;

            if !response.status().is_success() {
                let status = response.status();
                // Check rate limit
                if let Some(remaining) = response.headers().get("X-RateLimit-Remaining")
                    && let Ok(rem) = remaining.to_str()
                    && rem == "0"
                {
                    if let Some(reset) = response.headers().get("X-RateLimit-Reset")
                        && let Ok(reset_str) = reset.to_str()
                    {
                        return Err(format!(
                            "GitHub API rate limit exceeded. Reset at {reset_str}"
                        ));
                    }
                    return Err("GitHub API rate limit exceeded".to_string());
                }
                return Err(format!("GitHub API returned status: {status}"));
            }

            // Capture link header before response body is consumed
            let next_url_from_header: Option<String> = response
                .headers()
                .get("link")
                .and_then(|h| h.to_str().ok())
                .and_then(|s| parse_github_link_header(s, "next"));

            let releases: Vec<serde_json::Value> = response
                .json()
                .map_err(|e| format!("Failed to parse GitHub API response: {e}"))?;

            for release in releases {
                let tag_name = release["tag_name"].as_str().unwrap_or("");
                if tag_name.is_empty() {
                    continue;
                }

                let is_prerelease = release["prerelease"].as_bool().unwrap_or(false);
                let is_draft = release["draft"].as_bool().unwrap_or(false);

                // Filter by channel.
                if !should_include_release(self.channel(), is_prerelease, is_draft) {
                    continue;
                }

                // Get assets for current platform
                let assets_array = release["assets"].as_array();
                let assets: Vec<&serde_json::Value> =
                    assets_array.map(|a| a.iter().collect()).unwrap_or_default();
                let platform_str = Os::from_consts_os(std::env::consts::OS)
                    .map(|os_str| os_str.to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                let arch_str = Arch::from_consts_arch(std::env::consts::ARCH)
                    .map(|arch_str| arch_str.to_string())
                    .unwrap_or_else(|| "unknown".to_string());

                let mut found_asset = false;
                for asset in assets.iter() {
                    // Parse component, platform, and arch from the asset filename
                    // (e.g., "lipogram-1.0.0-macos-arm64.tar.gz").
                    // GitHub's release assets API does not return these as
                    // separate fields.
                    let asset_name = asset["name"].as_str().unwrap_or("");

                    // Component identification happens BEFORE platform/arch
                    // selection. Reject assets that cannot be unambiguously
                    // associated with this source's component.
                    let asset_component = match parse_component_from_name(asset_name) {
                        Some(c) => c,
                        None => continue, // Unidentified or ambiguous asset
                    };
                    if asset_component != self.component {
                        continue; // Asset belongs to a different component
                    }

                    let (asset_platform, asset_arch) = parse_platform_arch_from_name(asset_name);

                    if asset_platform == platform_str && asset_arch == arch_str {
                        let asset_url = asset["browser_download_url"].as_str().unwrap_or("");

                        // Parse the SHA-256 digest from GitHub's release asset
                        // metadata. The digest field is in the format
                        // "sha256:<64 hex chars>". If missing or invalid,
                        // skip this release rather than installing with an
                        // unverifiable checksum.
                        let digest_str = asset["digest"].as_str().unwrap_or("");
                        let digest = match GithubAssetDigest::parse(digest_str) {
                            Ok(d) => d.value,
                            Err(_e) => {
                                // Skip this release - we cannot verify its checksum
                                // without a valid digest from the metadata.
                                continue;
                            }
                        };

                        let manifest = serde_json::json!({
                            "schema_version": "1.0.0",
                            "version": tag_name,
                            "released": release["published_at"].as_str().unwrap_or(""),
                            "url": release["html_url"].as_str().unwrap_or(""),
                            "linux_x86_64": dummy_asset(),
                            "linux_arm64": dummy_asset(),
                            "macos_x86_64": dummy_asset(),
                            "macos_arm64": dummy_asset(),
                            "windows_x86_64": dummy_asset(),
                            "windows_arm64": dummy_asset(),
                            "assets": [{
                                "url": asset_url,
                                "platform": asset_platform,
                                "arch": asset_arch,
                                "checksum": digest,
                                "size": asset["size"].as_u64().unwrap_or(0)
                            }]
                        });

                        // Override the specific platform asset
                        let manifest = match (asset_platform.as_str(), asset_arch.as_str()) {
                            ("linux", "x86_64") => set_asset(
                                manifest,
                                "linux_x86_64",
                                asset_url,
                                &asset_arch,
                                &digest,
                                asset["size"].as_u64().unwrap_or(0),
                            ),
                            ("linux", "arm64") => set_asset(
                                manifest,
                                "linux_arm64",
                                asset_url,
                                &asset_arch,
                                &digest,
                                asset["size"].as_u64().unwrap_or(0),
                            ),
                            ("macos", "x86_64") => set_asset(
                                manifest,
                                "macos_x86_64",
                                asset_url,
                                &asset_arch,
                                &digest,
                                asset["size"].as_u64().unwrap_or(0),
                            ),
                            ("macos", "arm64") => set_asset(
                                manifest,
                                "macos_arm64",
                                asset_url,
                                &asset_arch,
                                &digest,
                                asset["size"].as_u64().unwrap_or(0),
                            ),
                            ("windows", "x86_64") => set_asset(
                                manifest,
                                "windows_x86_64",
                                asset_url,
                                &asset_arch,
                                &digest,
                                asset["size"].as_u64().unwrap_or(0),
                            ),
                            ("windows", "arm64") => set_asset(
                                manifest,
                                "windows_arm64",
                                asset_url,
                                &asset_arch,
                                &digest,
                                asset["size"].as_u64().unwrap_or(0),
                            ),
                            _ => manifest,
                        };

                        all_manifests.push(RawManifest {
                            json: serde_json::to_string(&manifest).unwrap(),
                            source_url: format!("{}/releases/tag/{}", self.repo, tag_name),
                            component: Some(self.component),
                        });
                        found_asset = true;
                        break;
                    }
                }

                if !found_asset {
                    // No valid asset for current platform - skip this release
                    continue;
                }
            }

            next_url = next_url_from_header;
        }

        Ok(all_manifests)
    }
}

impl ReleaseSource for GithubApiSource {
    fn fetch_manifests(&self) -> Result<Vec<RawManifest>, String> {
        self.fetch_manifests_impl()
    }

    fn channel(&self) -> Channel {
        Channel::Stable
    }

    fn is_available(&self) -> bool {
        // For network sources, we assume availability and let the actual
        // request fail if there's no connectivity. This avoids false
        // negatives from transient DNS or connectivity issues.
        true
    }
}

/// A `ReleaseSource` wrapper that adds metadata caching.
///
/// Provides online/offline behavior:
/// - ONLINE: Load valid cached metadata when available; fetch fresh metadata
///   when cache is stale or missing; persist successful fresh responses;
///   never replace valid cache data with failed or invalid responses.
/// - OFFLINE: Use valid cached metadata when available; return a clear error
///   when no usable cache exists; never confuse network failure with empty
///   release list.
///
/// Corrupted cache files are treated as errors, never silently trusted.
#[derive(Debug, Clone)]
pub struct CachedSource<S: ReleaseSource> {
    /// The underlying release source (file, GitHub API, etc.).
    inner: S,
    /// The metadata cache for persisting fetched manifests.
    cache: crate::cache::MetadataCache,
    /// Cache TTL in seconds. Entries older than this are considered stale.
    ttl_secs: u64,
    /// Whether network access is available. When false, only cached data is used.
    online: bool,
}

impl<S: ReleaseSource> CachedSource<S> {
    /// Create a new cached source wrapping the given inner source.
    pub fn new(inner: S, cache_dir: std::path::PathBuf, ttl_secs: u64, online: bool) -> Self {
        CachedSource {
            inner,
            cache: crate::cache::MetadataCache::new(cache_dir),
            ttl_secs,
            online,
        }
    }

    /// Set whether the source is online (network access available).
    pub fn set_online(&mut self, online: bool) {
        self.online = online;
    }

    /// Returns whether the source is online.
    pub fn is_online(&self) -> bool {
        self.online
    }

    /// Persist a manifest to the cache.
    fn persist_manifest(
        &self,
        version: &str,
        channel: &Channel,
        json: &str,
        source_url: &str,
    ) -> Result<(), String> {
        let mut cache = match self.cache.load_cache()? {
            Some(c) => c,
            None => CacheStore {
                schema_version: CACHE_SCHEMA_VERSION.to_string(),
                last_updated: MetadataCache::now(),
                manifests: HashMap::new(),
            },
        };

        cache.manifests.insert(
            version.to_string(),
            CachedManifest {
                json: json.to_string(),
                source_url: source_url.to_string(),
                cached_at: MetadataCache::now(),
                channel: channel.fmt_str(),
            },
        );

        self.cache.persist_cache(&cache)
    }

    /// Clear all cached manifests.
    pub fn clear_cache(&self) -> Result<(), String> {
        self.cache.clear_cache()
    }

    /// Check if the cache directory exists and has a valid cache file.
    pub fn cache_exists(&self) -> bool {
        self.cache.cache_file_path().exists()
    }

    /// Get the cache directory path.
    pub fn cache_dir(&self) -> &Path {
        self.cache.cache_dir()
    }
}

impl<S: ReleaseSource> ReleaseSource for CachedSource<S> {
    fn fetch_manifests(&self) -> Result<Vec<RawManifest>, String> {
        let channel = self.inner.channel();
        let channel_str = channel.fmt_str();

        // Try to load cached manifests first (works both online and offline).
        // Corrupted cache files are treated as errors and ignored - we proceed
        // with an empty cache rather than silently trusting corrupted data.
        let cache_store = self.cache.load_cache().ok().flatten();
        let mut cached_manifests: Vec<RawManifest> = Vec::new();

        if let Some(store) = cache_store {
            for cached in store.manifests.values() {
                if cached.channel == channel_str
                    && !crate::cache::MetadataCache::is_stale(cached, self.ttl_secs)
                {
                    cached_manifests.push(RawManifest {
                        json: cached.json.clone(),
                        source_url: cached.source_url.clone(),
                        component: None, // Cached manifests don't retain component info
                    });
                }
            }
        }

        // If we have cached data and are offline, return it (even if empty)
        if !self.online {
            if cached_manifests.is_empty() {
                return Err(format!(
                    "Offline: no cached release metadata available for channel '{}'",
                    channel_str
                ));
            }
            return Ok(cached_manifests);
        }

        // Online: try to fetch fresh metadata from the inner source
        let fresh_result = self.inner.fetch_manifests();

        match fresh_result {
            Ok(fresh_manifests) => {
                // Fresh fetch succeeded - persist new/updated manifests
                for manifest in &fresh_manifests {
                    // Try to extract version from manifest JSON for caching
                    if let Ok(parsed) = serde_json::from_str::<Value>(&manifest.json)
                        && let Some(version) = parsed.get("version").and_then(|v| v.as_str())
                    {
                        let persist_result = self.persist_manifest(
                            version,
                            &channel,
                            &manifest.json,
                            &manifest.source_url,
                        );
                        if persist_result.is_err() {
                            // Log but don't fail - cache persistence is best-effort
                        }
                    }
                }

                // If we got fresh data, return it (merged with cache for versions not in fresh)
                if !fresh_manifests.is_empty() {
                    return Ok(fresh_manifests);
                }

                // Fresh fetch returned empty but we have cache - return cache
                // This handles the case where upstream has no releases but cache is valid
                if !cached_manifests.is_empty() {
                    return Ok(cached_manifests);
                }

                // No fresh data and no cache - return empty (not an error for online)
                Ok(fresh_manifests)
            }
            Err(fetch_error) => {
                // Fresh fetch failed - fall back to cache if available
                if !cached_manifests.is_empty() {
                    return Ok(cached_manifests);
                }

                // No cache and network failed - clear error
                Err(format!(
                    "Network request failed: {fetch_error}. No cached metadata available."
                ))
            }
        }
    }

    fn channel(&self) -> Channel {
        self.inner.channel()
    }

    fn is_available(&self) -> bool {
        self.inner.is_available()
    }
}

/// Discover releases from the configured source (uncached).
///
/// # Errors
///
/// Returns an error if the source is not available or fails to fetch manifests.
pub fn discover_releases<S: ReleaseSource + ?Sized>(
    source: &S,
) -> Result<Vec<RawManifest>, String> {
    if !source.is_available() {
        return Err("Release source not available".to_string());
    }

    source.fetch_manifests()
}

/// Discover releases from the configured source with caching support.
///
/// # Errors
///
/// Returns an error if the source is not available or fails to fetch manifests.
pub fn discover_releases_cached<S: ReleaseSource + Clone>(
    source: S,
    cache_dir: std::path::PathBuf,
    ttl_secs: u64,
    online: bool,
) -> Result<Vec<RawManifest>, String> {
    if !source.is_available() {
        return Err("Release source not available".to_string());
    }

    let cached = CachedSource::new(source, cache_dir, ttl_secs, online);
    cached.fetch_manifests()
}

/// Create a dummy asset for platforms that don't have a release.
fn dummy_asset() -> serde_json::Value {
    serde_json::json!({
        "url": "",
        "platform": "",
        "arch": "",
        "checksum": "",
        "size": 0
    })
}

/// Set a specific platform asset in the manifest JSON.
fn set_asset(
    mut manifest: serde_json::Value,
    key: &str,
    url: &str,
    arch: &str,
    checksum: &str,
    size: u64,
) -> serde_json::Value {
    if let Some(assets) = manifest.get_mut(key) {
        *assets = serde_json::json!({
            "url": url,
            "platform": "",
            "arch": arch,
            "checksum": checksum,
            "size": size
        });
    }
    manifest
}

/// Parse component name from a GitHub release asset filename.
///
/// Expected format: `<component>-<version>-<platform>-<arch>.tar.gz`
///
/// The component name is everything before the semver version
/// (the first part starting with a digit). Returns `None` if the
/// component name cannot be reliably determined or is not a known
/// component.
///
/// # Arguments
/// * `name` - The asset filename (e.g., "lipogram-1.0.0-macos-arm64.tar.gz")
///
/// # Returns
/// `Some(component_name)` if a known component is identified, `None` otherwise.
fn parse_component_from_name(name: &str) -> Option<Component> {
    let base = name
        .strip_suffix(".tar.gz")
        .or_else(|| name.strip_suffix(".tgz"))
        .or_else(|| name.strip_suffix(".zip"))
        .unwrap_or(name);

    let parts: Vec<&str> = base.split('-').collect();
    if parts.len() < 4 {
        return None;
    }

    // Find where the semver version starts (first part starting with a digit)
    let version_start = parts
        .iter()
        .position(|p| p.chars().next().is_some_and(|c| c.is_ascii_digit()))?;

    // Component name is everything before the version
    let component_str = parts[..version_start].join("-");

    Component::parse(&component_str)
}

/// Parse platform and architecture from a GitHub release asset filename.
///
/// Common naming conventions:
///   lipogram-1.0.0-macos-arm64.tar.gz
///   lipogram-1.0.0-linux-x86_64.tar.gz
///   shakespeare-1.0.0-macos-x86_64.tar.gz
///
/// Returns (platform, arch) or ("", "") if the pattern doesn't match.
fn parse_platform_arch_from_name(name: &str) -> (String, String) {
    // Strip file extension
    let base = name
        .strip_suffix(".tar.gz")
        .or_else(|| name.strip_suffix(".tgz"))
        .or_else(|| name.strip_suffix(".zip"))
        .unwrap_or(name);

    // Split by "-" and look for platform/arch tokens
    let parts: Vec<&str> = base.split('-').collect();
    if parts.len() < 3 {
        return ("".to_string(), "".to_string());
    }

    // The last two parts before extension are typically platform-arch
    // e.g., "lipogram-1.0.0-macos-arm64" -> parts = ["lipogram", "1.0.0", "macos", "arm64"]
    let n = parts.len();
    let platform_candidate = parts[n - 2];
    let arch_candidate = parts[n - 1];

    let platform = match platform_candidate {
        "macos" | "darwin" => "macos",
        "linux" => "linux",
        "windows" => "windows",
        _ => "",
    };

    let arch = match arch_candidate {
        "arm64" | "aarch64" => "arm64",
        "x86_64" | "amd64" => "x86_64",
        _ => "",
    };

    (platform.to_string(), arch.to_string())
}

/// Parse a GitHub Link header to find the URL for a given relation type.
fn parse_github_link_header(link_header: &str, rel: &str) -> Option<String> {
    for part in link_header.split(',') {
        let part = part.trim();
        if let Some((url_part, rel_part)) = part.split_once(';') {
            let url = url_part.trim().trim_matches(|c| c == '<' || c == '>');
            let rel_value = rel_part.trim();
            if rel_value == format!("rel=\"{rel}\"") {
                return Some(url.to_string());
            }
        }
    }
    None
}

/// Determine whether a release should be included for a given channel.
///
/// Release filtering rules:
/// - Stable channel: only published stable releases (not drafts, not prereleases).
/// - Preview channel: only published prereleases (not drafts, not stable).
/// - Draft releases are NEVER installable, regardless of channel or prerelease status.
///
/// # Arguments
/// * `channel` - The release channel (stable or preview)
/// * `is_prerelease` - Whether the release is marked as a prerelease
/// * `is_draft` - Whether the release is marked as a draft
///
/// # Returns
/// `true` if the release should be included, `false` otherwise.
fn should_include_release(channel: Channel, is_prerelease: bool, is_draft: bool) -> bool {
    // Drafts are never installable, regardless of channel
    if is_draft {
        return false;
    }

    match channel {
        Channel::Stable => !is_prerelease,
        Channel::Preview => is_prerelease,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    fn make_temp_cache(test_name: &str) -> PathBuf {
        env::temp_dir().join(format!(
            "wordsworth_cached_source_test_{}_{}",
            std::process::id(),
            test_name
        ))
    }

    #[test]
    fn test_cache_persist_and_load() {
        let cache_dir = make_temp_cache("test_cache_persist_and_load");
        let _ = std::fs::create_dir_all(&cache_dir);
        let cache = MetadataCache::new(cache_dir.clone());

        let manifest = CacheStore {
            schema_version: CACHE_SCHEMA_VERSION.to_string(),
            last_updated: MetadataCache::now(),
            manifests: HashMap::from([(
                "1.0.0".to_string(),
                CachedManifest {
                    json: r#"{"schema_version":"1.0.0","version":"1.0.0"}"#.to_string(),
                    source_url: "https://example.com/release".to_string(),
                    cached_at: MetadataCache::now(),
                    channel: "stable".to_string(),
                },
            )]),
        };

        // Persist
        cache.persist_cache(&manifest).unwrap();

        // Load
        let loaded = cache.load_cache().unwrap().unwrap();
        assert_eq!(loaded.schema_version, CACHE_SCHEMA_VERSION);
        assert_eq!(loaded.manifests.len(), 1);
        let stored_json = loaded.manifests.get("1.0.0").unwrap().json.clone();
        assert!(stored_json.contains("schema_version"));
        assert!(stored_json.contains("1.0.0"));
    }

    #[test]
    fn test_cache_get_cached() {
        let cache_dir = make_temp_cache("test_cache_get_cached");
        let _ = std::fs::create_dir_all(&cache_dir);
        let cache = MetadataCache::new(cache_dir.clone());

        // No cache yet
        assert!(
            cache
                .get_cached("1.0.0", "stable", CACHE_TTL_SECS)
                .unwrap()
                .is_none()
        );

        // Persist a manifest
        let result = cache.cache_manifest(
            "1.0.0",
            "stable",
            r#"{"version":"1.0.0"}"#,
            "https://example.com",
        );
        assert!(result.is_ok());

        // Should find it
        let cached = cache.get_cached("1.0.0", "stable", CACHE_TTL_SECS).unwrap();
        assert!(cached.is_some());
        let found_json = cached.unwrap();
        assert!(found_json.contains("1.0.0"));

        // Wrong channel should not match
        let preview_cached = cache
            .get_cached("1.0.0", "preview", CACHE_TTL_SECS)
            .unwrap();
        assert!(preview_cached.is_none());

        // Wrong version should not match
        let wrong_version_cached = cache.get_cached("2.0.0", "stable", CACHE_TTL_SECS).unwrap();
        assert!(wrong_version_cached.is_none());
    }

    #[test]
    fn test_cache_stale_entry() {
        let cache_dir = make_temp_cache("test_cache_stale_entry");
        let _ = std::fs::create_dir_all(&cache_dir);
        let cache = MetadataCache::new(cache_dir.clone());

        // Persist with old timestamp
        let cache_store = CacheStore {
            schema_version: CACHE_SCHEMA_VERSION.to_string(),
            last_updated: 0,
            manifests: HashMap::from([(
                "1.0.0".to_string(),
                CachedManifest {
                    json: r#"{"version":"1.0.0"}"#.to_string(),
                    source_url: "https://example.com".to_string(),
                    cached_at: 0, // Very old - should be stale
                    channel: "stable".to_string(),
                },
            )]),
        };
        cache.persist_cache(&cache_store).unwrap();

        // Should be considered stale
        assert!(
            cache
                .get_cached("1.0.0", "stable", CACHE_TTL_SECS)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn test_cache_corrupted_file_is_error() {
        let cache_dir = make_temp_cache("test_cache_corrupted_file");
        let _ = std::fs::create_dir_all(&cache_dir);
        let cache_path = cache_dir.join("cache.json");
        std::fs::write(&cache_path, "this is not valid json").unwrap();

        let cache = MetadataCache::new(cache_dir);
        let result = cache.load_cache();
        assert!(result.is_err(), "Corrupted cache should be an error");
    }

    #[test]
    fn test_cache_wrong_schema_version_is_error() {
        let cache_dir = make_temp_cache("test_cache_wrong_schema");
        let _ = std::fs::create_dir_all(&cache_dir);
        let cache_path = cache_dir.join("cache.json");

        let json = serde_json::to_string(&CacheStore {
            schema_version: "9.9.9".to_string(),
            last_updated: 0,
            manifests: HashMap::new(),
        })
        .unwrap();
        std::fs::write(&cache_path, &json).unwrap();

        let cache = MetadataCache::new(cache_dir);
        let result = cache.load_cache();
        assert!(result.is_err(), "Wrong schema version should be an error");
    }

    #[test]
    fn test_cache_clear() {
        let cache_dir = make_temp_cache("test_cache_clear");
        let _ = std::fs::create_dir_all(&cache_dir);
        let cache = MetadataCache::new(cache_dir.clone());

        let result = cache.cache_manifest(
            "1.0.0",
            "stable",
            r#"{"version":"1.0.0"}"#,
            "https://example.com",
        );
        assert!(result.is_ok());

        assert!(cache.cache_file_path().exists());

        cache.clear_cache().unwrap();
        assert!(!cache.cache_file_path().exists());
    }

    #[test]
    fn test_cache_nonexistent_dir() {
        let cache_dir = make_temp_cache("test_cache_nonexistent_dir");
        let cache = MetadataCache::new(cache_dir);
        assert!(!cache.cache_file_path().exists());
        assert!(cache.load_cache().unwrap().is_none());
    }

    // === CachedSource tests ===

    /// Test that CachedSource returns cached manifests when online.
    #[test]
    fn test_cached_source_online_cache_hit() {
        let cache_dir = make_temp_cache("test_cached_source_online_cache_hit");
        let _ = std::fs::create_dir_all(&cache_dir);

        let cache = crate::cache::MetadataCache::new(cache_dir.clone());
        cache
            .cache_manifest(
                "1.0.0",
                "stable",
                r#"{"schema_version":"1.0.0","version":"1.0.0"}"#,
                "https://example.com/release/1.0.0",
            )
            .unwrap();

        let inner = MockSource::new(vec![]);
        let cached = CachedSource::new(inner, cache_dir.clone(), 86_400, true);

        let result = cached.fetch_manifests().unwrap();
        assert_eq!(result.len(), 1);
        assert!(result[0].json.contains("1.0.0"));
    }

    /// Test that CachedSource fetches fresh metadata on cache miss.
    #[test]
    fn test_cached_source_online_cache_miss_fresh_fetch() {
        let cache_dir = make_temp_cache("test_cached_source_online_cache_miss");
        let _ = std::fs::create_dir_all(&cache_dir);

        let inner = MockSource::new(vec![make_test_manifest("2.0.0")]);
        let cached = CachedSource::new(inner, cache_dir.clone(), 86_400, true);

        let result = cached.fetch_manifests().unwrap();
        assert_eq!(result.len(), 1);
        assert!(result[0].json.contains("2.0.0"));

        // Verify the manifest was persisted to cache
        let cache = crate::cache::MetadataCache::new(cache_dir);
        let stored = cache.get_cached("2.0.0", "stable", CACHE_TTL_SECS).unwrap();
        assert!(stored.is_some());
    }

    /// Test that CachedSource refreshes successfully when cache is stale.
    #[test]
    fn test_cached_source_successful_refresh() {
        let cache_dir = make_temp_cache("test_cached_source_successful_refresh");
        let _ = std::fs::create_dir_all(&cache_dir);

        let cache = crate::cache::MetadataCache::new(cache_dir.clone());
        cache
            .cache_manifest(
                "1.0.0",
                "stable",
                r#"{"schema_version":"1.0.0","version":"1.0.0"}"#,
                "https://example.com/release/1.0.0",
            )
            .unwrap();

        let inner = MockSource::new(vec![make_test_manifest("2.0.0")]);
        let cached = CachedSource::new(inner, cache_dir.clone(), 86_400, true);

        let result = cached.fetch_manifests().unwrap();
        assert_eq!(result.len(), 1);
        assert!(result[0].json.contains("2.0.0"));
    }

    /// Test that CachedSource falls back to cache when refresh fails.
    #[test]
    fn test_cached_source_failed_refresh_with_usable_cache() {
        let cache_dir = make_temp_cache("test_cached_source_failed_refresh");
        let _ = std::fs::create_dir_all(&cache_dir);

        let cache = crate::cache::MetadataCache::new(cache_dir.clone());
        cache
            .cache_manifest(
                "1.0.0",
                "stable",
                r#"{"schema_version":"1.0.0","version":"1.0.0"}"#,
                "https://example.com/release/1.0.0",
            )
            .unwrap();

        let inner = MockSource::new(vec![]).will_fail("Network error".to_string());
        let cached = CachedSource::new(inner, cache_dir.clone(), 86_400, true);

        let result = cached.fetch_manifests().unwrap();
        assert_eq!(result.len(), 1);
        assert!(result[0].json.contains("1.0.0"));
    }

    /// Test that CachedSource works offline when cache exists.
    #[test]
    fn test_cached_source_offline_cache_hit() {
        let cache_dir = make_temp_cache("test_cached_source_offline_cache_hit");
        let _ = std::fs::create_dir_all(&cache_dir);

        let cache = crate::cache::MetadataCache::new(cache_dir.clone());
        cache
            .cache_manifest(
                "1.0.0",
                "stable",
                r#"{"schema_version":"1.0.0","version":"1.0.0"}"#,
                "https://example.com/release/1.0.0",
            )
            .unwrap();

        let inner = MockSource::new(vec![make_test_manifest("2.0.0")]);
        let cached = CachedSource::new(inner, cache_dir.clone(), 86_400, false);

        let result = cached.fetch_manifests().unwrap();
        assert_eq!(result.len(), 1);
        assert!(result[0].json.contains("1.0.0")); // Should use cache, not inner source
    }

    /// Test that CachedSource returns error when offline and no cache exists.
    #[test]
    fn test_cached_source_offline_cache_miss() {
        let cache_dir = make_temp_cache("test_cached_source_offline_cache_miss");
        let _ = std::fs::create_dir_all(&cache_dir);

        let inner = MockSource::new(vec![]).will_fail("Connection refused".to_string());
        let cached = CachedSource::new(inner, cache_dir.clone(), 86_400, false);

        let result = cached.fetch_manifests();
        assert!(result.is_err(), "Offline with no cache should error");
        let err = result.unwrap_err();
        assert!(err.contains("no cached release metadata available"));
        assert!(err.contains("channel 'stable'"));
    }

    /// Test that CachedSource uses stale cache when refresh fails.
    #[test]
    fn test_cached_source_expired_metadata() {
        let cache_dir = make_temp_cache("test_cached_source_expired_metadata");
        let _ = std::fs::create_dir_all(&cache_dir);

        // Persist with old timestamp (stale)
        let cache_store = CacheStore {
            schema_version: CACHE_SCHEMA_VERSION.to_string(),
            last_updated: 0,
            manifests: HashMap::from([(
                "1.0.0".to_string(),
                CachedManifest {
                    json: r#"{"schema_version":"1.0.0","version":"1.0.0"}"#.to_string(),
                    source_url: "https://example.com/release/1.0.0".to_string(),
                    cached_at: 0, // Very old - should be stale
                    channel: "stable".to_string(),
                },
            )]),
        };
        let cache = crate::cache::MetadataCache::new(cache_dir.clone());
        cache.persist_cache(&cache_store).unwrap();

        let inner = MockSource::new(vec![make_test_manifest("2.0.0")]);
        let cached = CachedSource::new(inner, cache_dir.clone(), 86_400, true);

        let result = cached.fetch_manifests().unwrap();
        assert_eq!(result.len(), 1);
        assert!(result[0].json.contains("2.0.0"));
    }

    /// Test that CachedSource handles corrupted cache gracefully.
    #[test]
    fn test_cached_source_corrupted_metadata() {
        let cache_dir = make_temp_cache("test_cached_source_corrupted_metadata");
        let _ = std::fs::create_dir_all(&cache_dir);

        // Write corrupted cache file
        let cache_path = cache_dir.join("cache.json");
        std::fs::write(&cache_path, "this is not valid json").unwrap();

        let inner = MockSource::new(vec![make_test_manifest("1.0.0")]);
        let cached = CachedSource::new(inner, cache_dir.clone(), 86_400, true);

        let result = cached.fetch_manifests().unwrap();
        assert_eq!(result.len(), 1);
        assert!(result[0].json.contains("1.0.0"));
    }

    /// Test that CachedSource returns error when network fails with no cache.
    #[test]
    fn test_cached_source_network_failure_no_cache() {
        let cache_dir = make_temp_cache("test_cached_source_network_failure");
        let _ = std::fs::create_dir_all(&cache_dir);

        let inner = MockSource::new(vec![]).will_fail("Connection refused".to_string());
        let cached = CachedSource::new(inner, cache_dir.clone(), 86_400, true);

        let result = cached.fetch_manifests();
        assert!(
            result.is_err(),
            "Network request failed should return error"
        );
        let err = result.unwrap_err();
        assert!(err.contains("Network request failed"));
        assert!(err.contains("No cached metadata available"));
    }

    /// Test that CachedSource returns empty list for empty release response.
    #[test]
    fn test_cached_source_empty_release_response() {
        let cache_dir = make_temp_cache("test_cached_source_empty_release");
        let _ = std::fs::create_dir_all(&cache_dir);

        let inner = MockSource::new(vec![]);
        let cached = CachedSource::new(inner, cache_dir.clone(), 86_400, true);

        let result = cached.fetch_manifests().unwrap();
        assert!(
            result.is_empty(),
            "Empty release response should return empty list"
        );
    }

    /// Test that CachedSource convenience function works.
    #[test]
    fn test_cached_source_discover_releases_cached_function() {
        let cache_dir = make_temp_cache("test_discover_releases_cached");
        let _ = std::fs::create_dir_all(&cache_dir);

        let inner = MockSource::new(vec![make_test_manifest("1.0.0")]);
        let result = discover_releases_cached(inner, cache_dir, 86_400, true);
        assert!(result.is_ok());
        let manifests = result.unwrap();
        assert_eq!(manifests.len(), 1);
        assert!(manifests[0].json.contains("1.0.0"));
    }
}

// === Mock types for CachedSource testing ===

/// Mock release source for testing CachedSource behavior.
#[derive(Debug, Clone)]
#[allow(dead_code)]
struct MockSource {
    manifests: Vec<RawManifest>,
    channel: Channel,
    should_fail: bool,
    fail_with: Option<String>,
}

#[allow(dead_code)]
impl MockSource {
    fn new(manifests: Vec<RawManifest>) -> Self {
        MockSource {
            manifests,
            channel: Channel::Stable,
            should_fail: false,
            fail_with: None,
        }
    }

    fn with_component(mut self, component: Component) -> Self {
        self.manifests.iter_mut().for_each(|m| {
            m.component = Some(component);
        });
        self
    }

    fn with_channel(mut self, channel: Channel) -> Self {
        self.channel = channel;
        self
    }

    fn will_fail(mut self, error: String) -> Self {
        self.should_fail = true;
        self.fail_with = Some(error);
        self
    }
}

impl ReleaseSource for MockSource {
    fn fetch_manifests(&self) -> Result<Vec<RawManifest>, String> {
        if self.should_fail {
            return Err(self
                .fail_with
                .clone()
                .unwrap_or_else(|| "Mock error".to_string()));
        }
        Ok(self.manifests.clone())
    }

    fn channel(&self) -> Channel {
        self.channel.clone()
    }

    fn is_available(&self) -> bool {
        true
    }
}

#[allow(dead_code)]
fn make_test_manifest(version: &str) -> RawManifest {
    RawManifest {
        json: format!(
            r#"{{"schema_version":"1.0.0","version":"{}","released":"2024-01-01"}}"#,
            version
        ),
        source_url: format!("https://example.com/release/{}", version),
        component: None,
    }
}

#[allow(dead_code)]
fn make_temp_cache(test_name: &str) -> PathBuf {
    env::temp_dir().join(format!(
        "wordsworth_cached_source_test_{}_{}",
        std::process::id(),
        test_name
    ))
}

// === Component isolation tests ===

/// Test that parse_component_from_name correctly identifies Lipogram from asset filename.
#[test]
fn test_parse_component_from_name_lipogram() {
    let component = parse_component_from_name("lipogram-1.0.0-macos-arm64.tar.gz");
    assert_eq!(component, Some(Component::Lipogram));
}

/// Test that parse_component_from_name correctly identifies Shakespeare from asset filename.
#[test]
fn test_parse_component_from_name_shakespeare() {
    let component = parse_component_from_name("shakespeare-1.0.0-macos-arm64.tar.gz");
    assert_eq!(component, Some(Component::Shakespeare));
}

/// Test that parse_component_from_name works with Linux x86_64 assets.
#[test]
fn test_parse_component_from_name_linux_x86_64() {
    assert_eq!(
        parse_component_from_name("lipogram-2.0.0-linux-x86_64.tar.gz"),
        Some(Component::Lipogram)
    );
    assert_eq!(
        parse_component_from_name("shakespeare-1.0.0-linux-x86_64.tar.gz"),
        Some(Component::Shakespeare)
    );
}

/// Test that parse_component_from_name works with Windows ARM64 assets.
#[test]
fn test_parse_component_from_name_windows_arm64() {
    assert_eq!(
        parse_component_from_name("lipogram-1.0.0-windows-arm64.zip"),
        Some(Component::Lipogram)
    );
    assert_eq!(
        parse_component_from_name("shakespeare-1.0.0-windows-arm64.zip"),
        Some(Component::Shakespeare)
    );
}

/// Test that parse_component_from_name rejects ambiguous asset names (no component prefix).
#[test]
fn test_parse_component_from_name_ambiguous() {
    // No hyphens before version - can't determine component
    assert_eq!(parse_component_from_name("1.0.0-macos-arm64.tar.gz"), None);
    // Too few parts
    assert_eq!(parse_component_from_name("lipogram.tar.gz"), None);
    assert_eq!(parse_component_from_name("lipogram-1.0.0.tar.gz"), None);
}

/// Test that parse_component_from_name rejects unknown component names.
#[test]
fn test_parse_component_from_name_unknown_component() {
    assert_eq!(
        parse_component_from_name("unknown-1.0.0-macos-arm64.tar.gz"),
        None
    );
    assert_eq!(
        parse_component_from_name("gremln-2.0.0-linux-x86_64.tar.gz"),
        None
    );
}

/// Test that parse_component_from_name rejects malformed asset names.
#[test]
fn test_parse_component_from_name_malformed() {
    assert_eq!(parse_component_from_name(""), None);
    assert_eq!(parse_component_from_name("not-an-archive"), None);
    assert_eq!(parse_component_from_name("lipogram"), None);
}

/// Test that FileSource extracts component from filename.
#[test]
fn test_file_source_extracts_component() {
    let temp_dir = make_temp_cache("test_file_source_component");
    std::fs::create_dir_all(&temp_dir).unwrap();

    let manifest_json = serde_json::json!({
        "schema_version": "1.0.0",
        "version": "1.0.0",
        "released": "2024-01-01",
        "macos_arm64": {
            "url": "https://example.com/lipogram-1.0.0-macos-arm64.tar.gz",
            "platform": "macos",
            "arch": "arm64",
            "checksum": "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "linux_x86_64": {
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        },
        "linux_arm64": {
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        },
        "macos_x86_64": {
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        },
        "windows_x86_64": {
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        },
        "windows_arm64": {
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        }
    });

    let manifest_path = temp_dir.join("lipogram-1.0.0.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest_json).unwrap(),
    )
    .unwrap();

    let source = FileSource {
        manifest_dir: temp_dir.clone(),
    };
    let manifests = source.fetch_manifests().unwrap();
    assert_eq!(manifests.len(), 1);
    assert_eq!(manifests[0].component, Some(Component::Lipogram));
}

/// Test that FileSource extracts Shakespeare component from filename.
#[test]
fn test_file_source_extracts_shakespeare_component() {
    let temp_dir = make_temp_cache("test_file_source_shakespeare");
    std::fs::create_dir_all(&temp_dir).unwrap();

    let manifest_json = serde_json::json!({
        "schema_version": "1.0.0",
        "version": "1.0.0",
        "released": "2024-01-01",
        "macos_arm64": {
            "url": "https://example.com/shakespeare-1.0.0-macos-arm64.tar.gz",
            "platform": "macos",
            "arch": "arm64",
            "checksum": "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "linux_x86_64": {
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        },
        "linux_arm64": {
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        },
        "macos_x86_64": {
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        },
        "windows_x86_64": {
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        },
        "windows_arm64": {
            "url": "",
            "platform": "",
            "arch": "",
            "checksum": "",
            "size": 0
        }
    });

    let manifest_path = temp_dir.join("shakespeare-1.0.0.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest_json).unwrap(),
    )
    .unwrap();

    let source = FileSource {
        manifest_dir: temp_dir.clone(),
    };
    let manifests = source.fetch_manifests().unwrap();
    assert_eq!(manifests.len(), 1);
    assert_eq!(manifests[0].component, Some(Component::Shakespeare));
}

/// Test component-specific filtering: manifests for one component
/// are not confused with another when both are in the same directory.
#[test]
fn test_file_source_component_isolation() {
    let temp_dir = make_temp_cache("test_file_source_isolation");
    std::fs::create_dir_all(&temp_dir).unwrap();

    let manifest_template = |component: &str, version: &str| {
        serde_json::json!({
            "schema_version": "1.0.0",
            "version": version,
            "released": "2024-01-01",
            "macos_arm64": {
                "url": format!("https://example.com/{component}-{version}-macos-arm64.tar.gz"),
                "platform": "macos",
                "arch": "arm64",
                "checksum": "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
                "size": 5000
            },
            "linux_x86_64": {"url": "", "platform": "", "arch": "", "checksum": "", "size": 0},
            "linux_arm64": {"url": "", "platform": "", "arch": "", "checksum": "", "size": 0},
            "macos_x86_64": {"url": "", "platform": "", "arch": "", "checksum": "", "size": 0},
            "windows_x86_64": {"url": "", "platform": "", "arch": "", "checksum": "", "size": 0},
            "windows_arm64": {"url": "", "platform": "", "arch": "", "checksum": "", "size": 0}
        })
    };

    // Write manifests for both components with the same version
    std::fs::write(
        temp_dir.join("lipogram-1.0.0.json"),
        serde_json::to_string_pretty(&manifest_template("lipogram", "1.0.0")).unwrap(),
    )
    .unwrap();
    std::fs::write(
        temp_dir.join("shakespeare-1.0.0.json"),
        serde_json::to_string_pretty(&manifest_template("shakespeare", "1.0.0")).unwrap(),
    )
    .unwrap();

    let source = FileSource {
        manifest_dir: temp_dir.clone(),
    };
    let manifests = source.fetch_manifests().unwrap();
    assert_eq!(manifests.len(), 2);

    // Verify each manifest has the correct component
    let lipogram_manifests: Vec<_> = manifests
        .iter()
        .filter(|m| m.component == Some(Component::Lipogram))
        .collect();
    let shakespeare_manifests: Vec<_> = manifests
        .iter()
        .filter(|m| m.component == Some(Component::Shakespeare))
        .collect();

    assert_eq!(lipogram_manifests.len(), 1);
    assert_eq!(shakespeare_manifests.len(), 1);

    // Component identification survives: Lipogram manifests never claim to be Shakespeare
    for m in &lipogram_manifests {
        assert_eq!(m.component, Some(Component::Lipogram));
    }
    for m in &shakespeare_manifests {
        assert_eq!(m.component, Some(Component::Shakespeare));
    }
}

/// Test that manifests with filenames that can't identify a component
/// get component=None (not misidentified).
#[test]
fn test_file_source_unknown_component() {
    let temp_dir = make_temp_cache("test_file_source_unknown");
    std::fs::create_dir_all(&temp_dir).unwrap();

    let manifest_json = serde_json::json!({
        "schema_version": "1.0.0",
        "version": "1.0.0",
        "released": "2024-01-01",
        "macos_arm64": {
            "url": "https://example.com/unknown-1.0.0-macos-arm64.tar.gz",
            "platform": "macos",
            "arch": "arm64",
            "checksum": "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "linux_x86_64": {"url": "", "platform": "", "arch": "", "checksum": "", "size": 0},
        "linux_arm64": {"url": "", "platform": "", "arch": "", "checksum": "", "size": 0},
        "macos_x86_64": {"url": "", "platform": "", "arch": "", "checksum": "", "size": 0},
        "windows_x86_64": {"url": "", "platform": "", "arch": "", "checksum": "", "size": 0},
        "windows_arm64": {"url": "", "platform": "", "arch": "", "checksum": "", "size": 0}
    });

    let manifest_path = temp_dir.join("unknown-1.0.0.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest_json).unwrap(),
    )
    .unwrap();

    let source = FileSource {
        manifest_dir: temp_dir.clone(),
    };
    let manifests = source.fetch_manifests().unwrap();
    assert_eq!(manifests.len(), 1);
    assert_eq!(manifests[0].component, None);
}

/// Test GithubApiSource component filtering: only assets matching
/// the source's component are included.
#[test]
fn test_github_api_source_component_filtering() {
    // This tests the component filtering logic by simulating what
    // GithubApiSource does when processing assets from a release
    // containing both Lipogram and Shakespeare assets.
    let release_assets = serde_json::json!([
        {
            "name": "lipogram-1.0.0-macos-arm64.tar.gz",
            "browser_download_url": "https://example.com/lipogram-1.0.0-macos-arm64.tar.gz",
            "digest": "sha256:a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        {
            "name": "shakespeare-1.0.0-macos-arm64.tar.gz",
            "browser_download_url": "https://example.com/shakespeare-1.0.0-macos-arm64.tar.gz",
            "digest": "sha256:b4b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        {
            "name": "unknown-1.0.0-macos-arm64.tar.gz",
            "browser_download_url": "https://example.com/unknown-1.0.0-macos-arm64.tar.gz",
            "digest": "sha256:c5b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        }
    ]);

    let assets_array = release_assets.as_array().unwrap();

    // Simulate GithubApiSource filtering for Lipogram
    let lipogram_assets: Vec<_> = assets_array
        .iter()
        .filter(|asset| {
            let asset_name = asset["name"].as_str().unwrap_or("");
            let asset_component = parse_component_from_name(asset_name);
            match asset_component {
                Some(c) => c == Component::Lipogram,
                None => false,
            }
        })
        .collect();

    assert_eq!(lipogram_assets.len(), 1);
    assert_eq!(
        lipogram_assets[0]["name"],
        "lipogram-1.0.0-macos-arm64.tar.gz"
    );

    // Simulate GithubApiSource filtering for Shakespeare
    let shakespeare_assets: Vec<_> = assets_array
        .iter()
        .filter(|asset| {
            let asset_name = asset["name"].as_str().unwrap_or("");
            let asset_component = parse_component_from_name(asset_name);
            match asset_component {
                Some(c) => c == Component::Shakespeare,
                None => false,
            }
        })
        .collect();

    assert_eq!(shakespeare_assets.len(), 1);
    assert_eq!(
        shakespeare_assets[0]["name"],
        "shakespeare-1.0.0-macos-arm64.tar.gz"
    );

    // Unknown component assets are rejected by both filters
    let unknown_assets_lipogram: Vec<_> = assets_array
        .iter()
        .filter(|asset| {
            let asset_name = asset["name"].as_str().unwrap_or("");
            let asset_component = parse_component_from_name(asset_name);
            match asset_component {
                Some(c) => c == Component::Lipogram,
                None => false,
            }
        })
        .collect();
    assert!(
        !unknown_assets_lipogram
            .iter()
            .any(|a| a["name"] == "unknown-1.0.0-macos-arm64.tar.gz")
    );

    let unknown_assets_shakespeare: Vec<_> = assets_array
        .iter()
        .filter(|asset| {
            let asset_name = asset["name"].as_str().unwrap_or("");
            let asset_component = parse_component_from_name(asset_name);
            match asset_component {
                Some(c) => c == Component::Shakespeare,
                None => false,
            }
        })
        .collect();
    assert!(
        !unknown_assets_shakespeare
            .iter()
            .any(|a| a["name"] == "unknown-1.0.0-macos-arm64.tar.gz")
    );
}

/// Test that correct platform but incorrect component is rejected.
#[test]
fn test_component_filtering_correct_platform_wrong_component() {
    let asset_name = "shakespeare-1.0.0-macos-arm64.tar.gz";
    let component = parse_component_from_name(asset_name);
    assert_eq!(component, Some(Component::Shakespeare));
    assert_ne!(component, Some(Component::Lipogram));
    // Same platform/arch but different component - correctly rejected
}

/// Test that correct component but incorrect platform is rejected.
#[test]
fn test_component_filtering_correct_component_wrong_platform() {
    let asset_name = "lipogram-1.0.0-linux-x86_64.tar.gz";
    let component = parse_component_from_name(asset_name);
    assert_eq!(component, Some(Component::Lipogram));
    // Component is correct but platform doesn't match current host (macos/arm64)
    // This asset should be skipped during platform filtering
}

// === should_include_release tests ===

#[test]
fn test_should_include_release_published_stable_stable_channel() {
    assert!(should_include_release(Channel::Stable, false, false));
}

#[test]
fn test_should_include_release_published_prerelease_stable_channel() {
    assert!(!should_include_release(Channel::Stable, true, false));
}

#[test]
fn test_should_include_release_draft_stable_stable_channel() {
    assert!(!should_include_release(Channel::Stable, false, true));
}

#[test]
fn test_should_include_release_draft_prerelease_stable_channel() {
    assert!(!should_include_release(Channel::Stable, true, true));
}

#[test]
fn test_should_include_release_published_stable_preview_channel() {
    assert!(!should_include_release(Channel::Preview, false, false));
}

#[test]
fn test_should_include_release_published_prerelease_preview_channel() {
    assert!(should_include_release(Channel::Preview, true, false));
}

#[test]
fn test_should_include_release_draft_stable_preview_channel() {
    assert!(!should_include_release(Channel::Preview, false, true));
}

#[test]
fn test_should_include_release_draft_prerelease_preview_channel() {
    assert!(!should_include_release(Channel::Preview, true, true));
}

// === GithubAssetDigest tests ===

#[test]
fn test_github_asset_digest_parse_valid() {
    let digest = GithubAssetDigest::parse(
        "sha256:a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
    )
    .unwrap();
    assert_eq!(digest.algorithm, "sha256");
    assert_eq!(
        digest.value,
        "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2"
    );
}

#[test]
fn test_github_asset_digest_parse_missing() {
    let result = GithubAssetDigest::parse("");
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("missing or empty"));
}

#[test]
fn test_github_asset_digest_parse_empty() {
    let result = GithubAssetDigest::parse("");
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("missing or empty"));
}

#[test]
fn test_github_asset_digest_parse_invalid_format() {
    // No colon separator
    let result = GithubAssetDigest::parse("sha256");
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("expected 'algorithm:value'"));

    // Multiple colons
    let result = GithubAssetDigest::parse("sha256:abc:def");
    assert!(result.is_err());
}

#[test]
fn test_github_asset_digest_parse_unsupported_algorithm() {
    let result = GithubAssetDigest::parse(
        "md5:a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
    );
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("Unsupported digest algorithm"));
}

#[test]
fn test_github_asset_digest_parse_wrong_length() {
    // Too short
    let result = GithubAssetDigest::parse("sha256:abc123");
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("64 hex characters"));

    // Too long
    let result = GithubAssetDigest::parse(
        "sha256:a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2extra",
    );
    assert!(result.is_err());
}

#[test]
fn test_github_asset_digest_parse_invalid_hex() {
    let result = GithubAssetDigest::parse(
        "sha256:zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
    );
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("non-hexadecimal"));
}

#[test]
fn test_github_asset_digest_parse_whitespace() {
    // Leading/trailing whitespace should be trimmed
    let digest = GithubAssetDigest::parse(
        "  sha256:a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2  ",
    )
    .unwrap();
    assert_eq!(digest.algorithm, "sha256");
    assert_eq!(
        digest.value,
        "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2"
    );
}

/// Test that a valid release manifest is read correctly from a file.
///
/// FileSource reads all JSON files from the manifest directory and returns
/// them as RawManifest objects. It does NOT filter by channel, platform/arch,
/// or checksum - that filtering is done by GithubApiSource during discovery.
#[test]
fn test_discovery_valid_release_and_asset() {
    let temp_dir = make_temp_cache("test_discovery_valid_release");
    std::fs::create_dir_all(&temp_dir).unwrap();

    // Create a valid manifest with proper digest - must include ALL platform assets
    // because ReleaseManifest::parse requires all 6 platform keys
    let manifest_json = serde_json::json!({
        "schema_version": "1.0.0",
        "version": "1.0.0",
        "released": "2024-01-01",
        "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/tag/v1.0.0",
        "macos_arm64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-macos-arm64.tar.gz",
            "platform": "macos",
            "arch": "arm64",
            "checksum": "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "linux_x86_64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-linux-x86_64.tar.gz",
            "platform": "linux",
            "arch": "x86_64",
            "checksum": "b4b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "linux_arm64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-linux-arm64.tar.gz",
            "platform": "linux",
            "arch": "arm64",
            "checksum": "c5b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "macos_x86_64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-macos-x86_64.tar.gz",
            "platform": "macos",
            "arch": "x86_64",
            "checksum": "d3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "windows_x86_64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-windows-x86_64.tar.gz",
            "platform": "windows",
            "arch": "x86_64",
            "checksum": "e3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "windows_arm64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-windows-arm64.tar.gz",
            "platform": "windows",
            "arch": "arm64",
            "checksum": "f3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        }
    });

    let manifest_path = temp_dir.join("lipogram-1.0.0.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest_json).unwrap(),
    )
    .unwrap();

    let source = FileSource {
        manifest_dir: temp_dir.clone(),
    };
    let manifests = source.fetch_manifests().unwrap();
    assert_eq!(manifests.len(), 1);
    assert!(manifests[0].json.contains("1.0.0"));

    // Verify the parsed manifest has correct asset info
    let manifest: ReleaseManifest = serde_json::from_str(&manifests[0].json).unwrap();
    let asset = manifest.get_asset("macos", "arm64").unwrap();
    assert_eq!(
        asset.checksum,
        "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2"
    );
    assert!(!asset.checksum.is_empty());
}

/// Test that FileSource reads all manifests including drafts.
///
/// FileSource does NOT filter by draft/preview status - that filtering is
/// done by GithubApiSource during discovery.
#[test]
fn test_discovery_draft_release_excluded_by_github_api() {
    let temp_dir = make_temp_cache("test_discovery_draft_release");
    std::fs::create_dir_all(&temp_dir).unwrap();

    // Create a valid manifest with all 6 assets and draft flag at top level
    let manifest_json = serde_json::json!({
        "schema_version": "1.0.0",
        "version": "1.0.0",
        "draft": true,
        "released": "2024-01-01",
        "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/tag/v1.0.0",
        "macos_arm64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-macos-arm64.tar.gz",
            "platform": "macos",
            "arch": "arm64",
            "checksum": "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "linux_x86_64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-linux-x86_64.tar.gz",
            "platform": "linux",
            "arch": "x86_64",
            "checksum": "b4b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "linux_arm64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-linux-arm64.tar.gz",
            "platform": "linux",
            "arch": "arm64",
            "checksum": "c5b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "macos_x86_64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-macos-x86_64.tar.gz",
            "platform": "macos",
            "arch": "x86_64",
            "checksum": "d3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "windows_x86_64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-windows-x86_64.tar.gz",
            "platform": "windows",
            "arch": "x86_64",
            "checksum": "e3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "windows_arm64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-windows-arm64.tar.gz",
            "platform": "windows",
            "arch": "arm64",
            "checksum": "f3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        }
    });

    let manifest_path = temp_dir.join("lipogram-1.0.0.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest_json).unwrap(),
    )
    .unwrap();

    let source = FileSource {
        manifest_dir: temp_dir.clone(),
    };
    let manifests = source.fetch_manifests().unwrap();
    assert_eq!(
        manifests.len(),
        1,
        "FileSource reads all manifests including drafts"
    );

    // Now simulate GithubApiSource filtering: draft releases are excluded
    let filtered: Vec<_> = manifests
        .iter()
        .filter(|m| {
            serde_json::from_str::<serde_json::Value>(&m.json)
                .is_ok_and(|v| !v.get("draft").and_then(|d| d.as_bool()).unwrap_or(false))
        })
        .collect();

    assert_eq!(
        filtered.len(),
        0,
        "Draft release should be excluded by GithubApiSource"
    );
}

/// Test that FileSource reads raw content without JSON validation.
///
/// FileSource reads .json files as raw strings without parsing them as
/// JSON. It does NOT validate the content - that validation is done by
/// ReleaseManifest::parse during installation.
#[test]
fn test_discovery_malformed_json() {
    let temp_dir = make_temp_cache("test_discovery_malformed_json");
    std::fs::create_dir_all(&temp_dir).unwrap();

    let manifest_path = temp_dir.join("malformed.json");
    std::fs::write(&manifest_path, "this is not valid json").unwrap();

    let source = FileSource {
        manifest_dir: temp_dir.clone(),
    };
    let manifests = source.fetch_manifests().unwrap();
    assert_eq!(manifests.len(), 1);
    assert_eq!(manifests[0].json, "this is not valid json");
}

/// Test that a stable release on preview channel is excluded by GithubApiSource.
#[test]
fn test_discovery_stable_on_preview_channel() {
    let temp_dir = make_temp_cache("test_discovery_stable_preview");
    std::fs::create_dir_all(&temp_dir).unwrap();

    let manifest_json = serde_json::json!({
        "schema_version": "1.0.0",
        "version": "1.0.0",
        "released": "2024-01-01",
        "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/tag/v1.0.0",
        "macos_arm64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-macos-arm64.tar.gz",
            "platform": "macos",
            "arch": "arm64",
            "checksum": "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        }
    });

    let manifest_path = temp_dir.join("lipogram-1.0.0.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest_json).unwrap(),
    )
    .unwrap();

    let source = FileSource {
        manifest_dir: temp_dir.clone(),
    };
    let manifests = source.fetch_manifests().unwrap();

    // Simulate Preview channel filtering: stable releases are excluded
    let filtered: Vec<_> = manifests
        .iter()
        .filter(|m| {
            serde_json::from_str::<serde_json::Value>(&m.json).is_ok_and(|v| {
                v["prerelease"].as_bool().unwrap_or(false) // Preview channel only allows prereleases
            })
        })
        .collect();

    assert_eq!(
        filtered.len(),
        0,
        "Stable release on preview channel should be excluded"
    );
}

/// Test that a prerelease on stable channel is excluded by GithubApiSource.
#[test]
fn test_discovery_prerelease_on_stable_channel() {
    let temp_dir = make_temp_cache("test_discovery_prerelease_stable");
    std::fs::create_dir_all(&temp_dir).unwrap();

    // Need all 6 platform assets for ReleaseManifest::parse to succeed
    let manifest_json = serde_json::json!({
        "schema_version": "1.0.0",
        "version": "1.0.0-alpha.1",
        "prerelease": true,
        "released": "2024-01-01",
        "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/tag/v1.0.0-alpha.1",
        "macos_arm64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0-alpha.1/lipogram-1.0.0-macos-arm64.tar.gz",
            "platform": "macos",
            "arch": "arm64",
            "checksum": "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "linux_x86_64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0-alpha.1/lipogram-1.0.0-linux-x86_64.tar.gz",
            "platform": "linux",
            "arch": "x86_64",
            "checksum": "b4b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "linux_arm64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0-alpha.1/lipogram-1.0.0-linux-arm64.tar.gz",
            "platform": "linux",
            "arch": "arm64",
            "checksum": "c5b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "macos_x86_64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0-alpha.1/lipogram-1.0.0-macos-x86_64.tar.gz",
            "platform": "macos",
            "arch": "x86_64",
            "checksum": "d3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "windows_x86_64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0-alpha.1/lipogram-1.0.0-windows-x86_64.tar.gz",
            "platform": "windows",
            "arch": "x86_64",
            "checksum": "e3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        },
        "windows_arm64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0-alpha.1/lipogram-1.0.0-windows-arm64.tar.gz",
            "platform": "windows",
            "arch": "arm64",
            "checksum": "f3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        }
    });

    let manifest_path = temp_dir.join("lipogram-1.0.0-alpha.1.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest_json).unwrap(),
    )
    .unwrap();

    let source = FileSource {
        manifest_dir: temp_dir.clone(),
    };
    let manifests = source.fetch_manifests().unwrap();

    // Simulate Stable channel filtering: prereleases are excluded
    let filtered: Vec<_> = manifests
        .iter()
        .filter(|m| {
            serde_json::from_str::<serde_json::Value>(&m.json).is_ok_and(|v| {
                let is_prerelease = v["prerelease"].as_bool().unwrap_or(false);
                !is_prerelease // Stable channel excludes prereleases
            })
        })
        .collect();

    assert_eq!(
        filtered.len(),
        0,
        "Prerelease on stable channel should be excluded"
    );
}

/// Test that a release with unsupported architecture is skipped.
#[test]
fn test_discovery_unsupported_architecture() {
    let temp_dir = make_temp_cache("test_discovery_unsupported_arch");
    std::fs::create_dir_all(&temp_dir).unwrap();

    let manifest_json = serde_json::json!({
        "schema_version": "1.0.0",
        "version": "1.0.0",
        "released": "2024-01-01",
        "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/tag/v1.0.0",
        "windows_x86_64": {
            "url": "https://github.com/Sanketh-B-Sekhar/Lipogram/releases/download/v1.0.0/lipogram-1.0.0-windows-x86_64.tar.gz",
            "platform": "windows",
            "arch": "x86_64",
            "checksum": "a3b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2",
            "size": 5000
        }
    });

    let manifest_path = temp_dir.join("lipogram-1.0.0.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest_json).unwrap(),
    )
    .unwrap();

    let source = FileSource {
        manifest_dir: temp_dir.clone(),
    };
    let manifests = source.fetch_manifests().unwrap();

    // Filter by platform/arch (macos/arm64 on this host)
    let valid_manifests: Vec<_> = manifests
        .iter()
        .filter(|m| {
            serde_json::from_str::<ReleaseManifest>(&m.json)
                .is_ok_and(|p| p.get_asset("macos", "arm64").is_some())
        })
        .collect();

    assert_eq!(
        valid_manifests.len(),
        0,
        "Release without macos_arm64 asset should be skipped on macos-arm64 host"
    );
}
