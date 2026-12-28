import Foundation

@testable import MirrorKit

/// Programs run by a minder, and what became of them.
enum Minding {
    enum End { case toldTo, lineCut, byItself }

    /// Starts a program that would run for a minute, ends it in one of the
    /// ways it can end, and says whether it and its minder are both gone.
    static func isGone(after end: End) -> Bool {
        let files = FileManager.default
        let note = files.temporaryDirectory.appendingPathComponent("minding-\(UUID())")
        defer { try? files.removeItem(at: note) }
        let seconds = end == .byItself ? "0" : "60"
        let minder = Minder(
            URL(fileURLWithPath: "/bin/sh"),
            ["-c", "echo $$ > \"$0\"; exec /bin/sleep $1", note.path, seconds], environment: [:])
        guard minder.run() else { return false }
        guard let pid = waited({ pid(in: note) }) else { return false }
        switch end {
        case .toldTo: minder.end()
        case .lineCut: minder.letGo()
        case .byItself: break
        }
        return waited { !minder.isRunning && kill(pid, 0) != 0 ? true : nil } ?? false
    }

    private static func pid(in note: URL) -> pid_t? {
        guard let text = try? String(contentsOf: note, encoding: .utf8), text.hasSuffix("\n") else {
            return nil
        }
        return pid_t(text.dropLast())
    }

    private static func waited<Value>(_ look: () -> Value?) -> Value? {
        for _ in 0..<100 {
            if let found = look() { return found }
            usleep(50_000)
        }
        return nil
    }
}
