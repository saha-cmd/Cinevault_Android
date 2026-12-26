---
description: Audit for secrets, commit, and push clean CineVault-Android changes to GitHub main without publishing a release.
---

# Update GitHub (`CineVault-Android`)

Audit the working tree and staged changes for secrets or unwanted artifacts, commit with a Conventional Commit message, and push to `origin main`. **Never create Git tags or GitHub Releases.**

## Steps (PowerShell, run from project root)

1. Confirm `.gitignore` exists and covers all required patterns:
   - Secrets, OAuth & signing: `.env`, `*.env`, `client_secrets.json`, `*client_secret*.json`, `credentials.json`, `google-services.json`, `auth_state.json`, `google_drive_tokens.json`, `*tokens*.json`, `tokens/`, `*.token`, `app_settings.json`, `keystore.properties`, `android/local.properties`, `*.jks`, `*.keystore`
   - Notebook automation private state: `.notebook_config.local.json`, `.notebook-browser-profile/`, `.notebook-venv/`, `*storage_state*.json`, `playwright-report/`, `test-results/`, `*.har`
   - Local DBs, caches & bundle: `cache/`, `*cache*.json`, `project_source_bundle.md`, `cinevault.db`, `cinevault.db-wal`, `cinevault.db-shm`, `*.db`, `*.sqlite`, `*.sqlite3`, `cinevault_library.json`
   - Rust, Android NDK, Gradle & helper deps: `target/`, `**/*.rs.bk`, `build/`, `.gradle/`, `android/.gradle/`, `android/build/`, `android/app/build/`, `android/app/src/main/jniLibs/`, `node_modules/`, `scripts/notebook_sync/node_modules/`, `out/`, `dist/`, `*.so`, `*.aab`, `*.apk`, `*.ap_`, `*.dex`, `*.msi`, `*.exe`
   - IDE & OS: `.idea/`, `.vscode/`, `.DS_Store`, `Thumbs.db`
   - Keep `Cargo.lock` trackable for Git.

2. Untrack any accidentally cached sensitive, session, DB, bundle, or build paths without deleting local files:

```powershell
git rm --cached -rf --ignore-unmatch cache/ tokens/ target/ build/ .gradle/ android/.gradle/ android/build/ android/app/build/ android/app/src/main/jniLibs/ node_modules/ scripts/notebook_sync/node_modules/ .idea/ .notebook-browser-profile/ .notebook-venv/ playwright-report/ test-results/ 2>$null
git rm --cached -f --ignore-unmatch .env client_secrets.json credentials.json google-services.json auth_state.json google_drive_tokens.json app_settings.json android/local.properties keystore.properties cinevault.db cinevault.db-wal cinevault.db-shm cinevault_library.json project_source_bundle.md .notebook_config.local.json 2>$null
```

3. Stage clean files:

```powershell
git add .gitignore
git add -A
```

4. Automated **path leak audit** (abort on match):

```powershell
$pathPattern = '\.env|client_secret|credentials\.json|google-services\.json|auth_state\.json|google_drive_tokens\.json|(^|/)tokens/|\.token$|app_settings\.json|local\.properties|keystore\.properties|cinevault\.db|\.sqlite|cinevault_library\.json|(^|/)cache/|project_source_bundle\.md|\.notebook_config\.local\.json|\.notebook-browser-profile/|\.notebook-venv/|storage_state|playwright-report/|test-results/|\.har$|jniLibs/|(^|/)target/|\.so$|\.msi$|\.apk$|\.aab$|\.exe$|\.keystore$|\.jks$'
$leaks = git diff --cached --name-only | Select-String -Pattern $pathPattern
if ($leaks) {
    Write-Error "CRITICAL SECURITY ABORT: Sensitive or binary files staged:`n$leaks"
    exit 1
}
```

5. Automated **staged diff content leak audit** (abort on real secrets or hardcoded Notebook URLs, avoiding false positives on literal documentation regex labels and allowing ONLY the verified `"test_key"` unit-test placeholder in `src/config.rs`):

```powershell
$contentPattern = '^\+.*(GOCSPX-[A-Za-z0-9_-]{8,}|-----BEGIN [A-Z ]*PRIVATE KEY-----|"refresh_token"\s*:\s*"[^"]{8,}"|"access_token"\s*:\s*"[^"]{8,}"|"omdb_api_key"\s*:\s*"(?!test_key")[^"]+"|"tmdb_api_key"\s*:\s*"[^"]+"|notebook\.google\.com/notebook/[0-9a-f-]{20,})'
$contentLeaks = git diff --cached -U0 | Select-String -Pattern $contentPattern
if ($contentLeaks) {
    Write-Error "CRITICAL SECURITY ABORT: Potential secret or private Notebook URL detected in staged diff."
    exit 1
}
```

6. Inspect staged status and diff stat:

```powershell
git status --short
git diff --cached --stat
```

   If nothing is staged, print `"Working tree clean - nothing to push"` and stop.

7. Create a concise Conventional Commit message based on the actual staged files, commit, and push to `origin main`:

```powershell
git commit -m "<type>: <summary>"
git push -u origin main
```

   Report commit hash, pushed branch, and summary. Never create Git tags or GitHub Releases.
