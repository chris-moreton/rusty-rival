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
rootProject.name = "rusty-rival-android"
include(":rival")
// An app that uses the AAR with R8 shrinking and obfuscation on, to prove the
// AAR's consumer rules keep what the native library calls (NET-2204).
include(":minified-app")
// The same minimal app with and without the AAR, to measure what the engine
// adds to a release APK for each ABI (NET-2204).
include(":size-check")
// The real-device measurement app (NET-2204): one tap measures engine construction,
// first search, nodes per second, memory and level move times.
include(":measure-app")
