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
    /// The command beside `bundle` when there is one, else the installer's
    /// launcher when there is one. With neither, the command beside the
    /// bundle, so the window says which file it looked for.
    public static func locate(
        beside bundle: URL,
        environment: [String: String],
        home: URL,
        exists: (URL) -> Bool = { FileManager.default.isExecutableFile(atPath: $0.path) }
    ) -> URL {
        let beside = bundle.deletingLastPathComponent().appendingPathComponent("kobo")
        if exists(beside) {
            return beside
        }
        // The installer keeps its files where XDG_DATA_HOME says, or under
        // ~/.local/share. An app opened from the Finder seldom has the
        // variable, and then the default is right.
        let data = environment["XDG_DATA_HOME"].flatMap { $0.isEmpty ? nil : URL(fileURLWithPath: $0) }
            ?? home.appendingPathComponent(".local/share")
        let launcher = data.appendingPathComponent("kobo/launcher/kobo")
        return exists(launcher) ? launcher : beside
    }
}
