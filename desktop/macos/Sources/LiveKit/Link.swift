import AppKit

enum Tool: String, CaseIterable, Identifiable {
    case keyboard = "Keyboard", organ = "Organ", window = "Window", extended = "Extend Desktop"
    var id: Self { self }
    var display: Bool { self == .window || self == .extended }
    var command: String { display ? "display" : self == .organ ? "organ" : "keyboard" }
}

@MainActor
final class Link: ObservableObject {
    let command: URL
    init(command: URL) { self.command = command }
    @Published var tool = Tool.keyboard
    @Published var usb = true
    @Published var sound = true
    @Published var readers: [String] = []
    @Published var nickname = ""
    @Published var windows: [Source] = []
    @Published var selected: CGWindowID?
    @Published var status = "On the Kobo, turn on Settings → About → Live tools."
    @Published private(set) var running = false
    @Published private(set) var ready = false
    @Published private(set) var frozen = false
    private let writes = DispatchQueue(label: "Cobalt.Live.write")
    private var session: Process?
    private var sink: FileHandle?
    private var instrument: Instrument?
    private var capture: Task<Void, Never>?
    private var heartbeat: Task<Void, Never>?
    private var waiting = false
    private var generation = UUID()
    private var pending = 0

    func list() async {
        guard #available(macOS 14, *) else { status = "Window sharing needs macOS 14 or newer."; return }
        do {
            windows = try await Share.sources()
            selected = nil
        } catch { status = error.localizedDescription }
    }

    func start() {
        guard !running else { return }
        let child = Process()
        child.executableURL = command
        var args = ["live", usb ? "usb" : "network"]
        if !nickname.isEmpty { args += ["--reader", nickname] }
        child.arguments = args
        let input = Pipe(), output = Pipe()
        child.standardInput = input
        child.standardOutput = output
        child.standardError = FileHandle.standardError
        do { try child.run() } catch { status = error.localizedDescription; return }
        session = child
        sink = input.fileHandleForWriting
        running = true
        status = "Connecting…"
        let id = generation
        Task { [weak self] in
            do {
                for try await line in output.fileHandleForReading.bytes.lines {
                    guard let self, self.generation == id else { return }
                    try self.receive(line)
                }
                guard let self, self.generation == id else { return }
                self.stop(self.ready ? "Disconnected." : "Check the reader name, connection and Live tools switch.")
            } catch {
                if self?.generation == id { self?.stop(error.localizedDescription) }
            }
        }
        heartbeat = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(3))
                guard self?.generation == id else { return }
                if self?.ready == true { self?.send("ping") }
            }
        }
    }

    func stop(_ reason: String = "Disconnected.") {
        generation = UUID()
        capture?.cancel()
        heartbeat?.cancel()
        capture = nil
        heartbeat = nil
        instrument = nil
        if let file = sink { writes.async { try? file.close() } }
        if let child = session {
            DispatchQueue.global().asyncAfter(deadline: .now() + 2) { if child.isRunning { child.terminate() } }
        }
        sink = nil
        session = nil
        running = false
        ready = false
        frozen = false
        waiting = false
        pending = 0
        status = reason
    }

    private func receive(_ line: String) throws {
        if let panel = Panel(line), !ready {
            if tool == .organ { instrument = try Instrument(network: !usb, monitor: sound) }
            send(tool.command)
            ready = true
            status = tool == .keyboard ? "Only typing in the box goes to your Kobo."
                : tool == .organ ? "Turn your Kobo sideways to play." : "Preparing the display…"
            if tool.display {
                guard #available(macOS 14, *) else { stop("Display sharing needs macOS 14 or newer."); return }
                share(panel)
            }
        } else if line.hasPrefix("midi ") {
            instrument?.receive(line)
        } else {
            switch line {
            case "key": pending = max(0, pending - 1)
            case "frame": waiting = false
            case "saved": frozen = true; status = "Saved on your reader in Frozen. You can disconnect."
            case "resume": frozen = false; status = "Sharing live."
            case "empty": status = "Wait for the first picture before freezing."
            case "failed": status = "Couldn’t save the picture. Check free space on the reader."
            case "closed": stop()
            default: break
            }
        }
    }

    @available(macOS 14, *)
    private func share(_ panel: Panel) {
        let id = generation
        let window = tool == .window ? selected : nil
        guard tool != .window || window != nil else { stop("Choose a window first."); return }
        capture = Task {
            let stream = Share()
            do {
                try await stream.start(panel: panel, window: window)
                guard generation == id else { return }
                status = window == nil ? "Drag a window to the Kobo desktop." : "Sharing the chosen window."
                while generation == id {
                    if !frozen && !waiting, let frame = try await stream.capture(panel: panel),
                       generation == id, !frozen {
                        waiting = true
                        var message = Data("frame \(frame.count)\n".utf8)
                        message.append(frame)
                        write(message)
                    }
                    try await Task.sleep(for: .milliseconds(200))
                }
            } catch {
                if generation == id { stop(error.localizedDescription) }
            }
        }
    }

    func freeze() {
        if frozen { frozen = false; status = "Sharing live."; send("resume") }
        else { send("freeze") }
    }

    func type(_ command: String) {
        guard ready && tool == .keyboard else { return }
        if pending >= 128 { stop("The reader fell behind. Check the last text on your Kobo."); return }
        pending += 1
        send(command)
    }

    private func send(_ line: String) { write(Data((line + "\n").utf8)) }

    private func write(_ data: Data) {
        guard let sink else { return }
        let id = generation
        writes.async {
            do { try sink.write(contentsOf: data) }
            catch {
                Task { @MainActor [weak self] in
                    if self?.generation == id { self?.stop("The connection closed.") }
                }
            }
        }
    }
}
