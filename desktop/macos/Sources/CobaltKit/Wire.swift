import Foundation

// What the server says, as it says it.
//
// Every type here decodes a field the server may not send as absent rather
// than failing. The app and the kobo command are installed together, but a
// window can outlive an update of the command behind it, and an answer with
// one field missing is still mostly an answer. What cannot be done without is
// required, and its absence is a malformed reply, which the client reports.

/// Everything `GET /api/state` answers with: this computer, the readers
/// plugged into it, and the work in hand.
public struct ServerState: Decodable, Equatable, Sendable {
    /// The contract number. The app speaks 1 and says so when the server
    /// speaks anything else.
    public var api: Int?
    public var computer: Computer
    /// Kobo devices on the USB bus, mounted or not. Nil where the system
    /// cannot tell.
    public var attached: Int?
    /// Drives that look like readers and that the system would not let the
    /// server read.
    public var blocked: [String]
    public var readers: [Reader]
    public var jobs: [JobSummary]
    /// The readers this computer has been linked to, by the name each was
    /// saved under. Nil from a server that does not say, which is not the
    /// same as none.
    public var saved: [SavedLink]?
    /// Cobalt was put on a reader from this computer and that reader has
    /// not yet been found on Wi-Fi and saved.
    public var awaiting: Bool

    enum CodingKeys: String, CodingKey { case api, computer, attached, blocked, readers, jobs, saved, awaiting }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        api = try container.decodeIfPresent(Int.self, forKey: .api)
        computer = try container.decode(Computer.self, forKey: .computer)
        attached = try container.decodeIfPresent(Int.self, forKey: .attached)
        blocked = try container.decodeIfPresent([String].self, forKey: .blocked) ?? []
        readers = try container.decodeIfPresent([Reader].self, forKey: .readers) ?? []
        jobs = try container.decodeIfPresent([JobSummary].self, forKey: .jobs) ?? []
        saved = try container.decodeIfPresent([SavedLink].self, forKey: .saved)
        awaiting = try container.decodeIfPresent(Bool.self, forKey: .awaiting) ?? false
    }
}

/// A reader this computer can reach by name over Wi-Fi.
public struct SavedLink: Decodable, Equatable, Sendable, Identifiable {
    public var name: String
    /// Where it is mounted, when it is the one plugged in now.
    public var volume: String?
    public var id: String { name }
}

public struct SavedAnswer: Decodable, Equatable, Sendable {
    public var saved: [SavedLink]
}

/// Where a saved reader answered, on Wi-Fi or down its cable, or that it
/// did not.
public struct FoundReader: Decodable, Equatable, Sendable {
    public var name: String
    /// The address it answers from now; none when it was not found.
    public var address: String?
    /// How it answered: "wifi", "tailscale" or "cable". None when it was not found, and
    /// from a kobo command too old to say, which only ever looked on Wi-Fi.
    public var via: String?
    /// The address it was saved at before, when it has moved.
    public var movedFrom: String?
    /// Its battery, read in the login that found it. None when it was not
    /// found, when it reports no battery, and from a kobo command too old
    /// to ask.
    public var battery: Battery?
}

/// What a reader's battery said when it was found on Wi-Fi.
///
/// Nothing on a reader plugged in by cable says how charged it is, so this
/// is only ever known for a reader that answered on Wi-Fi, and only as of
/// that answer.
public struct Battery: Decodable, Equatable, Sendable {
    /// Charge remaining, 0 to 100.
    public var percent: Int
    /// Taking power from a cable, which a full battery on one still is.
    public var charging: Bool

    public init(percent: Int, charging: Bool) {
        self.percent = percent
        self.charging = charging
    }
}

public struct FoundAnswer: Decodable, Equatable, Sendable {
    public var found: [FoundReader]
    public var saved: [SavedLink]
}

/// How far a first install has got, as the server sees it.
public enum SetupStage: String, Sendable {
    case writing, eject, finding, securing, ready
    case notFound = "not_found"
    case several
    case noNetwork = "no_network"
    case failed
    /// A stage this build has not heard of. The job is still followed and
    /// what it says is still shown; only the list of steps is left out.
    case unknown
}

