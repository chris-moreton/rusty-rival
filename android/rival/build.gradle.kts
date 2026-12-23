// The Rusty Rival AAR (NET-2204): the Java API in src/main/java over the JNI
// library built from the `ffi` crate for each Android ABI by cargo-ndk.
plugins {
    id("com.android.library")
}

android {
    namespace = "com.netsensia.rivalchess"
    compileSdk = 36
    ndkVersion = "28.2.13676358"

    defaultConfig {
        // Lowest API level NDK r28 builds for.
        minSdk = 21
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        consumerProguardFiles("consumer-rules.pro")
        // The classes use only java.* APIs, so an app may compile against any
        // SDK from 21 up; without this the AAR would demand compileSdk 36.
        aarMetadata {
            minCompileSdk = 21
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
}

dependencies {
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("androidx.test:runner:1.6.2")
}

// The native libraries: arm64-v8a and armeabi-v7a for phones, x86_64 for
// emulators. Built into src/main/jniLibs (git-ignored) before every build;
// -PskipCargo uses what is already there (CI builds them in a separate step).
val abis = (findProperty("rivalAbis") as String? ?: "arm64-v8a,armeabi-v7a,x86_64").split(",")
val cargoNdk by tasks.registering(Exec::class) {
    workingDir = rootDir.parentFile
    val args = mutableListOf("cargo", "ndk")
    abis.forEach { args += listOf("-t", it) }
    args += listOf("-P", "21", "-o", "$projectDir/src/main/jniLibs", "build", "--release", "-p", "rusty-rival-ffi", "--features", "jni")
    commandLine(args)
}
if (!project.hasProperty("skipCargo")) {
    tasks.named("preBuild") { dependsOn(cargoNdk) }
}
