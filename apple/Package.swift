// swift-tools-version:6.0
// Rusty Rival for iOS and macOS (NET-2205). The binary target is the
// XCFramework built from the `ffi` crate by apple/build-xcframework.sh; a
// release replaces the path with the release asset's URL and checksum.
import PackageDescription

let package = Package(
    name: "RustyRival",
    platforms: [.iOS(.v13), .macOS(.v11)],
    products: [
        .library(name: "RustyRival", targets: ["RustyRival"]),
    ],
    targets: [
        .binaryTarget(name: "RustyRivalFFI", path: "RustyRivalFFI.xcframework"),
        .target(name: "RustyRival", dependencies: ["RustyRivalFFI"], swiftSettings: [.swiftLanguageMode(.v5)]),
        .testTarget(name: "RustyRivalTests", dependencies: ["RustyRival"], swiftSettings: [.swiftLanguageMode(.v5)]),
        // Swift 6 language mode, as an app on Swift 6 is built: the API called
        // from @MainActor code.
        .testTarget(name: "RustyRivalSwift6Tests", dependencies: ["RustyRival"], swiftSettings: [.swiftLanguageMode(.v6)]),
    ]
)
