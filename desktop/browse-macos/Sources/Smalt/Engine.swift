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
    private var listeners: [UInt32: (News) -> Void] = [:]
    private var last: UInt32 = 0
    private let writing = DispatchQueue(label: "smalt.write")
    private static let longest = 128 << 20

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
        writing.sync { try? input.close() }
        let until = Date().addingTimeInterval(3)
        while process.isRunning, Date() < until { usleep(10_000) }
    }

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
        (process, input) = (p, i.fileHandleForWriting)
        starts += 1
        if !isPrivate, !Library.loud.all.isEmpty { send(Msg("l", 0, Library.loud.all)) }
        if !Self.leavesOutAds { send(Msg("b", 0, ["0"])) }
        tellMovement()
        let from = o.fileHandleForReading
        let reader = Thread { [weak self] in
            while let head = Self.read(4, from) {
                let size = head.reduce(0) { $0 << 8 | Int($1) }
                guard (5...Self.longest).contains(size), let body = Self.read(size, from),
                      let m = Msg(body: body) else { break }
                if m.kind == "i" {
                    if let t = Tile(m) { DispatchQueue.main.async { self?.listeners[m.tab]?(.tile(t)) } }
                } else {
                    DispatchQueue.main.async { self?.listeners[m.tab]?(.says(m)) }
                }
            }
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
    /// Straight into one piece of memory: a tile comes in a hundred parts.
    private static func read(_ size: Int, _ from: FileHandle) -> Data? {
        guard let all = malloc(size) else { return nil }
        var have = 0
        while have < size {
            let more = Darwin.read(from.fileDescriptor, all + have, size - have)
            if more < 0, errno == EINTR { continue }
            guard more > 0 else {
                free(all)
                return nil
            }
            have += more
        }
        return Data(bytesNoCopy: all, count: size, deallocator: .free)
    }
}
