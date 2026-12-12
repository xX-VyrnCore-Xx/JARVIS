import XCTest
@testable import JarvisKit

final class ServicesDecodeTests: XCTestCase {
    private func dec<T: Decodable>(_ t: T.Type, _ json: String) throws -> T { try JSONDecoder().decode(T.self, from: Data(json.utf8)) }

    func testVoiceShapes() throws {
        let m = try dec(ModelsView.self, #"{"models":[{"id":"w","kind":"recognizer","title":"Whisper","note":"n","bytes":150000000,"state":"downloading","percent":40,"error":""}],"voice_ready":false,"recognition_ready":true}"#)
        XCTAssertTrue(m.downloading); XCTAssertEqual(m.models[0].megabytes, 150); XCTAssertEqual(m.models[0].stateWords, "Downloading")
        XCTAssertTrue(m.recognitionReady)
        XCTAssertEqual(try dec(ModelsView.self, "{}").models, [])
        XCTAssertNil(try dec(SpeechChoice.self, #"{"voice":null,"rate":200}"#).voice)
        XCTAssertEqual(try dec(SpeechChoice.self, #"{"voice":"Alex","rate":200}"#).rate, 200)
        XCTAssertEqual(try dec(WakeView.self, #"{"wake":false,"approval":"a1"}"#).approval, "a1")
    }

    func testStorageShapesAndWords() throws {
        let v = try dec(StorageView.self, #"{"items":[{"id":"downloads","title":"Unfinished downloads","note":"n","bytes":2500000}],"data_bytes":9000000}"#)
        XCTAssertEqual(v.items[0].id, "downloads"); XCTAssertEqual(v.dataBytes, 9_000_000)
        XCTAssertEqual(try dec(StorageView.self, "{}").items, [])
        XCTAssertEqual(try dec(StorageCleared.self, #"{"id":"downloads","freed":2500000}"#).freed, 2_500_000)
        XCTAssertEqual([12, 2_500, 2_500_000, 63_228_098, 3_100_000_000].map(StorageView.words), ["12 B", "3 KB", "2.5 MB", "63 MB", "3.1 GB"])
    }

    func testConnectionShapes() throws {
        let g = try dec(GoogleView.self, #"{"attached":true,"client":true,"services":[{"service":"gmail","connected":false,"state":"waiting"},{"service":"calendar","connected":true,"state":null}]}"#)
        XCTAssertTrue(g.waiting)
        XCTAssertEqual(g.services[0].words, "Waiting for you in the browser")
        XCTAssertEqual(g.services[1].words, "Signed in")
        XCTAssertEqual(g.services[1].name, "Google Calendar (read)")
        XCTAssertEqual(g.step, "Step 2 of 2: sign in to the services you want. 1 of 2 signed in.")
        XCTAssertFalse(g.services[0].failed)
        let bad = try dec(GoogleService.self, #"{"service":"mail_compose","connected":false,"state":"sign-in was cancelled"}"#)
        XCTAssertTrue(bad.failed); XCTAssertEqual(bad.words, "Sign-in failed")
        XCTAssertEqual(bad.allows, "Lets a helper save one draft, only after you approve it. Nothing is ever sent.")
        XCTAssertEqual(try dec(GoogleView.self, #"{"attached":true,"client":true,"services":[{"service":"mail_compose","connected":false,"state":null}]}"#).services[0].name, "Gmail (save drafts you approve)")
        XCTAssertEqual(try dec(MailView.self, #"{"unread":3,"messages":[{"from":"a","subject":"b"}]}"#).unread, 3)
        let r = try dec(GithubRepo.self, #"{"name":"x/y","private":true,"updated_at":"t","open_issues":2}"#)
        XCTAssertTrue(r.isPrivate); XCTAssertEqual(r.openIssues, 2)
        XCTAssertEqual(try dec(GithubLogin.self, #"{"connected":true,"login":"me"}"#).login, "me")
        XCTAssertFalse(try dec(GoogleView.self, "{}").attached)
    }

    func testRealtimeDecodesAndDefaultsToOff() throws {
        let v = try dec(RealtimeView.self, #"{"on":true,"has_place":true,"lat":45.5,"lon":9.2,"label":"Milan","tz_min":60}"#)
        XCTAssertTrue(v.on); XCTAssertTrue(v.hasPlace); XCTAssertEqual(v.lat, 45.5); XCTAssertEqual(v.label, "Milan")
        let empty = try dec(RealtimeView.self, "{}")
        XCTAssertFalse(empty.on); XCTAssertFalse(empty.hasPlace); XCTAssertNil(empty.lat)
    }

    func testDotNotesDecodeAsPlainText() throws {
        let n = try dec(DotNote.self, #"{"id":"dot-1","at":5,"kind":"suggestion","title":"T <b>x</b>","body":"a\nb","sources":["calendar"]}"#)
        XCTAssertEqual(n.kindWords, "Suggestion"); XCTAssertEqual(n.title, "T <b>x</b>"); XCTAssertEqual(n.sources, ["calendar"])
        XCTAssertEqual(try dec(DotNote.self, #"{"id":"x","kind":"zzz"}"#).kindWords, "Note")
        XCTAssertEqual(try dec(DotNote.self, #"{"id":"x","kind":"done"}"#).kindWords, "Done")
        XCTAssertNil(try dec(DotNote.self, #"{"id":"x"}"#).proposal)
        XCTAssertEqual(try dec(DotNote.self, #"{"id":"x","proposal":"Set a reminder"}"#).proposal, "Set a reminder")
    }

    func testAnalyticsDecodeWithMissingFieldsAndDollarsNeverShowAsFree() throws {
        let a = try dec(AiAnalytics.self, #"{"prices_as_of":"2026-11-03","month":{"requests":3,"input_tokens":10,"output_tokens":5,"claude":[{"id":"claude-sonnet-5-5","name":"Claude Sonnet 5.5","cost_micros":60}],"mixed_cost_micros":60},"budget_micros":50000000,"projection":{"basis_days":2,"month_micros_mixed":900000,"claude":[{"id":"x","name":"X","cost_micros":1,"budget_pct":120}]}}"#)
        XCTAssertEqual(a.month.requests, 3); XCTAssertEqual(a.month.claude.first?.name, "Claude Sonnet 5.5")
        XCTAssertEqual(a.today.requests, 0); XCTAssertEqual(a.budgetMicros, 50_000_000)
        XCTAssertEqual(a.basisDays, 2); XCTAssertEqual(a.projection.first?.budgetPct, 120)
        XCTAssertEqual(try dec(AiAnalytics.self, "{}").projectedMicros, 0)
        XCTAssertEqual(AiAnalytics.usd(0), "$0.00"); XCTAssertEqual(AiAnalytics.usd(600), "$0.0006"); XCTAssertEqual(AiAnalytics.usd(12_000_000), "$12.00")
    }

    func testTheCoresLastWordsAreShownAsPlainShortText() {
        XCTAssertEqual(CoreLauncher.logTail(""), "")
        XCTAssertEqual(CoreLauncher.logTail("jarvisd: cannot bind ipc\u{7}\n"), "jarvisd: cannot bind ipc")
        let long = String(repeating: "x", count: 2000)
        XCTAssertEqual(CoreLauncher.logTail(long, limit: 10), "…xxxxxxxxxx")
        let said = CoreLauncher.endedWords(status: 9, tail: "boom", retriesLeft: 2)
        XCTAssertTrue(said.contains("code 9") && said.contains("boom") && said.contains("Starting it again"))
        XCTAssertTrue(CoreLauncher.endedWords(status: 1, tail: "", retriesLeft: 0).contains("core.log"))
    }

    func testProgramsAreOfferedThroughTheSandboxedRunner() {
        XCTAssertTrue(Platform.programsRunHere)
    }

    func testReminderBannerOnlyWhenTheNumberOfReminderNotesGrows() throws {
        func note(_ id: String, _ kind: String) throws -> DotNote { try dec(DotNote.self, #"{"id":"\#(id)","kind":"\#(kind)"}"#) }
        let a = try note("a", "reminder"), b = try note("b", "reminder"), c = try note("c", "reminder"), s = try note("s", "suggestion")
        var w = ReminderWatch()
        var r = w.shouldNotify(notes: [a]); XCTAssertFalse(r, "the first reading is only a baseline")
        r = w.shouldNotify(notes: [a, s]); XCTAssertFalse(r, "other kinds never announce")
        r = w.shouldNotify(notes: [a, b]); XCTAssertTrue(r)
        r = w.shouldNotify(notes: [a, b]); XCTAssertFalse(r, "the same notes do not announce twice")
        r = w.shouldNotify(notes: [b]); XCTAssertFalse(r, "dismissing one does not announce")
        r = w.shouldNotify(notes: [b, c]); XCTAssertTrue(r)
        XCTAssertEqual(ReminderWatch.words, "A reminder is due")
    }
}

final class LiveServicesTests: XCTestCase {
    private func services() throws -> CoreServices {
        guard let d = ProcessInfo.processInfo.environment["JARVIS_IPC_DIR"] else { throw XCTSkip("no running core") }
        return CoreServices(dir: URL(fileURLWithPath: d))
    }

    func testEveryVoiceAndConnectionPageReadsFromTheRealCore() throws {
        let s = try services()
        XCTAssertNoThrow(try s.models())
        XCTAssertNoThrow(try s.speech())
        XCTAssertNoThrow(try s.voices())
        XCTAssertNoThrow(try s.wake())
        XCTAssertNoThrow(try s.google())
    }

    func testTheWakeWordIsOffByDefaultAndSwitchingItOffNeedsNoApproval() throws {
        let s = try services()
        XCTAssertFalse(try s.wake().wake)
        let off = try s.setWake(false)
        XCTAssertFalse(off.wake)
        XCTAssertNil(off.approval)
    }

    func testGithubIsRefusedWithoutAKeyAndNothingIsSent() throws {
        let s = try services()
        XCTAssertThrowsError(try s.githubCheck(), "no GitHub key is saved on the test core")
    }
}
