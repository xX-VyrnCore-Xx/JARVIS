import Foundation

// Voice and Connections (apps/desktop/src/screens/ControlCenter.tsx, SpeechPanel.tsx, EnginePanels.tsx).
// The wake word, model downloads and every key still go through the owner's approval or the Keychain.

public struct VoiceModel: Decodable, Equatable, Sendable, Identifiable {
    public var id: String; public var title: String; public var note: String; public var bytes: Int
    public var state: String; public var percent: Int; public var error: String
    enum K: String, CodingKey { case id, title, note, bytes, state, percent, error }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        id = c.value(.id, ""); title = c.value(.title, ""); note = c.value(.note, ""); bytes = c.value(.bytes, 0)
        state = c.value(.state, "absent"); percent = c.value(.percent, 0); error = c.value(.error, "")
    }
    public var stateWords: String {
        switch state { case "installed": return "Installed"; case "downloading": return "Downloading"; case "failed": return "Failed"; default: return "Not installed" }
    }
    public var megabytes: Int { bytes / 1_000_000 }
}
public struct ModelsView: Decodable, Equatable, Sendable {
    public var models: [VoiceModel]; public var voiceReady: Bool; public var recognitionReady: Bool
    enum K: String, CodingKey { case models, voiceReady = "voice_ready", recognitionReady = "recognition_ready" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        models = c.value(.models, []); voiceReady = c.value(.voiceReady, false); recognitionReady = c.value(.recognitionReady, false)
    }
    public var downloading: Bool { models.contains { $0.state == "downloading" } }
}
public struct StorageItem: Decodable, Equatable, Sendable, Identifiable {
    public var id: String; public var title: String; public var note: String; public var bytes: Int
    enum K: String, CodingKey { case id, title, note, bytes }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        id = c.value(.id, ""); title = c.value(.title, ""); note = c.value(.note, ""); bytes = c.value(.bytes, 0)
    }
}
public struct StorageCleared: Decodable, Equatable, Sendable {
    public var id: String; public var freed: Int
    enum K: String, CodingKey { case id, freed }
    public init(from d: Decoder) throws { let c = try d.container(keyedBy: K.self); id = c.value(.id, ""); freed = c.value(.freed, 0) }
}
public struct StorageView: Decodable, Equatable, Sendable {
    public var items: [StorageItem]; public var dataBytes: Int
    enum K: String, CodingKey { case items, dataBytes = "data_bytes" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        items = c.value(.items, []); dataBytes = c.value(.dataBytes, 0)
    }
    /// Bytes in words a person reads, the same as the Windows app: 12 B, 3 KB, 2.5 MB, 63 MB, 3.1 GB.
    public static func words(_ n: Int) -> String {
        if n < 1_000 { return "\(n) B" }
        if n < 1_000_000 { return "\(Int((Double(n) / 1_000).rounded())) KB" }
        if n < 1_000_000_000 { return n < 10_000_000 ? String(format: "%.1f MB", Double(n) / 1_000_000) : "\(Int((Double(n) / 1_000_000).rounded())) MB" }
        return String(format: "%.1f GB", Double(n) / 1_000_000_000)
    }
}
public struct SpeechChoice: Decodable, Equatable, Sendable {
    public var voice: String?; public var rate: Int
    enum K: String, CodingKey { case voice, rate }
    public init(voice: String? = nil, rate: Int = 170) { self.voice = voice; self.rate = rate }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        voice = try? c.decodeIfPresent(String.self, forKey: .voice); rate = c.value(.rate, 170)
    }
}
public struct SystemVoice: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { name }
    public var name: String; public var lang: String
    enum K: String, CodingKey { case name, lang }
    public init(from d: Decoder) throws { let c = try d.container(keyedBy: K.self); name = c.value(.name, ""); lang = c.value(.lang, "") }
}
public struct WakeView: Decodable, Equatable, Sendable {
    public var wake: Bool; public var approval: String?
    enum K: String, CodingKey { case wake, approval }
    public init(from d: Decoder) throws { let c = try d.container(keyedBy: K.self); wake = c.value(.wake, false); approval = try? c.decodeIfPresent(String.self, forKey: .approval) }
}

