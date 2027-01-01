import Foundation
import ImageIO

/// One answer the window keeps, with when it arrived and whether it is
/// being asked again. The last answer stays on screen while a new one is
/// fetched, so a panel does not blank every time it looks again.
public struct Reading<Value: Equatable & Sendable>: Equatable, Sendable {
    public var value: Value?
    public var at: Date?
    fileprivate var request: UUID?
    public var busy: Bool {
        get { request != nil }
        set { request = newValue ? UUID() : nil }
    }
    // Keep the previous failure if a refresh is cancelled, but don't show
    // it alongside an active retry or the cached data's loading indicator.
    private var lastProblem = ""
    public var problem: String {
        get { busy ? "" : lastProblem }
        set { lastProblem = newValue }
    }

    public init(value: Value? = nil, at: Date? = nil) {
        self.value = value
        self.at = at
    }
}

/// What the window knows about a reader's apps and settings, for the app
/// panels and the Reader settings pane.
public struct PanelsDesk: Equatable, Sendable {
    /// The saved reader everything here is about.
    public var reader = ""
    public var installed = Reading<[String]>()
    public var sleep = Reading<SleepSettings>()
    public var updates = Reading<UpdateChoices>()
    public var releases = Reading<ReleaseNotes>()
    public var zone = Reading<ReaderTimeZone>()
    public var zones: [TimeZoneChoice] = []
    public var frame = Reading<FrameShelf>()
    public var scores = Reading<ScoreShelf>()
    public var notes = Reading<NoteShelf>()
    public var vaults: [FoundVault] = []
    public var birds = Reading<BirdsListener>()
    public var stats = Reading<ReadingStats>() {
        didSet {
            if stats.value != oldValue.value { statsPicture = nil }
        }
    }
    /// The picture and its cache identity change together, even on two
    /// refreshes within the same second.
    public var statsPicture: Data? {
        didSet {
            if statsPicture != oldValue { statsPictureID = UUID() }
        }
    }
    public private(set) var statsPictureID = UUID()
    public var sync = Reading<SyncState>()
    public var paperterm = Reading<PapertermState>()
    /// Set when the owner asked for a terminal while a stream was already
    /// sharing on Paperterm's port: a second one would find the port taken.
    public var streamInTheWay = false
    /// A terminal is to open once the pairing or the stopping that is
    /// running now has worked: the helper action that was started, so a
    /// stop can be followed by a pairing and a pairing is not repeated.
    var terminalOwedAfter: String?
    var terminalOwed: Bool { terminalOwedAfter != nil }
    public var scoreModels = Reading<ScoreModels>()
    /// The score being made from a recording, until it is sent or put away.
    public var draft: ScoreDraft?
    /// Sleep pictures fetched to show, by name.
    public var pictures: [String: Data] = [:]
    /// What a removal of Frame's photos left waiting in the queue, by the
    /// name the queue gives it, while the reader did not answer.
    public var frameWaiting: String?
    /// Small copies of Frame's photos, by photo id.
    public var thumbnails: [String: Data] = [:]
    /// Frame's photos waiting for a small copy, fetched one at a time for
    /// the same reason as the sleep pictures.
    var thumbnailsWaiting: [FramePhoto] = []
    var fetchingThumbnail = false
    /// Pictures waiting to be fetched, and whether one is being fetched:
    /// they are fetched one at a time, because each is a connection to a
    /// reader with one processor, and a dozen at once starve all of them.
    var picturesWaiting: [String] = []
    var fetchingPicture = false
    /// The change that has been asked for and not answered, by its name,
    /// such as `sleep.after`.
    public var changing: String?
    /// Why the last change did not happen.
    public var problem = ""
    /// What the Kobo's Cobalt found when it was asked to check for a newer
    /// release, in the command's own sentence. Empty until it is asked.
    public var updateSaid = ""
    /// Why that check was not made: a Cobalt too old to be asked, or one
    /// that is not open. Kept apart from `problem`, which is drawn with the
    /// switches, because this belongs beside the button that asked.
    public var updateProblem = ""
    /// The push or helper job a panel started, and which panel.
    public var job: FollowedJob?
    public var jobFor: PanelApp?
    /// True for a job that is Settings' rather than a panel's: sending
    /// sleep pictures.
    public var jobForSettings = false
    /// True for a job Music Stand's Listen section started: making a
    /// score, sending it, or setting up the models. It is shown there
    /// rather than beside the files chosen to send.
    public var jobForListening = false
    /// Why the Listen section's last request did not start.
    public var listenProblem = ""
    /// The job is a backup, restore or repair of the Kobo.
    public var jobForBackup = false
    public var lastBackup = Reading<LastBackup>()

