import Combine
import Foundation

public struct ToolTarget: Hashable, Sendable {
    public let app: PanelApp
    public let reader: String
    public init(app: PanelApp, reader: String) {
        self.app = app
        self.reader = reader
    }
}

public struct SidekickStatus: Decodable, Sendable {
    public let running: Bool
    public let watching: Bool?
    public let managed: Bool
    /// Absent from an older `kobo`, which neither pairs Browse by default
    /// nor says what rendering needs.
    public let browse: Browse?

    /// Whether Browse renders web pages through this Mac, and the programs
    /// it renders with, each nil when it was not found.
    public struct Browse: Decodable, Sendable {
        public let on: Bool
        public let node: String?
        public let chromium: String?

        /// What rendering still needs on this Mac, in a few words, or nil
        /// when nothing is missing or rendering is off.
        public var needs: String? {
            guard on else { return nil }
            switch (node == nil, chromium == nil) {
            case (true, true): return "Needs Node.js and Google Chrome"
            case (true, false): return "Needs Node.js"
            case (false, true): return "Needs Google Chrome"
            case (false, false): return nil
            }
        }
    }
}

struct SidekickReply: Decodable, Sendable {
    enum Decision: String, Decodable { case allow, deny, pass }
    let decision: Decision

    var message: String {
        get throws {
            switch decision {
            case .allow: "Your Kobo answered Allow."
            case .deny: "Your Kobo answered Deny."
            case .pass: throw ToolError("No decision came back. Open Sidekick and choose Allow or Deny to check the connection.")
            }
        }
    }
}

public struct DeckLayout: Decodable, Sendable {
    public struct Page: Decodable, Sendable, Identifiable {
        public var id: String { name }
        public let name: String
        public let keys: [Pad]
    }
    public struct Pad: Decodable, Sendable {
        public let label: String
        public let detail: String
        public let icon: String?
        public let run: String
        public let confirm: Bool
    }
    public let pages: [Page]
}

public struct PuzzleSizes: Decodable, Sendable {
    public let sizes: [Int]
    public let grids: [[Bool]]
}

private struct Envelope<Value: Decodable>: Decodable {
    let version: Int
    let command: String
    let data: Value
}

public struct ToolError: LocalizedError {
    public let errorDescription: String?
    public init(_ text: String) { errorDescription = text }
}

/// Serialize cancellation with launch so a quick Cancel cannot miss a child.
/// A private process group includes the OCR helper started by kobo convert.
public final class CommandLifetime: @unchecked Sendable {
    private let lock = NSLock()
    private var child: Process?
    private var stopped = false
    private var temporary: URL?

    public init() {}

    public func start(_ process: Process, temporaryFolder: URL? = nil) throws {
        try lock.withLock {
            guard !stopped else { throw CancellationError() }
            try process.run()
            child = process
            temporary = temporaryFolder
        }
    }

    public func finish() throws {
        try lock.withLock {
            child = nil
            temporary = nil
            if stopped { throw CancellationError() }
        }
    }

    public func cancel() {
        let folder = lock.withLock { () -> URL? in
            stopped = true
            if let child, child.isRunning {
                let pid = child.processIdentifier
                if pid > 1 && getpgid(pid) == pid { kill(-pid, SIGTERM) }
                else { child.terminate() }
            }
            return temporary
        }
        if let folder { try? FileManager.default.removeItem(at: folder) }
    }
}

/// A native tool can use a user-selected file directly. No shell or
/// browser endpoint receives a path, Deck action or account password.
public struct ToolCommand: Sendable {
    public let arguments: [String]
    private let directory: URL?
    private let input: Data?

    public init(_ words: [String], reader: String? = nil, in directory: URL? = nil, input: Data? = nil) {
        arguments = words + (reader.map { ["--reader", $0] } ?? [])
        self.directory = directory
        self.input = input
    }

    public static var installed: URL {
        let env = ProcessInfo.processInfo.environment
        return env["COBALT_UI_KOBO"].map { URL(fileURLWithPath: $0) }
            ?? InstalledCommand.locate(beside: Bundle.main.bundleURL, environment: env,
                                       home: FileManager.default.homeDirectoryForCurrentUser)
    }

    public static func decode<T: Decodable>(_ data: Data, for command: String) throws -> T {
        guard let value = try? JSONDecoder().decode(Envelope<T>.self, from: data),
              value.command == command, value.version == 1 else {
            throw ToolError("Cobalt couldn’t read the result. Check for updates on this Mac.")
        }
        return value.data
    }

    public func run(at executable: URL = installed, timeout: Duration = .seconds(600)) async throws -> Data {
        try await run(at: executable, process: Process(), timeout: timeout)
    }

