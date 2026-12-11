import Foundation

/// Where the picture of Cobalt's launcher is, for the reader drawn on the
/// Reader page.
///
/// The picture is the capture the project's site publishes, kept in one
/// place so the window and the site cannot show two launchers. The build
/// script copies it into the bundle beside the reader's book face. A build
/// run from the package has no bundle and finds it where the repository
/// keeps it, which is what lets the states drawn to files show it too.
public enum LauncherPicture {
    /// The file's name, in the bundle's resources and among the site's
    /// pictures alike.
    public static let name = "launcher.png"

    /// The picture's file: the bundle's copy first, then the repository's.
    /// None when neither is there, and the reader is then drawn with an
    /// empty screen rather than a made-up one.
    public static func url(resources: URL? = Bundle.main.resourceURL) -> URL? {
        let bundled = resources?.appendingPathComponent(name)
        // desktop/macos/Sources/CobaltKit/LauncherPicture.swift, five steps
        // below the repository this file was compiled in.
        var repository = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { repository.deleteLastPathComponent() }
        let source = repository.appendingPathComponent("docs/media/site/apps/\(name)")
        return [bundled, source].compactMap { $0 }.first { FileManager.default.fileExists(atPath: $0.path) }
    }
}
