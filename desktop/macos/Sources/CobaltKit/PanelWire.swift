import Foundation

// What the window reads and changes to help with the apps on a reader and
// with the reader's own settings. Each shape is what one `kobo` command
// prints with `--json`, so the window and a terminal read the same thing.

/// The apps a saved reader has, asked over Wi-Fi: ids only.
public struct AppsOverWifi: Decodable, Equatable, Sendable {
    public var cobaltVersion: String?
    public var apps: [String]

    public init(cobaltVersion: String?, apps: [String]) {
        self.cobaltVersion = cobaltVersion
        self.apps = apps
    }
}

/// One picture the reader can show while asleep.
public struct SleepPicture: Decodable, Equatable, Sendable, Identifiable {
    public var name: String
    public var title: String
    /// Sent from a computer, and so the only kind that can be removed.
    public var sent: Bool
    public var dynamic: Bool?
    public var hint: String?
    public var isDynamic: Bool { dynamic ?? name.hasPrefix("moons-") }
    public var chosen: Bool
    public var id: String { name }

    /// Cobalt's own picture, drawn at each sleep, which has no file to show.
    public var drawn: Bool { name == "cobalt" }

    public init(name: String, title: String, sent: Bool, chosen: Bool) {
        self.name = name
        self.title = title
        self.sent = sent
        self.chosen = chosen
    }
}

/// The sleep wallpaper as `kobo wallpaper ls --json` gives it.
public struct Wallpapers: Decodable, Equatable, Sendable {
    public var chosen: String
    /// True when the picture sits inside a white border.
    public var border: Bool
    /// "top" or "bottom".
    public var logo: String
    public var mode: String?
    public var edition: String?
    public var countries: [[String]]?
    public var sections: [String]?
    public var pictures: [SleepPicture]

    public init(chosen: String, border: Bool, logo: String, pictures: [SleepPicture]) {
        self.chosen = chosen
        self.border = border
        self.logo = logo
        self.pictures = pictures
    }
}

/// How the reader sleeps, as `kobo sleep status --json` gives it.
public struct SleepSettings: Decodable, Equatable, Sendable {
    public var stay: Bool
    public var afterMinutes: Int
    public var afterChoices: [Int]
    public var appearance: String?
    public var wallpaper: Wallpapers

    public init(stay: Bool, afterMinutes: Int, afterChoices: [Int], wallpaper: Wallpapers) {
        self.stay = stay
        self.afterMinutes = afterMinutes
        self.afterChoices = afterChoices
        self.wallpaper = wallpaper
    }
}

/// How the reader updates itself, as `kobo updates status --json` gives it.
/// What an update would bring a Kobo: every release on its channel newer
/// than its Cobalt, newest first, each with its notes whole.
public struct ReleaseNotes: Decodable, Equatable, Sendable {
    public struct Release: Decodable, Equatable, Sendable, Identifiable {
        public var version: String
        public var published: String
        public var url: String
        /// Markdown, as on the release page.
        public var notes: String
        public var id: String { version }
    }

    /// The Kobo's Cobalt; none when it could not be told.
    public var installed: String?
    public var channel: String
    public var releases: [Release]
    /// Older companions did not report the commands available on the Kobo.
    public var canUpdateNow: Bool?
}

/// The newest backup of a Kobo on this Mac, as `kobo backup last` reads it.
public struct LastBackup: Decodable, Equatable, Sendable {
    /// When it was taken, as `2026-12-03T23:01:39Z`; none when there is no
    /// backup yet.
    public var taken: String?
    public var bytes: Int
    public var folder: String?

    public var takenDate: Date? {
        taken.flatMap { try? Date($0, strategy: .iso8601) }
    }
}

public struct UpdateChoices: Decodable, Equatable, Sendable {
    public var cobalt: Bool
    public var apps: Bool
    /// "stable" or "beta".
    public var channel: String

    public init(cobalt: Bool, apps: Bool, channel: String) {
        self.cobalt = cobalt
        self.apps = apps
        self.channel = channel
    }
}

/// One time zone the reader offers.
public struct TimeZoneChoice: Decodable, Equatable, Sendable, Identifiable, Hashable {
    public var id: String
    public var city: String
    public var offsetMinutes: Int?

