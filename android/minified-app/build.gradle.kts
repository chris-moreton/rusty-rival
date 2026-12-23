// A consumer app with R8 on (NET-2204): its release build is minified and its
// resources shrunk, as an app's would be. Launched, it runs the engine through
// the whole API and logs RIVAL_R8_CHECK ok / FAILED; run-check.sh installs it on
// an emulator or device and reads the log. It passes only if the AAR's consumer
// rules keep everything the native library reaches through JNI.
plugins {
    id("com.android.application")
}

android {
    namespace = "com.netsensia.rivalchess.r8check"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.netsensia.rivalchess.r8check"
        minSdk = 21
        targetSdk = 36
        versionCode = 1
        versionName = "1"
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // A test app: signed with the debug key so it installs on an emulator.
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
}

dependencies {
    implementation(project(":rival"))
}
