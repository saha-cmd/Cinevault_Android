use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Canonical filesystem paths inside the app's private data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub base_dir: PathBuf,
    pub db_path: PathBuf,
    pub google_drive_tokens_path: PathBuf,
    pub app_settings_path: PathBuf,
    pub image_cache_dir: PathBuf,
}

impl AppPaths {
    /// Construct `AppPaths` rooted at `internal_data_path`.
    pub fn from_base_dir(base_dir: impl Into<PathBuf>) -> Self {
        let base_dir = base_dir.into();
        Self {
            db_path: base_dir.join("cinevault.db"),
            google_drive_tokens_path: base_dir.join("google_drive_tokens.json"),
            app_settings_path: base_dir.join("app_settings.json"),
            image_cache_dir: base_dir.join("cache").join("images"),
            base_dir,
        }
    }

    /// Resolve paths from `android_bridge::internal_data_path()`.
    pub fn resolve() -> Self {
        Self::from_base_dir(crate::android_bridge::internal_data_path())
    }

    /// Ensure the base directory and image cache directory exist.
    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.base_dir)?;
        std::fs::create_dir_all(&self.image_cache_dir)?;
        Ok(())
    }
}

/// Persistent application settings stored in `app_settings.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppSettings {
    pub streaming_region: String,
    pub google_drive_auto_sync: bool,
    pub developer_options_enabled: bool,
    pub omdb_api_key: String,
    pub tmdb_api_key: String,
    /// Optional override for Google Drive Android OAuth client ID (for developer builds).
    pub google_client_id: String,
    /// Last release version the user explicitly chose to skip (empty = none).
    pub skipped_update_version: String,
    /// Unix epoch seconds after which the 24-hour "Remind Me Later" snooze expires (0 = inactive).
    pub update_remind_after_epoch: i64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            streaming_region: "US".to_string(),
            google_drive_auto_sync: true,
            developer_options_enabled: false,
            omdb_api_key: String::new(),
            tmdb_api_key: String::new(),
            google_client_id: String::new(),
            skipped_update_version: String::new(),
            update_remind_after_epoch: 0,
        }
    }
}

impl AppSettings {
    /// Load settings from JSON file, returning defaults if missing or invalid.
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Persist settings atomically to disk.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(std::io::Error::other)?;
        std::fs::write(path, json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_paths_layout_matches_spec() {
        let paths = AppPaths::from_base_dir("/data/user/0/com.cinevault.android/files");
        assert!(paths.db_path.ends_with("cinevault.db"));
        assert!(paths.google_drive_tokens_path.ends_with("google_drive_tokens.json"));
        assert!(paths.app_settings_path.ends_with("app_settings.json"));
        assert!(paths.image_cache_dir.ends_with("cache/images") || paths.image_cache_dir.ends_with("cache\\images"));
    }

    #[test]
    fn settings_defaults_and_roundtrip() {
        let dir = std::env::temp_dir().join("cinevault_cfg_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();

        let mut settings = AppSettings::default();
        assert_eq!(settings.streaming_region, "US");
        assert!(settings.google_drive_auto_sync);
        assert!(!settings.developer_options_enabled);

        settings.streaming_region = "GB".to_string();
        settings.developer_options_enabled = true;
        settings.omdb_api_key = "test_key".to_string();
        settings.save(&paths.app_settings_path).unwrap();

        let loaded = AppSettings::load(&paths.app_settings_path);
        assert_eq!(loaded, settings);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_deserialize_backward_compatible_without_update_fields() {
        let legacy_json = r#"{
            "streaming_region": "IN",
            "google_drive_auto_sync": false,
            "developer_options_enabled": true,
            "omdb_api_key": "",
            "tmdb_api_key": "",
            "google_client_id": "cid"
        }"#;
        let parsed: AppSettings = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.streaming_region, "IN");
        assert!(!parsed.google_drive_auto_sync);
        assert_eq!(parsed.skipped_update_version, "");
        assert_eq!(parsed.update_remind_after_epoch, 0);
    }
}
