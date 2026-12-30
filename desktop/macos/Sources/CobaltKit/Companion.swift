import Combine
import Foundation

/// Whether the window has a server behind it.
public enum Link: Equatable, Sendable {
    case starting
    case connected
    case lost(Lost)
}

/// A plan the owner has opened and not yet agreed to or dismissed.
public struct OpenPlan: Equatable, Sendable {
    public var volume: String
    public var plan: Plan
}

/// What repair would change on a reader, open and not yet agreed to.
public struct OpenRepair: Equatable, Sendable {
    public var volume: String
    public var plan: RepairPlan
}

public struct ReaderDesk: Equatable, Sendable {
    public var plan: OpenPlan?
    public var repair: OpenRepair?
    /// A plan has been asked for and has not arrived.
    public var planning = false
    public var job: FollowedJob?
    /// Why the last thing asked for here did not happen.
    public var error = ""
    /// Something that went well and is worth a line: a reader ejected.
    public var notice = ""
    public var ejecting = false
    /// Where each saved reader is on Wi-Fi, by name, since it was last
    /// looked for.
    public var onWifi: [String: WifiPlace] = [:]
    /// When the saved readers were last looked for.
    public var lookedAt: Date?
    /// How many looks nobody asked for have come back in a row with a saved
    /// reader still missing. Each one lengthens the wait before the next.
    public var quietLooks = 0
    /// A failed request to the Mac helper does not prove the reader is offline.
    /// Allow one retry before dropping a previously confirmed connection.
    var missedRefresh = false
    /// A look nobody asked for is out and has not answered.
    public var lookingQuietly = false
    /// How many looks have set out, asked for or not. An answer is taken
    /// only from the look that is still the newest when it comes back: one
    /// that set out before another was asked for describes an earlier
    /// moment, however late it arrives.
    public var looks = 0
    public var scanError = ""
    /// What each saved reader last said about keeping Wi-Fi on, by name.
    public var wifi: [String: WifiSetting] = [:]
    /// A change to that setting has been asked for and not yet answered.
    public var wifiChanging = false
}

public enum ReaderRoute: String, Equatable, Sendable {
    case wifi, tailscale, cable

    public var name: String {
        switch self {
        case .wifi: "Wi-Fi"
        case .tailscale: "Tailscale"
        case .cable: "USB"
        }
    }

    public var symbol: String {
        switch self {
        case .wifi: "wifi"
        case .tailscale: "network"
        case .cable: "cable.connector"
        }
    }
}

/// The route and battery come from the same successful check.
public enum WifiPlace: Equatable, Sendable {
    case looking
    case at(String, battery: Battery? = nil, route: ReaderRoute = .wifi)
    case missing

    public var route: ReaderRoute? {
        if case .at(_, _, let route) = self { return route }
        return nil
    }
}

/// What is known of a reader's keep Wi-Fi on setting.
public enum WifiSetting: Equatable, Sendable {
    case reading
    case read(ReaderWifi)
    /// The reader could not be asked, with the sentence that says why.
    case unread(String)
}

public struct AppsDesk: Equatable, Sendable {
    /// The reader and the Cobalt on it that the lists below describe. When
    /// either changes the lists are for something else and are dropped.
    public var key = ""
    public var installed: [AppEntry]?
    public var catalog: [AppEntry]?
    /// Why the reader's apps or the catalog could not be read.
    public var problem: Failure?
    /// Why an install or a removal was not started.
    public var refusal: Failure?
    public var loading = false
    public var query = ""
    public var job: FollowedJob?
    public var said = ""
    /// Something has been written to the reader from here, so it wants
    /// ejecting before the cable comes out.
    public var changed = false
    /// The app being removed at this moment.
    public var removing: String?
}

/// How far a picture has got.
public enum ShotState: Equatable, Sendable {
    case loading
    case loaded(Data)
    /// It could not be had. The place shows where it would have been and
    /// asks again only when the owner next opens the app's page.
    case failed
}

public struct StoreDesk: Equatable, Sendable {
    public var store: Store?
    public var problem: Failure?
    /// The app whose page is open, when one is.
    public var open: String?
    /// Every picture asked for this session, by the name the store gives it.
    public var shots: [String: ShotState] = [:]
}

public struct BrowserDesk: Equatable, Sendable {
    public var list: [Browser]?
    /// Why the browsers could not be listed.
    public var problem: Failure?
    /// Why the last set-up or removal did not happen. Kept apart from the
    /// listing's own trouble so that reading the list again, which the
    /// place does whenever it is opened, does not wipe the reason away
    /// before the owner has read it.
    public var refusal: Failure?
    /// The browser being set up or removed at this moment.
    public var busy: String?
    /// What there is to say about a browser after a change to it.
    public var said: [String: String] = [:]
}

/// How far a file has got on its way to the reader.
public enum FileStage: Equatable, Sendable {
    case pdf(URL)
    case idle(problem: String)
    case uploading(name: String, size: Int64, sent: Int64)
    /// The server has the file and the owner has something to decide: which
    /// app it goes to, or whether to replace what that app is holding.
    case asking(Upload, to: String?)
}

public enum SendPart: Equatable, Sendable { case file, address, queue }

public struct SendDesk: Equatable, Sendable {
    public var info: SendInfo?
    public var infoProblem: Failure?
    /// The saved reader chosen to send to. Empty for the one the command
    /// uses when none is named.
    public var reader = ""
    public var file: FileStage = .idle(problem: "")
    public var job: FollowedJob?
    public var jobFor: SendPart?
    public var addressProblem = ""
    public var queueProblem = ""
    /// The waiting thing being removed, so its row cannot be pressed twice.
    public var removing: String?
    /// Why background sending could not be turned on or off.
    public var backgroundProblem = ""
    public var settingBackground = false
    /// What the server last did to keep Sync on the reader answered, until
    /// the Send place that showed it is left.
    public var helperSaid: HelperSaid?
    /// The number of the last such thing taken in, so each is shown once.
    public var helperSeen = 0
}

/// The window's record of what it knows and what the owner is in the
/// middle of.
///
/// Every place draws from this and asks it to do things; nothing else talks
/// to the server. Each method that asks the server something does it once
/// and returns when the record reflects the answer, and the timers that call
/// them live in the app. That is what lets a test walk the record through a
/// failure one request at a time, and lets the render mode stop it in any
/// state and draw it.
@MainActor
public final class Companion: ObservableObject {
    /// Finds or starts a server. Called when the window opens and again
    /// whenever the owner asks to start again.
    public typealias Connect = @MainActor () async -> Result<Client, Lost>

    @Published public private(set) var link: Link = .starting
    @Published public private(set) var state: ServerState?
    /// The place open in the window. Going to a place puts away the app
    /// panel open over it: the window shows a panel in preference to a
    /// place, and a menu command or a shortcut that goes somewhere would
    /// otherwise change a page the owner cannot see.
    @Published public var place: Place {
        didSet { panel = nil }
    }
    private var dismissedInstalls: Set<String> = []
    public var pdfConversion: CommandLifetime?
    @Published public private(set) var chosenVolume: String?
    @Published public private(set) var reader = ReaderDesk()
    @Published public private(set) var apps = AppsDesk()
    @Published public private(set) var store = StoreDesk()
    @Published public private(set) var browser = BrowserDesk()
    @Published public private(set) var send = SendDesk()
    @Published public private(set) var errand = ErrandDesk()
    @Published public private(set) var dictionary = DictionaryDesk()
    /// The account being connected from an app's page, when one is.
    @Published public private(set) var connecting: ConnectDesk?
    /// What the app panels and the Reader settings know about the reader.
    @Published public internal(set) var panels = PanelsDesk()
    /// The app panel open in the window, when one is. A place is shown
    /// when this is nil.
    @Published public var panel: PanelApp?

