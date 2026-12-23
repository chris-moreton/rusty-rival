// swift-tools-version: 5.9
// Rival measure for iPhone (NET-2205 real-device step): an app playground that
// opens in Xcode (File > Open this folder), runs on an iPhone once a signing
// team is chosen, and measures with one tap. Needs apple/RustyRivalFFI.xcframework
// (apple/build-xcframework.sh).
import AppleProductTypes
import PackageDescription

let package = Package(
    name: "RivalMeasure",
    platforms: [.iOS("16.0")],
    products: [
        .iOSApplication(
            name: "RivalMeasure",
            targets: ["AppModule"],
            bundleIdentifier: "com.netsensia.rivalmeasure",
            displayVersion: "1.0",
            bundleVersion: "1",
            supportedDeviceFamilies: [.phone, .pad],
            supportedInterfaceOrientations: [.portrait]
        ),
    ],
    dependencies: [.package(path: "..")],
    targets: [
        .executableTarget(
            name: "AppModule",
            dependencies: [.product(name: "RustyRival", package: "apple")],
            path: "."
        ),
    ]
)