    public init() {}
}

/// Remembers which apps each saved reader had when it was last asked, so
/// the sidebar can show their panels while the reader is asleep.
public enum PanelMemory {
    /// Replaced in tests and renders with a suite of their own.
    nonisolated(unsafe) public static var defaults: UserDefaults = .standard

    private static func key(_ reader: String) -> String { "installedApps.\(reader)" }

    public static func apps(of reader: String) -> (apps: [String], at: Date)? {
        guard let held = defaults.dictionary(forKey: key(reader)),
              let apps = held["apps"] as? [String],
              let at = held["at"] as? Double else { return nil }
        return (apps, Date(timeIntervalSince1970: at))
    }

    public static func remember(_ apps: [String], of reader: String, at date: Date) {
        defaults.set(["apps": apps, "at": date.timeIntervalSince1970], forKey: key(reader))
    }

    /// The notes folder the owner sends to Vault on a reader.
    public static func notesFolder(of reader: String) -> String? {
        defaults.string(forKey: "notesFolder.\(reader)")
    }

    public static func setNotesFolder(_ path: String?, of reader: String) {
        defaults.set(path, forKey: "notesFolder.\(reader)")
    }

    /// What Frame held on a reader when it was last read, and when.
    public static func frame(of reader: String) -> (shelf: FrameShelf, at: Date)? {
        guard let held = defaults.dictionary(forKey: "frame.\(reader)"),
              let data = held["shelf"] as? Data,
              let at = held["at"] as? Double,
              let shelf = try? JSONDecoder().decode(FrameShelf.self, from: data) else { return nil }
        return (shelf, Date(timeIntervalSince1970: at))
    }

    public static func remember(frame shelf: FrameShelf, of reader: String, at date: Date) {
        guard let data = try? JSONEncoder().encode(shelf) else { return }
        defaults.set(["shelf": data, "at": date.timeIntervalSince1970], forKey: "frame.\(reader)")
    }
}

extension Companion {
    /// The saved reader the panels and the Reader settings are about: the
    /// one chosen to send to, or the only one, or the first.
    public var panelReader: String? {
        if !send.reader.isEmpty { return send.reader }
        return saved.first?.name ?? send.info?.readers.first?.name
    }

    /// The saved readers a send from a panel can go to, the panel's own
    /// first. More than one is a question for the owner before each send,
    /// because photos meant for one reader have no business on another.
    public var sendableReaders: [String] {
        let names = send.info?.readers.map(\.name) ?? saved.map(\.name)
        let own = panels.reader
        return names.contains(own) ? [own] + names.filter { $0 != own } : names
    }

    /// The apps the panel reader has, as last known: asked over Wi-Fi, or
    /// read off the cable when it is the reader plugged in.
    public var installedToolIDs: [String] {
        var ids = panels.installed.value ?? []
        if let plugged = apps.installed, toolsMatchStore {
            ids += plugged.map(\.id)
        }
        return Array(Set(ids)).sorted()
    }

    public var panelApps: [PanelApp] { PanelApp.shown(for: installedToolIDs) }

    public struct ToolGroup: Identifiable {
        public let id: String
        public let tools: [PanelApp]
    }

    public var toolGroups: [ToolGroup] {
        guard panelReader != nil else { return [] }
        let connections: [PanelApp] = [.mirror, .sidekick, .deck, .paperterm, .syncthing, .readlater]
        let installed = panelApps
        let content = installed.filter { !connections.contains($0) }.sorted { $0.title < $1.title }
        return [
            // Books is part of Cobalt, so every reader has reading stats.
            ToolGroup(id: "Reader Tools", tools: [.stats, .receive] + content),
            ToolGroup(id: "Connections", tools: connections.filter(installed.contains) + [.access])
        ]
    }

    public var readerTools: [PanelApp] { toolGroups.flatMap(\.tools) }

    public var toolsMatchStore: Bool {
        guard let panelReader else { return false }
        switch appsTarget {
        case .wifi(let name): return name == panelReader
        case .cable(let device):
            return (device.savedAs ?? saved.first { $0.volume == device.volume }?.name) == panelReader
        case nil: return false
        }
    }