    /// The app's own version, when it has one to compare. A build run
    /// outside its bundle has none and compares nothing.
    public let appVersion: String?
    public let origin: Origin
    /// Whether a terminal is also printing what jobs say. True while the
    /// server is the `kobo ui` that started the app, and false once the app
    /// has had to start a server of its own, whose output only it reads.
    public var jobsEchoInTerminal: Bool
    /// Scripted previews must not read or overwrite a user's wallpapers.
    public var cacheWallpapers = true
    public var language = DisplayLanguage()

    /// Opens a Terminal window running the `kobo` command at a path with
    /// these arguments. A test or a render puts something in its place
    /// that opens nothing.
    public var showTerminal: @MainActor (String, [String]) throws -> Void = { launcher, arguments in
        try TerminalWindow.open(launcher: launcher, arguments: arguments)
    }

    private let connect: Connect
    private let now: @Sendable () -> Date
    var client: Client?
    private var misses = 0
    private var lastMiss: Failure?
    /// When a Kobo was first seen plugged in and offering no storage.
    private var unconnectedSince: Date?
    private var shotsInFlight = 0
    private var shotsWaiting: [String] = []
    /// The update this window started by itself, while it runs. It is no
    /// place's, so nothing shows it, until the owner opens the errand that
    /// updates this computer and it becomes that errand's.
    @Published public internal(set) var backgroundUpdate: Int?

    public init(
        place: Place = .reader,
        appVersion: String? = nil,
        origin: Origin = .finder,
        now: @escaping @Sendable () -> Date = { Date() },
        connect: @escaping Connect
    ) {
        self.place = place
        self.appVersion = appVersion
        self.origin = origin
        self.jobsEchoInTerminal = origin == .terminal
        self.now = now
        self.connect = connect
    }

    // What the places read.

    public var computer: Computer? { state?.computer }

    public var chosen: Chosen {
        Advice.chosen(among: state?.readers ?? [], volume: chosenVolume)
    }

    /// The reader on the cable the Apps place and the dictionaries are
    /// about, when it is one with Cobalt on it.
    public var appsReader: Reader? {
        guard let reader = chosen.reader, reader.cobalt != nil else { return nil }
        return reader
    }

    /// The reader the dictionaries shown are of: the one on the cable with
    /// Cobalt on it, read from its card, or else the saved Kobo whose
    /// settings are open, asked while its Cobalt runs.
    ///
    /// Only one list is kept, so a saved Kobo's is offered while nothing is
    /// plugged in. A reader mounted as a drive is not running Cobalt to be
    /// asked, and one that is running Cobalt is not mounted, so the two ways
    /// never reach the same reader at once.
    public var dictionaryTarget: AppsTarget? {
        if let reader = appsReader { return .cable(reader) }
        guard chosen == .none, let name = panelReader, case .at = reader.onWifi[name] else { return nil }
        return .wifi(name)
    }

    /// The saved reader the Apps place reaches over Wi-Fi when nothing is
    /// plugged in. Keep a named destination even during a reboot. A different
    /// reader answering first must not become the target for an install.
    public var wifiAppsReader: String? {
        guard chosen == .none else { return nil }
        let answered = { (name: String) -> Bool in
            if case .at = self.reader.onWifi[name] { return true }
            return false
        }
        if !send.reader.isEmpty, saved.contains(where: { $0.name == send.reader }) {
            return answered(send.reader) ? send.reader : nil
        }
        return saved.first { answered($0.name) }?.name
    }

    /// What the store's words are about: the reader chosen on the cable,
    /// with Cobalt on it or not, or else a saved one on Wi-Fi.
    public var storeTarget: AppsTarget? {
        if let reader = chosen.reader { return .cable(reader) }
        return wifiAppsReader.map(AppsTarget.wifi)
    }

    /// Where apps can be installed, updated and removed from here now.
    public var appsTarget: AppsTarget? {
        guard let target = storeTarget, target.hasCobalt else { return nil }
        return target
    }

    /// The reader a question about its apps is pinned to as it opens.
    public var appsPin: AppsPin? { appsTarget?.pin }

    /// The reader a question about its dictionaries is pinned to as it
    /// opens.
    public var dictionaryPin: AppsPin? { dictionaryTarget?.pin }

    public var shelf: Shelf {
        Shelf.arrange(installed: apps.installed, catalog: apps.catalog, query: apps.query)
    }

    /// The store laid over what the reader has. Any reader will do for
    /// browsing, and none: what can be installed is another matter.
    public var storefront: Storefront {
        Storefront.arrange(store: store.store, installed: apps.installed, catalog: apps.catalog, query: apps.query)
    }

    public var versionTrouble: VersionTrouble? {
        guard let state else { return nil }
        if state.api != 1 { return .contract(app: appVersion, kobo: state.computer.kobo) }
        if let appVersion, appVersion != state.computer.kobo { return .release(app: appVersion, kobo: state.computer.kobo) }
        return nil
    }

    public var clock: Date { now() }

    /// The readers this computer has been linked to.
    public var saved: [SavedLink] { state?.saved ?? [] }

    /// Whether a Kobo has been plugged in and not connected for long
    /// enough that tapping Connect is probably not what is missing.
    public var connectStuck: Bool {
        guard let since = unconnectedSince else { return false }
        return now().timeIntervalSince(since) >= 20
    }

    /// Whether this reader has Cobalt and this computer has never been
    /// linked to it, which the same install puts right. Only said by a
    /// server that keeps the list of linked readers.
    public func needsLinking(_ reader: Reader) -> Bool {
        state?.saved != nil && reader.cobalt != nil && reader.savedAs == nil && (reader.cobaltProblem ?? "").isEmpty && reader.supported
    }

    /// Cobalt was installed from here and the reader has not been found
    /// since, with nothing looking for it now.
    public var awaitingReader: Bool {
        state?.awaiting == true && reader.job == nil
    }

    /// The jobs still running, which is what closing the window would walk
    /// away from.
    public var running: [FollowedJob] {
        [reader.job, apps.job, send.job, errand.job, connecting?.job, dictionary.job, panels.job].compactMap { $0 }.filter(\.running)
    }

    /// A release installed on this computer that this window is not. An
    /// update leaves the window that started it running the old one, and so
    /// does `kobo update` typed in a terminal while a window is open.
    public var newerInstalled: HostUpdate? {
        guard link == .connected, let update = computer?.update, !update.running else { return nil }
        return update
    }

    /// What to ask before the window closes, or nothing when closing costs
    /// nothing.
    ///
    /// A job belongs to the server, which finishes it whether or not the
    /// window is there, so the honest question is not "stop the install?"
    /// but "stop watching it?", and what would be missed. A file part way
    /// up is the one thing that really is lost, because the app is what is
    /// sending it.
    public var quitQuestion: QuitQuestion? {
        if pdfConversion != nil {
            return QuitQuestion(title: "A PDF is still converting.", detail: "Quitting cancels the conversion and removes its temporary files.", stay: "Keep Open", leave: "Quit")
        }
        if case .uploading(let name, _, _) = send.file {
            return QuitQuestion(
                title: "\(name) is still uploading.",
                detail: "Quitting cancels the upload. The file won’t be sent.",
                stay: "Keep Open",
                leave: "Quit"
            )
        }
        guard let job = running.first else { return nil }
        var detail = "The operation continues if you quit."
        if job.kind == .reader, job.volume == nil, job.title.contains("app") {
            detail += " Keep your Kobo awake and connected to Wi-Fi with Cobalt open."
        } else if job.kind == .reader {
            detail += " Keep your Kobo plugged in until it finishes."
            if job.title.contains("Cobalt"), !job.title.hasPrefix("Removing") {
                detail += jobsEchoInTerminal
                    ? " You can follow the remaining steps in the terminal that opened Cobalt."
                    : " Keep Cobalt open to see the next steps."
            }
        }
        return QuitQuestion(title: "\(job.title) is still running.", detail: detail, stay: "Keep Open", leave: "Quit")
    }

