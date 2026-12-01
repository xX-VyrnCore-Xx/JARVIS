// swift-tools-version:6.0
import PackageDescription

// M0 toolchain smoke only; real macOS adapters arrive in later milestones.
let package = Package(
    name: "JarvisNative",
    platforms: [.macOS(.v14)],
    products: [.library(name: "JarvisNative", targets: ["JarvisNative"])],
    targets: [
        .target(name: "JarvisNative"),
        .testTarget(name: "JarvisNativeTests", dependencies: ["JarvisNative"]),
    ]
)
