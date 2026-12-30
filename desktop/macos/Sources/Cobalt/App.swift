import LiveKit
import AppKit
import CobaltKit
import Combine
import SwiftUI
import UniformTypeIdentifiers

/// Finding a server for the window, in whichever direction it was started.
@MainActor
final class Launch {
    /// Who started whom. Read once: it decides which program macOS holds
    /// responsible for the reader's drive, and that does not change when
    /// the server is started again.
    let origin: Origin
    var whenServerStops: (@MainActor (String) -> Void)?
    /// Whether the server in use is the one a terminal started.
    private(set) var servedByTerminal = false
    /// Whether the server in use is one this app started, from the
    /// installed command and not from a session or a command a developer
    /// named. Only such a window is the owner's everyday Cobalt, and only
    /// it keeps itself up to date.
    var ownsServer: Bool { server != nil && environment["COBALT_UI_KOBO"] == nil }

    private var server: ServerProcess?
    private var firstAttempt = true
    private let environment = ProcessInfo.processInfo.environment

    init() {
        origin = environment["COBALT_UI_HANDOFF"] == "stdin" ? .terminal : .finder
    }

    func connect() async -> Result<Client, Lost> {
        let first = firstAttempt
        firstAttempt = false
        servedByTerminal = false
        if first {
            // Started by `kobo ui`: the session is one line on standard
            // input. This can only be tried once, because the line is gone
            // once read and the command that wrote it is the one being
            // replaced if the owner starts again.
            if origin == .terminal,
               let line = await Handoff.line(from: .standardInput, within: 5),
               let session = Handoff.session(fromLine: line) {
                servedByTerminal = true
                return .success(Client(session: session))
            }
            if let session = Handoff.session(environment: environment) {
                return .success(Client(session: session))
            }
        }
        server?.stop()
        server = nil
        // The kobo command is installed in the same folder as the app. The
        // installer's copy in Applications has no such neighbour and reaches
        // the command through the installer's launcher, which runs the
        // release that copy came from. A development build may name one.
        let command = environment["COBALT_UI_KOBO"].map { URL(fileURLWithPath: $0) }
            ?? InstalledCommand.locate(
                beside: Bundle.main.bundleURL,
                environment: environment,
                home: FileManager.default.homeDirectoryForCurrentUser
            )
        do {
            let started = try await ServerProcess.start(command: command) { [weak self] said in
                Task { @MainActor in self?.whenServerStops?(said) }
            }
            server = started
            return .success(Client(session: started.session))
        } catch let trouble as ServerProcess.Trouble {
            switch trouble {
            case .missing(let path): return .failure(Lost(.missing(path: path)))
            case .exited(let said): return .failure(Lost(.exited(said: said)))
            case .silent(let seconds): return .failure(Lost(.silent(seconds: seconds)))
            case .garbled: return .failure(Lost(.garbled))
            }
        } catch {
            return .failure(Lost(.stopped))
        }
    }

    func stop() {
        server?.stop()
    }
}

/// The questions the app asks in a sheet, built here so the render mode
/// can draw exactly what the owner is shown.
@MainActor
enum Questions {
    static func alert(for question: QuitQuestion) -> NSAlert {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = question.title.cobaltText
        alert.informativeText = question.detail.cobaltText
        alert.addButton(withTitle: question.stay.cobaltText)
        alert.addButton(withTitle: question.leave.cobaltText)
        return alert
    }

    static func removal(of title: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = InterfaceLanguage.format("Remove {0} from this reader?", title.cobaltText)
        alert.informativeText = "Its data is kept.".cobaltText
        alert.addButton(withTitle: "Remove".cobaltText)
        alert.addButton(withTitle: "Cancel".cobaltText)
        alert.buttons.first?.hasDestructiveAction = true
        return alert
    }

    static func askToRemove(id: String, title: String, store: Companion) {
        // The reader is taken now, while the owner can see which one the
        // Apps place is about, and not when they answer.
        guard let pin = store.appsPin else { return }
        let alert = removal(of: title)
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        alert.beginSheetModal(for: window) { response in
            guard response == .alertFirstButtonReturn else { return }
            Task { await store.removeApp(id: id, title: title, on: pin) }
        }
    }

