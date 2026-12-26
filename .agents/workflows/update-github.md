---
description: Audit for secrets, bump version when needed, test, commit, tag, and push to trigger an automated signed Android APK GitHub Release.
---

# Update GitHub & Publish Release (`CineVault-Android`)

Audit the working tree and staged changes for secrets or unwanted artifacts, verify host unit tests pass, determine the next semantic version + `versionCode`, commit with a Conventional Commit message, create an annotated `vX.Y.Z` tag, and push `main` + the tag to trigger `.github/workflows/release.yml`.

## Steps (PowerShell 5.1, run from project root)

1. **Confirm `.gitignore` coverage** and untrack any accidentally cached secrets, DBs, caches, bundles, or build artifacts (preserving local files):
   - Secrets, OAuth & signing: `.env`, `*.env`, `client_secrets*`, `client_secrets.json`, `*client_secret*.json`, `credentials.json`, `google-services.json`, `auth_state.json`, `google_drive_tokens.json`, `*tokens*.json`, `tokens/`, `*.token`, `app_settings.json`, `keystore.properties`, `android/keystore.properties`, `android/local.properties`, `*.jks`, `*.keystore`
   - Notebook automation private state: `.notebook_config.local.json`, `.notebook-browser-profile/`, `.notebook-venv/`, `*storage_state*.json`, `playwright-report/`, `test-results/`, `*.har`
   - Local DBs, caches & bundle: `cache/`, `*cache*.json`, `project_source_bundle.md`, `cinevault.db`, `cinevault.db-wal`, `cinevault.db-shm`, `*.db`, `*.db*`, `*.sqlite`, `*.sqlite*`, `*.sqlite3`, `cinevault_library.json`
   - Rust, Android NDK, Gradle & helper deps: `target/`, `**/*.rs.bk`, `build/`, `.gradle/`, `android/.gradle/`, `android/build/`, `android/app/build/`, `android/app/src/main/jniLibs/`, `node_modules/`, `scripts/notebook_sync/node_modules/`, `out/`, `dist/`, `*.so`, `*.aab`, `*.apk`, `*.ap_`, `*.dex`, `*.msi`, `*.exe`
   - IDE & OS: `.idea/`, `.vscode/`, `.DS_Store`, `Thumbs.db`
   - Keep `Cargo.lock`, `android/gradlew`, `android/gradlew.bat`, and `android/gradle/wrapper/` trackable in Git.

```powershell
git rm --cached -rf --ignore-unmatch cache/ tokens/ target/ build/ .gradle/ android/.gradle/ android/build/ android/app/build/ android/app/src/main/jniLibs/ node_modules/ scripts/notebook_sync/node_modules/ .idea/ .notebook-browser-profile/ .notebook-venv/ playwright-report/ test-results/ dist/ 2>$null
git rm --cached -f --ignore-unmatch .env client_secrets.json credentials.json google-services.json auth_state.json google_drive_tokens.json app_settings.json android/local.properties keystore.properties android/keystore.properties cinevault.db cinevault.db-wal cinevault.db-shm cinevault_library.json project_source_bundle.md .notebook_config.local.json 2>$null
```

2. **Inspect working tree, diff, and existing release tags:**

```powershell
git status --short
git diff --stat
$latestTag = (git tag --sort=-v:refname | Where-Object { $_ -match '^v\d+\.\d+\.\d+$' } | Select-Object -First 1)
Write-Output "LATEST_TAG=$latestTag"
if ($latestTag) {
    git log "$latestTag..HEAD" --oneline
}
```

3. **Determine the release version (`vX.Y.Z`) and `versionCode`:**
   - **If NO `v*` tag exists yet:** keep `Cargo.toml` `version = "0.1.0"`, `android/app/build.gradle.kts` `versionName = "0.1.0"`, and `versionCode = 1` for the first release (`v0.1.0`).
   - **If a `v*` tag already exists:**
     - Check whether there are uncommitted changes (`git status --short`) OR commits since `$latestTag` (`git log "$latestTag..HEAD" --oneline`).
     - If **both** are empty, print `"Already released at $latestTag - nothing new to release"` and **stop**.
     - Otherwise, inspect the commits/changes since `$latestTag`:
       - Bump **minor** (`0.(y+1).0`) for major new features (`feat:` / `feat!`).
       - Bump **patch** (`0.y.(z+1)`) for fixes/tweaks (default to patch if unsure).
     - Update `version = "X.Y.Z"` in `Cargo.toml`, AND update `versionName = "X.Y.Z"` + increment `versionCode` by `+1` in `android/app/build.gradle.kts`.
     - Ensure `Cargo.toml` `version` and `android/app/build.gradle.kts` `versionName` match identically.