public struct GoogleService: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { service }
    public var service: String; public var connected: Bool; public var state: String?
    enum K: String, CodingKey { case service, connected, state }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        service = c.value(.service, ""); connected = c.value(.connected, false); state = try? c.decodeIfPresent(String.self, forKey: .state)
    }
    public var name: String {
        switch service {
        case "gmail": return "Gmail (read)"
        case "calendar": return "Google Calendar (read)"
        case "calendar_write": return "Google Calendar (add events you approve)"
        case "mail_compose": return "Gmail (save drafts you approve)"
        default: return service
        }
    }
    public var failed: Bool { !connected && state != nil && state != "waiting" && state != "connected" }
    public var words: String { connected ? "Signed in" : state == "waiting" ? "Waiting for you in the browser" : failed ? "Sign-in failed" : "Not signed in" }
    public var allows: String {
        switch service {
        case "gmail": return "Shows the sender and subject of your newest mail. Nothing is changed."
        case "calendar": return "Shows the title and time of your next events. Nothing is changed."
        case "calendar_write": return "Lets a helper add one event, only after you approve the exact event."
        case "mail_compose": return "Lets a helper save one draft, only after you approve it. Nothing is ever sent."
        default: return ""
        }
    }
}
public struct GoogleView: Decodable, Equatable, Sendable {
    public var attached: Bool; public var client: Bool; public var services: [GoogleService]
    enum K: String, CodingKey { case attached, client, services }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        attached = c.value(.attached, false); client = c.value(.client, false); services = c.value(.services, [])
    }
    public var waiting: Bool { services.contains { $0.state == "waiting" } }
    public var signedIn: Int { services.filter { $0.connected }.count }
    public var step: String { "Step \(client ? "2 of 2: sign in to the services you want" : "1 of 2: save the client keys"). \(signedIn) of \(services.count) signed in." }
}
public struct MailItem: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { from + subject }
    public var from: String; public var subject: String
    enum K: String, CodingKey { case from, subject }
    public init(from d: Decoder) throws { let c = try d.container(keyedBy: K.self); from = c.value(.from, ""); subject = c.value(.subject, "") }
}
public struct MailView: Decodable, Equatable, Sendable {
    public var unread: Int; public var messages: [MailItem]
    enum K: String, CodingKey { case unread, messages }
    public init(from d: Decoder) throws { let c = try d.container(keyedBy: K.self); unread = c.value(.unread, 0); messages = c.value(.messages, []) }
}
public struct CalendarItem: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { start + title }
    public var title: String; public var start: String
    enum K: String, CodingKey { case title, start }
    public init(from d: Decoder) throws { let c = try d.container(keyedBy: K.self); title = c.value(.title, ""); start = c.value(.start, "") }
}
public struct GithubRepo: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { name }
    public var name: String; public var isPrivate: Bool; public var openIssues: Int
    enum K: String, CodingKey { case name, isPrivate = "private", openIssues = "open_issues" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        name = c.value(.name, ""); isPrivate = c.value(.isPrivate, false); openIssues = c.value(.openIssues, 0)
    }
}
public struct GithubLogin: Decodable, Equatable, Sendable {
    public var connected: Bool; public var login: String
    enum K: String, CodingKey { case connected, login }
    public init(from d: Decoder) throws { let c = try d.container(keyedBy: K.self); connected = c.value(.connected, false); login = c.value(.login, "") }
}

public struct DotNote: Decodable, Equatable, Sendable, Identifiable {
    public var id: String; public var at: Int; public var kind: String; public var title: String; public var body: String; public var sources: [String]; public var proposal: String?
    enum K: String, CodingKey { case id, at, kind, title, body, sources, proposal }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        id = c.value(.id, ""); at = c.value(.at, 0); kind = c.value(.kind, "note"); title = c.value(.title, ""); body = c.value(.body, ""); sources = c.value(.sources, []); proposal = try? c.decodeIfPresent(String.self, forKey: .proposal)
    }
    /// The fixed word shown for the kind of note.
    public var kindWords: String { switch kind { case "reminder": return "Reminder"; case "suggestion": return "Suggestion"; case "done": return "Done"; default: return "Note" } }
}

