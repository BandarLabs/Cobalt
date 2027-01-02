import Foundation

/// Where the server is and the secret that lets this app talk to it.
public struct Session: Equatable, Sendable {
    public var address: URL
    public var token: String
    /// The version the kobo command gave when it handed the session over.
    public var kobo: String?

    public init(address: URL, token: String, kobo: String? = nil) {
        self.address = address
        self.token = token
        self.kobo = kobo
    }
}

/// How long each sort of request is given before the app stops waiting.
///
/// Nothing in the window may wait for ever, so every request has one of
/// these. The server answers a question in well under a second; ten is
/// already a server in trouble. The catalog is fetched from the network by
/// the server and is allowed the best part of a minute there, so the app
/// allows a little more than that. A file goes at whatever speed the disk
/// and the loopback allow, so an upload is timed by silence, not by length.
public struct Patience: Equatable, Sendable {
    public var question: TimeInterval = 10
    public var change: TimeInterval = 30
    public var catalog: TimeInterval = 75
    public var uploadSilence: TimeInterval = 60
    /// A picture is fetched from the project's site by the server the
    /// first time it is asked for, so it is allowed longer than a question.
    public var picture: TimeInterval = 30
    /// A question or change the server puts to the reader over Wi-Fi and
    /// waits for. Each command it runs there may take up to 45 seconds, and
    /// a change runs two: the change, then a reading of what it came to.
    public var overWifi: TimeInterval = 100
    /// The catalog fetched by a reader on Wi-Fi, over its own radio, which
    /// the server gives two minutes after waking it.
    public var catalogOverWifi: TimeInterval = 180
    /// A dictionary removed from a reader on Wi-Fi. `kobo dict` gives each
    /// exchange with the reader up to a minute, and a removal is four: the
    /// server lists the dictionaries to check the name, the command lists
    /// them again and removes one, and the server lists what is left. A
    /// window that gave up sooner could not say whether it was removed.
    public var dictionaryRemovalOverWifi: TimeInterval = 250

    public init() {}

    public init(everything: TimeInterval) {
        question = everything
        change = everything
        catalog = everything
        uploadSilence = everything
        picture = everything
        overWifi = everything
        catalogOverWifi = everything
        dictionaryRemovalOverWifi = everything
    }
}

/// How the server is told which reader an apps request is for: by where
/// its card is mounted, or by the name it is saved under for Wi-Fi.
public enum AppsReader: Equatable, Sendable {
    case cable(String)
    case wifi(String)

    public init(_ target: AppsTarget) {
        switch target {
        case .cable(let reader): self = .cable(reader.volume)
        case .wifi(let name): self = .wifi(name)
        }
    }

    var overWifi: Bool {
        if case .wifi = self { return true }
        return false
    }

    var query: [String: String] {
        switch self {
        case .cable(let volume): return ["volume": volume]
        case .wifi(let name): return ["reader": name]
        }
    }

    var body: [String: Client.Field] {
        query.mapValues { .text($0) }
    }
}

/// The JSON API of `kobo ui`, one method per route.
///
/// The client holds no state and decides nothing. It sends, and it sorts
/// what comes back into an answer or a `Failure`, so that everything above
/// it deals in those two and never in status codes.
public final class Client: Sendable {
    public let session: Session
    public let patience: Patience
    private let transport: URLSession

    /// - Parameter configuration: replaced in tests and renders by one whose
    ///   protocol classes answer from a script. The live app passes nothing.
    public init(session: Session, patience: Patience = Patience(), configuration: URLSessionConfiguration? = nil) {
        self.session = session
        self.patience = patience
        let configuration = configuration ?? .ephemeral
        // The token is the whole of the app's standing with the server, and
        // the server refuses a bearer request that looks like a browser's.
        // No cookie is ever stored or sent, nothing is cached, and loopback
        // is never sent through a proxy that happens to be configured.
        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.httpCookieAcceptPolicy = .never
        configuration.urlCache = nil
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        configuration.connectionProxyDictionary = [:]
        configuration.waitsForConnectivity = false
        transport = URLSession(configuration: configuration)
    }