    /// The app panel the window shows in front of the place, when it shows
    /// one. A panel stays open only while the reader it is for has the
    /// app: choosing another reader can take it away. While one is shown
    /// the place behind it is out of sight, and what the menus would do to
    /// that place waits until the owner goes back to it.
    public var shownPanel: PanelApp? {
        guard let panel, link == .connected, readerTools.contains(panel) else { return nil }
        return panel
    }

    /// Points the panels at the panel reader, bringing back what was known
    /// of its apps. Called whenever the state is read.
    public func settlePanels() {
        let name = panelReader ?? ""
        guard name != panels.reader else { return }
        var fresh = PanelsDesk()
        fresh.reader = name
        fresh.job = panels.job
        fresh.jobFor = panels.jobFor
        fresh.zones = panels.zones
        if let known = PanelMemory.apps(of: name) {
            fresh.installed = Reading(value: known.apps, at: known.at)
        }
        if let known = PanelMemory.frame(of: name) {
            fresh.frame = Reading(value: known.shelf, at: known.at)
        }
        panels = fresh
    }

    /// Asks the reader which apps it has, and remembers the answer.
    public func loadPanelApps() async {
        settlePanels()
        let name = panels.reader
        guard !name.isEmpty else { return }
        let answer = await ask(\.installed, "apps") { (answer: AppsOverWifi) in answer.apps }
        if let answer, panels.reader == name {
            PanelMemory.remember(answer.apps, of: name, at: clock)
        }
    }

    /// Brings the sidebar's panels into line with apps just read off the
    /// reader the Apps place is about, when it is also the panel reader.
    ///
    /// The panels keep their own list, asked over Wi-Fi and remembered per
    /// reader. An install or a removal from the Apps place does not touch
    /// that list, so without this a removed app kept its panel and a new
    /// one had none until the panels next asked.
    func panelAppsRead(_ installed: [AppEntry], on target: AppsTarget) {
        settlePanels()
        let name: String?
        switch target {
        case .wifi(let saved): name = saved
        case .cable(let reader): name = reader.savedAs ?? saved.first { $0.volume == reader.volume }?.name
        }
        guard let name, !name.isEmpty, name == panels.reader else { return }
        let ids = installed.map(\.id)
        panels.installed = Reading(value: ids, at: clock)
        PanelMemory.remember(ids, of: name, at: clock)
    }

    public func loadScoreModels() async {
        await ask(\.scoreModels, "scoremodels", ofReader: false) { (answer: ScoreModels) in answer }
    }

    /// Makes a score from `recording` as a job: the recording is copied
    /// into one drop folder, and the pages are made in another, which is
    /// what is sent once the owner has looked at them.
    public func makeScore(from recording: URL, title: String, band: Bool, part: String) async {
        guard let client, panels.job?.running != true else { return }
        panels.listenProblem = ""
        do {
            let source = try await client.newDrop()
            let copied = URL(fileURLWithPath: source.folder, isDirectory: true).appendingPathComponent(recording.lastPathComponent)
            try? FileManager.default.removeItem(at: copied)
            try FileManager.default.copyItem(at: recording, to: copied)
            let into = try await client.newDrop()
            let id = try await client.makeScore(drop: source.drop, into: into.drop, title: title, band: band, part: part)
            panels.draft = ScoreDraft(into: into.drop, title: title, band: band, made: nil)
            startPanelJob(id, for: .musicstand, title: "Making the score", listening: true)
        } catch {
            panels.listenProblem = heard(error).sentence
        }
    }

    /// Sends the score that was made to Music Stand, as one score.
    public func sendScore(to reader: String? = nil) async {
        guard let client, panels.job?.running != true, let draft = panels.draft, draft.made != nil,
              !panels.reader.isEmpty else { return }
        panels.listenProblem = ""
        do {
            let id = try await client.push(app: "musicstand", drop: draft.into, reader: reader ?? panels.reader)
            panels.draft = nil
            startPanelJob(id, for: .musicstand, title: Self.pushTitle("musicstand"), listening: true)
        } catch {
            panels.listenProblem = heard(error).sentence
        }
    }

    /// Puts the score that was made away without sending it.
    public func discardScore() {
        guard panels.job?.running != true else { return }
        panels.draft = nil
    }