    // Starting, and noticing the server has gone.

    public func start() async {
        link = .starting
        client = nil
        misses = 0
        switch await connect() {
        case .success(let client):
            self.client = client
            link = .connected
            await refresh()
        case .failure(let lost):
            link = .lost(lost)
        }
    }

    /// Called by the app when the kobo command it started has exited.
    public func serverStopped(said: String) {
        guard link == .connected else { return }
        lose(said.isEmpty ? Lost(.stopped) : Lost(.exited(said: said)))
    }

    /// Reads the state once. The app calls this every two seconds.
    public func refresh() async {
        guard link == .connected, let client else { return }
        let fresh: ServerState
        do {
            fresh = try await client.state()
        } catch {
            let failure = heard(error)
            // One missed answer is a busy moment. Three in a row is a
            // server that has gone.
            guard link == .connected else { return }
            misses += 1
            lastMiss = failure
            if misses >= 3 { lose(Lost(lastMiss == .malformed ? .garbled : .stopped)) }
            return
        }
        misses = 0
        let first = state == nil
        // Published only when something changed, so a place that is being
        // read or typed into is not redrawn under the owner every two
        // seconds.
        if fresh != state { state = fresh }
        if !fresh.readers.isEmpty, !reader.notice.isEmpty { reader.notice = "" }
        if Advice.absence(fresh) == .unconnected {
            if unconnectedSince == nil { unconnectedSince = now() }
        } else {
            unconnectedSince = nil
        }
        if first { resume(fresh.jobs) }
        if let id = backgroundUpdate, !fresh.jobs.contains(where: { $0.id == id && $0.running }) {
            backgroundUpdate = nil
        }
        settle()
    }

    /// Asks each running job what it has said since last time. The app
    /// calls this about every 700 milliseconds.
    public func tick() async {
        for slot in Slot.allCases where job(in: slot)?.running == true {
            await poll(slot)
        }
    }

    // Reader.

    public func choose(volume: String) {
        chosenVolume = volume
        reader.notice = ""
        reader.error = ""
        settle()
    }

    public func chooseAnother() {
        chosenVolume = nil
        reader.error = ""
        settle()
    }

    /// Asks what an install or a removal would change, and shows it.
    public func prepareFirstInstall() async {
        guard let device = chosen.reader, !dismissedInstalls.contains(device.volume), device.supported, device.cobalt == nil,
              device.standing == .absent, device.cobaltProblem == nil,
              device.writable != false, computer?.release != nil, state?.blocked.isEmpty == true,
              reader.plan == nil, reader.repair == nil, reader.job == nil, !reader.ejecting,
              errand.open == nil, running.isEmpty else { return }
        await openPlan(undo: false)
    }

    public func openPlan(undo: Bool) async {
        guard let client, let chosen = chosen.reader, !reader.planning else { return }
        reader.error = ""
        reader.planning = true
        defer { reader.planning = false }
        do {
            let plan = try await client.plan(volume: chosen.volume, undo: undo)
            guard !Task.isCancelled, self.chosen.reader == chosen else { return }
            reader.plan = OpenPlan(volume: chosen.volume, plan: plan)
        } catch {
            guard !Task.isCancelled, self.chosen.reader == chosen else { return }
            reader.error = heard(error).sentence
        }
    }

    public func closePlan() {
        if let open = reader.plan, !open.plan.undo { dismissedInstalls.insert(open.volume) }
        reader.plan = nil
        reader.error = ""
    }

    /// Starts what the open plan describes.
    public func agreeToPlan() async {
        guard let open = reader.plan else { return }
        await startReaderJob(open.plan.undo ? .remove(volume: open.volume) : .install(volume: open.volume))
    }

    /// Asks what repair would change on the chosen reader, and shows it.
    public func openRepairPlan() async {
        guard let client, let chosen = chosen.reader, !reader.planning else { return }
        reader.error = ""
        reader.planning = true
        defer { reader.planning = false }
        do {
            let plan = try await client.repairPlan(volume: chosen.volume)
            reader.repair = OpenRepair(volume: chosen.volume, plan: plan)
        } catch {
            reader.error = heard(error).sentence
        }
    }

    public func closeRepairPlan() {
        reader.repair = nil
        reader.error = ""
    }

    /// Starts the repair the open plan describes.
    public func agreeToRepair() async {
        guard let open = reader.repair else { return }
        await startReaderJob(.repair(volume: open.volume))
    }

    /// Copies the chosen reader's Cobalt data to this computer. It writes
    /// nothing to the reader, so there is no plan to agree to first.
    public func backUpReader() async {
        guard let chosen = chosen.reader, !reader.planning else { return }
        await startReaderJob(.backup(volume: chosen.volume))
    }

    /// Runs a failed reader job again, as it was.
    public func tryReaderJobAgain() async {
        guard let again = reader.job?.again else { return }
        reader.job = nil
        await startReaderJob(again)
    }

    public func dismissReaderJob() async {
        let setup = reader.job?.setup
        reader.job = nil
        reader.error = ""
        await refresh()
        // The first actions on the completion page are for the reader just
        // paired. Respect any transfer already being composed or sent.
        guard setup?.stage == .ready, let name = setup?.savedAs,
              saved.contains(where: { $0.name == name }),
              case .idle = send.file, send.job?.running != true else { return }
        await loadSend()
        guard let readers = send.info?.readers, readers.contains(where: { $0.name == name }),
              case .idle = send.file, send.job?.running != true else { return }
        sendTo(reader: Self.destination(chosen: name, among: readers.map(\.name)))
    }

    public func eject(volume: String, from place: Place = .reader) async {
        guard let client, !reader.ejecting else { return }
        let model = state?.readers.first { $0.volume == volume }?.model ?? "reader"
        reader.error = ""
        apps.refusal = nil
        reader.ejecting = true
        defer { reader.ejecting = false }
        do {
            try await client.eject(volume: volume)
            reader.notice = "The \(model) is ejected and can be unplugged."
            apps.changed = false
            await refresh()
        } catch {
            let failure = heard(error)
            if place == .apps { apps.refusal = failure } else { reader.error = failure.sentence }
        }
    }

    /// Looks again for the reader that was installed and not yet found.
    public func lookAgain() async {
        guard let client else { return }
        reader.error = ""
        do {
            let id = try await client.findReader()
            reader.job = FollowedJob(id: id, kind: .reader, title: "Finding the reader", volume: nil, began: now())
            await poll(.reader)
        } catch {
            reader.error = heard(error).sentence
        }
    }

    /// Whether there is a reader to look for: one an install has left to
    /// be found, or one saved here.
    public var canLookForReaders: Bool {
        state?.awaiting == true || !saved.isEmpty
    }