public struct SetupProgress: Decodable, Equatable, Sendable {
    public var stage: SetupStage
    /// Seconds spent looking for the reader on Wi-Fi, and how many it is
    /// given.
    public var waited: Int
    public var limit: Int
    public var savedAs: String?
    /// Whether managing the reader was confirmed to be this computer's
    /// alone. Nil until it is known either way.
    public var secured: Bool?
    /// Things that did not go as planned and did not stop it, in sentences
    /// written for the owner.
    public var notes: [String]

    enum CodingKeys: String, CodingKey { case stage, waited, limit, savedAs, secured, notes }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        stage = SetupStage(rawValue: try container.decodeIfPresent(String.self, forKey: .stage) ?? "") ?? .unknown
        waited = try container.decodeIfPresent(Int.self, forKey: .waited) ?? 0
        limit = try container.decodeIfPresent(Int.self, forKey: .limit) ?? 300
        savedAs = try container.decodeIfPresent(String.self, forKey: .savedAs)
        secured = try container.decodeIfPresent(Bool.self, forKey: .secured)
        notes = try container.decodeIfPresent([String].self, forKey: .notes) ?? []
    }
}

public struct Computer: Decodable, Equatable, Sendable {
    /// The version of the kobo command that is answering.
    public var kobo: String
    public var os: String?
    /// The Cobalt release this computer would install, when it has one.
    public var release: String?
    /// Why it has none, in the command's words.
    public var releaseProblem: String?
    /// Whether this system can eject a reader for the owner.
    public var ejects: Bool
    public var uploadLimit: Int64?
    /// Whether this computer is on a network a reader could be found on.
    public var network: Bool?
    /// The installation an update would replace. Absent where the kobo
    /// command was not put there by the installer, and from a command too
    /// old to say.
    public var update: HostUpdate?

    enum CodingKeys: String, CodingKey { case kobo, os, release, releaseProblem, ejects, uploadLimit, network, update }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        kobo = try container.decode(String.self, forKey: .kobo)
        os = try container.decodeIfPresent(String.self, forKey: .os)
        release = try container.decodeIfPresent(String.self, forKey: .release)
        releaseProblem = try container.decodeIfPresent(String.self, forKey: .releaseProblem)
        ejects = try container.decodeIfPresent(Bool.self, forKey: .ejects) ?? false
        uploadLimit = try container.decodeIfPresent(Int64.self, forKey: .uploadLimit)
        network = try container.decodeIfPresent(Bool.self, forKey: .network)
        update = (try? container.decodeIfPresent(HostUpdate.self, forKey: .update)) ?? nil
    }
}

/// The Cobalt installed on this computer, as the installer left it.
public struct HostUpdate: Decodable, Equatable, Sendable {
    /// The channel it follows, which an update from here keeps to.
    public var channel: String
    /// The release that is selected, which is the one a newly opened
    /// window would be.
    public var installed: String
    /// Where the Mac app of that release is, when it has one.
    public var app: String?
    /// Whether the command that is answering is that release. It stops
    /// being so when an update finishes under a window that is still open.
    public var running: Bool
}

/// How the Cobalt on a reader compares with the release this computer has.
public enum Standing: String, Sendable {
    case absent, current, behind, ahead, unknown
}

public struct InstalledCobalt: Decodable, Equatable, Sendable {
    public var cobaltVersion: String
    public var channel: String?
}

public struct Reader: Decodable, Equatable, Sendable, Identifiable {
    /// Where the reader's storage is mounted, which is also how the server
    /// is told which reader is meant.
    public var volume: String
    public var model: String
    public var modelCode: String?
    public var firmware: String?
    public var supported: Bool
    /// Why Cobalt cannot be installed, written to follow a colon.
    public var refusal: String?
    public var untested: String?
    public var standing: Standing
    public var cobalt: InstalledCobalt?
    public var cobaltProblem: String?
    public var freeBytes: Int64?
    /// False when the system mounted the storage read-only. Nil when the
    /// server could not tell.
    public var writable: Bool?
    /// The name this computer saved the reader under, when it has.
    public var savedAs: String?
    /// Where on this model's screen its menu is: "bottom right" or
    /// "top left".
    public var menuCorner: String?
    /// The newest copy of the reader's Cobalt data on this computer.
    public var backup: ReaderBackup?
    /// What repair finds on the reader, in its own words. Empty when
    /// nothing is wrong or the server is too old to look.
    public var repair: [RepairFinding]