    public func loadSleep() async {
        guard panels.changing == nil else { return }
        await ask(\.sleep, "sleep") { (answer: SleepSettings) in answer }
    }
    public func loadUpdates() async {
        guard panels.changing == nil else { return }
        let prior = panels.updates.value?.channel
        let current = await ask(\.updates, "updates") { (answer: UpdateChoices) in answer }
        if let current, prior != current.channel {
            panels.updateSaid = ""
            panels.updateProblem = ""
        }
    }
    public func loadReleases() async { await ask(\.releases, "notes") { (answer: ReleaseNotes) in answer } }
    public func loadLastBackup() async { await ask(\.lastBackup, "lastbackup") { (answer: LastBackup) in answer } }
    public func loadZone() async { await ask(\.zone, "timezone") { (answer: ReaderTimeZone) in answer } }
    /// Asks the reader what Frame holds, and keeps the answer so that a
    /// reader asleep later is shown as it was when last read, with when.
    public func loadFrame() async {
        let name = panels.reader
        if let shelf = await ask(\.frame, "frame", keep: { (answer: FrameShelf) in answer }), panels.reader == name {
            PanelMemory.remember(frame: shelf, of: name, at: clock)
        }
    }

    /// Takes the chosen photos off Frame in one change, or keeps the
    /// change in the queue for a reader that did not answer.
    public func removeFramePhotos(_ ids: [String]) async {
        guard !ids.isEmpty else { return }
        panels.frameWaiting = nil
        await changeReader("frame.rm", to: ids.joined(separator: ","))
        if let shelf = panels.frame.value, let at = panels.frame.at {
            PanelMemory.remember(frame: shelf, of: panels.reader, at: at)
        }
    }

    /// Fetches a small copy of one Frame photo to show, once.
    ///
    /// The reader sends the photo as Frame shows it, a full screen's worth;
    /// only a copy a few hundred points across is kept, here and on disk,
    /// filed under the photo and its size. The panel opening again finds it
    /// there and asks the reader for nothing.
    public func loadThumbnail(_ photo: FramePhoto) async {
        guard client != nil, panels.thumbnails[photo.id] == nil, !panels.reader.isEmpty else { return }
        let reader = panels.reader
        if let kept = ThumbnailShelf.read(photo, of: reader) {
            panels.thumbnails[photo.id] = kept
            return
        }
        guard !panels.thumbnailsWaiting.contains(where: { $0.id == photo.id }) else { return }
        panels.thumbnailsWaiting.append(photo)
        guard !panels.fetchingThumbnail else { return }
        panels.fetchingThumbnail = true
        defer { if panels.reader == reader { panels.fetchingThumbnail = false } }
        while let client, panels.reader == reader, !panels.thumbnailsWaiting.isEmpty {
            let next = panels.thumbnailsWaiting.removeFirst()
            guard let data = try? await client.sleepPicture(named: next.pictureName, reader: reader) else {
                // A reader that stopped answering is asked again when the
                // panel next opens, not once for every photo meanwhile.
                panels.thumbnailsWaiting.removeAll()
                break
            }
            guard panels.reader == reader, let small = ThumbnailShelf.shrink(data) else { continue }
            panels.thumbnails[next.id] = small
            ThumbnailShelf.keep(small, for: next, of: reader)
        }
    }
    /// Asks the reader what has been read, then has the picture drawn from
    /// the answer. A reader that does not answer is shown by its last
    /// numbers, which the command keeps on this Mac.
    public func loadStats() async {
        settlePanels()
        let name = panels.reader
        guard let client, let stats = await ask(\.stats, "stats", keep: { (answer: ReadingStats) in answer }) else { return }
        do {
            let picture = try await client.statsPicture(reader: name)
            guard panels.reader == name, panels.stats.value == stats else { return }
            panels.statsPicture = picture
        } catch {
            guard panels.reader == name, !Task.isCancelled else { return }
            panels.stats.problem = heard(error).sentence
        }
    }
    public func loadScores() async { await ask(\.scores, "musicstand") { (answer: ScoreShelf) in answer } }
    public func loadNotes() async { await ask(\.notes, "vault") { (answer: NoteShelf) in answer } }
    public func loadBirds() async { await ask(\.birds, "birds", ofReader: false) { (answer: BirdsListener) in answer } }
    public func loadSync() async { await ask(\.sync, "sync", ofReader: false) { (answer: SyncState) in answer } }
    public func loadPaperterm() async { await ask(\.paperterm, "paperterm", ofReader: false) { (answer: PapertermState) in answer } }

    /// Opens a Terminal window sharing a session with Paperterm.
    ///
    /// Asks first, because what it finds decides what comes before the
    /// window. A stream already sharing on the port is said, not doubled:
    /// the second would stop at once on a port in use. A pairing that no
    /// longer reaches this Mac, or none at all, is made over Wi-Fi first,
    /// and the window opens once it has worked. Otherwise the window opens
    /// at once.
    public func openPaperterm() async {
        guard panels.job?.running != true else { return }
        panels.problem = ""
        panels.streamInTheWay = false
        await loadPaperterm()
        guard let state = panels.paperterm.value else { return }
        await goTowardsTerminal(state, justPaired: false)
    }