    deinit {
        transport.invalidateAndCancel()
    }

    // The routes.

    public func state() async throws -> ServerState {
        try await ask("/api/state")
    }

    public func plan(volume: String, undo: Bool) async throws -> Plan {
        try await ask("/api/plan", undo ? ["volume": volume, "undo": "1"] : ["volume": volume])
    }

    public func installCobalt(volume: String) async throws -> Int {
        try await (change("/api/reader/install", ["volume": .text(volume)]) as JobStarted).job
    }

    public func removeCobalt(volume: String) async throws -> Int {
        try await (change("/api/reader/remove", ["volume": .text(volume)]) as JobStarted).job
    }

    /// What repair found on the reader and what it would change.
    public func repairPlan(volume: String) async throws -> RepairPlan {
        try await ask("/api/repair", ["volume": volume])
    }

    public func repairReader(volume: String) async throws -> Int {
        try await (change("/api/reader/repair", ["volume": .text(volume)]) as JobStarted).job
    }

    /// Copies the reader's Cobalt data to this computer. Nothing on the
    /// reader is written.
    public func backUpReader(volume: String) async throws -> Int {
        try await (change("/api/reader/backup", ["volume": .text(volume)]) as JobStarted).job
    }

    public func eject(volume: String) async throws {
        let _: Ejected = try await change("/api/reader/eject", ["volume": .text(volume)])
    }

    /// Looks again on Wi-Fi for the reader Cobalt was installed on from
    /// this computer and that has not been saved yet.
    public func findReader() async throws -> Int {
        try await (change("/api/reader/find", [:]) as JobStarted).job
    }

    /// Looks for every saved reader on this Wi-Fi, and saves the address
    /// any of them has moved to. Takes a few seconds when they answer.
    ///
    /// The server asks the readers one after another, and one that accepts
    /// the knock and then says nothing holds its turn for a quarter of a
    /// minute. Two of those outlast what a change is given, and giving up
    /// there lost the answer for every reader, the ones that had answered
    /// included. So this waits as long as anything put to a reader over
    /// Wi-Fi does.
    public func findSavedReaders() async throws -> FoundAnswer {
        try await change("/api/readers/find", [:], within: patience.overWifi)
    }

    public func renameReader(_ name: String, to new: String) async throws -> [SavedLink] {
        try await (change("/api/readers/rename", ["name": .text(name), "to": .text(new)]) as SavedAnswer).saved
    }

    public func forgetReader(_ name: String) async throws -> [SavedLink] {
        try await (change("/api/readers/forget", ["name": .text(name)]) as SavedAnswer).saved
    }

    /// What is on the reader. On the cable no network is involved; on Wi-Fi
    /// the reader is asked, and given as long as any question put to it.
    public func apps(volume: String) async throws -> [AppEntry] {
        try await apps(on: .cable(volume))
    }

    public func apps(on reader: AppsReader) async throws -> [AppEntry] {
        try await (ask("/api/apps", reader.query, within: reader.overWifi ? patience.overWifi : nil) as AppsAnswer).apps
    }

    /// The signed catalog, each entry marked with what the reader has. On
    /// Wi-Fi the reader fetches and checks it itself, over its own radio.
    public func catalog(volume: String) async throws -> [AppEntry] {
        try await catalog(on: .cable(volume))
    }

    public func catalog(on reader: AppsReader) async throws -> [AppEntry] {
        let within = reader.overWifi ? patience.catalogOverWifi : patience.catalog
        return try await (change("/api/apps/catalog", reader.body, within: within) as AppsAnswer).apps
    }

    public func installApps(volume: String, ids: [String]) async throws -> Int {
        try await installApps(on: .cable(volume), ids: ids)
    }

    public func installApps(on reader: AppsReader, ids: [String]) async throws -> Int {
        var body = reader.body
        body["ids"] = .list(ids)
        return try await (change("/api/apps/install", body) as JobStarted).job
    }

    public func removeApp(volume: String, id: String) async throws -> AppRemoved {
        try await removeApp(on: .cable(volume), id: id)
    }