4. **Run host unit tests (abort release on failure):**

```powershell
cargo test
if ($LASTEXITCODE -ne 0) {
    Write-Error "ABORT: cargo test failed. Fix failing tests before releasing."
    exit 1
}
```

5. **Stage clean files:**

```powershell
git add .gitignore
git add -A
```

6. **Automated staged file-path leak audit (abort on match):**

```powershell
$pathPattern = '\.env|client_secret|credentials\.json|google-services\.json|auth_state\.json|google_drive_tokens\.json|(^|/)tokens/|\.token$|app_settings\.json|local\.properties|keystore\.properties|cinevault\.db|\.sqlite|cinevault_library\.json|(^|/)cache/|project_source_bundle\.md|\.notebook_config\.local\.json|\.notebook-browser-profile/|\.notebook-venv/|storage_state|playwright-report/|test-results/|\.har$|jniLibs/|(^|/)target/|\.so$|\.msi$|\.apk$|\.aab$|\.exe$|\.keystore$|\.jks$'
$leaks = git diff --cached --name-only | Select-String -Pattern $pathPattern
if ($leaks) {
    Write-Error "CRITICAL SECURITY ABORT: Sensitive or binary files staged:`n$leaks"
    exit 1
}
```

7. **Automated staged diff content leak audit (abort on match):**
   - Blocks `GOCSPX-` secrets, private key headers, populated `refresh_token`/`access_token`/`omdb_api_key`/`tmdb_api_key` (allowing ONLY the verified `"test_key"` unit-test placeholder at `src/config.rs:114`), and private Notebook URLs.

```powershell
$contentPattern = '^\+.*(GOCSPX-[A-Za-z0-9_-]{8,}|-----BEGIN [A-Z ]*PRIVATE KEY-----|"refresh_token"\s*:\s*"[^"]{8,}"|"access_token"\s*:\s*"[^"]{8,}"|"omdb_api_key"\s*:\s*"(?!test_key")[^"]+"|"tmdb_api_key"\s*:\s*"[^"]+"|notebook\.google\.com/notebook/[0-9a-f-]{20,})'
$contentLeaks = git diff --cached -U0 | Select-String -Pattern $contentPattern
if ($contentLeaks) {
    Write-Error "CRITICAL SECURITY ABORT: Potential secret or private Notebook URL detected in staged diff."
    exit 1
}
```

8. **Commit staged changes with a Conventional Commit message (if anything is staged):**

```powershell
git status --short
git diff --cached --stat
$staged = git diff --cached --name-only
if ($staged) {
    git commit -m "<type>: <summary> (vX.Y.Z)"
    if ($LASTEXITCODE -ne 0) { exit 1 }
}
```

   Example commit messages: `chore(release): prepare v0.1.0` or `feat: <summary> (vX.Y.Z)`.

9. **Create an annotated release tag with a brief bullet list of changes since the previous tag:**

```powershell
$tagMsg = "CineVault Android vX.Y.Z`n`n- <bullet 1>`n- <bullet 2>"
git tag -a vX.Y.Z -m $tagMsg
if ($LASTEXITCODE -ne 0) { exit 1 }
```

10. **Push `main` and the new tag (never force-push):**

```powershell
git push origin main
if ($LASTEXITCODE -ne 0) { exit 1 }
git push origin vX.Y.Z
if ($LASTEXITCODE -ne 0) { exit 1 }
git rev-parse --short HEAD
```

11. **Report summary:**
    - Commit hash
    - New version (`vX.Y.Z`) and `versionCode`
    - Pushed tag (`vX.Y.Z`)
    - GitHub Actions URL where the signed APK release builds: `https://github.com/saha-cmd/CineVault_Android/actions`
    - Releases URL where the APK & `.sha256` checksum appear: `https://github.com/saha-cmd/CineVault_Android/releases`
