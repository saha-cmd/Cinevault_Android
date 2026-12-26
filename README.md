# CineVault Android

Native Android companion and standalone mobile app for **CineVault**, written in **100% Rust (`edition = "2024"`)** with `eframe`/`egui`, bundled `rusqlite`, pure-Rust TLS (`reqwest` + `rustls`), Google Drive PKCE bidirectional sync, and a keyless-first metadata pipeline.

## Project Layout

- `src/lib.rs` — `android_main` entrypoint, `rustls` ring crypto provider initialization, and `eframe` runner.
- `src/android_bridge.rs` — JNI + `ndk-context` bridge (data path, system bar insets, external URLs, Chrome Custom Tabs OAuth, SAF JSON export/import, lifecycle hooks) with desktop fallbacks.
- `src/models.rs` & `src/config.rs` — Shared CineVault models, `WatchStatus` normalization, Smart Anime Detection, `AppPaths`, and `AppSettings`.
- `src/db.rs` — Canonical 4-table SQLite schema (`library`, `library_tombstones`, `discover_cache`, `imdb_ratings`), `export_v2_json_string`, and two-way `merge_remote_sync`.
- `src/google_drive.rs` — OAuth 2.0 PKCE (`S256`) authentication and Drive v3 multipart sync (`CineVault/cinevault_library.json`).
- `src/imdb.rs`, `src/tmdb.rs`, `src/media_service.rs` — Keyless-first metadata (IMDb suggestions + 7-day GZIP TSV ratings, TVMaze, Jikan, AniList, Wikidata/Wikipedia) + optional OMDb/TMDB.
- `src/image_cache.rs` — SHA-256 disk cache + bounded `tokio` decoding + `egui::TextureHandle` memory cache.
- `src/ui/` — Touch-first "Noir Gold" UI (`theme.rs`, `app.rs`, `discover.rs`, `poster_card.rs`, `library.rs`, `details_view.rs`, `settings_view.rs`).
- `android/` — Gradle Kotlin DSL wrapper (`CineVaultActivity.kt` extending `NativeActivity`).

## Running Host Tests

```bash
cargo test
```

## Building the Android APK

1. Install the Rust Android target and `cargo-ndk`:
   ```bash
   rustup target add aarch64-linux-android
   cargo install cargo-ndk
   ```
2. Configure your Android OAuth 2.0 Client ID prefix in `android/app/src/main/AndroidManifest.xml` (replacing `YOUR_ANDROID_CLIENT_ID_PREFIX`) and in Settings → Developer Options if needed.
3. Build the native `.so` into `android/app/src/main/jniLibs/`:
   ```bash
   cargo ndk -t arm64-v8a -o android/app/src/main/jniLibs build --release
   ```
4. Assemble the APK via Gradle:
   ```bash
   cd android
   ./gradlew assembleRelease
   ```
