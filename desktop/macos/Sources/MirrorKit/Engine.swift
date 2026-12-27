import AppKit
import ApplicationServices
import Foundation
import os

/// Keeps the reader showing what is in front of the owner.
///
/// Everything here happens on one queue of its own, off the main one: reading
/// a long page takes a tenth of a second or more, and nothing the owner is
/// doing should wait for it. Something new on the screen stops whatever was
/// being read, so going quickly through ten tabs reads the last of them.
public final class Engine {
    public struct Settings {
        /// Programs never to read, by bundle identifier.
        public var never: Set<String> = []
        /// Limits everything to some programs, for trying it out.
        public var only: Set<Int32> = []
        /// Read the screen whether or not Mirror is open on the reader.
        public var always = false
        public init() {}
    }

    /// What happened, for the window and the menu to say.
    public enum Event: Sendable {
        /// `program` is the one the page is open in, and nothing for the
        /// desktop.
        case showing(
            title: String, source: String, program: Int32, kind: String, milliseconds: Int)
        case watching(Bool)
        case trouble(String)
        /// The page was being held, and a link in it was pressed on the reader.
        case letGo
        /// The command that carries pages to the reader has stopped.
        case ended
    }

    private var settings: Settings
    private let say: (Event) -> Void
    private let queue = DispatchQueue(label: "mirror.engine", qos: .userInitiated)
    private var feed: Feed!
    private var turn = 0
    private let turnLock = NSLock()
    /// Looks in a row that were ended before they were done.
    private var cuts = 0
    private var waiting: DispatchWorkItem?

    private var stopped = false
    private var watching = false
    private var held = false
    private var chosen: UInt32?
    private var picked: UInt32?
    private var pressed: CGPoint?
    /// The screen as it was last looked at, and that without its private
    /// windows.
    private var seen = Scene()
    private var scene = Scene()
    private var shown: Shown?
    private var desktop: Desktop?
    private var verdicts: [String: Verdict] = [:]
    private var observer: AXObserver?
    private var observed: pid_t = 0
    private var monitors: [Any] = []
    /// Listeners for programs coming forward, which are let go of another way
    /// than the ones for clicks.
    private var notices: [NSObjectProtocol] = []
    private var ticks = 0
    private var timer: DispatchSourceTimer?

    /// The page the reader has been given.
    private struct Shown {
        var window: UInt32
        var page: Page
        var place: String
        var read: Date
    }

    private struct Desktop {
        var gist: [UInt8]
        var sections: [String]
        var taken: Date
    }

    /// A page read off the screen.
    struct Page {
        var key: String
        var title: String
        var source: String
        var address: String
        var written: Written
        var reading: Reading
        var pid: pid_t
        var view: CGRect
        /// Where its pictures are, for a page made here.
        var folder: URL?
        /// The PDF it was made from.
        var file: URL?
        /// It was read by looking at it, so turning its page changes nothing
        /// that can be asked for.
        var drawn = false
        /// The words at the start of the page of it that is open, for when
        /// the words on the screen cannot be asked for.
        var opening: String?
        /// The words that were at the top of the window when it was last
        /// shown, and none when it was at its start.
        var place: String?
    }

    /// `command` is the `kobo` program.
    public init(
        command: URL, settings: Settings = Settings(), say: @escaping (Event) -> Void
    ) throws {
        self.settings = settings
        self.say = say
        feed = try Feed(command: command) { [weak self] said in
            self?.queue.async { self?.heard(said) }
        }
    }

    // MARK: Starting and stopping