    public init(id: String, city: String, offsetMinutes: Int?) {
        self.id = id
        self.city = city
        self.offsetMinutes = offsetMinutes
    }

    /// "GMT+5:30", as a clock's offset is usually written.
    public var offset: String {
        guard let minutes = offsetMinutes else { return "" }
        if minutes == 0 { return "GMT" }
        let sign = minutes < 0 ? "-" : "+"
        let hours = abs(minutes) / 60
        let rest = abs(minutes) % 60
        return rest == 0 ? "GMT\(sign)\(hours)" : "GMT\(sign)\(hours):\(String(format: "%02d", rest))"
    }
}

public struct ReaderTimeZone: Decodable, Equatable, Sendable {
    public var zone: TimeZoneChoice?

    public init(zone: TimeZoneChoice?) { self.zone = zone }
}

public struct TimeZoneList: Decodable, Equatable, Sendable {
    public var zones: [TimeZoneChoice]

    public init(zones: [TimeZoneChoice]) { self.zones = zones }
}

/// What has been read, as `kobo stats --json` gives it. The picture of it is
/// drawn by the same command; these say when it is from, and are what the
/// picture says to an owner who listens to the window.
public struct ReadingStats: Decodable, Equatable, Sendable {
    /// When the reader gave the numbers, in seconds since 1970.
    public var received: Int
    /// True when the reader did not answer and these are the last ones.
    public var kept: Bool
    public var books: Int
    public var finished: Int
    public var pages: Int
    public var articlesRead: Int
    public var words: Int
    public var year: Int?
    public var daysRead: Int?
    public var daysInARow: Int

    public var date: Date { Date(timeIntervalSince1970: TimeInterval(received)) }

    /// The numbers in the picture, for VoiceOver.
    public var summary: String {
        func count(_ number: Int, _ one: String) -> String {
            "\(number.formatted(.number.locale(Locale(identifier: "en")))) \(one)\(number == 1 ? "" : "s")"
        }
        var parts: [String] = []
        if let year, let daysRead { parts.append("\(count(daysRead, "day")) read in \(String(year))") }
        if daysInARow > 1 { parts.append("\(daysInARow) days in a row") }
        parts += [
            "\(finished) of \(count(books, "book")) finished", count(pages, "page"),
            "\(count(articlesRead, "article")) read", count(words, "word"),
        ]
        return parts.joined(separator: ". ") + "."
    }
}

/// One photo in Frame.
public struct FramePhoto: Codable, Equatable, Sendable, Identifiable {
    public var id: String
    /// When it was taken, in seconds since 1970, as Frame keeps it: from
    /// the camera's record, or the file's date when there is none.
    public var taken: Int?
    public var album: String
    public var name: String
    /// The size of its file on the reader. With the id it names one
    /// picture, which is what a small copy kept on this Mac is filed under.
    public var bytes: Int?

    public init(id: String, taken: Int?, album: String, name: String, bytes: Int? = nil) {
        self.id = id
        self.taken = taken
        self.album = album
        self.name = name
        self.bytes = bytes
    }

    /// The name the reader serves the photo's picture under.
    public var pictureName: String { "frame.\(id).png" }
}

public struct FrameShelf: Codable, Equatable, Sendable {
    public var photos: [FramePhoto]

    public init(photos: [FramePhoto]) { self.photos = photos }

    /// The albums in the order their first photo appears, each with its
    /// photos, so the list reads the way Frame shows them.
    public var albums: [(name: String, photos: [FramePhoto])] {
        var order: [String] = []
        var held: [String: [FramePhoto]] = [:]
        for photo in photos {
            // A photo sent on its own is filed under its own file name,
            // which is no album at all.
            let album = photo.album.isEmpty || photo.album == photo.name ? "Photos" : photo.album
            if held[album] == nil { order.append(album) }
            held[album, default: []].append(photo)
        }
        return order.map { ($0, held[$0] ?? []) }
    }
}

/// Something an app could not take, and why.
public struct ShelfFailure: Decodable, Equatable, Sendable {
    public var input: String
    public var reason: String
}

public struct Score: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var title: String
    public var pages: Int

    public init(id: String, title: String, pages: Int) {
        self.id = id
        self.title = title
        self.pages = pages
    }
}

public struct ScoreShelf: Decodable, Equatable, Sendable {
    public var scores: [Score]
    public var failures: [ShelfFailure]

