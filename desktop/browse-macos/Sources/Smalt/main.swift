import AppKit

final class App: NSObject, NSApplicationDelegate, NSMenuDelegate, NSMenuItemValidation {
    private(set) static var isEnding = false
    private let history = NSMenu(title: "History"), bookmarks = NSMenu(title: "Bookmarks")
    private var given: [URL] = []

    func applicationWillFinishLaunching(_: Notification) { menus() }
    func applicationDidFinishLaunching(_: Notification) {
        NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil, queue: .main
        ) { _ in Engine.movementChanged() }
        Engine.pressure.activate()
        let told = CommandLine.arguments.dropFirst().first { !$0.hasPrefix("-") }.flatMap(address)
        let had = SettingsWindow.restoresTabs && told == nil && BrowserWindow.restore()
        if let told { BrowserWindow.show(told) } else if !had, given.isEmpty { BrowserWindow.show(nil) }
        open(given)
        given = []
        // One that is only checked leaves the keyboard to whoever works beside it.
        #if !CHECKS
        NSApp.activate(ignoringOtherApps: true)
        #endif
        isUp = true
        #if CHECKS
        Checks.begin()
        #else
        sayItIsEarly()
        #endif
    }
    /// What Smalt is not ready for yet. It is said once, and stands in About.
    static let early = "Some sites won't work, and it may crash. Its security has not been reviewed by outside experts. "
        + "Use another browser for banking, payments and work you can't afford to lose."
    private func sayItIsEarly() {
        let key = "knowsItIsEarly"
        guard !UserDefaults.standard.bool(forKey: key), let last = BrowserWindow.open.last?.window else { return }
        // On a tab that is behind another one nobody would see it.
        let over = last.tabGroup?.selectedWindow ?? last
        let a = NSAlert()
        (a.messageText, a.informativeText) = ("Smalt is an early version", Self.early)
        a.addButton(withTitle: "Continue")
        a.asks(over) { if $0 == .alertFirstButtonReturn { UserDefaults.standard.set(true, forKey: key) } }
    }
    @objc func showAbout(_: Any?) {
        let look: [NSAttributedString.Key: Any] = [.font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize), .foregroundColor: NSColor.labelColor]
        let words = NSAttributedString(string: "Smalt is an early version. " + Self.early, attributes: look)
        NSApp.orderFrontStandardAboutPanel(options: [.credits: words])
    }
    private var isUp = false
    func application(_: NSApplication, open urls: [URL]) { if isUp { open(urls) } else { given += urls } }
    private func open(_ urls: [URL]) {
        for u in urls where ["http", "https"].contains(u.scheme?.lowercased()) {
            BrowserWindow.show(u.absoluteString, beside: BrowserWindow.open.last { !$0.engine.isPrivate }?.window)
        }
    }
    func applicationShouldHandleReopen(_: NSApplication, hasVisibleWindows any: Bool) -> Bool {
        if !any { BrowserWindow.show(nil) }
        return true
    }
    func applicationShouldTerminate(_: NSApplication) -> NSApplication.TerminateReply {
        if Downloads.shared.isBusy {
            let a = NSAlert()
            a.messageText = "Files are still being downloaded"
            a.informativeText = "They will be lost if you quit now."
            a.addButton(withTitle: "Keep Smalt Open")
            a.addButton(withTitle: "Quit")
            if a.runModal() == .alertFirstButtonReturn { return .terminateCancel }
        }
        BrowserWindow.note()
        Self.isEnding = true
        return .terminateNow
    }
    func applicationWillTerminate(_: Notification) {
        Library.write()
        Engine.endAll()
    }

    @objc func newWindow(_: Any?) { BrowserWindow.show(nil) }
    @objc func newPrivateWindow(_: Any?) { BrowserWindow.show(nil, private: true) }
    @objc func newTab(_: Any?) {
        if let f = BrowserWindow.front ?? BrowserWindow.open.last { f.newWindowForTab(nil) } else { BrowserWindow.show(nil) }
    }
    @objc func reopenTab(_: Any?) { BrowserWindow.reopen() }
    @objc func showHistory(_: Any?) { ListWindow.show(.history) }
    @objc func showBookmarks(_: Any?) { ListWindow.show(.bookmarks) }
    @objc func showSettings(_: Any?) { SettingsWindow.show() }
    @objc func showPasswords(_: Any?) { PasswordsWindow.show() }
    @objc func showReports(_: Any?) { NSWorkspace.shared.open(Report.folder) }
    @objc func openEntry(_ i: NSMenuItem) {
        guard let url = i.representedObject as? String else { return }
        if let f = BrowserWindow.front { f.go(url) } else { BrowserWindow.show(url) }
    }
    func validateMenuItem(_ i: NSMenuItem) -> Bool { i.action == #selector(reopenTab) ? BrowserWindow.canReopen : true }

    /// The latest of the history and the bookmarks stand in their menus.
    func menuNeedsUpdate(_ m: NSMenu) {
        guard let line = m.items.lastIndex(where: { $0.tag == 7 }) else { return }
        while m.items.count > line + 1 { m.removeItem(at: line + 1) }
        for e in (m === history ? Library.history.all : Library.bookmarks.all).prefix(m === history ? 15 : 60) {
            let t = e.title.isEmpty ? e.url : e.title
            let i = NSMenuItem(title: t.count > 60 ? t.prefix(58) + "…" : t, action: #selector(openEntry), keyEquivalent: "")
            (i.target, i.representedObject, i.toolTip) = (self, e.url, e.url)
            if let icon = Library.icons[Library.host(e.url)] { i.image = icon }
            m.addItem(i)
        }
    }

    private func menus() {
        let bar = NSMenu()
        func menu(_ m: NSMenu, _ items: [NSMenuItem]) {
            let top = NSMenuItem()
            items.forEach(m.addItem)
            top.submenu = m
            bar.addItem(top)
        }
        func item(_ title: String, _ what: Selector?, _ key: String = "", _ mods: NSEvent.ModifierFlags = .command, to: AnyObject? = nil) -> NSMenuItem {
            let i = NSMenuItem(title: title, action: what, keyEquivalent: key)
            (i.keyEquivalentModifierMask, i.target) = (mods, to)
            return i
        }
        func end() -> NSMenuItem {
            let i = NSMenuItem.separator()
            i.tag = 7
            return i
        }
        typealias B = BrowserWindow
        let services = item("Services", nil)
        services.submenu = NSMenu()
        NSApp.servicesMenu = services.submenu
        menu(NSMenu(title: "Smalt"), [
            item("About Smalt", #selector(showAbout), to: self), .separator(),
            item("Settings…", #selector(showSettings), ",", to: self), item("Passwords…", #selector(showPasswords), to: self), .separator(), services, .separator(),
            item("Hide Smalt", #selector(NSApplication.hide(_:)), "h"),
            item("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h", [.command, .option]), .separator(),
            item("Quit Smalt", #selector(NSApplication.terminate(_:)), "q"),
        ])
        menu(NSMenu(title: "File"), [
            item("New Tab", #selector(newTab), "t", to: self), item("New Window", #selector(newWindow), "n", to: self),
            item("New Private Window", #selector(newPrivateWindow), "n", [.command, .shift], to: self),
            item("Reopen Closed Tab", #selector(reopenTab), "t", [.command, .shift], to: self),
            item("Open Location…", #selector(B.openLocation), "l"), .separator(),
            item("Close Tab", #selector(NSWindow.performClose(_:)), "w"), .separator(),
            item("Copy Address", #selector(B.copyAddress), "c", [.command, .shift]), item("Print…", #selector(B.printPage), "p"),
        ])
        menu(NSMenu(title: "Edit"), [
            item("Undo", Selector(("undo:")), "z"), item("Redo", Selector(("redo:")), "z", [.command, .shift]), .separator(),
            item("Cut", #selector(NSText.cut(_:)), "x"), item("Copy", #selector(NSText.copy(_:)), "c"),
            item("Paste", #selector(NSText.paste(_:)), "v"), item("Select All", #selector(NSText.selectAll(_:)), "a"), .separator(),
            item("Find…", #selector(B.find), "f"), item("Find Next", #selector(B.findNext), "g"),
            item("Find Previous", #selector(B.findPrevious), "g", [.command, .shift]),
        ])
        // The key with the plus on it says "=" to whoever does not hold Shift.
        let plus = item("Zoom In", #selector(B.zoomIn), "=")
        (plus.isHidden, plus.allowsKeyEquivalentWhenHidden) = (true, true)
        menu(NSMenu(title: "View"), [
            item("Reload", #selector(B.reloadPage), "r"), item("Stop", #selector(B.stopLoading), "."), .separator(),
            item("Zoom In", #selector(B.zoomIn), "+"), plus, item("Zoom Out", #selector(B.zoomOut), "-"), item("Actual Size", #selector(B.zoomReset), "0"), .separator(),
            item("Reader Mode", #selector(B.readerMode), "r", [.command, .shift]), .separator(),
            item("Downloads", #selector(B.showDownloads), "j", [.command, .shift]), item("Mute Tab", #selector(B.muteTab), "m", [.command, .option]), .separator(),
            item("View Source", #selector(B.viewSource), "u", [.command, .option]),
            item("Enter Full Screen", #selector(NSWindow.toggleFullScreen(_:)), "f", [.command, .control]),
        ])
        menu(history, [
            item("Back", #selector(B.goBack), "["), item("Forward", #selector(B.goForward), "]"), .separator(),
            item("Show All History", #selector(showHistory), "y", to: self), end(),
        ])
        menu(bookmarks, [
            item("Bookmark This Page", #selector(B.bookmarkPage), "d"), item("Show All Bookmarks", #selector(showBookmarks), "b", [.command, .option], to: self), end(),
        ])
        (history.delegate, bookmarks.delegate) = (self, self)
        let window = NSMenu(title: "Window")
        menu(window, [
            item("Minimize", #selector(NSWindow.performMiniaturize(_:)), "m"), item("Zoom", #selector(NSWindow.performZoom(_:))), .separator(),
            item("Next Tab", #selector(NSWindow.selectNextTab(_:)), "\t", .control), item("Previous Tab", #selector(NSWindow.selectPreviousTab(_:)), "\t", [.control, .shift]),
            item("Show All Tabs", #selector(NSWindow.toggleTabOverview(_:)), "\\", [.command, .shift]), item("Duplicate Tab", #selector(B.duplicateTab)),
        ])
        let help = NSMenu(title: "Help")
        menu(help, [
            item("Report a Problem with This Page…", #selector(B.reportProblem), "i", [.command, .shift]),
            item("Show Reports in Finder", #selector(showReports), to: self),
        ])
        (NSApp.mainMenu, NSApp.windowsMenu, NSApp.helpMenu) = (bar, window, help)
    }
}

let app = NSApplication.shared
let delegate = App()
app.delegate = delegate
#if CHECKS
app.setActivationPolicy(.accessory)
#else
app.setActivationPolicy(.regular)
#endif
app.run()
