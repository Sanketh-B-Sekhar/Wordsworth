/// Persistent metadata cache for release manifests.
///
/// Provides atomic write, schema validation, expiration, and corruption recovery
/// for cached release manifests fetched from network sources.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum cache entry age in seconds before considered stale (24 hours).
#[allow(dead_code)]
pub const CACHE_TTL_SECS: u64 = 86_400;

/// Schema version for the cache file format.
pub const CACHE_SCHEMA_VERSION: &str = "1.0.0";

/// A cached release manifest with metadata about when it was cached.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedManifest {
    /// The raw manifest JSON.
    pub json: String,
    /// The source URL where this was fetched from.
    pub source_url: String,
    /// When this was cached (Unix epoch seconds).
    pub cached_at: u64,
    /// The release channel this manifest belongs to.
    pub channel: String,
}

/// All cached manifests for a repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheStore {
    /// Schema version of the cache file.
    pub schema_version: String,
    /// When the cache was last updated.
    pub last_updated: u64,
    /// Cached manifests keyed by release version.
    pub manifests: HashMap<String, CachedManifest>,
}

/// A metadata cache that stores release manifests on disk.
#[derive(Debug, Clone)]
pub struct MetadataCache {
    cache_dir_path: PathBuf,
}

impl MetadataCache {
    /// Create a new metadata cache for the given cache directory.
    pub fn new(cache_dir: PathBuf) -> Self {
        MetadataCache {
            cache_dir_path: cache_dir,
        }
    }

    /// Get the path to the cache file.
    pub fn cache_file_path(&self) -> PathBuf {
        self.cache_dir_path.join("cache.json")
    }

    /// Ensure the cache directory exists.
    fn ensure_dir(&self) -> Result<(), String> {
        fs::create_dir_all(&self.cache_dir_path)
            .map_err(|e| format!("Failed to create cache directory: {e}"))
    }

    /// Load the cache from disk.
    ///
    /// Returns `Ok(None)` if no cache file exists.
    pub fn load_cache(&self) -> Result<Option<CacheStore>, String> {
        let path = self.cache_file_path();
        if !path.exists() {
            return Ok(None);
        }

        let content =
            fs::read_to_string(&path).map_err(|e| format!("Failed to read cache file: {e}"))?;

        let cache: CacheStore = serde_json::from_str(&content)
            .map_err(|e| format!("Failed to parse cache file (corrupted?): {e}"))?;

        // Validate schema version
        if cache.schema_version != CACHE_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported cache schema version: {} (expected {})",
                cache.schema_version, CACHE_SCHEMA_VERSION
            ));
        }

        Ok(Some(cache))
    }

    /// Persist the cache to disk atomically.
    pub fn persist_cache(&self, cache: &CacheStore) -> Result<(), String> {
        self.ensure_dir()?;

        let mut cache_to_save = cache.clone();
        cache_to_save.last_updated = Self::now();

        let json = serde_json::to_string_pretty(&cache_to_save)
            .map_err(|e| format!("Failed to serialize cache: {e}"))?;

        // Write to temp file first, then rename for atomicity
        let temp_path = self.cache_file_path().with_extension("tmp");
        let mut temp_file = std::fs::File::create(&temp_path)
            .map_err(|e| format!("Failed to create temp cache file: {e}"))?;

        temp_file.write_all(json.as_bytes()).map_err(|e| {
            let _ = std::fs::remove_file(&temp_path);
            format!("Failed to write cache: {e}")
        })?;

        temp_file.sync_all().map_err(|e| {
            let _ = std::fs::remove_file(&temp_path);
            format!("Failed to sync cache file: {e}")
        })?;

        std::fs::rename(&temp_path, self.cache_file_path()).map_err(|e| {
            let _ = std::fs::remove_file(&temp_path);
            format!("Failed to rename cache file: {e}")
        })?;

        Ok(())
    }

    /// Get the current time as a Unix timestamp.
    pub fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    /// Check if a cached entry is stale based on TTL.
    pub fn is_stale(cached: &CachedManifest, ttl_secs: u64) -> bool {
        Self::now() - cached.cached_at > ttl_secs
    }

    /// Get a cached manifest for a given version.
    ///
    /// Returns `Ok(None)` if no cached entry exists or if the entry is stale.
    pub fn get_cached(
        &self,
        version: &str,
        channel: &str,
        ttl_secs: u64,
    ) -> Result<Option<String>, String> {
        let cache = match self.load_cache()? {
            Some(c) => c,
            None => return Ok(None),
        };

        match cache.manifests.get(version) {
            Some(cached) => {
                if Self::is_stale(cached, ttl_secs) {
                    // Stale entry - treat as not cached
                    Ok(None)
                } else if cached.channel != channel {
                    // Wrong channel - treat as not cached
                    Ok(None)
                } else {
                    Ok(Some(cached.json.clone()))
                }
            }
            None => Ok(None),
        }
    }

    /// Persist a manifest to the cache.
    pub fn cache_manifest(
        &self,
        version: &str,
        channel: &str,
        json: &str,
        source_url: &str,
    ) -> Result<(), String> {
        let mut cache = match self.load_cache()? {
            Some(c) => c,
            None => CacheStore {
                schema_version: CACHE_SCHEMA_VERSION.to_string(),
                last_updated: Self::now(),
                manifests: HashMap::new(),
            },
        };

        cache.manifests.insert(
            version.to_string(),
            CachedManifest {
                json: json.to_string(),
                source_url: source_url.to_string(),
                cached_at: Self::now(),
                channel: channel.to_string(),
            },
        );

        self.persist_cache(&cache)
    }

    /// Clear all cached manifests.
    pub fn clear_cache(&self) -> Result<(), String> {
        let path = self.cache_file_path();
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("Failed to remove cache file: {e}"))?;
        }
        Ok(())
    }

    /// Check if the cache directory exists and has a valid cache file.
    pub fn cache_exists(&self) -> bool {
        self.cache_file_path().exists()
    }

    /// Get the cache directory path.
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir_path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    fn make_temp_cache(test_name: &str) -> PathBuf {
        env::temp_dir().join(format!(
            "wordsworth_cache_test_{}_{}",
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
        let persist_result = cache.cache_manifest(
            "1.0.0",
            "stable",
            r#"{"version":"1.0.0"}"#,
            "https://example.com",
        );
        assert!(persist_result.is_ok());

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
        let cache_dir = make_temp_cache("test_cache_corrupted_file_is_error");
        let _ = std::fs::create_dir_all(&cache_dir);
        let cache_path = cache_dir.join("cache.json");
        std::fs::write(&cache_path, "this is not json").unwrap();

        let cache = MetadataCache::new(cache_dir);
        let result = cache.load_cache();
        assert!(result.is_err(), "Corrupted cache should be an error");
    }

    #[test]
    fn test_cache_wrong_schema_version_is_error() {
        let cache_dir = make_temp_cache("test_cache_wrong_schema_version_is_error");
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

        let persist_result = cache.cache_manifest(
            "1.0.0",
            "stable",
            r#"{"version":"1.0.0"}"#,
            "https://example.com",
        );
        assert!(persist_result.is_ok());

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
}
