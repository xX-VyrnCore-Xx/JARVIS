// swift-tools-version:5.10
// The native macOS client of JARVIS (ADR-040). It talks to the unchanged `jarvisd` over the Unix socket.
import PackageDescription

let package = Package(
    name: "JarvisMac",
    platforms: [.macOS(.v15)],
    products: [.library(name: "JarvisKit", targets: ["JarvisKit"])],
    targets: [
        .target(name: "JarvisKit"),
        .testTarget(name: "JarvisKitTests", dependencies: ["JarvisKit"]),
    ]
)
