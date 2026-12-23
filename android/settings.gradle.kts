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
// The real-device measurement app (NET-2204): one tap measures cold start,
// first search, nodes per second, memory and level move times.
include(":measure-app")
