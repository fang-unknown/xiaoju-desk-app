plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "com.xiaoju.desk"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.xiaoju.desk"
        minSdk = 26
        targetSdk = 35
        versionCode = 4
        versionName = "0.1.3"

        buildConfigField("boolean", "OFFICIAL_BUILD", (System.getenv("XIAOJU_OFFICIAL_BUILD") == "1").toString())
        val updateEndpoint = (project.findProperty("XIAOJU_UPDATE_ENDPOINT") as String?)
            ?: System.getenv("XIAOJU_UPDATE_ENDPOINT")
            ?: ""
        buildConfigField("String", "UPDATE_ENDPOINT", "\"${updateEndpoint.replace("\"", "\\\"")}\"")
    }

    splits {
        abi {
            isEnable = true
            reset()
            include("arm64-v8a", "x86_64")
            isUniversalApk = true
        }
    }

    buildFeatures {
        buildConfig = true
    }

    signingConfigs {
        create("release") {
            val ksPath = System.getenv("ANDROID_KEYSTORE_PATH")
            if (!ksPath.isNullOrBlank() && file(ksPath).exists()) {
                storeFile = file(ksPath)
                storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD") ?: ""
                keyAlias = System.getenv("ANDROID_KEY_ALIAS") ?: ""
                keyPassword = System.getenv("ANDROID_KEY_PASSWORD") ?: ""
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            if (!System.getenv("ANDROID_KEYSTORE_PATH").isNullOrBlank()) {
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

    packaging {
        jniLibs {
            useLegacyPackaging = true
            excludes += setOf("**/libsherpa-onnx-cxx-api.so", "**/armeabi-v7a/*.so", "**/x86/*.so")
        }
    }
}

// Legacy Android clients may install either APK. Both must run on ARM64.
androidComponents.onVariants { variant ->
    variant.outputs.filter { output ->
        output.filters.any { it.identifier == "x86_64" }
    }.forEach { it.enabled.set(false) }
}

val syncOledAssets by tasks.registering(Sync::class) {
    from(rootProject.file("../oled-display"))
    from(rootProject.file("../../THIRD_PARTY_NOTICES.md"))
    from(rootProject.file("../../scripts/release-key.pem"))
    into(layout.projectDirectory.dir("src/main/assets/oled-display"))
}

tasks.named("preBuild").configure {
    dependsOn(syncOledAssets)
}

dependencies {
    implementation("androidx.appcompat:appcompat:1.8.0")
    implementation("androidx.webkit:webkit:1.18.0")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("com.google.zxing:core:3.5.3")
    implementation(files("libs/sherpa-onnx-2.0.4.aar"))
}
