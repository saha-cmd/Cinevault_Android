use std::path::Path;

use chrono::Utc;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::db::{Database, DbError};
use crate::models::{SyncMergeSummary, now_timestamp};

pub const DEFAULT_ANDROID_CLIENT_ID: &str =
    "880348211637-ngkng2luo334ps4f90k93klrdn8sd1tq.apps.googleusercontent.com";
pub const DRIVE_FILE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
pub const DRIVE_FOLDER_NAME: &str = "CineVault";
pub const DRIVE_SYNC_FILENAME: &str = "cinevault_library.json";

#[derive(Debug, Error)]
pub enum DriveError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Database error: {0}")]
    Db(#[from] DbError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("OAuth error: {0}")]
    OAuth(String),
    #[error("Drive API error ({status}): {body}")]
    Api { status: u16, body: String },
    #[error("Not signed in to Google Drive")]
    NotSignedIn,
}

/// Cryptographic PKCE challenge + state pair for OAuth 2.0 public clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkceSession {
    pub code_verifier: String,
    pub code_challenge: String,
    pub state: String,
    pub redirect_uri: String,
    pub client_id: String,
}

/// Persisted Google OAuth 2.0 token bundle stored in `google_drive_tokens.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct GoogleDriveTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub token_type: String,
    pub scope: String,
    pub expires_at_epoch: i64,
    pub account_email: String,
    pub last_synced_at: String,
    pub client_id: String,
}

impl GoogleDriveTokens {
    pub fn load(path: &Path) -> Option<Self> {
        let raw = std::fs::read_to_string(path).ok()?;
        let parsed: Self = serde_json::from_str(&raw).ok()?;
        if parsed.access_token.is_empty() && parsed.refresh_token.is_empty() {
            return None;
        }
        Some(parsed)
    }

    pub fn save(&self, path: &Path) -> Result<(), DriveError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }

    pub fn clear(path: &Path) -> Result<(), DriveError> {
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }

    pub fn needs_refresh(&self, now_epoch: i64) -> bool {
        self.access_token.trim().is_empty() || self.expires_at_epoch <= now_epoch + 60
    }
}

/// Encode bytes using Base64URL without `=` padding (RFC 4648 §5).
pub fn base64url_encode_nopad(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };

        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        }
        if i + 2 < input.len() {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        }
        i += 3;
    }
    out
}

/// Fill `buf` with cryptographically strong random bytes (`/dev/urandom` on Unix/Android,
/// high-entropy SHA-256 whitening fallback on Windows host tests).
fn fill_random_bytes(buf: &mut [u8]) {
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom")
            && f.read_exact(buf).is_ok()
        {
            return;
        }
    }

    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};

    let mut seed = Vec::with_capacity(64);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    seed.extend_from_slice(&now.as_nanos().to_le_bytes());
    seed.extend_from_slice(&std::process::id().to_le_bytes());
    let stack_addr = (&seed as *const Vec<u8>) as usize;
    seed.extend_from_slice(&stack_addr.to_le_bytes());

    for idx in 0..4u64 {
        let rs = RandomState::new();
        let mut h = rs.build_hasher();
        h.write_u64(idx);
        seed.extend_from_slice(&h.finish().to_le_bytes());
    }

    let mut written = 0usize;
    let mut counter = 0u64;
    while written < buf.len() {
        let mut hasher = Sha256::new();
        hasher.update(&seed);
        hasher.update(counter.to_le_bytes());
        let digest = hasher.finalize();
        let take = (buf.len() - written).min(digest.len());
        buf[written..written + take].copy_from_slice(&digest[..take]);
        written += take;
        counter += 1;
    }
}

