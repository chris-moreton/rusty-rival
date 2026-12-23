// What the engine adds to an app (NET-2204): one minimal app in two flavors,
// withEngine (depends on the AAR and calls it) and withoutEngine (no engine),
// built as release APKs with R8 and resource shrinking, split per ABI as Google
// Play delivers them. report.sh compares the two.
plugins {
    id("com.android.application")
}

android {
    namespace = "com.netsensia.rivalchess.sizecheck"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.netsensia.rivalchess.sizecheck"
        minSdk = 21
        targetSdk = 36
        versionCode = 1
        versionName = "1"
    }

    flavorDimensions += "engine"
    productFlavors {
        create("withEngine") { dimension = "engine" }
        create("withoutEngine") { dimension = "engine" }
    }

    splits {
        abi {
            isEnable = true
            reset()
            include("arm64-v8a", "armeabi-v7a", "x86_64")
            isUniversalApk = false
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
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
    "withEngineImplementation"(project(":rival"))
}