    public init(scores: [Score], failures: [ShelfFailure] = []) {
        self.scores = scores
        self.failures = failures
    }
}

public struct Note: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var path: String
    public var bytes: Int
    /// Delivered by Sync rather than pushed from here.
    public var synced: Bool

    public init(id: String, path: String, bytes: Int, synced: Bool) {
        self.id = id
        self.path = path
        self.bytes = bytes
        self.synced = synced
    }
}

public struct NoteShelf: Decodable, Equatable, Sendable {
    public var notes: [Note]
    public var failures: [ShelfFailure]

    public init(notes: [Note], failures: [ShelfFailure] = []) {
        self.notes = notes
        self.failures = failures
    }

    /// The folders the notes are in, with how many each holds, so a vault
    /// of a thousand notes is a short list.
    public var folders: [(name: String, count: Int)] {
        var counts: [String: Int] = [:]
        for note in notes {
            let parts = note.path.split(separator: "/")
            let folder = parts.count > 1 ? String(parts[0]) : ""
            counts[folder, default: 0] += 1
        }
        return counts.keys.sorted { left, right in
            if left.isEmpty { return true }
            if right.isEmpty { return false }
            return left.localizedStandardCompare(right) == .orderedAscending
        }.map { ($0, counts[$0] ?? 0) }
    }
}

/// A notes vault found on this computer.
public struct FoundVault: Decodable, Equatable, Sendable, Identifiable, Hashable {
    public var name: String
    public var path: String
    /// Seconds since 1970 when the notes app last opened it.
    public var opened: Int?
    public var id: String { path }

    public init(name: String, path: String, opened: Int?) {
        self.name = name
        self.path = path
        self.opened = opened
    }
}

public struct FoundVaults: Decodable, Equatable, Sendable {
    public var vaults: [FoundVault]

    public init(vaults: [FoundVault]) { self.vaults = vaults }
}

/// The Birds listener on this computer.
public struct BirdsListener: Decodable, Equatable, Sendable {
    public var running: Bool
    /// stopped, starting, working or failing.
    public var state: String
    public var source: String?
    /// Seconds since 1970 when a collage last reached the reader.
    public var deliveredAt: Int?
    public var failingSince: Int?
    public var cause: String?
    public var log: String

    public init(running: Bool, state: String, source: String?, deliveredAt: Int? = nil, failingSince: Int? = nil, cause: String? = nil, log: String = "") {
        self.running = running
        self.state = state
        self.source = source
        self.deliveredAt = deliveredAt
        self.failingSince = failingSince
        self.cause = cause
        self.log = log
    }
}

/// Paperterm's side on this computer, as `kobo stream status --json`
/// prints it: whether a reader was paired with it, whether that pairing
/// still reaches it from where it is now, and what holds the port.
public struct PapertermState: Decodable, Equatable, Sendable {
    /// A pairing reached a reader from this computer.
    public var paired: Bool
    /// And a session started now would answer where the reader dials.
    public var reaches: Bool
    public var pairedHosts: [String]
    /// This computer's address on the network it is on now.
    public var address: String?
    public var port: Int
    public var listener: PortListener?
    /// The kobo command a terminal should run: the installed launcher,
    /// which stays the current release across updates.
    public var launcher: String

    public init(paired: Bool, reaches: Bool, pairedHosts: [String] = [], address: String? = nil, port: Int = 9332, listener: PortListener? = nil, launcher: String = "kobo") {
        self.paired = paired
        self.reaches = reaches
        self.pairedHosts = pairedHosts
        self.address = address
        self.port = port
        self.listener = listener
        self.launcher = launcher
    }

    /// A stream already sharing on the port, which a second one would
    /// find taken.
    public var running: PortListener? {
        guard let listener, listener.stream else { return nil }
        return listener
    }
}

/// Whatever is listening on Paperterm's port.
public struct PortListener: Decodable, Equatable, Sendable {
    /// Unknown when the port is taken and nothing would say by what.
    public var pid: Int?
    public var name: String?
    /// Whether it is a `kobo stream`, which the panel may stop.
    public var stream: Bool
    /// Seconds since 1970 when it started.
    public var since: Int?