/// Generate a 64-char PKCE `code_verifier`, SHA-256 `S256` `code_challenge`, and `state`.
pub fn create_pkce_session(client_id: &str) -> PkceSession {
    let effective_client_id = if client_id.trim().is_empty() {
        DEFAULT_ANDROID_CLIENT_ID
    } else {
        client_id.trim()
    };

    // 48 random bytes -> 64 Base64URL-no-pad characters
    let mut verifier_raw = [0u8; 48];
    fill_random_bytes(&mut verifier_raw);
    let code_verifier = base64url_encode_nopad(&verifier_raw);

    let challenge_digest = Sha256::digest(code_verifier.as_bytes());
    let code_challenge = base64url_encode_nopad(&challenge_digest);

    let mut state_raw = [0u8; 24];
    fill_random_bytes(&mut state_raw);
    let state = base64url_encode_nopad(&state_raw);

    let prefix = effective_client_id
        .strip_suffix(".apps.googleusercontent.com")
        .unwrap_or(effective_client_id);
    let redirect_uri = format!("com.googleusercontent.apps.{prefix}:/oauth2redirect");

    PkceSession {
        code_verifier,
        code_challenge,
        state,
        redirect_uri,
        client_id: effective_client_id.to_string(),
    }
}

/// Percent-encode a query parameter value per RFC 3986.
pub fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Percent-decode a query parameter value.
pub fn url_decode_component(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                    && let Ok(val) = u8::from_str_radix(hex, 16)
                {
                    out.push(val);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Build the Google OAuth 2.0 authorization URL for Chrome Custom Tabs.
pub fn build_oauth_authorize_url(session: &PkceSession) -> String {
    log::info!(
        "[OAuth] Building authorize URL (client_id={}, redirect_uri={})",
        session.client_id,
        session.redirect_uri
    );
    if session.client_id.contains("YOUR_ANDROID_CLIENT_ID_PREFIX") {
        log::warn!(
            "[OAuth] client_id is still using placeholder YOUR_ANDROID_CLIENT_ID_PREFIX; Google OAuth will return HTTP 400 until replaced"
        );
    }
    format!(
        "https://accounts.google.com/o/oauth2/v2/auth\
         ?client_id={}\
         &redirect_uri={}\
         &response_type=code\
         &scope={}\
         &access_type=offline\
         &prompt=consent\
         &code_challenge={}\
         &code_challenge_method=S256\
         &state={}",
        url_encode_component(&session.client_id),
        url_encode_component(&session.redirect_uri),
        url_encode_component(DRIVE_FILE_SCOPE),
        url_encode_component(&session.code_challenge),
        url_encode_component(&session.state),
    )
}

/// Parse an incoming OAuth redirect URI and verify its `state` matches `expected_state`.
pub fn parse_oauth_redirect(redirect_uri: &str, expected_state: &str) -> Result<String, DriveError> {
    let query = redirect_uri
        .split_once('?')
        .map(|(_, q)| q)
        .unwrap_or("")
        .split('#')
        .next()
        .unwrap_or("");

    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    let mut error: Option<String> = None;

    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = url_decode_component(k);
        let val = url_decode_component(v);
        match key.as_str() {
            "code" => code = Some(val),
            "state" => state = Some(val),
            "error" => error = Some(val),
            _ => {}
        }
    }

    if let Some(err) = error {
        return Err(DriveError::OAuth(format!("Authorization denied: {err}")));
    }

    match state.as_deref() {
        Some(s) if s == expected_state => {}
        _ => return Err(DriveError::OAuth("OAuth state mismatch".to_string())),
    }

    code.filter(|c| !c.is_empty())
        .ok_or_else(|| DriveError::OAuth("Missing authorization code in redirect".to_string()))
}

#[derive(Debug, Deserialize)]
struct TokenEndpointResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: i64,
    #[serde(default)]
    token_type: String,
    #[serde(default)]
    scope: String,
}

