//! Android JNI + `ndk-context` bridge with clean host/desktop fallbacks.

use std::path::PathBuf;
use std::sync::atomic::{AtomicI8, AtomicUsize, Ordering};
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
static PENDING_BACK_PRESSES: AtomicUsize = AtomicUsize::new(0);
static BACK_EGUI_CTX: OnceLock<Mutex<Option<egui::Context>>> = OnceLock::new();
// -1 = unset, 0 = false, 1 = true (avoids redundant per-frame JNI calls).
static LAST_BACK_INTERCEPT_ENABLED: AtomicI8 = AtomicI8::new(-1);

fn back_egui_ctx_store() -> &'static Mutex<Option<egui::Context>> {
    BACK_EGUI_CTX.get_or_init(|| Mutex::new(None))
}

/// Register the `egui::Context` woken immediately when Android delivers a Back press.
pub fn register_back_repaint_ctx(ctx: &egui::Context) {
    if let Ok(mut guard) = back_egui_ctx_store().lock() {
        *guard = Some(ctx.clone());
    }
}

/// Force the next `set_back_intercept_enabled` call to sync over JNI (e.g. on Activity resume).
pub fn reset_back_intercept_cache() {
    LAST_BACK_INTERCEPT_ENABLED.store(-1, Ordering::Release);
}

/// Queue a pending Android system Back press and wake the UI immediately.
pub fn push_pending_back_press() {
    PENDING_BACK_PRESSES.fetch_add(1, Ordering::AcqRel);
    if let Ok(guard) = back_egui_ctx_store().lock()
        && let Some(ctx) = guard.as_ref()
    {
        ctx.request_repaint();
    }
}

/// Atomically consume one queued Android system Back press, if available.
pub fn take_pending_back_press() -> bool {
    PENDING_BACK_PRESSES
        .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
            if cur > 0 { Some(cur - 1) } else { None }
        })
        .is_ok()
}

/// Toggle Android system Back interception only when the state actually changes.
pub fn set_back_intercept_enabled(enabled: bool) {
    let target: i8 = if enabled { 1 } else { 0 };
    if LAST_BACK_INTERCEPT_ENABLED.load(Ordering::Acquire) == target {
        return;
    }

    #[cfg(target_os = "android")]
    {
        if android_jni::call_set_back_intercept_enabled(enabled).is_ok() {
            LAST_BACK_INTERCEPT_ENABLED.store(target, Ordering::Release);
        }
    }

    #[cfg(not(target_os = "android"))]
    {
        LAST_BACK_INTERCEPT_ENABLED.store(target, Ordering::Release);
    }
}

/// Safety fallback asking Android to move the task to the back from the root screen.
pub fn move_task_to_back() {
    #[cfg(target_os = "android")]
    {
        android_jni::call_move_task_to_back();
    }
}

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

/// Read the build-variant default Google OAuth Android Client ID from `BuildConfig`.
pub fn default_oauth_client_id() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        android_jni::read_default_oauth_client_id()
    }

    #[cfg(not(target_os = "android"))]
    {
        None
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

/// Copy plain text to the system clipboard (Android `ClipboardManager` via JNI).
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        android_jni::call_copy_to_clipboard(text)
    }

    #[cfg(not(target_os = "android"))]
    {
        log::info!("[desktop fallback] copy_to_clipboard ({} chars)", text.len());
        Ok(())
    }
}

/// Launch a Chrome Custom Tab for Google OAuth 2.0 PKCE authentication.
pub fn open_custom_tab(url: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        android_jni::call_open_custom_tab(url)
    }

    #[cfg(not(target_os = "android"))]
    {
        log::info!("[desktop fallback] open_custom_tab: {url}");
        Ok(())
    }
}

/// Result of launching the Android package installer for a downloaded APK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallLaunchStatus {
    Launched,
    PermissionRequired(String),
}