    /// What comes next on the way to a terminal, from what Paperterm's
    /// status says now.
    enum PapertermStep: Equatable {
        case streamInTheWay
        case portTaken(String)
        case pair
        case open
    }

    /// Decides the next step the same way whether the owner has just asked
    /// or a stream has just been stopped for them. A pairing that has just
    /// worked is not made again: the reader was reached a moment ago, and
    /// asking twice would go round for as long as the status lags.
    static func papertermStep(_ state: PapertermState, justPaired: Bool) -> PapertermStep {
        if state.running != nil { return .streamInTheWay }
        if let other = state.listener { return .portTaken(portTaken(other, port: state.port)) }
        if !state.reaches, !justPaired { return .pair }
        return .open
    }

    private func goTowardsTerminal(_ state: PapertermState, justPaired: Bool) async {
        switch Self.papertermStep(state, justPaired: justPaired) {
        case .streamInTheWay: panels.streamInTheWay = true
        case .portTaken(let sentence): panels.problem = sentence
        case .pair: await owe(.paperterm, "pair")
        case .open: openTerminal(state)
        }
    }

    /// Stops the stream that was in the way, then opens a fresh one.
    public func stopStreamAndOpen() async {
        guard panels.job?.running != true else { return }
        panels.streamInTheWay = false
        await owe(.paperterm, "stop")
    }

    /// Leaves the stream that was in the way running.
    public func keepStream() {
        panels.streamInTheWay = false
    }

    /// Starts a Paperterm job with a terminal owed at its end.
    private func owe(_ app: PanelApp, _ action: String) async {
        panels.terminalOwedAfter = action
        await helper(app, action)
        if panels.job?.running != true || panels.jobFor != app {
            panels.terminalOwedAfter = nil
        }
    }

    /// Goes on towards the terminal a finished Paperterm job was owed,
    /// when it worked.
    ///
    /// Stopping a stream says nothing about whether the reader can reach
    /// this Mac, so the status is read again and the same steps are taken
    /// as when the owner first asked: a pairing that has gone stale is made
    /// again before the window opens.
    ///
    /// The job's own last words tell the owner to run the command the
    /// window is about to run for them, so the job is put away rather than
    /// left saying so.
    private func papertermJobFinished() async {
        let owed = panels.terminalOwedAfter
        panels.terminalOwedAfter = nil
        await loadPaperterm()
        guard let owed, panels.job?.ok == true, let state = panels.paperterm.value else { return }
        panels.job = nil
        panels.jobFor = nil
        await goTowardsTerminal(state, justPaired: owed == "pair")
    }

    private func openTerminal(_ state: PapertermState) {
        do {
            try showTerminal(state.launcher, ["stream", "terminal"])
        } catch {
            panels.problem = "Terminal did not open."
        }
    }

    static func portTaken(_ listener: PortListener, port: Int) -> String {
        guard let name = listener.name else { return "Port \(port) is in use." }
        return "Port \(port) is in use by \(name)."
    }

    public func loadZones() async {
        guard panels.zones.isEmpty, let client else { return }
        if let list: TimeZoneList = try? await client.read("zones") {
            panels.zones = list.zones
        }
    }

    public func loadVaults() async {
        guard let client else { return }
        if let found: FoundVaults = try? await client.read("vaults") {
            panels.vaults = found.vaults
        }
    }

    /// Asks one question and keeps the answer in `slot`, answering what
    /// came back so a caller can do more with it.
    @discardableResult
    private func ask<Answer: Decodable & Sendable, Kept: Equatable & Sendable>(
        _ slot: WritableKeyPath<PanelsDesk, Reading<Kept>>,
        _ what: String,
        ofReader: Bool = true,
        keep: (Answer) -> Kept
    ) async -> Answer? {
        guard let client else { return nil }
        // The reader may have changed since the state was last read: the
        // list of readers to send to also names it.
        settlePanels()
        let name = panels.reader
        if ofReader, name.isEmpty { return nil }
        guard !panels[keyPath: slot].busy else { return nil }
        // What it said last stays until this answer replaces it: a
        // question given up half way leaves the last word standing.
        let request = UUID()
        panels[keyPath: slot].request = request
        do {
            let answer: Answer = try await client.read(what, reader: ofReader ? name : nil)
            // A completed write has already replaced the pending read with
            // the reader’s newer answer. Never undo it with an older reply.
            guard panels.reader == name, panels[keyPath: slot].request == request else { return nil }
            panels[keyPath: slot] = Reading(value: keep(answer), at: clock)
            return answer
        } catch {
            guard panels.reader == name, panels[keyPath: slot].request == request else { return nil }
            panels[keyPath: slot].request = nil
            // A question given up because its panel closed has no answer
            // to report; the panel asks again when it opens.
            if Task.isCancelled || error is CancellationError || (error as? URLError)?.code == .cancelled { return nil }
            panels[keyPath: slot].problem = heard(error).sentence
            return nil
        }
    }

