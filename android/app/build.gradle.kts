import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val keystoreProps = Properties()
val keystorePropsFile = rootProject.file("keystore.properties")
if (keystorePropsFile.isFile) {
    keystorePropsFile.inputStream().use { keystoreProps.load(it) }
}

val releaseStoreFile = keystoreProps.getProperty("storeFile")
    ?.takeIf { it.isNotBlank() }
    ?: System.getenv("KEYSTORE_FILE")?.takeIf { it.isNotBlank() }
val releaseStorePassword = keystoreProps.getProperty("storePassword")
    ?.takeIf { it.isNotBlank() }
    ?: System.getenv("KEYSTORE_PASSWORD")?.takeIf { it.isNotBlank() }
val releaseKeyAlias = keystoreProps.getProperty("keyAlias")
    ?.takeIf { it.isNotBlank() }
    ?: System.getenv("KEY_ALIAS")?.takeIf { it.isNotBlank() }
val releaseKeyPassword = keystoreProps.getProperty("keyPassword")
    ?.takeIf { it.isNotBlank() }
    ?: System.getenv("KEY_PASSWORD")?.takeIf { it.isNotBlank() }

val hasReleaseSigning = !releaseStoreFile.isNullOrBlank() &&
    !releaseStorePassword.isNullOrBlank() &&
    !releaseKeyAlias.isNullOrBlank() &&
    !releaseKeyPassword.isNullOrBlank()

android {
    namespace = "com.cinevault.android"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.cinevault.android"
        minSdk = 26
        targetSdk = 35
        versionCode = 12
        versionName = "0.6.4"

        ndk {
            abiFilters += listOf("arm64-v8a")
        }
    }

    if (hasReleaseSigning) {
        signingConfigs {
            create("release") {
                storeFile = rootProject.file(releaseStoreFile!!)
                storePassword = releaseStorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
            }
        }
    }

    buildFeatures {
        buildConfig = true
    }

    buildTypes {
        debug {
            manifestPlaceholders["oauthRedirectScheme"] =
                "com.googleusercontent.apps.880348211637-ngkng2luo334ps4f90k93klrdn8sd1tq"
            buildConfigField(
                "String",
                "OAUTH_CLIENT_ID",
                "\"880348211637-ngkng2luo334ps4f90k93klrdn8sd1tq.apps.googleusercontent.com\""
            )
        }
        release {
            isMinifyEnabled = false
            manifestPlaceholders["oauthRedirectScheme"] =
                "com.googleusercontent.apps.880348211637-03v2einnee42ekgkeklodo95asdt1lnt"
            buildConfigField(
                "String",
                "OAUTH_CLIENT_ID",
                "\"880348211637-03v2einnee42ekgkeklodo95asdt1lnt.apps.googleusercontent.com\""
            )
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDirs("src/main/jniLibs")
        }
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.browser:browser:1.8.0")
}
