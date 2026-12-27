import AppKit

/// The broker process, which all tabs share.
final class Engine {
    static let shared = Engine()
    private var process: Process?
    private var input: FileHandle?
    private var listeners: [UInt32: (Msg) -> Void] = [:]
    private var last: UInt32 = 0
    private let writing = DispatchQueue(label: "browse.write")
    private static let longest = 128 << 20

    var leavesOutAds = true { didSet { send(Msg("b", 0, [leavesOutAds ? "1" : "0"])) } }

    func newTab(_ hear: @escaping (Msg) -> Void) -> UInt32 {
        last += 1
        listeners[last] = hear
        return last
    }
    func close(_ tab: UInt32) {
        listeners[tab] = nil
        send(Msg("x", tab))
    }
    func clearCookies() { send(Msg("c", 0)) }

    func send(_ m: Msg) {
        if process == nil { start() }
        guard let input else { return }
        let bytes = m.bytes
        // Not on the main thread, which would stand still with the broker.
        writing.async { try? input.write(contentsOf: bytes) }
    }

    private func start() {
        let beside = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/browse-engine")
        let named = ProcessInfo.processInfo.environment["BROWSE_ENGINE"].map(URL.init(fileURLWithPath:))
        let p = Process(), i = Pipe(), o = Pipe()
        p.executableURL = named ?? beside
        p.arguments = ["broker"]
        (p.standardInput, p.standardOutput) = (i, o)
        do { try p.run() } catch {
            return tellAll("The page engine could not be started: \(error.localizedDescription)")
        }
        (process, input) = (p, i.fileHandleForWriting)
        if !leavesOutAds { send(Msg("b", 0, ["0"])) }
        let from = o.fileHandleForReading
        Thread.detachNewThread { [weak self] in
            while let head = Self.read(4, from) {
                let size = head.reduce(0) { $0 << 8 | Int($1) }
                guard (5...Self.longest).contains(size), let body = Self.read(size, from),
                      let m = Msg(body: body) else { break }
                DispatchQueue.main.async { self?.listeners[m.tab]?(m) }
            }
            DispatchQueue.main.async {
                guard let self, self.process === p else { return }
                p.terminate()
                (self.process, self.input) = (nil, nil)
                self.tellAll("The page engine stopped. Reload to start it again.")
            }
        }
    }
    private func tellAll(_ what: String) {
        for (tab, hear) in listeners { hear(Msg("Z", tab, [what])) }
    }
    private static func read(_ size: Int, _ from: FileHandle) -> Data? {
        var all = Data(capacity: size)
        while all.count < size {
            guard let more = try? from.read(upToCount: size - all.count), !more.isEmpty else { return nil }
            all.append(more)
        }
        return all
    }
}
