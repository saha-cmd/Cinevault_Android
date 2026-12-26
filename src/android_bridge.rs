//! Android JNI + `ndk-context` bridge with clean host/desktop fallbacks.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use tokio::sync::mpsc;

/// System bar / display cutout safe-area insets in physical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SafeAreaInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl SafeAreaInsets {
    /// Convert physical pixel insets to `egui::Margin` in logical points.
    pub fn to_egui_margin(self, pixels_per_point: f32) -> egui::Margin {
        let ppp = pixels_per_point.max(1.0);
        egui::Margin {
            left: (self.left / ppp).round() as i8,
            right: (self.right / ppp).round() as i8,
            top: (self.top / ppp).round() as i8,
            bottom: (self.bottom / ppp).round() as i8,
        }
    }

    pub fn top_dp(self, pixels_per_point: f32) -> f32 {
        self.top / pixels_per_point.max(1.0)
    }

    pub fn bottom_dp(self, pixels_per_point: f32) -> f32 {
        self.bottom / pixels_per_point.max(1.0)
    }
}

/// Result delivered asynchronously from Android Storage Access Framework (SAF).
#[derive(Debug, Clone)]
pub enum SafBridgeEvent {
    ExportCompleted { success: bool, message: String },
    ImportCompleted { json_content: Option<String>, error: Option<String> },
}

/// Lifecycle notification emitted from Android activity hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleSignal {
    Resume,
    Pause,
}

static INTERNAL_DATA_PATH: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
static OAUTH_SENDER: OnceLock<Mutex<Option<mpsc::UnboundedSender<String>>>> = OnceLock::new();
static OAUTH_PENDING: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static SAF_SENDER: OnceLock<Mutex<Option<mpsc::UnboundedSender<SafBridgeEvent>>>> = OnceLock::new();
static SAF_PENDING: OnceLock<Mutex<Vec<SafBridgeEvent>>> = OnceLock::new();
static LIFECYCLE_SENDER: OnceLock<Mutex<Option<mpsc::UnboundedSender<LifecycleSignal>>>> =
    OnceLock::new();

fn internal_path_store() -> &'static Mutex<Option<PathBuf>> {
    INTERNAL_DATA_PATH.get_or_init(|| Mutex::new(None))
}

fn oauth_sender_store() -> &'static Mutex<Option<mpsc::UnboundedSender<String>>> {
    OAUTH_SENDER.get_or_init(|| Mutex::new(None))
}

fn oauth_pending_store() -> &'static Mutex<Vec<String>> {
    OAUTH_PENDING.get_or_init(|| Mutex::new(Vec::new()))
}

fn saf_sender_store() -> &'static Mutex<Option<mpsc::UnboundedSender<SafBridgeEvent>>> {
    SAF_SENDER.get_or_init(|| Mutex::new(None))
}

fn saf_pending_store() -> &'static Mutex<Vec<SafBridgeEvent>> {
    SAF_PENDING.get_or_init(|| Mutex::new(Vec::new()))
}

fn lifecycle_sender_store() -> &'static Mutex<Option<mpsc::UnboundedSender<LifecycleSignal>>> {
    LIFECYCLE_SENDER.get_or_init(|| Mutex::new(None))
}

/// Store the resolved internal data directory (called from `android_main` or tests).
pub fn set_internal_data_path(path: PathBuf) {
    if let Ok(mut guard) = internal_path_store().lock() {
        *guard = Some(path);
    }
}

/// Resolve the app's private internal data directory.
pub fn internal_data_path() -> PathBuf {
    if let Ok(guard) = internal_path_store().lock()
        && let Some(path) = guard.as_ref()
    {
        return path.clone();
    }

    #[cfg(target_os = "android")]
    {
        if let Some(path) = android_jni::resolve_files_dir() {
            set_internal_data_path(path.clone());
            return path;
        }
        PathBuf::from("/data/local/tmp/cinevault")
    }

    #[cfg(not(target_os = "android"))]
    {
        let fallback = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(".cinevault_data");
        fallback
    }
}

/// Register the receiver channel for incoming Google OAuth 2.0 redirect URIs.
pub fn register_oauth_redirect_channel(tx: mpsc::UnboundedSender<String>) {
    if let Ok(mut pending) = oauth_pending_store().lock() {
        for uri in pending.drain(..) {
            let _ = tx.send(uri);
        }
    }
    if let Ok(mut guard) = oauth_sender_store().lock() {
        *guard = Some(tx);
    }
}

/// Forward an OAuth redirect URI into the Rust app runtime.
pub fn push_oauth_redirect_uri(uri: String) {
    if let Ok(guard) = oauth_sender_store().lock()
        && let Some(tx) = guard.as_ref()
        && tx.send(uri.clone()).is_ok()
    {
        return;
    }
    if let Ok(mut pending) = oauth_pending_store().lock() {
        pending.push(uri);
    }
}