    public func removeApp(on reader: AppsReader, id: String) async throws -> AppRemoved {
        var body = reader.body
        body["id"] = .text(id)
        return try await change("/api/apps/remove", body, within: reader.overWifi ? patience.overWifi : nil)
    }

    /// Every app the kobo command knows of. No reader and no network.
    public func store() async throws -> Store {
        try await ask("/api/store")
    }

    /// One picture, as the bytes of a PNG.
    public func shot(named name: String) async throws -> Data {
        let request = try request("/api/shot", ["name": name], method: "GET", within: patience.picture)
        do {
            let (data, response) = try await transport.data(for: request)
            return try Self.accepted(data, response)
        } catch let failure as Failure {
            throw failure
        } catch {
            throw Self.failure(from: error)
        }
    }

    public func browsers() async throws -> [Browser] {
        try await (ask("/api/browsers") as BrowsersAnswer).browsers
    }

    public func setUpBrowser(_ id: String) async throws -> BrowsersAnswer {
        try await change("/api/browsers/setup", ["browser": .text(id)])
    }

    public func removeBrowser(_ id: String) async throws -> BrowsersAnswer {
        try await change("/api/browsers/remove", ["browser": .text(id)])
    }

    public func sendInfo() async throws -> SendInfo {
        try await ask("/api/send")
    }

    /// Hands a file to the server, which holds it until told where it goes.
    ///
    /// - Parameter progressed: called with the bytes gone and the bytes in
    ///   all, on no particular thread.
    public func upload(file: URL, named name: String, progressed: @escaping @Sendable (Int64, Int64) -> Void) async throws -> Upload {
        try await upload(file: file, named: name, to: "/api/send/file", progressed: progressed)
    }

    /// Hands over a dictionary to install, which the server takes only as
    /// one of the two kinds that are whole in one file.
    public func uploadDictionary(file: URL, named name: String) async throws -> Upload {
        try await upload(file: file, named: name, to: "/api/dictionaries/file") { _, _ in }
    }

    private func upload(file: URL, named name: String, to path: String, progressed: @escaping @Sendable (Int64, Int64) -> Void) async throws -> Upload {
        var request = try request(path, ["name": name], method: "POST", within: patience.uploadSilence)
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        let watcher = UploadWatcher(progressed)
        do {
            let (data, response) = try await transport.upload(for: request, fromFile: file, delegate: watcher)
            return try Self.answer(data, response)
        } catch let failure as Failure {
            throw failure
        } catch {
            throw Self.failure(from: error)
        }
    }

    public func startSend(upload: Int, to app: String?, replace: Bool, reader: String?) async throws -> Int {
        var body: [String: Field] = ["upload": .number(upload)]
        if let app { body["to"] = .text(app) }
        if replace { body["replace"] = .flag(true) }
        if let reader, !reader.isEmpty { body["reader"] = .text(reader) }
        return try await (change("/api/send/start", body) as JobStarted).job
    }

    public func sendAddress(_ address: String, reader: String?) async throws -> Int {
        var body: [String: Field] = ["url": .text(address)]
        if let reader, !reader.isEmpty { body["reader"] = .text(reader) }
        return try await (change("/api/send/address", body) as JobStarted).job
    }

    public func sendQueue(reader: String?) async throws -> Int {
        var body: [String: Field] = [:]
        if let reader, !reader.isEmpty { body["reader"] = .text(reader) }
        return try await (change("/api/send/queue", body) as JobStarted).job
    }

    /// Takes one waiting thing out of the queue without sending it.
    public func forgetWaiting(_ id: String) async throws -> SendInfo {
        try await change("/api/send/forget", ["id": .text(id)])
    }

    public func setBackgroundSending(_ on: Bool) async throws -> SendInfo {
        try await change("/api/send/background", ["on": .flag(on)])
    }

    /// The dictionaries on a reader on the cable, read from its card.
    public func dictionaries(volume: String) async throws -> Dictionaries {
        try await ask("/api/dictionaries", ["volume": volume])
    }