    /// Changes one of the reader's settings with its `kobo` command and
    /// keeps what the reader then holds.
    public func changeReader(_ what: String, to value: String) async {
        guard let client, panels.changing == nil, !panels.reader.isEmpty else { return }
        let name = panels.reader
        if what == "updates.channel" || what == Self.updateNow {
            panels.updateSaid = ""
            panels.updateProblem = ""
        }
        panels.changing = what
        panels.problem = ""
        defer { if panels.reader == name { panels.changing = nil } }
        do {
            switch what.split(separator: ".").first.map(String.init) ?? "" {
            case "sleep", "wallpaper":
                let changed: Changed<SleepSettings> = try await client.changeReader(what, to: value, reader: name)
                if panels.reader == name, let now = changed.now {
                    panels.sleep = Reading(value: now, at: clock)
                    if what == "sleep.appearance", now.appearance != value {
                        panels.sleep.problem = "Couldn’t confirm the screen appearance. Refresh to check your Kobo."
                    }
                }
            case "updates":
                let changed: Changed<UpdateChoices> = try await client.changeReader(what, to: value, reader: name)
                if panels.reader == name, let now = changed.now {
                    panels.updates = Reading(value: now, at: clock)
                    if what == "updates.channel", now.channel != value {
                        panels.updates.problem = "Your Kobo still reports the \(now.channel) channel. Refresh and try again."
                    }
                }
                if panels.reader == name, what == Self.updateNow {
                    panels.updateSaid = changed.said
                    panels.updateProblem = ""
                }
            case "timezone":
                let changed: Changed<ReaderTimeZone> = try await client.changeReader(what, to: value, reader: name)
                if panels.reader == name, let now = changed.now { panels.zone = Reading(value: now, at: clock) }
            case "frame":
                let changed: Changed<FrameShelf> = try await client.changeReader(what, to: value, reader: name)
                if panels.reader == name, let now = changed.now { panels.frame = Reading(value: now, at: clock) }
                if panels.reader == name, changed.kept { panels.frameWaiting = Advice.keptName(changed.said) }
            case "musicstand":
                let changed: Changed<ScoreShelf> = try await client.changeReader(what, to: value, reader: name)
                if panels.reader == name, let now = changed.now { panels.scores = Reading(value: now, at: clock) }
            case "vault":
                let changed: Changed<NoteShelf> = try await client.changeReader(what, to: value, reader: name)
                if panels.reader == name, let now = changed.now { panels.notes = Reading(value: now, at: clock) }
            default:
                return
            }
        } catch {
            guard panels.reader == name else { return }
            if what == Self.updateNow {
                panels.updateSaid = ""
                panels.updateProblem = heard(error).sentence
            } else {
                panels.problem = heard(error).sentence
            }
        }
    }

    /// The change that asks a Kobo's Cobalt to check for a newer release.
    public static let updateNow = "updates.now"

    /// Asks the Kobo's Cobalt to check for a newer release now. What it
    /// finds it installs by itself, as it would have in a few hours.
    public func askForUpdate() async {
        await changeReader(Self.updateNow, to: "")
    }

    /// Fetches one sleep picture to show, once.
    public func loadSleepPicture(_ name: String) async {
        guard client != nil, panels.pictures[name] == nil, !panels.reader.isEmpty, name != "cobalt" else { return }
        let reader = panels.reader
        if cacheWallpapers, let kept = PictureShelf.read(name, of: reader) {
            panels.pictures[name] = kept
            return
        }
        guard !panels.picturesWaiting.contains(name) else { return }
        panels.picturesWaiting.append(name)
        guard !panels.fetchingPicture else { return }
        panels.fetchingPicture = true
        defer { if panels.reader == reader { panels.fetchingPicture = false } }
        while let client, panels.reader == reader, !panels.picturesWaiting.isEmpty {
            let next = panels.picturesWaiting.removeFirst()
            if let data = try? await client.sleepPicture(named: next, reader: reader), panels.reader == reader {
                panels.pictures[next] = data
                if cacheWallpapers { PictureShelf.keep(data, as: next, of: reader) }
            }
        }
    }

