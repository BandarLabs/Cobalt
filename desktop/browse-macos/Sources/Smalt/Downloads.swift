import AppKit
import UniformTypeIdentifiers

/// What is being saved, and what was.
final class Download {
    enum State: Equatable { case runs, done, failed(String) }
    let name: String
    let from: String
    /// From a private window, so only those know of it.
    let isPrivate: Bool
    var file: URL
    fileprivate(set) var have: Int64 = 0
    fileprivate(set) var all: Int64 = 0
    fileprivate(set) var state = State.runs
    fileprivate var task: URLSessionTask?
    fileprivate init(_ file: URL, _ from: String, _ hidden: Bool) { (self.file, name, self.from, isPrivate) = (file, file.lastPathComponent, from, hidden) }
    var line: String {
        let count = ByteCountFormatter.string(fromByteCount: have, countStyle: .file)
        switch state {
        case .runs: return all > 0 ? "\(count) of \(ByteCountFormatter.string(fromByteCount: all, countStyle: .file))" : count
        case .done: return count
        case .failed(let why): return why
        }
    }
    func stop() { task?.cancel() }
}

final class Downloads: NSObject, URLSessionDownloadDelegate {
    static let shared = Downloads()
    static let changed = Notification.Name("smalt.downloads")
    private(set) var all: [Download] = []
    private var running: [Int: (Download, ((Data, String) -> Void)?)] = [:]
    private lazy var session: URLSession = {
        let c = URLSessionConfiguration.ephemeral
        // The page's own cookies go along by name, and none are kept here.
        (c.httpCookieStorage, c.httpShouldSetCookies, c.urlCache) = (nil, false, nil)
        c.waitsForConnectivity = false
        return URLSession(configuration: c, delegate: self, delegateQueue: .main)
    }()
    static var folder: URL {
        if let named = ProcessInfo.processInfo.environment["SMALT_DOWNLOADS"] { return URL(fileURLWithPath: named, isDirectory: true) }
        return FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask)[0]
    }
    /// A picture that is only copied is no file that could be lost.
    var isBusy: Bool { running.values.contains { $0.1 == nil } }
    func isBusy(private hidden: Bool) -> Bool { running.values.contains { $0.1 == nil && $0.0.isPrivate == hidden } }
    func seen(private hidden: Bool) -> [Download] { all.filter { $0.isPrivate == hidden } }

    /// A name that stays within its folder and hides nothing of itself.
    static func safe(_ name: String) -> String {
        let bad = CharacterSet.controlCharacters.union(CharacterSet(charactersIn: "/\\:")).union(CharacterSet(charactersIn: "\u{202A}"..."\u{202E}")).union(CharacterSet(charactersIn: "\u{2066}"..."\u{2069}"))
        var s = name.components(separatedBy: bad).joined(separator: "_").trimmingCharacters(in: .whitespaces)
        while s.hasPrefix(".") { s.removeFirst() }
        if s.utf8.count > 200 {
            let end = (s as NSString).pathExtension.prefix(12)
            s = String(s.prefix(60)) + (end.isEmpty ? "" : "." + end)
        }
        return s.isEmpty ? "Download" : s
    }
    /// A place in the folder where nothing is yet.
    /// A name for something that came with none, or with no hint of what it is.
    static func named(_ name: String, _ kind: String) -> String {
        guard (name as NSString).pathExtension.isEmpty, let end = UTType(mimeType: kind)?.preferredFilenameExtension else { return name }
        return (name.isEmpty ? "download" : name) + "." + end
    }
    static func place(_ name: String, in folder: URL = folder) -> URL {
        let s = safe(name) as NSString
        let (base, end) = (s.deletingPathExtension, s.pathExtension)
        var n = 1, url = folder.appendingPathComponent(s as String)
        while FileManager.default.fileExists(atPath: url.path) {
            n += 1
            url = folder.appendingPathComponent("\(base) \(n)" + (end.isEmpty ? "" : "." + end))
        }
        return url
    }
    /// Marks a file as one from the web, so that the system looks at it before
    /// it is opened for the first time.
    private static func mark(_ d: Download) {
        var url = d.file
        var v = URLResourceValues()
        var all: [String: Any] = [
            kLSQuarantineAgentNameKey as String: "Smalt",
            kLSQuarantineTypeKey as String: kLSQuarantineTypeWebDownload as String,
        ]
        // The system keeps a list of these.
        if !d.isPrivate { all[kLSQuarantineDataURLKey as String] = d.from }
        v.quarantineProperties = all
        try? url.setResourceValues(v)
    }

    /// Something that is already here.
    func keep(_ body: Data, _ name: String, _ from: String, private hidden: Bool) {
        let d = Download(Self.place(name), from, hidden)
        do {
            try body.write(to: d.file, options: .withoutOverwriting)
            Self.mark(d)
            (d.have, d.state) = (Int64(body.count), .done)
        } catch { d.state = .failed(error.localizedDescription) }
        add(d)
    }
    /// Shows the PDF that was saved last in Preview, whatever else is on this
    /// Mac for such files, as that is what the button says.
    func previewLast() {
        guard let d = all.first, d.state == .done, let app = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.Preview") else { return NSSound.beep() }
        NSWorkspace.shared.open([d.file], withApplicationAt: app, configuration: NSWorkspace.OpenConfiguration())
    }
    /// Fetches something. With `into` it goes there instead of into a file.
    func fetch(_ url: String, _ name: String, cookies: String, agent: String, private hidden: Bool, into: ((Data, String) -> Void)? = nil) {
        guard let u = URL(string: url), u.scheme == "https" else { return }
        var r = URLRequest(url: u)
        if !cookies.isEmpty { r.setValue(cookies, forHTTPHeaderField: "Cookie") }
        r.setValue(agent, forHTTPHeaderField: "User-Agent")
        r.httpShouldHandleCookies = false
        let named = name.isEmpty ? u.lastPathComponent.removingPercentEncoding ?? "" : name
        let d = Download(Self.folder.appendingPathComponent(Self.safe(named)), url, hidden)
        let t = session.downloadTask(with: r)
        d.task = t
        running[t.taskIdentifier] = (d, into)
        t.taskDescription = into == nil ? (name.isEmpty ? "file" : "named") : "piece"
        if into == nil { add(d) }
        t.resume()
    }
    func forget(private hidden: Bool, all isAll: Bool = false) {
        all.removeAll { $0.isPrivate == hidden && (isAll || $0.state != .runs) }
        tell()
    }
    private func add(_ d: Download) {
        all.insert(d, at: 0)
        tell()
    }
    private func tell() { NotificationCenter.default.post(name: Self.changed, object: nil) }

    func urlSession(_: URLSession, task t: URLSessionTask, willPerformHTTPRedirection _: HTTPURLResponse, newRequest r: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        var r = r
        // What the first site gave is not for the next one.
        let from = t.currentRequest
        r.setValue(from?.url?.host == r.url?.host ? from?.value(forHTTPHeaderField: "Cookie") : nil, forHTTPHeaderField: "Cookie")
        completionHandler(r.url?.scheme == "https" ? r : nil)
    }
    func urlSession(_: URLSession, downloadTask t: URLSessionDownloadTask, didWriteData _: Int64, totalBytesWritten have: Int64, totalBytesExpectedToWrite all: Int64) {
        guard let (d, _) = running[t.taskIdentifier] else { return }
        (d.have, d.all) = (have, max(all, 0))
        tell()
    }
    func urlSession(_: URLSession, downloadTask t: URLSessionDownloadTask, didFinishDownloadingTo temp: URL) {
        guard let (d, into) = running.removeValue(forKey: t.taskIdentifier) else { return }
        let status = (t.response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            d.state = .failed("The site answered with error \(status).")
            return tell()
        }
        if t.taskDescription == "piece" {
            let size = (try? FileManager.default.attributesOfItem(atPath: temp.path)[.size] as? Int) ?? 0
            if size < 64 << 20, let data = try? Data(contentsOf: temp) { into?(data, t.response?.mimeType ?? "") }
            return
        }
        d.file = Self.place(t.taskDescription == "named" ? d.name : t.response?.suggestedFilename ?? d.name)
        do {
            try FileManager.default.moveItem(at: temp, to: d.file)
            Self.mark(d)
            d.have = max(d.have, t.countOfBytesReceived)
            d.state = .done
        } catch { d.state = .failed(error.localizedDescription) }
        tell()
    }
    func urlSession(_: URLSession, task t: URLSessionTask, didCompleteWithError error: Error?) {
        guard let (d, _) = running.removeValue(forKey: t.taskIdentifier), let error else { return }
        d.state = .failed((error as NSError).code == NSURLErrorCancelled ? "Stopped" : error.localizedDescription)
        tell()
    }
}

