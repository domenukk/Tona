import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val requestedCompileSdk = (System.getenv("TONARACK_ANDROID_COMPILE_SDK") ?: "35").toInt()
val requestedMinSdk = (System.getenv("TONARACK_ANDROID_MIN_SDK") ?: "29").toInt()

android {
    namespace = "dev.tona.tonarack"
    compileSdk = requestedCompileSdk

    defaultConfig {
        applicationId = "dev.tona.tonarack"
        minSdk = requestedMinSdk
        targetSdk = requestedCompileSdk
        versionCode = 1
        versionName = "0.1.0"
        ndk {
            abiFilters += listOf("arm64-v8a")
        }
    }

    sourceSets {
        getByName("main") {
            java.srcDirs("src/main/kotlin")
            jniLibs.srcDirs("src/main/jniLibs")
            assets.srcDirs("../../assets")
        }
    }

    androidResources {
        noCompress += listOf("ttf", "otf", "wav", "ogg", "mp3", "flac", "json")
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}