/// Register the receiver channel for Android SAF import/export callbacks.
pub fn register_saf_channel(tx: mpsc::UnboundedSender<SafBridgeEvent>) {
    if let Ok(mut pending) = saf_pending_store().lock() {
        for ev in pending.drain(..) {
            let _ = tx.send(ev);
        }
    }
    if let Ok(mut guard) = saf_sender_store().lock() {
        *guard = Some(tx);
    }
}

/// Push a SAF completion event into the Rust app runtime.
pub fn push_saf_event(event: SafBridgeEvent) {
    if let Ok(guard) = saf_sender_store().lock()
        && let Some(tx) = guard.as_ref()
        && tx.send(event.clone()).is_ok()
    {
        return;
    }
    if let Ok(mut pending) = saf_pending_store().lock() {
        pending.push(event);
    }
}

/// Register the receiver channel for Android lifecycle signals (`Resume` / `Pause`).
pub fn register_lifecycle_channel(tx: mpsc::UnboundedSender<LifecycleSignal>) {
    if let Ok(mut guard) = lifecycle_sender_store().lock() {
        *guard = Some(tx);
    }
}

/// Emit a lifecycle signal from Android activity events.
pub fn emit_lifecycle_signal(signal: LifecycleSignal) {
    if let Ok(guard) = lifecycle_sender_store().lock()
        && let Some(tx) = guard.as_ref()
    {
        let _ = tx.send(signal);
    }
}

/// Read current Android system bar / cutout insets in physical pixels.
pub fn safe_area_insets() -> SafeAreaInsets {
    #[cfg(target_os = "android")]
    {
        android_jni::read_safe_area_insets().unwrap_or_default()
    }

    #[cfg(not(target_os = "android"))]
    {
        SafeAreaInsets::default()
    }
}

/// Open an external URL (e.g., YouTube trailer, IMDb, streaming link) via `Intent.ACTION_VIEW`.
pub fn open_external_url(url: &str) -> bool {
    #[cfg(target_os = "android")]
    {
        android_jni::call_open_external_url(url)
    }

    #[cfg(not(target_os = "android"))]
    {
        log::info!("[desktop fallback] open_external_url: {url}");
        true
    }
}

/// Launch a Chrome Custom Tab for Google OAuth 2.0 PKCE authentication.
pub fn open_custom_tab(url: &str) -> bool {
    #[cfg(target_os = "android")]
    {
        android_jni::call_open_custom_tab(url)
    }

    #[cfg(not(target_os = "android"))]
    {
        log::info!("[desktop fallback] open_custom_tab: {url}");
        true
    }
}

/// Trigger Android Storage Access Framework `ACTION_CREATE_DOCUMENT` to export JSON backup.
pub fn launch_saf_export(suggested_name: &str, json_content: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        android_jni::call_launch_export_document(suggested_name, json_content)
    }

    #[cfg(not(target_os = "android"))]
    {
        let out_path = internal_data_path().join(suggested_name);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&out_path, json_content).map_err(|e| e.to_string())?;
        push_saf_event(SafBridgeEvent::ExportCompleted {
            success: true,
            message: format!("Exported backup to {}", out_path.display()),
        });
        Ok(())
    }
}

/// Trigger Android Storage Access Framework `ACTION_OPEN_DOCUMENT` to import JSON backup.
pub fn launch_saf_import() -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        android_jni::call_launch_import_document()
    }

    #[cfg(not(target_os = "android"))]
    {
        push_saf_event(SafBridgeEvent::ImportCompleted {
            json_content: None,
            error: Some("SAF file picker is only available on Android devices".to_string()),
        });
        Ok(())
    }
}

#[cfg(target_os = "android")]
mod android_jni {
    use super::*;
    use jni::JNIEnv;
    use jni::objects::{JClass, JIntArray, JObject, JString, JValue};

    fn with_activity<F, R>(f: F) -> Option<R>
    where
        F: FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> Result<R, jni::errors::Error>,
    {
        let ctx = ndk_context::android_context();
        let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
        let mut env = vm.attach_current_thread().ok()?;
        let activity = unsafe { JObject::from_raw(ctx.context().cast()) };
        match f(&mut env, &activity) {
            Ok(val) => Some(val),
            Err(err) => {
                log::error!("JNI call failed: {err}");
                let _ = env.exception_clear();
                None
            }
        }
    }

