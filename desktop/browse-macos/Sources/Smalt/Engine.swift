import AppKit
import VideoToolbox

/// What comes for a tab. Tiles have been unpacked on the way.
enum News {
    case says(Msg)
    case tile(Tile)
}

/// Where Smalt keeps what outlives its windows.
enum Folder {
    static let base: URL = {
        if let named = ProcessInfo.processInfo.environment["SMALT_DATA"] { return URL(fileURLWithPath: named, isDirectory: true) }
        // Tests fill the history with nonsense, which is not to become anybody's.
        if NSClassFromString("XCTestCase") != nil {
            return FileManager.default.temporaryDirectory.appendingPathComponent("smalt-tests-\(getpid())", isDirectory: true)
        }
        let all = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return all.appendingPathComponent("Smalt", isDirectory: true)
    }()
    /// One of its folders, which is there and which nobody else may look into.
    static func named(_ name: String) -> URL {
        let url = base.appendingPathComponent(name, isDirectory: true)
        try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        return url
    }
}

/// How much was read for the window that it has not come to yet. A window that is
/// behind lets the reader wait, and with it the broker and the page, instead of
/// having pictures of the page pile up. Nothing is left out: a tile may be only
/// some rows of the one before it.
final class Backlog {
    private let most: Int
    private let changes = NSCondition()
    private var waiting = 0
    private var isOver = false
    init(most: Int) { self.most = most }
    /// Returns when there is room. What is larger than all of it goes alone.
    func add(_ size: Int) {
        changes.lock()
        defer { changes.unlock() }
        while waiting > 0, waiting + size > most, !isOver { changes.wait() }
        waiting += size
    }
    func remove(_ size: Int) {
        changes.lock()
        defer { changes.unlock() }
        waiting -= size
        changes.signal()
    }
    /// From now on nobody waits.
    func end() {
        changes.lock()
        defer { changes.unlock() }
        isOver = true
        changes.broadcast()
    }
}

/// The broker process, which all tabs share. Private windows have another one,
/// which is told of no folder and so forgets everything when it ends.
final class Engine {
    static let shared = Engine(isPrivate: false)
    private static weak var hidden: Engine?
    /// The one of all private windows that are open now.
    static func ofPrivateWindows() -> Engine {
        if let hidden { return hidden }
        let new = Engine(isPrivate: true)
        hidden = new
        return new
    }

    let isPrivate: Bool
    /// Counts its processes. A new one knows nothing of the tabs there are.
    private(set) var starts = 0
    private var process: Process?
    private var input: FileHandle?
    private var backlog: Backlog?
    private var listeners: [UInt32: (News) -> Void] = [:]
    private var last: UInt32 = 0
    private let writing = DispatchQueue(label: "smalt.write")
    /// Several windows full of tiles, on the largest screens too.
    private static let mostBehind = 256 << 20

    init(isPrivate: Bool) { self.isPrivate = isPrivate }
    deinit { process?.terminate() }

    static var leavesOutAds: Bool {
        get { UserDefaults.standard.object(forKey: "leavesOutAds") as? Bool ?? true }
        set {
            UserDefaults.standard.set(newValue, forKey: "leavesOutAds")
            for e in [shared, hidden] { e?.send(Msg("b", 0, [newValue ? "1" : "0"])) }
        }
    }

    /// The Mac's own setting, for the pages that come from now on.
    private func tellMovement() {
        let less = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        send(Msg("B", 0, [less ? "1" : "0"]))
    }
    static func movementChanged() {
        for e in [shared, hidden] { e?.tellMovement() }
    }

    func newTab(_ hear: @escaping (News) -> Void) -> UInt32 {
        last += 1
        listeners[last] = hear
        return last
    }
    func close(_ tab: UInt32) {
        listeners[tab] = nil
        send(Msg("x", tab))
    }
    func clearCookies() { send(Msg("c", 0)) }
    static func forgetAll() { for e in [shared, hidden] where e?.process != nil || e === shared { e?.clearCookies() } }
    static func endAll() { for e in [shared, hidden] { e?.end() } }

    func wakes() { if process == nil { start() } }
    func send(_ m: Msg) {
        wakes()
        guard let input else { return }
        let bytes = m.bytes
        // Not on the main thread, which would stand still with the broker.
        writing.async { try? input.write(contentsOf: bytes) }
    }
    /// Lets the broker write down what is new, and waits until it has.
    func end() {
        guard let process, let input else { return }
        // This is the main thread. The broker could not listen while its reader
        // waits for that.
        backlog?.end()
        writing.sync { try? input.close() }
        let until = Date().addingTimeInterval(3)
        while process.isRunning, Date() < until { usleep(10_000) }
    }

