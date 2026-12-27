import AppKit

/// Turns what was typed into an address: one as it is, the name of a site with
/// https in front, or a search.
func address(from typed: String) -> String? {
    let t = typed.trimmingCharacters(in: .whitespacesAndNewlines)
    if t.isEmpty { return nil }
    if t.lowercased().hasPrefix("https://") || t.lowercased().hasPrefix("http://") { return t }
    let isName = !t.contains(" ") && t.contains(".") && !t.hasSuffix(".") && !t.contains("://")
    if isName, let u = URL(string: "https://" + t), u.host != nil { return u.absoluteString }
    var c = URLComponents(string: "https://duckduckgo.com/html/")!
    c.queryItems = [URLQueryItem(name: "q", value: t)]
    return c.url?.absoluteString
}

final class BrowserWindow: NSWindowController, NSWindowDelegate, NSToolbarDelegate, NSTextFieldDelegate {
    private static var open: Set<BrowserWindow> = []
    private var tab: UInt32 = 0
    private let page = PageView(frame: .zero)
    private let field = NSTextField()
    private let status = NSTextField(labelWithString: "")
    private let steps = NSSegmentedControl()
    private let reload = NSButton()
    private var visited: [String] = []
    private var at = -1
    /// The next address is one of `visited`, and is not added to it.
    private var stepping = false
    private var loading = false

    @discardableResult
    static func show(_ url: String?, beside: NSWindow? = nil) -> BrowserWindow {
        let b = BrowserWindow()
        open.insert(b)
        if let beside, let w = b.window { beside.addTabbedWindow(w, ordered: .above) }
        b.showWindow(nil)
        b.window?.makeKeyAndOrderFront(nil)
        if let url { b.go(url) } else { b.window?.makeFirstResponder(b.field) }
        return b
    }

