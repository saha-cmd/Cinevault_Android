# Keep CineVaultActivity and all JNI callbacks/entry points if R8/ProGuard minification is enabled in the future.
-keep class com.cinevault.android.CineVaultActivity { *; }
-keepclassmembers class com.cinevault.android.CineVaultActivity {
    native <methods>;
    public <methods>;
}

# Explicit reference rules for Rust JNI callbacks (safe when isMinifyEnabled = true):
# -keepclassmembers class com.cinevault.android.CineVaultActivity {
#     private static native void nativeOnOAuthRedirect(java.lang.String);
#     private static native void nativeOnSafImportResult(java.lang.String, java.lang.String);
#     private static native void nativeOnSafExportResult(boolean, java.lang.String);
#     private static native void nativeOnLifecycleEvent(boolean);
#     private static native void nativeOnBackPressed();
#     public int[] getSafeAreaInsets();
#     public void setBackInterceptEnabled(boolean);
#     public void moveTaskToBackFromRust();
#     public boolean openExternalUrl(java.lang.String);
#     public boolean openCustomTab(java.lang.String);
#     public void launchExportDocument(java.lang.String, java.lang.String);
#     public void launchImportDocument();
# }