    /// After so many seconds a tab that nobody looks at sleeps while the Mac is
    /// short of memory.
    private static let soon = "60"
    private static var isShortOfMemory = false
    /// Has tabs sleep sooner as long as the system says that memory is short.
    static let pressure: DispatchSourceMemoryPressure = {
        let s = DispatchSource.makeMemoryPressureSource(eventMask: [.normal, .warning, .critical], queue: .main)
        s.setEventHandler {
            isShortOfMemory = !s.data.contains(.normal)
            for e in [shared, hidden] where e?.process != nil { e?.send(Msg("&", 0, isShortOfMemory ? [soon] : [])) }
        }
        return s
    }()
    private func start() {
        let beside = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/browse-engine")
        let named = ProcessInfo.processInfo.environment["SMALT_ENGINE"].map(URL.init(fileURLWithPath:))
        let p = Process(), i = Pipe(), o = Pipe()
        p.executableURL = named ?? beside
        p.arguments = ["broker"] + (isPrivate ? [] : [Folder.named("Sites").path])
        (p.standardInput, p.standardOutput) = (i, o)
        var around = ProcessInfo.processInfo.environment
        // Only where the chip does it. Anything else would eat the battery.
        around["SMALT_AV1"] = VTIsHardwareDecodeSupported(kCMVideoCodecType_AV1) ? "1" : "0"
        p.environment = around
        do { try p.run() } catch {
            return tellAll("The page engine could not be started: \(error.localizedDescription)")
        }
        let backlog = Backlog(most: Self.mostBehind)
        (process, input, self.backlog) = (p, i.fileHandleForWriting, backlog)
        starts += 1
        if !isPrivate, !Library.loud.all.isEmpty { send(Msg("l", 0, Library.loud.all)) }
        if !Self.leavesOutAds { send(Msg("b", 0, ["0"])) }
        // Tabs can sleep, as they are woken here. When is for the engine to say,
        // unless the Mac is short of memory.
        send(Msg("&", 0, Self.isShortOfMemory ? [Self.soon] : []))
        if Boards.canRead { send(Msg("_", 0, ["can"])) }
        tellMovement()
        let (from, to, writing) = (o.fileHandleForReading, i.fileHandleForWriting, writing)
        let boards = Boards { m in
            let bytes = m.bytes
            writing.async { try? to.write(contentsOf: bytes) }
        }
        let reader = Thread { [weak self] in
            Self.listen(to: from, backlog, boards) { tab, news in self?.listeners[tab]?(news) }
            DispatchQueue.main.async {
                guard let self, self.process === p else { return }
                p.terminate()
                (self.process, self.input) = (nil, nil)
                self.tellAll("The page engine stopped. Reload to start it again.")
            }
        }
        reader.qualityOfService = .userInteractive
        reader.start()
    }
    private func tellAll(_ what: String) {
        for (tab, hear) in listeners { hear(.says(Msg("Z", tab, [what]))) }
    }
    /// Has the window hear all that comes, until there is no more. A thread keeps
    /// what is autoreleased on it until it ends, and a tile is when its memory
    /// is written: without a pool for each message every tile would stay.
    static func listen(to from: FileHandle, _ backlog: Backlog, _ boards: Boards? = nil, _ hear: @escaping (UInt32, News) -> Void) {
        while autoreleasepool(invoking: { next(from, backlog, boards, hear) }) {}
    }
    private static func next(_ from: FileHandle, _ backlog: Backlog, _ boards: Boards?, _ hear: @escaping (UInt32, News) -> Void) -> Bool {
        guard let (m, size) = Msg.receive(from) else { return false }
        let (news, weight): (News, Int)
        if m.kind == "_" {
            boards?.hears(m)
            return true
        }
        if m.kind == "i" {
            guard let t = Tile(m, boards) else { return true }
            (news, weight) = (.tile(t), t.bytes)
        } else {
            (news, weight) = (.says(m), size)
        }
        // Only this goes along. The message has the same picture once more, and
        // would hold as much again for as long as the window is behind.
        let tab = m.tab
        backlog.add(weight)
        DispatchQueue.main.async {
            defer { backlog.remove(weight) }
            hear(tab, news)
        }
        return true
    }
}
