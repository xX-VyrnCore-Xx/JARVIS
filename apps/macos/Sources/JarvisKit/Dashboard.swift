import Foundation

// The panels around the core on the main screen (apps/desktop/src/screens/Hud.tsx): System status, Agents,
// Today's goals and Projects. They only read what the core reported, plus the owner's own goals, which are
// kept on this Mac in `goals.json` and nowhere else.

/// What the host is doing, as the core reports it (`get.host`). A reading the Mac could not give is nil.
public struct HostView: Decodable, Equatable, Sendable {
    public var level: String; public var pressure: String; public var thermal: String; public var swapUsedMiB: Int
    public var cpu: Int?; public var ram: Int?; public var ssd: Int?; public var gpu: Int?
    enum K: String, CodingKey { case level, pressure, thermal, swapUsedMiB = "swap_used_mib", cpu = "cpu_percent", ram = "ram_used_percent", ssd = "ssd_used_percent", gpu = "gpu_percent" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        level = c.value(.level, ""); pressure = c.value(.pressure, "Unknown"); thermal = c.value(.thermal, "Unknown"); swapUsedMiB = c.value(.swapUsedMiB, 0)
        cpu = try? c.decodeIfPresent(Int.self, forKey: .cpu); ram = try? c.decodeIfPresent(Int.self, forKey: .ram)
        ssd = try? c.decodeIfPresent(Int.self, forKey: .ssd); gpu = try? c.decodeIfPresent(Int.self, forKey: .gpu)
    }
    public init(level: String = "", pressure: String = "Normal", thermal: String = "Nominal", swapUsedMiB: Int = 0, cpu: Int? = nil, ram: Int? = nil, ssd: Int? = nil, gpu: Int? = nil) {
        self.level = level; self.pressure = pressure; self.thermal = thermal; self.swapUsedMiB = swapUsedMiB; self.cpu = cpu; self.ram = ram; self.ssd = ssd; self.gpu = gpu
    }

    /// A 0 to 100 health figure from the three signals the core reports. It is derived here, not measured.
    public var health: Int {
        var s = 100
        s -= ["REDUCED": 30, "PAUSED": 60][level] ?? 0
        s -= ["Warn": 20, "Critical": 40][pressure] ?? 0
        s -= ["Fair": 5, "Serious": 25, "Critical": 45][thermal] ?? 0
        return max(0, min(100, s))
    }
    /// The four readings in a fixed order; a missing one is shown as unavailable, never as zero.
    public var readings: [(label: String, percent: Int?)] { [("CPU", cpu), ("RAM", ram), ("Storage", ssd), ("GPU", gpu)] }
    public var measured: Bool { [cpu, ram, ssd, gpu].contains { $0 != nil } }
    public var pressureWords: String { ["Normal": "light", "Warn": "busy", "Critical": "overloaded"][pressure] ?? pressure.lowercased() }
}

public struct Goal: Codable, Equatable, Sendable, Identifiable {
    public var id: String
    public var text: String
    public var done: Bool
}

/// The owner's goals for today: at most 12, each at most 80 characters.
public struct Goals: Equatable, Sendable {
    public static let maxCount = 12, maxLength = 80
    public var items: [Goal]
    public init(_ items: [Goal] = []) { self.items = items }
    public var doneCount: Int { items.filter(\.done).count }

    /// Adds a goal; false when the text is blank or the list is full.
    @discardableResult public mutating func add(_ text: String, id: String = UUID().uuidString) -> Bool {
        let t = String(text.trimmingCharacters(in: .whitespacesAndNewlines).prefix(Self.maxLength))
        guard !t.isEmpty, items.count < Self.maxCount else { return false }
        items.append(Goal(id: id, text: t, done: false)); return true
    }
    public mutating func toggle(_ id: String) { if let i = items.firstIndex(where: { $0.id == id }) { items[i].done.toggle() } }
    public mutating func remove(_ id: String) { items.removeAll { $0.id == id } }
}

/// `goals.json` in the support folder. A damaged file is an empty list, never a crash.
public struct GoalStore: Sendable {
    public let file: URL
    public init(supportDir: URL) { file = supportDir.appendingPathComponent("goals.json") }
    public func load() -> Goals {
        guard let d = try? Data(contentsOf: file), let items = try? JSONDecoder().decode([Goal].self, from: d) else { return Goals() }
        return Goals(Array(items.prefix(Goals.maxCount)).map { Goal(id: $0.id, text: String($0.text.prefix(Goals.maxLength)), done: $0.done) })
    }
    public func save(_ g: Goals) throws {
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(g.items).write(to: file, options: .atomic)
    }
}

public protocol HostAPI: Sendable { func host() throws -> HostView }

public struct CoreHost: HostAPI {
    private let dir: URL
    public init(dir: URL) { self.dir = dir }
    public func host() throws -> HostView {
        let c = try CoreClient.connect(dir: dir, actor: "owner")
        defer { c.close() }
        let r = try c.call("get.host", payload: [], key: "")
        guard r.status == "OK" else { throw ClientError.refused(status: r.status, message: r.message) }
        return try JSONDecoder().decode(HostView.self, from: Data(r.payload))
    }
}
