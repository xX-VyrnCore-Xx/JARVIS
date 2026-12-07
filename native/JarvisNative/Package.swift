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
        .executable(name: "jarvis-wake", targets: ["JarvisWake"]),
        .executable(name: "jarvis-mic", targets: ["JarvisMic"]),
        .executable(name: "jarvis-uninstaller", targets: ["JarvisUninstaller"]),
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
        .executableTarget(
            name: "JarvisWake",
            exclude: ["Info.plist"],
            swiftSettings: [.swiftLanguageMode(.v5)],
            // The usage descriptions macOS shows when it asks for the microphone and speech recognition.
            linkerSettings: [.unsafeFlags(["-Xlinker", "-sectcreate", "-Xlinker", "__TEXT", "-Xlinker", "__info_plist", "-Xlinker", "Sources/JarvisWake/Info.plist"])]
        ),
        .executableTarget(
            name: "JarvisMic",
            exclude: ["Info.plist"],
            swiftSettings: [.swiftLanguageMode(.v5)],
            linkerSettings: [.unsafeFlags(["-Xlinker", "-sectcreate", "-Xlinker", "__TEXT", "-Xlinker", "__info_plist", "-Xlinker", "Sources/JarvisMic/Info.plist"])]
        ),
        .executableTarget(
            name: "JarvisUninstaller",
            dependencies: ["JarvisNative"],
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
        .testTarget(name: "JarvisNativeTests", dependencies: ["JarvisNative"]),
    ]
)