/// What the AI used and what the same tokens would cost at Claude's list prices (an estimate, not an invoice).
public struct AiAnalytics: Decodable, Equatable, Sendable {
    public struct Cost: Decodable, Equatable, Sendable, Identifiable {
        public var id: String; public var name: String; public var costMicros: Int; public var budgetPct: Int?
        enum K: String, CodingKey { case id, name, cost_micros, budget_pct }
        public init(from d: Decoder) throws {
            let c = try d.container(keyedBy: K.self)
            id = c.value(.id, ""); name = c.value(.name, ""); costMicros = c.value(.cost_micros, 0); budgetPct = try? c.decodeIfPresent(Int.self, forKey: .budget_pct)
        }
    }
    public struct Period: Decodable, Equatable, Sendable {
        public var requests: Int; public var inputTokens: Int; public var outputTokens: Int; public var claude: [Cost]; public var mixedCostMicros: Int
        enum K: String, CodingKey { case requests, input_tokens, output_tokens, claude, mixed_cost_micros }
        public init() { requests = 0; inputTokens = 0; outputTokens = 0; claude = []; mixedCostMicros = 0 }
        public init(from d: Decoder) throws {
            let c = try d.container(keyedBy: K.self)
            requests = c.value(.requests, 0); inputTokens = c.value(.input_tokens, 0); outputTokens = c.value(.output_tokens, 0); claude = c.value(.claude, []); mixedCostMicros = c.value(.mixed_cost_micros, 0)
        }
    }
    public var pricesAsOf: String; public var today: Period; public var month: Period; public var all: Period
    public var budgetMicros: Int; public var basisDays: Int; public var projectedMicros: Int; public var projection: [Cost]
    enum K: String, CodingKey { case prices_as_of, today, month, all, budget_micros, projection }
    enum P: String, CodingKey { case basis_days, month_micros_mixed, claude }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        let empty = Period()
        pricesAsOf = c.value(.prices_as_of, ""); today = c.value(.today, empty); month = c.value(.month, empty); all = c.value(.all, empty)
        budgetMicros = c.value(.budget_micros, 0)
        if let p = try? c.nestedContainer(keyedBy: P.self, forKey: .projection) {
            basisDays = p.value(.basis_days, 1); projectedMicros = p.value(.month_micros_mixed, 0); projection = p.value(.claude, [])
        } else { basisDays = 1; projectedMicros = 0; projection = [] }
    }
    /// Dollars as read: cents above one dollar, four decimals below so a small use never shows as free.
    public static func usd(_ micros: Int) -> String {
        if micros <= 0 { return "$0.00" }
        let v = Double(micros) / 1_000_000
        return v >= 1 ? String(format: "$%.2f", v) : String(format: "$%.4f", v)
    }
}

/// Live facts for the model (ADR-048): the switch, the place as the core keeps it (rounded) and its name.
public struct RealtimeView: Decodable, Equatable, Sendable {
    public var on: Bool; public var hasPlace: Bool; public var lat: Double?; public var lon: Double?; public var label: String
    enum K: String, CodingKey { case on, hasPlace = "has_place", lat, lon, label }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        on = c.value(.on, false); hasPlace = c.value(.hasPlace, false); label = c.value(.label, "")
        lat = try? c.decodeIfPresent(Double.self, forKey: .lat); lon = try? c.decodeIfPresent(Double.self, forKey: .lon)
    }
    public init(on: Bool = false, hasPlace: Bool = false, lat: Double? = nil, lon: Double? = nil, label: String = "") {
        self.on = on; self.hasPlace = hasPlace; self.lat = lat; self.lon = lon; self.label = label
    }
}

public protocol ServicesAPI: Sendable {
    func realtime() throws -> RealtimeView
    func setRealtime(on: Bool?, lat: Double?, lon: Double?, label: String?, clear: Bool) throws -> RealtimeView
    func analytics() throws -> AiAnalytics
    func setAnalyticsBudget(_ usd: Double) throws
    func dot() throws -> [DotNote]
    func dotDismiss(_ id: String) throws
    func dotAct(_ id: String) throws
    func dotName() throws -> String
    func dotRename(_ name: String) throws -> String
    func dotAutonomy() throws -> Bool
    func dotSetAutonomy(_ on: Bool) throws -> Bool
    func models() throws -> ModelsView
    func requestModel(_ id: String) throws
    func removeModel(_ id: String) throws -> ModelsView
    func storage() throws -> StorageView
    func storageClear(_ id: String) throws -> StorageCleared
    func speech() throws -> SpeechChoice
    func voices() throws -> [SystemVoice]
    func setSpeech(voice: String?, rate: Int?) throws -> SpeechChoice
    func preview() throws
    func wake() throws -> WakeView
    func setWake(_ on: Bool) throws -> WakeView
    func google() throws -> GoogleView
    func googleBegin(_ service: String) throws
    func googleDisconnect(_ service: String) throws
    func gmail() throws -> MailView
    func calendar() throws -> [CalendarItem]
    func githubCheck() throws -> GithubLogin
    func githubRepos() throws -> [GithubRepo]
}

public struct CoreServices: ServicesAPI {
    private let dir: URL
    private let actor: String
    public init(dir: URL, actor: String = "owner") { self.dir = dir; self.actor = actor }

    private func call(_ method: String, _ payload: String = "", effect: Bool = false) throws -> Data {
        let c = try CoreClient.connect(dir: dir, actor: actor)
        defer { c.close() }
        let r = try c.call(method, payload: Array(payload.utf8), key: effect ? UUID().uuidString.lowercased() : "")
        guard r.status == "OK" else { throw ClientError.refused(status: r.status, message: r.message) }
        return Data(r.payload)
    }
    private func json(_ o: [String: Any]) throws -> String { String(decoding: try JSONSerialization.data(withJSONObject: o), as: UTF8.self) }
    private func decode<T: Decodable>(_ t: T.Type, _ method: String, _ payload: String = "", effect: Bool = false) throws -> T {
        try JSONDecoder().decode(T.self, from: try call(method, payload, effect: effect))
    }

