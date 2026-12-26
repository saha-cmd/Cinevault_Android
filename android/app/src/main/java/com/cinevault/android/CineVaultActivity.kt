package com.cinevault.android

import android.app.Activity
import android.app.NativeActivity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.WindowInsets
import androidx.browser.customtabs.CustomTabsIntent
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import java.nio.charset.StandardCharsets

class CineVaultActivity : NativeActivity() {

    companion object {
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
    }

    private var pendingExportJson: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        handleOAuthIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        nativeOnLifecycleEvent(true)
    }

    override fun onPause() {
        nativeOnLifecycleEvent(false)
        super.onPause()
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
        val decor = window?.decorView ?: return intArrayOf(0, 0, 0, 0)
        val rootInsets = decor.rootWindowInsets ?: return intArrayOf(0, 0, 0, 0)
        val compat = WindowInsetsCompat.toWindowInsetsCompat(rootInsets, decor)
        val bars = compat.getInsets(
            WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
        )
        return intArrayOf(bars.top, bars.right, bars.bottom, bars.left)
    }

    @Suppress("unused")
    fun openExternalUrl(url: String): Boolean {
        return try {
            val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url)).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            startActivity(intent)
            true
        } catch (_: ActivityNotFoundException) {
            false
        } catch (_: Exception) {
            false
        }
    }

    @Suppress("unused")
    fun openCustomTab(url: String): Boolean {
        return try {
            val customTabsIntent = CustomTabsIntent.Builder()
                .setShowTitle(true)
                .build()
            customTabsIntent.launchUrl(this, Uri.parse(url))
            true
        } catch (_: Exception) {
            openExternalUrl(url)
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