#[derive(Debug, Deserialize)]
struct DriveAboutResponse {
    user: Option<DriveUser>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveUser {
    email_address: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveFilesListResponse {
    #[serde(default)]
    files: Vec<DriveFileMetadata>,
}

#[derive(Debug, Deserialize)]
struct DriveFileMetadata {
    id: String,
    #[allow(dead_code)]
    name: Option<String>,
}

fn encode_form_body(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", url_encode_component(k), url_encode_component(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Exchange an authorization `code` for access/refresh tokens using PKCE (no `client_secret`).
pub async fn exchange_code_for_tokens(
    client: &Client,
    session: &PkceSession,
    code: &str,
    tokens_path: &Path,
) -> Result<GoogleDriveTokens, DriveError> {
    let form_body = encode_form_body(&[
        ("client_id", session.client_id.as_str()),
        ("code", code),
        ("code_verifier", session.code_verifier.as_str()),
        ("redirect_uri", session.redirect_uri.as_str()),
        ("grant_type", "authorization_code"),
    ]);
    let resp = client
        .post("https://oauth2.googleapis.com/token")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form_body)
        .send()
        .await?;

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(DriveError::Api { status, body });
    }

    let payload: TokenEndpointResponse = resp.json().await?;
    let now = Utc::now().timestamp();
    let email = fetch_drive_user_email(client, &payload.access_token)
        .await
        .unwrap_or_default();

    let tokens = GoogleDriveTokens {
        access_token: payload.access_token,
        refresh_token: payload.refresh_token.unwrap_or_default(),
        token_type: if payload.token_type.is_empty() {
            "Bearer".to_string()
        } else {
            payload.token_type
        },
        scope: payload.scope,
        expires_at_epoch: now + payload.expires_in.max(60),
        account_email: email,
        last_synced_at: String::new(),
        client_id: session.client_id.clone(),
    };
    tokens.save(tokens_path)?;
    Ok(tokens)
}

/// Refresh access token automatically when `expires_at_epoch <= now + 60`.
pub async fn ensure_valid_tokens(
    client: &Client,
    tokens_path: &Path,
) -> Result<GoogleDriveTokens, DriveError> {
    let mut tokens = GoogleDriveTokens::load(tokens_path).ok_or(DriveError::NotSignedIn)?;
    let now = Utc::now().timestamp();
    if !tokens.needs_refresh(now) {
        return Ok(tokens);
    }

    if tokens.refresh_token.trim().is_empty() {
        return Err(DriveError::OAuth(
            "Token expired and no refresh_token is available; please reconnect Google Drive."
                .to_string(),
        ));
    }

    let client_id = if tokens.client_id.trim().is_empty() {
        DEFAULT_ANDROID_CLIENT_ID
    } else {
        tokens.client_id.trim()
    };

    let form_body = encode_form_body(&[
        ("client_id", client_id),
        ("refresh_token", tokens.refresh_token.as_str()),
        ("grant_type", "refresh_token"),
    ]);
    let resp = client
        .post("https://oauth2.googleapis.com/token")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form_body)
        .send()
        .await?;

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(DriveError::Api { status, body });
    }

    let payload: TokenEndpointResponse = resp.json().await?;
    tokens.access_token = payload.access_token;
    if let Some(rt) = payload.refresh_token
        && !rt.is_empty()
    {
        tokens.refresh_token = rt;
    }
    if !payload.scope.is_empty() {
        tokens.scope = payload.scope;
    }
    tokens.expires_at_epoch = Utc::now().timestamp() + payload.expires_in.max(60);
    if tokens.account_email.is_empty() {
        tokens.account_email = fetch_drive_user_email(client, &tokens.access_token)
            .await
            .unwrap_or_default();
    }
    tokens.save(tokens_path)?;
    Ok(tokens)
}

async fn fetch_drive_user_email(client: &Client, access_token: &str) -> Option<String> {
    let resp = client
        .get("https://www.googleapis.com/drive/v3/about")
        .query(&[("fields", "user(emailAddress)")])
        .bearer_auth(access_token)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let about: DriveAboutResponse = resp.json().await.ok()?;
    about.user.and_then(|u| u.email_address)
}