    /// Looks for readers again, from outside the place that shows them.
    ///
    /// There are two searches and each has its own request. While an
    /// install is waiting for its reader to turn up, the search is the one
    /// that finishes it. Once nothing is waiting the server refuses that
    /// one, and what the owner means is the readers saved here: where each
    /// is on Wi-Fi now, which is also what saves a new address for one
    /// that has moved.
    public func lookForReaders() async {
        if state?.awaiting == true {
            await lookAgain()
        } else {
            await lookForSavedReaders(again: true)
        }
    }

    /// Ejects the reader an install has finished writing to and goes on to
    /// look for it, which is what the install would have done by itself
    /// had the system let it eject.
    public func ejectThenLook(volume: String) async {
        await eject(volume: volume)
        if reader.error.isEmpty { await lookAgain() }
    }

    public func rename(saved name: String, to new: String) async {
        guard let client else { return }
        reader.error = ""
        // The two things wrong with a name that need no server to see. The
        // rest of the rules are the server's, and it says which was broken.
        let wanted = new.trimmingCharacters(in: .whitespacesAndNewlines)
        if wanted.isEmpty {
            reader.error = "Give the reader a name."
            return
        }
        if wanted.count > 40 {
            reader.error = "Use a name of 40 characters or fewer."
            return
        }
        do {
            state?.saved = try await client.renameReader(name, to: wanted)
            // What was last learnt about the reader over Wi-Fi is kept by
            // its name, and the server has just changed that name. Left
            // under the old one, the row lost its address and battery and
            // the place said no reader was connected, as if the reader had
            // gone, until the owner scanned again for a reader that never
            // moved. It is the same reader, so what is known of it moves
            // with the name.
            reader.onWifi[wanted] = reader.onWifi.removeValue(forKey: name)
            reader.wifi[wanted] = reader.wifi.removeValue(forKey: name)
        } catch {
            reader.error = heard(error).sentence
        }
    }

    /// Looks for every saved reader on this Wi-Fi.
    ///
    /// Initial discovery and Find Readers share the same serial check as
    /// automatic refresh. A manual search takes priority over a pending one.
    public func lookForSavedReaders(again: Bool = false) async {
        guard let client, !saved.isEmpty else { return }
        if reader.onWifi.values.contains(.looking) { return }
        if !again, let last = reader.lookedAt, now().timeIntervalSince(last) < Self.connectedRefreshInterval,
           saved.allSatisfy({ reader.onWifi[$0.name] != nil }) { return }
        reader.scanError = ""
        let previous = reader.onWifi
        reader.lookedAt = now()
        // The owner asking is a fresh start for the looks made unasked.
        if again {
            reader.quietLooks = 0
            reader.missedRefresh = false
        }
        for link in saved where reader.onWifi[link.name] == nil || again {
            reader.onWifi[link.name] = .looking
        }
        reader.looks += 1
        let look = reader.looks
        do {
            let answer = try await client.findSavedReaders()
            guard look == reader.looks else { return }
            place(answer)
        } catch {
            guard look == reader.looks else { return }
            // A view disappearing cancels its request. Let the next view
            // scan immediately instead of showing a connection failure.
            if Task.isCancelled {
                reader.onWifi = previous
                reader.lookedAt = nil
            } else {
                reader.onWifi = [:]
                reader.scanError = heard(error).sentence
            }
            settle()
        }
    }

    /// Discovery is the only source of live battery and connection data.
    /// Refresh without replacing the visible reader with a scanning row.
    /// The helper verifies the saved serial even if the IP address changed.
    public func refreshSavedReadersIfNeeded(atOnce: Bool = false) async {
        guard canDiscoverSavedReaders, let client, let last = reader.lookedAt,
              !reader.lookingQuietly, !reader.onWifi.values.contains(.looking) else { return }
        let wasMissing = savedReaderIsMissing
        if atOnce { reader.quietLooks = 0 }
        let interval = wasMissing || reader.missedRefresh
            ? Self.quietLookWait(after: reader.quietLooks) : Self.connectedRefreshInterval
        let elapsed = now().timeIntervalSince(last)
        guard elapsed < 0 || elapsed >= (atOnce ? Self.quietLookFloor : interval) else { return }

        let previous = saved
        reader.lookedAt = now()
        reader.lookingQuietly = true
        defer { reader.lookingQuietly = false }
        reader.looks += 1
        let look = reader.looks
        let answer = try? await client.findSavedReaders()
        // A manual scan, rename, removal or USB mount supersedes this request.
        guard look == reader.looks, !Task.isCancelled, canDiscoverSavedReaders, saved == previous else { return }
        guard let answer else {
            if reader.missedRefresh || elapsed >= 2 * Self.connectedRefreshInterval {
                reader.onWifi = [:]
                reader.scanError = "Couldn’t check the connection. Cobalt will try again automatically."
                settle()
            }
            reader.missedRefresh = true
            reader.quietLooks = wasMissing && !atOnce ? reader.quietLooks + 1 : 0
            return
        }
        // A newly disconnected Kobo gets a prompt first retry, even if a
        // different saved reader has been asleep for a long time.
        let disconnected = answer.found.contains { found in
            guard case .at = reader.onWifi[found.name] else { return false }
            return found.address == nil
        }
        place(answer)
        reader.quietLooks = savedReaderIsMissing && !disconnected && !atOnce ? reader.quietLooks + 1 : 0
    }

    public var canDiscoverSavedReaders: Bool {
        link == .connected && !saved.isEmpty && !awaitingReader && chosen == .none
            && Advice.absence(state) == .none && versionTrouble?.blocks != true
    }

    static let connectedRefreshInterval: TimeInterval = 30

    /// The shortest time between two looks, however they were asked for
    /// short of Scan for Devices. Coming to the front twice in a moment is
    /// one look.
    static let quietLookFloor: TimeInterval = 5

    /// How long to wait before the next unasked look, after this many in a
    /// row left a reader missing: ten seconds, doubling to a minute.
    static func quietLookWait(after looks: Int) -> TimeInterval {
        min(60, 10 * pow(2, Double(min(max(looks, 0), 6))))
    }

    /// A saved reader is not known to be on Wi-Fi: it did not answer, or
    /// the look that would have said failed.
    private var savedReaderIsMissing: Bool {
        saved.contains { link in
            if case .at = reader.onWifi[link.name] { return false }
            return true
        }
    }

    /// Takes what a look for the saved readers came back with.
    private func place(_ answer: FoundAnswer) {
        reader.missedRefresh = false
        state?.saved = answer.saved
        var places: [String: WifiPlace] = [:]
        for found in answer.found {
            places[found.name] = found.address.map { WifiPlace.at($0, battery: found.battery, route: found.via.flatMap(ReaderRoute.init(rawValue:)) ?? .wifi) } ?? .missing
        }
        reader.scanError = ""
        reader.onWifi = places
        // A reader found on Wi-Fi is one the Apps place can install on, so
        // what it shows is brought into line now rather than at the next
        // reading of the state.
        settle()
    }

    /// Asks a saved reader whether it keeps Wi-Fi on in the Kobo reader.
    ///
    /// A reader that does not answer is the usual case while it is on the
    /// cable or asleep, so that is kept beside the setting and not put in
    /// the place's error, which is for things the owner asked for.
    public func readWifi(of name: String) async {
        guard let client, !reader.wifiChanging, reader.wifi[name] != .reading else { return }
        reader.wifi[name] = .reading
        do {
            reader.wifi[name] = .read(try await client.readerWifi(name))
        } catch {
            reader.wifi[name] = .unread(heard(error).sentence)
        }
    }

