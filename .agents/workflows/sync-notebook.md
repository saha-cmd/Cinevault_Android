---
description: Generate a clean Markdown source bundle of CineVault-Android, secret-scan it, and upload it to Gemini Notebook via MCP.
---

# Sync Notebook Bundle (`CineVault-Android`)

Generate a clean, secret-free UTF-8 Markdown bundle at `project_source_bundle.md` in the project root (next to `Cargo.toml` and `.gitignore`), secret-scan it, and directly upload/refresh it in Gemini Notebook using the configured `notebooklm` MCP server.

> **Privacy note:** Never hardcode the target Gemini Notebook URL or ID in this file or any Git-tracked file. Always read it at runtime from the untracked local config file `.notebook_config.local.json`.

## Steps

### 1. Generate & Secret-Scan `project_source_bundle.md` (PowerShell from project root)

- Collect: `Cargo.toml`, `src/**`, `android/settings.gradle*`, `android/build.gradle*`, `android/gradle.properties`, `android/app/build.gradle*`, `android/app/src/main/AndroidManifest.xml`, `android/app/src/main/java/**`, `android/app/src/main/kotlin/**`, `android/app/src/main/res/values/**`, plus `README.md` and `AGENTS.md` if present.
- Strictly exclude: secrets/signing, `.notebook_config.local.json`, `.notebook-browser-profile/`, `.notebook-venv/`, `scripts/notebook_sync/`, DBs/exports, `.git/`, `Cargo.lock`, `node_modules/`, `.gradle/`, `.idea/`, `.vscode/`, `target/`, `build/`, `jniLibs/`, `dist/`, `out/`, binaries, images, `*.tsv`, `*.gz`, caches, and `project_source_bundle.md` itself.

```powershell
$ErrorActionPreference = 'Stop'
$root = (Get-Location).Path
$outPath = Join-Path $root 'project_source_bundle.md'

$includePatterns = @(
    '^Cargo\.toml$',
    '^README\.md$',
    '^AGENTS\.md$',
    '^src/.+',
    '^android/settings\.gradle(\.kts)?$',
    '^android/build\.gradle(\.kts)?$',
    '^android/gradle\.properties$',
    '^android/app/build\.gradle(\.kts)?$',
    '^android/app/src/main/AndroidManifest\.xml$',
    '^android/app/src/main/java/.+',
    '^android/app/src/main/kotlin/.+',
    '^android/app/src/main/res/values/.+'
)

$excludeDirRegex = '(^|/)(?:\.git|node_modules|\.gradle|\.idea|\.vscode|target|build|dist|out|cache|tokens|jniLibs|\.notebook-browser-profile|\.notebook-venv|playwright-report|test-results)(/|$)|^scripts/notebook_sync(/|$)|^android/\.gradle(/|$)|^android/build(/|$)|^android/app/build(/|$)|^android/app/src/main/jniLibs(/|$)'
$excludeFileRegex = '(^|/)\.env$|\.env$|(^|/)client_secrets|(^|/)credentials\.json$|(^|/)google-services\.json$|(^|/)auth_state\.json$|(^|/)google_drive_tokens\.json$|tokens.*\.json$|\.token$|(^|/)app_settings\.json$|(^|/)keystore\.properties$|^android/local\.properties$|\.(jks|keystore|db|db-wal|db-shm|sqlite\d*|so|apk|aab|exe|msi|jar|png|jpg|jpeg|webp|ico|tsv|gz|har)$|(^|/)cinevault_library\.json$|(^|/)Cargo\.lock$|cache.*\.json$|storage_state.*\.json$|^\.notebook_config\.local\.json$|^project_source_bundle\.md$'

$allFiles = Get-ChildItem -Path $root -Recurse -File -Force | ForEach-Object {
    $rel = $_.FullName.Substring($root.Length).TrimStart('\', '/') -replace '\\', '/'
    [PSCustomObject]@{ FullName = $_.FullName; Rel = $rel }
} | Where-Object {
    $rel = $_.Rel
    $matchedInclude = $false
    foreach ($pat in $includePatterns) {
        if ($rel -match $pat) { $matchedInclude = $true; break }
    }
    $matchedInclude -and ($rel -notmatch $excludeDirRegex) -and ($rel -notmatch $excludeFileRegex)
} | Sort-Object Rel

function Get-FenceLang([string]$relPath) {
    switch -Regex ([IO.Path]::GetExtension($relPath).ToLowerInvariant()) {
        '^\.rs$'         { return 'rust' }
        '^\.toml$'       { return 'toml' }
        '^\.kt$'         { return 'kotlin' }
        '^\.kts$'        { return 'kotlin' }
        '^\.java$'       { return 'java' }
        '^\.gradle$'     { return 'groovy' }
        '^\.xml$'        { return 'xml' }
        '^\.properties$' { return 'properties' }
        '^\.md$'         { return 'markdown' }
        '^\.json$'       { return 'json' }
        '^\.ya?ml$'      { return 'yaml' }
        default          { return '' }
    }
}

$gitRev = 'uncommitted'
try {
    $revOut = git rev-parse --short HEAD 2>$null
    if ($LASTEXITCODE -eq 0 -and $revOut) {
        $gitRev = ($revOut | Select-Object -First 1).Trim()
    }
} catch {}

$timestamp = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ssK')
$sb = New-Object System.Text.StringBuilder
[void]$sb.AppendLine('# CineVault-Android Source Bundle')
[void]$sb.AppendLine('')
[void]$sb.AppendLine("- Generated: $timestamp")
[void]$sb.AppendLine("- Git Commit: ``$gitRev``")
[void]$sb.AppendLine("- File Count: $($allFiles.Count)")
[void]$sb.AppendLine('')
[void]$sb.AppendLine('## Included Files')
[void]$sb.AppendLine('')
[void]$sb.AppendLine('```text')
foreach ($f in $allFiles) {
    [void]$sb.AppendLine($f.Rel)
}
[void]$sb.AppendLine('```')
[void]$sb.AppendLine('')

