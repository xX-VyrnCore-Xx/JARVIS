// swift-tools-version:6.0
import PackageDescription

// M0/M2 native toolchain: a smoke library, plus the supervised Swift worker process (M2 slice S3).
let package = Package(
    name: "JarvisNative",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "JarvisNative", targets: ["JarvisNative"]),
        .executable(name: "jarvis-swift-worker", targets: ["JarvisSwiftWorker"]),
        .executable(name: "jarvis-thermal", targets: ["JarvisThermal"]),
        .executable(name: "jarvis-screen", targets: ["JarvisScreen"]),
    ],
    targets: [
        .target(name: "JarvisNative"),
        .executableTarget(
            name: "JarvisSwiftWorker",
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
        .executableTarget(
            name: "JarvisThermal",
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
        .executableTarget(
            name: "JarvisScreen",
            dependencies: ["JarvisNative"],
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
        .testTarget(name: "JarvisNativeTests", dependencies: ["JarvisNative"]),
    ]
)