    public init(pid: Int?, name: String?, stream: Bool, since: Int? = nil) {
        self.pid = pid
        self.name = name
        self.stream = stream
        self.since = since
    }
}

/// One of the reader's folders that Sync keeps in step with this computer.
public struct SyncFolder: Decodable, Equatable, Sendable, Identifiable {
    /// kobo-vault, kobo-frame, kobo-books or kobo-out.
    public var id: String
    public var direction: String
    public var path: String
    public var state: String
    public var lastChange: Int?
    public var errors: Int

    public init(id: String, direction: String, path: String, state: String, lastChange: Int?, errors: Int) {
        self.id = id
        self.direction = direction
        self.path = path
        self.state = state
        self.lastChange = lastChange
        self.errors = errors
    }

    /// vault, frame, books or out.
    public var which: String { id.hasPrefix("kobo-") ? String(id.dropFirst(5)) : id }
}

/// Sync on this computer. `setUp` is false until a folder has been paired.
public struct SyncState: Decodable, Equatable, Sendable {
    public var setUp: Bool
    public var running: Bool
    public var folders: [SyncFolder]

    enum CodingKeys: String, CodingKey { case setUp, running, folders }

    public init(setUp: Bool, running: Bool, folders: [SyncFolder]) {
        self.setUp = setUp
        self.running = running
        self.folders = folders
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        folders = try container.decodeIfPresent([SyncFolder].self, forKey: .folders) ?? []
        running = try container.decodeIfPresent(Bool.self, forKey: .running) ?? false
        setUp = try container.decodeIfPresent(Bool.self, forKey: .setUp) ?? true
    }
}

/// What a change said, and what the reader holds afterwards.
///
/// A change kept in the queue for a reader that did not answer has no
/// afterwards yet: `now` is empty and `kept` says why.
public struct Changed<Now: Decodable & Equatable & Sendable>: Decodable, Equatable, Sendable {
    public var said: String
    public var now: Now?
    public var kept: Bool

    enum CodingKeys: String, CodingKey { case said, now, kept }

    public init(said: String, now: Now?, kept: Bool = false) {
        self.said = said
        self.now = now
        self.kept = kept
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        said = try container.decode(String.self, forKey: .said)
        now = try container.decodeIfPresent(Now.self, forKey: .now)
        kept = try container.decodeIfPresent(Bool.self, forKey: .kept) ?? false
    }
}

/// A folder the server made for the window to copy files into.
public struct DropFolder: Decodable, Equatable, Sendable {
    public var drop: String
    public var folder: String
}

/// Everything a push may carry besides what is pushed.
public struct PushOptions: Equatable, Sendable {
    public var fit: String?
    public var album: String?
    public var replace = false
    public var exclude: [String] = []
    public var plan = false

    public init(fit: String? = nil, album: String? = nil, replace: Bool = false, exclude: [String] = [], plan: Bool = false) {
        self.fit = fit
        self.album = album
        self.replace = replace
        self.exclude = exclude
        self.plan = plan
    }
}