foreach ($f in $allFiles) {
    $lang = Get-FenceLang $f.Rel
    $content = [IO.File]::ReadAllText($f.FullName, [Text.UTF8Encoding]::new($false))
    $fence = '```'
    if ($content -match '```') { $fence = '````' }
    [void]$sb.AppendLine("## File: $($f.Rel)")
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine("$fence$lang")
    [void]$sb.Append($content)
    if ($content.Length -gt 0 -and -not $content.EndsWith("`n")) {
        [void]$sb.AppendLine('')
    }
    [void]$sb.AppendLine($fence)
    [void]$sb.AppendLine('')
}

[IO.File]::WriteAllText($outPath, $sb.ToString(), [Text.UTF8Encoding]::new($false))

$item = Get-Item -LiteralPath $outPath
if (-not $item -or $item.Length -eq 0) {
    throw 'project_source_bundle.md is missing or empty.'
}

$bundleLines = [IO.File]::ReadAllLines($outPath, [Text.UTF8Encoding]::new($false))
$secretChecks = @(
    @{ Name = 'Google OAuth Client Secret'; Pattern = 'GOCSPX-[A-Za-z0-9_-]{8,}' },
    @{ Name = 'Private Key Header';         Pattern = '-----BEGIN [A-Z ]*PRIVATE KEY-----' },
    @{ Name = 'Populated refresh_token';    Pattern = '(?i)"?refresh_token"?\s*[:=]\s*["''][^"'']{8,}["'']' },
    @{ Name = 'Populated access_token';     Pattern = '(?i)"?access_token"?\s*[:=]\s*["''][^"'']{8,}["'']' },
    @{ Name = 'Populated omdb_api_key';     Pattern = '(?i)"?omdb_api_key"?\s*[:=]\s*["''][^"'']{1,}["'']' },
    @{ Name = 'Populated tmdb_api_key';     Pattern = '(?i)"?tmdb_api_key"?\s*[:=]\s*["''][^"'']{1,}["'']' },
    @{ Name = 'Private Notebook URL';       Pattern = 'notebook\.google\.com/notebook/[0-9a-f-]{20,}' }
)

