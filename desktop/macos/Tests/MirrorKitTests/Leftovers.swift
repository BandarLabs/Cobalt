import AppKit

@testable import MirrorKit

/// Folders like the ones the engine leaves, made and cleared.
enum Leftovers {
    static func kept(of kinds: [String]) -> [String] {
        let files = FileManager.default
        let folder = files.temporaryDirectory.appendingPathComponent("leftovers-\(UUID())")
        defer { try? files.removeItem(at: folder) }
        // No process has a number this high.
        let names = ["dead": "cobalt-mirror-99999999", "running": "cobalt-mirror-\(getpid())"]
        for kind in kinds {
            try? files.createDirectory(
                at: folder.appendingPathComponent(names[kind] ?? kind),
                withIntermediateDirectories: true)
        }
        Engine.clearLeftovers(in: folder)
        return kinds.filter {
            files.fileExists(atPath: folder.appendingPathComponent(names[$0] ?? $0).path)
        }.sorted()
    }
}

/// A document with two pictures in it, saved the way a word processor does.
enum Album {
    static func names() -> (read: [String], kept: Int) {
        let files = FileManager.default
        let folder = files.temporaryDirectory.appendingPathComponent("album-\(UUID())")
        defer { try? files.removeItem(at: folder) }
        try? files.createDirectory(at: folder, withIntermediateDirectories: true)
        let text = NSMutableAttributedString(string: "One\n")
        for side in [40, 60] {
            let space = CGColorSpaceCreateDeviceGray()
            let context = CGContext(
                data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
                space: space, bitmapInfo: 0)
            let picture = context?.makeImage().map { NSBitmapImageRep(cgImage: $0) }
            let wrapper = FileWrapper(
                regularFileWithContents: picture?.representation(using: .png, properties: [:]) ?? Data())
            wrapper.preferredFilename = "\(side).png"
            text.append(NSAttributedString(attachment: NSTextAttachment(fileWrapper: wrapper)))
            text.append(NSAttributedString(string: "\nMore\n"))
        }
        let file = folder.appendingPathComponent("Letter.rtfd")
        let all = NSRange(location: 0, length: text.length)
        try? text.rtfdFileWrapper(from: all, documentAttributes: [:])?
            .write(to: file, originalContentsURL: nil)
        let out = folder.appendingPathComponent("out")
        try? files.createDirectory(at: out, withIntermediateDirectories: true)
        let names = Embedded.pictures(in: file, into: out)
        return (names, (try? files.contentsOfDirectory(atPath: out.path))?.count ?? 0)
    }
}
