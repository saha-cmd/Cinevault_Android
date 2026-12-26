//! Automatic GitHub Release update checker and streaming APK downloader.

use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/saha-cmd/CineVault_Android/releases/latest";
pub const CURRENT_APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REMIND_LATER_SECONDS: i64 = 86_400; // 24 hours

const USER_AGENT: &str = concat!(
    "CineVault-Android/",
    env!("CARGO_PKG_VERSION"),
    " (Android; https://cinevault.app)"
);

/// Parsed semantic version supporting `major.minor.patch` and optional `-prerelease`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Option<String>,
}

impl SemVer {
    /// Parse a version string with an optional leading `v`/`V` and optional `-prerelease` suffix.
    /// Rejects malformed tags (empty, non-numeric core parts, missing major/minor).
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let no_prefix = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        // Strip build metadata (+...) if present.
        let without_build = no_prefix.split('+').next().unwrap_or(no_prefix);
        let (core, prerelease) = match without_build.split_once('-') {
            Some((c, pre)) => {
                let pre_trimmed = pre.trim();
                if pre_trimmed.is_empty() {
                    return None;
                }
                (c.trim(), Some(pre_trimmed.to_string()))
            }
            None => (without_build.trim(), None),
        };

        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() < 2 || parts.len() > 3 {
            return None;
        }
        let major = parts[0].parse::<u64>().ok()?;
        let minor = parts[1].parse::<u64>().ok()?;
        let patch = if parts.len() == 3 {
            parts[2].parse::<u64>().ok()?
        } else {
            0
        };
        Some(Self {
            major,
            minor,
            patch,
            prerelease,
        })
    }

    pub fn normalized_string(&self) -> String {
        match &self.prerelease {
            Some(pre) => format!("{}.{}.{}-{pre}", self.major, self.minor, self.patch),
            None => format!("{}.{}.{}", self.major, self.minor, self.patch),
        }
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)) {
            Ordering::Equal => match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            },
            ord => ord,
        }
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let a_parts: Vec<&str> = a.split('.').collect();
    let b_parts: Vec<&str> = b.split('.').collect();
    let min_len = a_parts.len().min(b_parts.len());
    for i in 0..min_len {
        let pa = a_parts[i];
        let pb = b_parts[i];
        if pa == pb {
            continue;
        }
        match (pa.parse::<u64>(), pb.parse::<u64>()) {
            (Ok(na), Ok(nb)) => return na.cmp(&nb),
            (Ok(_), Err(_)) => return Ordering::Less,
            (Err(_), Ok(_)) => return Ordering::Greater,
            (Err(_), Err(_)) => return pa.cmp(pb),
        }
    }
    a_parts.len().cmp(&b_parts.len())
}

/// GitHub Release metadata relevant to the in-app updater.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateRelease {
    pub tag_name: String,
    pub version: String,
    pub name: String,
    pub body: String,
    pub published_at: String,
    pub html_url: String,
    pub apk_download_url: Option<String>,
    pub apk_asset_name: Option<String>,
    pub apk_size: u64,
    pub apk_sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubReleaseDto {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GithubAssetDto>,
}

