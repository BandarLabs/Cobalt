import AppKit
import ImageIO
import UniformTypeIdentifiers

/// Takes the pictures out of a document that is open.
///
/// A window tells of a picture in its text with one letter that stands for
/// it, and nothing of what is in it. The saved file has them all, in the
/// order they come in the text.
enum Embedded {
    /// The letter that stands for one.
    static let mark: Character = "\u{FFFC}"

    /// Writes a document's pictures into a folder and says what each is
    /// called there. One that is not a picture has no name, and keeps its
    /// place in the list so that the others keep theirs.
    static func pictures(in file: URL, into folder: URL) -> [String] {
        guard file.pathExtension.lowercased() == "rtfd",
            let text = try? NSAttributedString(
                url: file, options: [.documentType: NSAttributedString.DocumentType.rtfd],
                documentAttributes: nil)
        else { return [] }
        var names: [String] = []
        text.enumerateAttribute(.attachment, in: NSRange(location: 0, length: text.length)) {
            attachment, _, _ in
            guard let attachment = attachment as? NSTextAttachment else { return }
            let name = "picture-\(names.count).png"
            let data = attachment.fileWrapper?.regularFileContents ?? attachment.contents
            let isWritten = data.map { write($0, to: folder.appendingPathComponent(name)) } ?? false
            names.append(isWritten ? name : "")
        }
        return names
    }

    /// Written out again as one kind, whichever of the many a document can
    /// hold it was, and no larger than any reader has a use for.
    private static func write(_ data: Data, to file: URL) -> Bool {
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: 2000,
        ]
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
            let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary),
            let out = CGImageDestinationCreateWithURL(
                file as CFURL, UTType.png.identifier as CFString, 1, nil)
        else { return false }
        CGImageDestinationAddImage(out, image, nil)
        return CGImageDestinationFinalize(out)
    }
}