/// The list of them, under the button in the toolbar.
final class DownloadsView: NSViewController, NSTableViewDataSource, NSTableViewDelegate {
    private let table = NSTableView()
    private let none = NSTextField(labelWithString: "No downloads yet")
    private let isPrivate: Bool
    private var shown: [Download] = []
    init(private hidden: Bool) {
        isPrivate = hidden
        super.init(nibName: nil, bundle: nil)
    }
    required init?(coder: NSCoder) { fatalError() }
    override func loadView() {
        let v = NSView(frame: NSRect(x: 0, y: 0, width: 340, height: 260))
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 40, width: 340, height: 220))
        table.addTableColumn(NSTableColumn(identifier: .init("one")))
        (table.headerView, table.rowHeight, table.style) = (nil, 44, .inset)
        (table.dataSource, table.delegate, table.target) = (self, self, self)
        table.doubleAction = #selector(open)
        (scroll.documentView, scroll.hasVerticalScroller, scroll.drawsBackground) = (table, true, false)
        table.backgroundColor = .clear
        let clear = NSButton(title: "Clear List", target: self, action: #selector(forget))
        let folder = NSButton(title: "Show Folder", target: self, action: #selector(showFolder))
        clear.frame = NSRect(x: 236, y: 6, width: 94, height: 28)
        folder.frame = NSRect(x: 10, y: 6, width: 110, height: 28)
        none.textColor = .secondaryLabelColor
        none.alignment = .center
        none.frame = NSRect(x: 0, y: 130, width: 340, height: 20)
        [scroll, clear, folder, none].forEach(v.addSubview)
        view = v
        NotificationCenter.default.addObserver(self, selector: #selector(changed), name: Downloads.changed, object: nil)
        changed()
    }
    @objc private func changed() {
        shown = Downloads.shared.seen(private: isPrivate)
        none.isHidden = !shown.isEmpty
        table.reloadData()
    }
    @objc private func forget() { Downloads.shared.forget(private: isPrivate) }
    @objc private func showFolder() { NSWorkspace.shared.open(Downloads.folder) }
    @objc private func open() {
        guard shown.indices.contains(table.clickedRow) else { return }
        let d = shown[table.clickedRow]
        if d.state == .done { NSWorkspace.shared.open(d.file) }
    }
    @objc private func act(_ b: NSButton) {
        guard shown.indices.contains(b.tag) else { return }
        let d = shown[b.tag]
        if d.state == .runs { d.stop() } else { NSWorkspace.shared.activateFileViewerSelecting([d.file]) }
    }
    func numberOfRows(in _: NSTableView) -> Int { shown.count }
    func tableView(_: NSTableView, viewFor _: NSTableColumn?, row: Int) -> NSView? {
        let d = shown[row]
        let name = NSTextField(labelWithString: d.file.lastPathComponent)
        name.lineBreakMode = .byTruncatingMiddle
        let line = NSTextField(labelWithString: d.line)
        (line.font, line.textColor, line.lineBreakMode) = (.systemFont(ofSize: 11), .secondaryLabelColor, .byTruncatingTail)
        let words = NSStackView(views: [name, line])
        (words.orientation, words.alignment, words.spacing) = (.vertical, .leading, 1)
        let runs = d.state == .runs
        let b = NSButton(image: NSImage(systemSymbolName: runs ? "xmark.circle" : "magnifyingglass", accessibilityDescription: runs ? "Stop" : "Show in Finder")!, target: self, action: #selector(act))
        (b.isBordered, b.tag, b.isHidden) = (false, row, !runs && d.state != .done)
        let all = NSStackView(views: [words, b])
        words.setHuggingPriority(.init(1), for: .horizontal)
        name.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        line.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        return all
    }
}
