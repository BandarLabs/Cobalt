import CobaltKit
import SwiftUI

/// Keep the file for the lifetime of its preview and any upload in flight.
private final class ConvertedBook: Sendable {
    let url: URL
    let preview: String

    init(file: URL, command: URL, lifetime: CommandLifetime) throws {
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
            process.environment = ProcessInfo.processInfo.environment.merging(["TMPDIR": folder.path]) { _, new in new }
            try lifetime.start(process, temporaryFolder: folder)
            let message = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            process.waitUntilExit()
            try lifetime.finish()
            guard process.terminationStatus == 0 else {
                throw NSError(domain: "Cobalt", code: 1, userInfo: [NSLocalizedDescriptionKey: message.replacingOccurrences(of: "^kobo: ", with: "", options: .regularExpression).trimmingCharacters(in: .whitespacesAndNewlines)])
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
                Text("EPUB preview".cobaltText).font(.subheadline.bold())
                Text(book.preview).font(.system(.body, design: .serif)).lineLimit(7)
            } else if converting {
                ProgressView("Preparing text and checking scanned pages…".cobaltText).controlSize(.small)
            } else {
                Text(problem.isEmpty
                     ? "PDF keeps the original layout. EPUB lets you resize text. Scanned pages use text recognition on this Mac.".cobaltText
                     : problem).foregroundStyle(.secondary)
            }
            HStack {
                Button("Cancel".cobaltText, role: .cancel) { store.cancelFile() }
                Spacer()
                Button("Send PDF".cobaltText) { store.pdfConversion?.cancel(); Task { await store.offer(file: file, original: true) } }
                if let book {
                    Button("Send EPUB".cobaltText) {
                        Task {
                            await store.offer(file: book.url)
                            withExtendedLifetime(book) {}
                        }
                    }.buttonStyle(.borderedProminent)
                } else if !converting {
                    Button("Convert to EPUB".cobaltText) { converting = true }
                }
            }
        }
        .task(id: converting) {
            guard converting else { return }
            let lifetime = CommandLifetime()
            store.pdfConversion = lifetime
            defer {
                if store.pdfConversion === lifetime { store.pdfConversion = nil }
                converting = false
            }
            let env = ProcessInfo.processInfo.environment
            let command = env["COBALT_UI_KOBO"].map { URL(fileURLWithPath: $0) }
                ?? InstalledCommand.locate(beside: Bundle.main.bundleURL, environment: env,
                                           home: FileManager.default.homeDirectoryForCurrentUser)
            do {
                let result = try await withTaskCancellationHandler {
                    try await Task.detached(priority: .userInitiated) { [file] in
                        try ConvertedBook(file: file, command: command, lifetime: lifetime)
                    }.value
                } onCancel: {
                    lifetime.cancel()
                }
                guard !Task.isCancelled else { return }
                book = result
            } catch is CancellationError { return } catch {
                problem = error.localizedDescription
            }
        }
    }
}
