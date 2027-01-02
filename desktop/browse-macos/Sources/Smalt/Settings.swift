import AppKit

final class SettingsWindow: NSWindowController {
    private static var one: SettingsWindow?
    private let search = NSPopUpButton()
    private let passwords = NSButton(checkboxWithTitle: "Offer to save and fill in passwords", target: nil, action: nil)
    private let restores = NSButton(checkboxWithTitle: "Reopen the tabs that were open last time", target: nil, action: nil)
    private let ads = NSButton(checkboxWithTitle: "Leave out ads and tracking", target: nil, action: nil)
    static var restoresTabs: Bool { UserDefaults.standard.object(forKey: "restoresTabs") as? Bool ?? true }

    static func show() {
        let w = one ?? SettingsWindow()
        one = w
        w.read()
        w.showWindow(nil)
        w.window?.makeKeyAndOrderFront(nil)
    }
    private init() {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 520, height: 330), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        super.init(window: w)
        (w.title, w.isReleasedWhenClosed, w.tabbingMode) = ("Settings", false, .disallowed)
        w.center()
        search.addItems(withTitles: Search.allCases.map(\.rawValue))
        for c in [search, restores, ads, passwords] as [NSControl] { (c.target, c.action) = (self, #selector(changed)) }
        let kept = NSButton(title: "Show Passwords…", target: self, action: #selector(showKept))
        let usual = NSButton(title: "Make Smalt the Default Browser…", target: self, action: #selector(makeUsual))
        let clear = NSButton(title: "Clear Cookies and Site Data…", target: self, action: #selector(clearSites))
        let past = NSButton(title: "Clear History…", target: self, action: #selector(clearHistory))
        let grid = NSGridView(views: [
            [NSTextField(labelWithString: "Search with:"), search],
            [NSTextField(labelWithString: "Tabs:"), restores],
            [NSTextField(labelWithString: "Pages:"), ads],
            [NSTextField(labelWithString: "Passwords:"), passwords],
            [NSGridCell.emptyContentView, kept],
            [NSTextField(labelWithString: "Privacy:"), clear],
            [NSGridCell.emptyContentView, past],
            [NSTextField(labelWithString: "Links in other apps:"), usual],
        ])
        (grid.rowSpacing, grid.columnSpacing) = (12, 10)
        grid.column(at: 0).xPlacement = .trailing
        grid.rowAlignment = .firstBaseline
        grid.translatesAutoresizingMaskIntoConstraints = false
        w.contentView?.addSubview(grid)
        if let v = w.contentView { NSLayoutConstraint.activate([grid.centerXAnchor.constraint(equalTo: v.centerXAnchor), grid.centerYAnchor.constraint(equalTo: v.centerYAnchor)]) }
    }
    required init?(coder: NSCoder) { fatalError() }
    private func read() {
        search.selectItem(withTitle: Search.chosen.rawValue)
        restores.state = Self.restoresTabs ? .on : .off
        ads.state = Engine.leavesOutAds ? .on : .off
        passwords.state = LoginBar.enabled ? .on : .off
    }
    @objc private func showKept() { PasswordsWindow.show() }
    @objc private func changed() {
        UserDefaults.standard.set(passwords.state == .on, forKey: "offerPasswords")
        if !LoginBar.enabled { BrowserWindow.dismissPasswords() }
        Search.chosen = Search(rawValue: search.titleOfSelectedItem ?? "") ?? .duckduckgo
        UserDefaults.standard.set(restores.state == .on, forKey: "restoresTabs")
        BrowserWindow.note()
        if (ads.state == .on) != Engine.leavesOutAds { Engine.leavesOutAds = ads.state == .on }
    }
    private func ask(_ what: String, _ more: String, _ yes: String, _ then: @escaping () -> Void) {
        guard let window else { return }
        let a = NSAlert()
        (a.messageText, a.informativeText) = (what, more)
        a.addButton(withTitle: yes)
        a.addButton(withTitle: "Cancel")
        a.asks(window) { if $0 == .alertFirstButtonReturn { then() } }
    }
    @objc private func clearSites() { ask("Clear cookies and site data?", "You will be signed out of websites in Smalt.", "Clear") { Engine.forgetAll() } }
    @objc private func clearHistory() {
        ask("Clear all history?", "Bookmarks are kept.", "Clear") {
            Library.history.all = []
            Library.forgets()
            BrowserWindow.forgetClosed()
            NotificationCenter.default.post(name: Library.changed, object: nil)
        }
    }
    @objc private func makeUsual() {
        // The system asks the owner itself whether that is meant.
        for s in ["http", "https"] { NSWorkspace.shared.setDefaultApplication(at: Bundle.main.bundleURL, toOpenURLsWithScheme: s) { _ in } }
    }
}
