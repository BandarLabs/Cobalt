import AppKit

/// What comes for a tab. Tiles have been unpacked on the way.
enum News {
    case says(Msg)
    case tile(Tile)
}

/// The broker process, which all tabs share.
final class Engine {
    static let shared = Engine()
    private var process: Process?
    private var input: FileHandle?
    private var listeners: [UInt32: (News) -> Void] = [:]
    private var last: UInt32 = 0
    private let writing = DispatchQueue(label: "browse.write")
    private static let longest = 128 << 20

    var leavesOutAds = true { didSet { send(Msg("b", 0, [leavesOutAds ? "1" : "0"])) } }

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
