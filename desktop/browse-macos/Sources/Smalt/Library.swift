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
    /// Counts how often it has changed.
    private(set) var changes = 0
    var all: T {
        didSet {
            changes += 1
            later()
        }
    }
    init(_ name: String, _ empty: T) {
        file = Folder.named("Library").appendingPathComponent(name + ".json")
        let data = try? Data(contentsOf: file), read = data.flatMap { try? JSONDecoder().decode(T.self, from: $0) }
        all = read ?? empty
        // What cannot be read is put aside, or the next change would end it.
        if data?.isEmpty == false, read == nil {
            let aside = file.deletingPathExtension().appendingPathExtension("unreadable.json")
            try? FileManager.default.removeItem(at: aside)
            try? FileManager.default.moveItem(at: file, to: aside)
        }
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
    /// Somebody has been to a page, or its name is known now.
    static let grew = Notification.Name("smalt.history")
    private static var tells = false
    private static func hasGrown() {
        guard !tells else { return }
        tells = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            tells = false
            NotificationCenter.default.post(name: grew, object: nil)
        }
    }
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
        hasGrown()
    }
    static func named(_ url: String, _ title: String) {
        guard !title.isEmpty, let at = history.all.prefix(50).firstIndex(where: { $0.url == url }), history.all[at].title != title else { return }
        history.all[at].title = title
        hasGrown()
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
    /// What can be offered, taken apart once and not at every letter.
    struct Known {
        let entry: Entry
        /// The address and all names it has, in small letters.
        fileprivate let url: [UInt8], names: [UInt8]
        /// Where the name of the site begins.
        fileprivate let start: Int
        /// The likelier it is, the more, without what is typed.
        fileprivate let worth: Double

        fileprivate init(_ e: Entry, _ mark: Entry?, _ now: Date) {
            (entry, url) = (e, Array(e.url.lowercased().utf8))
            names = Array((mark.map { e.title + "\n" + $0.title } ?? e.title).lowercased().utf8)
            var from = 0
            let colon = UInt8(ascii: ":"), slash = UInt8(ascii: "/")
            if let at = url.firstIndex(of: colon), url[(at + 1)...].starts(with: [slash, slash]) { from = at + 3 }
            if url[from...].starts(with: Array("www.".utf8)) { from += 4 }
            start = from
            let end = url.count, way = url[from...].firstIndex(of: slash).map { end - $0 } ?? 0
            let days = max(now.timeIntervalSince(e.at) / 86400, 0)
            worth = log2(Double(e.count) + 1) * 4 - log2(days + 1) * 2 + (mark == nil ? 0 : 6) + (way <= 1 ? 3 : 0)
        }
        static func all(_ history: [Entry], _ bookmarks: [Entry], now: Date = Date()) -> [Known] {
            var marks = Dictionary(bookmarks.map { ($0.url, $0) }, uniquingKeysWith: { a, _ in a })
            let been = history.map { Known($0, marks.removeValue(forKey: $0.url), now) }
            return been + bookmarks.compactMap { b in marks.removeValue(forKey: b.url).map { Known($0, $0, now) } }
        }
    }
    private static var known: [Known]?
    private static var isKnownOf = (changes: -1, at: Date.distantPast), isLearning = false
    /// How often something was cleared. What is being learned then still has it.
    private static var clears = 0
    /// What is gone from the history is not proposed any more, from now on.
    static func forgets() {
        clears += 1
        (known, isKnownOf) = (nil, (-1, .distantPast))
    }
    /// Takes apart what is new, beside whatever else goes on. Until that is
    /// done the last page may be missing, which nobody has to wait for.
    static func prepare() {
        let now = Date(), changes = history.changes + bookmarks.changes
        guard !isLearning, isKnownOf.changes != changes || now.timeIntervalSince(isKnownOf.at) > 3600 else { return }
        isLearning = true
        let (been, marks, before) = (history.all, bookmarks.all, clears)
        DispatchQueue.global(qos: .userInitiated).async {
            let all = Known.all(been, marks, now: now)
            DispatchQueue.main.async {
                isLearning = false
                if before == clears { (known, isKnownOf) = (all, (changes, now)) }
            }
        }
    }
    static func meant(by typed: String) -> [Entry] {
        prepare()
        if known == nil { known = Known.all(history.all, bookmarks.all) }
        return meant(by: typed, in: known ?? [])
    }
    /// What somebody who types this may mean, the likeliest first.
    static func meant(by typed: String, in all: [Known], _ most: Int = 7) -> [Entry] {
        let words = typed.lowercased().split(separator: " ").map { Array($0.utf8) }
        guard let first = words.first else { return [] }
        func has(_ text: [UInt8], _ word: [UInt8]) -> Bool {
            text.withUnsafeBufferPointer { t in
                word.withUnsafeBufferPointer { w in
                    guard t.count >= w.count else { return false }
                    for i in 0...(t.count - w.count) where t[i] == w[0] {
                        var k = 1
                        while k < w.count, t[i + k] == w[k] { k += 1 }
                        if k == w.count { return true }
                    }
                    return false
                }
            }
        }
        var best: [(worth: Double, at: Int)] = []
        for (n, k) in all.enumerated() {
            let worth = k.worth + (k.url[k.start...].starts(with: first) ? 12 : 0)
            // Most are not looked into, as there are better ones already.
            if best.count == most, worth <= best[most - 1].worth { continue }
            guard words.allSatisfy({ has(k.url, $0) || has(k.names, $0) }) else { continue }
            best.insert((worth, n), at: best.firstIndex { $0.worth < worth } ?? best.count)
            if best.count > most { best.removeLast() }
        }
        return best.map { all[$0.at].entry }
    }
}