    public func dot() throws -> [DotNote] {
        struct R: Decodable { var inbox: [DotNote] }
        return try decode(R.self, "get.dot").inbox
    }
    public func dotName() throws -> String { struct R: Decodable { var name: String }; return try decode(R.self, "get.dot_name").name }
    public func dotAutonomy() throws -> Bool { struct R: Decodable { var on: Bool }; return try decode(R.self, "get.dot_autonomy").on }
    public func dotSetAutonomy(_ on: Bool) throws -> Bool { struct R: Decodable { var on: Bool }; return try decode(R.self, "dot.autonomy", try json(["on": on]), effect: true).on }
    public func analytics() throws -> AiAnalytics { try decode(AiAnalytics.self, "get.analytics") }
    public func setAnalyticsBudget(_ usd: Double) throws { _ = try call("analytics.budget", try json(["usd": usd]), effect: true) }
    public func dotRename(_ name: String) throws -> String { struct R: Decodable { var name: String }; return try decode(R.self, "dot.rename", try json(["name": name]), effect: true).name }
    public func dotAct(_ id: String) throws { _ = try call("dot.act", try json(["id": id]), effect: true) }
    public func dotDismiss(_ id: String) throws { _ = try call("dot.dismiss", try json(["id": id]), effect: true) }
    public func models() throws -> ModelsView { try decode(ModelsView.self, "get.models") }
    public func requestModel(_ id: String) throws { _ = try call("models.request", try json(["id": id]), effect: true) }
    public func removeModel(_ id: String) throws -> ModelsView { try decode(ModelsView.self, "models.remove", try json(["id": id]), effect: true) }
    public func realtime() throws -> RealtimeView { try decode(RealtimeView.self, "get.realtime") }
    public func setRealtime(on: Bool?, lat: Double?, lon: Double?, label: String?, clear: Bool) throws -> RealtimeView {
        var o: [String: Any] = ["tz_min": TimeZone.current.secondsFromGMT() / 60]
        if let on { o["on"] = on }
        if let lat, let lon { o["lat"] = lat; o["lon"] = lon }
        if let label { o["label"] = label }
        if clear { o["clear"] = true }
        return try decode(RealtimeView.self, "realtime.set", try json(o), effect: true)
    }
    public func storage() throws -> StorageView { try decode(StorageView.self, "get.storage") }
    public func storageClear(_ id: String) throws -> StorageCleared { try decode(StorageCleared.self, "storage.clear", try json(["id": id]), effect: true) }
    public func speech() throws -> SpeechChoice { try decode(SpeechChoice.self, "get.speech") }
    public func voices() throws -> [SystemVoice] {
        struct R: Decodable { var voices: [SystemVoice] }
        return try decode(R.self, "get.voices").voices
    }
    public func setSpeech(voice: String?, rate: Int?) throws -> SpeechChoice {
        var o: [String: Any] = [:]
        if let voice { o["voice"] = voice }
        if let rate { o["rate"] = rate }
        return try decode(SpeechChoice.self, "voice.choose", try json(o), effect: true)
    }
    public func preview() throws { _ = try call("speech.preview", "", effect: true) }
    public func wake() throws -> WakeView { try decode(WakeView.self, "get.voice") }
    public func setWake(_ on: Bool) throws -> WakeView { try decode(WakeView.self, "voice.wake.request", try json(["wake": on]), effect: true) }
    public func google() throws -> GoogleView { try decode(GoogleView.self, "get.google") }
    public func googleBegin(_ service: String) throws { _ = try call("google.begin", try json(["service": service]), effect: true) }
    public func googleDisconnect(_ service: String) throws { _ = try call("google.disconnect", try json(["service": service]), effect: true) }
    public func gmail() throws -> MailView { try decode(MailView.self, "google.gmail", "{}", effect: true) }
    public func calendar() throws -> [CalendarItem] {
        struct R: Decodable { var events: [CalendarItem] }
        return try decode(R.self, "google.calendar", "{}", effect: true).events
    }
    public func githubCheck() throws -> GithubLogin { try decode(GithubLogin.self, "github.check", "{}", effect: true) }
    public func githubRepos() throws -> [GithubRepo] {
        struct R: Decodable { var repos: [GithubRepo] }
        return try decode(R.self, "github.repos", "{}", effect: true).repos
    }
}


/// Decides when a reminder banner is due: the first reading only sets the baseline (notes that were already
/// waiting are not announced again after a restart), and later a banner is due only when the number of
/// reminder notes grew. Fixed words are shown, never the reminder's own text.
public struct ReminderWatch: Equatable, Sendable {
    public static let words = "A reminder is due"
    private var seen: Int?
    public init() {}
    public mutating func shouldNotify(notes: [DotNote]) -> Bool {
        let n = notes.filter { $0.kind == "reminder" }.count
        defer { seen = n }
        guard let before = seen else { return false }
        return n > before
    }
}
