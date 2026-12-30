import AppKit
import CobaltKit
import MirrorKit
import SwiftUI

/// Mirror, for as long as it is switched on: the engine that reads the
/// screen, what it last said, and its item in the menu bar.
///
/// It outlives the window. Somebody reading a paper on their Kobo has no use
/// for this window on the screen the paper is on.
@MainActor
final class Mirroring: NSObject, ObservableObject, NSMenuDelegate {
    @Published private(set) var state = MirrorState()
    @Published private(set) var never: [String] = []
    /// Nothing on a Mac that cannot run it.
    @Published private(set) var ocr: OcrModel?
    @Published private(set) var fetching = false
    @Published private(set) var ocrProblem = ""

    private let choices = MirrorChoices(.standard)
    private var engine: Engine?
    private var stopping = false
    private var item: NSStatusItem?
    private var waiting: Task<Void, Never>?
    private var showWindow: (() -> Void)?
    private var fetch: Task<Void, Never>?

    // MARK: Switching

    /// Goes on as it was left, and listens for Terminal changing it.
    func restore(showing window: @escaping () -> Void) {
        showWindow = window
        never = choices.never
        // Kept for a page being read now, and that was before.
        choices.held = false
        DistributedNotificationCenter.default().addObserver(
            self, selector: #selector(chosen), name: MirrorChoices.changed, object: nil)
        if choices.on { set(true) }
    }

    @objc private func chosen() {
        UserDefaults.standard.synchronize()
        if choices.on != state.on { set(choices.on) }
        if choices.held != state.held { hold(choices.held) }
        if choices.never != never { refuse(choices.never) }
    }

    func set(_ on: Bool) {
        choices.on = on
        guard on != state.on else { return }
        state.on = on
        if on {
            showItem()
            begin()
        } else {
            quit()
            choices.held = false
            state = MirrorState()
            if let item { NSStatusBar.system.removeStatusItem(item) }
            item = nil
        }
    }

    /// Stops watching the screen without forgetting that it is on.
    func quit() {
        waiting?.cancel()
        waiting = nil
        stopEngine()
    }

    private func stopEngine() {
        guard let ended = engine else { return }
        engine = nil
        stopping = true
        ended.stop { [weak self] in
            Task { @MainActor in self?.stopping = false }
        }
    }

    func hold(_ held: Bool) {
        choices.held = held
        state.held = held
        engine?.hold(held)
    }

    func refuse(_ programs: [String]) {
        choices.never = programs
        never = choices.never
        engine?.never(Set(never))
    }

    // MARK: The OCR model

    func lookForOcr() async {
        guard let answer = try? await ToolCommand(["mirror", "ocr", "--json"]).run(timeout: .seconds(20)),
              let model: OcrModel = try? ToolCommand.decode(answer, for: "mirror ocr") else { return }
        if ocr != model { ocr = model }
    }

    /// Fetches it, going on from wherever it was stopped before.
    func getOcr() {
        guard !fetching else { return }
        fetching = true
        ocrProblem = ""
        fetch = Task { [weak self] in
            let watching = Task { [weak self] in
                while !Task.isCancelled {
                    await self?.lookForOcr()
                    try? await Task.sleep(for: .seconds(1))
                }
            }
            var problem = ""
            do {
                _ = try await ToolCommand(["mirror", "ocr", "get"]).run(timeout: .seconds(24 * 3600))
            } catch is CancellationError {
            } catch {
                problem = error.localizedDescription
            }
            watching.cancel()
            await self?.lookForOcr()
            self?.ocrProblem = problem
            self?.fetching = false
        }
    }

    func stopOcr() { fetch?.cancel() }

    func removeOcr() {
        Task {
            do {
                _ = try await ToolCommand(["mirror", "ocr", "remove"]).run(timeout: .seconds(60))
            } catch {
                ocrProblem = error.localizedDescription
            }
            await lookForOcr()
        }
    }

    // MARK: Running

    /// Starts the engine once it may read windows and the helper that keeps
    /// pages for the Kobo is up, and starts it again if it stops.
    private func begin() {
        waiting?.cancel()
        waiting = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                self.permissions()
                if self.engine == nil, !self.stopping, self.state.mayRead {
                    await self.startHelper()
                    guard !Task.isCancelled, self.state.on else { return }
                    self.startEngine()
                }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    /// The Kobo asks the same helper Sidekick and Deck use. It is started
    /// here when it is not running, so turning Mirror on is all there is to
    /// do.
    private func startHelper() async {
        guard let answer = try? await ToolCommand(["sidekick", "status", "--json"]).run(timeout: .seconds(20)),
              let status: SidekickStatus = try? ToolCommand.decode(answer, for: "sidekick status"),
              !status.running else { return }
        _ = try? await ToolCommand(["sidekick", "run"]).run(timeout: .seconds(30))
    }

    private func startEngine() {
        var settings = Engine.Settings()
        settings.never = Set(never)
        // For trying a development build without it reading everything else
        // on the screen: the programs it may look at, by process number.
        settings.only = Set((ProcessInfo.processInfo.environment["COBALT_MIRROR_ONLY"] ?? "")
            .split(separator: ",").compactMap { Int32($0) })
        do {
            let engine = try Engine(command: ToolCommand.installed, settings: settings) { [weak self] event in
                Task { @MainActor in self?.heard(event) }
            }
            self.engine = engine
            engine.start()
            if state.held { engine.hold(true) }
            state.trouble = ""
        } catch {
            state.trouble = "The kobo command could not be started."
        }
    }

    private func heard(_ event: Engine.Event) {
        guard state.on, engine != nil else { return }
        switch event {
        case .watching(let open):
            state.open = open
            state.trouble = ""
            if !open { page("", source: "", program: 0) }
        case .showing(let title, let source, let program, _, _):
            state.trouble = ""
            page(title, source: source, program: program)
        case .trouble(let why):
            state.trouble = why
        case .letGo:
            choices.held = false
            state.held = false
        case .ended:
            // Left out of `trouble`: it is started again within two seconds.
            stopEngine()
            state.open = false
        }
    }

    private func page(_ title: String, source: String, program: Int32) {
        let owner = program == 0 ? nil : NSRunningApplication(processIdentifier: program)
        state.title = title
        state.source = source
        state.program = owner?.bundleIdentifier ?? ""
        state.programName = owner?.localizedName ?? ""
    }

    private func permissions() {
        if state.mayRead != Eyes.allowed { state.mayRead = Eyes.allowed }
        if state.mayPicture != Capture.allowed { state.mayPicture = Capture.allowed }
    }

    /// For drawing the page in each of its states.
    func pretend(_ state: MirrorState, never: [String], ocr: OcrModel? = nil, fetching: Bool = false) {
        self.state = state
        self.never = never
        self.ocr = ocr
        self.fetching = fetching
    }

    // MARK: The menu bar

    private func showItem() {
        guard item == nil else { return }
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.image = NSImage(systemSymbolName: PanelApp.mirror.symbol, accessibilityDescription: "Mirror".cobaltText)
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.delegate = self
        item.menu = menu
        self.item = item
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        for entry in Self.entries(for: state, target: self) { menu.addItem(entry) }
    }

    /// The menu, made apart from the menu bar so it can be looked at.
    static func entries(for state: MirrorState, target: Mirroring) -> [NSMenuItem] {
        func entry(_ title: String, _ action: Selector?) -> NSMenuItem {
            let entry = NSMenuItem(title: title, action: action, keyEquivalent: "")
            entry.target = target
            entry.isEnabled = action != nil
            return entry
        }
        let line = state.line(in: InterfaceLanguage.presentation)
        let now = entry(line.count > 60 ? line.prefix(59) + "…" : line, nil)
        let hold = entry("Keep This Page".cobaltText, #selector(toggleHold))
        hold.state = state.held ? .on : .off
        hold.isEnabled = state.canHold
        var entries = [now, .separator(), hold]
        if state.canRefuse {
            entries.append(entry(InterfaceLanguage.format("Never Show {0}", state.programName), #selector(refuseShown)))
        }
        entries += [
            .separator(),
            entry("Open Cobalt".cobaltText, #selector(openWindow)),
            entry("Turn Off Mirror".cobaltText, #selector(turnOff)),
        ]
        return entries
    }

    @objc private func toggleHold() { hold(!state.held) }
    @objc private func refuseShown() { refuse(never + [state.program]) }
    @objc private func openWindow() { showWindow?() }
    @objc private func turnOff() { set(false) }
}