#[derive(Debug, Deserialize)]
struct GithubAssetDto {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

/// Returns true if `latest_version` is strictly newer than `current_version`.
pub fn is_newer_version(current_version: &str, latest_version: &str) -> bool {
    match (SemVer::parse(current_version), SemVer::parse(latest_version)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Suppression rules for automatic boot/resume update prompts:
/// 1. If `latest_version <= current_version`: never show.
/// 2. If `skipped_update_version` is non-empty and `latest_version <= skipped_update_version`: hide.
/// 3. If `now_epoch < update_remind_after_epoch`: hide (24-hour snooze active).
pub fn should_show_auto_prompt(
    current_version: &str,
    latest_version: &str,
    skipped_update_version: &str,
    update_remind_after_epoch: i64,
    now_epoch: i64,
) -> bool {
    let (Some(cur), Some(lat)) = (
        SemVer::parse(current_version),
        SemVer::parse(latest_version),
    ) else {
        return false;
    };
    if lat <= cur {
        return false;
    }
    let skipped = skipped_update_version.trim();
    if !skipped.is_empty()
        && let Some(skip_ver) = SemVer::parse(skipped)
        && lat <= skip_ver
    {
        return false;
    }
    if update_remind_after_epoch > 0 && now_epoch < update_remind_after_epoch {
        return false;
    }
    true
}

/// Pick the best `.apk` asset from a GitHub Release's asset list.
fn select_apk_asset(assets: &[GithubAssetDto]) -> Option<&GithubAssetDto> {
    let apks: Vec<&GithubAssetDto> = assets
        .iter()
        .filter(|a| a.name.to_ascii_lowercase().ends_with(".apk"))
        .collect();
    if apks.is_empty() {
        return None;
    }
    if apks.len() == 1 {
        return Some(apks[0]);
    }

    let score = |a: &&GithubAssetDto| -> i32 {
        let lower = a.name.to_ascii_lowercase();
        let mut s = 0;
        if lower.contains("arm64-v8a") || lower.contains("arm64") {
            s += 40;
        }
        if lower.contains("release") {
            s += 20;
        }
        if lower.contains("universal") {
            s += 10;
        }
        if lower.contains("debug") {
            s -= 30;
        }
        if lower.contains("unsigned") {
            s -= 25;
        }
        s
    };

    apks.into_iter().max_by_key(score)
}

/// Sanitize a remote asset filename so it can never escape the `updates/` directory.
pub fn sanitize_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '.' || c == '_');
    if trimmed.is_empty() {
        "cinevault-update.apk".to_string()
    } else if !trimmed.to_ascii_lowercase().ends_with(".apk") {
        format!("{trimmed}.apk")
    } else {
        trimmed.to_string()
    }
}

/// Build a dedicated `reqwest::Client` for APK downloads with a 300s total timeout
/// and the same `rustls` (`ring` + `webpki-roots`) TLS stack as `media_service`.
pub fn build_download_http_client() -> Client {
    crate::init_crypto_provider();
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| {
            #[allow(deprecated)]
            std::sync::Arc::new(rustls::crypto::ring::default_provider())
        });

    let root_store =
        rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    let mut tls_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("valid rustls protocol versions")
        .with_root_certificates(root_store)
        .with_no_client_auth();
    tls_config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

    Client::builder()
        .tls_backend_preconfigured(tls_config)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .user_agent(USER_AGENT)
        .build()
        .expect("failed to build updater download HTTP client")
}

/// Extract hex SHA-256 string if GitHub provides a `sha256:<hex>` digest.
fn parse_sha256_digest(digest: Option<&str>) -> Option<String> {
    let raw = digest?.trim();
    let hex = raw
        .strip_prefix("sha256:")
        .or_else(|| raw.strip_prefix("SHA256:"))?;
    let hex = hex.trim().to_ascii_lowercase();
    if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(hex)
    } else {
        None
    }
}

/// Errors that silent boot checks may ignore without disturbing the user.
#[derive(Debug)]
pub enum CheckError {
    NoReleasePublished,
    RateLimited,
    Network(String),
    Other(String),
}

impl CheckError {
    pub fn is_silent_on_boot(&self) -> bool {
        matches!(
            self,
            CheckError::NoReleasePublished | CheckError::RateLimited | CheckError::Network(_)
        )
    }

    pub fn message(&self) -> String {
        match self {
            CheckError::NoReleasePublished => "No published releases found yet.".to_string(),
            CheckError::RateLimited => {
                "GitHub API rate limit reached. Please try again later.".to_string()
            }
            CheckError::Network(msg) | CheckError::Other(msg) => msg.clone(),
        }
    }
}

