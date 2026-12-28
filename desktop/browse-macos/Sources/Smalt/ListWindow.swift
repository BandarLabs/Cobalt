import AppKit

/// All of the history, or all of the bookmarks, with a field to look in them.
final class ListWindow: NSWindowController, NSTableViewDataSource, NSTableViewDelegate, NSSearchFieldDelegate {
    enum What: String { case history = "History", bookmarks = "Bookmarks" }
    private static var all: [What: ListWindow] = [:]
    private let what: What
    private let table = Table(), search = NSSearchField()
    private var shown: [Entry] = []

    static func show(_ what: What) {
        let w = all[what] ?? ListWindow(what)
        all[what] = w
        w.read()
        w.showWindow(nil)
        w.window?.makeKeyAndOrderFront(nil)
    }
    private init(_ what: What) {
        self.what = what
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 760, height: 520), styleMask: [.titled, .closable, .resizable, .miniaturizable], backing: .buffered, defer: false)
        super.init(window: w)
        (w.title, w.isReleasedWhenClosed, w.tabbingMode) = (what.rawValue, false, .disallowed)
        w.center()
        let scroll = NSScrollView()
        (scroll.documentView, scroll.hasVerticalScroller) = (table, true)
        for (id, title, wide) in [("title", "Name", 340.0), ("url", "Address", 260.0), ("at", what == .history ? "Visited" : "Added", 130.0)] {
            let c = NSTableColumn(identifier: .init(id))
            (c.title, c.width) = (title, wide)
            table.addTableColumn(c)
        }
        (table.dataSource, table.delegate, table.target) = (self, self, self)
        (table.allowsMultipleSelection, table.usesAlternatingRowBackgroundColors) = (true, true)
        table.doubleAction = #selector(open)
        table.open = { [weak self] in self?.open() }
        table.remove = { [weak self] in self?.remove() }
        search.delegate = self
        search.placeholderString = "Search \(what.rawValue)"
        let v = NSView()
        w.contentView = v
        for x in [search, scroll] as [NSView] {
            x.translatesAutoresizingMaskIntoConstraints = false
            v.addSubview(x)
        }
        NSLayoutConstraint.activate([
            search.topAnchor.constraint(equalTo: v.topAnchor, constant: 10), search.widthAnchor.constraint(equalToConstant: 280),
            search.trailingAnchor.constraint(equalTo: v.trailingAnchor, constant: -10),
            scroll.topAnchor.constraint(equalTo: search.bottomAnchor, constant: 10), scroll.bottomAnchor.constraint(equalTo: v.bottomAnchor),
            scroll.leadingAnchor.constraint(equalTo: v.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: v.trailingAnchor),
        ])
        for name in [Library.changed, Library.grew] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                if self?.window?.isVisible == true { self?.read() }
            }
        }
    }
    required init?(coder: NSCoder) { fatalError() }

    private func read() {
        let chosen = Set(table.selectedRowIndexes.filter(shown.indices.contains).map { shown[$0].url })
        let all = what == .history ? Library.history.all : Library.bookmarks.all
        let words = search.stringValue.lowercased().split(separator: " ")
        shown = words.isEmpty ? all : all.filter { e in
            let text = (e.title + " " + e.url).lowercased()
            return words.allSatisfy { text.contains($0) }
        }
        // The same ones stay chosen, wherever they are now.
        table.reloadData()
        table.selectRowIndexes(IndexSet(shown.indices.filter { chosen.contains(shown[$0].url) }), byExtendingSelection: false)
    }
    func controlTextDidChange(_: Notification) { read() }
    @objc private func open() {
        for (n, row) in table.selectedRowIndexes.prefix(20).enumerated() where shown.indices.contains(row) {
            BrowserWindow.show(shown[row].url, beside: BrowserWindow.open.last { !$0.engine.isPrivate }?.window, behind: n > 0)
        }
    }
    private func remove() {
        let gone = Set(table.selectedRowIndexes.filter(shown.indices.contains).map { shown[$0].url })
        if what == .history { Library.history.all.removeAll { gone.contains($0.url) } } else { Library.bookmarks.all.removeAll { gone.contains($0.url) } }
        NotificationCenter.default.post(name: Library.changed, object: nil)
    }
    func numberOfRows(in _: NSTableView) -> Int { shown.count }
    private static let dates: DateFormatter = {
        let f = DateFormatter()
        (f.dateStyle, f.timeStyle, f.doesRelativeDateFormatting) = (.medium, .short, true)
        return f
    }()
    func tableView(_: NSTableView, viewFor c: NSTableColumn?, row: Int) -> NSView? {
        let e = shown[row]
        let text = c?.identifier.rawValue == "title" ? (e.title.isEmpty ? e.url : e.title) : c?.identifier.rawValue == "url" ? e.url : Self.dates.string(from: e.at)
        let l = NSTextField(labelWithString: text)
        l.lineBreakMode = .byTruncatingTail
        if c?.identifier.rawValue != "title" { l.textColor = .secondaryLabelColor }
        return l
    }
}
private final class Table: NSTableView {
    var open: () -> Void = {}, remove: () -> Void = {}
    override func keyDown(with e: NSEvent) {
        switch e.keyCode {
        case 36, 76: open()
        case 51, 117: remove()
        default: super.keyDown(with: e)
        }
    }
}