    /// Turns keeping Wi-Fi on in the Kobo reader on or off, and keeps what
    /// the reader says afterwards, which is also whether it still has to
    /// restart to notice.
    public func setWifi(_ on: Bool, of name: String) async {
        guard let client, !reader.wifiChanging else { return }
        reader.error = ""
        reader.wifiChanging = true
        defer { reader.wifiChanging = false }
        do {
            reader.wifi[name] = .read(try await client.setReaderWifi(on, reader: name))
        } catch {
            let failure = heard(error)
            reader.error = failure.sentence
            // What was read before no longer stands for a reader that has
            // stopped answering, so the switch stops offering a change.
            if failure.kind == .unreachable { reader.wifi[name] = .unread(failure.sentence) }
        }
    }

    public func forget(saved name: String) async {
        guard let client else { return }
        reader.error = ""
        do {
            state?.saved = try await client.forgetReader(name)
        } catch {
            reader.error = heard(error).sentence
        }
    }

    // Apps.

    public func search(_ query: String) {
        if apps.query != query { apps.query = query }
    }

    /// Reads what is on the reader, then fetches the catalog. The first is
    /// shown as soon as it is known: it needs no network and the second can
    /// take the best part of a minute.
    public func loadApps() async {
        guard let client, let target = appsTarget, !apps.loading, apps.job?.running != true else { return }
        let key = apps.key
        apps.loading = true
        apps.problem = nil
        defer { if apps.key == key { apps.loading = false } }
        do {
            let here = try await client.apps(on: AppsReader(target))
            guard apps.key == key else { return }
            apps.installed = here
            panelAppsRead(here, on: target)
            let published = try await client.catalog(on: AppsReader(target))
            guard apps.key == key else { return }
            apps.catalog = published
        } catch {
            guard !Task.isCancelled else { return }
            let failure = heard(error)
            if apps.key == key { apps.problem = failure }
        }
    }

    public func installApps(_ ids: [String]) async {
        guard let client, let target = appsTarget, !ids.isEmpty else { return }
        apps.said = ""
        apps.refusal = nil
        do {
            let id = try await client.installApps(on: AppsReader(target), ids: ids)
            let volume = target.plugged?.volume
            apps.job = FollowedJob(
                id: id,
                kind: .reader,
                title: ids.count == 1 ? "Installing an app" : "Installing apps",
                volume: volume,
                began: now(),
                again: .apps(volume: volume ?? "", ids: ids)
            )
            await poll(.apps)
        } catch {
            apps.refusal = heard(error)
        }
    }

    /// Removes an app from the reader `pin` names, which is the one the
    /// owner was asked about.
    ///
    /// The question stays open for as long as the owner likes, and a
    /// reader can be plugged in, unplugged or found on Wi-Fi meanwhile.
    /// The question does not name its reader, so a removal whose reader is
    /// no longer the one the Apps place is about is not carried out on
    /// whichever reader took its place.
    public func removeApp(id: String, title: String, on pin: AppsPin) async {
        guard let client, apps.removing == nil else { return }
        apps.refusal = nil
        apps.said = ""
        guard let target = appsTarget, target.pin == pin else {
            apps.refusal = .refused(kind: .gone, sentence: "Nothing was removed: the reader changed while the question was open.", status: 0)
            return
        }
        let key = apps.key
        apps.removing = id
        do {
            let left = try await client.removeApp(on: AppsReader(target), id: id)
            // The sidebar is about the reader by name, so it follows the
            // removal even if the Apps place has moved on to another one.
            panelAppsRead(left.apps, on: target)
            // Another reader may have taken its place while the request
            // was out, and the lists on show are now that reader's.
            guard apps.key == key else { return }
            apps.removing = nil
            apps.installed = left.apps
            apps.said = "\(title) is removed. Its data is kept."
            // Only a card this Mac wrote to wants ejecting. A reader on
            // Wi-Fi wrote to its own.
            apps.changed = target.plugged != nil
            await loadApps()
        } catch {
            let failure = heard(error)
            guard apps.key == key else { return }
            apps.removing = nil
            apps.refusal = failure
        }
    }

    public func dismissAppsJob() {
        apps.job = nil
    }

    /// Reads the store. It is compiled into the kobo command, so this asks
    /// for nothing that a reader or a network would have to supply.
    public func loadStore() async {
        guard let client else { return }
        do {
            let fresh = try await client.store()
            if store.store != fresh { store.store = fresh }
            store.problem = nil
        } catch {
            if !Task.isCancelled { store.problem = heard(error) }
        }
    }

    public func open(app id: String) {
        // A picture that could not be had is asked for again when its
        // app's page is next opened, and at no other time, so a computer
        // that is offline is not asked the same thing in a loop.
        for shot in store.store?.apps[id]?.shots ?? [] where store.shots[shot.name] == .failed {
            store.shots[shot.name] = nil
        }
        store.open = id
    }

    public func closeApp() {
        store.open = nil
        closeConnect()
    }

    /// Lets every picture that could not be had be asked for once more.
    /// Called when the store is shown again or the owner asks it to check
    /// again, never on a timer: the server itself goes quiet for a while
    /// after failing to reach the site, and asking in a loop would only
    /// collect the same refusal.
    public func forgetFailedShots() {
        let failed = store.shots.filter { $0.value == .failed }.keys
        guard !failed.isEmpty else { return }
        for name in failed { store.shots[name] = nil }
    }

    /// Asks for a picture that is on screen or about to be. Nothing is
    /// fetched twice, and only a few are fetched at once: the server may be
    /// getting each from the network, and a grid of thirty should not ask
    /// for thirty together.
    public func wantShot(_ name: String) {
        guard client != nil, store.shots[name] == nil else { return }
        store.shots[name] = .loading
        shotsWaiting.append(name)
        pumpShots()
    }

    /// Fetches one picture and returns when the record has it or has given
    /// up on it.
    public func loadShot(_ name: String) async {
        guard let client else { return }
        if case .loaded = store.shots[name] { return }
        store.shots[name] = .loading
        do {
            let data = try await client.shot(named: name)
            store.shots[name] = data.isEmpty ? .failed : .loaded(data)
        } catch {
            _ = heard(error)
            store.shots[name] = .failed
        }
    }

    private func pumpShots() {
        while shotsInFlight < 3, !shotsWaiting.isEmpty {
            let name = shotsWaiting.removeFirst()
            shotsInFlight += 1
            Task {
                await self.loadShot(name)
                self.shotsInFlight -= 1
                self.pumpShots()
            }
        }
    }

    public func dismissAppsNote() {
        apps.said = ""
        apps.refusal = nil
    }

    // Dictionaries, on the reader that is plugged in or the saved Kobo
    // whose settings are open.

    public func loadDictionaries() async {
        settleDictionaries()
        guard let client, let target = dictionaryTarget else { return }
        let key = dictionary.key
        do {
            let held: Dictionaries
            switch target {
            case .cable(let reader): held = try await client.dictionaries(volume: reader.volume)
            case .wifi(let name): held = try await client.dictionaries(reader: name)
            }
            guard dictionary.key == key else { return }
            if dictionary.held != held { dictionary.held = held }
            dictionary.problem = nil
        } catch {
            let failure = heard(error)
            guard dictionary.key == key else { return }
            // An address the server does not have is an older command, and
            // not something wrong with this reader. A reader that has gone
            // is answered as gone, which is another kind. A saved Kobo is
            // only asked by a name the window read from the server, so the
            // same answer about one means the same thing.
            if failure.kind == .notFound {
                dictionary.unknownToServer = true
            } else {
                dictionary.problem = failure
            }
        }
    }