/// Trigger the Android system APK installer via `FileProvider` `content://` URI.
pub fn install_apk(apk_path: &std::path::Path) -> Result<InstallLaunchStatus, String> {
    #[cfg(target_os = "android")]
    {
        android_jni::call_install_apk(apk_path)
    }

    #[cfg(not(target_os = "android"))]
    {
        log::info!(
            "[desktop fallback] install_apk: {}",
            apk_path.display()
        );
        Err("APK installation is only supported on Android devices.".to_string())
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

/// Store the real `JavaVM*` and `Activity` global reference from `android_activity::AndroidApp`.
/// This is critical because `ndk_context::android_context().context()` can be the `Application`
/// object rather than `CineVaultActivity`.
#[cfg(target_os = "android")]
pub fn init_android_activity(vm_ptr: *mut std::ffi::c_void, activity_ptr: *mut std::ffi::c_void) {
    reset_back_intercept_cache();
    android_jni::store_activity_ref(vm_ptr, activity_ptr);
}

#[cfg(target_os = "android")]
mod android_jni {
    use super::*;
    use jni::JNIEnv;
    use jni::objects::{GlobalRef, JClass, JIntArray, JObject, JString, JValue};
    use std::sync::atomic::{AtomicPtr, Ordering};

    static ANDROID_VM_PTR: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
    static ANDROID_ACTIVITY_REF: OnceLock<Mutex<Option<GlobalRef>>> = OnceLock::new();

    fn activity_ref_store() -> &'static Mutex<Option<GlobalRef>> {
        ANDROID_ACTIVITY_REF.get_or_init(|| Mutex::new(None))
    }

    pub fn store_activity_ref(vm_ptr: *mut std::ffi::c_void, activity_ptr: *mut std::ffi::c_void) {
        if vm_ptr.is_null() || activity_ptr.is_null() {
            log::error!(
                "init_android_activity received null pointer (vm_null={}, activity_null={})",
                vm_ptr.is_null(),
                activity_ptr.is_null()
            );
            return;
        }
        ANDROID_VM_PTR.store(vm_ptr, Ordering::SeqCst);
        let vm = match unsafe { jni::JavaVM::from_raw(vm_ptr.cast()) } {
            Ok(vm) => vm,
            Err(err) => {
                log::error!("init_android_activity: JavaVM::from_raw failed: {err}");
                return;
            }
        };
        let mut env = match vm.attach_current_thread() {
            Ok(env) => env,
            Err(err) => {
                log::error!("init_android_activity: attach_current_thread failed: {err}");
                return;
            }
        };
        let local = unsafe { JObject::from_raw(activity_ptr.cast()) };
        if local.is_null() {
            log::error!("init_android_activity: Activity JObject is null");
            return;
        }
        match env.new_global_ref(&local) {
            Ok(global) => {
                if let Ok(mut guard) = activity_ref_store().lock() {
                    *guard = Some(global);
                }
                log::info!("Stored GlobalRef to CineVaultActivity for JNI bridge");
            }
            Err(err) => {
                let detail = describe_and_clear_java_exception(&mut env)
                    .unwrap_or_else(|| err.to_string());
                log::error!("init_android_activity: new_global_ref failed: {detail}");
            }
        }
    }

    fn describe_and_clear_java_exception(env: &mut JNIEnv<'_>) -> Option<String> {
        let has_exc = env.exception_check().unwrap_or(false);
        if !has_exc {
            return None;
        }
        let exc = match env.exception_occurred() {
            Ok(e) => e,
            Err(err) => {
                let _ = env.exception_clear();
                return Some(format!("Java exception occurred (could not inspect: {err})"));
            }
        };
        let _ = env.exception_clear();
        if exc.is_null() {
            return Some("Java exception occurred (null throwable)".to_string());
        }
        let exc_obj: JObject<'_> = exc.into();
        let desc = env
            .call_method(&exc_obj, "toString", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
            .and_then(|s| {
                let jstr = JString::from(s);
                let text: String = env.get_string(&jstr)?.into();
                Ok(text)
            })
            .unwrap_or_else(|_| {
                let _ = env.exception_clear();
                "Java exception occurred (toString failed)".to_string()
            });
        Some(desc)
    }

    fn with_activity<F, R>(op: &str, f: F) -> Result<R, String>
    where
        F: FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> Result<R, jni::errors::Error>,
    {
        let stored_vm = ANDROID_VM_PTR.load(Ordering::SeqCst);
        let ctx = ndk_context::android_context();
        let vm_ptr = if !stored_vm.is_null() {
            stored_vm
        } else {
            ctx.vm()
        };
        if vm_ptr.is_null() {
            let msg = format!("JNI {op}: JavaVM pointer is null");
            log::error!("{msg}");
            return Err(msg);
        }

        let stored_activity: Option<GlobalRef> = activity_ref_store()
            .lock()
            .ok()
            .and_then(|g| g.clone());

        let vm = unsafe { jni::JavaVM::from_raw(vm_ptr.cast()) }.map_err(|err| {
            let msg = format!("JNI {op}: JavaVM::from_raw failed: {err}");
            log::error!("{msg}");
            msg
        })?;
        let mut env = vm.attach_current_thread().map_err(|err| {
            let msg = format!("JNI {op}: attach_current_thread failed: {err}");
            log::error!("{msg}");
            msg
        })?;
        if let Some(pending) = describe_and_clear_java_exception(&mut env) {
            log::warn!("JNI {op}: cleared stale pending Java exception: {pending}");
        }

        let fallback_obj;
        let activity_ref: &JObject<'_> = if let Some(ref global) = stored_activity {
            global.as_obj()
        } else {
            let activity_ptr = ctx.context();
            if activity_ptr.is_null() {
                let msg = format!("JNI {op}: Activity context pointer is null");
                log::error!("{msg}");
                return Err(msg);
            }
            fallback_obj = unsafe { JObject::from_raw(activity_ptr.cast()) };
            &fallback_obj
        };
        if activity_ref.is_null() {
            let msg = format!("JNI {op}: Activity JObject is null");
            log::error!("{msg}");
            return Err(msg);
        }

        match f(&mut env, activity_ref) {
            Ok(val) => {
                if let Some(exc) = describe_and_clear_java_exception(&mut env) {
                    let msg = format!("JNI {op}: unexpected Java exception: {exc}");
                    log::error!("{msg}");
                    Err(msg)
                } else {
                    Ok(val)
                }
            }
            Err(err) => {
                let detail = if let Some(exc) = describe_and_clear_java_exception(&mut env) {
                    format!("JNI {op}: {exc}")
                } else {
                    format!("JNI {op}: {err}")
                };
                log::error!("{detail}");
                Err(detail)
            }
        }
    }

    pub fn resolve_files_dir() -> Option<PathBuf> {
        with_activity("getFilesDir", |env, activity| {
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
        .ok()
    }

    pub fn read_default_oauth_client_id() -> Option<String> {
        with_activity("getDefaultOAuthClientId", |env, activity| {
            let obj = env
                .call_method(
                    activity,
                    "getDefaultOAuthClientId",
                    "()Ljava/lang/String;",
                    &[],
                )?
                .l()?;
            if obj.is_null() {
                return Ok(String::new());
            }
            let jstr = JString::from(obj);
            let id: String = env.get_string(&jstr)?.into();
            Ok(id)
        })
        .ok()
        .filter(|s| !s.trim().is_empty())
    }

    pub fn read_safe_area_insets() -> Option<SafeAreaInsets> {
        with_activity("getSafeAreaInsets", |env, activity| {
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
        .ok()
    }

    pub fn call_open_external_url(url: &str) -> bool {
        match with_activity("openExternalUrl", |env, activity| {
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
            Ok(true) => true,
            Ok(false) => {
                let extra = read_last_launch_error().unwrap_or_default();
                log::warn!("openExternalUrl returned false for {url}: {extra}");
                false
            }
            Err(err) => {
                log::error!("openExternalUrl failed for {url}: {err}");
                false
            }
        }
    }

    fn read_last_launch_error() -> Option<String> {
        with_activity("getLastLaunchError", |env, activity| {
            let obj = env
                .call_method(activity, "getLastLaunchError", "()Ljava/lang/String;", &[])?
                .l()?;
            if obj.is_null() {
                return Ok(String::new());
            }
            let jstr = JString::from(obj);
            let msg: String = env.get_string(&jstr)?.into();
            Ok(msg)
        })
        .ok()
        .filter(|s| !s.trim().is_empty())
    }

    pub fn call_open_custom_tab(url: &str) -> Result<(), String> {
        let launched = with_activity("openCustomTab", |env, activity| {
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
        })?;
        if launched {
            Ok(())
        } else {
            let reason = read_last_launch_error()
                .unwrap_or_else(|| "openCustomTab returned false (no browser or Custom Tab handler found)".to_string());
            log::error!("openCustomTab failed: {reason}");
            Err(reason)
        }
    }

    pub fn call_copy_to_clipboard(text: &str) -> Result<(), String> {
        let ok = with_activity("copyToClipboard", |env, activity| {
            let j_text = env.new_string(text)?;
            let res = env
                .call_method(
                    activity,
                    "copyToClipboard",
                    "(Ljava/lang/String;)Z",
                    &[JValue::Object(&j_text)],
                )?
                .z()?;
            Ok(res)
        })?;
        if ok {
            Ok(())
        } else {
            let reason = read_last_launch_error()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Failed to write to clipboard".to_string());
            log::warn!("copyToClipboard returned false: {reason}");
            Err(reason)
        }
    }

    pub fn call_install_apk(apk_path: &std::path::Path) -> Result<InstallLaunchStatus, String> {
        let path_str = apk_path.to_string_lossy().into_owned();
        let res_msg = with_activity("installApk", |env, activity| {
            let j_path = env.new_string(&path_str)?;
            let obj = env
                .call_method(
                    activity,
                    "installApk",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&j_path)],
                )?
                .l()?;
            if obj.is_null() {
                return Ok(String::new());
            }
            let jstr = JString::from(obj);
            let msg: String = env.get_string(&jstr)?.into();
            Ok(msg)
        })?;
        if res_msg.is_empty() {
            Ok(InstallLaunchStatus::Launched)
        } else if let Some(rest) = res_msg.strip_prefix("PERMISSION_REQUIRED:") {
            Ok(InstallLaunchStatus::PermissionRequired(
                rest.trim().to_string(),
            ))
        } else {
            Err(res_msg)
        }
    }

    pub fn call_launch_export_document(suggested_name: &str, json_content: &str) -> Result<(), String> {
        with_activity("launchExportDocument", |env, activity| {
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
    }

    pub fn call_launch_import_document() -> Result<(), String> {
        with_activity("launchImportDocument", |env, activity| {
            env.call_method(activity, "launchImportDocument", "()V", &[])?;
            Ok(())
        })
    }

    pub fn call_set_back_intercept_enabled(enabled: bool) -> Result<(), String> {
        with_activity("setBackInterceptEnabled", |env, activity| {
            env.call_method(
                activity,
                "setBackInterceptEnabled",
                "(Z)V",
                &[JValue::Bool(u8::from(enabled))],
            )?;
            Ok(())
        })
    }

    pub fn call_move_task_to_back() {
        let _ = with_activity("moveTaskToBackFromRust", |env, activity| {
            env.call_method(activity, "moveTaskToBackFromRust", "()V", &[])?;
            Ok(())
        });
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_cinevault_android_CineVaultActivity_nativeOnBackPressed(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
    ) {
        push_pending_back_press();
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
