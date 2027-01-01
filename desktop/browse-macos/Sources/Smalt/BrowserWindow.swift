import AppKit
import AVKit
import UniformTypeIdentifiers

/// One tab: a page, with the bar above it. The system puts the tabs of a
/// window together.
final class BrowserWindow: NSWindowController, NSWindowDelegate, NSToolbarDelegate, NSMenuItemValidation, NSSearchFieldDelegate {
    private(set) static var open: [BrowserWindow] = []
    /// What was closed last, the latest at the end.
    private static var closed: [String] = []
    static var canReopen: Bool { !closed.isEmpty }
    static func forgetClosed() { closed = [] }

    let engine: Engine
    private var cityEstimate: CityEstimate?
    private var tab: UInt32 = 0
    let page = PageView(frame: .zero)
    private let field = AddressField(frame: .zero)
    private let status = NSTextField(labelWithString: "")
    private let steps = NSSegmentedControl()
    private let reload = NSButton(), star = NSButton(), saved = NSButton(), report = NSButton()
    private let bars = NSStackView()
    private let logins = LoginBar()
    /// Of the page itself, while its article is read instead.
    private var loginSite: LoginSite?
    /// Not all of the page has come, and no more will.
    private var isCut = false
    static func dismissPasswords() { open.forEach { $0.logins.dismiss() } }
    private let findBar = NSStackView(), findField = NSSearchField(), findCount = NSTextField(labelWithString: "")
    private let overBar = NSStackView(), overName = NSTextField(labelWithString: "")
    private let paperBar = NSStackView(), paperName = NSTextField(labelWithString: "")
    /// The page shows a PDF, and nobody can read that one if this is false.
    private var isPaper = false, isReadable = false
    private var trail = Trail()
    private var icon: NSImage?
    private var isLoading = false
    /// What is shown is only the article of the page.
    private var isArticle = false
    /// How far down the page itself is meanwhile.
    private var pageTop = 0.0
    /// Which process of the engine knows of this tab.
    private var told = 0
    /// Counts the pages, so that an answer goes only to the one that asked.
    private var arrivals = 0
    /// Somebody wanted the page that is on its way.
    private var isWanted = false, wentAt = 0.0
    private var watches: [NSObjectProtocol] = []
    /// A tab of an earlier window, or one that nobody has looked at for long.
    /// It is loaded when somebody looks at it.
    private(set) var isAsleep = false
    /// Who waits for the next picture of the page, or its next answer.
    /// What was asked of the page and has no answer yet. With another page
    /// there none comes any more, and an answer that is late is not taken for
    /// one to something else.
    private var asked: [Int: (Msg?) -> Void] = [:], questions = 0
    private var isPrinting = false
    /// What is asked of a file that the engine has found the cookies for.
    private var pieces: [String: (Data, String) -> Void] = [:]

    @discardableResult
    static func show(_ url: String?, beside: NSWindow? = nil, behind: Bool = false, private hidden: Bool = false, ticket: String? = nil) -> BrowserWindow {
        let b = BrowserWindow(isPrivate: hidden)
        open.append(b)
        if let beside, let w = b.window {
            (beside.tabGroup?.windows.last ?? beside).addTabbedWindow(w, ordered: .above)
            if behind { beside.tabGroup?.selectedWindow = beside }
        }
        if !behind {
            b.showWindow(nil)
            b.window?.makeKeyAndOrderFront(nil)
        }
        if behind {
            b.page.isInFront = false
            b.page.send("Q", ["1"])
        }
        if let url {
            b.go(url, ticket)
            b.window?.makeFirstResponder(b.page)
        } else { b.window?.makeFirstResponder(b.field) }
        return b
    }
    /// Opens what was open when Smalt was last left. False if that was nothing.
    static func restore() -> Bool {
        var any = false
        for w in Library.windows.all where !w.urls.isEmpty {
            var first: NSWindow?, front: NSWindow?
            for (n, url) in w.urls.enumerated() {
                let b = BrowserWindow(isPrivate: false)
                open.append(b)
                let title = Library.history.all.first { $0.url == url }?.title ?? ""
                b.trail = Trail(url, title: title)
                b.isAsleep = true
                b.named(title)
                b.showAddress()
                if let first { (first.tabGroup?.windows.last ?? first).addTabbedWindow(b.window!, ordered: .above) } else { first = b.window }
                if n == w.front { front = b.window }
            }
            (front ?? first)?.makeKeyAndOrderFront(nil)
            any = true
        }
        return any
    }
    static func reopen() {
        guard let url = closed.popLast() else { return NSSound.beep() }
        show(url, beside: NSApp.mainWindow)
    }
    /// Notes which tabs there are, for the next start.
    static func note() {
        guard SettingsWindow.restoresTabs else {
            if !Library.windows.all.isEmpty { Library.windows.all = [] }
            return
        }
        var seen: Set<ObjectIdentifier> = [], all: [Tabs] = []
        for b in open where !b.engine.isPrivate {
            guard let w = b.window, !seen.contains(ObjectIdentifier(w)) else { continue }
            let group = w.tabGroup?.windows ?? [w]
            group.forEach { seen.insert(ObjectIdentifier($0)) }
            let tabs = group.compactMap { ($0.windowController as? BrowserWindow) }.filter { $0.trail.here != nil }
            let front = tabs.firstIndex { $0.window === (w.tabGroup?.selectedWindow ?? w) } ?? 0
            if !tabs.isEmpty { all.append(Tabs(urls: tabs.compactMap { $0.trail.here?.url }, front: front)) }
        }
        if all != Library.windows.all { Library.windows.all = all }
    }
    static var front: BrowserWindow? { NSApp.mainWindow?.windowController as? BrowserWindow }