    /// Copies files into a fresh folder the server made, then starts the
    /// push that sends them. `prepare` writes the files into the folder; it
    /// is where photos from the Photos library are written out.
    ///
    /// `reader` is the saved reader the owner chose to send to, when more
    /// than one is saved; without it the send goes to the panel's reader.
    public func push(_ app: PanelApp?, server name: String, options: PushOptions = PushOptions(), to reader: String? = nil, prepare: @Sendable (URL) async throws -> Void) async {
        guard let client, panels.job?.running != true, !panels.reader.isEmpty else { return }
        panels.problem = ""
        do {
            let drop = try await client.newDrop()
            try await prepare(URL(fileURLWithPath: drop.folder, isDirectory: true))
            let id = try await client.push(app: name, drop: drop.drop, options: options, reader: reader ?? panels.reader)
            startPanelJob(id, for: app, title: Self.pushTitle(name))
        } catch {
            panels.problem = heard(error).sentence
        }
    }

    /// Sends a notes folder of the owner's to Vault, or only compares it.
    public func pushNotes(folder: String, options: PushOptions, to reader: String? = nil) async {
        guard let client, panels.job?.running != true, !panels.reader.isEmpty else { return }
        panels.problem = ""
        do {
            let id = try await client.push(app: "vault", folder: folder, options: options, reader: reader ?? panels.reader)
            startPanelJob(id, for: .vault, title: options.plan ? "Comparing the notes with the reader" : "Sending notes to Vault")
        } catch {
            panels.problem = heard(error).sentence
        }
    }

    /// Starts, stops or sets up the Birds listener or Sync.
    public func helper(_ app: PanelApp, _ action: String, fields: [String: String] = [:], flags: [String: Bool] = [:]) async {
        guard let client, panels.job?.running != true else { return }
        panels.problem = ""
        let what: String
        switch app {
        case .birds: what = "birds"
        case .paperterm: what = "paperterm"
        case .musicstand: what = "musicstand"
        case .syncthing: what = "sync"
        default: return
        }
        panels.listenProblem = ""
        do {
            let id = try await client.helper(what, action, fields: fields, flags: flags, reader: panels.reader)
            startPanelJob(id, for: app, title: Self.helperTitle(app, action), listening: app == .musicstand)
        } catch {
            if app == .musicstand {
                panels.listenProblem = heard(error).sentence
            } else {
                panels.problem = heard(error).sentence
            }
        }
    }

    public func dismissPanelJob() {
        guard panels.job?.running != true else { return }
        panels.job = nil
        panels.jobFor = nil
        panels.jobForSettings = false
        panels.jobForListening = false
        panels.jobForBackup = false
    }

    private func startPanelJob(_ id: Int, for app: PanelApp?, title: String, listening: Bool = false, backup: Bool = false) {
        let computer = title.hasPrefix("Stopping") || title.hasPrefix("Pausing") || title.hasPrefix("Resuming")
            || title == "Starting Sync" || title == "Making the score" || title.hasSuffix("Music Stand's models")
        let kind: JobKind = computer ? .computer : .send
        panels.job = FollowedJob(id: id, kind: kind, title: title, volume: nil, began: clock)
        panels.jobFor = app
        panels.jobForSettings = app == nil && !backup
        panels.jobForListening = listening
        panels.jobForBackup = backup
    }

    /// Backs up, restores or repairs the Kobo over Wi-Fi: "backup",
    /// "restore" or "repair". Restore and repair back it up first.
    public func readerJob(_ action: String) async {
        guard let client, panels.job?.running != true, !panels.reader.isEmpty else { return }
        panels.problem = ""
        do {
            let id = try await client.helper("reader", action, reader: panels.reader)
            let title = action == "backup" ? "Backing up" : action == "restore" ? "Restoring the newest backup" : "Repairing"
            startPanelJob(id, for: nil, title: title, backup: true)
        } catch {
            panels.problem = heard(error).sentence
        }
    }

