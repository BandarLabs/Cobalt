import Foundation

/// Where the window finds the kobo command it starts as its server.
///
/// The installer keeps the app beside the command, in the folder of the
/// release they came in, and puts a copy of the app in Applications so the
/// owner can find it. That copy has no command beside it. It reaches the
/// command through the installer's launcher, which runs whichever release
/// is selected, and every install and update replaces the copy with that
/// release's app, so the two are the same version.
public enum InstalledCommand {
    /// The file the installer writes the launcher's path in, under the home
    /// folder. An app opened from the Finder has none of the shell's
    /// variables, so it cannot work out an installation made under a
    /// `XDG_DATA_HOME` of the owner's choosing; this says where it is.
    public static let record = "Library/Application Support/Cobalt/kobo-launcher"

    /// The command beside `bundle` when there is one, else the launcher the
    /// installer recorded, else the launcher where the installer keeps it by
    /// default. With none of them, the command beside the bundle, so the
    /// window says which file it looked for.
    public static func locate(
        beside bundle: URL,
        environment: [String: String],
        home: URL,
        exists: (URL) -> Bool = { FileManager.default.isExecutableFile(atPath: $0.path) },
        read: (URL) -> String? = { try? String(contentsOf: $0, encoding: .utf8) }
    ) -> URL {
        let beside = bundle.deletingLastPathComponent().appendingPathComponent("kobo")
        if exists(beside) {
            return beside
        }
        return launcher(environment: environment, home: home, exists: exists, read: read) ?? beside
    }

    public struct InstalledApp: Equatable, Sendable {
        public let url: URL
        public let version: String

        public init(url: URL, version: String) {
            self.url = url
            self.version = version
        }
    }

    /// A development build can have its own command next to it. To switch
    /// back, open the selected release with its matching command.
    public static func installedApp(
        beside bundle: URL,
        environment: [String: String] = ProcessInfo.processInfo.environment,
        home: URL = FileManager.default.homeDirectoryForCurrentUser
    ) -> InstalledApp? {
        let executable: (URL) -> Bool = { FileManager.default.isExecutableFile(atPath: $0.path) }
        let read: (URL) -> String? = { try? String(contentsOf: $0, encoding: .utf8) }
        guard let launcher = launcher(environment: environment, home: home, exists: executable, read: read) else { return nil }
        let root = launcher.deletingLastPathComponent().deletingLastPathComponent()
        guard let selected = read(root.appendingPathComponent("current"))?.trimmingCharacters(in: .whitespacesAndNewlines),
              selected.wholeMatch(of: /[A-Za-z0-9][A-Za-z0-9._-]*/) != nil else { return nil }
        let host = root.appendingPathComponent("hosts").appendingPathComponent(selected)
        let app = host.appendingPathComponent("Cobalt.app", isDirectory: true)
        guard app.resolvingSymlinksInPath().path != bundle.resolvingSymlinksInPath().path,
              executable(host.appendingPathComponent("kobo")),
              executable(app.appendingPathComponent("Contents/MacOS/Cobalt")),
              Bundle(url: app)?.bundleIdentifier == "io.github.bandarlabs.cobalt",
              let version = SelfUpdate.versionOnDisk(of: app), !version.isEmpty else { return nil }
        return InstalledApp(url: app, version: version)
    }

    private static func launcher(
        environment: [String: String], home: URL, exists: (URL) -> Bool, read: (URL) -> String?
    ) -> URL? {
        if let recorded = read(home.appendingPathComponent(record))?
            .trimmingCharacters(in: .whitespacesAndNewlines),
            recorded.hasPrefix("/") {
            let launcher = URL(fileURLWithPath: recorded)
            if exists(launcher) {
                return launcher
            }
        }
        let data = environment["XDG_DATA_HOME"].flatMap { $0.isEmpty ? nil : URL(fileURLWithPath: $0) }
            ?? home.appendingPathComponent(".local/share")
        let launcher = data.appendingPathComponent("kobo/launcher/kobo")
        return exists(launcher) ? launcher : nil
    }
}