    init(isPrivate: Bool) {
        engine = isPrivate ? .ofPrivateWindows() : .shared
        let w = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1280, height: 860),
            styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        super.init(window: w)
        tab = engine.newTab { [weak self] in
            switch $0 {
            case .says(let m): self?.hear(m)
            case .tile(let t): self?.page.take(t)
            }
        }
        page.send = { [tab, engine, weak logins] kind, fields in
            var m = Msg(kind, tab, fields)
            // What is typed is looked at only where it may be offered to be kept.
            if (kind == "u" || kind == "k"), logins?.site != nil, LoginBar.enabled { m.fields.append(Data("1".utf8)) }
            engine.send(m)
        }
        page.hand = { [tab, engine] kind, fields in
            var m = Msg(kind, tab)
            m.fields = fields
            engine.send(m)
        }
        tellsEngine()
        page.canStep = { [weak self] by in by < 0 ? self?.trail.canGoBack == true : self?.trail.canGoForward == true }
        page.step = { [weak self] in self?.step($0) }
        page.filmsChanged = { [weak self] in
            guard let self else { return }
            self.showTab()
            if self.page.films.isLoud, !self.engine.isPrivate { Library.heard(on: self.trail.here?.url ?? "") }
        }
        page.leaves = { [weak self] in self?.fill(false) }
        page.dropped = { [weak self] all in
            guard let self, let url = all.first else { return }
            if url.scheme?.hasPrefix("http") == true { self.go(url.absoluteString) }
        }
        w.title = "New Tab"
        w.tabbingMode = .preferred
        w.tabbingIdentifier = isPrivate ? "smalt.private" : "smalt"
        w.delegate = self
        w.isReleasedWhenClosed = false
        w.contentMinSize = NSSize(width: 460, height: 300)
        // What a private window has open is seen by its dark frame.
        if isPrivate { w.appearance = NSAppearance(named: .darkAqua) }
        build(w)
        let bar = NSToolbar(identifier: "smalt")
        bar.delegate = self
        bar.displayMode = .iconOnly
        w.toolbar = bar
        w.toolbarStyle = .unifiedCompact
        w.titleVisibility = .hidden
        if !w.setFrameUsingName("smalt") { w.center() }
        w.setFrameAutosaveName("smalt")
        if let f = NSApp.mainWindow, f.windowController is BrowserWindow { w.setFrame(f.frame.offsetBy(dx: 22, dy: -22), display: false) }
        update()
    }
    required init?(coder: NSCoder) { fatalError() }

    private func build(_ w: NSWindow) {
        let content = NSView()
        w.contentView = content
        for v in [bars, page, status] as [NSView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            content.addSubview(v)
        }
        (bars.orientation, bars.spacing, bars.alignment) = (.vertical, 0, .leading)
        (status.font, status.lineBreakMode) = (.systemFont(ofSize: 11), .byTruncatingMiddle)
        (status.drawsBackground, status.backgroundColor, status.isHidden) = (true, .windowBackgroundColor, true)
        // A page may lie over all but this, so nothing in it can pass for it.
        status.wantsLayer = true
        status.layer?.zPosition = 10
        NSLayoutConstraint.activate([
            bars.topAnchor.constraint(equalTo: content.topAnchor),
            bars.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            bars.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            status.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            status.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            status.widthAnchor.constraint(lessThanOrEqualTo: content.widthAnchor, multiplier: 0.6),
        ])
        // Made again after the page has had the whole screen.
        putPage = { [unowned self, unowned content] in
            page.translatesAutoresizingMaskIntoConstraints = false
            if page.superview !== content { content.addSubview(page, positioned: .below, relativeTo: status) }
            NSLayoutConstraint.activate([
                page.topAnchor.constraint(equalTo: bars.bottomAnchor),
                page.bottomAnchor.constraint(equalTo: content.bottomAnchor),
                page.leadingAnchor.constraint(equalTo: content.leadingAnchor),
                page.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            ])
        }
        putPage()
        func button(_ symbol: String, _ what: String, _ action: Selector) -> NSButton {
            let b = NSButton(image: NSImage(systemSymbolName: symbol, accessibilityDescription: what) ?? NSImage(), target: self, action: action)
            (b.bezelStyle, b.toolTip) = (.accessoryBarAction, what)
            return b
        }
        if !engine.isPrivate {
            logins.window = w
            lay(logins.bar, logins.controls())
            logins.notice = { [weak self] message in self?.say(message) }
            logins.send = { [weak self] site, fields, account, password in
                guard let self, logins.site == site, wide == nil else { return }
                engine.send(site.fill(tab: tab, fields: fields, account: account, password: password))
            }
        }
        findField.placeholderString = "Find in page"
        findField.delegate = self
        findField.sendsSearchStringImmediately = true
        findField.widthAnchor.constraint(equalToConstant: 260).isActive = true
        (findCount.font, findCount.textColor) = (.systemFont(ofSize: 12), .secondaryLabelColor)
        let done = NSButton(title: "Done", target: self, action: #selector(endFind))
        done.bezelStyle = .accessoryBarAction
        lay(findBar, [NSView(), findCount, findField, button("chevron.left", "Find Previous", #selector(findPrevious)), button("chevron.right", "Find Next", #selector(findNext)), done])
        overName.lineBreakMode = .byTruncatingMiddle
        // Addresses may be thousands of letters long, and one that would not be
        // cut off makes the window as wide as itself.
        paperName.lineBreakMode = .byTruncatingMiddle
        for text in [status, overName, findCount, paperName] { text.setContentCompressionResistancePriority(.init(1), for: .horizontal) }
        let close = NSButton(title: "Close", target: self, action: #selector(closeOver))
        close.bezelStyle = .accessoryBarAction
        lay(overBar, [NSImageView(image: NSImage(systemSymbolName: "macwindow.on.rectangle", accessibilityDescription: "Window of this page")!), overName, NSView(), close])
        func plain(_ title: String, _ action: Selector) -> NSButton {
            let b = NSButton(title: title, target: self, action: action)
            b.bezelStyle = .accessoryBarAction
            return b
        }
        lay(paperBar, [NSImageView(image: NSImage(systemSymbolName: "doc.richtext", accessibilityDescription: "PDF")!), paperName, NSView(), plain("Save to Downloads", #selector(savePaper)), plain("Open in Preview", #selector(previewPaper))])
        field.go = { [weak self] url, isApart in
            guard let self else { return }
            if isApart { BrowserWindow.show(url, beside: self.window, private: self.engine.isPrivate) } else {
                self.go(url)
                self.window?.makeFirstResponder(self.page)
            }
        }
        field.leave = { [weak self] in
            guard let self else { return }
            self.window?.makeFirstResponder(self.page)
            self.showAddress()
        }
        for name in [Library.changed, Downloads.changed] {
            watches.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in self?.update() })
        }
    }
    private func lay(_ bar: NSStackView, _ all: [NSView]) {
        all.forEach(bar.addArrangedSubview)
        for v in all where type(of: v) == NSView.self { v.setContentHuggingPriority(.init(1), for: .horizontal) }
        bar.edgeInsets = NSEdgeInsets(top: 4, left: 10, bottom: 4, right: 10)
        bar.isHidden = true
        bars.addArrangedSubview(bar)
        bar.widthAnchor.constraint(equalTo: bars.widthAnchor).isActive = true
    }

    // ---- Going places ----

    func go(_ url: String, _ ticket: String? = nil) {
        isAsleep = false
        wentAt = CACurrentMediaTime()
        tellsEngine()
        engine.send(Msg("o", tab, ticket.map { [url, $0] } ?? [url]))
    }
    /// What the engine has to know of this tab before it opens anything. It is
    /// told again when it had to be started again.
    private func tellsEngine() {
        engine.wakes()
        guard told != engine.starts else { return }
        told = engine.starts
        page.send("h", ["1"])
        page.tellSize()
        page.send("Q", [page.isInFront ? "0" : "1"])
    }
    private func take(_ way: Trail.Way?) {
        switch way {
        case .within(let by): page.send("V", ["\(by)"])
        case .load(let url): go(url)
        case nil: break
        }
    }
    func step(_ by: Int) {
        let way = trail.step(by)
        // Its own steps are made by the page itself, and not by its article.
        if case .within = way, isArticle { engine.send(Msg("|", tab)) }
        // Films end when another page has come, and go on if this one stays.
        take(way)
    }
    @objc func goBack(_: Any?) { step(-1) }
    @objc func goForward(_: Any?) { step(1) }
    @objc func reloadPage(_: Any?) { if let url = trail.reload() { go(url) } }
    @objc func stopLoading(_: Any?) { engine.send(Msg("X", tab)) }
    @objc private func reloaded() { isLoading ? stopLoading(nil) : reloadPage(nil) }
    @objc private func stepped() { step(steps.selectedSegment == 0 ? -1 : 1) }
    @objc func openLocation(_: Any?) {
        if window?.makeFirstResponder(field) == true { field.currentEditor()?.selectAll(nil) }
    }
    @objc override func newWindowForTab(_: Any?) { BrowserWindow.show(nil, beside: window, private: engine.isPrivate) }
    @objc func duplicateTab(_: Any?) { if let url = trail.here?.url { BrowserWindow.show(url, beside: window, private: engine.isPrivate) } }
    @objc func zoomIn(_: Any?) { zoom(min(page.zoom * 1.1, 4)) }
    @objc func zoomOut(_: Any?) { zoom(max(page.zoom / 1.1, 0.4)) }
    @objc func zoomReset(_: Any?) { zoom(1) }
    private func zoom(_ to: Double) {
        page.zoom = abs(to - 1) < 0.03 ? 1 : to
        let host = Library.host(trail.here?.url ?? "")
        if !engine.isPrivate, !host.isEmpty { Library.zooms.all[host] = page.zoom == 1 ? nil : page.zoom }
    }
    /// Only the article of the page, as Browse on the Kobo finds it, or the whole page again.
    @objc func readerMode(_: Any?) {
        if isArticle { return engine.send(Msg("|", tab)) }
        if let url = trail.here?.url { page.send("~", [url]) }
    }
    @objc func bookmarkPage(_: Any?) {
        guard let here = trail.here else { return NSSound.beep() }
        Library.mark(here.url, here.title)
    }
    @objc func viewSource(_: Any?) { if let url = trail.here?.url { BrowserWindow.show("view-source:" + url, beside: window, private: engine.isPrivate) } }
    @objc func copyAddress(_: Any?) { copy(trail.here?.url ?? "") }
    @objc func muteTab(_: Any?) {
        page.films.isMuted.toggle()
        showTab()
    }
    private func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    // ---- What the page says ----

    /// Whether somebody has just done something here. A page may only open
    /// windows, fill the clipboard or print in answer to that.
    private var isMeant: Bool { CACurrentMediaTime() - page.touchedAt < 6 }

    private func hear(_ m: Msg) {
        switch m.kind {
        case "f": return Plan(m).map(page.take) ?? ()
        case "g": return page.take(gone: Plan.places(m.text(0)))
        case "C":
            page.point(Int(m.number(0)))
            if !isLoading || !m.text(1).isEmpty { say(m.text(1)) }
            return
        case "$":
            if wide == nil, !engine.isPrivate { logins.hear(m) }
            return
        case "N":
            logins.site = nil
            isCut = false
            isLoading = true
            isWanted = isMeant || CACurrentMediaTime() - wentAt < 6
            trail.begins(m.text(0), replaces: m.text(1) == "1")
            say("Opening \(Library.host(m.text(0)))")
        case "D":
            cityEstimate?.cancel()
            cityEstimate = nil
            arrivals += 1
            isCut = false
            // A file that was being printed is not there any more to ask for the
            // rest of it.
            sheet?(nil)
            if m.number(2) > 0 {
                reads(m.text(2) == "1")
                logins.site = isArticle ? nil : loginSite
            } else {
                loginSite = LoginSite(m, isPrivate: engine.isPrivate)
                arrived(m.text(0), m.number(1))
                logins.arrived(at: loginSite, status: m.number(1))
            }
        case "~": say(m.text(1))
        case "U":
            trail.moved(m.text(0), at: Int(m.number(1)), of: Int(m.number(2)), top: page.top, passed: (3..<max(3, m.fields.count)).map(m.text))
            showAddress()
            if !engine.isPrivate, let url = trail.here?.url { Library.visited(url) }
            Self.note()
        case "T":
            if isArticle { return }
            trail.named(m.text(0))
            named(m.text(0))
            if !engine.isPrivate, let url = trail.here?.url { Library.named(url, m.text(0)) }
        case "L":
            isLoading = m.text(0) == "1"
            // Nothing else came after all, so it is this page again.
            if logins.site == nil { logins.site = isArticle ? nil : loginSite }
            if !isLoading { say(isCut ? "The connection was lost before the whole page had come" : "") }
        case "%": isCut = true
        case "I":
            guard m.fields.count == 3, let i = image(rgb: m.fields[2], Int(m.number(0)), Int(m.number(1)), alpha: true) else { return }
            icon = NSImage(cgImage: i, size: NSSize(width: 16, height: 16))
            if !engine.isPrivate { Library.icons[Library.host(trail.here?.url ?? "")] = icon }
            showTab()
        case "O": choose(m)
        case "z": pick(m)
        case "A": ask(m)
        case "M": offer(m)
        case "n":
            let all = Int(m.number(1))
            findCount.stringValue = findField.stringValue.isEmpty ? "" : all == 0 ? "Not found" : "\(Int(m.number(0))) of \(all)"
        case "a": page.films.hear(m)
        case "=":
            overBar.isHidden = m.text(0).isEmpty
            overName.stringValue = m.text(1).isEmpty ? m.text(0) : "\(Library.host(m.text(0)))  \(m.text(1))"
        case "!":
            guard isMeant else { return }
            if m.text(0) == "print" { printPage(nil) } else if trail.stops.count == 1 { window?.performClose(nil) }
        // A picture of the page has the same letter, and more in it.
        case "F" where m.fields.count == 1:
            if m.text(0) != "1" { fill(false, byPage: true) } else if window?.isKeyWindow == true || isChecked { fill(true) } else { page.send("F", []) }
        case "P":
            guard isMeant else { return say("A window that this page wanted to open was held back") }
            BrowserWindow.show(m.text(1), beside: window, behind: m.text(2) == "behind", private: engine.isPrivate, ticket: m.text(0))
        case "W": fetch(m)
        case "j": paper(m)
        case "w":
            Downloads.shared.keep(m.fields.count > 3 ? m.fields[3] : Data(), Downloads.named(m.text(1), m.text(2)), m.text(0), private: engine.isPrivate)
            // A file that the page was made of leaves the page as it is.
            if m.text(4) == "open" { return Downloads.shared.previewLast() }
            if m.text(4).isEmpty {
                isLoading = false
                say("")
            }
            showDownloads(nil)
        case "^": openElsewhere(m.text(0))
        case "B": if isMeant { copy(m.text(0)) }
        case "V":
            if m.text(0) == "reload" { reloadPage(nil) } else { take(trail.leave(Int(m.number(1)))) }
        case "S":
            asked.removeValue(forKey: Int(m.number(0)))?(m)
            return
        case "E":
            asked.removeValue(forKey: Int(m.number(0)))?(m)
            return
        case "Z":
            isLeft()
            stopped(m.text(0), byItself: m.text(1) == "1")
        case "&":
            isLeft()
            // What it was asked last has no answer any more.
            let left = asked
            asked = [:]
            left.values.forEach { $0(nil) }
            isAsleep = true
            page.sleeps()
            // Somebody has come back to it in this very moment.
            if page.isInFront { looksWhetherSeen() }
        default: return
        }
        update()
    }
    /// There is no page in this tab any more.
    private func isLeft() {
        logins.dismiss()
        (logins.site, loginSite) = (nil, nil)
        isLoading = false
        page.films.stop()
        cityEstimate?.cancel()
        cityEstimate = nil
        arrivals += 1
        sheet?(nil)
    }
    // MARK: The whole screen

    private var isChecked: Bool {
        #if CHECKS
        return true
        #else
        return false
        #endif
    }
    private var wide: WideWindow?
    private var putPage: () -> Void = {}
    /// Lets the page have all of the screen, in a window that has nothing else,
    /// or takes it back.
    ///
    /// The system's own way would make a new space for it, with the bar and the
    /// tabs still there, and takes most of a second to get to it and back.
    private func fill(_ yes: Bool, byPage: Bool = false) {
        guard yes != (wide != nil), let window else { return }
        if yes {
            guard let screen = window.screen ?? NSScreen.main else { return page.send("F", []) }
            let w = WideWindow(screen)
            wide = w
            page.isWide = true
            page.removeFromSuperview()
            page.translatesAutoresizingMaskIntoConstraints = true
            page.frame = NSRect(origin: .zero, size: screen.frame.size)
            page.autoresizingMask = [.width, .height]
            w.contentView?.addSubview(page)
            w.makeKeyAndOrderFront(nil)
            w.makeFirstResponder(page)
        } else {
            let w = wide
            wide = nil
            page.isWide = false
            page.removeFromSuperview()
            putPage()
            window.makeKeyAndOrderFront(nil)
            window.makeFirstResponder(page)
            w?.orderOut(nil)
            if !byPage { page.send("F", []) }
        }
    }
    /// The article of the page takes its place, or the page is back as it was.
    /// Either way it is the same stop.
    private func reads(_ article: Bool) {
        fill(false, byPage: true)
        if article {
            pageTop = page.top
            page.films.setAside()
        }
        isArticle = article
        if !findBar.isHidden { endFind(nil) }
        page.isOther(from: article ? nil : pageTop, keeps: true)
        if !article { page.films.takeBack() }
        isLoading = article && isLoading
        if !isLoading { say("") }
    }
    /// Asks the page for something. There is no answer from one that is left.
    private func ask(_ kind: Character, _ what: [String], _ then: @escaping (Msg?) -> Void) {
        questions += 1
        asked[questions] = then
        page.send(kind, ["\(questions)"] + what)
    }
    private func arrived(_ url: String, _ status: Double) {
        let left = asked
        asked = [:]
        left.values.forEach { $0(nil) }
        fill(false, byPage: true)
        let top = trail.arrived(url, leaving: isArticle ? pageTop : page.top)
        isArticle = false
        // It was reloaded in another way than by its button.
        if let hasStopped, window?.attachedSheet === hasStopped { window?.endSheet(hasStopped, returnCode: .alertSecondButtonReturn) }
        hasStopped = nil
        icon = Library.icons[Library.host(url)]
        named("")
        if let z = Library.zooms.all[Library.host(url)], !engine.isPrivate { page.zoom = z } else if page.zoom != 1 { page.zoom = 1 }
        page.isOther(from: top)
        overBar.isHidden = true
        (paperBar.isHidden, isPaper, isReadable) = (true, false, false)
        if !findBar.isHidden { endFind(nil) }
        showAddress()
        if !engine.isPrivate, status < 400 { Library.visited(url) }
        Self.note()
    }
    private func named(_ title: String) {
        let url = trail.here?.url ?? ""
        window?.title = title.isEmpty ? (URL(string: url)?.host ?? (url.isEmpty ? "New Tab" : url)) : title
        showTab()
    }
    /// The tab itself: the picture of the site, its name, and a loudspeaker.
    private func showTab() {
        guard let w = window else { return }
        let all = NSMutableAttributedString()
        if let icon {
            let a = NSTextAttachment()
            (a.image, a.bounds) = (icon, CGRect(x: 0, y: -2.5, width: 14, height: 14))
            all.append(NSAttributedString(attachment: a))
            all.append(NSAttributedString(string: "  "))
        }
        all.append(NSAttributedString(string: w.title))
        w.tab.attributedTitle = all
        w.tab.toolTip = w.title
        if page.films.isLoud || page.films.isMuted {
            let b = NSButton(image: NSImage(systemSymbolName: page.films.isMuted ? "speaker.slash.fill" : "speaker.wave.2.fill", accessibilityDescription: page.films.isMuted ? "Unmute Tab" : "Mute Tab")!, target: self, action: #selector(muteTab))
            b.isBordered = false
            w.tab.accessoryView = b
        } else { w.tab.accessoryView = nil }
    }
    private func showAddress() {
        // Nobody has begun to write there, so it is the page's turn.
        if field.currentEditor() != nil, field.stringValue.isEmpty, trail.here != nil { window?.makeFirstResponder(page) }
        if field.currentEditor() == nil { field.stringValue = trail.here?.url ?? "" }
    }
    private var lastStop = Date.distantPast
    private weak var hasStopped: NSWindow?
    private func say(_ what: String) {
        let what = isLoading && what.isEmpty ? status.stringValue.trimmingCharacters(in: .whitespaces) : what
        status.stringValue = what.isEmpty ? "" : " \(what) "
        status.isHidden = what.isEmpty
    }
    private func stopped(_ why: String, byItself: Bool) {
        // Opened again without a question, but not over and over.
        if byItself, Date().timeIntervalSince(lastStop) > 60, trail.here != nil {
            lastStop = Date()
            reloadPage(nil)
            return say("This page stopped working and was reloaded")
        }
        guard let window, window.attachedSheet == nil else { return }
        let a = NSAlert()
        (a.messageText, a.informativeText) = ("This page has stopped", String(why.prefix(600)))
        a.addButton(withTitle: "Reload")
        a.addButton(withTitle: "Close")
        hasStopped = a.window
        a.asks(window) { [weak self] in if $0 == .alertFirstButtonReturn { self?.reloadPage(nil) } }
    }
    /// The page stands still until it has an answer.
    private func ask(_ m: Msg) {
        guard let window else { return }
        let kind = m.text(0), asked = arrivals
        let a = NSAlert()
        a.messageText = "\(Library.host(trail.here?.url ?? "")) says"
        a.informativeText = String(m.text(1).prefix(2000))
        a.addButton(withTitle: "OK")
        if kind != "alert" { a.addButton(withTitle: "Cancel") }
        let text = NSTextField(frame: NSRect(x: 0, y: 0, width: 280, height: 24))
        if kind == "prompt" {
            text.stringValue = m.text(2)
            a.accessoryView = text
            a.window.initialFirstResponder = text
        }
        a.asks(window) { [weak self] in
            if kind != "alert", self?.arrivals == asked { self?.page.send("z", [$0 == .alertFirstButtonReturn ? "1" : "0", text.stringValue]) }
        }
    }
    private func openElsewhere(_ url: String) {
        guard isMeant, let window, let u = URL(string: url), let app = NSWorkspace.shared.urlForApplication(toOpen: u) else { return }
        let a = NSAlert()
        a.messageText = "Open this in \(FileManager.default.displayName(atPath: app.path))?"
        a.informativeText = String(url.prefix(200))
        a.addButton(withTitle: "Open")
        a.addButton(withTitle: "Cancel")
        a.asks(window) { if $0 == .alertFirstButtonReturn { NSWorkspace.shared.open(u) } }
    }

    // ---- What is chosen for the page ----

    private var mouse: NSPoint { page.convert(window?.mouseLocationOutsideOfEventStream ?? .zero, from: nil) }
    private func choose(_ m: Msg) {
        let menu = NSMenu()
        menu.autoenablesItems = false
        var on: NSMenuItem?
        for i in stride(from: 0, to: m.fields.count - 2, by: 3) {
            let item = NSMenuItem(title: m.text(i + 2), action: #selector(chosen), keyEquivalent: "")
            (item.target, item.representedObject) = (self, m.text(i))
            if m.text(i + 1) == "1" { (item.state, on) = (.on, on ?? item) }
            menu.addItem(item)
        }
        // Not within the message, or the page would stand still beneath it.
        DispatchQueue.main.async { [self] in
            menu.popUp(positioning: on, at: mouse, in: page)
            window?.makeFirstResponder(page)
        }
    }
    @objc private func chosen(_ item: NSMenuItem) { if let node = item.representedObject as? String { page.send("p", [node]) } }

    private func pick(_ m: Msg) {
        let (node, what, value) = (m.text(0), m.text(1), m.text(2)), asked = arrivals
        if what == "file" { return pickFiles(node, m.text(3) == "1", asked) }
        guard let window else { return }
        let a = NSAlert()
        a.messageText = m.text(5).isEmpty ? (what == "color" ? "Choose a Color" : "Choose a Date") : m.text(5)
        a.addButton(withTitle: "Choose")
        a.addButton(withTitle: "Cancel")
        if what != "color" { a.addButton(withTitle: "Clear") }
        let read: () -> String
        if what == "color" {
            let well = NSColorWell(frame: NSRect(x: 0, y: 0, width: 80, height: 32))
            let n = UInt32(value.dropFirst(), radix: 16) ?? 0
            well.color = NSColor(srgbRed: Double(n >> 16 & 255) / 255, green: Double(n >> 8 & 255) / 255, blue: Double(n & 255) / 255, alpha: 1)
            a.accessoryView = well
            read = {
                let c = well.color.usingColorSpace(.sRGB) ?? .black
                return String(format: "#%02x%02x%02x", Int(c.redComponent * 255 + 0.5), Int(c.greenComponent * 255 + 0.5), Int(c.blueComponent * 255 + 0.5))
            }
        } else {
            let forms = ["date": "yyyy-MM-dd", "month": "yyyy-MM", "time": "HH:mm", "datetime": "yyyy-MM-dd'T'HH:mm", "week": "YYYY-'W'ww"]
            let f = DateFormatter()
            (f.locale, f.calendar, f.dateFormat) = (Locale(identifier: "en_US_POSIX"), Calendar(identifier: .iso8601), forms[what] ?? "yyyy-MM-dd")
            let p = NSDatePicker(frame: NSRect(x: 0, y: 0, width: 280, height: what == "time" || what == "month" ? 28 : 160))
            p.datePickerStyle = what == "time" || what == "month" ? .textFieldAndStepper : .clockAndCalendar
            p.datePickerElements = what == "time" ? .hourMinute : what == "month" ? .yearMonth : what == "datetime" ? [.yearMonthDay, .hourMinute] : .yearMonthDay
            p.dateValue = f.date(from: value) ?? Date()
            a.accessoryView = p
            read = { f.string(from: p.dateValue) }
        }
        a.asks(window) { [weak self] in
            NSColorPanel.shared.orderOut(nil)
            guard self?.arrivals == asked else { return }
            if $0 == .alertFirstButtonReturn { self?.page.send("J", [node, read()]) }
            if $0 == .alertThirdButtonReturn { self?.page.send("J", [node, ""]) }
        }
    }
    private func pickFiles(_ node: String, _ several: Bool, _ asked: Int) {
        guard let window else { return }
        let p = NSOpenPanel()
        p.allowsMultipleSelection = several
        p.preventsApplicationTerminationWhenModal = false
        p.beginSheetModal(for: window) { [weak self] in
            guard $0 == .OK, let self else { return }
            let urls = p.urls, tab = self.tab
            guard urls.count <= Self.mostFiles else {
                let a = NSAlert()
                a.messageText = "These are too many files"
                a.informativeText = "Smalt can hand a page up to \(Self.mostFiles.formatted()) files at once."
                return a.asks(window)
            }
            // Looked at before they are read, and not while the window waits.
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                let size = urls.reduce(0) { $0 + ((try? $1.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0) }
                var m = Msg("j", tab, [node])
                if size <= Self.mostPicked {
                    for url in urls {
                        guard let data = try? Data(contentsOf: url) else { continue }
                        let kind = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
                        let at = (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? Date()
                        m.fields += [Data(url.lastPathComponent.utf8), Data(kind.utf8), Data("\(Int(at.timeIntervalSince1970 * 1000))".utf8), data]
                    }
                }
                DispatchQueue.main.async {
                    guard let self, self.arrivals == asked else { return }
                    guard size <= Self.mostPicked, m.fields.reduce(0, { $0 + $1.count }) <= Self.mostPicked + 1 << 20 else {
                        let a = NSAlert()
                        a.messageText = "These files are too large"
                        a.informativeText = "Smalt can hand a page up to 40 MB at once."
                        return a.asks(window)
                    }
                    self.engine.send(m)
                }
            }
        }
    }
    private static let mostPicked = 40 << 20
    /// Each takes four fields, after the one that says where they go.
    private static let mostFiles = (Msg.mostFields - 1) / 4

    // ---- The right button ----

    private var about = Msg("M", 0)
    private func offer(_ m: Msg) {
        guard let e = page.menuAt else { return }
        page.menuAt = nil
        guard m.text(0) == "0" else { return }
        about = m
        let menu = NSMenu()
        func add(_ title: String, _ what: Selector, _ tag: Int = 0) {
            let i = NSMenuItem(title: title, action: what, keyEquivalent: "")
            (i.target, i.tag) = (self, tag)
            menu.addItem(i)
        }
        func line() { if menu.items.last?.isSeparatorItem == false { menu.addItem(.separator()) } }
        let (link, image, marked) = (m.text(1), m.text(3), m.text(4))
        let isEntry = m.text(5) == "1", isFilm = Int(m.number(6)) != 0
        if link.hasPrefix("http") {
            add("Open Link in New Tab", #selector(openLink), 0)
            add("Open Link in New Window", #selector(openLink), 1)
            add("Open Link in New Private Window", #selector(openLink), 2)
            line()
            add("Save Linked File", #selector(saveLink))
        }
        if !link.isEmpty {
            add("Copy Link", #selector(copyLink))
            line()
        }
        if image.hasPrefix("http") {
            add("Open Image in New Tab", #selector(openImage))
            add("Save Image", #selector(saveImage))
            add("Copy Image", #selector(copyImage))
            add("Copy Image Address", #selector(copyImageAddress))
            line()
        }
        if isFilm, page.films.all[UInt32(m.number(6))] != nil {
            add("Picture in Picture", #selector(floatFilm))
            add("Copy Video Address", #selector(copyFilm))
            line()
        }
        if !marked.isEmpty {
            let short = marked.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            add("Copy", #selector(copyMarked))
            add("Look Up “\(short.count > 24 ? short.prefix(24) + "…" : short)”", #selector(lookUp))
            add("Search \(Search.chosen.rawValue) for “\(short.count > 24 ? short.prefix(24) + "…" : short)”", #selector(searchMarked))
            line()
        }
        if isEntry {
            for (t, a) in [("Cut", #selector(PageView.cut(_:))), ("Copy", #selector(PageView.copy(_:))), ("Paste", #selector(PageView.paste(_:))), ("Select All", #selector(NSResponder.selectAll(_:)))] where t != "Copy" || marked.isEmpty {
                let i = NSMenuItem(title: t, action: a, keyEquivalent: "")
                i.target = page
                menu.addItem(i)
            }
            line()
        }
        if menu.items.isEmpty {
            add("Back", #selector(goBack))
            add("Forward", #selector(goForward))
            add("Reload", #selector(reloadPage))
            line()
            add("Reader Mode", #selector(readerMode))
            add("Bookmark This Page", #selector(bookmarkPage))
            add("Print…", #selector(printPage))
            add("View Source", #selector(viewSource))
        }
        line()
        if trail.here?.url.hasPrefix("https://") == true, !isArticle {
            add("Location for This Page…", #selector(shareLocation))
        }
        add("Report a Problem…", #selector(reportProblem))
        // Opened once the message is dealt with, so that the page goes on.
        DispatchQueue.main.async { [page] in NSMenu.popUpContextMenu(menu, with: e, for: page) }
    }
    @objc private func shareLocation() {
        cityEstimate?.cancel()
        cityEstimate = nil
        showLocationEditor("", message: "Enter latitude, longitude and an optional radius in metres. The default radius is 10,000 metres.")
    }

    private func showLocationEditor(_ initial: String, message: String) {
        guard let window, let here = trail.here, let u = URL(string: here.url),
              u.scheme == "https", let host = u.host, !isLoading, !isArticle else { return }
        let port = u.port.flatMap { $0 == 443 ? nil : ":\($0)" } ?? ""
        let site = "https://\(host)\(port)"
        let shown = arrivals
        let a = NSAlert()
        a.messageText = "Location for \(site)"
        a.informativeText = "Share only with this page until it closes or reloads. \(message)"
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 320, height: 24))
        field.stringValue = initial
        field.placeholderString = "51.5, -0.12, 5000"
        a.accessoryView = field
        a.window.initialFirstResponder = field
        a.addButton(withTitle: "Share")
        a.addButton(withTitle: "Cancel")
        a.addButton(withTitle: "Stop Sharing")
        a.addButton(withTitle: "Use Mac Location…")
        a.asks(window) { [weak self] answer in
            guard let self, shown == self.arrivals, !self.isLoading else { return }
            let text = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if answer.rawValue == NSApplication.ModalResponse.alertFirstButtonReturn.rawValue + 3 {
                let estimate = CityEstimate()
                self.cityEstimate = estimate
                estimate.start { [weak self] point in
                    guard let self else { return }
                    self.cityEstimate = nil
                    guard shown == self.arrivals, !self.isLoading, self.window?.isKeyWindow == true,
                          self.window?.attachedSheet == nil else { return }
                    let hint = point == nil
                        ? "Mac location unavailable. Enter coordinates manually or try again."
                        : "Approximate Mac location. Check the coordinates and radius in metres before sharing."
                    self.showLocationEditor(point ?? text, message: hint)
                }
                return
            }
            guard answer == .alertFirstButtonReturn || answer == .alertThirdButtonReturn else { return }
            let stop = answer == .alertThirdButtonReturn
            guard stop || !text.isEmpty else { return self.say("Enter latitude and longitude") }
            self.ask("?", [site, stop ? "" : text]) { [weak self] m in
                guard let self, let m, shown == self.arrivals else { return }
                if m.text(1) != "1" { self.say("Check the coordinates and the site's location policy") }
                else { self.say(stop ? "Location sharing stopped" : "Location shared with this page") }
            }
        }
    }
    @objc private func openLink(_ i: NSMenuItem) {
        let url = about.text(1), hidden = engine.isPrivate || i.tag == 2
        BrowserWindow.show(url, beside: i.tag == 0 ? window : nil, behind: i.tag == 0, private: hidden)
    }
    @objc private func saveLink() { page.send("S", [about.text(1), "", "save"]) }
    @objc private func copyLink() { copy(about.text(1)) }
    @objc private func openImage() { BrowserWindow.show(about.text(3), beside: window, private: engine.isPrivate) }
    @objc private func saveImage() { page.send("S", [about.text(3), "", "save"]) }
    @objc private func copyImageAddress() { copy(about.text(3)) }
    @objc private func copyImage() {
        page.send("S", [about.text(3), "", "copy"])
        pieces["copy"] = { data, kind in
            // As it came. Whoever pastes it reads it, and not this window.
            guard let type = UTType(mimeType: kind), type.conforms(to: .image) else { return NSSound.beep() }
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setData(data, forType: .init(type.identifier))
        }
    }
    @objc private func copyMarked() { copy(about.text(4)) }
    @objc private func lookUp() {
        let word = about.text(4).addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? ""
        if let u = URL(string: "dict://" + word) { NSWorkspace.shared.open(u) }
    }
    @objc private func searchMarked() { BrowserWindow.show(Search.chosen.url(for: about.text(4)), beside: window, private: engine.isPrivate) }
    @objc private func copyFilm() { copy((page.films.all[UInt32(about.number(6))] as? FileFilm)?.url.absoluteString ?? field.stringValue) }
    @objc private func floatFilm() { page.films.all[UInt32(about.number(6))]?.float() }

    private func fetch(_ m: Msg) {
        let how = m.text(4)
        if let into = pieces.removeValue(forKey: how) {
            return Downloads.shared.fetch(m.text(0), m.text(1), cookies: m.text(2), agent: m.text(3), private: engine.isPrivate, into: into)
        }
        // A page that saves one file after another has to be asked for it.
        // One that is too large for a page was asked for as a page.
        guard isMeant || (how == "whole" && isWanted) else { return say("A file that this page wanted to save was held back") }
        Downloads.shared.fetch(m.text(0), m.text(1), cookies: m.text(2), agent: m.text(3), private: engine.isPrivate)
        showDownloads(nil)
    }
    private lazy var downloads: NSPopover = popover(DownloadsView(private: engine.isPrivate))
    private func popover(_ v: NSViewController) -> NSPopover {
        let p = NSPopover()
        (p.contentViewController, p.behavior) = (v, .transient)
        return p
    }
    @objc func showDownloads(_: Any?) {
        update()
        if !downloads.isShown, window?.isVisible == true { downloads.show(relativeTo: saved.bounds, of: saved, preferredEdge: .maxY) }
    }

    // ---- Finding ----

    @objc func find(_: Any?) {
        findBar.isHidden = false
        window?.makeFirstResponder(findField)
        findField.currentEditor()?.selectAll(nil)
    }
    @objc func findNext(_: Any?) { findBar.isHidden ? find(nil) : look(1) }
    @objc func findPrevious(_: Any?) { findBar.isHidden ? find(nil) : look(-1) }
    @objc func endFind(_: Any?) {
        page.send("n", ["", "0"])
        findBar.isHidden = true
        window?.makeFirstResponder(page)
    }
    private func look(_ by: Int) { page.send("n", [findField.stringValue, "\(by)"]) }
    func controlTextDidChange(_: Notification) { look(0) }
    func control(_: NSControl, textView _: NSTextView, doCommandBy what: Selector) -> Bool {
        if what == #selector(NSResponder.cancelOperation(_:)) { endFind(nil) } else if what == #selector(NSResponder.insertNewline(_:)) {
            look(NSApp.currentEvent?.modifierFlags.contains(.shift) == true ? -1 : 1)
        } else { return false }
        return true
    }
    @objc private func closeOver() { page.send("=", []) }

    // ---- PDFs ----

    /// The page is one that shows a PDF, or here is a sheet of it to print.
    private func paper(_ m: Msg) {
        if m.fields.count == 1 {
            (isPaper, isReadable, paperBar.isHidden) = (true, true, false)
            paperName.stringValue = m.text(0)
        } else if m.text(0).isEmpty {
            isReadable = false
            sheet?(nil)
        } else {
            let size = m.text(0).split(separator: " ").compactMap { Int($0) }
            sheet?(size.count == 2 && m.fields.count > 1 ? image(rgb: m.fields[1], size[0], size[1]) : nil)
        }
    }
    private var sheet: ((CGImage?) -> Void)?
    @objc private func savePaper() { page.send("j", ["save", "", ""]) }
    @objc private func previewPaper() { page.send("j", ["open", "", ""]) }
    /// Each sheet of the file on one of paper, as sharp as that can be.
    private func printPaper() {
        guard isReadable, sheet == nil, let window else { return NSSound.beep() }
        let info = NSPrintInfo.shared.copy() as! NSPrintInfo
        (info.leftMargin, info.rightMargin, info.topMargin, info.bottomMargin) = (18, 18, 18, 18)
        let asked = arrivals
        var all: [CGImage] = []
        sheet = { [weak self] i in
            guard let self else { return }
            guard asked == arrivals else { return sheet = nil }
            if let i { all.append(i) }
            if i != nil, all.count < 500 {
                say("Preparing page \(all.count)")
                return page.send("j", ["dots", "\(all.count + 1)", "1700"])
            }
            sheet = nil
            say("")
            guard !all.isEmpty else { return }
            let v = Sheets(all, width: info.paperSize.width - 36, height: info.paperSize.height - 36, isWhole: true)
            let job = NSPrintOperation(view: v, printInfo: info)
            job.jobTitle = window.title
            job.runModal(for: window, delegate: nil, didRun: nil, contextInfo: nil)
        }
        page.send("j", ["dots", "1", "1700"])
    }

    // ---- On paper ----

    /// A picture of a part of the page, in its own pixels.
    private func picture(_ top: Double, _ high: Double, _ then: @escaping (CGImage?) -> Void) {
        ask("v", ["\(top)", "\(Int(high))"]) { m in
            then(m.flatMap { $0.fields.count == 4 ? image(rgb: $0.fields[3], Int($0.number(1)), Int($0.number(2))) : nil })
        }
    }
    @objc func printPage(_: Any?) {
        if isPaper { return printPaper() }
        guard let plan = page.plan, let window, !isPrinting else { return NSSound.beep() }
        let info = NSPrintInfo.shared.copy() as! NSPrintInfo
        (info.leftMargin, info.rightMargin, info.topMargin, info.bottomMargin) = (28, 28, 36, 36)
        let paper = info.imageablePageBounds.size
        let each = floor(plan.size.width * (info.paperSize.height - 72) / max(info.paperSize.width - 56, 1))
        _ = paper
        let needed = Int(ceil(plan.high / each)), count = min(needed, 200)
        var all: [CGImage] = []
        isPrinting = true
        say("Preparing \(count) \(count == 1 ? "page" : "pages")")
        func next() {
            guard all.count < count else {
                isPrinting = false
                say(count < needed ? "Only the first \(count) of \(needed) pages are printed" : "")
                let v = Sheets(all, width: info.paperSize.width - 56, height: info.paperSize.height - 72)
                let job = NSPrintOperation(view: v, printInfo: info)
                job.jobTitle = window.title
                return job.runModal(for: window, delegate: nil, didRun: nil, contextInfo: nil)
            }
            let top = Double(all.count) * each
            picture(top, min(each, plan.high - top)) { i in
                guard let i else {
                    self.isPrinting = false
                    return self.say("Not printed, as the page has changed")
                }
                all.append(i)
                next()
            }
        }
        next()
    }

    // ---- Telling of a fault ----

    private lazy var telling = popover(ReportView())
    @objc func reportProblem(_: Any?) {
        guard let plan = page.plan, let here = trail.here, let v = telling.contentViewController as? ReportView else { return NSSound.beep() }
        var picture: CGImage?, found: [String: String] = [:]
        // Now, as it is, and not when the words have been found.
        self.picture(page.top, plan.size.height) { picture = $0 }
        ask("q", []) { found = $0.map(Report.numbers) ?? [:] }
        let window = [plan.size.width, plan.size.height, plan.scale, page.zoom, page.top]
        v.save = { [weak self] kind, note, withHTML in
            guard let self else { return }
            let (smalt, revision, system) = Report.about()
            let r = Report(
                url: here.url, title: here.title, note: note, kind: kind, at: Date(), smalt: smalt, revision: revision,
                system: system, window: window, engine: found, way: self.trail.stops.suffix(5).map(\.url))
            func write(_ html: String?) {
                do {
                    _ = try r.save(picture: picture.flatMap(png), html: html)
                    self.say("Report saved")
                    DispatchQueue.main.asyncAfter(deadline: .now() + 3) { self.say("") }
                } catch { self.presentError(error) }
            }
            self.telling.close()
            if withHTML {
                // Not of another page that is there by now.
                guard self.trail.here?.url == here.url else { return write(nil) }
                self.ask("e", ["document.documentElement.outerHTML"]) { write($0?.text(1)) }
            } else { write(nil) }
        }
        telling.show(relativeTo: report.bounds, of: report, preferredEdge: .maxY)
    }

    // ---- The window ----

    private func update() {
        steps.setEnabled(trail.canGoBack, forSegment: 0)
        steps.setEnabled(trail.canGoForward, forSegment: 1)
        let has = trail.here != nil
        reload.isEnabled = has || isLoading
        reload.image = NSImage(systemSymbolName: isLoading ? "xmark" : "arrow.clockwise", accessibilityDescription: isLoading ? "Stop" : "Reload")
        reload.toolTip = isLoading ? "Stop" : "Reload"
        let isMarked = Library.isMarked(trail.here?.url ?? "")
        star.image = NSImage(systemSymbolName: isMarked ? "star.fill" : "star", accessibilityDescription: "Bookmark")
        (star.isEnabled, report.isEnabled) = (has, has)
        saved.contentTintColor = Downloads.shared.isBusy(private: engine.isPrivate) ? .controlAccentColor : nil
    }
    func validateMenuItem(_ i: NSMenuItem) -> Bool {
        switch i.action {
        case #selector(goBack): return trail.canGoBack
        case #selector(goForward): return trail.canGoForward
        case #selector(stopLoading): return isLoading
        case #selector(muteTab):
            i.title = page.films.isMuted ? "Unmute Tab" : "Mute Tab"
            return page.films.isMuted || !page.films.all.isEmpty
        case #selector(bookmarkPage):
            i.title = Library.isMarked(trail.here?.url ?? "") ? "Remove Bookmark" : "Bookmark This Page"
            return trail.here != nil
        case #selector(readerMode):
            i.state = isArticle ? .on : .off
            return trail.here != nil && !isPaper
        case #selector(reloadPage), #selector(viewSource), #selector(printPage), #selector(reportProblem), #selector(copyAddress), #selector(find), #selector(duplicateTab):
            return trail.here != nil
        default: return true
        }
    }
    func windowDidChangeOcclusionState(_: Notification) { looksWhetherSeen() }
    func windowDidChangeScreen(_: Notification) { page.isElsewhere() }
    private var isSeen: Bool {
        #if CHECKS
        // Whoever checks it has other windows in front of it, so the tab that
        // is chosen counts as seen.
        return window?.tabGroup?.selectedWindow.map { $0 === window } ?? true
        #else
        return window?.occlusionState.contains(.visible) ?? true
        #endif
    }
    func looksWhetherSeen(onlyNews: Bool = false) {
        let seen = isSeen
        if onlyNews, seen == page.isInFront { return }
        page.isInFront = seen
        page.send("Q", [seen ? "0" : "1"])
        if seen, isAsleep, let url = trail.reload() {
            page.wakes()
            go(url)
        }
    }
    func windowDidBecomeMain(_: Notification) { Self.note() }
    func windowWillClose(_: Notification) {
        cityEstimate?.cancel()
        cityEstimate = nil
        logins.dismiss()
        page.films.stop()
        engine.close(tab)
        if !engine.isPrivate, let url = trail.here?.url { Self.closed = Self.closed.suffix(30) + [url] }
        Self.open.removeAll { $0 === self }
        watches.forEach(NotificationCenter.default.removeObserver)
        watches = []
        // Nobody can see their list any more.
        if engine.isPrivate, !Self.open.contains(where: \.engine.isPrivate) { Downloads.shared.forget(private: true, all: true) }
        if !App.isEnding { DispatchQueue.main.async { Self.note() } }
    }
    private static let all: [NSToolbarItem.Identifier] = ["steps", "reload", "address", "star", "saved", "report"].map { .init($0) }
    func toolbarDefaultItemIdentifiers(_: NSToolbar) -> [NSToolbarItem.Identifier] { Self.all }
    func toolbarAllowedItemIdentifiers(_: NSToolbar) -> [NSToolbarItem.Identifier] { Self.all }
    func toolbar(_: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier, willBeInsertedIntoToolbar _: Bool) -> NSToolbarItem? {
        let item = NSToolbarItem(itemIdentifier: id)
        func icon(_ name: String, _ what: String) -> NSImage { NSImage(systemSymbolName: name, accessibilityDescription: what) ?? NSImage() }
        func button(_ b: NSButton, _ name: String, _ what: String, _ action: Selector) {
            (b.image, b.bezelStyle, b.imagePosition) = (icon(name, what), .texturedRounded, .imageOnly)
            (b.target, b.action, b.toolTip) = (self, action, what)
            (item.view, item.label) = (b, what)
        }
        switch id.rawValue {
        case "steps":
            (steps.segmentCount, steps.trackingMode) = (2, .momentary)
            steps.setImage(icon("chevron.left", "Back"), forSegment: 0)
            steps.setImage(icon("chevron.right", "Forward"), forSegment: 1)
            (steps.target, steps.action) = (self, #selector(stepped))
            (item.view, item.label) = (steps, "Back and Forward")
        case "reload": button(reload, "arrow.clockwise", "Reload", #selector(reloaded))
        case "star": button(star, "star", "Bookmark This Page", #selector(bookmarkPage))
        case "saved": button(saved, "arrow.down.circle", "Downloads", #selector(showDownloads))
        case "report": button(report, "exclamationmark.bubble", "Report a Problem", #selector(reportProblem))
        default:
            let box = AddressBox(field)
            (item.view, item.label) = (box, "Address")
            box.setContentHuggingPriority(.init(1), for: .horizontal)
            box.widthAnchor.constraint(greaterThanOrEqualToConstant: 220).isActive = true
            let wide = box.widthAnchor.constraint(equalToConstant: 2000)
            wide.priority = .init(200)
            wide.isActive = true
        }
        update()
        return item
    }
}

#if CHECKS
extension BrowserWindow {
    /// What a check wants to know of it, in one line.
    func asks(_ script: String, _ then: @escaping (String) -> Void) {
        var isDone = false
        let once = { (said: String) in if !isDone { isDone = true; then(said) } }
        ask("e", [script]) { once($0?.text(1) ?? "no answer") }
        // A page that is left meanwhile says nothing any more.
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { once("no answer") }
    }
    func counted(_ then: @escaping (String) -> Void) {
        ask("q", []) { m in
            let all = m.map(Report.numbers) ?? [:]
            then(["first", "loaded", "rest", "scripts", "layout", "paint", "stood", "frames", "longest", "processor", "peak", "asked", "left out", "failed", "waits", "console"].compactMap { k in all[k].map { "\(k): \($0.prefix(1500))" } }.joined(separator: "\n"))
        }
    }
    var checked: String {
        let films = page.films.all.values.map { "\($0.state) \($0.box.superview == nil ? "unseen" : "\($0.box.frame)")" }
        return "\(trail.at + 1)/\(trail.stops.count) \(trail.here?.url ?? "-") top=\(Int(page.top)) loading=\(isLoading) title=\(window?.title ?? "") status=\(status.stringValue) sheet=\(window?.attachedSheet != nil) films=\(films)" + (logins.heard.isEmpty ? "" : " logins:\(logins.heard)\(logins.bar.isHidden ? "" : " (bar)")")
    }
}
#endif

extension NSAlert {
    /// Hangs on a window. The program can be quit without an answer, which the
    /// system does not allow by itself.
    func asks(_ over: NSWindow, _ then: @escaping (NSApplication.ModalResponse) -> Void = { _ in }) {
        window.preventsApplicationTerminationWhenModal = false
        beginSheetModal(for: over, completionHandler: then)
    }
}

/// The pictures of a page, one on each sheet of paper.
private final class Sheets: NSView {
    private let all: [CGImage], each: NSSize, isWhole: Bool
    /// With `isWhole` all of a picture is on its sheet, however long it is.
    init(_ all: [CGImage], width: Double, height: Double, isWhole: Bool = false) {
        (self.all, each, self.isWhole) = (all, NSSize(width: width, height: height), isWhole)
        super.init(frame: NSRect(x: 0, y: 0, width: width, height: height * Double(max(all.count, 1))))
    }
    required init?(coder: NSCoder) { fatalError() }
    override var isFlipped: Bool { true }
    override func knowsPageRange(_ range: NSRangePointer) -> Bool {
        range.pointee = NSRange(location: 1, length: all.count)
        return true
    }
    override func rectForPage(_ page: Int) -> NSRect { NSRect(x: 0, y: Double(page - 1) * each.height, width: each.width, height: each.height) }
    override func draw(_ dirty: NSRect) {
        for (n, i) in all.enumerated() {
            let r = rectForPage(n + 1)
            guard r.intersects(dirty) else { continue }
            var size = NSSize(width: each.width, height: each.width * Double(i.height) / Double(i.width))
            if isWhole, size.height > each.height { size = NSSize(width: size.width * each.height / size.height, height: each.height) }
            let at = NSPoint(x: r.minX + (each.width - size.width) / 2, y: r.minY)
            NSImage(cgImage: i, size: size).draw(in: NSRect(origin: at, size: size), from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
        }
    }
}
