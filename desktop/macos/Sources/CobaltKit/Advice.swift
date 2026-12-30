import Foundation

// What the places say, apart from how they draw it.
//
// Each function here is a function of its arguments and nothing else, and
// each has a twin in the browser page's logic.mjs that is held to the same
// examples. The two front ends are read by the same people on different
// computers and must not disagree about what is true of a reader.

/// Which reader the Reader and Apps places are about.
public enum Chosen: Equatable, Sendable {
    case none
    /// `among` holds the others when there was a choice to make, so the
    /// place can offer to choose again.
    case one(Reader, among: [Reader])
    case several([Reader])

    public var reader: Reader? {
        if case .one(let reader, _) = self { return reader }
        return nil
    }
}

/// Why no reader is showing, when none is.
public enum Absence: Equatable, Sendable {
    /// At least one reader is mounted, so nothing is absent.
    case present
    /// A drive that looks like a reader is mounted and the system will not
    /// let the kobo command read it.
    case blocked(volume: String)
    /// A Kobo is on the USB bus with no drive, so Connect has not been
    /// tapped on its screen.
    case unconnected
    /// Nothing is plugged in, as far as can be told.
    case none
}

/// What the Reader place offers to do with one reader, and the reason when
/// the thing an owner would expect is not on offer.
///
/// What the reader has and what this computer has are facts and are shown
/// as facts. Nothing here restates them. `reason` is only ever why something
/// cannot be done: Cobalt cannot go on this reader, there is nothing here to
/// install, the reader is ahead of this computer, what is on it is damaged.
/// When everything is in order it is empty.
public struct ReaderAdvice: Equatable, Sendable {
    public enum Primary: Equatable, Sendable { case install, update }

    /// Why the expected action is missing, or nothing.
    public var reason: String
    /// The one thing to do next, when there is one.
    public var primary: Primary?
    /// Whether installing again is offered as a lesser action.
    public var repair: Bool
    /// Whether Cobalt can be taken off.
    public var removable: Bool
}

public enum Advice {
    /// One reader needs no choosing. With several, the one already chosen
    /// stays chosen for as long as it is plugged in, and nothing is chosen
    /// for the owner: installing onto the wrong one of two readers is not a
    /// mistake to make on their behalf.
    public static func chosen(among readers: [Reader], volume: String?) -> Chosen {
        guard let first = readers.first else { return .none }
        if readers.count == 1 { return .one(first, among: []) }
        if let chosen = readers.first(where: { $0.volume == volume }) { return .one(chosen, among: readers) }
        return .several(readers)
    }

    /// "No reader" covers three different things, and the advice for one is
    /// wrong for the others: telling somebody to plug in a reader that is
    /// plugged in and waiting for a tap, or one the system is keeping this
    /// program from reading, sends them to the cable when the answer is on
    /// the reader's screen or in System Settings.
    public static func absence(_ state: ServerState?) -> Absence {
        let mounted = state?.readers.count ?? 0
        if mounted > 0 { return .present }
        if let volume = state?.blocked.first { return .blocked(volume: volume) }
        if let attached = state?.attached, attached > mounted { return .unconnected }
        return .none
    }