    /// Hands a dictionary file to the server and installs it on the reader
    /// `pin` names, which is the one the file was chosen for.
    ///
    /// The file panel stays open for as long as the owner likes, and the
    /// two-second refresh behind it prefers a reader that mounts meanwhile
    /// to the saved Kobo whose settings were open. So the reader is held
    /// from when the panel opened, and a file chosen for one reader is not
    /// installed on whichever took its place.
    public func addDictionary(file: URL, on pin: AppsPin?) async {
        guard let client, dictionary.adding == nil, dictionary.job?.running != true else { return }
        settleDictionaries()
        guard let target = dictionaryTarget, let pin, target.pin == pin else {
            dictionary.refusal = "Nothing was installed: the reader changed while the question was open."
            return
        }
        let key = dictionary.key
        let name = file.lastPathComponent
        dictionary.refusal = ""
        dictionary.job = nil
        dictionary.adding = name
        defer { if dictionary.key == key { dictionary.adding = nil } }
        do {
            let got = try await client.uploadDictionary(file: file, named: name)
            let id: Int
            switch target {
            case .cable(let reader): id = try await client.installDictionary(volume: reader.volume, upload: got.upload)
            case .wifi(let reader): id = try await client.installDictionary(reader: reader, upload: got.upload)
            }
            guard dictionary.key == key else { return }
            dictionary.job = FollowedJob(id: id, kind: .reader, title: "Installing a dictionary", volume: target.plugged?.volume, began: now())
            await poll(.dictionary)
        } catch {
            let failure = heard(error)
            if dictionary.key == key { dictionary.refusal = failure.sentence }
        }
    }

    /// Removes a dictionary from the reader `pin` names, which is the one
    /// the owner was asked about.
    ///
    /// The server removes the name from whatever reader the request names,
    /// and every Kobo has the same dictionaries to begin with, so one asked
    /// about for a saved Kobo on Wi-Fi and confirmed after another was
    /// plugged in would come off the one on the cable. The question does not
    /// name its reader, so a removal whose reader has changed is not carried
    /// out at all.
    public func removeDictionary(named name: String, on pin: AppsPin?) async {
        guard let client, dictionary.removing == nil, dictionary.job?.running != true else { return }
        settleDictionaries()
        guard let target = dictionaryTarget, let pin, target.pin == pin else {
            dictionary.refusal = "Nothing was removed: the reader changed while the question was open."
            return
        }
        let key = dictionary.key
        dictionary.refusal = ""
        dictionary.removing = name
        defer { if dictionary.key == key { dictionary.removing = nil } }
        do {
            let left: Dictionaries
            switch target {
            case .cable(let reader): left = try await client.removeDictionary(volume: reader.volume, name: name)
            case .wifi(let reader): left = try await client.removeDictionary(reader: reader, name: name)
            }
            guard dictionary.key == key else { return }
            dictionary.held = left
            dictionary.job = nil
        } catch {
            let failure = heard(error)
            guard dictionary.key == key else { return }
            dictionary.refusal = failure.sentence
            // A removal the window stopped waiting for may still have gone
            // through on the reader, and the list on show would then name a
            // dictionary that is no longer there. It is read again, so what
            // the owner sees is what the reader has.
            if failure == .timedOut {
                dictionary.removing = nil
                await loadDictionaries()
            }
        }
    }

    public func dismissDictionaryJob() {
        guard dictionary.job?.running != true else { return }
        dictionary.job = nil
        dictionary.refusal = ""
    }

    // Errands: this computer, and a saved reader over Wi-Fi.

    /// Shows an errand in the Reader place, ready to be started. One that
    /// is already running keeps the place it has.
    public func open(errand wanted: Errand) {
        place = .reader
        // One that is running keeps its place, and so does one whose
        // request is out: the answer is a job, and it has to find the desk
        // it was started from and not another errand's.
        guard errand.job?.running != true, !errand.starting else { return }
        // An update the window started by itself is the update the owner
        // has come to start, already under way. It is shown as it would be
        // had they pressed the button, where starting a second would only
        // be refused as busy.
        if wanted == .update, let id = backgroundUpdate {
            backgroundUpdate = nil
            errand = ErrandDesk(open: .update, job: FollowedJob(id: id, kind: .computer, title: Self.updating, volume: nil, began: now()))
            return
        }
        errand = ErrandDesk(open: wanted)
    }

    /// What the server calls the job that updates this computer.
    static let updating = "Updating Cobalt on this computer"

    public func closeErrand() {
        guard errand.job?.running != true, !errand.starting else { return }
        errand = ErrandDesk()
    }

    /// Starts the open errand, or starts it again after it failed.
    public func startErrand() async {
        guard let client, let open = errand.open, !errand.starting, errand.job?.running != true else { return }
        errand.problem = ""
        errand.starting = true
        defer { errand.starting = false }
        do {
            switch open {
            case .update:
                let id = try await client.update()
                errand.job = FollowedJob(id: id, kind: .computer, title: Self.updating, volume: nil, began: now())
            case .check:
                let id = try await client.checkReader(send.reader)
                errand.job = FollowedJob(id: id, kind: .send, title: "Checking the reader", volume: nil, began: now())
            }
            await poll(.errand)
        } catch {
            errand.problem = heard(error).sentence
        }
    }

    /// The snapshot `kobo report` writes, for the owner to save and send to
    /// whoever is helping them.
    public func report() async -> Result<String, Failure> {
        guard let client else { return .failure(.unreachable) }
        do {
            return .success(try await client.report())
        } catch {
            return .failure(heard(error))
        }
    }

    // Connecting an account, from an app's page.

    public func openConnect(app id: String) {
        guard connecting?.job?.running != true, connecting?.starting != true else { return }
        connecting = ConnectDesk(app: id)
    }

    /// Puts the form away. Not while its request is out or its job is
    /// running: the command goes on either way, and a form that had gone
    /// would leave it with no progress, no outcome and no question on quit.
    public func closeConnect() {
        guard connecting?.job?.running != true, connecting?.starting != true else { return }
        connecting = nil
    }

    /// Hands what was typed to `kobo connect`, which checks it against the
    /// service before anything reaches the reader.
    public func connect(server: String, username: String, token: String) async {
        guard let client, let desk = connecting, !desk.starting, desk.job?.running != true else { return }
        let title = store.store?.apps[desk.app]?.title ?? desk.app
        connecting?.problem = ""
        connecting?.starting = true
        defer { connecting?.starting = false }
        do {
            let id = try await client.connect(
                app: desk.app,
                server: server.trimmingCharacters(in: .whitespacesAndNewlines),
                username: username.trimmingCharacters(in: .whitespacesAndNewlines),
                token: token.trimmingCharacters(in: .whitespacesAndNewlines),
                reader: send.reader
            )
            guard connecting?.app == desk.app else { return }
            connecting?.job = FollowedJob(id: id, kind: .send, title: "Connecting \(title)", volume: nil, began: now())
            await poll(.connect)
        } catch {
            connecting?.problem = heard(error).sentence
        }
    }

    // Browser.

    public func loadBrowsers() async {
        guard let client else { return }
        do {
            let found = try await client.browsers()
            if browser.list != found { browser.list = found }
            browser.problem = nil
        } catch {
            browser.problem = heard(error)
        }
    }