/// Perform full bidirectional Drive sync:
/// 1. Ensure valid OAuth token
/// 2. Find or create `CineVault` folder
/// 3. Find `cinevault_library.json`
/// 4. If absent: initial multipart upload of local `export_v2_json_string()`
/// 5. If present: download -> `db.merge_remote_sync()` -> re-export -> multipart PATCH update
pub async fn sync_library_with_drive(
    client: &Client,
    db: &Database,
    tokens_path: &Path,
) -> Result<(SyncMergeSummary, String), DriveError> {
    let mut tokens = ensure_valid_tokens(client, tokens_path).await?;
    let folder_id = find_or_create_cinevault_folder(client, &tokens.access_token).await?;
    let existing_file = find_file_in_folder(client, &tokens.access_token, &folder_id).await?;

    let summary = if let Some(file_id) = existing_file {
        let remote_json = download_file_content(client, &tokens.access_token, &file_id).await?;
        let summary = db.merge_remote_sync(&remote_json)?;
        let merged_json = db.export_v2_json_string()?;
        patch_sync_file(client, &tokens.access_token, &file_id, &merged_json).await?;
        summary
    } else {
        let local_json = db.export_v2_json_string()?;
        create_sync_file(client, &tokens.access_token, &folder_id, &local_json).await?;
        let total = db.list_library()?.len();
        SyncMergeSummary {
            inserted: 0,
            updated: 0,
            deleted: 0,
            unchanged: total,
        }
    };

    let synced_at = now_timestamp();
    tokens.last_synced_at = synced_at.clone();
    tokens.save(tokens_path)?;

    Ok((summary, synced_at))
}

async fn find_or_create_cinevault_folder(
    client: &Client,
    access_token: &str,
) -> Result<String, DriveError> {
    let q = format!(
        "name = '{DRIVE_FOLDER_NAME}' and mimeType = 'application/vnd.google-apps.folder' and trashed = false"
    );
    let resp = client
        .get("https://www.googleapis.com/drive/v3/files")
        .query(&[
            ("q", q.as_str()),
            ("fields", "files(id,name)"),
            ("spaces", "drive"),
        ])
        .bearer_auth(access_token)
        .send()
        .await?;

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(DriveError::Api { status, body });
    }

    let list: DriveFilesListResponse = resp.json().await?;
    if let Some(folder) = list.files.into_iter().next() {
        return Ok(folder.id);
    }

    let create_resp = client
        .post("https://www.googleapis.com/drive/v3/files")
        .bearer_auth(access_token)
        .json(&serde_json::json!({
            "name": DRIVE_FOLDER_NAME,
            "mimeType": "application/vnd.google-apps.folder"
        }))
        .send()
        .await?;

    let c_status = create_resp.status().as_u16();
    if !create_resp.status().is_success() {
        let body = create_resp.text().await.unwrap_or_default();
        return Err(DriveError::Api {
            status: c_status,
            body,
        });
    }

    let created: DriveFileMetadata = create_resp.json().await?;
    Ok(created.id)
}

async fn find_file_in_folder(
    client: &Client,
    access_token: &str,
    folder_id: &str,
) -> Result<Option<String>, DriveError> {
    let q = format!(
        "name = '{DRIVE_SYNC_FILENAME}' and '{folder_id}' in parents and trashed = false"
    );
    let resp = client
        .get("https://www.googleapis.com/drive/v3/files")
        .query(&[
            ("q", q.as_str()),
            ("fields", "files(id,name)"),
            ("spaces", "drive"),
        ])
        .bearer_auth(access_token)
        .send()
        .await?;

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(DriveError::Api { status, body });
    }

    let list: DriveFilesListResponse = resp.json().await?;
    Ok(list.files.into_iter().next().map(|f| f.id))
}

async fn download_file_content(
    client: &Client,
    access_token: &str,
    file_id: &str,
) -> Result<String, DriveError> {
    let url = format!("https://www.googleapis.com/drive/v3/files/{file_id}?alt=media");
    let resp = client.get(&url).bearer_auth(access_token).send().await?;
    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(DriveError::Api { status, body });
    }
    Ok(resp.text().await?)
}

