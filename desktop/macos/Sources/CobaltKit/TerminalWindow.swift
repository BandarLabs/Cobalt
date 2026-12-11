import Foundation

/// A Terminal window on this Mac running one `kobo` command.
///
/// The Paperterm panel draws no terminal of its own. Terminal is the one the
/// owner already knows, with their settings and their shell, and
/// `kobo stream terminal` already shows in it everything the reader shows.
/// A `.command` file opened with Terminal runs in a window of its own and
/// needs no permission, where telling Terminal what to type by script would
/// ask the owner to let Cobalt control it.
public enum TerminalWindow {
    public struct Trouble: Error, Equatable {
        public var said: String
    }

    /// What the `.command` file holds: the command, quoted for the shell,
    /// run in place of the shell that reads it, so the window ends when the
    /// command does.
    public static func script(launcher: String, arguments: [String]) -> String {
        "#!/bin/sh\nexec " + ([launcher] + arguments).map(quoted).joined(separator: " ") + "\n"
    }

    static func quoted(_ word: String) -> String {
        "'" + word.replacingOccurrences(of: "'", with: #"'\''"#) + "'"
    }

    /// Writes the script where only this account can run it, and opens it
    /// in Terminal.
    public static func open(launcher: String, arguments: [String]) throws {
        let manager = FileManager.default
        let folder = manager.temporaryDirectory.appendingPathComponent("Cobalt", isDirectory: true)
        try manager.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appendingPathComponent("Paperterm.command")
        try Data(script(launcher: launcher, arguments: arguments).utf8).write(to: file, options: .atomic)
        try manager.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/open")
        process.arguments = ["-a", "Terminal", file.path]
        try process.run()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else {
            throw Trouble(said: "Terminal did not open.")
        }
    }
}
