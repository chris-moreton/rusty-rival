// A separate Gradle build, as an app is: it takes the AAR file itself, with
// implementation(files(...)), as docs/mobile/switching-from-java-engine.md tells
// the app developer to. Build it with ../gradlew -p aar-consumer assembleRelease
// after copying an AAR to libs/rival-mobile-android.aar.
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "aar-consumer"
