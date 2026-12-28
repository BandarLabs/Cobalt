import CoreGraphics
import Foundation
import ImageIO
import os
import UniformTypeIdentifiers

/// The page model: a small one that is shown a picture of a page and writes
/// it out, with its formulas and tables.
///
/// It runs on this Mac in a process of its own, started when there is a page
/// for it and ended when there has been none for a while. It holds more than
/// a gigabyte while it is there, and nothing while it is not.
public final class Scribe: @unchecked Sendable {
    /// The program and the two files the model is in.
    public struct Parts: Equatable, Sendable {
        public var program: URL
        public var model: URL
        public var sight: URL
    }

    /// Where the model is kept once it has been fetched.
    public static let folder: URL = {
        if let told = ProcessInfo.processInfo.environment["COBALT_PAGE_MODEL"], !told.isEmpty {
            return URL(fileURLWithPath: told)
        }
        return FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Cobalt/Page Model")
    }()

    /// The parts, when they are all there.
    public static func parts() -> Parts? {
        let files = FileManager.default
        // The one that was checked when it was fetched, and no other there may
        // be on this Mac.
        let program = folder.appendingPathComponent("llama-server")
        let model = folder.appendingPathComponent("model.gguf")
        let sight = folder.appendingPathComponent("mmproj.gguf")
        guard files.isExecutableFile(atPath: program.path),
            files.fileExists(atPath: model.path), files.fileExists(atPath: sight.path)
        else { return nil }
        return Parts(program: program, model: model, sight: sight)
    }

    public static let shared = Scribe()

    /// What the model was taught to be asked.
    private static let ask = """
        Extract all readable content from the image in natural human reading order and output \
        the result as a single Markdown document. For charts or images, represent them using an \
        HTML image tag: <img src="images/bbox_{left}_{top}_{right}_{bottom}.jpg" />, where left, \
        top, right, bottom are bounding box coordinates scaled to [0, 1000). Format formulas as \
        LaTeX. Format tables as HTML: <table>...</table>. Transcribe all other text as standard \
        Markdown. Preserve the original text without translation or paraphrasing.
        """

    /// How long the model is kept with nothing to read.
    private static let patience = 90.0

    private let queue = DispatchQueue(label: "mirror.scribe", qos: .utility)
    private var process: Minder? {
        get { running.withLock { $0 } }
        set { running.withLock { $0 = newValue } }
    }
    private let running = OSAllocatedUnfairLock<Minder?>(uncheckedState: nil)
    private var port: UInt16 = 0
    private var key = ""
    private var ending: DispatchWorkItem?

    /// Writes out a picture of a page. Nothing when it cannot, or when `stop`
    /// says there is no longer any use for it.
    public func write(_ image: CGImage, stop: @escaping () -> Bool = { false }) -> String? {
        queue.sync {
            ending?.cancel()
            defer { rest() }
            guard !stop(), start(stop), let picture = Self.jpeg(image) else { return nil }
            let body: [String: Any] = [
                "temperature": 0, "max_tokens": 6000, "cache_prompt": false,
                "chat_template_kwargs": ["enable_thinking": false],
                // A row of dots across a form can be copied for ever. This
                // makes the same few letters over and over less likely the
                // longer they go on, and leaves anything else as it was.
                "dry_multiplier": 0.8, "dry_base": 1.75, "dry_allowed_length": 10,
                "dry_penalty_last_n": 96, "dry_sequence_breakers": ["<"],
                "messages": [
                    [
                        "role": "user",
                        "content": [
                            [
                                "type": "image_url",
                                "image_url": [
                                    "url": "data:image/jpeg;base64," + picture.base64EncodedString()
                                ],
                            ],
                            ["type": "text", "text": Self.ask],
                        ],
                    ]
                ],
            ]
            guard let said = send("/v1/chat/completions", body, wait: 120, stop: stop),
                let answer = try? JSONSerialization.jsonObject(with: said) as? [String: Any],
                let choice = (answer["choices"] as? [[String: Any]])?.first,
                choice["finish_reason"] as? String == "stop",
                let message = choice["message"] as? [String: Any]
            else { return nil }
            return message["content"] as? String
        }
    }

    /// Ends the model's process, in the middle of a page if it is in one.
    public func end() { running.withLock { $0?.end() } }

    private func rest() {
        let ending = DispatchWorkItem { [weak self] in
            self?.process?.end()
            self?.process = nil
        }
        self.ending = ending
        queue.asyncAfter(deadline: .now() + Self.patience, execute: ending)
    }

    // MARK: The process

    private func start(_ stop: () -> Bool) -> Bool {
        if let process, process.isRunning { return true }
        guard let parts = Self.parts(), let port = Self.freePort() else { return false }
        self.port = port
        // Any program on this Mac could ask it something. Only this one has
        // the word that makes it answer.
        key = UUID().uuidString
        let arguments = [
            "-m", parts.model.path, "--mmproj", parts.sight.path, "--host", "127.0.0.1",
            "--port", String(port), "-c", "12288", "-np", "1", "-ngl", "99", "--jinja",
            "--reasoning-budget", "0", "--image-max-tokens", "2600", "--cache-ram", "0",
            "--no-webui", "--no-slots", "--offline",
        ]
        let process = Minder(
            parts.program, arguments,
            environment: ["LLAMA_API_KEY": key, "HOME": NSHomeDirectory()])
        guard process.run() else { return false }
        self.process = process
        let began = Date()
        while process.isRunning, Date().timeIntervalSince(began) < 30, !stop() {
            if send("/health", nil, wait: 1, stop: stop) != nil { return true }
            Thread.sleep(forTimeInterval: 0.1)
        }
        process.end()
        self.process = nil
        return false
    }

    private func send(
        _ path: String, _ body: [String: Any]?, wait: Double, stop: () -> Bool
    ) -> Data? {
        guard let url = URL(string: "http://127.0.0.1:\(port)\(path)") else { return nil }
        var request = URLRequest(url: url, timeoutInterval: wait)
        request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        if let body {
            request.httpMethod = "POST"
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = try? JSONSerialization.data(withJSONObject: body)
        }
        let done = DispatchSemaphore(value: 0)
        let answer = Answer()
        let task = URLSession.shared.dataTask(with: request) { data, response, _ in
            if (response as? HTTPURLResponse)?.statusCode == 200 { answer.data = data }
            done.signal()
        }
        task.resume()
        while done.wait(timeout: .now() + 0.2) == .timedOut {
            if stop() { task.cancel() }
        }
        return answer.data
    }

    private final class Answer: @unchecked Sendable { var data: Data? }

    private static func freePort() -> UInt16? {
        let socket = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard socket >= 0 else { return nil }
        defer { close(socket) }
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        return withUnsafeMutablePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                guard bind(socket, $0, length) == 0, getsockname(socket, $0, &length) == 0
                else { return nil }
                return UInt16(bigEndian: pointer.pointee.sin_port)
            }
        }
    }

    private static func jpeg(_ image: CGImage) -> Data? {
        let data = NSMutableData()
        guard
            let to = CGImageDestinationCreateWithData(
                data, UTType.jpeg.identifier as CFString, 1, nil)
        else { return nil }
        CGImageDestinationAddImage(
            to, image, [kCGImageDestinationLossyCompressionQuality: 0.88] as CFDictionary)
        return CGImageDestinationFinalize(to) ? data as Data : nil
    }
}