    public static func standing(of reader: Reader, on computer: Computer?, language: DisplayLanguage = DisplayLanguage()) -> ReaderAdvice {
        let release = computer?.release
        let noRelease = computer?.releaseProblem ?? ""
        let refused = reader.supported ? "" : "Cobalt cannot be installed on this reader. \(Said.sentence(reader.refusal))"

        if let problem = reader.cobaltProblem, !problem.isEmpty {
            return ReaderAdvice(reason: problem, primary: release != nil && reader.supported ? .install : nil, repair: false, removable: true)
        }
        guard reader.cobalt != nil else {
            if !refused.isEmpty { return ReaderAdvice(reason: refused, primary: nil, repair: false, removable: false) }
            return release != nil
                ? ReaderAdvice(reason: "", primary: .install, repair: false, removable: false)
                : ReaderAdvice(reason: noRelease, primary: nil, repair: false, removable: false)
        }
        switch reader.standing {
        case .behind:
            return ReaderAdvice(reason: refused, primary: refused.isEmpty ? .update : nil, repair: false, removable: true)
        case .ahead:
            return ReaderAdvice(
                // Where the window can do the updating, it is not sent to
                // a terminal for it: the button is under the sentence.
                reason: language.format("Your Kobo runs a newer version of Cobalt than this Mac{0}.", release.map { " (\($0))" } ?? "")
                    + " " + language.text(computer?.update?.running == true ? "Update Cobalt on this Mac first." : "Run kobo update in Terminal first."),
                primary: nil,
                repair: false,
                removable: true
            )
        case .current:
            return ReaderAdvice(reason: "", primary: nil, repair: refused.isEmpty, removable: true)
        case .absent, .unknown:
            return ReaderAdvice(reason: noRelease, primary: nil, repair: false, removable: true)
        }
    }

    /// What is on the reader after a job that did not finish, said so that
    /// the owner knows where they stand before deciding what to do next.
    ///
    /// A failed install does not leave a half-installed Cobalt: setup writes
    /// beside the old copy and swaps, so the reader has what it had or what
    /// was being installed. Which of the two is read from the reader, not
    /// assumed. A reader that is no longer mounted cannot be read, and that
    /// is said too, because pulling the cable is the commonest reason a job
    /// fails.
    public static func afterFailure(volume: String?, state: ServerState?) -> String {
        guard let volume else { return "" }
        guard let reader = state?.readers.first(where: { $0.volume == volume }) else {
            return "Reconnect your Kobo and tap Connect to check the installation."
        }
        if let problem = reader.cobaltProblem, !problem.isEmpty {
            return "Cobalt is damaged. Reinstall it while your Kobo is connected."
        }
        if let cobalt = reader.cobalt {
            return "Cobalt \(cobalt.cobaltVersion) is on your Kobo."
        }
        return "Cobalt isn’t installed on your Kobo."
    }

    /// Why an app that is offered cannot be installed on this reader as it
    /// stands, or nothing when it can.
    public static func obstacle(to app: AppEntry, on reader: Reader?) -> String {
        if !app.runsOnThisReader { return "Needs Cobalt \(app.minimumCobaltVersion ?? "") or newer." }
        if app.fits == false {
            let free = reader?.freeBytes.map { "; the reader has \(fileSize($0)) free" } ?? ""
            return "Needs \(fileSize(app.bytes))\(free)."
        }
        return ""
    }

    /// A size as a person reads it.
    /// The Last backup fact: when and how much, or Never.
    public static func lastBackup(_ backup: ReaderBackup?, language: DisplayLanguage = DisplayLanguage()) -> String {
        guard let backup else { return language.text("Never") }
        let size = fileSize(backup.bytes)
        guard let taken = ISO8601DateFormatter().date(from: backup.taken) else { return size }
        return "\(taken.formatted(.dateTime.day().month().year().hour().minute().locale(language.locale ?? .current))), \(size)"
    }

    public static func fileSize(_ bytes: Int64?) -> String {
        guard let bytes, bytes >= 0 else { return "" }
        if bytes < 1000 { return "\(bytes) bytes" }
        let units = ["KB", "MB", "GB"]
        var value = Double(bytes) / 1000
        var unit = 0
        while value >= 1000, unit < units.count - 1 {
            value /= 1000
            unit += 1
        }
        let shown = value >= 100 ? String(Int(value.rounded(.toNearestOrAwayFromZero))) : String(format: "%.1f", value)
        return "\(shown) \(units[unit])"
    }

    /// Why a file cannot be handed over, or nothing when it can. Asked
    /// before the bytes are sent, because the server refuses an oversized
    /// file by closing the connection, and that arrives as a broken
    /// connection with no reason attached.
    public static func uploadRefusal(name: String?, size: Int64, limit: Int64?, language: DisplayLanguage = DisplayLanguage()) -> String {
        guard let name else { return "Choose a file to send." }
        if size == 0 { return language.format("{0} is empty. Choose a different file.", name) }
        if let limit, size > limit {
            return language.format("{0} is too large to send here. Use {1} in Terminal for files over {2}.", name, "kobo send", fileSize(limit))
        }
        return ""
    }