    pub fn resolve_files_dir() -> Option<PathBuf> {
        with_activity(|env, activity| {
            let file_obj = env
                .call_method(activity, "getFilesDir", "()Ljava/io/File;", &[])?
                .l()?;
            let path_obj = env
                .call_method(&file_obj, "getAbsolutePath", "()Ljava/lang/String;", &[])?
                .l()?;
            let path_jstr = JString::from(path_obj);
            let path_rust: String = env.get_string(&path_jstr)?.into();
            Ok(PathBuf::from(path_rust))
        })
    }

    pub fn read_safe_area_insets() -> Option<SafeAreaInsets> {
        with_activity(|env, activity| {
            let arr_obj = env
                .call_method(activity, "getSafeAreaInsets", "()[I", &[])?
                .l()?;
            let int_arr = JIntArray::from(arr_obj);
            let mut buf = [0i32; 4];
            env.get_int_array_region(&int_arr, 0, &mut buf)?;
            Ok(SafeAreaInsets {
                top: buf[0].max(0) as f32,
                right: buf[1].max(0) as f32,
                bottom: buf[2].max(0) as f32,
                left: buf[3].max(0) as f32,
            })
        })
    }

    pub fn call_open_external_url(url: &str) -> bool {
        match with_activity(|env, activity| {
            let j_url = env.new_string(url)?;
            let res = env
                .call_method(
                    activity,
                    "openExternalUrl",
                    "(Ljava/lang/String;)Z",
                    &[JValue::Object(&j_url)],
                )?
                .z()?;
            Ok(res)
        }) {
            Some(true) => true,
            Some(false) => {
                log::warn!("openExternalUrl returned false for {url}");
                false
            }
            None => {
                log::error!("JNI call openExternalUrl failed for {url}");
                false
            }
        }
    }

    pub fn call_open_custom_tab(url: &str) -> bool {
        match with_activity(|env, activity| {
            let j_url = env.new_string(url)?;
            let res = env
                .call_method(
                    activity,
                    "openCustomTab",
                    "(Ljava/lang/String;)Z",
                    &[JValue::Object(&j_url)],
                )?
                .z()?;
            Ok(res)
        }) {
            Some(true) => true,
            Some(false) => {
                log::warn!("openCustomTab returned false for {url}");
                false
            }
            None => {
                log::error!("JNI call openCustomTab failed for {url}");
                false
            }
        }
    }

    pub fn call_launch_export_document(suggested_name: &str, json_content: &str) -> Result<(), String> {
        with_activity(|env, activity| {
            let j_name = env.new_string(suggested_name)?;
            let j_json = env.new_string(json_content)?;
            env.call_method(
                activity,
                "launchExportDocument",
                "(Ljava/lang/String;Ljava/lang/String;)V",
                &[JValue::Object(&j_name), JValue::Object(&j_json)],
            )?;
            Ok(())
        })
        .ok_or_else(|| "Failed to invoke Android SAF export picker".to_string())
    }

    pub fn call_launch_import_document() -> Result<(), String> {
        with_activity(|env, activity| {
            env.call_method(activity, "launchImportDocument", "()V", &[])?;
            Ok(())
        })
        .ok_or_else(|| "Failed to invoke Android SAF import picker".to_string())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_cinevault_android_CineVaultActivity_nativeOnOAuthRedirect(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        redirect_uri: JString<'_>,
    ) {
        match env.get_string(&redirect_uri) {
            Ok(uri) => {
                let uri_str: String = uri.into();
                push_oauth_redirect_uri(uri_str);
            }
            Err(err) => {
                log::error!("Failed to read OAuth redirect URI via JNI: {err}");
                let _ = env.exception_clear();
            }
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_cinevault_android_CineVaultActivity_nativeOnSafImportResult(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        json_content: JString<'_>,
        error_message: JString<'_>,
    ) {
        let content = if !json_content.is_null() {
            env.get_string(&json_content).ok().map(String::from)
        } else {
            None
        };
        let err = if !error_message.is_null() {
            env.get_string(&error_message).ok().map(String::from)
        } else {
            None
        };
        push_saf_event(SafBridgeEvent::ImportCompleted {
            json_content: content,
            error: err,
        });
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_cinevault_android_CineVaultActivity_nativeOnSafExportResult(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        success: jni::sys::jboolean,
        message: JString<'_>,
    ) {
        let msg = if !message.is_null() {
            env.get_string(&message).ok().map(String::from).unwrap_or_default()
        } else {
            String::new()
        };
        push_saf_event(SafBridgeEvent::ExportCompleted {
            success: success != 0,
            message: msg,
        });
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_cinevault_android_CineVaultActivity_nativeOnLifecycleEvent(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        is_resumed: jni::sys::jboolean,
    ) {
        let signal = if is_resumed != 0 {
            LifecycleSignal::Resume
        } else {
            LifecycleSignal::Pause
        };
        emit_lifecycle_signal(signal);
    }
}