    static func chooseFile(store: Companion) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.message = "Choose a file to send to your Kobo.".cobaltText
        panel.prompt = "Send".cobaltText
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow else { return }
        panel.beginSheetModal(for: window) { response in
            Task { @MainActor in
                guard response == .OK, let url = panel.url else { return }
                Drops.take(url, into: store)
            }
        }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate, NSMenuItemValidation {
    private lazy var liveTools = LiveWindow(command:
        ProcessInfo.processInfo.environment["COBALT_UI_KOBO"].map { URL(fileURLWithPath: $0) }
        ?? InstalledCommand.locate(beside: Bundle.main.bundleURL, environment: ProcessInfo.processInfo.environment,
                                   home: FileManager.default.homeDirectoryForCurrentUser),
        say: { InterfaceLanguage.text($0) })
    @objc func showLiveTools(_ sender: Any?) {
        liveTools.show(readers: store?.send.info?.readers.map(\.name) ?? [])
    }

    let windowLaunch = WindowLaunch()
    private let desk = Desk()
    private let launch = Launch()
    private var store: Companion!
    private var window: NSWindow!
    /// Built the first time it is asked for and kept, so it comes back on
    /// the pane and in the place it was left.
    private var settings: NSWindow?
    private var watching: Set<AnyCancellable> = []
    private var polling: [Task<Void, Never>] = []
    /// Files and links handed over before there was a server to take them.
    private var waiting: [URL] = []
    /// Set once the owner has said to go ahead and close on running work,
    /// so the question is asked once and not again on the way out.
    private var agreedToLeave = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard windowLaunch.isPrimary else {
            Task {
                if await windowLaunch.waitForPreviousCopy() {
                    NSApp.setActivationPolicy(.regular)
                    startWindow()
                } else {
                    if !CommandLine.arguments.contains(WindowLaunch.replacing) || !waiting.isEmpty {
                        windowLaunch.reopen(with: waiting)
                    }
                    // A second kobo ui can stop its temporary server quietly.
                    exit(launch.origin == .terminal ? 10 : 0)
                }
            }
            return
        }
        startWindow()
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        guard let window else { return true }
        if window.isMiniaturized { window.deminiaturize(nil) }
        window.makeKeyAndOrderFront(nil)
        return false
    }