$realHits = @()
$allowedWarnings = @()
$currentFile = ''
$fileLineNum = 0
for ($i = 0; $i -lt $bundleLines.Count; $i++) {
    $line = $bundleLines[$i]
    if ($line -match '^## File: (.+)$') {
        $currentFile = $Matches[1]
        $fileLineNum = -2
        continue
    }
    $fileLineNum++
    foreach ($c in $secretChecks) {
        if ($line -match $c.Pattern) {
            if ($c.Name -eq 'Populated omdb_api_key' -and $currentFile -eq 'src/config.rs' -and $line -match 'omdb_api_key\s*=\s*"test_key"') {
                $allowedWarnings += "Allowed unit-test placeholder in $currentFile (line $fileLineNum): `"test_key`""
            } else {
                $realHits += "$($c.Name) in $currentFile (bundle line $($i + 1))"
            }
        }
    }
}

if ($realHits.Count -gt 0) {
    throw ("ABORT BEFORE UPLOAD — Sensitive string detected: " + ($realHits -join '; '))
}

$sizeKB = [Math]::Round($item.Length / 1KB, 2)
$sizeMB = [Math]::Round($item.Length / 1MB, 3)
Write-Output "Bundle OK: $outPath"
Write-Output "Git Commit: $gitRev"
Write-Output "Files included: $($allFiles.Count)"
Write-Output "Size: $sizeKB KB ($sizeMB MB)"
if ($allowedWarnings.Count -gt 0) {
    Write-Output "Secret scan: CLEAN (with allowed test warning)"
    $allowedWarnings | ForEach-Object { Write-Output "  - $_" }
} else {
    Write-Output "Secret scan: CLEAN"
}
```

### 2. Upload / Refresh in Gemini Notebook via `notebooklm` MCP

1. Read `.notebook_config.local.json` from the project root and parse `notebook_url` and `bundle_filename`:

```powershell
$cfg = Get-Content -LiteralPath '.notebook_config.local.json' -Raw | ConvertFrom-Json
if ($cfg.notebook_url -notmatch '/notebook/([0-9a-f-]{20,})') {
    throw 'Invalid notebook_url in .notebook_config.local.json'
}
$notebookId = $Matches[1]
$bundlePath = (Resolve-Path -LiteralPath $cfg.bundle_filename).Path
Write-Output "Loaded local config (notebook ID parsed; URL not printed)"
Write-Output "Bundle path: $bundlePath"
```

2. Call `notebooklm` MCP `notebook_get` with `{ "notebook_id": "<notebookId>" }`.
3. Inspect the returned `sources` array:
   - If any source has `title` equal **exactly** to `project_source_bundle.md`, delete **only** that exact source via `notebooklm` MCP `source_delete` with `{ "source_id": "<id>", "confirm": true }`. Never delete `Chats from Gemini`, GitHub links, PDFs, or any other source.
4. Call `notebooklm` MCP `source_add` with:
   `{ "notebook_id": "<notebookId>", "source_type": "file", "file_path": "<bundlePath>", "wait": true, "wait_timeout": 120 }`
5. Confirm `status` is success and source processing completed.

### 3. Safe Fallback (only if MCP upload fails or auth is stale)

If `notebooklm` MCP is unavailable, auth is stale, or `source_add` fails:
- Do **not** fake success and do **not** delete `project_source_bundle.md`.
- Print the exact error (and mention `nlm login` if auth is stale).
- Run this PowerShell fallback to help the user upload manually:

```powershell
$cfg = Get-Content -LiteralPath '.notebook_config.local.json' -Raw | ConvertFrom-Json
$bundlePath = (Resolve-Path -LiteralPath $cfg.bundle_filename).Path
Set-Clipboard -Value $bundlePath
Start-Process explorer.exe -ArgumentList "/select,`"$bundlePath`""
Start-Process $cfg.notebook_url
```

### 4. Final Output

Report total file count, bundle size (`KB`/`MB`), secret-scan result, and whether the Gemini Notebook upload succeeded or triggered the fallback.