    /// The dictionaries on a saved reader that is running Cobalt, asked of
    /// it over Wi-Fi or the cable link.
    public func dictionaries(reader: String) async throws -> Dictionaries {
        try await ask("/api/dictionaries", ["reader": reader], within: patience.overWifi)
    }

    public func installDictionary(volume: String, upload: Int) async throws -> Int {
        try await (change("/api/dictionaries/install", ["volume": .text(volume), "upload": .number(upload)]) as JobStarted).job
    }

    public func removeDictionary(volume: String, name: String) async throws -> Dictionaries {
        try await change("/api/dictionaries/remove", ["volume": .text(volume), "name": .text(name)])
    }

    public func installDictionary(reader: String, upload: Int) async throws -> Int {
        try await (change("/api/dictionaries/install", ["reader": .text(reader), "upload": .number(upload)]) as JobStarted).job
    }

    public func removeDictionary(reader: String, name: String) async throws -> Dictionaries {
        try await change("/api/dictionaries/remove", ["reader": .text(reader), "name": .text(name)], within: patience.dictionaryRemovalOverWifi)
    }

    /// Starts `kobo update` on the channel this computer was installed from.
    public func update() async throws -> Int {
        try await (change("/api/update", [:]) as JobStarted).job
    }

    /// Starts `kobo doctor` against a saved reader, over Wi-Fi.
    public func checkReader(_ reader: String?) async throws -> Int {
        var body: [String: Field] = [:]
        if let reader, !reader.isEmpty { body["reader"] = .text(reader) }
        return try await (change("/api/reader/check", body) as JobStarted).job
    }

    /// Whether a saved reader keeps Wi-Fi on in the Kobo reader, read from
    /// the reader over Wi-Fi with `kobo session --status`.
    public func readerWifi(_ reader: String?) async throws -> ReaderWifi {
        var query: [String: String] = [:]
        if let reader, !reader.isEmpty { query["reader"] = reader }
        return try await ask("/api/reader/wifi", query, within: patience.overWifi)
    }

    /// Turns keeping Wi-Fi on in the Kobo reader on or off with `kobo
    /// session --wifi-always-on`, and answers what the reader then says.
    public func setReaderWifi(_ on: Bool, reader: String?) async throws -> ReaderWifi {
        var body: [String: Field] = ["on": .flag(on)]
        if let reader, !reader.isEmpty { body["reader"] = .text(reader) }
        return try await change("/api/reader/wifi/set", body, within: patience.overWifi)
    }

    /// What `kobo report` writes, as text.
    public func report() async throws -> String {
        try await (ask("/api/report") as ReportAnswer).text
    }

    /// Starts `kobo connect` for an account app. The token is in the body
    /// of the one request and is handed to the command on its input.
    public func connect(app: String, server: String, username: String, token: String, reader: String?) async throws -> Int {
        var body: [String: Field] = ["app": .text(app), "token": .text(token)]
        if !server.isEmpty { body["server"] = .text(server) }
        if !username.isEmpty { body["username"] = .text(username) }
        if let reader, !reader.isEmpty { body["reader"] = .text(reader) }
        return try await (change("/api/apps/connect", body) as JobStarted).job
    }

    public func job(_ id: Int, from offset: Int) async throws -> JobReport {
        try await ask("/api/job", ["id": String(id), "from": String(offset)])
    }

    // App panels and the reader's settings.

    /// Asks one of the questions the server keeps a list of (`apps`,
    /// `sleep`, `updates`, `timezone`, `frame`, `musicstand`, `vault`,
    /// `zones`, `birds`, `sync`, `vaults`), each a `kobo` command's own
    /// `--json` answer. A question about a reader goes over Wi-Fi.
    public func read<Answer: Decodable>(_ what: String, reader: String? = nil) async throws -> Answer {
        var query = ["what": what]
        if let reader, !reader.isEmpty { query["reader"] = reader }
        return try await ask("/api/reader/read", query, within: patience.overWifi)
    }

