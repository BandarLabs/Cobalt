import Foundation

/// The files picked for Music Stand, sorted by how each one travels: a PDF is
/// a score of its own, pictures together are the pages of one score, and a
/// chord sheet or a setlist goes as it is.
public struct ChosenMusic: Sendable {
    /// Page images, which the command draws from.
    static let pageExtensions: Set = ["png", "jpg", "jpeg"]
    /// What the app's manifest takes as a chord sheet.
    static let songExtensions: Set = ["cho", "crd", "chopro", "chordpro", "pro", "txt"]
    static let setlistExtension = "setlist"

    /// Every extension that can be chosen. The system counts a page of code
    /// or a Markdown note as plain text, the type a `.txt` file has, so a
    /// picker that goes by type alone would offer those as well.
    public static let extensions = pageExtensions.union(songExtensions).union(["pdf", setlistExtension])

    public private(set) var pdfs: [URL] = []
    public private(set) var pages: [URL] = []
    public private(set) var songs: [URL] = []
    public private(set) var setlists: [URL] = []

    public init(_ files: [URL]) {
        for file in files {
            let type = file.pathExtension.lowercased()
            if type == "pdf" {
                pdfs.append(file)
            } else if Self.songExtensions.contains(type) {
                songs.append(file)
            } else if type == Self.setlistExtension {
                setlists.append(file)
            } else if Self.pageExtensions.contains(type) {
                pages.append(file)
            }
        }
    }

    public var hasScores: Bool { !pdfs.isEmpty || !pages.isEmpty }

    /// Everything that is sent as the file it is.
    public var whole: [URL] { pdfs + songs + setlists }

    public var summary: String {
        [
            Self.count(pdfs, "PDF", "PDFs"),
            Self.count(pages, "page image", "page images"),
            Self.count(songs, "chord sheet", "chord sheets"),
            Self.count(setlists, "setlist", "setlists"),
        ]
        .compactMap { $0 }
        .joined(separator: ", ")
    }

    private static func count(_ files: [URL], _ one: String, _ many: String) -> String? {
        files.isEmpty ? nil : "\(files.count) \(files.count == 1 ? one : many)"
    }
}