    fileprivate func run(at executable: URL, process task: Process, timeout: Duration = .seconds(600)) async throws -> Data {
        let lifetime = CommandLifetime()
        let timer = Task {
            try await Task.sleep(for: timeout)
            lifetime.cancel()
        }
        defer { timer.cancel() }
        return try await withTaskCancellationHandler {
            do {
                return try await execute(executable, task, lifetime)
            } catch is CancellationError {
                try Task.checkCancellation()
                throw ToolError("The command timed out. Check the reader and try again.")
            }
        } onCancel: {
            lifetime.cancel()
        }
    }

    private func execute(_ executable: URL, _ task: Process, _ lifetime: CommandLifetime) async throws -> Data {
        try await Task.detached(priority: .userInitiated) {
            let invalid = arguments.indices.contains { index in
                arguments[index].isEmpty && !(index > 0 && arguments.starts(with: ["deck", "set"]) && arguments[index - 1] == "--detail")
            }
            guard !invalid, !arguments.contains(where: { $0.utf8.contains(0) }) else {
                throw ToolError("Fill in the required fields before continuing.")
            }
            task.executableURL = executable
            task.arguments = arguments
            task.currentDirectoryURL = directory
            let output = Pipe(), errors = Pipe()
            task.standardOutput = output
            task.standardError = errors
            let pipe = Pipe()
            task.standardInput = input == nil ? FileHandle.nullDevice : pipe.fileHandleForReading
            do { try lifetime.start(task) } catch is CancellationError { throw CancellationError() } catch {
                throw ToolError("Couldn’t start the Kobo command. Check your Cobalt installation.")
            }
            let log = Task.detached { errors.fileHandleForReading.readDataToEndOfFile() }
            if let input {
                try? pipe.fileHandleForReading.close()
                let writer = pipe.fileHandleForWriting
                _ = fcntl(writer.fileDescriptor, F_SETNOSIGPIPE, 1)
                try? writer.write(contentsOf: input)
                try? writer.close()
            }
            let result = output.fileHandleForReading.readDataToEndOfFile()
            task.waitUntilExit()
            let problem = await log.value
            try lifetime.finish()
            guard task.terminationStatus == 0 else {
                if input != nil {
                    let item = arguments.first == "secret" ? "key" : "sign-in"
                    throw ToolError("Couldn’t save the \(item). Check the details and your Kobo’s connection.")
                }
                if arguments.starts(with: ["sidekick", "init"]) {
                    throw ToolError("Pairing didn’t finish. Wake your Kobo, open Cobalt and check that both devices are on the same network.")
                }
                let detail = String(decoding: problem, as: UTF8.self)
                    .trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: "kobo: ", with: "")
                throw ToolError(detail.isEmpty ? "The operation didn’t finish. Try again." : String(detail.prefix(600)))
            }
            return result
        }.value
    }
}

/// Keep a job alive when the selection changes. Its result always belongs
/// to the original app and reader, even if a different Kobo is now selected.
@MainActor
public final class ToolSession: ObservableObject {
    public struct Result {
        public var message: String
        public var failed: Bool
        public var file: URL?
    }

    @Published public private(set) var active: ToolTarget?
    @Published public private(set) var progress = ""
    @Published public private(set) var results: [ToolTarget: Result] = [:]
    public var quitQuestion: QuitQuestion? {
        guard let active else { return nil }
        return QuitQuestion(title: "\(active.app.title) is still working.",
                            detail: "Keep Cobalt open to see the result.", stay: "Keep Open", leave: "Quit")
    }

    public init() {}

    // Keep a sync tied to the chosen reader and folder even if the owner
    // switches panels. Automatic transfers stop when Cobalt closes.
    @Published public private(set) var draftFolders: [String: URL] = [:]
    @Published public private(set) var draftStatus: [String: String] = [:]
    @Published public private(set) var syncingDrafts: Set<String> = []
    @Published public private(set) var automaticDrafts: Set<String> = []
    private var draftTimers: [String: Task<Void, Never>] = [:]

    public func chooseDraftFolder(_ folder: URL, reader: String) {
        guard !reader.isEmpty, !syncingDrafts.contains(reader) else { return }
        setAutomaticDrafts(false, reader: reader)
        draftFolders[reader] = folder
        draftStatus[reader] = nil
    }

    public func setAutomaticDrafts(_ enabled: Bool, reader: String) {
        draftTimers.removeValue(forKey: reader)?.cancel()
        automaticDrafts.remove(reader)
        guard enabled, draftFolders[reader] != nil else { return }
        automaticDrafts.insert(reader)
        draftTimers[reader] = Task { [weak self] in
            while !Task.isCancelled, self != nil {
                await self?.syncDrafts(reader: reader)
                do { try await Task.sleep(for: .seconds(60)) } catch { break }
            }
        }
    }