/// Query GitHub's `releases/latest` endpoint and parse release + APK asset metadata.
pub async fn check_latest_release(client: &Client) -> Result<UpdateRelease, CheckError> {
    let resp = client
        .get(GITHUB_LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .map_err(|e| CheckError::Network(format!("Update check network error: {e}")))?;

    let status = resp.status();
    if status.as_u16() == 404 {
        return Err(CheckError::NoReleasePublished);
    }
    if status.as_u16() == 403 || status.as_u16() == 429 {
        return Err(CheckError::RateLimited);
    }
    if !status.is_success() {
        return Err(CheckError::Other(format!(
            "Update check failed with HTTP {status}"
        )));
    }

    let dto: GithubReleaseDto = resp
        .json()
        .await
        .map_err(|e| CheckError::Other(format!("Failed to parse release metadata: {e}")))?;

    let semver = SemVer::parse(&dto.tag_name)
        .ok_or_else(|| CheckError::Other(format!("Invalid release tag: {}", dto.tag_name)))?;
    let version = semver.normalized_string();
    let best_apk = select_apk_asset(&dto.assets);

    let (apk_download_url, apk_asset_name, apk_size, apk_sha256) = match best_apk {
        Some(a) => (
            Some(a.browser_download_url.clone()),
            Some(sanitize_filename(&a.name)),
            a.size,
            parse_sha256_digest(a.digest.as_deref()),
        ),
        None => (None, None, 0, None),
    };

    Ok(UpdateRelease {
        tag_name: dto.tag_name,
        name: dto
            .name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| format!("CineVault v{version}")),
        version,
        body: dto.body.unwrap_or_default(),
        published_at: dto.published_at.unwrap_or_default(),
        html_url: dto.html_url,
        apk_download_url,
        apk_asset_name,
        apk_size,
        apk_sha256,
    })
}

/// Return the path to the already-downloaded APK on disk if it exists and matches expected size.
pub fn existing_downloaded_apk(updates_dir: &Path, release: &UpdateRelease) -> Option<PathBuf> {
    let asset_name = release.apk_asset_name.as_deref()?;
    let path = updates_dir.join(sanitize_filename(asset_name));
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    if release.apk_size > 0 && meta.len() != release.apk_size {
        return None;
    }
    Some(path)
}