    public var id: String { volume }

    enum CodingKeys: String, CodingKey {
        case volume, model, modelCode, firmware, supported, refusal, untested, standing, cobalt, cobaltProblem, freeBytes, writable, savedAs, menuCorner, backup, repair
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        volume = try container.decode(String.self, forKey: .volume)
        model = try container.decodeIfPresent(String.self, forKey: .model) ?? "Kobo"
        modelCode = try container.decodeIfPresent(String.self, forKey: .modelCode)
        firmware = try container.decodeIfPresent(String.self, forKey: .firmware)
        supported = try container.decodeIfPresent(Bool.self, forKey: .supported) ?? false
        refusal = try container.decodeIfPresent(String.self, forKey: .refusal)
        untested = try container.decodeIfPresent(String.self, forKey: .untested)
        // A standing this build has not heard of is one it cannot act on,
        // which is what "unknown" already means.
        let named = try container.decodeIfPresent(String.self, forKey: .standing) ?? ""
        standing = Standing(rawValue: named) ?? .unknown
        cobalt = try container.decodeIfPresent(InstalledCobalt.self, forKey: .cobalt)
        cobaltProblem = try container.decodeIfPresent(String.self, forKey: .cobaltProblem)
        freeBytes = try container.decodeIfPresent(Int64.self, forKey: .freeBytes)
        writable = try container.decodeIfPresent(Bool.self, forKey: .writable)
        savedAs = try container.decodeIfPresent(String.self, forKey: .savedAs)
        menuCorner = try container.decodeIfPresent(String.self, forKey: .menuCorner)
        backup = try container.decodeIfPresent(ReaderBackup.self, forKey: .backup)
        repair = try container.decodeIfPresent([RepairFinding].self, forKey: .repair) ?? []
    }
}

/// A copy of a reader's Cobalt data that `kobo backup` made on this
/// computer: its folder, when it was taken and how much it holds.
public struct ReaderBackup: Decodable, Equatable, Sendable {
    public var folder: String
    /// When it was taken, as 2026-12-03T09:15:00Z.
    public var taken: String
    public var bytes: Int64
}

/// Something repair found on a reader. Fixable when repair itself can put
/// it right; the rest are for an install or for the owner.
public struct RepairFinding: Decodable, Equatable, Sendable {
    /// A name that stays put when the wording changes. Empty from a kobo
    /// command older than the names.
    public var kind: String
    /// The sentence `kobo repair` prints in a terminal.
    public var text: String
    public var fixable: Bool

    /// The sentence the window shows, in the window's own words where the
    /// terminal's names a command.
    public var said: String { RepairWords.sentence(kind: kind, text: text) }

    enum CodingKeys: String, CodingKey { case kind, text, fixable }

    public init(kind: String = "", text: String, fixable: Bool) {
        self.kind = kind
        self.text = text
        self.fixable = fixable
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        kind = try container.decodeIfPresent(String.self, forKey: .kind) ?? ""
        text = try container.decodeIfPresent(String.self, forKey: .text) ?? ""
        fixable = try container.decodeIfPresent(Bool.self, forKey: .fixable) ?? false
    }
}

/// What repair found and what it would change, before it changes it.
public struct RepairPlan: Decodable, Equatable, Sendable {
    public var found: [String]
    /// The name of each finding in `found`, in the same order. Empty from a
    /// kobo command older than the names.
    public var kinds: [String]
    public var lines: [String]