    private func startWindow() {
        if InterfaceLanguage.index(UserDefaults.standard.string(forKey: InterfaceLanguage.key)) == nil,
           !CommandLine.arguments.contains(Relaunch.outOfSight) {
            LanguageChoice(first: true).choose()
        }
        desk.availability.restore()
        desk.mirroring.restore { [weak self] in self?.showMirror() }
        let launch = launch
        // A build run outside its bundle has no version of its own, and
        // then nothing is compared.
        let version = Bundle.main.bundleURL.pathExtension == "app"
            ? Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String
            : nil
        store = Companion(
            place: Place(named: UserDefaults.standard.string(forKey: "place")),
            appVersion: version,
            origin: launch.origin
        ) { await launch.connect() }
        store.language = InterfaceLanguage.presentation
        launch.whenServerStops = { [weak self] said in self?.store.serverStopped(said: said) }

        NSApp.mainMenu = Menus.build(for: self)
        NotificationCenter.default.publisher(for: .cobaltLanguageChanged)
            .sink { [weak self] _ in
                guard let self else { return }
                self.store.language = InterfaceLanguage.presentation
                NSApp.mainMenu = Menus.build(for: self)
                if let tabs = self.settings?.contentViewController as? NSTabViewController {
                    for (item, tab) in zip(tabs.tabViewItems, SettingsWindow.Tab.allCases) {
                        item.label = tab.title
                    }
                    if let title = tabs.tabView.selectedTabViewItem?.label { self.settings?.title = title }
                }
            }.store(in: &watching)
        window = MainWindow.make(store: store, desk: desk)
        window.delegate = self
        window.center()
        // After the first run the window comes back where it was left.
        window.setFrameAutosaveName("Cobalt")
        if CommandLine.arguments.contains(Relaunch.outOfSight) {
            // Opened by a window an update had left behind, at a moment
            // when that window was out of the owner's sight. This one takes
            // its place where it was: behind the owner's work, and hidden if
            // the app was.
            window.orderBack(nil)
            if CommandLine.arguments.contains(Relaunch.hidden) { NSApp.hide(nil) }
        } else {
            window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
        }

        store.$place.dropFirst().sink { place in
            UserDefaults.standard.set(place.rawValue, forKey: "place")
        }.store(in: &watching)

        polling.append(Task { [store, weak self] in
            await store?.start()
            self?.store.jobsEchoInTerminal = launch.servedByTerminal
            self?.deliverWaiting()
            // The state is read every two seconds. A place that shows
            // something only the server knows is brought up to date on the
            // same beat, so an article that went while the window was open
            // leaves the queue without the owner asking.
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                await store?.refresh()
                if store?.link == .connected, store?.place == .send || store?.send.info?.waiting.isEmpty == false {
                    await store?.loadSend()
                }
            }
        })
        polling.append(Task { [store] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 700_000_000)
                await store?.tick()
            }
        })
        // A reader can charge, reboot or move while the window stays open.
        // Keep slow network discovery independent of the local state timer.
        polling.append(Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(5)) } catch { return }
                guard let self, let window = self.window, window.occlusionState.contains(.visible) else { continue }
                await self.store?.refreshSavedReadersIfNeeded()
            }
        })
        // Once a minute is often enough to notice an update finished under
        // the window and to find a moment to move onto it, and reading one
        // small file that often costs nothing.
        polling.append(Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 60_000_000_000)
                await self?.keepUpToDate()
            }
        })
    }

    // Keeping this computer up to date.

    private let opened = Date()
    /// When the newer release last failed to open, so it is not tried
    /// again every minute.
    private var relaunchFailed: Date?
    /// Set from the moment the newer release is asked to open, so it is
    /// asked once, and cleared only if it did not.
    private var relaunching = false

    /// The owner's way to turn this off, until there is a setting for it:
    /// `defaults write io.github.bandarlabs.cobalt AutomaticUpdates -bool false`.
    private static let automaticUpdatesKey = "AutomaticUpdates"
    /// When this computer was last asked about, by any window.
    private static let lastCheckKey = "AutomaticUpdateCheckedAt"

    /// Moves this window onto a newer release installed under it, or asks
    /// for an update when one is due, whichever there is to do.
    ///
    /// Both wait for the owner to be elsewhere. The question waits for the
    /// app not to be the one in front, so a button pressed meanwhile is not
    /// refused because an update is busy. The swap also waits for the
    /// window to be out of sight, hidden, in the Dock or covered, with
    /// nothing in progress, so nothing the owner is looking at or in the
    /// middle of goes away. Until then the window says a newer release is
    /// installed, and the owner can open it at once.
    private func keepUpToDate() async {
        guard let store, !relaunching, keepsItselfUpToDate, store.link == .connected,
              let installed = store.computer?.update else { return }
        let now = Date()
        let target = SelfUpdate.relaunchTarget(
            installed: installed,
            appVersion: store.appVersion,
            bundle: Bundle.main.bundleURL,
            onDisk: SelfUpdate.versionOnDisk(of: Bundle.main.bundleURL)
        )
        if let target {
            if relaunchFailed.map({ now.timeIntervalSince($0) >= SelfUpdate.relaunchRetry }) ?? true, outOfSight, quiet(now: now) {
                relaunch(target, quietly: true)
            }
            return
        }
        let defaults = UserDefaults.standard
        guard installed.running, !NSApp.isActive, store.computer?.network != false,
              SelfUpdate.checkIsDue(opened: opened, lastCheck: defaults.object(forKey: Self.lastCheckKey) as? Date, now: now),
              store.nothingInProgress else { return }
        // Written before the question and not after its answer, so one that
        // fails waits as long as one that found nothing.
        defaults.set(now, forKey: Self.lastCheckKey)
        await store.updateInBackground()
    }

    /// Resolve a quit prompt before starting a replacement. The user can
    /// leave the prompt open indefinitely, or cancel and keep this window.
    func relaunch(_ target: URL, quietly: Bool = false) {
        guard !relaunching else { return }
        relaunching = true
        if let question = desk.tools.quitQuestion ?? store.quitQuestion {
            guard !quietly else { relaunching = false; return }
            Questions.alert(for: question).beginSheetModal(for: window.attachedSheet ?? window) { [weak self] response in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    guard response == .alertSecondButtonReturn else { self.relaunching = false; return }
                    self.startReplacement(target, quietly: false, confirmed: true)
                }
            }
        } else {
            startReplacement(target, quietly: quietly, confirmed: false)
        }
    }

    private func startReplacement(_ target: URL, quietly: Bool, confirmed: Bool) {
        Relaunch.start(target, quietly: quietly) { [weak self] opened in
            guard let self else { return }
            if opened {
                self.agreedToLeave = confirmed
                NSApp.terminate(nil)
            } else {
                self.relaunching = false
                self.relaunchFailed = Date()
                if !quietly {
                    self.window.makeKeyAndOrderFront(nil)
                    self.say("Couldn’t open Cobalt", "Open Cobalt from Applications or run the Mac installer again.")
                }
            }
        }
    }

    /// Whether this window is the kind that updates itself: a bundled app,
    /// opened by itself and not by a terminal, running the installed
    /// command, with the owner not having turned it off.
    private var keepsItselfUpToDate: Bool {
        Bundle.main.bundleURL.pathExtension == "app"
            && launch.origin == .finder
            && launch.ownsServer
            && (UserDefaults.standard.object(forKey: Self.automaticUpdatesKey) as? Bool ?? true)
    }

    /// Whether the window is somewhere the owner cannot see it.
    private var outOfSight: Bool {
        guard let window, !NSApp.isActive else { return false }
        return NSApp.isHidden || window.isMiniaturized || !window.isVisible || !window.occlusionState.contains(.visible)
    }

    /// Whether nothing in the window or behind it would be cut short by
    /// closing it now.
    private func quiet(now: Date) -> Bool {
        guard let store, desk.tools.active == nil, store.nothingInProgress, window?.attachedSheet == nil,
              settings?.isVisible != true, desk.readerSettings == nil, !desk.addingReader,
              !Listener.shared.recording else { return false }
        let config = SelfUpdate.configFolder(
            environment: ProcessInfo.processInfo.environment,
            home: FileManager.default.homeDirectoryForCurrentUser
        )
        return !SelfUpdate.queueIsClaimed(config: config, now: now)
    }

    /// With Mirror on, the window can be closed and the page goes on
    /// following. Its item in the menu bar says so and turns it off.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        !desk.mirroring.state.on
    }

    private func showMirror() {
        store.place = .reader
        store.panel = .mirror
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    // Recheck after a hidden window is restored, even if the app was
    // already active. The store coalesces this with activation and polling.
    func windowDidChangeOcclusionState(_ notification: Notification) {
        if window?.occlusionState.contains(.visible) == true {
            Task { [store] in await store?.refreshSavedReadersIfNeeded(atOnce: true) }
        }
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        Task { [store] in await store?.refreshSavedReadersIfNeeded(atOnce: true) }
    }

    /// The app is its one window. Closing it with Settings still open would
    /// leave Settings as the whole of the app, so Settings goes with it and
    /// the app ends as it does with no Settings open.
    func windowWillClose(_ notification: Notification) {
        guard notification.object as? NSWindow === window else { return }
        settings?.close()
    }

    func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool { true }

    /// A file or a link dropped on the Dock icon, or opened with Cobalt.
    func application(_ application: NSApplication, open urls: [URL]) {
        waiting.append(contentsOf: urls)
        deliverWaiting()
    }

    private func deliverWaiting() {
        guard let store, store.link == .connected else { return }
        // One thing is sent at a time, so of several dropped at once the
        // first is taken and the rest are named as not sent by the place.
        for url in waiting { Drops.take(url, into: store) }
        waiting.removeAll()
    }

    // Leaving while something is running.

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard !agreedToLeave, let question = desk.tools.quitQuestion ?? store.quitQuestion else { return true }
        Questions.alert(for: question).beginSheetModal(for: sender) { [weak self] response in
            Task { @MainActor [weak self] in
                guard response == .alertSecondButtonReturn else { return }
                self?.agreedToLeave = true
                sender.close()
            }
        }
        return false
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !agreedToLeave, let question = desk.tools.quitQuestion ?? store?.quitQuestion, let window, window.isVisible else { return .terminateNow }
        Questions.alert(for: question).beginSheetModal(for: window) { [weak self] response in
            Task { @MainActor [weak self] in
                let leave = response == .alertSecondButtonReturn
                self?.agreedToLeave = leave
                sender.reply(toApplicationShouldTerminate: leave)
            }
        }
        return .terminateLater
    }

    func applicationWillTerminate(_ notification: Notification) {
        liveTools.stop()
        store?.pdfConversion?.cancel()
        polling.forEach { $0.cancel() }
        desk.availability.stop()
        desk.mirroring.quit()
        launch.stop()
        Previews.clear()
    }

    // What the menus do.

    @objc func showPlace(_ sender: NSMenuItem) {
        guard let place = Place.allCases.first(where: { $0.rawValue == sender.representedObject as? String }) else { return }
        store.place = place
        window.makeKeyAndOrderFront(nil)
    }

    @objc func sendFile(_ sender: Any?) {
        store.place = .send
        Questions.chooseFile(store: store)
    }

    @objc func sendWebAddress(_ sender: Any?) {
        store.place = .send
        // The field does not exist until the place has been drawn.
        DispatchQueue.main.async { self.desk.addressFocus += 1 }
    }

    @objc func findApp(_ sender: Any?) {
        // The field is the list's, so a page that is open gives way to it.
        store.closeApp()
        store.place = .apps
        window.makeKeyAndOrderFront(nil)
        DispatchQueue.main.async {
            let search = self.window.toolbar?.items.compactMap { $0 as? NSSearchToolbarItem }.first
            search?.beginSearchInteraction()
        }
    }

    @objc func checkAgain(_ sender: Any?) {
        Task {
            await store.refresh()
            switch store.place {
            case .reader: break
            case .apps:
                await store.reloadStoreAndReader()
            case .send:
                await store.loadSend()
                await store.loadBrowsers()
            }
        }
    }

    @objc func showSettings(_ sender: Any?) {
        openSettings(on: nil)
    }

    /// Settings, on the pane that sets up browsers. Send to Kobo and the
    /// end of an install both point at it.
    @objc func showBrowserSettings(_ sender: Any?) {
        openSettings(on: .browsers)
    }

    private func openSettings(on tab: SettingsWindow.Tab?) {
        desk.installedApp = InstalledCommand.installedApp(beside: Bundle.main.bundleURL)
        if let settings {
            if let tab { SettingsWindow.show(tab, in: settings) }
        } else {
            let made = SettingsWindow.make(store: store, desk: desk, opening: tab ?? .general)
            made.center()
            made.setFrameAutosaveName("CobaltSettings")
            settings = made
        }
        settings?.makeKeyAndOrderFront(nil)
    }

    @objc func showScope(_ sender: NSMenuItem) {
        guard let scope = StoreScope(rawValue: sender.representedObject as? String ?? "") else { return }
        store.closeApp()
        store.place = .apps
        desk.scope = scope
        window.makeKeyAndOrderFront(nil)
    }

    /// Back from an app's page to the store, as the button in the toolbar
    /// does.
    @objc func goBack(_ sender: Any?) {
        store.closeApp()
    }

    @objc func sendWaiting(_ sender: Any?) {
        store.place = .send
        Task { await store.sendQueue() }
    }

    @objc func updateAllApps(_ sender: Any?) {
        store.place = .apps
        let updates = store.storefront.updates
        Task { await store.installApps(updates) }
    }

    @objc func getOpenApp(_ sender: Any?) {
        guard let entry = openApp else { return }
        Task { await store.installApps([entry.id]) }
    }

    @objc func removeOpenApp(_ sender: Any?) {
        guard let entry = openApp else { return }
        Questions.askToRemove(id: entry.id, title: entry.title, store: store)
    }

    /// The app whose page is open, which is the one the Apps menu acts on.
    /// A page hidden behind an app panel is not acted on.
    private var openApp: StoreEntry? {
        guard store.place == .apps, store.shownPanel == nil, let id = store.store.open else { return nil }
        return store.storefront(unfiltered: id)
    }

    @objc func repairReader(_ sender: Any?) {
        store.place = .reader
        Task { await store.openRepairPlan() }
    }

    @objc func backUpReader(_ sender: Any?) {
        store.place = .reader
        Task { await store.backUpReader() }
    }

    @objc func addDictionary(_ sender: Any?) {
        store.place = .reader
        Questions.chooseDictionary(store: store)
    }

    @objc func addAnotherReader(_ sender: Any?) {
        desk.startAdding(store)
        window.makeKeyAndOrderFront(nil)
    }

    @objc func lookForReaders(_ sender: Any?) {
        store.place = .reader
        Task { await store.lookForReaders() }
    }

    @objc func installCobalt(_ sender: Any?) {
        store.place = .reader
        Task { await store.openPlan(undo: false) }
    }

    @objc func removeCobalt(_ sender: Any?) {
        store.place = .reader
        Task { await store.openPlan(undo: true) }
    }

    @objc func ejectReader(_ sender: Any?) {
        guard let reader = store.chosen.reader else { return }
        Task { await store.eject(volume: reader.volume) }
    }

    @objc func chooseAnotherReader(_ sender: Any?) {
        store.place = .reader
        store.chooseAnother()
    }

    @objc func updateComputer(_ sender: Any?) {
        switch store.macUpdateState {
        case .ready, .updating:
            store.open(errand: .update)
            window.makeKeyAndOrderFront(nil)
        default:
            openSettings(on: .general)
        }
    }

    @objc func checkReader(_ sender: Any?) {
        store.open(errand: .check)
        window.makeKeyAndOrderFront(nil)
    }

    /// Asks where to keep the report and writes it there. The text is read
    /// before the panel opens, so a server that cannot be asked is said
    /// before the owner has gone to the trouble of choosing a folder.
    @objc func saveReport(_ sender: Any?) {
        Task {
            switch await store.report() {
            case .success(let text):
                let panel = NSSavePanel()
                panel.nameFieldStringValue = "cobalt-report.txt"
                panel.allowedContentTypes = [.plainText]
                panel.message = "Includes version numbers, item counts and file types. Excludes file contents, keys, full serial numbers and paths.".cobaltText
                panel.prompt = "Save".cobaltText
                panel.beginSheetModal(for: window) { [weak self] response in
                    Task { @MainActor [weak self] in
                        guard response == .OK, let url = panel.url else { return }
                        do {
                            try text.write(to: url, atomically: true, encoding: .utf8)
                        } catch {
                            self?.say("Couldn’t save the report.", error.localizedDescription)
                        }
                    }
                }
            case .failure(let failure):
                say("Couldn’t create the report.", failure.sentence)
            }
        }
    }

    private func say(_ title: String, _ detail: String) {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = title
        alert.informativeText = detail
        alert.addButton(withTitle: "OK")
        alert.beginSheetModal(for: window)
    }

    @objc func showCommands(_ sender: Any?) {
        window.makeKeyAndOrderFront(nil)
        desk.showCommands = true
    }

    @objc func openHelp(_ sender: Any?) {
        if let url = URL(string: "https://bandarlabs.github.io/Cobalt/") { NSWorkspace.shared.open(url) }
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        guard let store else { return false }
        let working = store.link == .connected && store.versionTrouble?.blocks != true
        let reader = store.chosen.reader
        let readerBusy = desk.addingReader || store.running.contains { $0.kind == .reader } || store.reader.plan != nil
        let advice = reader.map { Advice.standing(of: $0, on: store.computer) }
        // The reader whose apps can be changed now, on the cable or on
        // Wi-Fi: writable, with nothing else being written to it.
        let appsTarget = store.appsBusy || store.appsTarget?.plugged?.writable == false ? nil : store.appsTarget
        switch item.action {
        case #selector(showPlace(_:)):
            item.state = store.shownPanel == nil && (item.representedObject as? String) == store.place.rawValue ? .on : .off
            return true
        case #selector(sendFile(_:)):
            return working && store.send.job?.running != true && store.send.info?.readers.isEmpty != true
        case #selector(sendWebAddress(_:)):
            return working && store.send.job?.running != true
        case #selector(findApp(_:)):
            // The store can be searched with no reader plugged in.
            return working
        case #selector(checkAgain(_:)):
            return working
        case #selector(installCobalt(_:)):
            item.title = (advice?.primary == .update ? "Update Cobalt…" : advice?.repair == true ? "Install Cobalt Again…" : "Install Cobalt…").cobaltText
            return working && !readerBusy && reader?.writable != false && (advice?.primary != nil || advice?.repair == true)
        case #selector(removeCobalt(_:)):
            return working && !readerBusy && reader?.writable != false && advice?.removable == true
        case #selector(ejectReader(_:)):
            return working && reader != nil && store.computer?.ejects == true && !store.running.contains { $0.kind == .reader }
        case #selector(updateComputer(_:)):
            // General settings explains how to recover when an update can’t run.
            item.title = (store.macUpdateState == .updating ? "Show Mac Update Progress…" : "Update Cobalt on This Mac…").cobaltText
            return true
        case #selector(checkReader(_:)):
            return working && store.errand.job?.running != true
        case #selector(saveReport(_:)):
            return working
        case #selector(chooseAnotherReader(_:)):
            if case .one(_, let among) = store.chosen { return working && !among.isEmpty && !readerBusy }
            return false
        case #selector(showScope(_:)):
            let chosen = store.place == .apps && store.shownPanel == nil && store.store.open == nil && (item.representedObject as? String) == desk.scope.rawValue
            item.state = chosen ? .on : .off
            return working
        case #selector(goBack(_:)):
            return store.place == .apps && store.shownPanel == nil && store.store.open != nil
        case #selector(sendWaiting(_:)):
            return working && store.send.info?.waiting.isEmpty == false && store.send.job?.running != true
        case #selector(updateAllApps(_:)):
            return working && appsTarget != nil && !store.storefront.updates.isEmpty
        case #selector(getOpenApp(_:)):
            let offer = openApp.map { StoreWords.offer(for: $0, target: store.storeTarget, hasCatalog: store.apps.catalog != nil) }
            item.title = (offer == .update ? "Update" : "Install").cobaltText
            return working && appsTarget != nil && (offer == .get || offer == .update)
        case #selector(removeOpenApp(_:)):
            return working && appsTarget != nil && openApp?.isInstalled == true
        case #selector(repairReader(_:)):
            return working && !readerBusy && reader?.writable == true && reader?.repair.contains(where: \.fixable) == true
        case #selector(backUpReader(_:)):
            // Reading only, so a reader mounted read-only can still be
            // backed up.
            return working && !readerBusy && reader?.cobalt != nil
        case #selector(addDictionary(_:)):
            return working && reader?.writable == true && reader?.cobalt != nil && store.dictionary.job?.running != true
        case #selector(addAnotherReader(_:)):
            return working && !readerBusy && store.reader.job == nil && store.reader.repair == nil
                && !store.reader.planning && store.errand.open == nil && !store.awaitingReader
        case #selector(lookForReaders(_:)):
            return working && !readerBusy && store.canLookForReaders
        default:
            return true
        }
    }
}