    /// Makes one change to a saved reader with its `kobo` command, and
    /// answers what the reader then holds.
    public func changeReader<Now: Decodable & Equatable & Sendable>(_ what: String, to value: String, reader: String?) async throws -> Changed<Now> {
        var body: [String: Field] = ["what": .text(what), "value": .text(value)]
        if let reader, !reader.isEmpty { body["reader"] = .text(reader) }
        return try await change("/api/reader/change", body, within: patience.overWifi)
    }

    /// One sleep picture, as the bytes of an image.
    public func sleepPicture(named name: String, reader: String?) async throws -> Data {
        var query = ["name": name]
        if let reader, !reader.isEmpty { query["reader"] = reader }
        return try await picture("/api/reader/picture", query)
    }

    /// The picture of what has been read, as a PNG, drawn from the numbers
    /// the last question about it brought over.
    public func statsPicture(reader: String) async throws -> Data {
        try await picture("/api/reader/stats.png", ["reader": reader])
    }

    private func picture(_ path: String, _ query: [String: String]) async throws -> Data {
        let request = try request(path, query, method: "GET", within: patience.overWifi)
        do {
            let (data, response) = try await transport.data(for: request)
            return try Self.accepted(data, response)
        } catch let failure as Failure {
            throw failure
        } catch {
            throw Self.failure(from: error)
        }
    }

    /// A new empty folder on this computer to copy photos or scores into.
    public func newDrop() async throws -> DropFolder {
        try await change("/api/drop", [:])
    }

    /// Starts a push to Frame or Music Stand from a drop folder, or to Vault
    /// from a folder of the owner's.
    public func push(app: String, drop: String? = nil, folder: String? = nil, options: PushOptions = PushOptions(), reader: String?) async throws -> Int {
        var body: [String: Field] = ["app": .text(app)]
        if let drop { body["drop"] = .text(drop) }
        if let folder { body["folder"] = .text(folder) }
        if let fit = options.fit { body["fit"] = .text(fit) }
        if let album = options.album, !album.isEmpty { body["album"] = .text(album) }
        if options.replace { body["replace"] = .flag(true) }
        if options.plan { body["plan"] = .flag(true) }
        if !options.exclude.isEmpty { body["exclude"] = .list(options.exclude) }
        if let reader, !reader.isEmpty { body["reader"] = .text(reader) }
        return try await (change("/api/app/push", body) as JobStarted).job
    }

    /// Starts, stops or sets up a helper on this computer: the Birds
    /// listener (`listen`, `stop`) or Sync (`setup`, `run`, `stop`,
    /// `pause`, `resume`).
    public func helper(_ what: String, _ action: String, fields: [String: String] = [:], flags: [String: Bool] = [:], reader: String?) async throws -> Int {
        var body: [String: Field] = ["what": .text(what), "action": .text(action)]
        for (key, value) in fields { body[key] = .text(value) }
        for (key, value) in flags { body[key] = .flag(value) }
        if let reader, !reader.isEmpty { body["reader"] = .text(reader) }
        return try await (change("/api/helper", body) as JobStarted).job
    }

    /// Starts making a score from the one recording in the drop folder
    /// `drop`, with its pages going into the empty drop folder `into`.
    public func makeScore(drop: String, into: String, title: String, band: Bool, part: String) async throws -> Int {
        let body: [String: Field] = [
            "drop": .text(drop), "into": .text(into), "title": .text(title),
            "band": .flag(band), "part": .text(part),
        ]
        return try await (change("/api/musicstand/score", body) as JobStarted).job
    }

    // Sending and sorting.

    /// A value in a request body. The bodies are small and flat, and
    /// writing them out by kind keeps them checkable where they are built.
    enum Field: Encodable {
        case text(String)
        case number(Int)
        case flag(Bool)
        case list([String])

        func encode(to encoder: Encoder) throws {
            var container = encoder.singleValueContainer()
            switch self {
            case .text(let value): try container.encode(value)
            case .number(let value): try container.encode(value)
            case .flag(let value): try container.encode(value)
            case .list(let value): try container.encode(value)
            }
        }
    }