    /// Reads again what a finished panel job changed.
    func panelJobFinished() async {
        // What a send kept for the reader shows in Send to Kobo at once.
        if let job = panels.job, Advice.keptWaiting(job.text) != nil { await loadSend() }
        switch panels.jobFor {
        case .frame: await loadFrame()
        case .musicstand:
            if var draft = panels.draft, draft.made == nil, let job = panels.job, job.title == "Making the score" {
                draft.made = job.ok == true ? MadeScore.from(jobText: job.text) : nil
                panels.draft = draft.made == nil ? nil : draft
                // The pages say it was made; the command's last line is
                // the score as JSON, which is no sentence to show.
                if draft.made != nil {
                    panels.job = nil
                    panels.jobFor = nil
                    panels.jobForListening = false
                }
            } else if panels.job?.title.hasSuffix("Music Stand's models") == true {
                await loadScoreModels()
            } else {
                await loadScores()
            }
        case .vault: await loadNotes()
        case .birds: await loadBirds()
        case .syncthing: await loadSync()
        case .paperterm: await papertermJobFinished()
        case .some: break
        case nil:
            await loadLastBackup()
            await loadSleep()
        }
    }

    static func pushTitle(_ name: String) -> String {
        switch name {
        case "frame": return "Sending photos to Frame"
        case "musicstand": return "Sending scores to Music Stand"
        case "wallpaper": return "Sending sleep pictures"
        default: return "Sending to your Kobo"
        }
    }

    static func helperTitle(_ app: PanelApp, _ action: String) -> String {
        switch (app, action) {
        case (.birds, "listen"): return "Starting the Birds listener"
        case (.birds, _): return "Stopping the Birds listener"
        case (.musicstand, "models"): return "Installing Music Stand's models"
        case (.musicstand, _): return "Removing Music Stand's models"
        case (.paperterm, "pair"): return "Pairing Paperterm"
        case (.paperterm, _): return "Stopping the stream"
        case (_, "setup"): return "Setting up Sync"
        case (_, "run"): return "Starting Sync"
        case (_, "pause"): return "Pausing Sync"
        case (_, "resume"): return "Resuming Sync"
        default: return "Stopping Sync"
        }
    }
}

/// Small copies of Frame's photos kept on this Mac, a folder per reader,
/// each filed under the photo's id and the size of its file on the reader.
enum ThumbnailShelf {
    /// The longest side of a kept copy, in pixels: sharp in a tile on a
    /// Retina screen, and a few kilobytes rather than the megabyte the
    /// reader's screen-sized picture is.
    static let longest = 240

    static func file(_ photo: FramePhoto, of reader: String) -> URL? {
        guard let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first else { return nil }
        let safe = reader.map { $0.isLetter || $0.isNumber ? $0 : "-" }
        let id = photo.id.map { $0.isLetter || $0.isNumber || $0 == "-" ? $0 : "-" }
        return caches.appendingPathComponent("Cobalt/frame-thumbnails/\(String(safe))/\(String(id))-\(photo.bytes ?? 0).png")
    }

    static func read(_ photo: FramePhoto, of reader: String) -> Data? {
        guard photo.bytes != nil, let file = file(photo, of: reader) else { return nil }
        return try? Data(contentsOf: file)
    }

    static func keep(_ data: Data, for photo: FramePhoto, of reader: String) {
        guard photo.bytes != nil, let file = file(photo, of: reader) else { return }
        try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try? data.write(to: file, options: .atomic)
    }

    /// The picture made small, as a PNG.
    static func shrink(_ data: Data) -> Data? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: longest,
            kCGImageSourceCreateThumbnailWithTransform: true,
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        let out = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(out, "public.png" as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else { return nil }
        return out as Data
    }
}

/// Sleep pictures kept on this Mac between launches, a folder per reader.
///
/// A picture's name says what it is: Frame's carry a digest of the photo,
/// and Cobalt's own never change. So a kept picture is shown at once and
/// the reader is not asked for it again.
enum PictureShelf {
    static func folder(of reader: String) -> URL? {
        guard let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first else { return nil }
        let safe = reader.map { $0.isLetter || $0.isNumber ? $0 : "-" }
        return caches.appendingPathComponent("Cobalt/sleep-pictures/\(String(safe))", isDirectory: true)
    }

    static func read(_ name: String, of reader: String) -> Data? {
        guard !name.hasPrefix("moons-"), let folder = folder(of: reader) else { return nil }
        return try? Data(contentsOf: folder.appendingPathComponent(name))
    }

    static func keep(_ data: Data, as name: String, of reader: String) {
        guard !name.hasPrefix("moons-"), let folder = folder(of: reader) else { return }
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? data.write(to: folder.appendingPathComponent(name), options: .atomic)
    }
}