/// The menu bar. Built by hand because the app is not a SwiftUI scene, and
/// kept to what a Mac program is expected to have plus the few things this
/// one does.
@MainActor
enum Menus {
    static func build(for delegate: AppDelegate) -> NSMenu {
        let bar = NSMenu()

        let app = menu("Cobalt", in: bar)
        app.addItem(withTitle: "About Cobalt".cobaltText, action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        app.addItem(item("Update Cobalt on This Mac…", #selector(AppDelegate.updateComputer(_:)), "", target: delegate))
        app.addItem(.separator())
        app.addItem(item("Settings…", #selector(AppDelegate.showSettings(_:)), ",", target: delegate))
        app.addItem(.separator())
        let services = NSMenuItem(title: "Services".cobaltText, action: nil, keyEquivalent: "")
        services.submenu = NSMenu(title: "Services".cobaltText)
        NSApp.servicesMenu = services.submenu
        app.addItem(services)
        app.addItem(.separator())
        app.addItem(withTitle: "Hide Cobalt".cobaltText, action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        app.addItem(item("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h", [.command, .option]))
        app.addItem(withTitle: "Show All".cobaltText, action: #selector(NSApplication.unhideAllApplications(_:)), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(withTitle: "Quit Cobalt".cobaltText, action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")

        let file = menu("File", in: bar)
        file.addItem(item("Send File…", #selector(AppDelegate.sendFile(_:)), "o", target: delegate))
        file.addItem(item("Send Web Address…", #selector(AppDelegate.sendWebAddress(_:)), "l", target: delegate))
        file.addItem(item("Send Waiting Items Now", #selector(AppDelegate.sendWaiting(_:)), "d", [.command, .shift], target: delegate))
        file.addItem(.separator())
        file.addItem(withTitle: "Close Window".cobaltText, action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")

        let edit = menu("Edit", in: bar)
        edit.addItem(withTitle: "Undo".cobaltText, action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(item("Redo", Selector(("redo:")), "z", [.command, .shift]))
        edit.addItem(.separator())
        edit.addItem(withTitle: "Cut".cobaltText, action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy".cobaltText, action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste".cobaltText, action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Delete".cobaltText, action: #selector(NSText.delete(_:)), keyEquivalent: "")
        edit.addItem(withTitle: "Select All".cobaltText, action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        edit.addItem(.separator())
        edit.addItem(item("Find an App…", #selector(AppDelegate.findApp(_:)), "f", target: delegate))

        let view = menu("View", in: bar)
        for (index, place) in Place.allCases.enumerated() {
            let entry = item(place.title, #selector(AppDelegate.showPlace(_:)), "\(index + 1)", target: delegate)
            entry.representedObject = place.rawValue
            view.addItem(entry)
        }
        view.addItem(.separator())
        view.addItem(item("Back", #selector(AppDelegate.goBack(_:)), "[", target: delegate))
        view.addItem(item("Check Again", #selector(AppDelegate.checkAgain(_:)), "r", target: delegate))
        view.addItem(.separator())
        view.addItem(item("Show Sidebar", #selector(NSSplitViewController.toggleSidebar(_:)), "s", [.command, .control]))
        view.addItem(item("Enter Full Screen", #selector(NSWindow.toggleFullScreen(_:)), "f", [.command, .control]))

        let reader = menu("Reader", in: bar)
        reader.addItem(item("Live Tools…", #selector(AppDelegate.showLiveTools(_:)), "k", [.command, .option], target: delegate))
        reader.addItem(item("Install Cobalt…", #selector(AppDelegate.installCobalt(_:)), "", target: delegate))
        reader.addItem(item("Repair…", #selector(AppDelegate.repairReader(_:)), "", target: delegate))
        reader.addItem(item("Remove Cobalt…", #selector(AppDelegate.removeCobalt(_:)), "", target: delegate))
        reader.addItem(.separator())
        reader.addItem(item("Back Up Now", #selector(AppDelegate.backUpReader(_:)), "b", target: delegate))
        reader.addItem(item("Add Dictionary…", #selector(AppDelegate.addDictionary(_:)), "", target: delegate))
        reader.addItem(.separator())
        reader.addItem(item("Eject", #selector(AppDelegate.ejectReader(_:)), "e", target: delegate))
        reader.addItem(item("Choose Another Reader", #selector(AppDelegate.chooseAnotherReader(_:)), "", target: delegate))
        reader.addItem(.separator())
        reader.addItem(item("Look for Readers Again", #selector(AppDelegate.lookForReaders(_:)), "", target: delegate))
        reader.addItem(item("Add Another Reader…", #selector(AppDelegate.addAnotherReader(_:)), "", target: delegate))
        reader.addItem(item("Check a Saved Reader…", #selector(AppDelegate.checkReader(_:)), "", target: delegate))

        // What the Apps place does, in the order it is laid out: which
        // apps are shown, all of the updates, then the one app whose page
        // is open.
        let apps = menu("Apps", in: bar)
        for (index, scope) in StoreScope.allCases.enumerated() {
            let entry = item(scope == .all ? "All Apps" : scope.title, #selector(AppDelegate.showScope(_:)), "\(index + 1)", [.command, .option], target: delegate)
            entry.representedObject = scope.rawValue
            apps.addItem(entry)
        }
        apps.addItem(.separator())
        apps.addItem(item("Update All", #selector(AppDelegate.updateAllApps(_:)), "", target: delegate))
        apps.addItem(.separator())
        apps.addItem(item("Install", #selector(AppDelegate.getOpenApp(_:)), "", target: delegate))
        apps.addItem(item("Remove…", #selector(AppDelegate.removeOpenApp(_:)), "", target: delegate))

        let window = menu("Window", in: bar)
        window.addItem(withTitle: "Minimize".cobaltText, action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        window.addItem(withTitle: "Zoom".cobaltText, action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        window.addItem(.separator())
        window.addItem(withTitle: "Bring All to Front".cobaltText, action: #selector(NSApplication.arrangeInFront(_:)), keyEquivalent: "")
        NSApp.windowsMenu = window

        let help = menu("Help", in: bar)
        help.addItem(item("Command Reference…", #selector(AppDelegate.showCommands(_:)), "", target: delegate))
        help.addItem(item("Cobalt on the Web", #selector(AppDelegate.openHelp(_:)), "", target: delegate))
        help.addItem(item("Save a Report…", #selector(AppDelegate.saveReport(_:)), "", target: delegate))
        NSApp.helpMenu = help

        return bar
    }

    private static func menu(_ title: String, in bar: NSMenu) -> NSMenu {
        let entry = NSMenuItem(title: title.cobaltText, action: nil, keyEquivalent: "")
        let menu = NSMenu(title: title.cobaltText)
        entry.submenu = menu
        bar.addItem(entry)
        return menu
    }

    private static func item(_ title: String, _ action: Selector, _ key: String, _ modifiers: NSEvent.ModifierFlags = .command, target: AnyObject? = nil) -> NSMenuItem {
        let item = NSMenuItem(title: title.cobaltText, action: action, keyEquivalent: key)
        item.keyEquivalentModifierMask = modifiers
        item.target = target
        return item
    }
}