    /// What was found, in the window's own words.
    public var said: [String] {
        found.enumerated().map { index, text in
            RepairWords.sentence(kind: index < kinds.count ? kinds[index] : "", text: text)
        }
    }

    enum CodingKeys: String, CodingKey { case found, kinds, lines }

    public init(found: [String], kinds: [String] = [], lines: [String]) {
        self.found = found
        self.kinds = kinds
        self.lines = lines
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        found = try container.decodeIfPresent([String].self, forKey: .found) ?? []
        kinds = try container.decodeIfPresent([String].self, forKey: .kinds) ?? []
        lines = try container.decodeIfPresent([String].self, forKey: .lines) ?? []
    }
}

/// The window's words for what repair finds, where they differ from the
/// terminal's.
///
/// `kobo repair` tells a terminal which command fixes what it cannot, and a
/// person in the window has buttons for that instead. Only those findings
/// are reworded; the rest read the same in both places, and a name the
/// window does not know keeps the terminal's sentence.
public enum RepairWords {
    public static func sentence(kind: String, text: String) -> String {
        switch kind {
        case "program-incomplete":
            return "Some of Cobalt's program files are missing. Installing Cobalt again from here puts them back and keeps your apps and their data."
        case "nickelmenu-absent":
            return "NickelMenu is not installed, so there is no menu to start Cobalt from. Installing Cobalt from here puts it back."
        case "nickelmenu-maybe-removed":
            // Installing from the window leaves NickelMenu alone once its
            // marker is there, so the terminal is the honest way back.
            return "A firmware update may have removed NickelMenu. If Cobalt is not in the reader's menu after a restart, run kobo setup --menu in a terminal to put it back."
        default:
            return text
        }
    }
}

/// The queues the server runs work in. One job of each kind at a time.
public enum JobKind: String, Sendable {
    case reader, send, computer, other

    init(named: String?) {
        self = JobKind(rawValue: named ?? "") ?? .other
    }
}

public struct JobSummary: Decodable, Equatable, Sendable, Identifiable {
    public var id: Int
    public var kind: JobKind
    public var title: String
    public var running: Bool
    public var ok: Bool?
    public var volume: String?
    public var setup: SetupProgress?

    enum CodingKeys: String, CodingKey { case id, kind, title, running, ok, volume, setup }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(Int.self, forKey: .id)
        kind = JobKind(named: try container.decodeIfPresent(String.self, forKey: .kind))
        title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        running = try container.decodeIfPresent(Bool.self, forKey: .running) ?? false
        ok = try container.decodeIfPresent(Bool.self, forKey: .ok)
        volume = try container.decodeIfPresent(String.self, forKey: .volume)
        setup = try container.decodeIfPresent(SetupProgress.self, forKey: .setup)
    }
}

/// What a job has said since the offset it was asked from.
public struct JobReport: Decodable, Equatable, Sendable {
    public var id: Int
    public var kind: JobKind
    public var title: String
    public var running: Bool
    public var ok: Bool?
    public var code: Int?
    public var text: String
    public var next: Int
    public var volume: String?
    public var setup: SetupProgress?
    /// Why it failed, in the window's own words, when the server has them.
    public var reason: String?

    enum CodingKeys: String, CodingKey { case id, kind, title, running, ok, code, text, next, volume, setup, reason }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(Int.self, forKey: .id)
        kind = JobKind(named: try container.decodeIfPresent(String.self, forKey: .kind))
        title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        running = try container.decode(Bool.self, forKey: .running)
        ok = try container.decodeIfPresent(Bool.self, forKey: .ok)
        code = try container.decodeIfPresent(Int.self, forKey: .code)
        text = try container.decodeIfPresent(String.self, forKey: .text) ?? ""
        reason = try container.decodeIfPresent(String.self, forKey: .reason)
        next = try container.decode(Int.self, forKey: .next)
        volume = try container.decodeIfPresent(String.self, forKey: .volume)
        setup = try container.decodeIfPresent(SetupProgress.self, forKey: .setup)
    }
}

/// The dry run: what an install or a removal would change, before it does.
public struct Plan: Decodable, Equatable, Sendable {
    public var undo: Bool
    public var lines: [String]
    public var release: String?
    public var untested: String?

