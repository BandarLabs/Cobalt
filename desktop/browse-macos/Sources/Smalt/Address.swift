import AppKit

/// Where a search goes.
enum Search: String, CaseIterable {
    case duckduckgo = "DuckDuckGo", google = "Google", bing = "Bing", brave = "Brave", kagi = "Kagi"
    var start: String {
        switch self {
        case .duckduckgo: return "https://duckduckgo.com/"
        case .google: return "https://www.google.com/search"
        case .bing: return "https://www.bing.com/search"
        case .brave: return "https://search.brave.com/search"
        case .kagi: return "https://kagi.com/search"
        }
    }
    static var chosen: Search {
        get { UserDefaults.standard.string(forKey: "search").flatMap(Search.init) ?? .duckduckgo }
        set { UserDefaults.standard.set(newValue.rawValue, forKey: "search") }
    }
    func url(for words: String) -> String {
        var c = URLComponents(string: start)!
        c.queryItems = [URLQueryItem(name: "q", value: words)]
        // A plus is a space to those who read this.
        c.percentEncodedQuery = c.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        return c.string ?? start
    }
}

/// Turns what was typed into an address: one as it is, the name of a site with
/// https in front, or a search.
///
/// `nil` for what is neither: no name of a site after https, or the name of a
/// file on this Mac, which is nobody's business and so is not searched for.
func address(from typed: String) -> String? {
    let t = typed.trimmingCharacters(in: .whitespacesAndNewlines)
    if t.isEmpty { return nil }
    let low = t.lowercased()
    for start in ["https://", "http://", "view-source:https://"] where low.hasPrefix(start) {
        return t.dropFirst(start.count).first.map { !"/?#:".contains($0) } == true ? t : nil
    }
    let isPath = t.hasPrefix("/") && t.dropFirst().contains("/")
    if low.hasPrefix("file:") || t.hasPrefix("~/") || isPath { return nil }
    // Whatever comes behind the name may have any letters in it.
    let site = t.split(maxSplits: 1, omittingEmptySubsequences: false, whereSeparator: { "/?#".contains($0) })[0]
    let name = site.split(separator: ":").first.map(String.init) ?? ""
    let end = name.split(separator: ".").last ?? ""
    let isName = !t.contains(where: \.isWhitespace) && name.contains(".") && !name.hasPrefix(".") && !name.hasSuffix(".")
        && !site.contains("@") && end.count > 1 && !end.allSatisfy(\.isNumber)
    if isName, let u = URL(string: "https://" + t), u.host != nil { return u.absoluteString }
    return Search.chosen.url(for: t)
}

/// The field with the address, and a list beneath it of what may be meant.
final class AddressField: NSTextField, NSTableViewDataSource, NSTableViewDelegate, NSTextFieldDelegate {
    var go: (String, Bool) -> Void = { _, _ in }
    var leave: () -> Void = {}
    /// The list never shows other rows than there are, seen or not.
    private var found: [Entry] = [] { didSet { table.reloadData() } }
    private let table = NSTableView()
    private var panel: NSPanel?
    private var typed = ""