fn build_multipart_related_body(
    boundary: &str,
    metadata_json: &str,
    content_json: &str,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(metadata_json.len() + content_json.len() + 256);
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Type: application/json; charset=UTF-8\r\n\r\n");
    body.extend_from_slice(metadata_json.as_bytes());
    body.extend_from_slice(format!("\r\n--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Type: application/json; charset=UTF-8\r\n\r\n");
    body.extend_from_slice(content_json.as_bytes());
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

async fn create_sync_file(
    client: &Client,
    access_token: &str,
    folder_id: &str,
    content_json: &str,
) -> Result<String, DriveError> {
    let boundary = "cinevault_drive_sync_boundary";
    let metadata = serde_json::json!({
        "name": DRIVE_SYNC_FILENAME,
        "parents": [folder_id],
        "mimeType": "application/json"
    })
    .to_string();
    let body = build_multipart_related_body(boundary, &metadata, content_json);

    let resp = client
        .post("https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart")
        .bearer_auth(access_token)
        .header(
            "Content-Type",
            format!("multipart/related; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await?;

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(DriveError::Api { status, body: text });
    }

    let created: DriveFileMetadata = resp.json().await?;
    Ok(created.id)
}

async fn patch_sync_file(
    client: &Client,
    access_token: &str,
    file_id: &str,
    content_json: &str,
) -> Result<(), DriveError> {
    let boundary = "cinevault_drive_sync_boundary";
    let metadata = serde_json::json!({
        "name": DRIVE_SYNC_FILENAME,
        "mimeType": "application/json"
    })
    .to_string();
    let body = build_multipart_related_body(boundary, &metadata, content_json);

    let url = format!(
        "https://www.googleapis.com/upload/drive/v3/files/{file_id}?uploadType=multipart"
    );
    let resp = client
        .patch(&url)
        .bearer_auth(access_token)
        .header(
            "Content-Type",
            format!("multipart/related; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await?;

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(DriveError::Api { status, body: text });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_verifier_is_64_chars_and_s256_challenge_is_valid() {
        let session = create_pkce_session("12345-abc.apps.googleusercontent.com");
        assert_eq!(session.code_verifier.len(), 64);
        assert!(session
            .code_verifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert!(!session.code_challenge.contains('='));
        assert_eq!(
            session.redirect_uri,
            "com.googleusercontent.apps.12345-abc:/oauth2redirect"
        );

        let expected_digest = Sha256::digest(session.code_verifier.as_bytes());
        assert_eq!(
            session.code_challenge,
            base64url_encode_nopad(&expected_digest)
        );
    }

    #[test]
    fn oauth_url_and_redirect_state_validation() {
        let session = create_pkce_session("my-prefix.apps.googleusercontent.com");
        let auth_url = build_oauth_authorize_url(&session);
        assert!(auth_url.contains("accounts.google.com/o/oauth2/v2/auth"));
        assert!(auth_url.contains("code_challenge_method=S256"));
        assert!(auth_url.contains("access_type=offline"));
        assert!(auth_url.contains("prompt=consent"));

        let good_redirect = format!(
            "com.googleusercontent.apps.my-prefix:/oauth2redirect?code=4%2F0AfJoh&state={}",
            url_encode_component(&session.state)
        );
        let code = parse_oauth_redirect(&good_redirect, &session.state).unwrap();
        assert_eq!(code, "4/0AfJoh");

        let bad_redirect =
            "com.googleusercontent.apps.my-prefix:/oauth2redirect?code=abc&state=wrong";
        assert!(parse_oauth_redirect(bad_redirect, &session.state).is_err());
    }

    #[test]
    fn token_expiry_checks_60s_buffer() {
        let tokens = GoogleDriveTokens {
            access_token: "tok".into(),
            expires_at_epoch: 1000,
            ..Default::default()
        };
        assert!(!tokens.needs_refresh(900));
        assert!(tokens.needs_refresh(940));
        assert!(tokens.needs_refresh(1000));
    }
}