    enum CodingKeys: String, CodingKey { case undo, lines, release, untested }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        undo = try container.decodeIfPresent(Bool.self, forKey: .undo) ?? false
        lines = try container.decode([String].self, forKey: .lines)
        release = try container.decodeIfPresent(String.self, forKey: .release)
        untested = try container.decodeIfPresent(String.self, forKey: .untested)
    }
}

public struct JobStarted: Decodable, Equatable, Sendable {
    public var job: Int
}

/// One dictionary on a reader, under the name it is listed and removed by.
public struct ReaderDictionary: Decodable, Equatable, Sendable, Identifiable {
    public var name: String
    /// The language it answers for, as a code: en, pt-BR.
    public var language: String
    public var files: Int
    public var bytes: Int64
    /// How many of its files the reader will not load, being past its
    /// limits.
    public var unloaded: Int

    public var id: String { name }
}

/// A reader's dictionaries, and how much of what the reader loads they
/// take.
public struct Dictionaries: Decodable, Equatable, Sendable {
    public var dictionaries: [ReaderDictionary]
    public var files: Int
    public var bytes: Int64
    public var mostFiles: Int
    public var mostBytes: Int64
}

public struct ReportAnswer: Decodable, Equatable, Sendable {
    public var text: String
}

/// Whether a saved reader keeps Wi-Fi on in the Kobo reader, as the reader
/// itself said over Wi-Fi.
public struct ReaderWifi: Decodable, Equatable, Sendable {
    /// Nil when the reader answered and the setting could not be read, which
    /// is drawn as not knowing rather than as off.
    public var on: Bool?
    /// False on firmware without the setting, where writing it would look
    /// like it worked and change nothing.
    public var supported: Bool
    /// True when the setting has been changed and the Kobo reader has not
    /// started since, so it has not read the change yet.
    public var pendingRestart: Bool?

    public init(on: Bool?, supported: Bool, pendingRestart: Bool?) {
        self.on = on
        self.supported = supported
        self.pendingRestart = pendingRestart
    }
}

public struct Ejected: Decodable, Equatable, Sendable {
    public var ejected: Bool
}

public struct AppEntry: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var title: String
    public var label: String?
    public var summary: String
    /// The version on offer, or for an app only the reader knows about, the
    /// version it has.
    public var version: String
    public var installedVersion: String?
    public var updateAvailable: Bool
    public var minimumCobaltVersion: String?
    public var runsOnThisReader: Bool
    public var capabilities: [String]
    public var bytes: Int64?
    public var fits: Bool?

    enum CodingKeys: String, CodingKey {
        case id, title, label, summary, version, installedVersion, updateAvailable, minimumCobaltVersion, runsOnThisReader, capabilities, bytes, fits
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        title = try container.decodeIfPresent(String.self, forKey: .title) ?? id
        label = try container.decodeIfPresent(String.self, forKey: .label)
        summary = try container.decodeIfPresent(String.self, forKey: .summary) ?? ""
        version = try container.decodeIfPresent(String.self, forKey: .version) ?? ""
        installedVersion = try container.decodeIfPresent(String.self, forKey: .installedVersion)
        updateAvailable = try container.decodeIfPresent(Bool.self, forKey: .updateAvailable) ?? false
        minimumCobaltVersion = try container.decodeIfPresent(String.self, forKey: .minimumCobaltVersion)
        runsOnThisReader = try container.decodeIfPresent(Bool.self, forKey: .runsOnThisReader) ?? true
        capabilities = try container.decodeIfPresent([String].self, forKey: .capabilities) ?? []
        bytes = try container.decodeIfPresent(Int64.self, forKey: .bytes)
        fits = try container.decodeIfPresent(Bool.self, forKey: .fits)
    }
}

public struct AppsAnswer: Decodable, Equatable, Sendable {
    public var apps: [AppEntry]
}

public struct RemovedApp: Decodable, Equatable, Sendable {
    public var id: String
    public var title: String?
}

