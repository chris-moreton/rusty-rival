// Rival measure (NET-2204): install on a phone, tap Measure, then Share the
// results. Release build (R8 on, as an app ships), signed with the debug key so
// it installs with adb.
plugins {
    id("com.android.application")
}

android {
    namespace = "com.netsensia.rivalchess.measure"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.netsensia.rivalchess.measure"
        minSdk = 21
        targetSdk = 36
        versionCode = 1
        versionName = "1"
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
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
