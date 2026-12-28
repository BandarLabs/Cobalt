import Foundation

/// The `kobo mirror feed` this hands pages to, one JSON object on a line.
///
/// Making the book, fetching its pictures and talking to the reader are the
/// command's work, as they are for everything else the Mac app does. This
/// only says what is in front.
public final class Feed {
    public struct Section {
        var id: String
        var title: String
        var source: String
        var area: CGRect
    }

    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private var rest = Data()
    private let queue = DispatchQueue(label: "mirror.feed")

    /// Called with each thing the command says, on a queue of its own.
    public init(command: URL, heard: @escaping ([String: Any]) -> Void) throws {
        process.executableURL = command
        process.arguments = ["mirror", "feed"]
        process.standardInput = input
        process.standardOutput = output
        output.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            guard let self else { return }
            if data.isEmpty {
                handle.readabilityHandler = nil
                heard(["say": "ended"])
                return
            }
            self.rest.append(data)
            while let end = self.rest.firstIndex(of: 0x0A) {
                let line = self.rest[self.rest.startIndex..<end]
                self.rest.removeSubrange(self.rest.startIndex...end)
                if let said = try? JSONSerialization.jsonObject(with: line) as? [String: Any] {
                    heard(said)
                }
            }
        }
        try process.run()
    }

    public func stop() {
        try? input.fileHandleForWriting.close()
        process.waitUntilExit()
    }

    func book(
        key: String, title: String, source: String, address: String, html: String,
        seen: [String] = [], place: String, folder: URL? = nil
    ) {
        say([
            "do": "page", "kind": "book", "key": key, "title": title, "source": source,
            "address": address, "html": html, "seen": seen, "place": place, "folder": folder?.path ?? "",
        ])
    }

    func picture(kind: String, key: String, title: String, file: URL, sections: [Section]) {
        say([
            "do": "page", "kind": kind, "key": key, "title": title, "file": file.path,
            "sections": sections.map { section in
                [
                    "id": section.id, "title": section.title, "source": section.source,
                    "left": Int(section.area.minX), "top": Int(section.area.minY),
                    "width": Int(section.area.width), "height": Int(section.area.height),
                ] as [String: Any]
            },
        ])
    }

    func place(key: String, words: String) {
        say(["do": "place", "key": key, "place": words])
    }

    /// Has something said at the foot of the page on the reader.
    func tell(_ word: String) { say(["do": "say", "word": word]) }

    func clear() { say(["do": "clear"]) }

    private func say(_ object: [String: Any]) {
        queue.async { [input] in
            guard var line = try? JSONSerialization.data(withJSONObject: object) else { return }
            line.append(0x0A)
            try? input.fileHandleForWriting.write(contentsOf: line)
        }
    }
}