    /// Begins watching. Called on the main thread, where the system hands
    /// out clicks and changes of program.
    public func start() {
        Self.clearLeftovers()
        let centre = NSWorkspace.shared.notificationCenter
        for name in [
            NSWorkspace.didActivateApplicationNotification,
            NSWorkspace.activeSpaceDidChangeNotification,
        ] {
            notices.append(
                centre.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                    self?.cutShort()
                    self?.queue.async { self?.cameForward() }
                })
        }
        if let clicks = NSEvent.addGlobalMonitorForEvents(
            matching: .leftMouseUp, handler: { [weak self] _ in self?.clicked() })
        {
            monitors.append(clicks)
        }
        if let scrolls = NSEvent.addGlobalMonitorForEvents(
            matching: .scrollWheel, handler: { [weak self] _ in self?.scrolled() })
        {
            monitors.append(scrolls)
        }
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now(), repeating: 0.4)
        timer.setEventHandler { [weak self] in self?.tick() }
        timer.resume()
        self.timer = timer
    }

    /// Remove the AppKit monitors on the thread that installed them. The
    /// window lets the engine drain on its own queue. The command waits for
    /// the same cleanup before exiting.
    public func stop(whenFinished: (@Sendable () -> Void)? = nil) {
        timer?.cancel()
        notices.forEach(NSWorkspace.shared.notificationCenter.removeObserver)
        notices = []
        monitors.forEach(NSEvent.removeMonitor)
        monitors = []
        turnLock.withLock { turn += 1 }
        if let whenFinished {
            queue.async {
                self.finishStopping()
                whenFinished()
            }
        } else {
            queue.sync { finishStopping() }
        }
    }

    private func finishStopping() {
        stopped = true
        watching = false
        waiting?.cancel()
        placing?.cancel()
        listen(to: 0)
        feed.stop()
        try? FileManager.default.removeItem(at: Self.scratch)
        Scribe.shared.end()
    }

    /// Keeps the page that is up until told otherwise.
    public func hold(_ held: Bool) {
        queue.async {
            self.held = held
            if !held { self.look(after: 0) }
        }
    }

    /// Changes which programs are never read.
    public func never(_ programs: Set<String>) {
        cutShort()
        queue.async {
            guard self.settings.never != programs else { return }
            self.settings.never = programs
            self.recent = []
            self.look(after: 0)
        }
    }

    // MARK: Noticing

    private func heard(_ said: [String: Any]) {
        guard !stopped else { return }
        switch said["say"] as? String {
        case "watching":
            watching = said["watching"] as? Bool ?? false
            say(.watching(watching))
            if !watching && !settings.always {
                waiting?.cancel()
                placing?.cancel()
                listen(to: 0)
                shown = nil
            }
            if watching {
                // The first look takes the system a while to get ready for.
                looking.async { Sight.warm() }
                shown = nil
                desktop = nil
                look(after: 0)
            }
        case "chosen":
            let section = said["section"] as? String ?? ""
            if let id = UInt32(section.replacingOccurrences(of: "window-", with: "")) {
                picked = id
                look(after: 0)
            }
        case "visit":
            visit(said["address"] as? String ?? "", from: said["key"] as? String ?? "")
        case "return":
            let windows = Scene.now(never: settings.never, only: settings.only).windows
            awaitPage(in: shown?.window, among: windows)
            let way = following.goBack(
                to: said["key"] as? String ?? "", among: windows.map(\.id), failed: unopened)
            switch way {
            case .tab(let window):
                awaited = nil
                picked = window
                look(after: 0.1)
            case .again: break
            case .gone:
                awaited = nil
                feed.tell("The page before is no longer open on your computer.")
            }
        case "shown":
            say(
                .showing(
                    title: said["title"] as? String ?? "", source: shown?.page.source ?? "",
                    program: shown?.page.pid ?? 0,
                    kind: said["whole"] as? Bool == true ? "whole" : "words",
                    milliseconds: said["ms"] as? Int ?? 0))
        case "trouble", "unreadable":
            say(.trouble(said["why"] as? String ?? ""))
        case "ended": say(.ended)
        default: break
        }
    }

    private let following = Following()
    /// A link that was pressed on the reader and has not been seen to open,
    /// and when it was pressed.
    private var awaited: (Awaited, Date)?
    /// When programs will have done changing places over it.
    private var settled = Date.distantPast

    /// Opens a link that was pressed on the reader.
    private func visit(_ address: String, from key: String) {
        guard let url = Following.isOpenable(address),
            let page = [shown?.page].compactMap({ $0 }).first(where: { $0.key == key })
                ?? recent.last(where: { $0.key == key })
        else {
            unopened()
            return
        }
        let windows = Scene.now(never: settings.never, only: settings.only).windows
        // The reader may be keeping a page that has since been left here. Its
        // tab is then not the one that is open.
        let isOpen = shown?.page.key == key
        let here = windows.first {
            $0.pid == page.pid && (!isOpen || $0.id == shown?.window)
        }
        let window = here.flatMap { here in
            isOpen
                ? Eyes.window(of: Eyes.program(page.pid), at: here.frame, titled: here.title) : nil
        }
        awaitPage(in: here?.id, among: windows)
        if held {
            held = false
            say(.letGo)
        }
        following.visit(url, from: page, in: window, numbered: here?.id, failed: unopened)
    }

    /// Goes on with `window` until a page asked for here opens in it or in
    /// another.
    private func awaitPage(in window: UInt32?, among windows: [Standing]) {
        picked = window
        pressed = nil
        settled = Date().addingTimeInterval(Following.settling + 0.3)
        let names = windows.map { ($0.id, $0.title) }
        awaited = (Awaited(names: Dictionary(names) { first, _ in first }, from: window), Date())
    }

    private func unopened() {
        feed.tell("Your computer could not open this link.")
    }

    private func clicked() {
        guard let place = CGEvent(source: nil)?.location else { return }
        cutShort()
        queue.async {
            guard !self.stopped, self.watching || self.settings.always, !Scene.isLocked else { return }
            let scene = Scene.now(never: self.settings.never, only: self.settings.only)
            // Something never shown, or the menu bar, chooses nothing.
            guard let window = scene.window(at: place) else { return }
            self.awaited = nil
            self.settled = .distantPast
            self.picked = nil
            self.pressed = place
            self.looks[window]?.misses = 0
            self.chosen = window
            // A click on a link shows nothing yet, and one on a window behind
            // brings it forward a moment later.
            self.look(after: 0.12)
        }
    }

    private func scrolled() {
        queue.async { self.settlePlace(after: 0.35) }
    }

    /// Another program came forward, by whatever way that was done. That is
    /// choosing it, as much as a click is.
    private func cameForward() {
        guard !stopped, watching || settings.always, !Scene.isLocked else { return }
        let scene = Scene.now(never: settings.never, only: settings.only)
        guard scene.order.first?.id != nil else { return }
        // Programs change places by themselves while a link is opened.
        guard awaited == nil, Date() > settled else {
            look(after: 0.05)
            return
        }
        picked = nil
        if chosen != scene.windows.first?.id {
            chosen = scene.windows.first?.id
            pressed = nil
        }
        look(after: 0.05)
    }

    private func tick() {
        ticks += 1
        guard !stopped, watching || settings.always, !held, !Scene.isLocked else { return }
        let now = Scene.now(never: settings.never, only: settings.only)
        if now != seen {
            look(after: 0)
            return
        }
        let quiet = CGEventSource.secondsSinceLastEventType(
            .combinedSessionState, eventType: CGEventType(rawValue: ~0)!)
        if let shown, shown.page.drawn {
            // Its page may have been turned, by a hand or by the program.
            if Date().timeIntervalSince(shown.read) > (quiet < 1.5 ? 0.5 : 4) { look(after: 0) }
        } else if let shown, quiet < 2 {
            // Keys scroll as well as a wheel does, and nothing says so.
            if ticks % 3 == 0 { settlePlace(after: 0) }
            // A page can change without its name changing: a note being
            // written, a message opened beside the list of them.
            // Reading a long one again takes the browser a second or two, so
            // that is done less often the longer it took.
            let since = Date().timeIntervalSince(shown.read)
            if since > max(2.5, took * 15), quiet > 0.7, !stirring.isUnread { look(after: 0) }
        }
        if let shown, !shown.page.drawn,
            stirring.isTime(
                now: Date().timeIntervalSinceReferenceDate,
                read: shown.read.timeIntervalSinceReferenceDate, least: took * 15)
        {
            look(after: 0)
        }
        if let desktop {
            // Sooner while a window that has only just opened may yet turn out
            // to have something in it.
            let asks = verdicts.values.contains {
                $0.isOpen(now: Date().timeIntervalSinceReferenceDate)
            }
            if Date().timeIntervalSince(desktop.taken) > (asks ? 0.8 : 4) { look(after: 0) }
        }
    }

    /// Listens to the program in front for the things it announces, which
    /// come sooner than the next tick would notice them.
    private func listen(to pid: pid_t) {
        guard pid != observed else { return }
        observed = pid
        if let observer {
            CFRunLoopRemoveSource(
                CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), .defaultMode)
        }
        observer = nil
        guard pid != 0 else { return }
        var made: AXObserver?
        let callback: AXObserverCallback = { _, element, name, context in
            guard let context else { return }
            let engine = Unmanaged<Engine>.fromOpaque(context).takeUnretainedValue()
            let loaded = name as String == "AXLoadComplete"
            let now = Date()
            // A browser says this of every piece of text that changes in a
            // page as well, one letter at a time while somebody types.
            if name as String == "AXTitleChanged",
                !["AXWindow", "AXWebArea"].contains(Eyes.text(element, "AXRole"))
            {
                engine.queue.async {
                    engine.stirring.heard(at: now.timeIntervalSinceReferenceDate)
                }
                return
            }
            engine.cutShort()
            engine.queue.async {
                engine.told = loaded ? nil : now
                engine.look(after: 0)
            }
        }
        guard AXObserverCreate(pid, callback, &made) == .success, let made else { return }
        let program = AXUIElementCreateApplication(pid)
        let context = Unmanaged.passUnretained(self).toOpaque()
        for name in [
            "AXTitleChanged", "AXLoadComplete", "AXFocusedWindowChanged", "AXMainWindowChanged",
        ] {
            AXObserverAddNotification(made, program, name as CFString, context)
        }
        CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(made), .defaultMode)
        observer = made
    }

    // MARK: Looking

    private func look(after seconds: Double) {
        guard !stopped, watching || settings.always, !held else { return }
        waiting?.cancel()
        turnLock.withLock { turn += 1 }
        let item = DispatchWorkItem { [weak self] in Room.run { self?.lookNow() } }
        waiting = item
        queue.asyncAfter(deadline: .now() + seconds, execute: item)
    }

    /// Ends the look in hand, on whatever thread it is heard that the screen
    /// has changed. The queue is busy with that look until it ends, so a
    /// request put there to stop it would wait for the whole of it.
    private func cutShort() {
        turnLock.withLock {
            // A name that changes several times a second would otherwise never
            // let a look at a long page come to its end.
            guard cuts < 3 else { return }
            cuts += 1
            turn += 1
        }
    }

    private func isOver(_ mine: Int) -> Bool { turnLock.withLock { turn != mine } }

    private func lookNow() {
        guard !stopped, watching || settings.always, !held else { return }
        let mine = turnLock.withLock { turn }
        guard !Scene.isLocked else { return }
        seen = Scene.now(never: settings.never, only: settings.only)
        scene = seen.without(kept(from: seen, turn: mine))
        if isOver(mine) { return }
        if let (link, pressed) = awaited {
            let opened = link.opened(in: scene.windows) { window in
                let program = NSRunningApplication(processIdentifier: window.pid)
                return Private.browsers.contains(program?.bundleIdentifier ?? "")
            }
            if let opened { picked = opened }
            if opened != nil || Date().timeIntervalSince(pressed) > 20 { awaited = nil }
        }
        var pages: [UInt32: Page] = [:]
        let target = Policy.target(scene.windows, chosen: chosen, picked: picked) { window in
            pages[window.id] = self.read(window, turn: mine)
            return pages[window.id]?.reading ?? .no
        }
        if isOver(mine) { return }
        turnLock.withLock { cuts = 0 }
        switch target {
        case .nothing: break
        case .desktop: showDesktop(turn: mine)
        case .window(let id):
            guard let window = scene.windows.first(where: { $0.id == id }),
                let page = pages[id] ?? read(window, turn: mine)
            else { return }
            show(page, from: window)
        }
    }

    private func show(_ page: Page, from window: Standing, whole: Bool = true) {
        listen(to: window.pid)
        desktop = nil
        if whole, page.address.hasPrefix("http"), page.file == nil, !page.drawn {
            var kept = page
            kept.place = page.place ?? recent.last { $0.key == page.key }?.place
            recent.removeAll { $0.key == page.key }
            recent.append(kept)
            if recent.count > Self.mostRecent { recent.removeFirst() }
        }
        if let last = shown?.page, last.key == page.key, last.folder == page.folder,
            page.written.says(whatIsIn: last.written)
        {
            shown?.read = Date()
            shown?.page.view = page.view
            shown?.page.opening = page.opening
            settlePlace(after: 0)
            return
        }
        // Asking where it is takes up to a tenth of a second in a long page.
        // One come back to is nearly always where it was left, and is asked
        // about once it is up.
        let place =
            page.place
            ?? Eyes.wordsAtTop(
                of: page.view, in: AXUIElementCreateApplication(page.pid),
                among: page.written.paragraphs) ?? page.opening ?? ""
        if let at = recent.lastIndex(where: { $0.key == page.key }) { recent[at].place = place }
        if shown?.page.key != page.key { stirring.forget() }
        shown = Shown(window: window.id, page: page, place: place, read: Date())
        feed.book(
            key: page.key, title: page.title, source: page.source, address: page.address,
            html: page.written.html, seen: page.written.seen, place: place, folder: page.folder)
    }

    private var placing: DispatchWorkItem?

    /// Says where in the page the owner is, once they have stopped moving.
    private func settlePlace(after seconds: Double) {
        guard shown != nil, !held else { return }
        placing?.cancel()
        let item = DispatchWorkItem { [weak self] in
            guard let self, !self.stopped, self.watching || self.settings.always, !self.held,
                let shown = self.shown else { return }
            let mine = self.turnLock.withLock { self.turn }
            guard
                let place = Eyes.wordsAtTop(
                    of: shown.page.view, in: AXUIElementCreateApplication(shown.page.pid),
                    among: shown.page.written.paragraphs, stop: { self.isOver(mine) })
                    ?? shown.page.opening,
                place != shown.place, !self.isOver(mine)
            else { return }
            self.shown?.place = place
            if let at = self.recent.lastIndex(where: { $0.key == shown.page.key }) {
                self.recent[at].place = place
            }
            // The top of a page has no words of its own to be found by, so
            // its first paragraph stands for it.
            let words = place.isEmpty ? shown.page.written.paragraphs.first ?? "" : place
            self.feed.place(key: shown.page.key, words: words)
        }
        placing = item
        queue.asyncAfter(deadline: .now() + seconds, execute: item)
    }

    // MARK: Private windows

    private var privacy: [UInt32: Bool] = [:]

    /// The browser windows on the screen that are private, or cannot yet be
    /// said not to be.
    ///
    /// A browser says so only in its tree, and one that has not been asked
    /// for a tree takes a moment to make it. The window in front is waited
    /// for. Any other is left out for now and asked about at the next look.
    private func kept(from scene: Scene, turn mine: Int) -> Set<UInt32> {
        let front = scene.windows.first { $0.share >= Policy.least }?.id
        var out: Set<UInt32> = []
        for window in scene.windows where window.share > 0 {
            let bundle = NSRunningApplication(processIdentifier: window.pid)?.bundleIdentifier
            guard Private.browsers.contains(bundle ?? "") else { continue }
            let began = Date()
            while privacy[window.id] == nil {
                let program = Eyes.program(window.pid)
                if let element = Eyes.window(of: program, at: window.frame, titled: window.title) {
                    let title = Eyes.text(element, "AXTitle")
                    if !title.isEmpty {
                        privacy[window.id] = Private.is(
                            title: title, identifier: Eyes.text(element, "AXIdentifier"))
                        break
                    }
                }
                guard window.id == front, !isOver(mine), Date().timeIntervalSince(began) < 3,
                    !hasMoved(window)
                else { break }
                usleep(90_000)
            }
            if privacy[window.id] != false { out.insert(window.id) }
        }
        return out
    }

    // MARK: Reading a window

    /// Whether a window is no longer where it was when the look began: just
    /// opened and still growing, or being dragged. It is known by its place,
    /// so it would not be found however long it was looked for, and the look
    /// is begun again.
    private func hasMoved(_ window: Standing) -> Bool {
        let now = Scene.now(never: settings.never, only: settings.only)
        guard now.windows.first(where: { $0.id == window.id })?.frame != window.frame else {
            return false
        }
        look(after: 0.05)
        return true
    }

    /// Programs whose text is worked in and not read.
    private static let working: Set<String> = [
        "com.apple.Terminal", "com.googlecode.iterm2", "dev.warp.Warp-Stable", "net.kovidgoyal.kitty",
        "com.mitchellh.ghostty", "org.alacritty", "com.apple.dt.Xcode", "com.apple.finder",
        "com.apple.ActivityMonitor", "com.apple.Console",
    ]

    /// Reads a window, or nothing when it has nothing to read or something
    /// newer is on the screen.
    func read(_ window: Standing, turn mine: Int, most: Int = Eyes.mostPieces) -> Page? {
        let bundle = NSRunningApplication(processIdentifier: window.pid)?.bundleIdentifier ?? ""
        if Self.working.contains(bundle) { return nil }
        let program = Eyes.program(window.pid)
        let began = Date()
        _ = woken(window.pid)
        // A browser asked for its tree for the first time takes a moment to
        // make one, and a page still arriving has nothing in it yet.
        while Date().timeIntervalSince(began) < 4, !isOver(mine) {
            if let element = Eyes.window(of: program, at: window.frame, titled: window.title) {
                let title = Eyes.text(element, "AXTitle")
                if Private.is(title: title, identifier: Eyes.text(element, "AXIdentifier")) {
                    privacy[window.id] = true
                    return nil
                }
                if most == Eyes.mostPieces {
                    waitForPage(in: element, turn: mine)
                    recall(element, window, title)
                }
                if let page = read(element, window, title, most: most, turn: mine) { return page }
            } else if hasMoved(window) {
                return nil
            }
            if most < Eyes.mostPieces { return nil }
            usleep(90_000)
        }
        return nil
    }

    private func read(
        _ element: AXUIElement, _ window: Standing, _ title: String, most: Int, turn mine: Int
    ) -> Page? {
        let file = Eyes.text(element, "AXDocument")
        if let path = URL(string: file), path.isFileURL, path.pathExtension.lowercased() == "pdf" {
            return document(path, named: title, at: nil, in: window, turn: mine)
        }
        let panes = Eyes.panes(in: element)
        let pane =
            pressed.flatMap { point in
                panes.first { $0.view.contains(point) && chosen == window.id }
            } ?? panes.first
        guard let pane else { return nil }
        switch pane.kind {
        case .web:
            let began = Date()
            guard
                let tree = Eyes.copy(
                    pane.element, most: most, view: pane.view, stop: { self.isOver(mine) },
                    partway: most < Eyes.mostPieces
                        ? nil : { self.showStart(of: $0, titled: title, in: pane, of: window) }),
                !tree.children.isEmpty
            else { return nil }
            took = Date().timeIntervalSince(began)
            let page = tree.cleared
            let written = PageWriter.write(cleared: page, view: pane.view)
            let address = tree.address
            let key = Self.key(address, or: "\(window.app) \(title)")
            let reading = judged(written, page, pane.view, key: key, address: address)
            // Between one page and the next there is a page with little or
            // nothing in it. Going by that would put the desktop up for a
            // moment on the way from one article to another.
            if reading != .yes, Eyes.value(pane.element, "AXLoaded") as? Bool == false {
                return nil
            }
            let host = URL(string: address)?.host?.replacingOccurrences(of: "www.", with: "")
            let viewer = Viewer(in: tree)
            if let link = URL(string: address),
                viewer != nil || link.pathExtension.lowercased() == "pdf",
                let file = downloaded(link),
                var page = document(file, named: title, at: viewer?.page, in: window, turn: mine)
            {
                // The same page as the viewer's words, which may be up already.
                page.key = key
                page.source = host ?? window.app
                page.view = pane.view
                return page
            }
            if reading != .yes, viewer == nil,
                let page = drawn(
                    window, pane, written, page, tree.title.isEmpty ? title : tree.title,
                    host ?? window.app, turn: mine)
            {
                return page
            }
            guard written.letters > 0 else { return nil }
            return Page(
                key: key, title: tree.title.isEmpty ? title : tree.title, source: host ?? window.app,
                address: address.hasPrefix("http") ? address : "", written: written,
                reading: reading, pid: window.pid, view: pane.view)
        case .text:
            let runs = Eyes.styled(pane.element)
            let (pictures, folder) =
                runs.contains { $0.text.contains(Embedded.mark) } ? embedded(in: file) : ([], nil)
            let written = Styled.page(runs, pictures: pictures)
            return Page(
                key: file.isEmpty ? "\(window.app) \(title)" : file,
                title: Self.name(title), source: window.app, address: "", written: written,
                reading: Judge.read(document: written.letters), pid: window.pid, view: pane.view,
                folder: folder)
        case .whole:
            // A browser with no page in it yet is only its buttons.
            let bundle = NSRunningApplication(processIdentifier: window.pid)?.bundleIdentifier
            if Private.browsers.contains(bundle ?? "") { return nil }
            guard let tree = Eyes.copy(pane.element, most: most, stop: { self.isOver(mine) })
            else { return nil }
            let page = tree.cleared
            let written = PageWriter.write(cleared: page, view: pane.view)
            // A program built like a browser shows its buttons before its page
            // when it has just been asked for its tree. Waited for once, and
            // not on every look at a program that has no words in it.
            if written.letters == 0, Date().timeIntervalSince(woken(window.pid)) < 4 {
                return nil
            }
            let key = "\(window.app) \(title)"
            let reading = judged(written, page, pane.view, key: key, address: "")
            if reading != .yes,
                let page = drawn(window, pane, written, page, title, window.app, turn: mine)
            {
                return page
            }
            return Page(
                key: key, title: title, source: window.app, address: "", written: written,
                reading: reading, pid: window.pid, view: pane.view)
        }
    }

    /// The page that is up being written in, by whoever is doing it.
    private var stirring = Stirring()

    /// How long the last whole reading of a page took, in seconds.
    private var took = 0.0

    /// When the window in front was last heard to have another name.
    private var told: Date?

    /// Waits while a browser that has just changed its name still has the
    /// page before in its tree, which it may for a moment after a tab is
    /// changed. A name can change with the page staying, so not for long.
    private func waitForPage(in element: AXUIElement, turn mine: Int) {
        guard let told, let shown else { return }
        self.told = nil
        while Date().timeIntervalSince(told) < 0.05, !isOver(mine),
            let pane = Eyes.panes(in: element).first, pane.kind == .web,
            let address = (Eyes.value(pane.element, "AXURL") as? URL)?.absoluteString,
            Self.key(address, or: "") == shown.page.key
        {
            usleep(4000)
        }
    }

    /// Pages shown lately, the last of them last.
    private var recent: [Page] = []
    private static let mostRecent = 12

    /// Puts a page back up that was up before, while it is being read again.
    ///
    /// Going back to a tab is the most common way to come to a page, and it
    /// nearly always says what it said. Reading it again takes a fifth of a
    /// second, and knowing it by its address and its name takes none. When it
    /// turns out to have changed, what it says now follows.
    private func recall(_ element: AXUIElement, _ window: Standing, _ title: String) {
        guard let pane = Eyes.panes(in: element).first, pane.kind == .web,
            let address = (Eyes.value(pane.element, "AXURL") as? URL)?.absoluteString,
            case let key = Self.key(address, or: ""), !key.isEmpty, shown?.page.key != key,
            var page = recent.last(where: { $0.key == key }),
            page.title == Eyes.text(pane.element, "AXTitle") || page.title == title
        else { return }
        page.pid = window.pid
        page.view = pane.view
        show(page, from: window)
    }

    /// Shows the start of a long page while the rest of it is being read, when
    /// that is enough to tell that it is one to read.
    private func showStart(
        of tree: Piece, titled title: String, in pane: Eyes.Pane, of window: Standing
    ) {
        let address = tree.address
        let key = Self.key(address, or: "\(window.app) \(title)")
        guard address.hasPrefix("http"), shown?.page.key != key, Viewer(in: tree) == nil else {
            return
        }
        let page = tree.cleared
        let written = PageWriter.write(cleared: page, view: pane.view)
        guard judged(written, page, pane.view, key: key, address: address) == .yes else { return }
        // What it is does not change with what is found under it.
        opened.insert(key)
        let host = URL(string: address)?.host?.replacingOccurrences(of: "www.", with: "")
        show(
            Page(
                key: key, title: tree.title.isEmpty ? title : tree.title,
                source: host ?? window.app, address: address, written: written, reading: .yes,
                pid: window.pid, view: pane.view),
            from: window, whole: false)
    }

    /// The pictures of the document that was read last, and when that was
    /// saved. It is asked for at every letter typed into it.
    private var album: (file: String, saved: Date?, names: [String], folder: URL)?

    private func embedded(in file: String) -> ([String], URL?) {
        guard let place = URL(string: file), place.isFileURL else { return ([], nil) }
        let saved =
            (try? FileManager.default.attributesOfItem(atPath: place.path))?[.modificationDate]
            as? Date
        if let album, album.file == file, album.saved == saved {
            return (album.names, album.folder)
        }
        // A folder of its own for each saving. The one before may still be
        // being made into a page.
        let part = "pictures-\(Int((saved ?? .now).timeIntervalSince1970))"
        guard let folder = Self.folder(for: place, part) else { return ([], nil) }
        let names = Embedded.pictures(in: place, into: folder)
        album = (file, saved, names, folder)
        return (names, folder)
    }

    /// The last look at each window whose words are only drawn, and what was
    /// made of it. Looking costs a good deal more than asking.
    private struct Looked {
        var gist: [UInt8]
        var page: Page?
        /// Looks in a row that found nothing to read.
        var misses = 0
    }

    private var looks: [UInt32: Looked] = [:]

    /// Where windows are looked at. A look can take a while, the first one
    /// most of all, and a tab may be changed meanwhile.
    private let looking = DispatchQueue(label: "mirror.looking", qos: .userInitiated)
    private var isLooking = false

    /// Reads a window by looking at it. What is found soon enough is the page
    /// at once, and what is not brings the engine back when it is found.
    private func drawn(
        _ window: Standing, _ pane: Eyes.Pane, _ written: Written, _ tree: Piece, _ title: String,
        _ source: String, turn mine: Int
    ) -> Page? {
        guard #available(macOS 14.0, *), Capture.allowed,
            Drawn.isLikely(written, shows: Glance(cleared: tree, view: pane.view)),
            pane.view.width > 300, pane.view.height > 300
        else { return nil }
        let last = looks[window.id]
        // A game is not looked at for as long as it is played. A click in it
        // is asked about again.
        if isLooking || (last?.misses ?? 0) >= 3 { return last?.page }
        isLooking = true
        let done = DispatchSemaphore(value: 0)
        let found = OSAllocatedUnfairLock<Looked?>(uncheckedState: nil)
        looking.async { [weak self] in
            let look = Self.look(at: window, pane.view, title, source, after: last)
            found.withLockUnchecked { $0 = look }
            done.signal()
            self?.queue.async {
                guard let self else { return }
                self.isLooking = false
                self.looks[window.id] = look
                // Found too late for the look that asked.
                if look.page?.key != last?.page?.key, self.shown?.page.key != look.page?.key {
                    self.look(after: 0)
                }
            }
        }
        guard done.wait(timeout: .now() + 1.5) == .success,
            let look = found.withLockUnchecked({ $0 })
        else { return last?.page }
        looks[window.id] = look
        return look.page
    }

    @available(macOS 14.0, *)
    private static func look(
        at window: Standing, _ view: CGRect, _ title: String, _ source: String, after last: Looked?
    ) -> Looked {
        let missed = Looked(gist: [], page: last?.page, misses: (last?.misses ?? 0) + 1)
        guard let whole = Waiting.on({ try await Capture.window(window.id) }) else { return missed }
        let scale = CGFloat(whole.width) / max(1, window.frame.width)
        let area = CGRect(
            x: (view.minX - window.frame.minX) * scale, y: (view.minY - window.frame.minY) * scale,
            width: view.width * scale, height: view.height * scale)
        guard let image = whole.cropping(to: area) else { return missed }
        let gist = Capture.gist(image)
        if let last, Capture.difference(last.gist, gist) < 0.004 { return last }
        guard let lines = Sight.lines(image, size: view.size) else { return missed }
        let page = Drawn(lines, size: view.size).map { found in
            Page(
                key: "\(window.app) \(title) \(found.name)", title: Self.name(title),
                source: source, address: "", written: found.written, reading: found.reading,
                pid: window.pid, view: view, drawn: true)
        }
        return Looked(gist: gist, page: page, misses: page == nil ? missed.misses : 0)
    }

    /// Pages that could be taken either way, whose words were clicked. They
    /// stay open for reading: a click on a picture in one is no wish to be
    /// done with it.
    private var opened: Set<String> = []

    private func judged(
        _ written: Written, _ tree: Piece, _ view: CGRect, key: String, address: String
    ) -> Reading {
        let reading = Judge.read(
            written, shows: Glance(cleared: tree, view: view), isFront: Judge.isFront(address))
        guard reading == .unsure else { return reading }
        if let pressed, view.contains(pressed), Glance.isText(at: pressed, in: tree) {
            opened.insert(key)
        }
        return opened.contains(key) ? .yes : .unsure
    }

    // MARK: PDFs

    /// A PDF being read, a part at a time.
    private struct Paper {
        var made: PdfReader.Made
        var pages: Range<Int>
        var changed: Date?
        /// What reads the rest of it, once it has read it once.
        var reader: PdfReader?
        /// Whether the page model is at work on it.
        var writing = false
    }

    private var papers: [String: Paper] = [:]

    /// Pages read of a long document at once: an hour's reading, and about
    /// what the reader takes in one book.
    private static let mostPages = 60

    /// Reads a PDF from its file. What is on the screen is a drawing of it at
    /// whatever size the window is, and the file has the words.
    ///
    /// The page in view and the one after it are ready in a fifth of a
    /// second and go first. The rest takes a few seconds and follows them.
    private func document(
        _ file: URL, named title: String, at page: Int?, in window: Standing, turn mine: Int
    ) -> Page? {
        let changed = try? file.resourceValues(forKeys: [.contentModificationDateKey])
            .contentModificationDate
        let at = page ?? Self.pageInView(title)
        let known = papers[file.path].flatMap { $0.changed == changed ? $0 : nil }
        if known == nil || at.map({ known?.pages.contains($0) == false }) == true {
            guard let reader = PdfReader(file) else { return nil }
            let from = min(at ?? 0, reader.pageCount - 1)
            let first = from..<min(from + 2, reader.pageCount)
            guard let folder = Self.folder(for: file, "\(from)"),
                let made = reader.read(first, into: folder, stop: { self.isOver(mine) })
            else { return nil }
            papers[file.path] = Paper(made: made, pages: first, changed: changed)
            let start = max(0, min(from - 5, reader.pageCount - Self.mostPages))
            let rest = start..<min(start + Self.mostPages, reader.pageCount)
            finish(file, with: reader, pages: rest, from: from, changed: changed)
        }
        if let at { facing.withLock { $0[file.path] = at } }
        // Come back to after something else was read for a while.
        if let paper = papers[file.path], let reader = paper.reader, !paper.writing,
            shown?.page.file != file
        {
            finish(file, with: reader, pages: paper.pages, from: at ?? 0, changed: changed)
        }
        guard let made = papers[file.path]?.made else { return nil }
        return Page(
            key: file.absoluteString, title: made.title, source: window.app, address: "",
            written: made.written, reading: .yes, pid: window.pid, view: window.frame,
            folder: made.folder, file: file, opening: at.flatMap { made.openings[$0] })
    }

    /// Which page of each document its window is at, for the page model to
    /// begin with.
    private let facing = OSAllocatedUnfairLock<[String: Int]>(initialState: [:])

    /// Reads the rest of a document while its first pages are up, looks at any
    /// that are pictures of pages, and then has the page model write out the
    /// ones that are hard.
    private func finish(
        _ file: URL, with reader: PdfReader, pages: Range<Int>, from: Int, changed: Date?
    ) {
        papers[file.path]?.writing = true
        reading.async { [weak self] in
            guard let folder = Self.folder(for: file, "whole") else { return }
            func show(_ made: PdfReader.Made?) -> Bool {
                guard let made, let self else { return false }
                self.queue.async {
                    self.papers[file.path] = Paper(
                        made: made, pages: pages, changed: changed, reader: reader, writing: true)
                    self.look(after: 0)
                }
                return true
            }
            func read(looking: Bool) -> PdfReader.Made? {
                reader.read(pages, into: folder, looking: looking, stop: { self == nil })
            }
            let made = read(looking: false)
            guard show(made) else { return }
            if made?.blind.isEmpty == false, !show(read(looking: true)) { return }
            self?.writeOut(file, reader, pages: pages, from: from) { show(read(looking: true)) }
            self?.queue.async { self?.papers[file.path]?.writing = false }
        }
    }

    /// Has the page model write out the hard pages of a document, beginning
    /// with the one that is open.
    ///
    /// The open page is shown as soon as it is done. The others go in a few at
    /// a time, since the reader opens the whole document again for each.
    private func writeOut(
        _ file: URL, _ reader: PdfReader, pages: Range<Int>, from: Int, show: () -> Bool
    ) {
        guard Scribe.parts() != nil else { return }
        var left = Set(pages.filter(reader.isHard))
        var shown = Date.distantPast
        var waiting = false
        // Another document was opened, or this one was closed.
        let isOver = { [weak self] in self?.isFacing(file) != true }
        while !left.isEmpty, !isOver() {
            let at = facing.withLock { $0[file.path] } ?? from
            // The page that is open, the ones after it, and then back.
            guard let next = left.min(by: { Self.away($0, at) < Self.away($1, at) }) else { break }
            // Asked to save the battery, no further than somebody can read
            // in a minute or two.
            if ProcessInfo.processInfo.isLowPowerModeEnabled, Self.away(next, at) > 1 {
                Thread.sleep(forTimeInterval: 1)
                continue
            }
            left.remove(next)
            guard reader.improve(next, with: .shared, stop: isOver) else { continue }
            waiting = true
            if next == at || Date().timeIntervalSince(shown) > 40 {
                guard show() else { return }
                shown = Date()
                waiting = false
            }
        }
        if waiting, !isOver() { _ = show() }
    }

    /// How soon a page is likely to be come to from another.
    static func away(_ page: Int, _ at: Int) -> Int {
        page >= at ? page - at : (at - page) * 3
    }

    private func isFacing(_ file: URL) -> Bool {
        queue.sync { shown?.page.file == file }
    }

    /// An empty folder for one reading of a file to draw its pictures in.
    private static func folder(for file: URL, _ part: String) -> URL? {
        let folder = scratch.appendingPathComponent("\(abs(file.path.hashValue))-\(part)")
        try? FileManager.default.removeItem(at: folder)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder
    }

    /// Everything made for the reader on the way to it. Taken away on
    /// stopping: pages of what somebody was reading are not left about.
    private static let scratch = FileManager.default.temporaryDirectory
        .appendingPathComponent("cobalt-mirror-\(getpid())")

    /// Takes away what one that was stopped short left behind.
    static func clearLeftovers(in folder: URL = FileManager.default.temporaryDirectory) {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []
        for name in names {
            guard name.hasPrefix("cobalt-mirror-"),
                let pid = pid_t(name.dropFirst("cobalt-mirror-".count)),
                kill(pid, 0) != 0, errno == ESRCH
            else { continue }
            try? FileManager.default.removeItem(at: folder.appendingPathComponent(name))
        }
    }

    /// The page a window says it is showing, counted from nothing. Preview
    /// and the like put it after the name of the file.
    static func pageInView(_ title: String) -> Int? {
        guard let found = title.firstMatch(of: #/(\d+)\D{1,8}(\d+)\)?\s*$/#),
            let page = Int(found.1), let last = Int(found.2), page >= 1, page <= last
        else { return nil }
        return page - 1
    }

    private let reading = DispatchQueue(label: "mirror.reading", qos: .userInitiated)
    /// A PDF being fetched, or what came of it.
    private enum Download {
        case coming
        case here(URL)
        case refused
    }

    private var downloads: [URL: Download] = [:]

    /// The PDF a browser is showing, fetched again. The browser has it and has
    /// no way to hand it over; one that needs the owner's own sign-in is shown
    /// from the window instead.
    ///
    /// Most are here before anybody would notice. The rest are not waited
    /// for, since a tab may be changed meanwhile: the words the viewer has go
    /// up, and the document takes their place when it comes.
    private func downloaded(_ link: URL) -> URL? {
        if link.isFileURL { return link }
        switch downloads[link] {
        case .here(let file): return file
        case .coming, .refused: return nil
        case nil: break
        }
        downloads[link] = .coming
        let done = DispatchSemaphore(value: 0)
        let task = URLSession.shared.downloadTask(with: link) { [weak self] from, answer, _ in
            let file = Self.kept(from, answer, of: link)
            self?.queue.async {
                self?.downloads[link] = file.map(Download.here) ?? .refused
                if file != nil { self?.look(after: 0) }
            }
            done.signal()
        }
        task.resume()
        guard done.wait(timeout: .now() + 0.6) == .success else { return nil }
        let file = Self.place(of: link)
        return FileManager.default.fileExists(atPath: file.path) ? file : nil
    }

    private static func place(of link: URL) -> URL {
        scratch.appendingPathComponent("\(abs(link.hashValue)).pdf")
    }

    /// Moves a download to where it is kept, if it is a PDF.
    private static func kept(_ from: URL?, _ answer: URLResponse?, of link: URL) -> URL? {
        guard let from, (answer as? HTTPURLResponse)?.statusCode == 200,
            let head = try? FileHandle(forReadingFrom: from).read(upToCount: 5),
            head == Data("%PDF-".utf8)
        else { return nil }
        let to = place(of: link)
        try? FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
        try? FileManager.default.removeItem(at: to)
        try? FileManager.default.moveItem(at: from, to: to)
        return to
    }

    /// When each program was first asked for its tree.
    private var wakings: [pid_t: Date] = [:]

    private func woken(_ pid: pid_t) -> Date {
        if let woken = wakings[pid] { return woken }
        let now = Date()
        wakings[pid] = now
        return now
    }

    /// Names a page by its address. What follows the mark in an address is a
    /// place in the page, except where a site keeps its own pages behind it.
    static func key(_ address: String, or other: String) -> String {
        guard !address.isEmpty else { return other }
        let parts = address.split(separator: "#", maxSplits: 1)
        guard parts.count == 2, !parts[1].contains("/") else { return address }
        return String(parts[0])
    }

    /// A file's name as a title.
    static func name(_ title: String) -> String {
        let known = [".docx", ".doc", ".rtf", ".rtfd", ".txt", ".md", ".pages", ".odt", ".pdf"]
        guard let ending = known.first(where: { title.lowercased().hasSuffix($0) }) else {
            return title
        }
        return String(title.dropLast(ending.count))
    }

    // MARK: The desktop

    /// A picture 1,072 across is the width of the common reader's panel.
    private static let desktopWidth = 1072

    private func showDesktop(turn mine: Int) {
        guard #available(macOS 14.0, *), Capture.allowed else {
            say(.trouble("Cobalt needs Screen Recording to show the desktop."))
            return
        }
        let area = Framing.area(of: scene.windows.map(\.frame), on: scene.screen)
        let small = Waiting.on {
            try await Capture.desktop(
                self.scene.screen, showing: Set(self.scene.windows.map(\.id)), in: area,
                width: Self.desktopWidth)
        }
        guard let small else { return }
        let sections = readable(in: area, turn: mine)
        if isOver(mine) { return }
        let gist = Capture.gist(small)
        let ids = sections.map { $0.id + $0.title }
        if let desktop, desktop.sections == ids,
            Capture.difference(desktop.gist, gist) < 0.02
        {
            self.desktop?.taken = Date()
            return
        }
        try? FileManager.default.createDirectory(
            at: Self.scratch, withIntermediateDirectories: true)
        let file = Self.scratch.appendingPathComponent("desktop.png")
        let scale = CGFloat(small.width) / area.width
        let frames = scene.windows.map {
            $0.frame.offsetBy(dx: -area.minX, dy: -area.minY)
                .applying(CGAffineTransform(scaleX: scale, y: scale))
        }
        let light = Capture.lightened(small, windows: frames) ?? small
        guard Capture.write(light, to: file) else { return }
        shown = nil
        desktop = Desktop(gist: gist, sections: ids, taken: Date())
        feed.picture(kind: "desktop", key: "desktop", title: "Desktop", file: file, sections: sections)
    }

    /// The windows on the desktop there is something to read in, and where
    /// each is in a picture of `picture`.
    private func readable(in picture: CGRect, turn mine: Int) -> [Feed.Section] {
        let windows = scene.windows.filter { $0.share >= Policy.least }.prefix(8)
        let names = Set(windows.map { "\($0.id) \($0.title)" })
        verdicts = verdicts.filter { names.contains($0.key) }
        return windows.compactMap { window in
            let name = "\(window.id) \(window.title)"
            let now = Date().timeIntervalSinceReferenceDate
            var verdict = verdicts[name] ?? Verdict()
            if verdict.isOpen(now: now) {
                let page = read(window, turn: mine, most: 2500)
                if isOver(mine) { return nil }
                verdict.settle(page?.reading ?? .no, now: now)
                verdict.title = page?.title ?? ""
                verdicts[name] = verdict
            }
            guard verdict.reading != .no else { return nil }
            let shows = window.frame.intersection(picture)
            let area = CGRect(
                x: (shows.minX - picture.minX) / picture.width * 10_000,
                y: (shows.minY - picture.minY) / picture.height * 10_000,
                width: shows.width / picture.width * 10_000,
                height: shows.height / picture.height * 10_000)
            let title = verdict.title.isEmpty ? window.title : verdict.title
            return Feed.Section(
                id: "window-\(window.id)",
                title: title.isEmpty ? window.app : Self.name(title),
                source: window.app, area: area)
        }
    }
}