public struct AppRemoved: Decodable, Equatable, Sendable {
    public var apps: [AppEntry]
    public var removed: RemovedApp?
}

public struct Browser: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var title: String
    public var setUp: Bool
    /// Whether the extension in this browser has reached the kobo command,
    /// which is the only sign that the step in the browser was taken. A
    /// server from before it was told is read as not yet.
    public var contacted: Bool
    /// The one thing left to do in the browser itself, as the command
    /// prints it. Empty when nothing is left.
    public var step: String

    enum CodingKeys: String, CodingKey { case id, title, setUp, contacted, step }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        title = try container.decodeIfPresent(String.self, forKey: .title) ?? id
        setUp = try container.decodeIfPresent(Bool.self, forKey: .setUp) ?? false
        contacted = try container.decodeIfPresent(Bool.self, forKey: .contacted) ?? false
        step = try container.decodeIfPresent(String.self, forKey: .step) ?? ""
    }
}

public struct BrowsersAnswer: Decodable, Equatable, Sendable {
    public var browsers: [Browser]
    public var said: String?
}

public struct SavedReader: Decodable, Equatable, Sendable, Identifiable {
    public var name: String
    public var paired: Bool?
    public var id: String { name }
}

/// What a thing waiting for the reader is.
public enum WaitingKind: String, Sendable {
    case article, book, app
}

/// One thing kept on this computer for a reader that was not there to
/// take it.
public struct WaitingItem: Decodable, Equatable, Sendable, Identifiable {
    /// The name the server removes it by. A server from before things could
    /// be removed sends none, and the title stands in so a list can still
    /// be drawn.
    public var id: String
    public var title: String
    /// The name a book asks for on the card.
    public var file: String?
    public var kind: WaitingKind
    public var bytes: Int64?
    public var site: String?
    /// The saved reader it was sent to, when one was named.
    public var reader: String?
    /// A named destination that is no longer in the saved reader list.
    public var readerMissing: Bool
    /// When it began to wait, in seconds since 1970.
    public var since: Int?
    /// Whether the server said how to remove it.
    public var removable: Bool
    /// For files kept for an app, which app, such as `frame`.
    public var app: String?
    /// Why the reader would not take it the last time it was tried. It is
    /// tried again only when the owner sends the queue.
    public var refused: String?

    enum CodingKeys: String, CodingKey { case id, title, file, kind, bytes, site, reader, readerMissing, since, app, refused }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        title = try container.decode(String.self, forKey: .title)
        let named = try container.decodeIfPresent(String.self, forKey: .id)
        id = named ?? title
        removable = named != nil
        file = try container.decodeIfPresent(String.self, forKey: .file)
        // Everything that waited before books could was an article, and a
        // kind this app has not heard of is drawn as one rather than not
        // drawn.
        kind = try container.decodeIfPresent(String.self, forKey: .kind).flatMap(WaitingKind.init(rawValue:)) ?? .article
        bytes = try container.decodeIfPresent(Int64.self, forKey: .bytes)
        site = try container.decodeIfPresent(String.self, forKey: .site)
        reader = try container.decodeIfPresent(String.self, forKey: .reader)
        readerMissing = try container.decodeIfPresent(Bool.self, forKey: .readerMissing) ?? false
        since = try container.decodeIfPresent(Int.self, forKey: .since)
        app = try container.decodeIfPresent(String.self, forKey: .app)
        refused = try container.decodeIfPresent(String.self, forKey: .refused)
    }
}

/// Whether what is waiting is sent with the window closed.
public struct BackgroundSending: Decodable, Equatable, Sendable {
    /// False where this system has no service the command knows how to
    /// set up, and then `why` says what to do instead.
    public var supported: Bool
    public var on: Bool
    public var why: String?
}

/// The last time a reader took something that had been waiting.
public struct Reached: Decodable, Equatable, Sendable {
    public var reader: String?
    public var at: Int
}