    public func change(browser changed: Browser, setUp: Bool) async {
        guard let client, browser.busy == nil else { return }
        browser.busy = changed.id
        browser.refusal = nil
        defer { browser.busy = nil }
        do {
            let done = try await (setUp ? client.setUpBrowser(changed.id) : client.removeBrowser(changed.id))
            browser.list = done.browsers
            // What Send to Kobo is, said once, to the owner who has just
            // asked for it. Taking the registration away does not take the
            // extension out of the browser, which only the browser can do,
            // so after a removal the owner is told the half that is left.
            browser.said[changed.id] = setUp
                ? "Send to Kobo adds Send page, Send link and Send selection to the right-click menu."
                : "Remove the extension on \(changed.title)’s own extensions page too."
        } catch {
            browser.refusal = heard(error)
        }
    }

    // Send.

    public func loadSend() async {
        guard let client else { return }
        do {
            let info = try await client.sendInfo()
            if send.info != info { send.info = info }
            send.infoProblem = nil
            if let said = info.helper, said.id > send.helperSeen {
                send.helperSaid = said
                send.helperSeen = said.id
            }
            send.reader = Self.destination(chosen: send.reader, among: info.readers.map(\.name))
        } catch {
            let failure = heard(error)
            if send.info == nil { send.infoProblem = failure }
        }
    }

    public func sendTo(reader name: String) {
        send.reader = name
        // An app list for a different Kobo must not survive a switch.
        settle()
    }

    /// Lets go of what the server did for Sync, once the place that said
    /// it has been left: it is said once, not every time the place opens.
    public func helperSaidShown() {
        send.helperSaid = nil
    }

    /// The reader a send is addressed to, given the ones saved.
    ///
    /// With one reader saved, or none, no name is given and the command
    /// sends to the one there is. With several there is no such one: a send
    /// with no name has nowhere to go and fails. So one of them is always
    /// named, the one the owner chose while it is still saved, and the
    /// first otherwise. The page chooses the same way.
    static func destination(chosen: String, among saved: [String]) -> String {
        guard saved.count > 1 else { return "" }
        return saved.contains(chosen) ? chosen : saved[0]
    }

    /// Takes a file the owner chose or dropped, and gets it as far as it
    /// can go without a decision from them.
    public func offer(file: URL, original: Bool = false) async {
        guard let client else { return }
        let name = file.lastPathComponent
        if send.job?.running == true || isUploading {
            send.file = sendingElse(problem: "Something is still being sent. \(name) can go when it has finished.")
            return
        }
        if send.jobFor == .file {
            send.job = nil
            send.jobFor = nil
        }
        let values = try? file.resourceValues(forKeys: [.fileSizeKey, .isDirectoryKey])
        if values?.isDirectory == true {
            send.file = .idle(problem: language.format("{0} is a folder. Send the files in it one at a time.", name))
            return
        }
        guard let size = values?.fileSize.map(Int64.init) else {
            send.file = .idle(problem: language.format("{0} could not be read. Check that it is still where it was.", name))
            return
        }
        if !original, file.pathExtension.lowercased() == "pdf", size > 0 {
            send.file = .pdf(file)
            return
        }
        let refusal = Advice.uploadRefusal(name: name, size: size, limit: computer?.uploadLimit, language: language)
        if !refusal.isEmpty {
            send.file = .idle(problem: refusal)
            return
        }
        send.file = .uploading(name: name, size: size, sent: 0)
        do {
            let got = try await client.upload(file: file, named: name) { [weak self] sent, _ in
                Task { @MainActor in self?.uploaded(sent, of: name) }
            }
            let question = !(got.choices ?? []).isEmpty || got.app?.replaces != nil
            if question {
                send.file = .asking(got, to: nil)
            } else {
                await startSend(.file, title: "Sending \(got.name)") { client in
                    try await client.startSend(upload: got.upload, to: nil, replace: false, reader: self.send.reader)
                }
            }
        } catch {
            send.file = .idle(problem: heard(error).sentence)
        }
    }

    /// Picks one of the apps a held file could go to.
    public func choose(app name: String) {
        guard case .asking(let upload, _) = send.file else { return }
        send.file = .asking(upload, to: name)
    }

    /// Sends the held file where the owner has now said it goes.
    public func confirmFile() async {
        guard case .asking(let upload, let to) = send.file else { return }
        let app: SendApp?
        if let choices = upload.choices, !choices.isEmpty {
            app = choices.first { $0.name == to }
        } else {
            app = upload.app
        }
        guard let app else { return }
        await startSend(.file, title: "Sending \(upload.name)") { client in
            try await client.startSend(upload: upload.upload, to: app.name, replace: app.replaces != nil, reader: self.send.reader)
        }
    }

    public func cancelFile() {
        pdfConversion?.cancel()
        send.file = .idle(problem: "")
        if send.jobFor == .file, send.job?.running != true {
            send.job = nil
            send.jobFor = nil
        }
    }

    /// Sends a web address as an article.
    ///
    /// - Returns: whether it was taken, so the field can be cleared.
    @discardableResult
    public func send(address typed: String) async -> Bool {
        let (address, problem) = Advice.webAddress(typed)
        send.addressProblem = problem
        guard !address.isEmpty else { return false }
        if send.job?.running == true {
            send.addressProblem = "Something is still being sent. Send this when it has finished."
            return false
        }
        return await startSend(.address, title: "Sending an article") { client in
            try await client.sendAddress(address, reader: self.send.reader)
        }
    }

    public func sendQueue() async {
        await startSend(.queue, title: "Sending what is waiting") { client in
            try await client.sendQueue(reader: self.send.reader)
        }
    }

    /// Takes one waiting thing out of the queue without sending it.
    public func forget(waiting item: WaitingItem) async {
        guard let client, send.removing == nil, item.removable else { return }
        send.removing = item.id
        defer { send.removing = nil }
        do {
            send.info = try await client.forgetWaiting(item.id)
            send.queueProblem = ""
        } catch {
            send.queueProblem = heard(error).sentence
        }
    }

    /// Turns sending with the window closed on or off.
    public func setBackgroundSending(_ on: Bool) async {
        guard let client, !send.settingBackground else { return }
        send.settingBackground = true
        defer { send.settingBackground = false }
        do {
            send.info = try await client.setBackgroundSending(on)
            send.backgroundProblem = ""
        } catch {
            send.backgroundProblem = heard(error).sentence
        }
    }

    // The working parts.

    private enum Slot: CaseIterable { case reader, apps, send, errand, connect, dictionary, panel }

    private var isUploading: Bool {
        if case .uploading = send.file { return true }
        return false
    }

    private func sendingElse(problem: String) -> FileStage {
        // A file already on its way keeps its place; the one that was just
        // dropped is the one turned away.
        if case .uploading = send.file { return send.file }
        if case .asking = send.file { return send.file }
        return .idle(problem: problem)
    }

    /// Records how much of a file has gone. The client calls this as the
    /// bytes leave; the render mode calls it to hold an upload part way.
    public func uploaded(_ sent: Int64, of name: String) {
        guard case .uploading(let current, let size, _) = send.file, current == name else { return }
        send.file = .uploading(name: current, size: size, sent: min(sent, size))
    }

    private func job(in slot: Slot) -> FollowedJob? {
        switch slot {
        case .reader: return reader.job
        case .apps: return apps.job
        case .send: return send.job
        case .errand: return errand.job
        case .connect: return connecting?.job
        case .dictionary: return dictionary.job
        case .panel: return panels.job
        }
    }

