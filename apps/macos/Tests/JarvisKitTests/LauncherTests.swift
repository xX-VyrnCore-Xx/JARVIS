import XCTest
@testable import JarvisKit

final class LauncherTests: XCTestCase {
    private let support = URL(fileURLWithPath: "/Users/o/Library/Application Support/JARVIS")

    func testTheSupportFolderIsTheOneTheWindowsShellUsesOnAMac() {
        XCTAssertEqual(CoreLauncher.supportDir(home: URL(fileURLWithPath: "/Users/o")).path, support.path)
    }

    func testTheCoreEndsWithTheApp() {
        let a = CoreLauncher.arguments(support: support, worker: URL(fileURLWithPath: "/App/jarvis-worker"), fileExists: { _ in false })
        XCTAssertEqual(a, ["--data", support.path + "/data", "--ipc", support.path + "/ipc", "--worker", "/App/jarvis-worker", "--exit-with-parent"])
    }

    func testTheOwnersSettingsArePassedOnlyWhenTheyExist() {
        let only = support.path + "/config/default.toml"
        let a = CoreLauncher.arguments(support: support, worker: URL(fileURLWithPath: "/w"), fileExists: { $0 == only })
        XCTAssertEqual(Array(a.suffix(2)), ["--config", only])
        XCTAssertFalse(a.contains("--providers"))
    }

    func testTheBundledCoreNeedsBothPrograms() {
        let exe = URL(fileURLWithPath: "/A/JARVIS.app/Contents/MacOS/JARVIS")
        XCTAssertNil(CoreLauncher.bundled(executable: exe, fileExists: { $0.hasSuffix("jarvisd") }))
        let ok = CoreLauncher.bundled(executable: exe, fileExists: { _ in true })
        XCTAssertEqual(ok?.daemon.path, "/A/JARVIS.app/Contents/MacOS/jarvisd")
        XCTAssertEqual(ok?.worker.path, "/A/JARVIS.app/Contents/MacOS/jarvis-worker")
    }
}

final class DefaultSettingsTests: XCTestCase {
    private func temp() throws -> URL {
        let u = FileManager.default.temporaryDirectory.appendingPathComponent("jv-set-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: u, withIntermediateDirectories: true)
        return u
    }

    func testTheDefaultsAreWrittenOnlyWhereTheOwnerHasNoFile() throws {
        let res = try temp(), support = try temp()
        try FileManager.default.createDirectory(at: res.appendingPathComponent("config"), withIntermediateDirectories: true)
        try "app default".write(to: res.appendingPathComponent("config/default.toml"), atomically: true, encoding: .utf8)
        try "app providers".write(to: res.appendingPathComponent("config/providers.toml"), atomically: true, encoding: .utf8)
        // The owner already edited providers.toml.
        try FileManager.default.createDirectory(at: support.appendingPathComponent("config"), withIntermediateDirectories: true)
        try "mine".write(to: support.appendingPathComponent("config/providers.toml"), atomically: true, encoding: .utf8)

        let wrote = CoreLauncher.installDefaultSettings(from: res, into: support)
        XCTAssertEqual(wrote, ["default.toml"])
        XCTAssertEqual(try String(contentsOf: support.appendingPathComponent("config/default.toml")), "app default")
        XCTAssertEqual(try String(contentsOf: support.appendingPathComponent("config/providers.toml")), "mine")
        XCTAssertEqual(CoreLauncher.installDefaultSettings(from: res, into: support), [], "a second start writes nothing")
    }

    func testTheUnusableThreeModelDefaultIsReplacedWithABackupButOtherChoicesAreKept() throws {
        let res = try temp(), support = try temp()
        try FileManager.default.createDirectory(at: res.appendingPathComponent("config"), withIntermediateDirectories: true)
        try "app default".write(to: res.appendingPathComponent("config/default.toml"), atomically: true, encoding: .utf8)
        try "app providers".write(to: res.appendingPathComponent("config/providers.toml"), atomically: true, encoding: .utf8)
        let cfg = support.appendingPathComponent("config")
        try FileManager.default.createDirectory(at: cfg, withIntermediateDirectories: true)
        let old = "model = \"google/gemma-3-12b-it\"\nmodel = \"mistralai/mistral-large-4-1t-a52b\"\nmodel = \"nvidia/nemotron-3.5-lightning-30b-a3b\""
        try old.write(to: cfg.appendingPathComponent("providers.toml"), atomically: true, encoding: .utf8)
        try "app default".write(to: cfg.appendingPathComponent("default.toml"), atomically: true, encoding: .utf8)

        XCTAssertEqual(CoreLauncher.installDefaultSettings(from: res, into: support), ["providers.toml"])
        XCTAssertEqual(try String(contentsOf: cfg.appendingPathComponent("providers.toml")), "app providers")
        XCTAssertEqual(try String(contentsOf: cfg.appendingPathComponent("providers.toml.bak")), old)
        // A file where the owner picked other models is left alone.
        try "my/own-model".write(to: cfg.appendingPathComponent("providers.toml"), atomically: true, encoding: .utf8)
        XCTAssertEqual(CoreLauncher.installDefaultSettings(from: res, into: support), [])
        XCTAssertEqual(try String(contentsOf: cfg.appendingPathComponent("providers.toml")), "my/own-model")
    }

    func testTheFileOf083WithNoSpareModelsIsReplacedToo() throws {
        let res = try temp(), support = try temp()
        try FileManager.default.createDirectory(at: res.appendingPathComponent("config"), withIntermediateDirectories: true)
        try "app default".write(to: res.appendingPathComponent("config/default.toml"), atomically: true, encoding: .utf8)
        try "app providers".write(to: res.appendingPathComponent("config/providers.toml"), atomically: true, encoding: .utf8)
        let cfg = support.appendingPathComponent("config")
        try FileManager.default.createDirectory(at: cfg, withIntermediateDirectories: true)
        try "app default".write(to: cfg.appendingPathComponent("default.toml"), atomically: true, encoding: .utf8)
        try "model = \"nvidia/nemotron-3.5-bolt-e4b\"\nmodel = \"nvidia/nemotron-3.5-super-vl-120b-a12b\"\nmodel = \"nvidia/nemotron-3-ultra-550b-a55b\"".write(to: cfg.appendingPathComponent("providers.toml"), atomically: true, encoding: .utf8)
        XCTAssertEqual(CoreLauncher.installDefaultSettings(from: res, into: support), ["providers.toml"])
        XCTAssertEqual(try String(contentsOf: cfg.appendingPathComponent("providers.toml")), "app providers")
        // Once it has a spare, it is the current file and stays.
        try "model = \"nvidia/nemotron-3.5-bolt-e4b\"\nmodel = \"nvidia/nemotron-3.5-super-vl-120b-a12b\"\nmodel = \"nvidia/nemotron-3-ultra-550b-a55b\"\nmodel = \"poolside/laguna-xs-2.1\"".write(to: cfg.appendingPathComponent("providers.toml"), atomically: true, encoding: .utf8)
        XCTAssertEqual(CoreLauncher.installDefaultSettings(from: res, into: support), [])
    }

    func testNothingIsWrittenWhenTheAppCarriesNoDefaults() throws {
        let res = try temp(), support = try temp()
        XCTAssertEqual(CoreLauncher.installDefaultSettings(from: res, into: support), [])
    }
}