    public func syncDrafts(reader: String, executable: URL = ToolCommand.installed) async {
        guard let folder = draftFolders[reader], syncingDrafts.insert(reader).inserted else { return }
        defer { syncingDrafts.remove(reader) }
        do {
            let data = try await ToolCommand(["draft", "sync", "--out", folder.path], reader: reader)
                .run(at: executable, timeout: .seconds(150))
            let result = String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            draftStatus[reader] = result
        } catch is CancellationError {
            draftStatus[reader] = "Sync stopped. Earlier copies are safe."
        } catch {
            draftStatus[reader] = error.localizedDescription
        }
    }

    // Only a sample question can be cancelled. Interrupting a transfer or
    // a pairing command could leave a reader partway through a change.
    @Published private var pendingTest: Process?
    @Published private var stoppingTest = false
    public var canStopWaiting: Bool { pendingTest != nil && !stoppingTest }

    public func testSidekick(_ target: ToolTarget) {
        guard active == nil else { return }
        let sample = Process()
        pendingTest = sample
        perform(target, "Answer the test question in Sidekick…") {
            defer { self.pendingTest = nil; self.stoppingTest = false }
            guard !self.stoppingTest else { return ("Stopped waiting for a reply.", nil) }
            do {
                let data = try await ToolCommand(["sidekick", "test", "--json"]).run(at: ToolCommand.installed, process: sample)
                let reply: SidekickReply = try ToolCommand.decode(data, for: "sidekick test")
                return (try reply.message, nil)
            } catch {
                guard !self.stoppingTest else { return ("Stopped waiting for a reply.", nil) }
                throw error
            }
        }
    }

    public func stopWaiting() {
        guard let process = pendingTest else { return }
        stoppingTest = true
        Task {
            // The click can arrive before Process.run has spawned the child.
            while pendingTest === process {
                if process.isRunning {
                    process.terminate()
                    return
                }
                try? await Task.sleep(for: .milliseconds(25))
            }
        }
    }

    public func clear(_ target: ToolTarget) { results[target] = nil }

    public func perform(_ target: ToolTarget, _ progress: String,
                        action: @escaping @MainActor () async throws -> (String, URL?)) {
        guard active == nil else { return }
        active = target
        self.progress = progress
        clear(target)
        Task {
            defer { active = nil }
            do {
                let (message, file) = try await action()
                results[target] = Result(message: message, failed: false, file: file)
            } catch {
                results[target] = Result(message: error.localizedDescription, failed: true)
            }
        }
    }
}

public struct PadDraft: Identifiable {
    public let id = UUID()
    public let number: Int
    public let newPage: Bool
    public var page, label, detail, icon, kind, value: String
    public var confirm: Bool

    public init(page: String, number: Int, key: DeckLayout.Pad?) {
        self.page = page
        newPage = page.isEmpty
        self.number = number
        label = key?.label ?? ""
        detail = key?.detail ?? ""
        icon = key?.icon ?? "default"
        kind = key == nil ? "launch" : "run"
        value = key?.run ?? ""
        // Recognize only the simple forms produced by deck set. Leave
        // compound commands untouched, including their original quoting.
        if value.hasPrefix("open -a ") {
            let app = String(value.dropFirst(8))
            if app.range(of: #"^[a-zA-Z0-9_.-]+$"#, options: .regularExpression) != nil {
                kind = "launch"
                value = app
            } else if app.first == "'", app.last == "'", !app.dropFirst().dropLast().contains("'") {
                kind = "launch"
                value = String(app.dropFirst().dropLast())
            }
        } else if value.hasPrefix("open 'https://") || value.hasPrefix("open 'http://") {
            let url = value.dropFirst(6)
            if url.last == "'", !url.dropLast().contains("'") {
                kind = "url"
                value = String(url.dropLast())
            }
        }
        confirm = key?.confirm ?? true
    }

    public var valid: Bool {
        (1...15).contains(number) && page.unicodeScalars.count <= 24 && label.unicodeScalars.count <= 16
            && detail.unicodeScalars.count <= 40 && [page, label, value].allSatisfy { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
            && ["launch", "url", "run"].contains(kind)
            && (kind != "url" || ((value.hasPrefix("https://") || value.hasPrefix("http://")) && URL(string: value)?.host != nil))
    }

    public var arguments: [String] {
        ["deck", "set", String(number), "--page", page, "--label", label] +
        ["--detail", detail, "--icon", icon] + ["--" + kind, value, confirm ? "--confirm" : "--no-confirm"]
    }
}

public enum StashAction: Sendable {
    case preview, sync, push

    public func command(folder: URL, reader: String) -> ToolCommand {
        var words = ["stash", self == .push ? "push" : "sync", folder.path]
        if self == .preview { words.append("--dry-run") }
        return ToolCommand(words, reader: reader)
    }
}