    private func set(_ job: FollowedJob, in slot: Slot) {
        switch slot {
        case .reader: reader.job = job
        case .apps: apps.job = job
        case .send: send.job = job
        case .errand: errand.job = job
        case .connect: connecting?.job = job
        case .dictionary: dictionary.job = job
        case .panel: panels.job = job
        }
    }

    private func poll(_ slot: Slot) async {
        guard let client, let asked = job(in: slot), asked.running else { return }
        do {
            let report = try await client.job(asked.id, from: asked.next)
            // The owner may have dismissed the job, or started another,
            // while the question was out.
            guard var job = job(in: slot), job.id == asked.id, job.next == asked.next else { return }
            if !report.title.isEmpty { job.title = report.title }
            if !report.text.isEmpty {
                job.text += report.text
                job.lastHeard = now()
            }
            job.next = report.next
            job.running = report.running
            job.ok = report.ok
            job.code = report.code
            job.reason = report.reason
            job.volume = report.volume ?? job.volume
            job.setup = report.setup ?? job.setup
            set(job, in: slot)
            if !job.running { await finished(slot) }
        } catch {
            let failure = heard(error)
            guard failure.kind == .notFound, var job = job(in: slot), job.id == asked.id else { return }
            // The server keeps only so many finished jobs. One it has
            // forgotten cannot be followed, and is shown as stopped with
            // that as the reason rather than left running for ever.
            job.running = false
            job.ok = false
            job.text += "\nkobo: this job is no longer remembered\n"
            set(job, in: slot)
        }
    }

    private func finished(_ slot: Slot) async {
        switch slot {
        case .reader:
            await refresh()
        case .apps:
            apps.changed = appsTarget?.plugged != nil
            await loadApps()
        case .send:
            await loadSend()
        case .errand:
            // An update that found something has selected another release,
            // and the state is where that is said.
            await refresh()
        case .connect:
            break
        case .dictionary:
            await loadDictionaries()
        case .panel:
            await panelJobFinished()
        }
    }

    private func startReaderJob(_ again: Again) async {
        guard let client else { return }
        reader.error = ""
        do {
            let id: Int
            let title: String
            let volume: String
            switch again {
            case .install(let target):
                id = try await client.installCobalt(volume: target)
                volume = target
                let reader = state?.readers.first { $0.volume == target }
                title = reader?.cobalt == nil ? "Installing Cobalt" : reader?.standing == .current ? "Installing Cobalt again" : "Updating Cobalt"
            case .remove(let target):
                id = try await client.removeCobalt(volume: target)
                volume = target
                title = "Removing Cobalt"
            case .repair(let target):
                id = try await client.repairReader(volume: target)
                volume = target
                title = "Repairing Cobalt"
            case .backup(let target):
                id = try await client.backUpReader(volume: target)
                volume = target
                title = "Backing up the reader"
            case .apps:
                return
            }
            reader.plan = nil
            reader.repair = nil
            reader.notice = ""
            reader.job = FollowedJob(id: id, kind: .reader, title: title, volume: volume, began: now(), again: again)
            await poll(.reader)
        } catch {
            reader.error = heard(error).sentence
        }
    }

    @discardableResult
    private func startSend(_ part: SendPart, title: String, _ start: (Client) async throws -> Int) async -> Bool {
        guard let client else { return false }
        do {
            let id = try await start(client)
            send.jobFor = part
            send.job = FollowedJob(id: id, kind: .send, title: title, volume: nil, began: now())
            send.queueProblem = ""
            if part == .file { send.file = .idle(problem: "") }
            await poll(.send)
            return true
        } catch {
            let sentence = heard(error).sentence
            switch part {
            case .address: send.addressProblem = sentence
            case .file: send.file = .idle(problem: sentence)
            case .queue: send.queueProblem = sentence
            }
            return false
        }
    }

    /// Picks up jobs that were already running when the window opened.
    private func resume(_ jobs: [JobSummary]) {
        if let running = Advice.runningJob(jobs, kind: .reader) {
            var job = FollowedJob(id: running.id, kind: .reader, title: running.title, volume: running.volume, began: now())
            job.setup = running.setup
            // The two sorts of reader job share a queue and are shown in
            // different places. The title is the only thing that tells
            // them apart from here.
            if running.title.contains("app") {
                apps.job = job
            } else if running.title.contains("dictionary") {
                dictionary.job = job
            } else {
                reader.job = job
            }
        }
        if let running = Advice.runningJob(jobs, kind: .send) {
            let job = FollowedJob(id: running.id, kind: .send, title: running.title, volume: nil, began: now())
            // Three things share the queue that talks to a reader over
            // Wi-Fi, and as with the reader's own queue the title is what
            // tells them apart. An account being connected belongs to an
            // app's page, which a window that has just opened is not on; it
            // finishes by itself and is not followed.
            if running.title.hasPrefix("Checking") {
                errand = ErrandDesk(open: .check, job: job)
            } else if !running.title.hasPrefix("Connecting") {
                send.jobFor = running.title.contains("waiting") ? .queue : running.title.contains("article") ? .address : .file
                send.job = job
            }
        }
        if let running = Advice.runningJob(jobs, kind: .computer) {
            errand = ErrandDesk(open: .update, job: FollowedJob(id: running.id, kind: .computer, title: running.title, volume: nil, began: now()))
        }
    }

    /// Brings what the owner had chosen back into line with what is
    /// plugged in now.
    private func settle() {
        let readers = state?.readers ?? []
        if state != nil { dismissedInstalls.formIntersection(readers.map(\.volume)) }
        if let volume = chosenVolume, !readers.contains(where: { $0.volume == volume }) { chosenVolume = nil }
        if let plan = reader.plan, chosen.reader?.volume != plan.volume { reader.plan = nil }
        if let repair = reader.repair, chosen.reader?.volume != repair.volume { reader.repair = nil }
        let key = appsTarget?.key ?? ""
        if key != apps.key {
            apps = AppsDesk(key: key, query: apps.query, job: apps.job, changed: apps.changed && !key.isEmpty)
        }
        settlePanels()
        settleDictionaries()
    }

    /// Drops the list of dictionaries when it is of another reader than the
    /// one they are shown for now. Asked again whenever the list is read,
    /// because the saved Kobo it follows changes when its settings open,
    /// which is not a change of state the server reports.
    private func settleDictionaries() {
        let key = dictionaryKey
        if key != dictionary.key {
            var fresh = DictionaryDesk(key: key)
            // A job found running as the window opened is kept: it was put
            // here before the reader it belongs to had been read.
            if dictionary.key.isEmpty { fresh.job = dictionary.job }
            dictionary = fresh
        }
    }

    /// What the list of dictionaries belongs to: the card it was read from,
    /// or the saved Kobo that was asked.
    private var dictionaryKey: String {
        switch dictionaryTarget {
        case .cable(let reader): return reader.volume
        case .wifi(let name): return "wifi \(name)"
        case nil: return ""
        }
    }

    /// Sorts an error into a `Failure` and acts on the two kinds that say
    /// something about more than the request they came back from.
    func heard(_ error: Error) -> Failure {
        let failure = error as? Failure ?? .unreachable
        if failure.endsTheSession {
            lose(Lost(.refused))
        } else if failure.kind == .gone {
            // The reader named has been unplugged. The list of readers is
            // out of date by up to two seconds; this brings it up to date
            // now so the place stops offering what was just refused.
            Task { await self.refresh() }
        }
        return failure
    }

    private func lose(_ lost: Lost) {
        guard link == .connected else { return }
        link = .lost(lost)
        client = nil
    }
}