/// The apps that have a panel in the window, in the order the sidebar
/// lists them, and what each panel is called there.
public enum PanelApp: String, CaseIterable, Sendable, Identifiable {
    case mirror
    case frame
    case musicstand
    case vault
    case stash
    case flashcards
    case birds
    case paperterm
    case syncthing
    case sidekick
    case deck
    case fieldbook
    case nonograms
    case needles
    case feeds = "rss"
    case panels
    case parser
    case readlater
    case access
    case receive
    case stats

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .mirror: return "Mirror"
        case .frame: return "Frame"
        case .musicstand: return "Music Stand"
        case .vault: return "Vault"
        case .stash: return "Stash"
        case .flashcards: return "Flashcards"
        case .birds: return "Birds"
        case .paperterm: return "Paperterm"
        case .syncthing: return "Sync"
        case .sidekick: return "Sidekick"
        case .deck: return "Deck"
        case .fieldbook: return "Fieldbook"
        case .nonograms: return "Nonograms"
        case .needles: return "Needles"
        case .feeds: return "Feeds"
        case .panels: return "Panels"
        case .parser: return "Parser"
        case .readlater: return "Read Later"
        case .access: return "Keys & Certificates"
        case .receive: return "Receive Files"
        case .stats: return "Reading Stats"
        }
    }

    public var symbol: String {
        switch self {
        case .mirror: return "macwindow.on.rectangle"
        case .frame: return "photo.on.rectangle"
        case .musicstand: return "music.note.list"
        case .vault: return "doc.text"
        case .stash: return "text.book.closed.fill"
        case .flashcards: return "rectangle.on.rectangle"
        case .birds: return "bird"
        case .paperterm: return "terminal"
        case .syncthing: return "arrow.triangle.2.circlepath"
        case .sidekick: return "person.wave.2"
        case .deck: return "square.grid.3x3"
        case .fieldbook: return "binoculars"
        case .nonograms: return "square.grid.3x3.fill"
        case .needles: return "scissors"
        case .feeds: return "dot.radiowaves.left.and.right"
        case .panels: return "rectangle.split.3x1"
        case .parser: return "text.book.closed"
        case .readlater: return "bookmark"
        case .access: return "key"
        case .receive: return "square.and.arrow.down"
        case .stats: return "chart.bar"
        }
    }

    /// The panels for the apps a reader has, in sidebar order.
    public static func shown(for installed: [String]) -> [PanelApp] {
        allCases.filter { ![.access, .receive, .stats].contains($0) && installed.contains($0.rawValue) }
    }

    /// Books is built into Cobalt, so it isn't in apps installed. Inkling
    /// exports its result directly. The other apps publish SDK offers.
    public static func exportSources(installed: [String]) -> [String] {
        ["books"] + ["chat", "draft", "habits", "inkling", "todo", "verses"].filter(installed.contains)
    }

    /// Setup examples come from the catalogue. Match known tools only.
    /// Never run the example or treat it as arguments.
    public static func setupTool(_ example: String) -> PanelApp? {
        let words = example.split(separator: " ")
        guard words.count >= 2, words[0] == "kobo" else { return nil }
        if words[1] == "send", let file = words.dropFirst(2).first,
           ["apkg", "colpkg"].contains(URL(fileURLWithPath: String(file)).pathExtension.lowercased()) {
            return .flashcards
        }
        if words[1] == "connect" { return words.dropFirst(2).first == "readlater" ? .readlater : nil }
        return tool(for: String(words[1]))
    }

    public static func tool(for command: String) -> PanelApp? {
        switch command {
        case "stream": .paperterm
        case "sync": .syncthing
        case "feeds": .feeds
        case "trust", "secret": .access
        case "export": .receive
        default: PanelApp(rawValue: command)
        }
    }
}

// MARK: - Scores from music

/// Whether the models that hear notes are on this computer, as
/// `kobo musicstand models status --json` says.
public struct ScoreModels: Decodable, Equatable, Sendable {
    /// One instrument or voice, and the engraver every score needs.
    public var solo: Bool
    /// A whole band as well.
    public var band: Bool
    public var folder: String
}

/// A score `kobo musicstand score --json` made: where its pages are, and
/// what the notes were read as.
public struct MadeScore: Decodable, Equatable, Sendable {
    public var title: String
    public var folder: String
    public var pages: [String]
    public var bpm: Double
    public var beatsPerBar: Int
    public var key: String
    public var bars: Int
    public var notes: Int
    /// The instruments heard, which are the parts one can ask for.
    public var parts: [String]

    /// The last thing the command printed, when it is the score it made.
    public static func from(jobText text: String) -> MadeScore? {
        struct Envelope: Decodable {
            var command: String
            var data: MadeScore
        }
        for line in text.split(separator: "\n").reversed() where line.hasPrefix("{") {
            if let envelope = try? Wire.decode(Envelope.self, from: Data(line.utf8)), envelope.command == "musicstand score" {
                return envelope.data
            }
        }
        return nil
    }

    /// What the notes were read as, in a line: key, bar, tempo and length.
    public var summary: String {
        let tempo = bpm.rounded() == bpm ? String(Int(bpm)) : String(format: "%.1f", bpm)
        return "\(key), \(beatsPerBar)/4, \(tempo) beats a minute, \(bars == 1 ? "1 bar" : "\(bars) bars")"
    }
}

/// A score made from a recording and not yet sent: the drop folder its
/// pages are in, and, once it is made, what was made.
public struct ScoreDraft: Equatable, Sendable {
    public var into: String
    public var title: String
    public var band: Bool
    public var made: MadeScore?
}
