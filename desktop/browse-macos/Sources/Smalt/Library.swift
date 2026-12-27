import AppKit

/// Something that was read or is to be found again.
struct Entry: Codable, Equatable {
    var url: String
    var title: String
    var at: Date
    var count = 1
}

/// A list that is written down whenever it has changed, a moment later so that
/// many changes are one.
final class Kept<T: Codable> {
    private let file: URL
    private var waits = false
    var all: T { didSet { later() } }
    init(_ name: String, _ empty: T) {
        file = Folder.named("Library").appendingPathComponent(name + ".json")
        all = (try? Data(contentsOf: file)).flatMap { try? JSONDecoder().decode(T.self, from: $0) } ?? empty
    }
    private func later() {
        guard !waits else { return }
        waits = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in self?.write() }
    }
    func write() {
        waits = false
        guard let data = try? JSONEncoder().encode(all) else { return }
        try? data.write(to: file, options: .atomic)
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
    }
}

/// Which tabs a window had, for the next start.
struct Tabs: Codable, Equatable {
    var urls: [String]
    var front: Int
}

/// History, bookmarks, and the windows that were open.
enum Library {
    static let history = Kept<[Entry]>("History", [])
    static let bookmarks = Kept<[Entry]>("Bookmarks", [])
    static let windows = Kept<[Tabs]>("Windows", [])
    static let zooms = Kept<[String: Double]>("Zoom", [:])
    /// Sites on which somebody has heard a film. Their next one may start by
    /// itself, as it does in other browsers.
    static let loud = Kept<[String]>("Loud", [])
    /// The small picture of each site.
    static var icons: [String: NSImage] = [:]
    static let changed = Notification.Name("smalt.library")
    private static let most = 20_000

    static func write() {
        history.write()
        bookmarks.write()
        windows.write()
        zooms.write()
        loud.write()
    }
    static func host(_ url: String) -> String { URL(string: url)?.host ?? "" }

    static func heard(on url: String) {
        let host = host(url)
        guard !host.isEmpty, !loud.all.contains(host) else { return }
        loud.all = Array(([host] + loud.all).prefix(500))
        Engine.shared.send(Msg("l", 0, loud.all))
    }
    static func visited(_ url: String) {
        var all = history.all
        var e = Entry(url: url, title: "", at: Date())
        if let at = all.firstIndex(where: { $0.url == url }) {
            let old = all.remove(at: at)
            (e.title, e.count) = (old.title, old.count + 1)
        }
        all.insert(e, at: 0)
        history.all = Array(all.prefix(most))
    }
    static func named(_ url: String, _ title: String) {
        guard !title.isEmpty, let at = history.all.prefix(50).firstIndex(where: { $0.url == url }), history.all[at].title != title else { return }
        history.all[at].title = title
    }
    static func isMarked(_ url: String) -> Bool { bookmarks.all.contains { $0.url == url } }
    static func mark(_ url: String, _ title: String) {
        if let at = bookmarks.all.firstIndex(where: { $0.url == url }) {
            bookmarks.all.remove(at: at)
        } else {
            bookmarks.all.append(Entry(url: url, title: title.isEmpty ? url : title, at: Date()))
        }
        NotificationCenter.default.post(name: changed, object: nil)
    }

    /// The rest of the name of a site that begins like this, or of an address
    /// on it once a slash has been typed.
    static func rest(of typed: String, _ found: [Entry]) -> String? {
        guard !typed.isEmpty, !typed.contains(where: \.isWhitespace) else { return nil }
        let low = typed.lowercased()
        for e in found {
            guard let u = URL(string: e.url), var name = u.host?.lowercased() else { continue }
            if name.hasPrefix("www."), !low.hasPrefix("www.") { name.removeFirst(4) }
            // Only the way to it: what comes after a question is seldom wanted.
            if low.contains("/") { name += u.path }
            if name.lowercased().hasPrefix(low), name.count > low.count { return String(name.dropFirst(low.count)) }
        }
        return nil
    }
    /// Whether a text has a word in it that is in small letters already. Every
    /// letter that is typed asks this of all that was ever read, so it makes no
    /// new texts.
    private static func has(_ text: String, _ word: [UInt8]) -> Bool {
        var text = text
        return text.withUTF8 { all in
            guard let first = word.first, all.count >= word.count else { return false }
            func low(_ c: UInt8) -> UInt8 { c &- 65 < 26 ? c | 32 : c }
            for i in 0...(all.count - word.count) where low(all[i]) == first {
                var k = 1
                while k < word.count, low(all[i + k]) == word[k] { k += 1 }
                if k == word.count { return true }
            }
            return false
        }
    }
    /// What somebody who types this may mean, the likeliest first.
    static func meant(by typed: String, _ most: Int = 7) -> [Entry] {
        let words = typed.lowercased().split(separator: " ").map { Array($0.utf8) }
        guard let first = words.first.map({ String(decoding: $0, as: UTF8.self) }) else { return [] }
        let marked = Set(bookmarks.all.map(\.url)), now = Date()
        func worth(_ e: Entry, _ isMarked: Bool) -> Double? {
            guard words.allSatisfy({ has(e.url, $0) || has(e.title, $0) }) else { return nil }
            // The name and the way behind it, without taking all of it apart.
            var rest = e.url[...]
            if let at = rest.range(of: "://") { rest = rest[at.upperBound...] }
            if rest.hasPrefix("www.") { rest = rest.dropFirst(4) }
            let days = max(now.timeIntervalSince(e.at) / 86400, 0)
            var w = log2(Double(e.count) + 1) * 4 - log2(days + 1) * 2 + (isMarked ? 6 : 0)
            if rest.hasPrefix(first) { w += 12 }
            let way = rest.firstIndex(of: "/").map { rest[$0...].utf8.count } ?? 0
            if way <= 1 { w += 3 }
            return w
        }
        var found: [(Double, Entry)] = [], seen: Set<String> = []
        for e in history.all {
            if let w = worth(e, marked.contains(e.url)) {
                found.append((w, e))
                if marked.contains(e.url) { seen.insert(e.url) }
            }
        }
        for e in bookmarks.all where !seen.contains(e.url) { if let w = worth(e, true) { found.append((w, e)) } }
        return found.sorted { $0.0 > $1.0 }.prefix(most).map(\.1)
    }
}