    /// Whether what was typed can be sent as a web address, and the address
    /// to send. The server checks again; this is so the owner is told before
    /// a request is made, in the field they typed in.
    public static func webAddress(_ typed: String?) -> (address: String, problem: String) {
        let address = (typed ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if address.isEmpty { return ("", "") }
        let lowered = address.lowercased()
        let scheme = lowered.hasPrefix("https://") ? 8 : lowered.hasPrefix("http://") ? 7 : 0
        let rest = address.dropFirst(scheme)
        if scheme == 0 || rest.isEmpty || address.contains(where: \.isWhitespace) {
            return ("", "Enter a web address that starts with http:// or https://.")
        }
        return (address, "")
    }

    /// The one step a browser still needs, taken apart for display.
    public struct BrowserStep: Equatable, Sendable {
        public var instruction: String
        public var paths: [String]
        public var notes: [String]
    }

    /// The command writes the step as "Chrome: do this and pick" followed by
    /// indented lines: the folder to pick, and sometimes a caution. The
    /// browser's name is already the row's heading, a folder is something to
    /// copy, and a caution is a sentence, so each is handed back as what it
    /// is.
    public static func browserStep(_ step: String?, title: String) -> BrowserStep {
        let lines = (step ?? "").split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        guard let head = lines.first else { return BrowserStep(instruction: "", paths: [], notes: []) }
        let prefix = "\(title): "
        let first = head.hasPrefix(prefix) ? String(head.dropFirst(prefix.count)) : head
        var paths: [String] = []
        var notes: [String] = []
        for line in lines.dropFirst() {
            if isPath(line) { paths.append(line) } else { notes.append(Said.sentence(line)) }
        }
        // An instruction that goes on to name a folder ends in "and pick";
        // what it picks is shown underneath, so the sentence is closed with
        // a colon.
        var instruction = Said.sentence(first)
        if !paths.isEmpty {
            if instruction.hasSuffix(".") { instruction.removeLast() }
            instruction += ":"
        }
        return BrowserStep(instruction: instruction, paths: paths, notes: notes)
    }

    /// How long ago something happened, in the roughest words that are
    /// still true. The kobo command lists the queue in the same words.
    public static func age(since: Int?, now: Date, language: DisplayLanguage = DisplayLanguage()) -> String {
        guard let since else { return "" }
        let seconds = max(0, Int(now.timeIntervalSince1970) - since)
        let (count, unit): (Int, String)
        switch seconds {
        case ..<90: return language.text("just now")
        case ..<3_570: (count, unit) = ((seconds + 30) / 60, "minute")
        case ..<84_600: (count, unit) = ((seconds + 1_800) / 3_600, "hour")
        default: (count, unit) = ((seconds + 43_200) / 86_400, "day")
        }
        if let locale = language.locale {
            let formatter = RelativeDateTimeFormatter()
            formatter.locale = locale
            let component: Calendar.Component = unit == "minute" ? .minute : unit == "hour" ? .hour : .day
            var components = DateComponents()
            components.setValue(-count, for: component)
            return formatter.localizedString(from: components)
        }
        return "\(count) \(unit)\(count == 1 ? "" : "s") ago"
    }

    /// When a reader last took something that had been waiting, as the one
    /// line under the reader's name. With several readers saved it says
    /// which, because the line stands under whichever is chosen.
    public static func lastReached(_ reached: Reached, readers: Int, now: Date, language: DisplayLanguage = DisplayLanguage()) -> String {
        let when = age(since: reached.at, now: now, language: language)
        if readers > 1, let reader = reached.reader, !reader.isEmpty {
            return language.format("“{0}” last reached {1}", reader, when)
        }
        return language.format("Last reached {0}", when)
    }

    /// The facts under a waiting thing's name: what it is, how large, where
    /// it came from, which reader it is for when that is not the only one,
    /// and how long it has waited. Only what is known is said.
    /// The line under something in the sent history: what it was, where
    /// from, and when, or that it was not sent.
    public static func sentFacts(_ item: SentItem, now: Date, language: DisplayLanguage = DisplayLanguage()) -> String {
        var facts: [String] = []
        if item.failed {
            facts.append(language.text("Not sent"))
        } else {
            facts.append(language.text(item.kind == "book" ? "Book" : "Article"))
            if let site = item.site, !site.isEmpty { facts.append(site) }
        }
        let age = age(since: item.at, now: now, language: language)
        if !age.isEmpty { facts.append(age) }
        return facts.joined(separator: " · ")
    }

    public static func waitingFacts(_ item: WaitingItem, readers: Int, now: Date, language: DisplayLanguage = DisplayLanguage()) -> String {
        var facts: [String] = []
        switch item.kind {
        case .article:
            facts.append(language.text("Article"))
            if let site = item.site, !site.isEmpty { facts.append(site) }
        case .book:
            let suffix = (item.file ?? "").split(separator: ".").last.map { $0.uppercased() } ?? ""
            facts.append(["EPUB", "PDF"].contains(suffix) ? suffix : language.text("Document"))
            if let bytes = item.bytes, bytes > 0 { facts.append(fileSize(bytes)) }
        case .app:
            if let bytes = item.bytes, bytes > 0 { facts.append(fileSize(bytes)) }
        }
        if readers > 1, let reader = item.reader, !reader.isEmpty { facts.append(language.format("for “{0}”", reader)) }
        if item.readerMissing { facts.append(language.text("Reader no longer saved. Pair it again to send.")) }
        let age = age(since: item.since, now: now, language: language)
        if !age.isEmpty { facts.append(age) }
        if let refused = item.refused, !refused.isEmpty {
            facts.append(language.text("Couldn’t send") + " · \(refused.hasSuffix(".") ? String(refused.dropLast()) : refused)")
        }
        return facts.joined(separator: " · ")
    }

    /// Only show the receipt inline. File preparation, network diagnostics
    /// and the list of files in a batch are still available in Details.
    public static func deliverySummary(_ output: String) -> String {
        let receipt = output.split(separator: "\n").last { line in
            line.hasPrefix("Sent ") || line.hasPrefix("Landed on ")
        }
        return receipt.map(String.init) ?? "Transfer complete."
    }

    /// What a finished send says when it ended with the thing kept and not
    /// gone, or nothing when it ended any other way.
    ///
    /// The command ends with how to send the queue from a terminal, which is
    /// no use to somebody looking at a button that does it. What is kept of
    /// its words is what waits and why.
    public static func keptWaiting(_ said: String) -> String? {
        kept(said)?.sentence
    }

    /// What a finished send left waiting, by the name the command gave it,
    /// or nothing when it ended any other way.
    public static func keptName(_ said: String) -> String? {
        kept(said)?.name
    }

    /// Whether what a finished send left waiting has gone to the reader
    /// since.
    ///
    /// The queue sends on its own once the reader is back, with nobody
    /// asking again, so a minute later the list below says the thing went
    /// while the note under the send still said it waited. It has gone when
    /// nothing waiting carries its name and the history has it sent after
    /// the send began. A name the history spells differently keeps the note,
    /// which is the old behaviour rather than a wrong one.
    public static func keptAndSinceSent(_ said: String, began: Date, waiting: [WaitingItem], history: [SentItem]) -> Bool {
        guard let name = keptName(said) else { return false }
        // A file is named with its size after it, "Tides.epub (1 KB)".
        func named(_ title: String) -> Bool { name == title || name.hasPrefix(title + " (") }
        if waiting.contains(where: { named($0.title) || ($0.file.map(named) ?? false) }) { return false }
        let since = Int(began.timeIntervalSince1970) - 1
        return history.contains { !$0.failed && $0.at >= since && named($0.title) }
    }

    private static func kept(_ said: String) -> (name: String, sentence: String)? {
        let opening = "Waiting for your Kobo: "
        let already = " is already waiting for your Kobo."
        for line in said.split(separator: "\n").map(String.init) {
            if let end = line.range(of: already) {
                let name = String(line[..<end.lowerBound])
                return (name, "\(name) is already in the queue.")
            }
            guard line.hasPrefix(opening) else { continue }
            let rest = line.dropFirst(opening.count)
            // What waits is everything up to the first sentence the command
            // adds after it, whichever that is.
            let endings: [(String, String)] = [
                (". Your Kobo did not answer.", "Queued until your Kobo reconnects · %@"),
                (". No reader is saved", "Set up a Kobo to send this item · %@"),
                (". It goes over", "Queued for your Kobo · %@"),
            ]
            let found = endings
                .compactMap { ending in rest.range(of: ending.0).map { ($0.lowerBound, ending.1) } }
                .min { $0.0 < $1.0 }
            guard let (end, sentence) = found else { return (String(rest), String(rest)) }
            let name = String(rest[..<end])
            return (name, sentence.replacingOccurrences(of: "%@", with: name))
        }
        return nil
    }

    /// The job to show in a place when the window opens: the one of that
    /// kind still running, or failing that nothing. A finished job is not
    /// brought back, since what it did is already reflected in everything
    /// else the window shows.
    /// What there is to know about a dictionary, under its name: the
    /// language it answers for, in words where the system has them, how
    /// large it is, and whether the reader will load all of it.
    public static func dictionaryFacts(_ dictionary: ReaderDictionary, locale: Locale = .current) -> String {
        var parts: [String] = []
        // "und" is what the command writes for a dictionary that does not
        // say which language it is for, and it is not a word to show.
        if !dictionary.language.isEmpty, dictionary.language != "und" {
            let code = dictionary.language
            parts.append(locale.localizedString(forIdentifier: code) ?? code)
        }
        if dictionary.files > 1 { parts.append("\(dictionary.files) files") }
        parts.append(fileSize(dictionary.bytes))
        if dictionary.unloaded >= dictionary.files, dictionary.files > 0 {
            parts.append("not loaded, past the reader’s limits")
        } else if dictionary.unloaded > 0 {
            parts.append("\(dictionary.unloaded) of its files not loaded, past the reader’s limits")
        }
        return parts.joined(separator: " · ")
    }

    public static func runningJob(_ jobs: [JobSummary], kind: JobKind) -> JobSummary? {
        jobs.first { $0.kind == kind && $0.running }
    }

    private static func isPath(_ line: String) -> Bool {
        if line.hasPrefix("/") || line.hasPrefix("~/") { return true }
        let start = Array(line.prefix(3))
        return start.count == 3 && start[0].isASCII && start[0].isLetter && start[1] == ":" && start[2] == "\\"
    }
}

/// The three places, in the order the sidebar lists them.
public enum Place: String, CaseIterable, Identifiable, Sendable {
    case reader, apps, send

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .reader: return "Reader"
        case .apps: return "Apps"
        case .send: return "Send to Kobo"
        }
    }

    /// The place a saved name stands for. Anything unrecognised is Reader,
    /// which is where the window opens. Setting up a browser was a place of
    /// its own until it moved into Settings, and a window last left there
    /// opens on Send, which is where the browsers are now listed.
    public init(named: String?) {
        if named == "browser" {
            self = .send
            return
        }
        self = Place(rawValue: named ?? "") ?? .reader
    }
}

/// Keep waiting through the disconnection of a previous reader. A replacement
/// can reuse the same Finder volume name after the first one is ejected.
public struct ReaderArrival: Equatable, Sendable {
    private var previous: Set<String>

    public init(_ readers: [Reader]) {
        previous = Set(readers.map(\.volume))
    }

    public mutating func arrived(_ readers: [Reader]) -> Bool {
        let volumes = Set(readers.map(\.volume))
        previous.formIntersection(volumes)
        return !volumes.isSubset(of: previous)
    }
}
