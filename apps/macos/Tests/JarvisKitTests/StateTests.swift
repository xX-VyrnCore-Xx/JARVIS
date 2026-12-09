import XCTest
@testable import JarvisKit

/// The same cases as apps/desktop/src/__tests__/parity.test.ts: the two clients must agree.
final class StateTests: XCTestCase {
    private struct Cases: Decodable {
        struct SnapshotCase: Decodable {
            struct Expect: Decodable { var mood: String; var listening: Bool; var speaking: Bool; var thinking: Bool }
            var name: String; var snapshot: Snapshot; var expect: Expect
        }
        struct EventsCase: Decodable {
            struct Expect: Decodable { var cursor: Int; var task_states: [String: String]; var stale: Bool }
            var name: String; var snapshot: Snapshot; var events: [EventRow]; var expect: Expect
        }
        var snapshots: [SnapshotCase]
        var events: [EventsCase]
    }

    private func cases() throws -> Cases {
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("protocols/view.v1.cases.json")
        return try JSONDecoder().decode(Cases.self, from: Data(contentsOf: url))
    }

    func testEverySharedSnapshotCaseGivesTheSameMoodAndFlags() throws {
        let all = try cases().snapshots
        XCTAssertFalse(all.isEmpty)
        for c in all {
            let v = CoreView(snapshot: c.snapshot)
            XCTAssertEqual(v.mood.rawValue, c.expect.mood, c.name)
            XCTAssertEqual(v.listening, c.expect.listening, c.name)
            XCTAssertEqual(v.speaking, c.expect.speaking, c.name)
            XCTAssertEqual(v.thinking, c.expect.thinking, c.name)
        }
    }

    func testEverySharedEventCaseMovesTheViewTheSameWay() throws {
        let all = try cases().events
        XCTAssertFalse(all.isEmpty)
        for c in all {
            let v = CoreView(snapshot: c.snapshot).applying(c.events)
            XCTAssertEqual(v.cursor, c.expect.cursor, c.name)
            XCTAssertEqual(Dictionary(uniqueKeysWithValues: v.tasks.map { ($0.id, $0.state) }), c.expect.task_states, c.name)
            XCTAssertEqual(v.stale, c.expect.stale, c.name)
        }
    }

    func testAFrameNeverMovesTheCursorBackwards() {
        var v = CoreView(); v.cursor = 10
        XCTAssertEqual(v.applying(EventFrame(cursor: 4, events: [])).cursor, 10)
        XCTAssertEqual(v.applying(EventFrame(cursor: 12, events: [])).cursor, 12)
    }

    func testVoiceErrorShowsUntilTheMicrophoneListensAgain() {
        let v = CoreView().applying([EventRow(gseq: 1, aggregate: "v", kind: "voice.error")])
        XCTAssertEqual(v.voiceError, CoreView.voiceFailed)
        XCTAssertNil(v.applying([EventRow(gseq: 2, aggregate: "v", kind: "voice.listening")]).voiceError)
    }

    func testTheCoreMustBeReadyOrTheMoodIsError() {
        XCTAssertEqual(CoreView().mood, .error)
    }
}