public struct SendInfo: Decodable, Equatable, Sendable {
    public var readers: [SavedReader]
    public var waiting: [WaitingItem]
    /// Absent from a server that cannot send in the background at all.
    public var background: BackgroundSending?
    public var reached: Reached?
    /// What was sent, and what could not be, newest first.
    public var history: [SentItem]
    /// The last thing the server did to keep Sync on the reader answered.
    /// Absent from a server that does not keep it, and null until it has
    /// done something.
    public var helper: HelperSaid?

    /// With one saved reader the picker is hidden and the selection is empty.
    public func canSendWaiting(to chosen: String) -> Bool {
        let name = readers.count == 1 ? readers[0].name : chosen
        guard !name.isEmpty else { return false }
        return waiting.contains { !$0.readerMissing && ($0.reader == nil || $0.reader == name) }
    }

    enum CodingKeys: String, CodingKey { case readers, waiting, background, reached, history, helper }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        readers = try container.decodeIfPresent([SavedReader].self, forKey: .readers) ?? []
        waiting = try container.decodeIfPresent([WaitingItem].self, forKey: .waiting) ?? []
        background = try container.decodeIfPresent(BackgroundSending.self, forKey: .background)
        reached = try container.decodeIfPresent(Reached.self, forKey: .reached)
        history = try container.decodeIfPresent([SentItem].self, forKey: .history) ?? []
        helper = try container.decodeIfPresent(HelperSaid.self, forKey: .helper)
    }
}

/// One thing the server did to keep Sync on the reader answered, such as
/// starting its helper again or pairing the reader at a new address.
public struct HelperSaid: Decodable, Equatable, Sendable {
    /// Goes up with every new thing said, so one is shown once.
    public var id: Int
    public var said: String
    /// Something went wrong, rather than something was done.
    public var trouble: Bool

    public init(id: Int, said: String, trouble: Bool = false) {
        self.id = id
        self.said = said
        self.trouble = trouble
    }

    enum CodingKeys: String, CodingKey { case id, said, trouble }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(Int.self, forKey: .id)
        said = try container.decode(String.self, forKey: .said)
        trouble = try container.decodeIfPresent(Bool.self, forKey: .trouble) ?? false
    }
}

/// One thing sent to the reader, or one that could not be.
public struct SentItem: Decodable, Equatable, Sendable, Identifiable {
    /// Names this entry and no other.
    public var id: String
    /// When, in seconds since 1970.
    public var at: Int
    public var title: String
    /// The page it came from, for an article.
    public var url: String?
    public var site: String?
    /// "article" or "book".
    public var kind: String
    /// "sent" or "failed".
    public var outcome: String
    /// Why it failed, or something worth saying about a send.
    public var note: String?
    public var failed: Bool { outcome == "failed" }
}

/// One of the reader's apps as somewhere a file could go.
public struct SendApp: Decodable, Equatable, Sendable, Identifiable {
    public var name: String
    public var title: String
    public var purpose: String?
    /// What the app holds one of at a time, when sending replaces it.
    public var replaces: String?
    public var id: String { name }
}

/// A file the server has taken and is holding until it is told where to
/// send it.
public struct Upload: Decodable, Equatable, Sendable {
    public var upload: Int
    public var name: String
    public var bytes: Int64?
    public var app: SendApp?
    /// More than one app could take the file, so the owner chooses.
    public var choices: [SendApp]?
}

/// A picture of an app on the reader's screen.
public struct Shot: Decodable, Equatable, Sendable, Identifiable {
    /// What the server knows the picture by, and what it is asked for as.
    public var name: String
    public var caption: String
    public var width: Int
    public var height: Int

    public var id: String { name }

    enum CodingKeys: String, CodingKey { case name, caption, width, height }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        name = try container.decode(String.self, forKey: .name)
        caption = try container.decodeIfPresent(String.self, forKey: .caption) ?? ""
        // A reader's screen, which is what nearly every picture is of, when
        // the server does not say.
        width = try container.decodeIfPresent(Int.self, forKey: .width) ?? 1072
        height = try container.decodeIfPresent(Int.self, forKey: .height) ?? 1448
    }
}

