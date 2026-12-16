import CobaltKit
import SwiftUI

/// Keep the file for the lifetime of its preview and any upload in flight.
private final class ConvertedBook: Sendable {
    let url: URL
    let preview: String

    init(file: URL, command: URL) throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false,
                                               attributes: [.posixPermissions: 0o700])
        url = folder.appendingPathComponent(file.deletingPathExtension().lastPathComponent).appendingPathExtension("epub")
        do {
            let process = Process()
            let pipe = Pipe()
            process.executableURL = command
            process.arguments = ["convert", file.path, "--out", url.path]
            process.standardOutput = pipe
            process.standardError = pipe
            try process.run()
            let message = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            process.waitUntilExit()
            guard process.terminationStatus == 0 else {
                throw NSError(domain: "Cobalt", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
            }
            preview = message
        } catch {
            try? FileManager.default.removeItem(at: folder)
            throw error
        }
    }

    deinit { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
}

struct PDFChoice: View {
    @EnvironmentObject private var store: Companion
    let file: URL
    @State private var book: ConvertedBook?
    @State private var converting = false
    @State private var problem = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(file.lastPathComponent).font(.headline).lineLimit(2)
            if let book {
                Text("EPUB preview").font(.subheadline.bold())
                Text(book.preview).font(.system(.body, design: .serif)).lineLimit(7)
            } else if converting {
                ProgressView("Preparing text and checking scanned pages…").controlSize(.small)
            } else {
                Text(problem.isEmpty
                     ? "PDF keeps the original layout. EPUB lets you resize text. Scanned pages use text recognition on this Mac."
                     : problem).foregroundStyle(.secondary)
            }
            HStack {
                Button("Cancel", role: .cancel) { store.cancelFile() }
                Spacer()
                Button("Send PDF") { Task { await store.offer(file: file, original: true) } }
                if let book {
                    Button("Send EPUB") {
                        Task {
                            await store.offer(file: book.url)
                            withExtendedLifetime(book) {}
                        }
                    }.buttonStyle(.borderedProminent)
                } else if !converting {
                    Button("Convert to EPUB") { converting = true }
                }
            }
        }
        .task(id: converting) {
            guard converting else { return }
            let env = ProcessInfo.processInfo.environment
            let command = env["COBALT_UI_KOBO"].map { URL(fileURLWithPath: $0) }
                ?? InstalledCommand.locate(beside: Bundle.main.bundleURL, environment: env,
                                           home: FileManager.default.homeDirectoryForCurrentUser)
            do {
                let result = try await Task.detached(priority: .userInitiated) { [file] in
                    try ConvertedBook(file: file, command: command)
                }.value
                guard !Task.isCancelled else { return }
                book = result
            } catch {
                problem = error.localizedDescription
            }
            converting = false
        }
    }
}