/// Delete stale `.apk` and `.part` files from `updates_dir`, optionally preserving one filename.
pub fn cleanup_stale_apks(updates_dir: &Path, keep_filename: Option<&str>) {
    let Ok(entries) = fs::read_dir(updates_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(keep) = keep_filename
            && name == keep
        {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".apk") || lower.ends_with(".part") {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Stream-download the release APK into `<updates_dir>/<asset>.part`, verify integrity,
/// and atomically rename to `<updates_dir>/<asset>`.
pub async fn download_apk_streaming<F>(
    client: &Client,
    release: &UpdateRelease,
    updates_dir: &Path,
    cancel: Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(u64, Option<u64>),
{
    let url = release
        .apk_download_url
        .as_deref()
        .ok_or_else(|| "No APK asset attached to this release.".to_string())?;
    let asset_name = sanitize_filename(
        release
            .apk_asset_name
            .as_deref()
            .unwrap_or("cinevault-update.apk"),
    );

    fs::create_dir_all(updates_dir)
        .map_err(|e| format!("Failed to create updates directory: {e}"))?;

    let final_path = updates_dir.join(&asset_name);
    let part_path = updates_dir.join(format!("{asset_name}.part"));
    let _ = fs::remove_file(&part_path);

    let mut resp = client
        .get(url)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .map_err(|e| format!("Download failed to start: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Download failed with HTTP {}", resp.status()));
    }

    let total_bytes = resp
        .content_length()
        .filter(|&len| len > 0)
        .or_else(|| (release.apk_size > 0).then_some(release.apk_size));

    let mut file = File::create(&part_path)
        .map_err(|e| format!("Failed to create temporary APK file: {e}"))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    on_progress(0, total_bytes);

    loop {
        if cancel.load(AtomicOrdering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(&part_path);
            return Err("Download cancelled.".to_string());
        }

        let chunk = match resp.chunk().await {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => {
                drop(file);
                let _ = fs::remove_file(&part_path);
                return Err(format!("Download interrupted: {e}"));
            }
        };

        if let Err(e) = file.write_all(&chunk) {
            drop(file);
            let _ = fs::remove_file(&part_path);
            return Err(format!("Failed writing APK to storage: {e}"));
        }
        if release.apk_sha256.is_some() {
            hasher.update(&chunk);
        }
        downloaded += chunk.len() as u64;

        if last_emit.elapsed() >= Duration::from_millis(120) {
            on_progress(downloaded, total_bytes);
            last_emit = Instant::now();
        }
    }

    if let Err(e) = file.flush() {
        drop(file);
        let _ = fs::remove_file(&part_path);
        return Err(format!("Failed flushing APK file: {e}"));
    }
    drop(file);

    if downloaded == 0 {
        let _ = fs::remove_file(&part_path);
        return Err("Downloaded APK file is empty.".to_string());
    }
    if release.apk_size > 0 && downloaded != release.apk_size {
        let _ = fs::remove_file(&part_path);
        return Err(format!(
            "Downloaded file size mismatch (got {downloaded} bytes, expected {}).",
            release.apk_size
        ));
    }
    if let Some(expected_sha) = release.apk_sha256.as_deref() {
        let digest = hasher.finalize();
        let actual: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        if !actual.eq_ignore_ascii_case(expected_sha) {
            let _ = fs::remove_file(&part_path);
            return Err("Downloaded APK SHA-256 verification failed.".to_string());
        }
    }

    on_progress(downloaded, total_bytes);

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&part_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("Failed to finalize APK file: {e}")
    })?;

    cleanup_stale_apks(updates_dir, Some(&asset_name));
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_ordering() {
        let v1_2_0 = SemVer::parse("v1.2.0").unwrap();
        let v1_10_0 = SemVer::parse("1.10.0").unwrap();
        let v1_2_0_rc1 = SemVer::parse("V1.2.0-rc.1").unwrap();
        let v1_2_0_beta1 = SemVer::parse("1.2.0-beta.1").unwrap();
        let v1_2_1 = SemVer::parse("1.2.1").unwrap();

        assert!(v1_10_0 > v1_2_0);
        assert!(v1_2_0_rc1 < v1_2_0);
        assert!(v1_2_0_beta1 < v1_2_0_rc1);
        assert!(v1_2_1 > v1_2_0);
        assert_eq!(SemVer::parse("v1.2.0"), SemVer::parse("1.2.0"));

        assert!(SemVer::parse("").is_none());
        assert!(SemVer::parse("release-latest").is_none());
        assert!(SemVer::parse("v1.x.0").is_none());
        assert!(SemVer::parse("v1").is_none());
        assert!(SemVer::parse("1.2.0-").is_none());
    }

    #[test]
    fn skip_this_version_suppresses_until_strictly_newer() {
        assert!(!should_show_auto_prompt("1.1.0", "1.2.0", "1.2.0", 0, 1_000));
        assert!(!should_show_auto_prompt("1.1.0", "1.1.9", "1.2.0", 0, 1_000));
        assert!(should_show_auto_prompt("1.1.0", "1.2.1", "1.2.0", 0, 1_000));
        assert!(should_show_auto_prompt("1.1.0", "1.3.0", "1.2.0", 0, 1_000));
        assert!(should_show_auto_prompt("1.1.0", "2.0.0", "1.2.0", 0, 1_000));
        assert!(!should_show_auto_prompt("1.2.0", "1.2.0", "", 0, 1_000));
    }

    #[test]
    fn remind_me_later_snooze_timer() {
        let deadline = 1_700_000_000 + REMIND_LATER_SECONDS;
        assert!(!should_show_auto_prompt(
            "1.0.0",
            "1.2.0",
            "",
            deadline,
            deadline - 1
        ));
        assert!(should_show_auto_prompt(
            "1.0.0",
            "1.2.0",
            "",
            deadline,
            deadline
        ));
        assert!(should_show_auto_prompt(
            "1.0.0",
            "1.2.0",
            "",
            deadline,
            deadline + 60
        ));
    }

    #[test]
    fn apk_asset_selection_prefers_arm64_release() {
        let assets = vec![
            GithubAssetDto {
                name: "checksums.txt".into(),
                browser_download_url: "https://example.com/checksums.txt".into(),
                size: 100,
                digest: None,
            },
            GithubAssetDto {
                name: "cinevault-debug.apk".into(),
                browser_download_url: "https://example.com/debug.apk".into(),
                size: 10,
                digest: None,
            },
            GithubAssetDto {
                name: "cinevault-universal-release.apk".into(),
                browser_download_url: "https://example.com/universal.apk".into(),
                size: 20,
                digest: None,
            },
            GithubAssetDto {
                name: "cinevault-arm64-v8a-release.apk".into(),
                browser_download_url: "https://example.com/arm64.apk".into(),
                size: 30,
                digest: Some(
                    "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                        .into(),
                ),
            },
        ];

        let best = select_apk_asset(&assets).unwrap();
        assert_eq!(best.name, "cinevault-arm64-v8a-release.apk");
        assert!(parse_sha256_digest(best.digest.as_deref()).is_some());

        let empty: Vec<GithubAssetDto> = Vec::new();
        assert!(select_apk_asset(&empty).is_none());
    }
}