public struct StoreLink: Decodable, Equatable, Sendable {
    public var label: String
    public var url: String
}

/// What `kobo connect` asks for to connect an app's account, so that the
/// window can ask the same things in a form.
public struct AccountForm: Decodable, Equatable, Sendable {
    /// The service the account is with: Home Assistant, Miniflux.
    public var service: String
    /// False for a service with one address, which nobody is asked for.
    public var asksServer: Bool
    public var serverExample: String
    /// True where the account is a name and a password and not a token.
    public var asksUsername: Bool
    /// Where the owner finds the token.
    public var hint: String
}

/// One thing to do before an app is of use, as `kobo apps setup` puts it.
public struct SetupStep: Decodable, Equatable, Sendable {
    public var text: String
    public var command: String?
    public var link: StoreLink?
}

/// An app as the store describes it, whatever reader is or is not plugged
/// in.
public struct StoreApp: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var title: String
    public var summary: String
    public var needs: [String]
    public var description: String
    public var version: String
    public var releaseNotes: String
    public var minimumCobaltVersion: String?
    public var access: [String]
    public var setup: [SetupStep]
    /// Present for an app whose account can be connected from here.
    public var account: AccountForm?
    public var shots: [Shot]

    enum CodingKeys: String, CodingKey {
        case id, title, summary, needs, description, version, releaseNotes, minimumCobaltVersion, access, setup, account, shots
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        title = try container.decodeIfPresent(String.self, forKey: .title) ?? id
        summary = try container.decodeIfPresent(String.self, forKey: .summary) ?? ""
        needs = try container.decodeIfPresent([String].self, forKey: .needs) ?? []
        description = try container.decodeIfPresent(String.self, forKey: .description) ?? ""
        version = try container.decodeIfPresent(String.self, forKey: .version) ?? ""
        releaseNotes = try container.decodeIfPresent(String.self, forKey: .releaseNotes) ?? ""
        minimumCobaltVersion = try container.decodeIfPresent(String.self, forKey: .minimumCobaltVersion)
        access = try container.decodeIfPresent([String].self, forKey: .access) ?? []
        setup = try container.decodeIfPresent([SetupStep].self, forKey: .setup) ?? []
        account = (try? container.decodeIfPresent(AccountForm.self, forKey: .account)) ?? nil
        shots = try container.decodeIfPresent([Shot].self, forKey: .shots) ?? []
    }
}

public struct StoreGroup: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var title: String
    public var apps: [String]
}

/// The whole store: every app the kobo command was built knowing, in the
/// groups the project's website lists them in. It needs no reader and no
/// network.
public struct Store: Decodable, Equatable, Sendable {
    public var groups: [StoreGroup]
    public var apps: [String: StoreApp]

    enum CodingKeys: String, CodingKey { case groups, apps }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        groups = try container.decodeIfPresent([StoreGroup].self, forKey: .groups) ?? []
        // The apps are keyed by id, and ids have hyphens in them that the
        // snake-case reading of keys would otherwise leave alone or mangle,
        // so the keys are read as they are written.
        let plain = try container.nestedContainer(keyedBy: AnyKey.self, forKey: .apps)
        var apps: [String: StoreApp] = [:]
        for key in plain.allKeys {
            let app = try plain.decode(StoreApp.self, forKey: key)
            apps[app.id] = app
        }
        self.apps = apps
    }

    private struct AnyKey: CodingKey {
        var stringValue: String
        var intValue: Int? { nil }
        init?(stringValue: String) { self.stringValue = stringValue }
        init?(intValue: Int) { nil }
    }
}

extension JSONDecoder {
    /// The decoder every answer goes through, in the app, the tests and the
    /// renders alike.
    static var wire: JSONDecoder {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return decoder
    }
}

public enum Wire {
    /// Decodes a reply the way the client does. Exposed for fixtures, so
    /// that a state drawn from one has been through the shipped decoding.
    public static func decode<Answer: Decodable>(_ type: Answer.Type, from data: Data) throws -> Answer {
        try JSONDecoder.wire.decode(type, from: data)
    }
}
