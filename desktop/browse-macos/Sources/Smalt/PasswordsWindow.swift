import AppKit

/// All the logins that were kept, to copy one or to remove it, and the sites
/// that nothing is to be kept of.
final class PasswordsWindow: NSWindowController, NSTableViewDataSource, NSTableViewDelegate, NSSearchFieldDelegate {
    static let changed = Notification.Name("smalt.passwords")
    private static var one: PasswordsWindow?
    private let table = Table(), search = NSSearchField()
    private let copyIt = NSButton(title: "Copy Password", target: nil, action: nil), removeIt = NSButton(title: "Remove…", target: nil, action: nil)
    private let none = NSTextField(labelWithString: "")
    /// One without an account is a site that is never asked about.
    private var all: [LoginStore.Login] = [], shown: [LoginStore.Login] = []

    static func show() {
        let w = one ?? PasswordsWindow()
        one = w
        w.read()
        w.showWindow(nil)
        w.window?.makeKeyAndOrderFront(nil)
    }
    private init() {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 620, height: 420), styleMask: [.titled, .closable, .resizable, .miniaturizable], backing: .buffered, defer: false)
        super.init(window: w)
        (w.title, w.isReleasedWhenClosed, w.tabbingMode) = ("Passwords", false, .disallowed)
        w.center()
        let scroll = NSScrollView()
        (scroll.documentView, scroll.hasVerticalScroller) = (table, true)
        for (id, title, wide) in [("site", "Website", 290.0), ("account", "Username", 290.0)] {
            let c = NSTableColumn(identifier: .init(id))
            (c.title, c.width) = (title, wide)
            table.addTableColumn(c)
        }
        (table.dataSource, table.delegate, table.usesAlternatingRowBackgroundColors) = (self, self, true)
        table.remove = { [weak self] in self?.remove() }
        search.delegate = self
        search.placeholderString = "Search Passwords"
        for (b, what) in [(copyIt, #selector(copyPassword)), (removeIt, #selector(remove))] { (b.target, b.action) = (self, what) }
        none.textColor = .secondaryLabelColor
        let v = NSView()
        w.contentView = v
        for x in [search, scroll, copyIt, removeIt, none] as [NSView] {
            x.translatesAutoresizingMaskIntoConstraints = false
            v.addSubview(x)
        }
        NSLayoutConstraint.activate([
            search.topAnchor.constraint(equalTo: v.topAnchor, constant: 10), search.widthAnchor.constraint(equalToConstant: 240),
            search.trailingAnchor.constraint(equalTo: v.trailingAnchor, constant: -10),
            scroll.topAnchor.constraint(equalTo: search.bottomAnchor, constant: 10), scroll.bottomAnchor.constraint(equalTo: copyIt.topAnchor, constant: -10),
            scroll.leadingAnchor.constraint(equalTo: v.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: v.trailingAnchor),
            copyIt.trailingAnchor.constraint(equalTo: v.trailingAnchor, constant: -10), copyIt.bottomAnchor.constraint(equalTo: v.bottomAnchor, constant: -10),
            removeIt.trailingAnchor.constraint(equalTo: copyIt.leadingAnchor, constant: -8), removeIt.centerYAnchor.constraint(equalTo: copyIt.centerYAnchor),
            none.centerXAnchor.constraint(equalTo: scroll.centerXAnchor), none.centerYAnchor.constraint(equalTo: scroll.centerYAnchor),
        ])
        NotificationCenter.default.addObserver(forName: Self.changed, object: nil, queue: .main) { [weak self] _ in
            if self?.window?.isVisible == true { self?.read() }
        }
    }
    required init?(coder: NSCoder) { fatalError() }

    /// The keychain may take a while to answer.
    private func read() {
        DispatchQueue.global(qos: .userInitiated).async {
            let found = Result { try LoginStore.all() }
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                all = ((try? found.get()) ?? []) + LoginStore.never.sorted().map { LoginStore.Login(origin: $0, account: "") }
                none.stringValue = (try? found.get()) == nil ? "The keychain could not be read" : "No saved passwords"
                filter()
            }
        }
    }
    private func filter() {
        let words = search.stringValue.trimmingCharacters(in: .whitespaces)
        shown = all.filter { words.isEmpty || $0.host.localizedCaseInsensitiveContains(words) || $0.account.localizedCaseInsensitiveContains(words) }
        none.isHidden = !all.isEmpty
        table.reloadData()
        tableViewSelectionDidChange(Notification(name: Self.changed))
    }
    func controlTextDidChange(_: Notification) { filter() }
    private var chosen: LoginStore.Login? { shown.indices.contains(table.selectedRow) ? shown[table.selectedRow] : nil }
    func tableViewSelectionDidChange(_: Notification) {
        (copyIt.isEnabled, removeIt.isEnabled) = (chosen?.account.isEmpty == false, chosen != nil)
    }
    func numberOfRows(in _: NSTableView) -> Int { shown.count }
    func tableView(_: NSTableView, viewFor c: NSTableColumn?, row: Int) -> NSView? {
        let one = shown[row], isSite = c?.identifier.rawValue == "site"
        let t = NSTextField(labelWithString: isSite ? one.host : one.account.isEmpty ? "Never saved" : one.account)
        t.lineBreakMode = .byTruncatingMiddle
        if !isSite, one.account.isEmpty { t.textColor = .secondaryLabelColor }
        return t
    }

    @objc private func copyPassword() {
        guard let one = chosen, !one.account.isEmpty else { return }
        _ = LoginBar.owner("copy the password for " + one.host) { [weak self] isOwner in
            guard isOwner else { return }
            DispatchQueue.global(qos: .userInitiated).async {
                let found = Result { try LoginStore(origin: one.origin).password(for: one.account) }
                DispatchQueue.main.async {
                    guard let password = (try? found.get()).flatMap({ String(data: $0, encoding: .utf8) }) else { return NSSound.beep() }
                    self?.put(password)
                }
            }
        }
    }
    /// Programs that keep what was copied leave this out, and it does not stay.
    private func put(_ password: String) {
        let board = NSPasteboard.general
        board.clearContents()
        let item = NSPasteboardItem()
        item.setString(password, forType: .string)
        item.setString("", forType: .init("org.nspasteboard.ConcealedType"))
        board.writeObjects([item])
        let now = board.changeCount
        DispatchQueue.main.asyncAfter(deadline: .now() + 90) { if board.changeCount == now { board.clearContents() } }
    }
    @objc private func remove() {
        guard let one = chosen, let window else { return }
        if one.account.isEmpty {
            LoginStore.never.removeAll { $0 == one.origin }
            return read()
        }
        let a = NSAlert()
        (a.messageText, a.informativeText) = ("Remove the password for \(one.host)?", "\(one.account) can no longer be filled in. This cannot be undone.")
        a.addButton(withTitle: "Remove").hasDestructiveAction = true
        a.addButton(withTitle: "Cancel")
        a.asks(window) { [weak self] in
            guard $0 == .alertFirstButtonReturn else { return }
            do { try LoginStore(origin: one.origin).delete(one.account) } catch { NSSound.beep() }
            self?.read()
        }
    }
}
