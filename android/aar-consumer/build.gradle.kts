// An app that uses the Rusty Rival AAR the way the guide says: the .aar file in
// libs/, added once with implementation(files(...)), minified by R8, compiled
// against SDK 34 (the AAR's metadata must not demand a newer compileSdk). Its
// code is minified-app's engine smoke test, so minified-app/run-check.sh can
// install and check it on an emulator.
plugins {
    id("com.android.application") version "9.5.3"
}

android {
    namespace = "com.netsensia.rivalchess.r8check"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.netsensia.rivalchess.r8check"
        minSdk = 21
        targetSdk = 34
        versionCode = 1
        versionName = "1"
    }

    sourceSets {
        getByName("main") {
            java.directories.add("../minified-app/src/main/java")
            manifest.srcFile("../minified-app/src/main/AndroidManifest.xml")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            // Nothing for the AAR: the app relies on the AAR's own consumer rules.
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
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
    implementation(files("libs/rival-mobile-android.aar"))
}
