package com.cinevault.android

import android.app.Activity
import android.app.NativeActivity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Looper
import android.provider.Settings
import android.util.Log
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import androidx.browser.customtabs.CustomTabsIntent
import androidx.core.content.FileProvider
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import java.io.File
import java.nio.charset.StandardCharsets
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

class CineVaultActivity : NativeActivity() {

    companion object {
        private const val TAG = "CineVault"
        private const val REQ_EXPORT_JSON = 4101
        private const val REQ_IMPORT_JSON = 4102

        init {
            System.loadLibrary("cinevault_android")
        }

        @JvmStatic
        private external fun nativeOnOAuthRedirect(redirectUri: String)

        @JvmStatic
        private external fun nativeOnSafImportResult(jsonContent: String?, errorMessage: String?)

        @JvmStatic
        private external fun nativeOnSafExportResult(success: Boolean, message: String)

        @JvmStatic
        private external fun nativeOnLifecycleEvent(isResumed: Boolean)

        @JvmStatic
        private external fun nativeOnBackPressed()
    }

    private var pendingExportJson: String? = null
    private var pendingInstallApkPath: String? = null
    @Volatile private var lastLaunchError: String? = null
    @Volatile private var cachedSafeAreaInsets: IntArray = intArrayOf(0, 0, 0, 0)
    @Volatile private var backInterceptEnabled: Boolean = false
    private var backCallbackRegistered: Boolean = false
    private var backInvokedCallback: Any? = null
    private var lastLoggedTopInset: Int = -1
    private var lastLoggedBottomInset: Int = -1

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        applySystemBarsStyle()
        window?.decorView?.setOnApplyWindowInsetsListener { view, insets ->
            try {
                val compat = WindowInsetsCompat.toWindowInsetsCompat(insets, view)
                updateSafeAreaInsets(compat)
            } catch (e: Exception) {
                Log.e(TAG, "Failed to update cached safe-area insets", e)
            }
            insets
        }
        window?.decorView?.let { v -> v.post { v.requestApplyInsets() } }
        updateBackInvokedRegistration()
        handleOAuthIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        applySystemBarsStyle()
        window?.decorView?.let { v ->
            ViewCompat.getRootWindowInsets(v)?.let { updateSafeAreaInsets(it) }
            v.requestApplyInsets()
        }
        nativeOnLifecycleEvent(true)
        val pendingPath = pendingInstallApkPath
        if (pendingPath != null && packageManager.canRequestPackageInstalls()) {
            pendingInstallApkPath = null
            launchApkInstallerDirect(pendingPath)
        }
    }

    override fun onPause() {
        nativeOnLifecycleEvent(false)
        super.onPause()
    }

    override fun onDestroy() {
        unregisterBackInvokedCallbackIfNeeded()
        super.onDestroy()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            applySystemBarsStyle()
        }
    }

    private fun applySystemBarsStyle() {
        val w = window ?: return
        w.clearFlags(android.view.WindowManager.LayoutParams.FLAG_FULLSCREEN)
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM) {
            @Suppress("DEPRECATION")
            w.statusBarColor = android.graphics.Color.TRANSPARENT
            @Suppress("DEPRECATION")
            w.navigationBarColor = android.graphics.Color.TRANSPARENT
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            w.isStatusBarContrastEnforced = false
            w.isNavigationBarContrastEnforced = false
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P &&
            Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM
        ) {
            w.attributes = w.attributes.apply {
                layoutInDisplayCutoutMode =
                    android.view.WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        val controller = WindowCompat.getInsetsController(w, w.decorView)
        controller.show(WindowInsetsCompat.Type.statusBars())
        controller.isAppearanceLightStatusBars = false
        controller.isAppearanceLightNavigationBars = false
    }

    private fun updateSafeAreaInsets(compat: WindowInsetsCompat) {
        val bars = compat.getInsets(
            WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
        )
        val statusBarsIgnoringVis = compat.getInsetsIgnoringVisibility(
            WindowInsetsCompat.Type.statusBars()
        )
        val navBarsIgnoringVis = compat.getInsetsIgnoringVisibility(
            WindowInsetsCompat.Type.navigationBars()
        )
        val topInset = maxOf(bars.top, statusBarsIgnoringVis.top)
        val bottomInset = maxOf(bars.bottom, navBarsIgnoringVis.bottom)
        if (topInset != lastLoggedTopInset || bottomInset != lastLoggedBottomInset) {
            lastLoggedTopInset = topInset
            lastLoggedBottomInset = bottomInset
            Log.d(TAG, "Safe area insets: top=$topInset bottom=$bottomInset")
        }
        cachedSafeAreaInsets = intArrayOf(topInset, bars.right, bottomInset, bars.left)
    }

    private fun notifyNativeBackPressed() {
        Log.d(TAG, "Back intercepted (enabled=$backInterceptEnabled) / dispatched")
        try {
            nativeOnBackPressed()
        } catch (e: UnsatisfiedLinkError) {
            Log.e(TAG, "nativeOnBackPressed failed (UnsatisfiedLinkError)", e)
        }
    }

    private fun updateBackInvokedRegistration() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            return
        }
        if (backInterceptEnabled) {
            if (!backCallbackRegistered) {
                val cb = (backInvokedCallback as? OnBackInvokedCallback) ?: OnBackInvokedCallback {
                    notifyNativeBackPressed()
                }.also { backInvokedCallback = it }
                try {
                    onBackInvokedDispatcher.registerOnBackInvokedCallback(
                        OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                        cb
                    )
                    backCallbackRegistered = true
                } catch (e: Exception) {
                    Log.e(TAG, "Failed to register OnBackInvokedCallback", e)
                }
            }
        } else {
            unregisterBackInvokedCallbackIfNeeded()
        }
    }

    private fun unregisterBackInvokedCallbackIfNeeded() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            return
        }
        val cb = backInvokedCallback as? OnBackInvokedCallback ?: return
        if (backCallbackRegistered) {
            try {
                onBackInvokedDispatcher.unregisterOnBackInvokedCallback(cb)
            } catch (e: Exception) {
                Log.e(TAG, "Failed to unregister OnBackInvokedCallback", e)
            } finally {
                backCallbackRegistered = false
            }
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        // Fallback for API <= 32 or devices where enableOnBackInvokedCallback is disabled.
        if (backInterceptEnabled) {
            notifyNativeBackPressed()
            return
        }
        @Suppress("DEPRECATION")
        super.onBackPressed()
    }

    @Suppress("unused")
    fun setBackInterceptEnabled(enabled: Boolean) {
        runOnUiThread {
            val needsSync = backInterceptEnabled != enabled ||
                (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && backCallbackRegistered != enabled)
            if (!needsSync) {
                return@runOnUiThread
            }
            backInterceptEnabled = enabled
            updateBackInvokedRegistration()
            Log.d(TAG, "Back intercept updated (enabled=$enabled)")
        }
    }

    @Suppress("unused")
    fun moveTaskToBackFromRust() {
        runOnUiThread {
            Log.d(TAG, "Moving task to back from Rust root screen")
            moveTaskToBack(true)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleOAuthIntent(intent)
    }

    private fun handleOAuthIntent(intent: Intent?) {
        val data = intent?.data ?: return
        val uriString = data.toString()
        if (uriString.contains("/oauth2redirect")) {
            nativeOnOAuthRedirect(uriString)
        }
    }

    @Suppress("unused")
    fun getSafeAreaInsets(): IntArray {
        val current = cachedSafeAreaInsets
        if (current[0] == 0 && current[1] == 0 && current[2] == 0 && current[3] == 0) {
            try {
                window?.decorView?.let { v ->
                    ViewCompat.getRootWindowInsets(v)?.let { updateSafeAreaInsets(it) }
                }
            } catch (e: Exception) {
                Log.e(TAG, "Fallback root window insets read failed", e)
            }
        }
        return cachedSafeAreaInsets
    }

    @Suppress("unused")
    fun getLastLaunchError(): String {
        return lastLaunchError ?: ""
    }

    @Suppress("unused")
    fun getDefaultOAuthClientId(): String {
        return BuildConfig.OAUTH_CLIENT_ID
    }

    private fun runOnUiThreadBlocking(block: () -> Boolean): Boolean {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            return block()
        }
        val result = AtomicBoolean(false)
        val latch = CountDownLatch(1)
        runOnUiThread {
            try {
                result.set(block())
            } catch (e: Exception) {
                val msg = "${e.javaClass.simpleName}: ${e.message ?: "UI thread action failed"}"
                lastLaunchError = msg
                Log.e(TAG, "UI thread action failed", e)
            } finally {
                latch.countDown()
            }
        }
        return try {
            if (!latch.await(2, TimeUnit.SECONDS)) {
                val msg = "Timed out waiting for Android UI thread to launch browser"
                lastLaunchError = msg
                Log.e(TAG, msg)
                false
            } else {
                result.get()
            }
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            val msg = "Interrupted waiting for UI thread: ${e.message}"
            lastLaunchError = msg
            Log.e(TAG, msg, e)
            false
        }
    }

    private fun logBrowserCandidates(viewIntent: Intent) {
        try {
            val viewMatches = packageManager.queryIntentActivities(viewIntent, 0)
            val ctIntent = Intent("android.support.customtabs.action.CustomTabsService")
            val ctMatches = packageManager.queryIntentServices(ctIntent, 0)
            val viewPkgs = viewMatches.joinToString(", ") { it.activityInfo.packageName }
            val ctPkgs = ctMatches.joinToString(", ") { it.serviceInfo.packageName }
            Log.e(
                TAG,
                "Browser candidates — ACTION_VIEW (${viewMatches.size}): [$viewPkgs]; CustomTabsService (${ctMatches.size}): [$ctPkgs]"
            )
        } catch (e: Exception) {
            Log.e(TAG, "Failed querying PackageManager for browser candidates", e)
        }
    }

    private fun openExternalUrlDirect(url: String): Boolean {
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url)).apply {
            addCategory(Intent.CATEGORY_BROWSABLE)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        return try {
            startActivity(intent)
            true
        } catch (e: ActivityNotFoundException) {
            val msg = "No browser app found to open URL (${e.javaClass.simpleName}: ${e.message})"
            lastLaunchError = msg
            Log.e(TAG, "$msg — url=$url", e)
            logBrowserCandidates(intent)
            false
        } catch (e: Exception) {
            val msg = "${e.javaClass.simpleName}: ${e.message ?: "Failed to open external URL"}"
            lastLaunchError = msg
            Log.e(TAG, "Failed to open external URL: $url", e)
            logBrowserCandidates(intent)
            false
        }
    }

    @Suppress("unused")
    fun openExternalUrl(url: String): Boolean {
        lastLaunchError = null
        return runOnUiThreadBlocking { openExternalUrlDirect(url) }
    }

    @Suppress("unused")
    fun copyToClipboard(text: String): Boolean {
        lastLaunchError = null
        if (text.isBlank()) {
            lastLaunchError = "Nothing to copy"
            return false
        }
        return runOnUiThreadBlocking {
            try {
                val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                if (clipboard == null) {
                    lastLaunchError = "Clipboard service unavailable"
                    Log.e(TAG, "ClipboardManager unavailable")
                    return@runOnUiThreadBlocking false
                }
                val clip = ClipData.newPlainText("CineVault Title", text)
                clipboard.setPrimaryClip(clip)
                true
            } catch (e: Exception) {
                lastLaunchError = "${e.javaClass.simpleName}: ${e.message ?: "clipboard error"}"
                Log.e(TAG, "Failed to copy text to clipboard", e)
                false
            }
        }
    }

    private fun launchApkInstallerDirect(apkPath: String): String {
        return try {
            val apkFile = File(apkPath)
            if (!apkFile.exists() || !apkFile.isFile || !apkFile.canRead()) {
                val msg = "APK file is missing or unreadable: $apkPath"
                Log.e(TAG, msg)
                return msg
            }
            if (!packageManager.canRequestPackageInstalls()) {
                pendingInstallApkPath = apkPath
                val settingsIntent = Intent(
                    Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    Uri.parse("package:$packageName")
                ).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                startActivity(settingsIntent)
                return "PERMISSION_REQUIRED: Allow 'Install unknown apps' for CineVault, then tap Install again."
            }
            val contentUri = FileProvider.getUriForFile(
                this,
                "$packageName.fileprovider",
                apkFile
            )
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(contentUri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            startActivity(intent)
            ""
        } catch (e: Exception) {
            val msg = "${e.javaClass.simpleName}: ${e.message ?: "Failed to launch APK installer"}"
            Log.e(TAG, "installApk failed for $apkPath", e)
            msg
        }
    }

    @Suppress("unused")
    fun installApk(apkPath: String): String {
        var resultMessage = ""
        val ok = runOnUiThreadBlocking {
            resultMessage = launchApkInstallerDirect(apkPath)
            true
        }
        return if (ok) {
            resultMessage
        } else {
            lastLaunchError ?: "Timed out waiting for Android UI thread to launch APK installer"
        }
    }

    @Suppress("unused")
    fun openCustomTab(url: String): Boolean {
        lastLaunchError = null
        return runOnUiThreadBlocking {
            try {
                val customTabsIntent = CustomTabsIntent.Builder()
                    .setShowTitle(true)
                    .build()
                customTabsIntent.launchUrl(this, Uri.parse(url))
                true
            } catch (e: Exception) {
                val ctErr = "CustomTabs ${e.javaClass.simpleName}: ${e.message}"
                Log.e(TAG, "CustomTabs launch failed for $url; falling back to ACTION_VIEW", e)
                val ok = openExternalUrlDirect(url)
                if (!ok && lastLaunchError == null) {
                    lastLaunchError = ctErr
                } else if (!ok) {
                    lastLaunchError = "$ctErr | Fallback: $lastLaunchError"
                }
                ok
            }
        }
    }

    @Suppress("unused")
    fun launchExportDocument(suggestedName: String, jsonContent: String) {
        pendingExportJson = jsonContent
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "application/json"
            putExtra(Intent.EXTRA_TITLE, suggestedName)
        }
        try {
            @Suppress("DEPRECATION")
            startActivityForResult(intent, REQ_EXPORT_JSON)
        } catch (e: Exception) {
            pendingExportJson = null
            nativeOnSafExportResult(false, "Unable to open file picker: ${e.message}")
        }
    }

    @Suppress("unused")
    fun launchImportDocument() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
            putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/json", "text/plain"))
        }
        try {
            @Suppress("DEPRECATION")
            startActivityForResult(intent, REQ_IMPORT_JSON)
        } catch (e: Exception) {
            nativeOnSafImportResult(null, "Unable to open file picker: ${e.message}")
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)

        when (requestCode) {
            REQ_EXPORT_JSON -> {
                val payload = pendingExportJson
                pendingExportJson = null
                if (resultCode != Activity.RESULT_OK || data?.data == null) {
                    nativeOnSafExportResult(false, "Export cancelled")
                    return
                }
                val uri = data.data!!
                try {
                    contentResolver.openOutputStream(uri, "wt")?.use { out ->
                        out.write((payload ?: "{}").toByteArray(StandardCharsets.UTF_8))
                        out.flush()
                    } ?: run {
                        nativeOnSafExportResult(false, "Could not open destination stream")
                        return
                    }
                    nativeOnSafExportResult(true, "Backup exported successfully")
                } catch (e: Exception) {
                    nativeOnSafExportResult(false, "Export failed: ${e.message}")
                }
            }

            REQ_IMPORT_JSON -> {
                if (resultCode != Activity.RESULT_OK || data?.data == null) {
                    nativeOnSafImportResult(null, "Import cancelled")
                    return
                }
                val uri = data.data!!
                try {
                    val content = contentResolver.openInputStream(uri)?.use { input ->
                        input.readBytes().toString(StandardCharsets.UTF_8)
                    }
                    if (content == null) {
                        nativeOnSafImportResult(null, "Could not read selected file")
                    } else {
                        nativeOnSafImportResult(content, null)
                    }
                } catch (e: Exception) {
                    nativeOnSafImportResult(null, "Import failed: ${e.message}")
                }
            }
        }
    }
}
