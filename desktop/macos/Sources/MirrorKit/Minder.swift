import Foundation

/// Runs a program that must not outlive this one.
///
/// Ending it on the way out is not enough. An application that crashes or is
/// forced to quit has no way out, and a model left behind holds its memory
/// until the Mac is restarted, with nothing on the screen to say so. So a
/// shell stands between the two, holding the end of a pipe. However this
/// program goes, the pipe closes, and the shell ends the other one.
final class Minder: @unchecked Sendable {
    private let process = Process()
    private let line = Pipe()

    /// The reader of the pipe is stopped once the program has ended, because
    /// a number that is free again may be given to somebody else's program.
    private static let script = """
        exec 3<&0
        "$0" "$@" </dev/null 3<&- &
        child=$!
        trap 'kill $child' TERM
        { /bin/cat <&3 >/dev/null; kill $child; } 2>/dev/null &
        reader=$!
        exec 3<&-
        wait $child
        kill $reader 2>/dev/null
        """

    init(_ program: URL, _ arguments: [String], environment: [String: String]) {
        process.executableURL = URL(fileURLWithPath: "/bin/sh")
        process.arguments = ["-c", Self.script, program.path] + arguments
        process.environment = environment
        process.standardInput = line
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        process.qualityOfService = .userInitiated
    }

    /// Whether it could be started.
    func run() -> Bool { (try? process.run()) != nil }

    var isRunning: Bool { process.isRunning }

    func end() { if process.isRunning { process.terminate() } }

    /// Lets go of the pipe, as the end of this program does.
    func letGo() { try? line.fileHandleForWriting.close() }
}