    init() {
        let w = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1280, height: 860),
            styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        super.init(window: w)
        tab = Engine.shared.newTab { [weak self] in
            switch $0 {
            case .says(let m): self?.hear(m)
            case .tile(let t): self?.page.take(t)
            }
        }
        page.send = { [tab] kind, fields in Engine.shared.send(Msg(kind, tab, fields)) }
        page.send("h", ["1"])
        w.title = "New Tab"
        w.tabbingMode = .preferred
        w.tabbingIdentifier = "browse"
        w.delegate = self
        w.isReleasedWhenClosed = false
        w.contentMinSize = NSSize(width: 420, height: 300)
        let content = NSView()
        w.contentView = content
        for v in [page, status] as [NSView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            content.addSubview(v)
        }
        status.font = .systemFont(ofSize: 11)
        status.lineBreakMode = .byTruncatingMiddle
        status.drawsBackground = true
        status.backgroundColor = .windowBackgroundColor
        status.isHidden = true
        NSLayoutConstraint.activate([
            page.topAnchor.constraint(equalTo: content.topAnchor),
            page.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            page.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            page.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            status.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            status.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            status.widthAnchor.constraint(lessThanOrEqualTo: content.widthAnchor, multiplier: 0.6),
        ])
        field.placeholderString = "Search or enter an address"
        field.bezelStyle = .roundedBezel
        field.lineBreakMode = .byTruncatingTail
        field.cell?.isScrollable = true
        field.target = self
        field.action = #selector(entered)
        (field.cell as? NSTextFieldCell)?.sendsActionOnEndEditing = false
        let bar = NSToolbar(identifier: "browse")
        bar.delegate = self
        bar.displayMode = .iconOnly
        w.toolbar = bar
        w.toolbarStyle = .unifiedCompact
        w.titleVisibility = .hidden
        w.center()
        update()
    }
    required init?(coder: NSCoder) { fatalError() }

    // ---- Going places ----

    func go(_ url: String) { Engine.shared.send(Msg("o", tab, [url])) }
    @objc private func entered() {
        guard let url = address(from: field.stringValue) else { return }
        go(url)
        window?.makeFirstResponder(page)
    }
    private func step(_ by: Int) {
        guard visited.indices.contains(at + by) else { return }
        at += by
        stepping = true
        go(visited[at])
        update()
    }
    @objc func goBack(_: Any?) { step(-1) }
    @objc func goForward(_: Any?) { step(1) }
    @objc func reloadPage(_: Any?) {
        guard at >= 0 else { return }
        stepping = true
        go(visited[at])
    }
    @objc private func stepped() { step(steps.selectedSegment == 0 ? -1 : 1) }
    @objc func openLocation(_: Any?) { window?.makeFirstResponder(field) }
    @objc override func newWindowForTab(_: Any?) { BrowserWindow.show(nil, beside: window) }
    @objc func zoomIn(_: Any?) { page.zoom = min(page.zoom * 1.1, 4) }
    @objc func zoomOut(_: Any?) { page.zoom = max(page.zoom / 1.1, 0.4) }
    @objc func zoomReset(_: Any?) { page.zoom = 1 }
    /// Opens the same page in Chrome, to look at the two side by side.
    @objc func openInChrome(_: Any?) {
        let chrome = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.google.Chrome")
        guard at >= 0, let url = URL(string: visited[at]), let chrome else { return NSSound.beep() }
        NSWorkspace.shared.open([url], withApplicationAt: chrome, configuration: NSWorkspace.OpenConfiguration())
    }

    // ---- What the page says ----

    private func hear(_ m: Msg) {
        switch m.kind {
        case "f": return Plan(m).map(page.take) ?? ()
        case "g": return page.take(gone: Plan.places(m.text(0)))
        case "N":
            loading = true
            say("Opening \(m.text(0))")
        case "D": arrived(m.text(0))
        case "U":
            if at >= 0 { visited[at] = m.text(0) }
            showAddress()
        case "T": window?.title = m.text(0).isEmpty ? (URL(string: visited.last ?? "")?.host ?? "Page") : m.text(0)
        case "L":
            loading = m.text(0) == "1"
            if !loading { say("") }
        case "C":
            page.point(Int(m.number(0)))
            if !loading { say(m.text(1)) }
        case "O": choose(m)
        case "A": alert("This page says", m.text(0))
        case "B":
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(m.text(0), forType: .string)
        case "V": if m.text(0) == "reload" { reloadPage(nil) } else { step(Int(m.number(1))) }
        case "Z":
            loading = false
            alert("This page has stopped", m.text(0))
        default: break
        }
        update()
    }
    private func arrived(_ url: String) {
        if stepping {
            visited[at] = url
        } else {
            visited = Array(visited.prefix(at + 1)) + [url]
            at = visited.count - 1
        }
        stepping = false
        window?.title = URL(string: url)?.host ?? url
        page.isOther()
        showAddress()
    }
    private func showAddress() {
        if field.currentEditor() == nil || window?.firstResponder === page {
            field.stringValue = visited.indices.contains(at) ? visited[at] : ""
        }
    }
    private func say(_ what: String) {
        status.stringValue = what.isEmpty ? "" : " \(what) "
        status.isHidden = what.isEmpty
    }
    private func alert(_ what: String, _ more: String) {
        guard let window else { return }
        let a = NSAlert()
        a.messageText = what
        a.informativeText = String(more.prefix(600))
        a.beginSheetModal(for: window)
    }
    private func choose(_ m: Msg) {
        let menu = NSMenu()
        for i in stride(from: 0, to: m.fields.count - 2, by: 3) {
            let item = NSMenuItem(title: m.text(i + 2), action: #selector(chosen), keyEquivalent: "")
            item.target = self
            item.representedObject = m.text(i)
            item.state = m.text(i + 1) == "1" ? .on : .off
            menu.addItem(item)
        }
        guard let w = window else { return }
        menu.popUp(positioning: nil, at: page.convert(w.mouseLocationOutsideOfEventStream, from: nil), in: page)
    }
    @objc private func chosen(_ item: NSMenuItem) {
        if let node = item.representedObject as? String { Engine.shared.send(Msg("p", tab, [node])) }
    }
    private func update() {
        steps.setEnabled(at > 0, forSegment: 0)
        steps.setEnabled(at + 1 < visited.count, forSegment: 1)
        reload.isEnabled = at >= 0
    }

    // ---- The window ----

    func windowDidChangeOcclusionState(_: Notification) {
        page.isInFront = window?.occlusionState.contains(.visible) ?? true
    }

    func windowWillClose(_: Notification) {
        Engine.shared.close(tab)
        Self.open.remove(self)
    }
    private static let all: [NSToolbarItem.Identifier] = [.init("steps"), .init("reload"), .init("address")]
    func toolbarDefaultItemIdentifiers(_: NSToolbar) -> [NSToolbarItem.Identifier] { Self.all }
    func toolbarAllowedItemIdentifiers(_: NSToolbar) -> [NSToolbarItem.Identifier] { Self.all }
    func toolbar(_: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier, willBeInsertedIntoToolbar _: Bool) -> NSToolbarItem? {
        let item = NSToolbarItem(itemIdentifier: id)
        func icon(_ name: String, _ what: String) -> NSImage {
            NSImage(systemSymbolName: name, accessibilityDescription: what) ?? NSImage()
        }
        switch id.rawValue {
        case "steps":
            steps.segmentCount = 2
            steps.trackingMode = .momentary
            steps.setImage(icon("chevron.left", "Back"), forSegment: 0)
            steps.setImage(icon("chevron.right", "Forward"), forSegment: 1)
            steps.target = self
            steps.action = #selector(stepped)
            (item.view, item.label) = (steps, "Back and Forward")
        case "reload":
            reload.image = icon("arrow.clockwise", "Reload")
            reload.bezelStyle = .texturedRounded
            reload.target = self
            reload.action = #selector(reloadPage)
            (item.view, item.label) = (reload, "Reload")
        default:
            (item.view, item.label) = (field, "Address")
            field.setContentHuggingPriority(.init(1), for: .horizontal)
            field.widthAnchor.constraint(greaterThanOrEqualToConstant: 240).isActive = true
            let wide = field.widthAnchor.constraint(equalToConstant: 2000)
            wide.priority = .init(200)
            wide.isActive = true
        }
        return item
    }
}