/// Windows opened to leave no trace.
enum Private {
    /// Whatever this Mac can open a web address with, which is every browser
    /// on it including the ones nobody here has heard of.
    static let browsers: Set<String> = {
        guard let page = URL(string: "https://example.com") else { return [] }
        return Set(
            NSWorkspace.shared.urlsForApplications(toOpen: page).compactMap {
                Bundle(url: $0)?.bundleIdentifier
            })
    }()

    /// Browsers say it in the window's name, after the page's, or in the name
    /// the window is filed under.
    static func `is`(title: String, identifier: String) -> Bool {
        // Its own words, in brackets or between dashes, and not a page that
        // has them in its title.
        let own = ["incognito", "inprivate", "private", "private browsing", "private window"]
        let parts = title.lowercased().split(whereSeparator: { "-\u{2013}\u{2014}()".contains($0) })
            .map { $0.trimmingCharacters(in: .whitespaces) }
        return parts.dropFirst().suffix(3).contains { own.contains($0) }
            || identifier.lowercased().contains("private")
            || identifier.contains("IsSecure=true")
    }
}

/// Waits, off the main thread, for something that only comes asynchronously.
///
/// Not for ever: the system's own screen capture has been seen not to answer.
enum Waiting {
    static func on<T>(most seconds: Double = 5, _ work: @escaping () async throws -> T) -> T? {
        let done = DispatchSemaphore(value: 0)
        let result = OSAllocatedUnfairLock<T?>(uncheckedState: nil)
        let task = Task.detached {
            let made = try? await work()
            result.withLockUnchecked { $0 = made }
            done.signal()
        }
        if done.wait(timeout: .now() + seconds) == .timedOut { task.cancel() }
        return result.withLockUnchecked { $0 }
    }
}