    override init(frame: NSRect) {
        super.init(frame: frame)
        placeholderString = "Search or enter an address"
        (isBezeled, isBordered, drawsBackground, focusRingType) = (false, false, false, .none)
        font = .systemFont(ofSize: 13)
        lineBreakMode = .byTruncatingTail
        cell?.isScrollable = true
        cell?.sendsActionOnEndEditing = false
        delegate = self
        table.headerView = nil
        table.rowHeight = 26
        table.style = .plain
        table.backgroundColor = .clear
        table.addTableColumn(NSTableColumn(identifier: .init("one")))
        (table.dataSource, table.delegate) = (self, self)
        (table.target, table.action) = (self, #selector(clicked))
        table.refusesFirstResponder = true
    }
    required init?(coder: NSCoder) { fatalError() }

    override func mouseDown(with event: NSEvent) {
        // Let the editor handle subsequent clicks, including caret placement.
        if currentEditor() == nil, event.clickCount == 1,
           !event.modifierFlags.contains(.shift), window?.makeFirstResponder(self) == true {
            currentEditor()?.selectAll(nil)
            return
        }
        super.mouseDown(with: event)
    }
    override func becomeFirstResponder() -> Bool {
        let done = super.becomeFirstResponder()
        (superview as? AddressBox)?.isFocused = done
        typed = ""
        Library.prepare()
        // All of it is chosen, so that typing begins anew.
        if done { currentEditor()?.selectAll(nil) }
        return done
    }
    func controlTextDidChange(_: Notification) {
        let isLonger = stringValue.hasPrefix(typed) && stringValue.count > typed.count
        typed = stringValue
        found = Library.meant(by: typed)
        // The rest of a known name is put after what was typed, chosen, so that
        // the next letter replaces it. Whoever takes letters away wants none.
        if isLonger, let e = currentEditor() as? NSTextView, !e.hasMarkedText(), e.selectedRange().location == typed.utf16.count,
           let rest = Library.rest(of: typed, found) {
            e.string = typed + rest
            e.selectedRange = NSRange(location: typed.utf16.count, length: rest.utf16.count)
        }
        show()
        table.deselectAll(nil)
    }
    func controlTextDidEndEditing(_: Notification) {
        hide()
        (superview as? AddressBox)?.isFocused = false
    }
    func control(_: NSControl, textView _: NSTextView, doCommandBy what: Selector) -> Bool {
        switch what {
        case #selector(NSResponder.moveDown(_:)): move(1)
        case #selector(NSResponder.moveUp(_:)): move(-1)
        case #selector(NSResponder.insertNewline(_:)), #selector(NSResponder.insertNewlineIgnoringFieldEditor(_:)):
            let isApart = NSApp.currentEvent?.modifierFlags.contains(.command) == true || what != #selector(NSResponder.insertNewline(_:))
            guard let url = address(from: stringValue) else {
                if !stringValue.isEmpty { NSSound.beep() }
                return true
            }
            hide()
            go(url, isApart)
        case #selector(NSResponder.cancelOperation(_:)):
            hide()
            leave()
        default: return false
        }
        return true
    }
    private func move(_ by: Int) {
        guard !found.isEmpty else { return }
        let to = max(-1, min(table.selectedRow + by, found.count - 1))
        if to < 0 { table.deselectAll(nil) } else { table.selectRowIndexes([to], byExtendingSelection: false) }
        stringValue = to < 0 ? typed : found[to].url
        currentEditor()?.selectedRange = NSRange(location: stringValue.utf16.count, length: 0)
    }
    @objc private func clicked() {
        guard found.indices.contains(table.clickedRow) else { return }
        let url = found[table.clickedRow].url
        hide()
        go(url, NSApp.currentEvent?.modifierFlags.contains(.command) == true)
    }
    private func show() {
        guard !found.isEmpty, let window else { return hide() }
        let panel = panel ?? {
            let p = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
            (p.isOpaque, p.backgroundColor, p.hasShadow) = (false, .clear, true)
            let back = NSVisualEffectView()
            (back.material, back.state, back.wantsLayer) = (.menu, .active, true)
            back.layer?.cornerRadius = 8
            back.layer?.masksToBounds = true
            p.contentView = back
            table.autoresizingMask = []
            back.addSubview(table)
            self.panel = p
            return p
        }()
        let at = window.convertToScreen(convert(bounds, to: nil))
        let high = CGFloat(found.count) * (table.rowHeight + table.intercellSpacing.height) + 8
        panel.setFrame(NSRect(x: at.minX, y: at.minY - high - 4, width: at.width, height: high), display: true)
        // For the size it has now: it begins with none, and what is stretched
        // from that has any width at all.
        table.frame = NSRect(x: 4, y: 4, width: at.width - 8, height: high - 8)
        table.tableColumns[0].width = at.width - 8 - table.intercellSpacing.width
        if panel.parent == nil { window.addChildWindow(panel, ordered: .above) }
        panel.orderFront(nil)
    }
    private func hide() {
        guard let panel, let parent = panel.parent else { return }
        parent.removeChildWindow(panel)
        panel.orderOut(nil)
    }
    func numberOfRows(in _: NSTableView) -> Int { found.count }
    func tableView(_: NSTableView, viewFor _: NSTableColumn?, row: Int) -> NSView? {
        guard found.indices.contains(row) else { return nil }
        let e = found[row]
        let text = NSMutableAttributedString(string: e.title.isEmpty ? e.url : e.title, attributes: [.font: NSFont.systemFont(ofSize: 13), .foregroundColor: NSColor.labelColor])
        if !e.title.isEmpty {
            let more = e.url.replacingOccurrences(of: "https://", with: "")
            text.append(NSAttributedString(string: "   " + more, attributes: [.font: NSFont.systemFont(ofSize: 12), .foregroundColor: NSColor.secondaryLabelColor]))
        }
        let line = NSTextField(labelWithAttributedString: text)
        line.lineBreakMode = .byTruncatingTail
        let image = NSImageView(image: Library.icons[Library.host(e.url)] ?? NSImage(systemSymbolName: "globe", accessibilityDescription: nil) ?? NSImage())
        image.contentTintColor = .secondaryLabelColor
        let all = NSStackView(views: [image, line])
        all.edgeInsets = NSEdgeInsets(top: 0, left: 4, bottom: 0, right: 4)
        image.widthAnchor.constraint(equalToConstant: 16).isActive = true
        image.heightAnchor.constraint(equalToConstant: 16).isActive = true
        return all
    }
}

/// What the address stands in: a field that can be seen on a light bar and on
/// a dark one.
final class AddressBox: NSView {
    var isFocused = false { didSet { needsDisplay = true } }
    init(_ field: NSTextField) {
        super.init(frame: .zero)
        wantsLayer = true
        field.translatesAutoresizingMaskIntoConstraints = false
        addSubview(field)
        NSLayoutConstraint.activate([
            field.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10), field.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            field.centerYAnchor.constraint(equalTo: centerYAnchor), heightAnchor.constraint(equalToConstant: 24),
        ])
    }
    required init?(coder: NSCoder) { fatalError() }
    override var wantsUpdateLayer: Bool { true }
    override func updateLayer() {
        layer?.cornerRadius = 8
        layer?.backgroundColor = NSColor.quaternarySystemFill.cgColor
        layer?.borderWidth = isFocused ? 2 : 0
        layer?.borderColor = NSColor.keyboardFocusIndicatorColor.cgColor
    }
    override func mouseDown(with _: NSEvent) {
        guard let field = subviews.first as? NSTextField else { return }
        if window?.makeFirstResponder(field) == true { field.currentEditor()?.selectAll(nil) }
    }
}