    private func ask<Answer: Decodable>(_ path: String, _ query: [String: String] = [:], within limit: TimeInterval? = nil) async throws -> Answer {
        try await send(request(path, query, method: "GET", within: limit ?? patience.question))
    }

    private func change<Answer: Decodable>(_ path: String, _ body: [String: Field], within limit: TimeInterval? = nil) async throws -> Answer {
        var request = try request(path, [:], method: "POST", within: limit ?? patience.change)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        // Every change carries a JSON object, even an empty one: the server
        // reads the body of a POST before it decides anything.
        request.httpBody = try JSONEncoder().encode(body)
        return try await send(request)
    }

    private func request(_ path: String, _ query: [String: String], method: String, within limit: TimeInterval) throws -> URLRequest {
        guard var parts = URLComponents(url: session.address, resolvingAgainstBaseURL: false) else { throw Failure.malformed }
        parts.path = path
        if !query.isEmpty {
            // Written out rather than left to URLComponents, which leaves a
            // plus sign alone. A server reading the query as a form would
            // take that for a space, and file names have plus signs in them.
            parts.percentEncodedQuery = query.sorted { $0.key < $1.key }
                .map { "\(Self.escaped($0.key))=\(Self.escaped($0.value))" }
                .joined(separator: "&")
        }
        guard let url = parts.url else { throw Failure.malformed }
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: limit)
        request.httpMethod = method
        request.setValue("Bearer \(session.token)", forHTTPHeaderField: "Authorization")
        request.httpShouldHandleCookies = false
        return request
    }

    private func send<Answer: Decodable>(_ request: URLRequest) async throws -> Answer {
        do {
            let (data, response) = try await transport.data(for: request)
            return try Self.answer(data, response)
        } catch let failure as Failure {
            throw failure
        } catch {
            throw Self.failure(from: error)
        }
    }

    private static func answer<Answer: Decodable>(_ data: Data, _ response: URLResponse) throws -> Answer {
        do {
            return try JSONDecoder.wire.decode(Answer.self, from: accepted(data, response))
        } catch let failure as Failure {
            throw failure
        } catch {
            throw Failure.malformed
        }
    }

    /// The body of an answer the server said yes with, or the refusal it
    /// said no with.
    private static func accepted(_ data: Data, _ response: URLResponse) throws -> Data {
        guard let response = response as? HTTPURLResponse else { throw Failure.malformed }
        guard (200..<300).contains(response.statusCode) else {
            let body = try? JSONDecoder().decode(RefusalBody.self, from: data)
            let sentence = body?.error?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            throw Failure.refused(
                kind: RefusalKind(named: body?.kind, status: response.statusCode),
                sentence: sentence.isEmpty ? "The request was refused (\(response.statusCode))." : sentence,
                status: response.statusCode
            )
        }
        return data
    }

    /// Sorts the system's many ways of saying a request did not arrive into
    /// the two that matter here: it took too long, or nobody is there.
    private static func failure(from error: Error) -> Failure {
        guard let error = error as? URLError else { return .unreachable }
        switch error.code {
        case .timedOut:
            return .timedOut
        case .badServerResponse, .cannotParseResponse, .cannotDecodeContentData, .cannotDecodeRawData:
            return .malformed
        default:
            return .unreachable
        }
    }

    /// The characters a query value may keep, which are the ones the page's
    /// own encoding keeps, so both front ends name a file the same way.
    private static let unreserved = CharacterSet(charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.!~*'()")

    private static func escaped(_ value: String) -> String {
        value.addingPercentEncoding(withAllowedCharacters: unreserved) ?? ""
    }
}

/// Reports how much of a file has gone. One per upload, so that the
/// closure it holds goes away with the task.
private final class UploadWatcher: NSObject, URLSessionTaskDelegate, Sendable {
    private let progressed: @Sendable (Int64, Int64) -> Void

    init(_ progressed: @escaping @Sendable (Int64, Int64) -> Void) {
        self.progressed = progressed
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didSendBodyData bytesSent: Int64, totalBytesSent: Int64, totalBytesExpectedToSend: Int64) {
        progressed(totalBytesSent, totalBytesExpectedToSend)
    }
}
